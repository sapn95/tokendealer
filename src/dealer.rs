//! What tokendealer decides when a client fires a hook.
//!
//! A hook has milliseconds and must never be the reason a prompt is lost. So
//! the decision about profile and pot is made first, from a handful of small
//! files, and usage is read afterwards and only as far as a notice needs it.
//! Nothing here returns an error: state that cannot be read counts as no
//! profile, usage that cannot be read costs a notice, and a record that
//! cannot be written is given up on.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::clients::{Client, ClientKind, Decision, Event, EventKind, SourceCtx};
use crate::config::{self, Config, OnMismatch, Pot, UnknownProfile};
use crate::error::{Error, Result};
use crate::exec;
use crate::git;
use crate::install;
use crate::paths::{self, Dirs, Env};
use crate::process;
use crate::profile::{self, PathRules, Resolved, Source};
use crate::quota::{Reading, Window};
use crate::rank::{self, Ranked};
use crate::render;
use crate::store::{self, Session, Store};
use crate::time::{self, Unix};

/// Set in the environment of every handed-over task. A hook that sees it
/// stays silent, and `run` refuses to hand over a second time.
pub const DEPTH_ENV: &str = "TOKENDEALER_DEPTH";

/// How old a stored reading may be for a prompt hook to use it unread.
pub const PROMPT_MAX_AGE_SECS: i64 = 60;

/// How many new bytes of client logs a hook reads at most.
pub const HOOK_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// How many given notices a session record remembers.
pub const MAX_NOTIFIED: usize = 50;

/// What every line of context starts with, so that the assistant can tell
/// who is speaking.
const CONTEXT_PREFIX: &str = "[tokendealer] ";

/// What a block starts with, for the same reason.
const BLOCK_PREFIX: &str = "tokendealer: ";

/// The key under which a session record remembers that the brief was given.
const BRIEF_KEY: &str = "brief";

/// What stands where a pot or a time would be named and there is none.
const NONE: &str = "none";

/// What the threshold text says about a window whose reset is not known.
const UNKNOWN_RESET: &str = "an unknown time";

/// How far a share may lie below a threshold and still count as on it. Shares
/// arrive as decimal fractions, and `(1.0 - 0.2) * 100.0` need not be exactly
/// `80.0` in binary.
const ROUNDING: f64 = 1e-9;

/// How the adapter of a client is found. [`crate::clients::client`] in the
/// program; a test hands in its own to stand in for a client.
pub type ClientLookup = fn(ClientKind) -> &'static dyn Client;

/// Everything a decision may look at.
pub struct World<'a> {
    /// The configuration.
    pub config: &'a Config,
    /// The state directory.
    pub store: &'a Store,
    /// Where things are on this machine.
    pub dirs: &'a Dirs,
    /// The environment of this process.
    pub env: Env<'a>,
    /// The adapters. Everything outside [`crate::clients`] reaches a client
    /// through this, never through [`crate::clients::client`] directly.
    pub clients: ClientLookup,
    /// How this program is named in a command shown to the assistant or the
    /// user: `tokendealer` when that is what `PATH` finds, else its full path.
    pub program: &'a str,
    /// How many new bytes of client logs may be read: [`HOOK_MAX_BYTES`] in a
    /// hook, `None` everywhere else.
    pub max_bytes: Option<u64>,
    /// The current time.
    pub now: Unix,
}

/// The pot a session draws from, as far as its environment tells.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SessionPot<'a> {
    /// This pot.
    Known(&'a Pot),
    /// The client has pots, but none fits this session: an account or a
    /// backend the configuration does not know.
    Unidentified,
    /// No pot is configured for the client at all.
    NoPots,
}

impl<'a> SessionPot<'a> {
    /// The pot, when it is known.
    pub fn pot(self) -> Option<&'a Pot> {
        match self {
            Self::Known(pot) => Some(pot),
            Self::Unidentified | Self::NoPots => None,
        }
    }
}

/// The pot a session of `client` draws from, judged by the environment its
/// hooks run in.
///
/// A pot qualifies when it belongs to `client`, the adapter's
/// [`crate::clients::Client::owns_session`] agrees, and every `when_env` entry
/// holds: an empty value means the variable is unset or empty; a value that
/// starts with `~` or is an absolute path is compared as a directory, in
/// [`crate::paths::normalize`]d form after `~` expansion, and without regard
/// to case on Windows; any other value must be equal. Among several, the one
/// with the most `when_env` entries wins, then file order.
pub fn session_pot<'a>(world: &World<'a>, client: ClientKind) -> SessionPot<'a> {
    let config: &'a Config = world.config;
    let mut pots = config
        .pots
        .iter()
        .filter(|pot| pot.client == client)
        .peekable();
    if pots.peek().is_none() {
        return SessionPot::NoPots;
    }
    let adapter = (world.clients)(client);
    let fitting = pots.filter(|pot| {
        adapter.owns_session(pot, world.env, &world.dirs.home) && when_env_holds(world, pot)
    });
    // `min_by_key` keeps the first of several equal elements, which is the
    // file order the tie rule asks for.
    match fitting.min_by_key(|pot| Reverse(pot.when_env.len())) {
        Some(pot) => SessionPot::Known(pot),
        None => SessionPot::Unidentified,
    }
}

/// Whether every `when_env` entry of `pot` holds in the environment of this
/// process, which is the environment of the session whose hook this is.
fn when_env_holds(world: &World, pot: &Pot) -> bool {
    pot.when_env.iter().all(|(name, expected)| {
        let actual = (world.env)(name).unwrap_or_default();
        env_holds(expected, &actual, &world.dirs.home, cfg!(windows))
    })
}

/// Whether a variable with the value `actual`, empty when it is unset, is
/// what a `when_env` entry expects; see [`session_pot`]. The platform is
/// passed in so that a test on any system can check both sides.
fn env_holds(expected: &str, actual: &str, home: &Path, windows: bool) -> bool {
    if expected.is_empty() {
        return actual.is_empty();
    }
    if !names_dir(expected, windows) {
        return expected == actual;
    }
    // Only the expected value is expanded: it stands in our file, where `~`
    // means the home directory. A client would take a `~` in its own
    // variable for a directory of that name.
    let expected = paths::expand_tilde_on(expected, home, windows);
    let expected = paths::normalize_on(&expected, windows);
    let actual = paths::normalize_on(Path::new(actual), windows);
    paths::same_dir(&expected, &actual, windows)
}

/// Whether a `when_env` value names a directory: it starts with `~` or is an
/// absolute path. What is absolute depends on the platform: a slash at the
/// start everywhere, and on Windows also what [`crate::paths::is_absolute`]
/// takes for absolute there, a drive with a root (`C:\x`, `C:/x`) or two
/// separators (`\\server\share`).
fn names_dir(value: &str, windows: bool) -> bool {
    value.starts_with(['~', '/']) || paths::is_absolute(value, windows)
}

/// The client session this very process was started from, if any: the first
/// client, in [`ClientKind::ALL`] order, whose
/// [`crate::clients::Client::session_env`] variable is set and not empty.
pub fn calling_session(world: &World) -> Option<(ClientKind, String)> {
    ClientKind::ALL.into_iter().find_map(|kind| {
        let name = (world.clients)(kind).session_env()?;
        let id = (world.env)(name).filter(|id| !id.is_empty())?;
        Some((kind, id))
    })
}

/// Whether a process with the environment `env` runs inside a handed-over
/// task: [`DEPTH_ENV`] is set and not empty. One function, so that the hooks
/// and `run` cannot come to read the variable in two ways.
pub(crate) fn handed_over(env: Env) -> bool {
    env(DEPTH_ENV).is_some_and(|depth| !depth.is_empty())
}

/// A directory from an event, a request or the command line in the one
/// spelling that rules and pins compare: [`crate::paths::resolve_dir`], with
/// a relative directory read from where this process stands.
pub(crate) fn resolved_dir(dir: &Path) -> PathBuf {
    // Without a current directory a relative path stays relative. It then
    // matches no rule and no pin, which is the careful answer.
    let base = std::env::current_dir().unwrap_or_default();
    paths::resolve_dir(dir, &base)
}

/// The `paths` rules of `config` as they are matched on this machine: `~` is
/// `home`, and the literal part of every rule, the components before its
/// first wildcard, is passed through [`crate::paths::resolve_dir`] the way
/// the directory of a session is. So a rule written through a symbolic
/// link, or in another letter case than the disk has, still matches the
/// directory it means; and `~/work/*` matches when the home directory is
/// reached through a link. The volume of each resolved literal part is asked
/// once whether it ignores letter case ([`crate::paths::ignores_case`]), and
/// where it does, the wildcard part of the rule is compared without regard
/// to case as well. This is where the rules meet the disk, once per
/// decision; [`crate::profile`] reads nothing.
pub fn path_rules(config: &Config, home: &Path) -> PathRules {
    // A literal part is only resolved when it is absolute, so the base it
    // would be joined onto is never used.
    let resolve = |dir: &Path| paths::resolve_dir(dir, dir);
    PathRules::new(config, home, cfg!(windows), &resolve, &paths::ignores_case)
}

/// The profile of a session working in `cwd`: the rules first, then the
/// session's pin, then a directory pin, then the default; see
/// [`crate::profile::resolve`]. `cwd` is passed through
/// [`crate::paths::resolve_dir`] first, and the rules are read as
/// [`path_rules`] gives them; the remotes are those of the repository around
/// `cwd`. The session record is looked up when `session` is given. A pins
/// file or a session record that exists but cannot be read is an error; the
/// caller decides what that means.
pub fn session_profile(
    world: &World,
    session: Option<(ClientKind, &str)>,
    cwd: &Path,
) -> Result<Option<Resolved>> {
    let (profile, _) = profile_in(world, session, &resolved_dir(cwd))?;
    Ok(profile)
}

/// [`session_profile`] for a directory that is resolved already, together
/// with the session record it read on the way. A hook needs both, and this
/// way it reads the record once.
fn profile_in(
    world: &World,
    session: Option<(ClientKind, &str)>,
    cwd: &Path,
) -> Result<(Option<Resolved>, Option<Session>)> {
    // Both are read even where a rule will answer: a damaged file is an
    // error the user should hear about, not one that shows up later.
    let pins = world.store.pins()?;
    let record = match session {
        Some((client, id)) => world.store.session(client, id)?,
        None => None,
    };
    let remotes = remotes(world, cwd);
    let rules = path_rules(world.config, &world.dirs.home);
    let profile = profile::resolve(world.config, &pins, record.as_ref(), cwd, &remotes, &rules);
    Ok((profile, record))
}

/// The profile the rules alone give the resolved directory `cwd`: no pin,
/// no default, and so nothing of the state directory.
fn ruled(world: &World, cwd: &Path) -> Option<Resolved> {
    let rules = path_rules(world.config, &world.dirs.home);
    profile::by_rule(world.config, cwd, &remotes(world, cwd), &rules)
}

/// The remotes of the repositories around the resolved directory `cwd`, see
/// [`crate::git::remotes`]. The home directory is resolved the way `cwd` was,
/// so that the two compare.
pub(crate) fn remotes(world: &World, cwd: &Path) -> Vec<String> {
    git::remotes(cwd, &resolved_home(world))
}

/// Whether a repository around the resolved directory `cwd` has a config
/// file with an include section; see [`crate::git::has_include`].
pub(crate) fn has_include(world: &World, cwd: &Path) -> bool {
    git::has_include(cwd, &resolved_home(world))
}

/// Why a repository around the resolved directory `cwd` is passed over for
/// its owner; see [`crate::git::skipped_for_owner`].
pub(crate) fn skipped_for_owner(world: &World, cwd: &Path) -> Option<git::OwnerSkip> {
    git::skipped_for_owner(cwd, &resolved_home(world))
}

/// The home directory as [`crate::paths::resolve_dir`] spells it.
fn resolved_home(world: &World) -> PathBuf {
    let home = &world.dirs.home;
    paths::resolve_dir(home, home)
}

/// The profile to show for a session working in `cwd`: what
/// [`session_profile`] gives, and while the state cannot be read, what the
/// rules alone give. This is how a hook decides in that case, see `decide`,
/// so the status line and the hooks name the same profile. Without a rule
/// the answer is `None` and never the default: the state that cannot be read
/// may hold the pin that says otherwise.
pub(crate) fn shown_profile(
    world: &World,
    session: Option<(ClientKind, &str)>,
    cwd: &Path,
) -> Option<Resolved> {
    let dir = resolved_dir(cwd);
    match profile_in(world, session, &dir) {
        Ok((profile, _)) => profile,
        Err(_) => ruled(world, &dir),
    }
}

/// Current readings for `pots`, by pot id.
///
/// A stored reading younger than `max_age_secs`, and not from the future, is
/// used as it is. Otherwise the pot's adapter reads the client's local files,
/// limited to `world.max_bytes` new bytes, and what it returns is stored;
/// where an adapter returns nothing or fails, the stored reading is used
/// whatever its age. A failed read must never make a pot look better than
/// the last thing known about it: no reading counts as usable, and the
/// stored one may say that the pot is empty. A pot without any reading is
/// left out.
pub fn readings(world: &World, pots: &[&Pot], max_age_secs: i64) -> BTreeMap<String, Reading> {
    pots.iter()
        .filter_map(|pot| Some((pot.id.clone(), current_reading(world, pot, max_age_secs)?)))
        .collect()
}

/// The reading of one pot as [`readings`] describes it, or `None` when there
/// is none.
fn current_reading(world: &World, pot: &Pot, max_age_secs: i64) -> Option<Reading> {
    let stored = stored_reading(world, pot);
    let fresh = |reading: &Reading| is_fresh(reading, world.now, max_age_secs);
    if stored.as_ref().is_some_and(fresh) {
        return stored;
    }
    match (world.clients)(pot.client).read_usage(pot, &source_ctx(world)) {
        Ok(Some(reading)) => Some(keep_reading(world, pot, reading)),
        Ok(None) | Err(_) => stored,
    }
}

/// The reading the store holds for a pot. One that cannot be read is none:
/// readings come back with the next look at the client.
pub(crate) fn stored_reading(world: &World, pot: &Pot) -> Option<Reading> {
    world.store.reading(&pot.id).ok().flatten()
}

/// Whether a reading is young enough to be used without asking the client:
/// taken less than `max_age_secs` before `now`. A reading from the future is
/// not fresh, or a clock that was set back would keep it for good.
fn is_fresh(reading: &Reading, now: Unix, max_age_secs: i64) -> bool {
    (0..max_age_secs).contains(&now.saturating_sub(reading.observed_at))
}

/// What an adapter may look at when it reads usage for this world.
pub(crate) fn source_ctx<'a>(world: &World<'a>) -> SourceCtx<'a> {
    SourceCtx {
        store: world.store,
        home: &world.dirs.home,
        now: world.now,
        max_bytes: world.max_bytes,
    }
}

/// Store what a client said about `pot` and return it. The reading is filed
/// under the pot it was asked for, whatever name it carries. A store that
/// cannot be written costs the next call a fresh look and nothing else.
pub(crate) fn keep_reading(world: &World, pot: &Pot, reading: Reading) -> Reading {
    let reading = Reading {
        pot: pot.id.clone(),
        ..reading
    };
    let _ = world.store.put_reading(&reading);
    reading
}

/// Store what a session's status line said about `pot` and return what the
/// store then holds for it. Every session of a pot draws its own status
/// line, and one that has been idle for a while keeps showing what its last
/// answer said. So the reading is weighed against the stored one under the
/// lock of the store ([`Reading::kept_against`]): a window with the same
/// reset keeps the larger share, and a window is taken outright only when
/// its reset is later. Where the lock cannot be had, nothing is stored and
/// the reading is returned as it came: the next status line tries again.
///
/// Readings that tokendealer works out from all of a pot's logs, and the
/// count a client gives for `refresh`, replace the stored one as
/// [`keep_reading`] does: they see every session, and the client's own count
/// may well be lower than an estimate.
pub(crate) fn keep_status_reading(world: &World, pot: &Pot, reading: Reading) -> Reading {
    let reading = Reading {
        pot: pot.id.clone(),
        ..reading
    };
    let merged = world.store.merge_reading(&pot.id, |stored| {
        reading.clone().kept_against(stored.as_ref())
    });
    merged.unwrap_or(reading)
}

/// A hook event that gets an answer, reduced to what the answer depends on.
struct Scene<'e> {
    /// The client that fired the hook.
    client: ClientKind,
    /// What happened; one of session start, prompt and tool use.
    kind: EventKind,
    /// The session's id. An empty one is none: it would name the same record
    /// for every session that has none.
    session: Option<&'e str>,
    /// The session's directory after [`resolved_dir`].
    dir: PathBuf,
    /// `dir` in [`crate::paths::normalize`]d form, as records and commands
    /// hold it.
    cwd: String,
}

impl<'e> Scene<'e> {
    /// The scene of `event`, or `None` when the event is answered with
    /// nothing whatever the state is: steps 1 and 2 of [`handle`].
    fn of(world: &World, event: &'e Event) -> Option<Self> {
        // Without profiles there is nothing to keep apart, and nothing a
        // user could choose to get out of a block.
        if handed_over(world.env) || world.config.profiles.is_empty() {
            return None;
        }
        let acted_on = matches!(
            event.kind,
            EventKind::SessionStart | EventKind::PromptSubmit | EventKind::PreToolUse
        );
        if !acted_on {
            return None;
        }
        let dir = resolved_dir(event.cwd.as_deref()?);
        Some(Self {
            client: event.client,
            kind: event.kind,
            session: event.session_id.as_deref().filter(|id| !id.is_empty()),
            cwd: paths::normalize(&dir),
            dir,
        })
    }

    /// The session as the store names it, when it has an id.
    fn session(&self) -> Option<(ClientKind, &'e str)> {
        self.session.map(|id| (self.client, id))
    }

    /// The same scene for a session that has no record to remember by. This
    /// is how an event is answered while the state cannot be used: nothing
    /// is looked up and nothing is written.
    fn without_memory(&self) -> Self {
        Self {
            client: self.client,
            kind: self.kind,
            session: None,
            dir: self.dir.clone(),
            cwd: self.cwd.clone(),
        }
    }
}

/// What a session has been told already, and whether it can be told
/// anything now, so that each notice is given once and where it is heard.
struct Told<'a> {
    /// The keys its record holds. `None` for a session without an id, which
    /// has no record.
    notified: Option<&'a [String]>,
    /// Whether the event is a session start.
    start: bool,
    /// Whether context given on this event reaches the assistant; see
    /// [`crate::clients::Client::takes_context`].
    heard: bool,
}

impl<'a> Told<'a> {
    /// What the session of `scene` was told, according to its `record`.
    fn of(world: &World, scene: &Scene, record: Option<&'a Session>) -> Self {
        let notified = record.map(|record| record.notified.as_slice());
        Self {
            notified: scene.session.map(|_| notified.unwrap_or_default()),
            start: scene.kind == EventKind::SessionStart,
            heard: (world.clients)(scene.client).takes_context(scene.kind),
        }
    }

    /// Whether the notice of this key is to be given now. On an event that
    /// takes no context nothing is: a notice said there would be lost and
    /// then remembered as given, so it stays due for the next event that
    /// takes it. A session that cannot remember is told on session start
    /// only, which happens once.
    fn due(&self, key: &str) -> bool {
        if !self.heard {
            return false;
        }
        match self.notified {
            Some(notified) => !notified.iter().any(|told| told == key),
            None => self.start,
        }
    }
}

/// The notices one hook answer is made of, with the keys to remember them by.
#[derive(Default)]
struct Notes {
    /// The lines, without their prefix.
    lines: Vec<String>,
    /// The keys of the notices that are among the lines.
    keys: Vec<String>,
}

impl Notes {
    /// Add the notice `text`, one line or several, unless the session was
    /// told already.
    fn once(&mut self, told: &Told, key: String, text: &str) {
        if told.due(&key) {
            self.lines.extend(text.split('\n').map(str::to_string));
            self.keys.push(key);
        }
    }

    /// The notices as what the hook answers.
    fn decision(self) -> Decision {
        if self.lines.is_empty() {
            Decision::nothing()
        } else {
            context(&self.lines)
        }
    }
}

/// Decide what a hook answers. The order matters: what can refuse comes first
/// and reads no usage.
///
/// 1. With [`DEPTH_ENV`] set, nothing: the session is a handed-over task and
///    was checked when it was started. Nothing either when the configuration
///    has no profile: there is nothing to keep apart then.
/// 2. An event without a working directory, and any event other than session
///    start, prompt and tool use, is answered with nothing.
/// 3. The profile is [`session_profile`] for the event's session and
///    directory; the pot is [`session_pot`]. Pins or a session record that
///    cannot be read, and a state directory that cannot be used, count as
///    no pin: the profile is then the one a rule gives, and without a rule
///    there is none, never the default one. Such a session is answered as
///    one that cannot remember.
/// 4. **No profile.** `ask`: on a prompt, `texts.ask` as context, with the
///    profile names joined by `, ` and the command `<program> profile set
///    <name> --client <client> --session <id>` (`--dir <cwd>` without a
///    session id). `block`, with the command `<program> profile set <name>
///    --dir <cwd>`: on tool use `texts.block` as a block; on a prompt the
///    same where the client can refuse a prompt
///    ([`crate::clients::Client::can_block`]), and `texts.block_notice` as
///    context where it cannot, because that prompt goes through and only
///    the tool calls after it are refused. `ignore`: nothing. Session start
///    is answered with nothing in all three.
/// 5. **Profile known, pot outside it**: a known pot that does not allow the
///    profile ([`SessionPot::Known`], `texts.mismatch`), or a session whose
///    pot cannot be told ([`SessionPot::Unidentified`], `texts.unknown_pot`).
///    A client without pots is never a mismatch. `warn`: context on the
///    first event that takes it, once per session, pot and profile. `block`:
///    a block on a prompt and on tool use. `ignore`: nothing. The pots a
///    text names as allowed are the ids of the profile's pots, joined by
///    `, `.
/// 6. Tool use ends here, with nothing.
/// 7. **The brief**, with `settings.brief`: on the first event that takes
///    context after the profile became known, once per session. It rests on
///    [`readings`] of the profile's pots with [`PROMPT_MAX_AGE_SECS`].
/// 8. **A prompt** updates the session record (pot, directory, last seen) and
///    then looks at the session's own pot only, through [`readings`] with
///    [`PROMPT_MAX_AGE_SECS`]: when a window has crossed a `warn_at` threshold
///    that this session was not told about, `texts.threshold` as context,
///    naming the next pot of the profile ([`crate::rank::best`] of the other
///    pots) from the stored readings. Of several thresholds a window has
///    crossed, the highest one counts.
/// 9. **A session start** then removes the session records of its client
///    that nobody touched for [`crate::store::SESSION_TTL_DAYS`], and the
///    temporary files a killed writer left next to them. This comes after
///    the answer is made, and its failure changes nothing.
///
/// A mismatch block is returned on a prompt whether or not the client can
/// refuse prompts; the adapter writes it as context where it cannot, so that
/// the assistant and the user learn why tool calls are refused.
///
/// The brief and a mismatch warning are context, and context reaches the
/// assistant on some events only: which, the adapter says
/// ([`crate::clients::Client::takes_context`]). On an event that takes none
/// they are neither given nor remembered as given, so they stay due and go
/// out with the next prompt.
///
/// Given notices are remembered in the session record under the keys `brief`,
/// `mismatch/<profile>/<pot id or none>` and
/// `warn/<pot id>/<window>/<reset time>/<threshold>`, the newest
/// [`MAX_NOTIFIED`] of them. The window is written as
/// [`crate::store::safe_name`] makes it, so that a name a client invented
/// cannot grow the record. A notice is remembered after its text is made, so
/// that a hook that is stopped while it reads usage gives it the next time.
/// Without a session id nothing can be remembered: the brief and a mismatch
/// warning are then given on session start only, and threshold notices not at
/// all. A record that cannot be written never changes the decision.
///
/// Context is one line per notice, the brief being up to four, each starting
/// with `[tokendealer] `, joined with a newline. A block starts with
/// `tokendealer: `. A control character in a line is written as a space.
/// `<cwd>` is written in [`crate::paths::normalize`]d form as
/// [`crate::install::shown_word`] makes it a word of a command line, so that
/// a directory name cannot become a command when the line is pasted into a
/// shell. `<id>` is written as [`crate::store::safe_name`] makes it, which
/// names the same record. Nothing in a record, a block or a context ever
/// contains text from the prompt.
pub fn handle(world: &World, event: &Event) -> Decision {
    let Some(scene) = Scene::of(world, event) else {
        return Decision::nothing();
    };
    let decision = decide(world, &scene);
    if scene.kind == EventKind::SessionStart {
        forget_old_sessions(world, scene.client);
    }
    decision
}

/// Steps 3 to 8 of [`handle`]: what the session of `scene` is told.
fn decide(world: &World, scene: &Scene) -> Decision {
    match profile_in(world, scene.session(), &scene.dir) {
        Ok((Some(profile), record)) => with_profile(world, scene, &profile, record.as_ref()),
        Ok((None, _)) => without_profile(world, scene),
        // State that cannot be read may hold the pin that says "work", so it
        // must not fall through to a default that says "private". A rule
        // needs no state and still answers: it would beat any pin.
        Err(_) => match ruled(world, &scene.dir) {
            Some(profile) => with_profile(world, &scene.without_memory(), &profile, None),
            None => without_profile(world, scene),
        },
    }
}

/// Step 9 of [`handle`]: remove the session records of `client` that nobody
/// touched for [`store::SESSION_TTL_DAYS`], and stale temporary files with
/// them. One listing of one directory, once per session; what cannot be
/// removed now is tried again by the next session.
///
/// How long a record lay untouched is read off its file, so the age is
/// measured on the clock that dates files, the system's, and not on
/// `world.now`, which a caller may have set.
fn forget_old_sessions(world: &World, client: ClientKind) {
    let ttl_secs = store::SESSION_TTL_DAYS.saturating_mul(86_400);
    let older_than = time::now().saturating_sub(ttl_secs);
    let _ = world.store.sweep(&store::sessions_dir(client), older_than);
}

/// Step 4 of [`handle`]: what a session without a profile is told.
fn without_profile(world: &World, scene: &Scene) -> Decision {
    let settings = &world.config.settings;
    let profiles = profile_names(world.config);
    let dir = install::shown_word(&scene.cwd, cfg!(windows));
    match (settings.unknown_profile, scene.kind) {
        (UnknownProfile::Ask, EventKind::PromptSubmit) => {
            let command = pin_command(world, scene, &dir);
            let values = [("profiles", profiles.as_str()), ("command", &command)];
            context(&[said(&settings.texts.ask, &values)])
        }
        (UnknownProfile::Block, EventKind::PromptSubmit | EventKind::PreToolUse) => {
            let command = format!("{} profile set <name> --dir {dir}", world.program);
            let values = [
                ("cwd", dir.as_str()),
                ("profiles", &profiles),
                ("command", &command),
            ];
            refusal_for_want_of_a_profile(world, scene, &values)
        }
        _ => Decision::nothing(),
    }
}

/// What `block` answers an event of a session without a profile, with the
/// `values` its texts are filled with. An event the client can refuse is
/// refused with `texts.block`. A prompt it cannot refuse goes through, so
/// saying "this is refused" there would be wrong; `texts.block_notice` says
/// instead what happens to the tool calls that follow.
fn refusal_for_want_of_a_profile(
    world: &World,
    scene: &Scene,
    values: &[(&str, &str)],
) -> Decision {
    let texts = &world.config.settings.texts;
    if (world.clients)(scene.client).can_block(scene.kind) {
        block(&said(&texts.block, values))
    } else {
        context(&[said(&texts.block_notice, values)])
    }
}

/// The command that records the user's answer to `texts.ask`: a pin on the
/// session where it has an id, else on its directory.
fn pin_command(world: &World, scene: &Scene, dir: &str) -> String {
    let program = world.program;
    match scene.session {
        // The id comes from the client and ends up in a command line. Its
        // safe name is made of characters no shell acts on, and it is the
        // name the record is stored under anyway.
        Some(id) => format!(
            "{program} profile set <name> --client {} --session {}",
            scene.client,
            store::safe_name(id)
        ),
        None => format!("{program} profile set <name> --dir {dir}"),
    }
}

/// Steps 5 to 8 of [`handle`]: what a session with a profile is told.
fn with_profile(
    world: &World,
    scene: &Scene,
    profile: &Resolved,
    record: Option<&Session>,
) -> Decision {
    let told = Told::of(world, scene, record);
    let pot = session_pot(world, scene.client);
    let mut notes = Notes::default();
    // The text ranks the profile's pots from stored readings, so it is only
    // put together when it will be used: for a refusal, or for a warning
    // that is still due. A session that was warned reads nothing more.
    let key = mismatch_key(&profile.profile, pot.pot());
    let mode = world.config.settings.on_mismatch;
    let refusing = mode == OnMismatch::Block
        && matches!(scene.kind, EventKind::PromptSubmit | EventKind::PreToolUse);
    let warning = mode == OnMismatch::Warn && told.due(&key);
    if (refusing || warning)
        && let Some(text) = outside_text(world, scene.client, profile, pot)
    {
        if refusing {
            return block(&text);
        }
        // Whether the event takes a warning is `told`'s to say.
        notes.once(&told, key, &text);
    }
    if scene.kind == EventKind::PreToolUse {
        return Decision::nothing();
    }
    if scene.kind == EventKind::PromptSubmit {
        record_prompt(world, scene, pot.pot());
    }
    usage_notices(world, scene, profile, pot.pot(), &told, &mut notes);
    remember(world, scene, &notes.keys);
    notes.decision()
}

/// Whether a session that draws from `pot` runs outside `profile`: its pot
/// is known and does not allow the profile, or its client has pots and none
/// of them fits the session. A client without pots is never outside. This is
/// the one statement of step 5 of [`handle`]; the status line and `status`
/// mark a mismatch by it as well.
pub(crate) fn is_outside(profile: &Resolved, pot: SessionPot) -> bool {
    match pot {
        SessionPot::Known(pot) => !pot.allows(&profile.profile),
        SessionPot::Unidentified => true,
        SessionPot::NoPots => false,
    }
}

/// What is said about a session whose pot is outside its profile, or `None`
/// when [`is_outside`] says it is not.
fn outside_text(
    world: &World,
    client: ClientKind,
    profile: &Resolved,
    pot: SessionPot,
) -> Option<String> {
    if !is_outside(profile, pot) {
        return None;
    }
    let texts = &world.config.settings.texts;
    let because = profile.because();
    // Best first, judged on stored readings, so that the list says where to
    // turn and not only what the configuration holds.
    let pots = world.config.pots_for(&profile.profile);
    let stored: BTreeMap<String, Reading> = pots
        .iter()
        .filter_map(|pot| Some((pot.id.clone(), stored_reading(world, pot)?)))
        .collect();
    let ranked = rank::rank(&pots, &stored, world.now);
    let in_order: Vec<&Pot> = ranked.iter().map(|entry| entry.pot).collect();
    let allowed = pot_ids(&in_order);
    let mut values = vec![
        ("profile", profile.profile.as_str()),
        ("because", &because),
        ("allowed", &allowed),
    ];
    // A session that is outside its profile has a pot of its own or none
    // that can be told; each has its own text.
    Some(match pot.pot() {
        Some(pot) => {
            values.push(("pot", &pot.id));
            said(&texts.mismatch, &values)
        }
        None => {
            values.push(("client", client.as_str()));
            said(&texts.unknown_pot, &values)
        }
    })
}

/// The key under which a mismatch warning is remembered: once per profile and
/// pot, so that a session that moves to another profile is told again.
fn mismatch_key(profile: &str, pot: Option<&Pot>) -> String {
    let pot = pot.map_or(NONE, |pot| pot.id.as_str());
    format!("mismatch/{profile}/{pot}")
}

/// Write down what a prompt shows about its session: the pot it draws from,
/// where it works and that it is alive. `run` and the pin commands read this.
/// A record that cannot be written is not worth losing the prompt over.
fn record_prompt(world: &World, scene: &Scene, pot: Option<&Pot>) {
    let Some((client, id)) = scene.session() else {
        return;
    };
    let _ = world.store.update_session(client, id, |record| {
        record.pot = pot.map(|pot| pot.id.clone());
        record.cwd = Some(scene.cwd.clone());
        record.last_seen = world.now;
    });
}

/// Steps 7 and 8 of [`handle`]: the notices that need usage. Usage is read
/// here and nowhere before, and only for the pots a due notice is about.
fn usage_notices(
    world: &World,
    scene: &Scene,
    profile: &Resolved,
    own: Option<&Pot>,
    told: &Told,
    notes: &mut Notes,
) {
    let pots = world.config.pots_for(&profile.profile);
    let brief_due = world.config.settings.brief && told.due(BRIEF_KEY);
    // A threshold is a matter of a prompt, and of a session that can
    // remember what it was told.
    let prompt = scene.kind == EventKind::PromptSubmit && scene.session.is_some();
    let watched = own.filter(|_| prompt);
    let wanted = if brief_due {
        with_own(&pots, own)
    } else {
        watched.into_iter().collect()
    };
    let readings = readings(world, &wanted, PROMPT_MAX_AGE_SECS);
    if brief_due {
        let ranked = rank::rank(&pots, &readings, world.now);
        let text = brief(world, profile, own, &ranked, &readings);
        notes.once(told, BRIEF_KEY.to_string(), &text);
    }
    if let Some(own) = watched {
        let reading = readings.get(&own.id);
        for (key, line) in threshold_notices(world, profile, own, reading, told) {
            notes.once(told, key, &line);
        }
    }
}

/// `pots` and the session's own pot, which is not among them when the
/// session runs on a pot outside its profile.
pub(crate) fn with_own<'a>(pots: &[&'a Pot], own: Option<&'a Pot>) -> Vec<&'a Pot> {
    let missing = own.filter(|own| !pots.iter().any(|pot| pot.id == own.id));
    pots.iter().copied().chain(missing).collect()
}

/// The threshold notices a prompt owes its session: one for each window of
/// its own pot that has crossed a threshold the session was not told about,
/// as the key to remember and the line to say.
fn threshold_notices(
    world: &World,
    profile: &Resolved,
    own: &Pot,
    reading: Option<&Reading>,
    told: &Told,
) -> Vec<(String, String)> {
    let warn_at = &world.config.settings.warn_at;
    let windows = reading.into_iter().flat_map(|reading| &reading.windows);
    let due: Vec<(&Window, String)> = windows
        .filter_map(|window| {
            let threshold = crossed(window, warn_at, world.now)?;
            Some((window, threshold_key(own, window, threshold)))
        })
        .filter(|(_, key)| told.due(key))
        .collect();
    if due.is_empty() {
        return Vec::new();
    }
    // Naming the next best pot reads the stored readings of the profile's
    // other pots, so it is done only when there is something to say.
    let next = next_best(world, &profile.profile, own);
    due.into_iter()
        .map(|(window, key)| (key, threshold_line(world, own, window, &next)))
        .collect()
}

/// The highest `warn_at` threshold a window has reached at `now`, if any.
/// The highest one counts, so that a pot found at 96% is mentioned once and
/// not once per threshold on the way there.
fn crossed(window: &Window, warn_at: &[u8], now: Unix) -> Option<u8> {
    let used_percent = used(window, now) * 100.0;
    warn_at
        .iter()
        .copied()
        .filter(|threshold| used_percent >= f64::from(*threshold) - ROUNDING)
        .max()
}

/// The share of a window that is used at `now`, between 0.0 and 1.0. It is
/// derived from [`Window::left`], so that a window whose reset has passed
/// counts as untouched here as it does in the ranking.
fn used(window: &Window, now: Unix) -> f64 {
    1.0 - window.left(now)
}

/// The key under which a threshold notice is remembered. The reset time is
/// part of it, so that the same threshold is mentioned again in the next
/// window.
fn threshold_key(own: &Pot, window: &Window, threshold: u8) -> String {
    let reset = window
        .resets_at
        .map_or_else(|| NONE.to_string(), |reset| reset.to_string());
    let name = store::safe_name(&window.name);
    format!("warn/{}/{name}/{reset}/{threshold}", own.id)
}

/// `texts.threshold` for one window of the session's own pot.
fn threshold_line(world: &World, own: &Pot, window: &Window, next: &str) -> String {
    let percent = render::percent(used(window, world.now));
    // A window whose reset has passed counts as untouched and crosses no
    // threshold, so a reset that is known lies ahead.
    let reset = window
        .resets_at
        .map(|reset| reset.saturating_sub(world.now))
        .map_or_else(|| UNKNOWN_RESET.to_string(), time::human_duration);
    let values = [
        ("pot", own.id.as_str()),
        // The text puts its own percent sign behind the number.
        ("percent", percent.trim_end_matches('%')),
        ("window", &window.name),
        ("reset", &reset),
        ("next", next),
    ];
    said(&world.config.settings.texts.threshold, &values)
}

/// The next pot of `profile` for a session whose own pot runs low: the
/// first usable one of the others in ranked order ([`crate::rank::best`],
/// the rule `tokendealer next` and the status line go by), as
/// [`crate::render::pot_summary`] writes it, judged on stored readings alone.
/// It names the subscription to turn to, not where `run` would send a task.
fn next_best(world: &World, profile: &str, own: &Pot) -> String {
    let others: Vec<&Pot> = world
        .config
        .pots_for(profile)
        .into_iter()
        .filter(|pot| pot.id != own.id)
        .collect();
    let stored: BTreeMap<String, Reading> = others
        .iter()
        .filter_map(|pot| Some((pot.id.clone(), stored_reading(world, pot)?)))
        .collect();
    let ranked = rank::rank(&others, &stored, world.now);
    rank::best(&ranked).map_or_else(
        || NONE.to_string(),
        |best| render::pot_summary(best, world.now),
    )
}

/// Remember the notices that were given, the newest [`MAX_NOTIFIED`] of them.
/// Without a session id there is no record to hold them, and a record that
/// cannot be written only means a notice is given a second time.
fn remember(world: &World, scene: &Scene, keys: &[String]) {
    let Some((client, id)) = scene.session().filter(|_| !keys.is_empty()) else {
        return;
    };
    let _ = world.store.update_session(client, id, |record| {
        note_keys(&mut record.notified, keys);
    });
}

/// Add `keys` to the notices a record holds, each once, and drop the oldest
/// ones beyond [`MAX_NOTIFIED`].
fn note_keys(notified: &mut Vec<String>, keys: &[String]) {
    for key in keys {
        if !notified.contains(key) {
            notified.push(key.clone());
        }
    }
    let excess = notified.len().saturating_sub(MAX_NOTIFIED);
    notified.drain(..excess);
}

/// A configured text with its values filled in, as one line: a remote, a
/// directory or a window name is not our text, and it must not be able to
/// start a line of its own in what the assistant reads.
fn said(text: &str, values: &[(&str, &str)]) -> String {
    render::printable(&config::fill(text, values))
}

/// Lines as the context a hook answers with.
fn context(lines: &[String]) -> Decision {
    let lines: Vec<String> = lines
        .iter()
        .map(|line| format!("{CONTEXT_PREFIX}{line}"))
        .collect();
    Decision {
        block: None,
        context: Some(lines.join("\n")),
    }
}

/// A refusal with its reason.
fn block(reason: &str) -> Decision {
    Decision {
        block: Some(format!("{BLOCK_PREFIX}{}", render::printable(reason))),
        context: None,
    }
}

/// The names of the configured profiles, as a text lists them.
fn profile_names(config: &Config) -> String {
    let names: Vec<&str> = config
        .profiles
        .iter()
        .map(|profile| profile.name.as_str())
        .collect();
    names.join(", ")
}

/// The ids of `pots`, as a text or a message lists them; `none` without
/// pots.
pub(crate) fn pot_ids(pots: &[&Pot]) -> String {
    if pots.is_empty() {
        return NONE.to_string();
    }
    let ids: Vec<&str> = pots.iter().map(|pot| pot.id.as_str()).collect();
    ids.join(", ")
}

/// The overview a session opens with, at most four lines:
///
/// 1. `Profile work (remote git.example.com/team/repo matches git.example.com/*).`
/// 2. `This session draws from claude-private: 5h 66% left, 7d 39% left.`, or
///    without the windows when there is no reading; left out without a pot.
/// 3. `Pots for work, best first: kiro-work (98% left, resets in 3d 2h); claude-work (metered).`
///    with each pot written by [`crate::render::pot_summary`]; left out when
///    the profile has no pots.
/// 4. `texts.handover`, when a task that names no pot would go to another
///    pot than the session's own ([`crate::exec::handover_pot`], the rule
///    `run` goes by, on the readings given here) and that pot stands before
///    the session's own in `ranked`.
///
/// A control character in a line is written as a space, so that four lines
/// stay four.
pub fn brief(
    world: &World,
    profile: &Resolved,
    own: Option<&Pot>,
    ranked: &[Ranked],
    readings: &BTreeMap<String, Reading>,
) -> String {
    let lines = [
        Some(format!(
            "Profile {} ({}).",
            profile.profile,
            profile.because()
        )),
        own.map(|pot| own_line(pot, readings.get(&pot.id), world.now)),
        (!ranked.is_empty()).then(|| ranked_line(&profile.profile, ranked, world.now)),
        handover_line(world, profile, own, ranked, readings),
    ];
    let lines = lines.iter().flatten().map(|line| render::printable(line));
    lines.collect::<Vec<String>>().join("\n")
}

/// The second line of the brief: the session's own pot and what each of its
/// windows has left.
fn own_line(pot: &Pot, reading: Option<&Reading>, now: Unix) -> String {
    let windows = reading.into_iter().flat_map(|reading| &reading.windows);
    let shares: Vec<String> = windows
        .map(|window| format!("{} {} left", window.name, render::percent(window.left(now))))
        .collect();
    if shares.is_empty() {
        format!("This session draws from {}.", pot.id)
    } else {
        format!("This session draws from {}: {}.", pot.id, shares.join(", "))
    }
}

/// The third line of the brief: the pots of the profile in the order to use
/// them.
fn ranked_line(profile: &str, ranked: &[Ranked], now: Unix) -> String {
    let pots: Vec<String> = ranked
        .iter()
        .map(|entry| render::pot_summary(entry, now))
        .collect();
    format!("Pots for {profile}, best first: {}.", pots.join("; "))
}

/// The last line of the brief: where a task can go instead.
///
/// The pot it names is the one `run` would take for a task that names none,
/// by the one rule for that ([`crate::exec::handover_pot`]): an executor,
/// flat unless `settings.run_metered` is on, its client on `PATH`, usable on
/// the readings the brief has, and its `require` entries holding. So the
/// line never sends the assistant to a command that would be refused.
///
/// `None` when there is no such pot, when it is the session's own, and when
/// the session's own pot stands before it in `ranked`: then staying is the
/// better choice.
fn handover_line(
    world: &World,
    profile: &Resolved,
    own: Option<&Pot>,
    ranked: &[Ranked],
    readings: &BTreeMap<String, Reading>,
) -> Option<String> {
    let stored = |_: &[&Pot]| readings.clone();
    let find = process::find_program;
    let next = exec::handover_pot(world, &profile.profile, find, stored).ok()?;
    let place = |pot: &Pot| ranked.iter().position(|entry| entry.pot.id == pot.id);
    // A session on a pot outside its profile has no place among `ranked`,
    // and so nothing to stay on.
    let places = own.and_then(place).zip(place(next));
    if places.is_some_and(|(own, next)| own <= next) {
        return None;
    }
    let values = [("next", next.id.as_str()), ("program", world.program)];
    Some(config::fill(&world.config.settings.texts.handover, &values))
}

/// Pin `profile` to a directory. The profile must exist. The directory is
/// passed through [`crate::paths::resolve_dir`] and stored in
/// [`crate::paths::normalize`]d form. When a rule already gives the directory
/// another profile the pin is refused with [`crate::Error::Policy`] naming the
/// rule: a pin only answers where no rule does.
pub fn pin_dir(world: &World, dir: &Path, profile: &str) -> Result<()> {
    require_profile(world.config, profile)?;
    let dir = resolved_dir(dir);
    refuse_against_rule(world, &dir, profile)?;
    let key = paths::normalize(&dir);
    world.store.update_pins(|pins| {
        // On Windows one directory has more than one spelling; an older pin
        // in another one would otherwise stay and answer as well.
        pins.dirs
            .retain(|pinned, _| !paths::same_dir(pinned, &key, cfg!(windows)));
        pins.dirs.insert(key, profile.to_string());
    })
}

/// Remove the pin of a directory. Returns whether there was one.
pub fn unpin_dir(world: &World, dir: &Path) -> Result<bool> {
    let key = paths::normalize(&resolved_dir(dir));
    world.store.update_pins(|pins| {
        let before = pins.dirs.len();
        pins.dirs
            .retain(|pinned, _| !paths::same_dir(pinned, &key, cfg!(windows)));
        pins.dirs.len() < before
    })
}

/// Pin `profile` to a client session. The profile must exist. When the
/// directory in the session's record already has another profile by a rule,
/// the pin is refused with [`crate::Error::Policy`] naming the rule.
pub fn pin_session(
    world: &World,
    client: ClientKind,
    session_id: &str,
    profile: &str,
) -> Result<()> {
    require_profile(world.config, profile)?;
    let record = world.store.session(client, session_id)?;
    if let Some(cwd) = record.and_then(|record| record.cwd) {
        refuse_against_rule(world, &resolved_dir(Path::new(&cwd)), profile)?;
    }
    world.store.update_session(client, session_id, |record| {
        record.pinned_profile = Some(profile.to_string());
    })
}

/// Take the pin of a client session back. Returns whether there was one.
///
/// Only the pin goes. The record stays with what else it holds: the pot the
/// session was seen on, its directory, and the notices already given, which
/// must not be given a second time. A session without a record, or with one
/// that holds no pin, is left as it is; no record is made to say "no pin".
pub fn unpin_session(world: &World, client: ClientKind, session_id: &str) -> Result<bool> {
    let record = world.store.session(client, session_id)?;
    if record.is_none_or(|record| record.pinned_profile.is_none()) {
        return Ok(false);
    }
    world.store.update_session(client, session_id, |record| {
        record.pinned_profile.take().is_some()
    })
}

/// Refuse a pin of `profile` where a rule gives the resolved directory `dir`
/// another profile. Such a pin would never be looked at, and whoever set it
/// would believe it had moved the directory.
fn refuse_against_rule(world: &World, dir: &Path, profile: &str) -> Result<()> {
    match ruled(world, dir) {
        Some(rule) if rule.profile != profile => Err(Error::Policy(format!(
            "{} gives {} the profile {}, and a pin only answers where no rule does; \
             change the rule in the configuration if the directory belongs elsewhere",
            source_name(&rule.source),
            paths::normalize(dir),
            rule.profile
        ))),
        _ => Ok(()),
    }
}

/// Where a profile comes from, for an error message. Unlike
/// [`Resolved::because`] it names the rule and not the remote the rule
/// matched: a remote is read from a repository, and what is read from a file
/// stays out of error messages.
pub(crate) fn source_name(source: &Source) -> String {
    match source {
        Source::Remote { pattern, .. } => format!("the remotes rule {pattern:?}"),
        Source::Path { pattern } => format!("the paths rule {pattern:?}"),
        Source::SessionPin => "the pin of the session".to_string(),
        Source::DirPin(_) => "a pin on the directory".to_string(),
        Source::Default => "settings.default_profile".to_string(),
    }
}

/// Check that `config` names `profile`; [`crate::Error::Usage`] with the list
/// of profiles otherwise.
pub fn require_profile(config: &Config, profile: &str) -> Result<()> {
    if config.has_profile(profile) {
        return Ok(());
    }
    Err(Error::Usage(format!(
        "{profile:?} is not a profile; the configured profiles are: {}",
        profile_names(config)
    )))
}

/// An invented machine for the tests of this module and of [`crate::exec`]:
/// stand-ins for the clients, and a home and a state directory in a tempdir.
#[cfg(test)]
pub(crate) mod fixtures {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::{Path, PathBuf};

    use tempfile::TempDir;

    use super::{DEPTH_ENV, World};
    use crate::clients::{
        self, Client, ClientKind, Decision, Event, EventKind, ExecPlan, FilePlan, HookOutput,
        RunMode, SourceCtx,
    };
    use crate::config::{Config, Pot};
    use crate::error::{Error, Result};
    use crate::paths::{self, Dirs, Env};
    use crate::quota::{Reading, Window};
    use crate::store::Store;
    use crate::time::Unix;

    /// The instant the tests call "now"; any value far from zero will do.
    pub(crate) const NOW: Unix = 1_800_000_000;

    /// How the program is named in the commands it shows.
    pub(crate) const PROGRAM: &str = "tokendealer";

    /// The variable that moves the directory of the stand-in for Claude Code.
    pub(crate) const CLAUDE_DIR_ENV: &str = "EXAMPLE_CLAUDE_DIR";

    /// The variable that names a session of the stand-in for Claude Code.
    pub(crate) const CLAUDE_SESSION_ENV: &str = "EXAMPLE_CLAUDE_SESSION";

    /// An account variable of the stand-in for Claude Code.
    pub(crate) const CLAUDE_ACCOUNT_ENV: &str = "EXAMPLE_CLAUDE_ACCOUNT";

    /// The variable that names a session of the stand-in for Kiro.
    pub(crate) const KIRO_SESSION_ENV: &str = "EXAMPLE_KIRO_SESSION";

    /// The account variable of the stand-in for Kiro.
    pub(crate) const KIRO_ACCOUNT_ENV: &str = "EXAMPLE_KIRO_ACCOUNT";

    /// What the stand-in for Claude Code hands to the programs it starts,
    /// besides its session id.
    pub(crate) const CLAUDE_EXTRA_ENV: &str = "EXAMPLE_CLAUDE_CHANNEL";

    /// The variable of the stand-in for Copilot that lifts the limits of a
    /// mode.
    pub(crate) const COPILOT_ALLOW_ENV: &str = "EXAMPLE_COPILOT_ALLOW";

    /// The account variable of the stand-in for Copilot.
    pub(crate) const COPILOT_ACCOUNT_ENV: &str = "EXAMPLE_COPILOT_ACCOUNT";

    /// A variable every stand-in sets in the plans it makes.
    pub(crate) const ADAPTER_ENV: &str = "EXAMPLE_SET_BY";

    /// A variable every stand-in removes in the plans it makes.
    pub(crate) const ADAPTER_REMOVES: &str = "EXAMPLE_REMOVED_BY_ADAPTER";

    /// Where the stand-in for Claude Code keeps its files, below the home
    /// directory, unless [`CLAUDE_DIR_ENV`] or a pot says otherwise.
    const CLAUDE_DIR: &str = ".example-claude";

    /// The directory below the home directory in which a test tells the
    /// stand-ins what usage to report.
    const USAGE_DIR: &str = "example-usage";

    /// What a usage file holds when the stand-in is to fail.
    const BROKEN: &str = "broken";

    /// Two profiles as a user would write them, the stricter one first.
    pub(crate) const PROFILES: &str = r#"
[[profile]]
name = "work"
remotes = ["git.example.com/*"]
paths = ["~/work/*"]

[[profile]]
name = "private"
paths = ["~/src/*"]
"#;

    /// A client whose answers are fixed, so that a test decides what a
    /// client is like.
    pub(crate) struct Fake {
        /// The client it stands in for.
        kind: ClientKind,
        /// Its program.
        program: &'static str,
        /// Its account variables.
        accounts: &'static [&'static str],
        /// The variable that names its sessions, if it has one.
        session: Option<&'static str>,
        /// The variable that moves its directory, if it has one.
        dir_env: Option<&'static str>,
        /// Whether it has a command that prints usage.
        usage_command: bool,
        /// Whether its hooks can refuse a prompt.
        refuses_prompts: bool,
        /// Whether what a hook says on session start reaches its assistant.
        context_on_start: bool,
    }

    /// Stands in for Claude Code: a session variable, and a directory
    /// variable that decides which pot a session draws from.
    static CLAUDE: Fake = Fake {
        kind: ClientKind::ClaudeCode,
        program: "example-claude",
        accounts: &[CLAUDE_ACCOUNT_ENV, CLAUDE_DIR_ENV],
        session: Some(CLAUDE_SESSION_ENV),
        dir_env: Some(CLAUDE_DIR_ENV),
        usage_command: false,
        refuses_prompts: true,
        context_on_start: true,
    };

    /// Stands in for Kiro: a session variable and one directory for all.
    /// Its hooks cannot refuse a prompt.
    static KIRO: Fake = Fake {
        kind: ClientKind::Kiro,
        program: "example-kiro",
        accounts: &[KIRO_ACCOUNT_ENV],
        session: Some(KIRO_SESSION_ENV),
        dir_env: None,
        usage_command: false,
        refuses_prompts: false,
        context_on_start: true,
    };

    /// Stands in for Copilot: no session variable, and a usage command. Its
    /// hooks cannot refuse a prompt, and what they say on session start
    /// reaches nobody.
    static COPILOT: Fake = Fake {
        kind: ClientKind::Copilot,
        program: "example-copilot",
        accounts: &[COPILOT_ACCOUNT_ENV],
        session: None,
        dir_env: None,
        usage_command: true,
        refuses_prompts: false,
        context_on_start: false,
    };

    /// The stand-in for a client; what a test puts into [`World::clients`].
    pub(crate) fn fakes(kind: ClientKind) -> &'static dyn Client {
        match kind {
            ClientKind::ClaudeCode => &CLAUDE,
            ClientKind::Kiro => &KIRO,
            ClientKind::Copilot => &COPILOT,
        }
    }

    impl Client for Fake {
        fn client_dirs(&self, _config: &Config, _home: &Path) -> Vec<PathBuf> {
            Vec::new()
        }

        fn kind(&self) -> ClientKind {
            self.kind
        }

        fn program(&self) -> &'static str {
            self.program
        }

        fn account_env(&self) -> &'static [&'static str] {
            self.accounts
        }

        fn session_env(&self) -> Option<&'static str> {
            self.session
        }

        /// Only the stand-in for Claude Code hands more than its id to the
        /// programs it starts, as the real one does.
        fn session_extras(&self) -> &'static [&'static str] {
            if self.kind == ClientKind::ClaudeCode {
                &[CLAUDE_EXTRA_ENV]
            } else {
                &[]
            }
        }

        /// Only the stand-in for Copilot has a variable that lifts a mode.
        fn mode_env(&self) -> &'static [&'static str] {
            if self.kind == ClientKind::Copilot {
                &[COPILOT_ALLOW_ENV]
            } else {
                &[]
            }
        }

        /// The directory variable the stand-in was given, if any.
        fn dir_env(&self) -> Option<&'static str> {
            self.dir_env
        }

        /// True without a directory variable; with one, when it names the
        /// pot's directory.
        fn owns_session(&self, pot: &Pot, env: Env, home: &Path) -> bool {
            let Some(variable) = self.dir_env() else {
                return true;
            };
            let session_dir = env(variable).map_or_else(|| home.join(CLAUDE_DIR), PathBuf::from);
            let pot_dir = clients::pot_home(pot, CLAUDE_DIR, home);
            paths::normalize(&session_dir) == paths::normalize(&pot_dir)
        }

        /// No test hands a payload to a stand-in.
        fn parse_event(&self, _event_arg: Option<&str>, _payload: &str) -> Result<Event> {
            Err(Error::Client("a stand-in reads no payload".to_string()))
        }

        /// A tool call always, and a prompt where the stand-in is one that
        /// refuses prompts.
        fn can_block(&self, kind: EventKind) -> bool {
            match kind {
                EventKind::PreToolUse => true,
                EventKind::PromptSubmit => self.refuses_prompts,
                _ => false,
            }
        }

        /// A prompt always, and a session start where the stand-in is one
        /// that hands it on.
        fn takes_context(&self, kind: EventKind) -> bool {
            match kind {
                EventKind::PromptSubmit => true,
                EventKind::SessionStart => self.context_on_start,
                _ => false,
            }
        }

        fn render(&self, _event: &Event, _decision: &Decision) -> HookOutput {
            HookOutput::default()
        }

        /// The reading a test left in [`USAGE_DIR`] for the pot, if any. Each
        /// call leaves a mark there that says how many bytes it was allowed.
        fn read_usage(&self, pot: &Pot, ctx: &SourceCtx) -> Result<Option<Reading>> {
            let dir = ctx.home.join(USAGE_DIR);
            fs::create_dir_all(&dir).map_err(|source| Error::io(&dir, source))?;
            let mark = dir.join(format!("{}.asked", pot.id));
            fs::write(&mark, format!("{:?}", ctx.max_bytes))
                .map_err(|source| Error::io(&mark, source))?;
            match fs::read_to_string(dir.join(format!("{}.json", pot.id))) {
                Ok(text) if text == BROKEN => Err(Error::Client("example failure".to_string())),
                Ok(text) => Ok(serde_json::from_str(&text).ok()),
                Err(_) => Ok(None),
            }
        }

        fn usage_command(&self, _pot: &Pot, _home: &Path) -> Option<ExecPlan> {
            self.usage_command.then(|| ExecPlan {
                program: self.program.to_string(),
                args: vec!["usage".to_string()],
                ..ExecPlan::default()
            })
        }

        fn absorb_usage(
            &self,
            _pot: &Pot,
            _output: &str,
            _ctx: &SourceCtx,
        ) -> Result<Option<Reading>> {
            Ok(None)
        }

        /// A plan that shows what it was given: the mode and the pot's
        /// arguments as arguments, the prompt on standard input. It sets
        /// [`ADAPTER_ENV`], and [`DEPTH_ENV`] to a value of its own, and
        /// removes [`ADAPTER_REMOVES`].
        fn exec_plan(&self, pot: &Pot, mode: RunMode, prompt: &str, home: &Path) -> ExecPlan {
            let mut args = vec![format!("--mode={mode:?}")];
            args.extend(clients::pot_args(pot, home));
            let env = [(ADAPTER_ENV, "adapter"), (DEPTH_ENV, "9")];
            ExecPlan {
                program: self.program.to_string(),
                args,
                stdin: Some(prompt.to_string()),
                env: env
                    .into_iter()
                    .map(|(name, value)| (name.to_string(), value.to_string()))
                    .collect(),
                env_remove: vec![ADAPTER_REMOVES.to_string()],
                env_keep: Vec::new(),
            }
        }

        fn install_plan(
            &self,
            _config: &Config,
            _exe: &Path,
            _home: &Path,
            _remove: bool,
        ) -> Result<Vec<FilePlan>> {
            Ok(Vec::new())
        }
    }

    /// A machine with a home directory, a state directory, an environment
    /// and a clock, all of them the test's own.
    pub(crate) struct Machine {
        /// The configuration, parsed from text as a user would write it.
        pub(crate) config: Config,
        /// Where things are; everything lies in the tempdir.
        pub(crate) dirs: Dirs,
        /// The state directory.
        pub(crate) store: Store,
        /// The environment a hook or a command would see.
        pub(crate) env: BTreeMap<String, String>,
        /// How many bytes of client logs may be read.
        pub(crate) max_bytes: Option<u64>,
        /// The current time.
        pub(crate) now: Unix,
        /// Keeps the tempdir until the machine is dropped.
        _tempdir: TempDir,
    }

    impl Machine {
        /// A machine whose configuration has these lines under `[settings]`,
        /// the [`PROFILES`], and these pots.
        pub(crate) fn new(settings: &str, pots: &str) -> Self {
            let text = format!("version = 1\n[settings]\n{settings}\n{PROFILES}\n{pots}");
            let tempdir = tempfile::tempdir().unwrap();
            let home = tempdir.path().join("home");
            fs::create_dir_all(&home).unwrap();
            let dirs = Dirs {
                home,
                config_file: tempdir.path().join("config.toml"),
                state_dir: tempdir.path().join("state"),
            };
            Self {
                config: Config::parse(&text).unwrap(),
                store: Store::open(&dirs.state_dir).unwrap(),
                dirs,
                env: BTreeMap::new(),
                max_bytes: None,
                now: NOW,
                _tempdir: tempdir,
            }
        }

        /// Set a variable in the machine's environment.
        pub(crate) fn set(&mut self, name: &str, value: &str) {
            self.env.insert(name.to_string(), value.to_string());
        }

        /// Put the program of every stand-in on the machine's `PATH`: an
        /// empty file that a lookup takes for a program and nobody starts.
        pub(crate) fn install_clients(&mut self) {
            let bin = self.dir("bin");
            for kind in ClientKind::ALL {
                let name = fakes(kind).program();
                // Windows starts no file without an extension.
                let extension = if cfg!(windows) { ".exe" } else { "" };
                let file = bin.join(format!("{name}{extension}"));
                fs::write(&file, "").unwrap();
                make_runnable(&file);
            }
            self.set("PATH", &bin.to_string_lossy());
        }

        /// A directory below the home directory, created if need be.
        pub(crate) fn dir(&self, below_home: &str) -> PathBuf {
            let dir = self.dirs.home.join(below_home);
            fs::create_dir_all(&dir).unwrap();
            dir
        }

        /// Run `act` in the world of this machine.
        pub(crate) fn with<R>(&self, act: impl FnOnce(&World) -> R) -> R {
            let env = |name: &str| self.env.get(name).cloned();
            let world = World {
                config: &self.config,
                store: &self.store,
                dirs: &self.dirs,
                env: &env,
                clients: fakes,
                program: PROGRAM,
                max_bytes: self.max_bytes,
                now: self.now,
            };
            act(&world)
        }

        /// Let the stand-in report this reading when it is asked for the
        /// usage of this pot.
        pub(crate) fn client_says(&self, pot_id: &str, reading: &Reading) {
            let text = serde_json::to_string(reading).unwrap();
            self.write_usage(pot_id, &text);
        }

        /// Let the stand-in fail when it is asked for the usage of this pot.
        pub(crate) fn client_fails(&self, pot_id: &str) {
            self.write_usage(pot_id, BROKEN);
        }

        /// What the stand-in was allowed to read when it was last asked for
        /// the usage of this pot; `None` when it was never asked.
        pub(crate) fn asked(&self, pot_id: &str) -> Option<String> {
            let mark = self
                .dirs
                .home
                .join(USAGE_DIR)
                .join(format!("{pot_id}.asked"));
            fs::read_to_string(mark).ok()
        }

        /// Put `text` where the stand-in looks for the usage of a pot.
        fn write_usage(&self, pot_id: &str, text: &str) {
            let dir = self.dir(USAGE_DIR);
            fs::write(dir.join(format!("{pot_id}.json")), text).unwrap();
        }
    }

    /// Give a file the execute bits a lookup on `PATH` asks for.
    #[cfg(unix)]
    fn make_runnable(file: &Path) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Give a file what a lookup on `PATH` asks for. Without execute bits
    /// that is nothing.
    #[cfg(not(unix))]
    fn make_runnable(_file: &Path) {}

    /// A window that has used `used` and resets `resets_in` seconds after
    /// [`NOW`].
    pub(crate) fn window(name: &str, used: f64, resets_in: i64) -> Window {
        Window {
            name: name.to_string(),
            used,
            resets_at: Some(NOW + resets_in),
            length_secs: None,
            detail: None,
        }
    }

    /// A reading for `pot_id` with these windows, taken `age` seconds before
    /// [`NOW`].
    pub(crate) fn reading(pot_id: &str, age: i64, windows: Vec<Window>) -> Reading {
        Reading {
            pot: pot_id.to_string(),
            observed_at: NOW - age,
            source: "example-logs".to_string(),
            estimate: false,
            windows,
            note: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::fixtures::{
        CLAUDE_DIR_ENV, CLAUDE_SESSION_ENV, KIRO_SESSION_ENV, Machine, NOW, reading, window,
    };
    use super::*;

    /// The pots of the invented user: one flat pot for work, and two pots of
    /// one client that a variable tells apart.
    const POTS: &str = r#"
[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]

[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]
when_env = { EXAMPLE_BACKEND = "" }

[[pot]]
id = "claude-work"
client = "claude-code"
profiles = ["work"]
cost = "metered"
when_env = { EXAMPLE_BACKEND = "1" }
"#;

    /// The variable that tells the two pots of the Claude stand-in apart.
    const BACKEND: &str = "EXAMPLE_BACKEND";

    /// The id of the session the events come from.
    const SESSION: &str = "example-session-1";

    /// The home directory of the invented user, for rules that are checked
    /// on text alone.
    const HOME: &str = "/home/example-user";

    /// Three days and two hours in seconds, which reads `3d 2h`.
    const IN_3D_2H: i64 = 3 * 86_400 + 2 * 3_600;

    /// An age in seconds beyond [`PROMPT_MAX_AGE_SECS`]: a reading this old
    /// makes every prompt ask the client again.
    const STALE: i64 = 2 * PROMPT_MAX_AGE_SECS;

    /// What a Kiro session in `~/work/repo` is told when nothing is known
    /// about any pot yet.
    const KIRO_BRIEF: &str = "\
[tokendealer] Profile work (directory matches ~/work/*).
[tokendealer] This session draws from kiro-work.
[tokendealer] Pots for work, best first: kiro-work (nothing known yet); claude-work (metered).";

    /// A machine with the [`POTS`] and default settings.
    fn machine() -> Machine {
        Machine::new("", POTS)
    }

    /// A machine with the [`POTS`] and these lines under `[settings]`.
    fn machine_with(settings: &str) -> Machine {
        Machine::new(settings, POTS)
    }

    /// An event of the session [`SESSION`] in `cwd`.
    fn event(client: ClientKind, kind: EventKind, cwd: &Path) -> Event {
        Event {
            client,
            kind,
            session_id: Some(SESSION.to_string()),
            cwd: Some(cwd.to_path_buf()),
        }
    }

    /// The same event from a session whose client sent no id.
    fn without_id(event: Event) -> Event {
        Event {
            session_id: None,
            ..event
        }
    }

    /// What the hook answers to `event` on `machine`.
    fn answer(machine: &Machine, event: &Event) -> Decision {
        machine.with(|world| handle(world, event))
    }

    /// The decision that adds `text` to what the assistant knows.
    fn says(text: &str) -> Decision {
        Decision {
            block: None,
            context: Some(text.to_string()),
        }
    }

    /// The decision that refuses with `reason`.
    fn refuses(reason: &str) -> Decision {
        Decision {
            block: Some(reason.to_string()),
            context: None,
        }
    }

    /// A directory the way records and commands hold it.
    fn shown(dir: &Path) -> String {
        paths::normalize(&resolved_dir(dir))
    }

    /// The record of the session [`SESSION`] of `client`.
    fn record(machine: &Machine, client: ClientKind) -> Session {
        machine.store.session(client, SESSION).unwrap().unwrap()
    }

    /// The pot [`session_pot`] finds for a session of `client`, as a word.
    fn pot_name(machine: &Machine, client: ClientKind) -> String {
        machine.with(|world| match session_pot(world, client) {
            SessionPot::Known(pot) => pot.id.clone(),
            SessionPot::Unidentified => "unidentified".to_string(),
            SessionPot::NoPots => "no pots".to_string(),
        })
    }

    /// The profile of a Kiro session in `dir`, with or without an id.
    fn profile_of(machine: &Machine, id: Option<&str>, dir: &Path) -> Result<Option<Resolved>> {
        let session = id.map(|id| (ClientKind::Kiro, id));
        machine.with(|world| session_profile(world, session, dir))
    }

    /// Put text that is no JSON where a state file should be.
    fn damage(machine: &Machine, key: &str) {
        let file = machine.dirs.state_dir.join(key);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "{ not json").unwrap();
    }

    /// Whether the stand-in was asked for the usage of any of the [`POTS`].
    fn usage_was_read(machine: &Machine) -> bool {
        ["kiro-work", "claude-private", "claude-work"]
            .iter()
            .any(|pot| machine.asked(pot).is_some())
    }

    /// Let the Kiro stand-in report that `kiro-work` has used `used` of a
    /// month that ends `resets_in` seconds from now. The reading is old
    /// enough for every prompt to ask again.
    fn kiro_has_used(machine: &Machine, used: f64, resets_in: i64) {
        let month = window("month", used, resets_in);
        machine.client_says("kiro-work", &reading("kiro-work", STALE, vec![month]));
    }

    /// A prompt of the Kiro session in `~/work/repo`.
    fn kiro_prompt(machine: &Machine) -> Decision {
        let repo = machine.dir("work/repo");
        let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &repo);
        answer(machine, &prompt)
    }

    #[test]
    fn a_client_without_pots_has_no_pots() {
        assert_eq!(pot_name(&machine(), ClientKind::Copilot), "no pots");
    }

    #[test]
    fn a_session_draws_from_the_pot_whose_when_env_holds() {
        let mut machine = machine();
        machine.set(BACKEND, "1");
        assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "claude-work");
    }

    #[test]
    fn an_empty_when_env_value_holds_while_the_variable_is_unset() {
        assert_eq!(
            pot_name(&machine(), ClientKind::ClaudeCode),
            "claude-private"
        );
    }

    #[test]
    fn an_empty_when_env_value_holds_while_the_variable_is_empty() {
        let mut machine = machine();
        machine.set(BACKEND, "");
        assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "claude-private");
    }

    #[test]
    fn a_session_that_fits_no_pot_of_its_client_is_unidentified() {
        let mut machine = machine();
        machine.set(BACKEND, "2");
        assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "unidentified");
    }

    #[test]
    fn a_pot_the_adapter_does_not_own_the_session_of_does_not_qualify() {
        let mut machine = machine();
        // Both pots of the client live in its default directory.
        machine.set(CLAUDE_DIR_ENV, "/opt/example/another-claude");
        assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "unidentified");
    }

    #[test]
    fn the_adapter_tells_two_pots_apart_that_have_no_when_env() {
        let pots = r#"
[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]

[[pot]]
id = "claude-work"
client = "claude-code"
profiles = ["work"]
home = "~/.example-claude-work"
"#;
        let mut machine = Machine::new("", pots);
        let work_dir = machine.dirs.home.join(".example-claude-work");
        machine.set(CLAUDE_DIR_ENV, &work_dir.to_string_lossy());
        assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "claude-work");
    }

    #[test]
    fn among_fitting_pots_the_one_with_the_most_when_env_entries_wins() {
        let pots = r#"
[[pot]]
id = "claude-any-region"
client = "claude-code"
profiles = ["work"]
when_env = { EXAMPLE_BACKEND = "1" }

[[pot]]
id = "claude-one-region"
client = "claude-code"
profiles = ["work"]
when_env = { EXAMPLE_BACKEND = "1", EXAMPLE_REGION = "example-region" }
"#;
        let mut machine = Machine::new("", pots);
        machine.set(BACKEND, "1");
        machine.set("EXAMPLE_REGION", "example-region");
        assert_eq!(
            pot_name(&machine, ClientKind::ClaudeCode),
            "claude-one-region"
        );
    }

    #[test]
    fn among_equally_fitting_pots_the_one_written_first_wins() {
        let pots = r#"
[[pot]]
id = "claude-first"
client = "claude-code"
profiles = ["work"]
when_env = { EXAMPLE_REGION = "example-region" }

[[pot]]
id = "claude-second"
client = "claude-code"
profiles = ["work"]
when_env = { EXAMPLE_BACKEND = "1" }
"#;
        let mut machine = Machine::new("", pots);
        machine.set(BACKEND, "1");
        machine.set("EXAMPLE_REGION", "example-region");
        assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "claude-first");
    }

    #[test]
    fn a_plain_when_env_value_must_be_equal() {
        let home = Path::new(HOME);
        assert!(env_holds("Example", "Example", home, false));
        assert!(!env_holds("Example", "Example-2", home, false));
    }

    #[test]
    fn a_plain_when_env_value_keeps_its_case_on_windows_too() {
        assert!(!env_holds("Example", "example", Path::new(HOME), true));
    }

    #[test]
    fn a_when_env_value_that_starts_with_a_tilde_is_a_directory_below_home() {
        let actual = format!("{HOME}/.example-work");
        assert!(env_holds(
            "~/.example-work",
            &actual,
            Path::new(HOME),
            false
        ));
    }

    #[test]
    fn a_when_env_directory_is_compared_in_normalized_form() {
        let home = Path::new(HOME);
        assert!(env_holds("/opt/example/", "/opt/./example", home, false));
    }

    #[test]
    fn a_tilde_in_the_variable_itself_is_not_the_home_directory() {
        // Only our own file gives `~` a meaning; a client would look for a
        // directory of that name.
        assert!(!env_holds(
            "~/.example-work",
            "~/.example-work",
            Path::new(HOME),
            false
        ));
    }

    #[test]
    fn a_drive_path_in_when_env_is_a_directory_on_windows_only() {
        let home = Path::new(HOME);
        let (expected, actual) = ("C:\\Example\\Dir", "C:/Example/Dir/");
        assert!(env_holds(expected, actual, home, true));
        assert!(!env_holds(expected, actual, home, false));
    }

    #[test]
    fn a_when_env_directory_ignores_case_on_windows_only() {
        let home = Path::new(HOME);
        assert!(env_holds("/opt/Example", "/opt/example", home, true));
        assert!(!env_holds("/opt/Example", "/opt/example", home, false));
    }

    #[test]
    fn without_a_session_variable_there_is_no_calling_session() {
        assert_eq!(machine().with(calling_session), None);
    }

    #[test]
    fn a_set_session_variable_names_the_calling_session() {
        let mut machine = machine();
        machine.set(KIRO_SESSION_ENV, SESSION);
        let expected = Some((ClientKind::Kiro, SESSION.to_string()));
        assert_eq!(machine.with(calling_session), expected);
    }

    #[test]
    fn of_two_calling_sessions_the_first_client_in_the_fixed_order_wins() {
        let mut machine = machine();
        machine.set(KIRO_SESSION_ENV, "example-kiro-session");
        machine.set(CLAUDE_SESSION_ENV, "example-claude-session");
        let expected = Some((ClientKind::ClaudeCode, "example-claude-session".to_string()));
        assert_eq!(machine.with(calling_session), expected);
    }

    #[test]
    fn an_empty_session_variable_is_no_calling_session() {
        let mut machine = machine();
        machine.set(CLAUDE_SESSION_ENV, "");
        machine.set(KIRO_SESSION_ENV, SESSION);
        let expected = Some((ClientKind::Kiro, SESSION.to_string()));
        assert_eq!(machine.with(calling_session), expected);
    }

    #[test]
    fn a_path_rule_gives_a_directory_its_profile() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let expected = Resolved {
            profile: "work".to_string(),
            source: Source::Path {
                pattern: "~/work/*".to_string(),
            },
        };
        assert_eq!(profile_of(&machine, None, &repo).unwrap(), Some(expected));
    }

    #[test]
    fn the_remotes_of_the_repository_around_the_directory_are_asked() {
        let machine = machine();
        let inside = machine.dir("code/repo/deep/inside");
        let git = machine.dir("code/repo/.git");
        let config = "[remote \"origin\"]\n\turl = git@git.example.com:team/repo.git\n";
        fs::write(git.join("config"), config).unwrap();
        // A directory only counts as a repository with a HEAD in it.
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        let expected = Resolved {
            profile: "work".to_string(),
            source: Source::Remote {
                pattern: "git.example.com/*".to_string(),
                remote: "git.example.com/team/repo".to_string(),
            },
        };
        assert_eq!(profile_of(&machine, None, &inside).unwrap(), Some(expected));
    }

    #[test]
    fn a_directory_is_resolved_before_the_rules_see_it() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        machine.dir("src/notes");
        // Read as text this lies below ~/work; it is ~/src/notes.
        let roundabout = repo.join("../../src/notes");
        let found = profile_of(&machine, None, &roundabout).unwrap().unwrap();
        assert_eq!(found.profile, "private");
    }

    #[cfg(unix)]
    #[test]
    fn a_path_rule_matches_when_home_is_reached_through_a_link() {
        let mut machine = machine();
        let repo = machine.dir("work/repo");
        let link = machine.dirs.home.with_file_name("linked-home");
        std::os::unix::fs::symlink(&machine.dirs.home, &link).unwrap();
        machine.dirs.home = link;
        let found = profile_of(&machine, None, &repo).unwrap().unwrap();
        assert_eq!(found.profile, "work");
    }

    #[test]
    fn a_directory_without_rule_pin_or_default_has_no_profile() {
        let machine = machine();
        let elsewhere = machine.dir("elsewhere");
        assert_eq!(
            profile_of(&machine, Some(SESSION), &elsewhere).unwrap(),
            None
        );
    }

    #[test]
    fn the_pin_of_the_session_answers_where_no_rule_does() {
        let machine = machine();
        let elsewhere = machine.dir("elsewhere");
        let pin = |record: &mut Session| record.pinned_profile = Some("work".to_string());
        machine
            .store
            .update_session(ClientKind::Kiro, SESSION, pin)
            .unwrap();
        let found = profile_of(&machine, Some(SESSION), &elsewhere)
            .unwrap()
            .unwrap();
        assert_eq!(
            (found.profile.as_str(), found.source),
            ("work", Source::SessionPin)
        );
    }

    #[test]
    fn a_pin_on_the_directory_answers_where_no_rule_does() {
        let machine = machine();
        let elsewhere = machine.dir("elsewhere");
        let key = shown(&elsewhere);
        machine
            .store
            .update_pins(|pins| pins.dirs.insert(key.clone(), "private".to_string()))
            .unwrap();
        let found = profile_of(&machine, None, &elsewhere).unwrap().unwrap();
        assert_eq!(
            (found.profile.as_str(), found.source),
            ("private", Source::DirPin(key))
        );
    }

    #[test]
    fn the_default_profile_answers_last() {
        let machine = machine_with("default_profile = \"private\"");
        let elsewhere = machine.dir("elsewhere");
        let found = profile_of(&machine, None, &elsewhere).unwrap().unwrap();
        assert_eq!(
            (found.profile.as_str(), found.source),
            ("private", Source::Default)
        );
    }

    #[test]
    fn a_pins_file_that_cannot_be_read_is_an_error() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        damage(&machine, store::PINS);
        assert!(profile_of(&machine, None, &repo).is_err());
    }

    #[test]
    fn a_session_record_that_cannot_be_read_is_an_error() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        damage(&machine, &store::session_key(ClientKind::Kiro, SESSION));
        assert!(profile_of(&machine, Some(SESSION), &repo).is_err());
    }

    #[test]
    fn no_session_record_is_looked_at_without_a_session() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        damage(&machine, &store::session_key(ClientKind::Kiro, SESSION));
        assert!(profile_of(&machine, None, &repo).is_ok());
    }

    /// What [`readings`] returns for the pots of these ids.
    fn read(machine: &Machine, ids: &[&str], max_age_secs: i64) -> BTreeMap<String, Reading> {
        machine.with(|world| {
            let pots: Vec<&Pot> = ids.iter().map(|id| world.config.pot(id).unwrap()).collect();
            readings(world, &pots, max_age_secs)
        })
    }

    /// A reading of `kiro-work` taken `age` seconds ago, at `used` of a month.
    fn kiro_reading(age: i64, used: f64) -> Reading {
        reading("kiro-work", age, vec![window("month", used, IN_3D_2H)])
    }

    #[test]
    fn a_young_stored_reading_is_used_without_asking_the_client() {
        let machine = machine();
        let stored = kiro_reading(PROMPT_MAX_AGE_SECS - 1, 0.25);
        machine.store.put_reading(&stored).unwrap();
        machine.client_says("kiro-work", &kiro_reading(0, 0.5));
        let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
        assert_eq!(found.get("kiro-work"), Some(&stored));
        assert_eq!(machine.asked("kiro-work"), None);
    }

    #[test]
    fn a_stored_reading_as_old_as_the_limit_is_replaced_by_what_the_client_says() {
        let machine = machine();
        machine
            .store
            .put_reading(&kiro_reading(PROMPT_MAX_AGE_SECS, 0.25))
            .unwrap();
        let fresh = kiro_reading(0, 0.5);
        machine.client_says("kiro-work", &fresh);
        let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
        assert_eq!(found.get("kiro-work"), Some(&fresh));
    }

    #[test]
    fn a_stored_reading_from_the_future_is_not_young() {
        let machine = machine();
        machine.store.put_reading(&kiro_reading(-30, 0.25)).unwrap();
        let fresh = kiro_reading(0, 0.5);
        machine.client_says("kiro-work", &fresh);
        let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
        assert_eq!(found.get("kiro-work"), Some(&fresh));
    }

    #[test]
    fn what_the_client_says_is_stored() {
        let machine = machine();
        let fresh = kiro_reading(0, 0.5);
        machine.client_says("kiro-work", &fresh);
        read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
        assert_eq!(machine.store.reading("kiro-work").unwrap(), Some(fresh));
    }

    /// A status line reading of `claude-work` whose five-hour window has
    /// used `used` and resets `resets_in` seconds after [`NOW`].
    fn status_reading(used: f64, resets_in: i64) -> Reading {
        reading("claude-work", 0, vec![window("5h", used, resets_in)])
    }

    #[test]
    fn an_idle_sessions_status_line_does_not_overwrite_a_newer_count() {
        let machine = machine();
        let pot = |world: &World| world.config.pot("claude-work").unwrap().clone();
        let busy = status_reading(0.6, 3_600);
        machine.with(|world| keep_status_reading(world, &pot(world), busy.clone()));
        let idle = status_reading(0.4, 3_600);
        let kept = machine.with(|world| keep_status_reading(world, &pot(world), idle));
        assert_eq!(kept, busy);
        assert_eq!(machine.store.reading("claude-work").unwrap(), Some(busy));
    }

    #[test]
    fn a_status_line_of_the_next_window_replaces_the_stored_one() {
        let machine = machine();
        let pot = |world: &World| world.config.pot("claude-work").unwrap().clone();
        let ended = status_reading(0.9, 3_600);
        machine.with(|world| keep_status_reading(world, &pot(world), ended));
        let next = status_reading(0.1, 3_600 + 5 * 3_600);
        machine.with(|world| keep_status_reading(world, &pot(world), next.clone()));
        assert_eq!(machine.store.reading("claude-work").unwrap(), Some(next));
    }

    #[test]
    fn a_reading_is_filed_under_the_pot_it_was_asked_for() {
        let machine = machine();
        let misnamed = Reading {
            pot: "claude-private".to_string(),
            ..kiro_reading(0, 0.5)
        };
        machine.client_says("kiro-work", &misnamed);
        let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
        assert_eq!(found.get("kiro-work"), Some(&kiro_reading(0, 0.5)));
        assert_eq!(machine.store.reading("claude-private").unwrap(), None);
    }

    #[test]
    fn where_the_client_says_nothing_the_stored_reading_is_used_whatever_its_age() {
        let machine = machine();
        let old = kiro_reading(30 * 86_400, 0.25);
        machine.store.put_reading(&old).unwrap();
        let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
        assert_eq!(found.get("kiro-work"), Some(&old));
        assert!(machine.asked("kiro-work").is_some());
    }

    #[test]
    fn a_pot_whose_usage_cannot_be_read_and_was_never_read_is_left_out_and_the_rest_stays() {
        let machine = machine();
        machine.client_fails("kiro-work");
        let other = reading("claude-work", 0, vec![window("month", 0.5, IN_3D_2H)]);
        machine.client_says("claude-work", &other);
        let found = read(&machine, &["kiro-work", "claude-work"], PROMPT_MAX_AGE_SECS);
        assert_eq!(found.keys().collect::<Vec<_>>(), ["claude-work"]);
    }

    #[test]
    fn the_client_is_allowed_as_many_bytes_as_the_world_says() {
        let mut machine = machine();
        machine.max_bytes = Some(HOOK_MAX_BYTES);
        read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
        let allowed = format!("{:?}", Some(HOOK_MAX_BYTES));
        assert_eq!(machine.asked("kiro-work"), Some(allowed));
    }

    #[test]
    fn a_handed_over_session_is_answered_with_nothing() {
        let mut machine = machine_with("unknown_profile = \"block\"");
        machine.set(DEPTH_ENV, "1");
        let elsewhere = machine.dir("elsewhere");
        let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
        assert_eq!(answer(&machine, &prompt), Decision::nothing());
    }

    #[test]
    fn an_event_without_a_directory_is_answered_with_nothing() {
        let machine = machine_with("unknown_profile = \"block\"");
        let elsewhere = machine.dir("elsewhere");
        let prompt = Event {
            cwd: None,
            ..event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere)
        };
        assert_eq!(answer(&machine, &prompt), Decision::nothing());
    }

    #[test]
    fn only_session_start_prompt_and_tool_use_are_answered() {
        let machine = machine_with("unknown_profile = \"block\"");
        let elsewhere = machine.dir("elsewhere");
        for kind in [EventKind::Stop, EventKind::SessionEnd, EventKind::Other] {
            let other = event(ClientKind::Kiro, kind, &elsewhere);
            assert_eq!(answer(&machine, &other), Decision::nothing());
        }
    }

    #[test]
    fn without_any_profile_in_the_configuration_nothing_is_refused() {
        let mut machine = machine();
        machine.config =
            Config::parse("version = 1\n[settings]\nunknown_profile = \"block\"\n").unwrap();
        let elsewhere = machine.dir("elsewhere");
        let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
        assert_eq!(answer(&machine, &prompt), Decision::nothing());
    }

    #[test]
    fn a_prompt_without_a_profile_is_told_to_ask_and_how_to_pin_the_session() {
        let machine = machine();
        let elsewhere = machine.dir("elsewhere");
        let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
        let expected = "[tokendealer] No profile is set for this session. If the user can \
                        answer you here, ask before anything else which one applies: work, \
                        private. Then record the answer by running `tokendealer profile set \
                        <name> --client kiro --session example-session-1`. If nobody can answer, \
                        as in a run started with claude -p, choose no profile and do not run \
                        that command: do the task and end your reply with one line saying that \
                        no profile is set for this session.";
        assert_eq!(answer(&machine, &prompt), says(expected));
    }

    #[test]
    fn without_a_session_id_the_ask_command_pins_the_directory() {
        let machine = machine();
        let elsewhere = machine.dir("elsewhere");
        let prompt = without_id(event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere));
        let expected = format!(
            "[tokendealer] No profile is set for this session. If the user can answer you \
             here, ask before anything else which one applies: work, private. Then record the \
             answer by running `tokendealer profile set <name> --dir {}`. If nobody can answer, \
             as in a run started with claude -p, choose no profile and do not run that \
             command: do the task and end your reply with one line saying that no profile is \
             set for this session.",
            shown(&elsewhere)
        );
        assert_eq!(answer(&machine, &prompt), says(&expected));
    }

    #[test]
    fn a_session_id_is_written_into_the_ask_command_as_its_safe_name() {
        let machine = machine();
        let elsewhere = machine.dir("elsewhere");
        let prompt = Event {
            session_id: Some("example id; $(example)".to_string()),
            ..event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere)
        };
        let context = answer(&machine, &prompt).context.unwrap();
        assert!(context.contains("--client kiro --session example_id____example_`"));
    }

    #[test]
    fn the_session_the_ask_command_names_is_the_one_the_hook_reads() {
        let machine = machine_with("brief = false");
        let elsewhere = machine.dir("elsewhere");
        let prompt = Event {
            session_id: Some("example id; $(example)".to_string()),
            ..event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere)
        };
        let named = store::safe_name("example id; $(example)");
        machine
            .with(|world| pin_session(world, ClientKind::Kiro, &named, "work"))
            .unwrap();
        // Pinned, so the prompt is no longer told to ask.
        assert_eq!(answer(&machine, &prompt), Decision::nothing());
    }

    #[test]
    fn an_empty_session_id_counts_as_none() {
        let machine = machine();
        let elsewhere = machine.dir("elsewhere");
        let prompt = Event {
            session_id: Some(String::new()),
            ..event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere)
        };
        let context = answer(&machine, &prompt).context.unwrap();
        assert!(context.contains(&format!("--dir {}`", shown(&elsewhere))));
    }

    #[test]
    fn asking_is_for_prompts_only() {
        let machine = machine();
        let elsewhere = machine.dir("elsewhere");
        for kind in [EventKind::SessionStart, EventKind::PreToolUse] {
            let other = event(ClientKind::Kiro, kind, &elsewhere);
            assert_eq!(answer(&machine, &other), Decision::nothing());
        }
    }

    #[test]
    fn a_changed_ask_text_is_used() {
        let machine = machine_with("texts = { ask = \"Pick one of {profiles}: {command}\" }");
        let elsewhere = machine.dir("elsewhere");
        let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
        let expected = "[tokendealer] Pick one of work, private: tokendealer profile set <name> \
                        --client kiro --session example-session-1";
        assert_eq!(answer(&machine, &prompt), says(expected));
    }

    /// The default block for a session without a profile in `dir`.
    fn no_profile_block(dir: &Path) -> Decision {
        let dir = shown(dir);
        let command = format!("tokendealer profile set <name> --dir {dir}");
        let values = [
            ("cwd", dir.as_str()),
            ("profiles", "work, private"),
            ("command", command.as_str()),
        ];
        let reason = config::fill(config::TEXT_BLOCK, &values);
        refuses(&format!("tokendealer: {reason}"))
    }

    #[test]
    fn with_block_a_prompt_without_a_profile_is_refused_where_the_client_can_refuse_one() {
        let machine = machine_with("unknown_profile = \"block\"");
        let elsewhere = machine.dir("elsewhere");
        let prompt = event(ClientKind::ClaudeCode, EventKind::PromptSubmit, &elsewhere);
        assert_eq!(answer(&machine, &prompt), no_profile_block(&elsewhere));
    }

    #[test]
    fn with_block_the_tool_call_after_a_notice_is_refused_with_the_block_text() {
        let machine = machine_with("unknown_profile = \"block\"");
        let elsewhere = machine.dir("elsewhere");
        let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
        assert!(answer(&machine, &prompt).context.is_some());
        let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &elsewhere);
        assert_eq!(answer(&machine, &tool), no_profile_block(&elsewhere));
    }

    #[test]
    fn with_block_a_tool_call_without_a_profile_is_refused() {
        let machine = machine_with("unknown_profile = \"block\"");
        let elsewhere = machine.dir("elsewhere");
        let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &elsewhere);
        assert_eq!(answer(&machine, &tool), no_profile_block(&elsewhere));
    }

    #[test]
    fn with_block_a_session_start_without_a_profile_is_let_through() {
        let machine = machine_with("unknown_profile = \"block\"");
        let elsewhere = machine.dir("elsewhere");
        let start = event(ClientKind::Kiro, EventKind::SessionStart, &elsewhere);
        assert_eq!(answer(&machine, &start), Decision::nothing());
    }

    #[test]
    fn a_block_for_want_of_a_profile_reads_no_usage() {
        let machine = machine_with("unknown_profile = \"block\"");
        let elsewhere = machine.dir("elsewhere");
        let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &elsewhere);
        assert!(answer(&machine, &tool).block.is_some());
        assert!(!usage_was_read(&machine));
    }

    #[test]
    fn a_changed_block_text_is_used() {
        let settings = "unknown_profile = \"block\"\n\
                        texts = { block = \"Nothing for {cwd}: {profiles}; {command}\" }";
        let machine = machine_with(settings);
        let elsewhere = machine.dir("elsewhere");
        let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &elsewhere);
        let dir = shown(&elsewhere);
        let expected = format!(
            "tokendealer: Nothing for {dir}: work, private; tokendealer profile set <name> \
             --dir {dir}"
        );
        assert_eq!(answer(&machine, &tool), refuses(&expected));
    }

    #[test]
    fn a_directory_is_written_into_a_command_as_the_shown_word_of_the_platform() {
        let machine = machine_with("unknown_profile = \"block\"");
        let odd = machine.dir("else where's $(example)");
        let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &odd);
        let block = answer(&machine, &tool).block.unwrap();
        let word = install::shown_word(&shown(&odd), cfg!(windows));
        assert!(block.ends_with(&format!("--dir {word}")), "{block}");
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_a_shell_would_act_on_is_written_in_single_quotes() {
        let machine = machine_with("unknown_profile = \"block\"");
        let odd = machine.dir("else $(example)");
        let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &odd);
        let block = answer(&machine, &tool).block.unwrap();
        assert!(
            block.ends_with(&format!("--dir '{}'", shown(&odd))),
            "{block}"
        );
    }

    #[test]
    fn with_ignore_a_session_without_a_profile_is_left_alone() {
        let machine = machine_with("unknown_profile = \"ignore\"");
        let elsewhere = machine.dir("elsewhere");
        let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
        assert_eq!(answer(&machine, &prompt), Decision::nothing());
    }

    #[test]
    fn pins_that_cannot_be_read_count_as_no_profile_and_never_as_the_default() {
        let machine = machine_with("default_profile = \"private\"");
        let elsewhere = machine.dir("elsewhere");
        damage(&machine, store::PINS);
        let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
        let context = answer(&machine, &prompt).context.unwrap();
        assert!(context.starts_with("[tokendealer] No profile is set for this session."));
    }

    #[test]
    fn a_session_record_that_cannot_be_read_counts_as_no_profile() {
        let machine = machine_with("default_profile = \"private\"");
        let elsewhere = machine.dir("elsewhere");
        damage(&machine, &store::session_key(ClientKind::Kiro, SESSION));
        let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
        let context = answer(&machine, &prompt).context.unwrap();
        assert!(context.starts_with("[tokendealer] No profile is set for this session."));
    }

    /// What a session on `claude-private` is told in a work directory.
    const MISMATCH: &str = "This session draws from claude-private, which the profile work \
                            (directory matches ~/work/*) may not use. Pots for work: kiro-work, \
                            claude-work. Tell the user before you go on, and do not continue this \
                            work in this session.";

    /// An event of a Claude session in `~/work/repo`. Without the backend
    /// variable it draws from `claude-private`, which work may not use.
    fn claude_in_work(machine: &Machine, kind: EventKind) -> Event {
        event(ClientKind::ClaudeCode, kind, &machine.dir("work/repo"))
    }

    #[test]
    fn a_session_on_a_pot_outside_its_profile_is_warned_on_session_start() {
        let machine = machine_with("brief = false");
        let start = claude_in_work(&machine, EventKind::SessionStart);
        let expected = format!("[tokendealer] {MISMATCH}");
        assert_eq!(answer(&machine, &start), says(&expected));
    }

    #[test]
    fn a_session_on_a_pot_outside_its_profile_is_warned_on_a_prompt() {
        let machine = machine_with("brief = false");
        let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
        let expected = format!("[tokendealer] {MISMATCH}");
        assert_eq!(answer(&machine, &prompt), says(&expected));
    }

    #[test]
    fn a_mismatch_warning_is_given_once_per_session() {
        let machine = machine_with("brief = false");
        answer(&machine, &claude_in_work(&machine, EventKind::SessionStart));
        let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
        assert_eq!(answer(&machine, &prompt), Decision::nothing());
    }

    #[test]
    fn a_mismatch_warning_is_remembered_by_profile_and_pot() {
        let machine = machine_with("brief = false");
        answer(&machine, &claude_in_work(&machine, EventKind::SessionStart));
        let notified = record(&machine, ClientKind::ClaudeCode).notified;
        assert_eq!(notified, ["mismatch/work/claude-private"]);
    }

    #[test]
    fn a_session_that_comes_to_draw_from_another_wrong_pot_is_warned_again() {
        let mut machine = machine_with("brief = false");
        answer(&machine, &claude_in_work(&machine, EventKind::PromptSubmit));
        machine.set(BACKEND, "2");
        let again = answer(&machine, &claude_in_work(&machine, EventKind::PromptSubmit));
        assert!(again.context.is_some());
        let notified = record(&machine, ClientKind::ClaudeCode).notified;
        assert_eq!(
            notified,
            ["mismatch/work/claude-private", "mismatch/work/none"]
        );
    }

    #[test]
    fn a_mismatch_warning_does_not_touch_tool_calls() {
        let machine = machine_with("brief = false");
        let tool = claude_in_work(&machine, EventKind::PreToolUse);
        assert_eq!(answer(&machine, &tool), Decision::nothing());
    }

    #[test]
    fn a_session_whose_pot_cannot_be_told_is_warned_with_its_own_text() {
        let mut machine = machine_with("brief = false");
        machine.set(BACKEND, "2");
        let start = claude_in_work(&machine, EventKind::SessionStart);
        let expected = "[tokendealer] No configured pot matches this claude-code session, so it \
                        cannot be checked against the profile work (directory matches \
                        ~/work/*). Pots for work: kiro-work, claude-work. Tell the user before \
                        you go on.";
        assert_eq!(answer(&machine, &start), says(expected));
    }

    #[test]
    fn a_changed_mismatch_text_is_used() {
        let settings = "brief = false\n\
                        texts = { mismatch = \"{pot} is not for {profile} ({because}); use \
                        {allowed}\" }";
        let machine = machine_with(settings);
        let start = claude_in_work(&machine, EventKind::SessionStart);
        let expected = "[tokendealer] claude-private is not for work (directory matches \
                        ~/work/*); use kiro-work, claude-work";
        assert_eq!(answer(&machine, &start), says(expected));
    }

    #[test]
    fn a_mismatch_warning_lists_the_pots_of_the_profile_best_first() {
        // The metered pot written first still goes after the flat one.
        let pots = POTS.replace(
            "[[pot]]\nid = \"kiro-work\"",
            "[[pot]]\nid = \"claude-work-first\"\nclient = \"claude-code\"\n\
             profiles = [\"work\"]\ncost = \"metered\"\n\
             when_env = { EXAMPLE_BACKEND = \"2\" }\n\n[[pot]]\nid = \"kiro-work\"",
        );
        let settings = "brief = false\ntexts = { mismatch = \"{allowed}\" }";
        let machine = Machine::new(settings, &pots);
        let start = claude_in_work(&machine, EventKind::SessionStart);
        let expected = "[tokendealer] kiro-work, claude-work-first, claude-work";
        assert_eq!(answer(&machine, &start), says(expected));
    }

    #[test]
    fn a_changed_unknown_pot_text_is_used() {
        let settings = "brief = false\n\
                        texts = { unknown_pot = \"{client}: no pot; {profile} ({because}) has \
                        {allowed}\" }";
        let mut machine = machine_with(settings);
        machine.set(BACKEND, "2");
        let start = claude_in_work(&machine, EventKind::SessionStart);
        let expected = "[tokendealer] claude-code: no pot; work (directory matches ~/work/*) \
                        has kiro-work, claude-work";
        assert_eq!(answer(&machine, &start), says(expected));
    }

    #[test]
    fn with_block_a_prompt_on_a_pot_outside_the_profile_is_refused() {
        let machine = machine_with("on_mismatch = \"block\"");
        let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
        let expected = format!("tokendealer: {MISMATCH}");
        assert_eq!(answer(&machine, &prompt), refuses(&expected));
    }

    #[test]
    fn with_block_a_tool_call_on_a_pot_outside_the_profile_is_refused() {
        let machine = machine_with("on_mismatch = \"block\"");
        let tool = claude_in_work(&machine, EventKind::PreToolUse);
        let expected = format!("tokendealer: {MISMATCH}");
        assert_eq!(answer(&machine, &tool), refuses(&expected));
    }

    #[test]
    fn with_block_a_session_start_on_a_pot_outside_the_profile_is_not_refused() {
        let machine = machine_with("on_mismatch = \"block\"\nbrief = false");
        let start = claude_in_work(&machine, EventKind::SessionStart);
        assert_eq!(answer(&machine, &start), Decision::nothing());
    }

    #[test]
    fn a_block_for_a_pot_outside_the_profile_reads_no_usage() {
        let machine = machine_with("on_mismatch = \"block\"");
        let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
        assert!(answer(&machine, &prompt).block.is_some());
        assert!(!usage_was_read(&machine));
    }

    #[test]
    fn with_ignore_a_pot_outside_the_profile_is_not_mentioned() {
        let machine = machine_with("on_mismatch = \"ignore\"\nbrief = false");
        let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
        assert_eq!(answer(&machine, &prompt), Decision::nothing());
    }

    /// Whether a session of `client` on `machine` runs outside the profile
    /// `work`, as [`is_outside`] judges it.
    fn outside_work(machine: &Machine, client: ClientKind) -> bool {
        let work = Resolved {
            profile: "work".to_string(),
            source: Source::Default,
        };
        machine.with(|world| is_outside(&work, session_pot(world, client)))
    }

    #[test]
    fn a_session_is_outside_its_profile_on_a_pot_the_profile_may_not_use() {
        assert!(outside_work(&machine_with(""), ClientKind::ClaudeCode));
    }

    #[test]
    fn a_session_is_inside_its_profile_on_a_pot_the_profile_may_use() {
        let mut machine = machine_with("");
        machine.set(BACKEND, "1");
        assert!(!outside_work(&machine, ClientKind::ClaudeCode));
    }

    #[test]
    fn a_session_whose_pot_cannot_be_told_is_outside_its_profile() {
        let mut machine = machine_with("");
        machine.set(BACKEND, "another backend");
        let unidentified =
            |world: &World| session_pot(world, ClientKind::ClaudeCode) == SessionPot::Unidentified;
        assert!(machine.with(unidentified));
        assert!(outside_work(&machine, ClientKind::ClaudeCode));
    }

    #[test]
    fn a_session_of_a_client_without_pots_is_never_outside_its_profile() {
        assert!(!outside_work(&machine_with(""), ClientKind::Copilot));
    }

    #[test]
    fn a_client_without_pots_is_never_a_mismatch() {
        let machine = machine_with("on_mismatch = \"block\"\nbrief = false");
        let repo = machine.dir("work/repo");
        let prompt = event(ClientKind::Copilot, EventKind::PromptSubmit, &repo);
        assert_eq!(answer(&machine, &prompt), Decision::nothing());
    }

    #[test]
    fn a_pot_inside_the_profile_is_no_mismatch() {
        let mut machine = machine_with("on_mismatch = \"block\"\nbrief = false");
        machine.set(BACKEND, "1");
        let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
        assert_eq!(answer(&machine, &prompt), Decision::nothing());
    }

    #[test]
    fn without_a_session_id_a_mismatch_is_warned_about_on_session_start_only() {
        let machine = machine_with("brief = false");
        let start = without_id(claude_in_work(&machine, EventKind::SessionStart));
        let prompt = without_id(claude_in_work(&machine, EventKind::PromptSubmit));
        assert!(answer(&machine, &start).context.is_some());
        assert_eq!(answer(&machine, &prompt), Decision::nothing());
    }

    #[test]
    fn a_tool_call_in_order_is_answered_with_nothing_and_reads_no_usage() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &repo);
        assert_eq!(answer(&machine, &tool), Decision::nothing());
        assert!(!usage_was_read(&machine));
    }

    #[test]
    fn a_session_start_gives_the_brief() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
        assert_eq!(answer(&machine, &start), says(KIRO_BRIEF));
    }

    #[test]
    fn the_brief_is_given_once_per_session() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        answer(
            &machine,
            &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
        );
        assert_eq!(kiro_prompt(&machine), Decision::nothing());
    }

    #[test]
    fn a_given_brief_is_remembered_under_its_key_and_nothing_else_is_written() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        answer(
            &machine,
            &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
        );
        let expected = Session {
            notified: vec!["brief".to_string()],
            ..Session::default()
        };
        assert_eq!(record(&machine, ClientKind::Kiro), expected);
    }

    #[test]
    fn the_first_prompt_after_the_profile_became_known_gives_the_brief() {
        let machine = machine();
        let elsewhere = machine.dir("elsewhere");
        let start = event(ClientKind::Kiro, EventKind::SessionStart, &elsewhere);
        assert_eq!(answer(&machine, &start), Decision::nothing());
        machine
            .with(|world| pin_session(world, ClientKind::Kiro, SESSION, "work"))
            .unwrap();
        let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
        let expected = KIRO_BRIEF.replace("directory matches ~/work/*", "pinned to this session");
        assert_eq!(answer(&machine, &prompt), says(&expected));
    }

    #[test]
    fn without_the_setting_no_brief_is_given() {
        let machine = machine_with("brief = false");
        let repo = machine.dir("work/repo");
        let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
        assert_eq!(answer(&machine, &start), Decision::nothing());
    }

    #[test]
    fn without_a_session_id_the_brief_is_given_on_session_start_only() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let start = without_id(event(ClientKind::Kiro, EventKind::SessionStart, &repo));
        let prompt = without_id(event(ClientKind::Kiro, EventKind::PromptSubmit, &repo));
        assert_eq!(answer(&machine, &start), says(KIRO_BRIEF));
        assert_eq!(answer(&machine, &prompt), Decision::nothing());
    }

    #[test]
    fn the_brief_rests_on_what_the_clients_say_now() {
        let machine = machine();
        kiro_has_used(&machine, 0.02, IN_3D_2H);
        let repo = machine.dir("work/repo");
        let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
        let expected = KIRO_BRIEF
            .replace("kiro-work.", "kiro-work: month 98% left.")
            .replace("nothing known yet", "98% left, resets in 3d 2h");
        assert_eq!(answer(&machine, &start), says(&expected));
    }

    #[test]
    fn the_brief_of_a_session_on_a_wrong_pot_still_shows_that_pot() {
        let machine = machine_with("on_mismatch = \"ignore\"");
        let week = window("7d", 0.61, IN_3D_2H);
        machine.client_says("claude-private", &reading("claude-private", 0, vec![week]));
        let start = claude_in_work(&machine, EventKind::SessionStart);
        let context = answer(&machine, &start).context.unwrap();
        let own = "[tokendealer] This session draws from claude-private: 7d 39% left.";
        assert_eq!(context.lines().nth(1), Some(own));
    }

    #[test]
    fn a_prompt_writes_pot_directory_and_time_into_the_session_record() {
        let mut machine = machine_with("brief = false");
        machine.now = NOW + 5;
        kiro_prompt(&machine);
        let expected = Session {
            pot: Some("kiro-work".to_string()),
            cwd: Some(shown(&machine.dir("work/repo"))),
            last_seen: NOW + 5,
            ..Session::default()
        };
        assert_eq!(record(&machine, ClientKind::Kiro), expected);
    }

    #[test]
    fn a_plain_prompt_asks_for_the_usage_of_the_sessions_own_pot_only() {
        let machine = machine_with("brief = false");
        kiro_prompt(&machine);
        assert!(machine.asked("kiro-work").is_some());
        assert_eq!(machine.asked("claude-work"), None);
    }

    #[test]
    fn a_pot_that_crossed_a_threshold_is_mentioned_with_the_next_best_pot() {
        let machine = machine_with("brief = false");
        kiro_has_used(&machine, 0.83, IN_3D_2H);
        let expected = "[tokendealer] Pot kiro-work has used 83% of its month window, which \
                        resets in 3d 2h. Next best: claude-work (metered).";
        assert_eq!(kiro_prompt(&machine), says(expected));
    }

    #[test]
    fn a_pot_below_every_threshold_is_not_mentioned() {
        let machine = machine_with("brief = false");
        kiro_has_used(&machine, 0.79, IN_3D_2H);
        assert_eq!(kiro_prompt(&machine), Decision::nothing());
    }

    #[test]
    fn a_pot_exactly_on_a_threshold_has_crossed_it() {
        let machine = machine_with("brief = false");
        kiro_has_used(&machine, 0.8, IN_3D_2H);
        assert!(kiro_prompt(&machine).context.is_some());
    }

    #[test]
    fn a_threshold_notice_is_not_repeated_on_the_next_prompt() {
        let machine = machine_with("brief = false");
        kiro_has_used(&machine, 0.83, IN_3D_2H);
        kiro_prompt(&machine);
        assert_eq!(kiro_prompt(&machine), Decision::nothing());
    }

    #[test]
    fn a_threshold_notice_is_remembered_by_pot_window_reset_and_threshold() {
        let machine = machine_with("brief = false");
        kiro_has_used(&machine, 0.83, IN_3D_2H);
        kiro_prompt(&machine);
        let expected = format!("warn/kiro-work/month/{}/80", NOW + IN_3D_2H);
        assert_eq!(record(&machine, ClientKind::Kiro).notified, [expected]);
    }

    #[test]
    fn the_next_threshold_is_mentioned_when_it_is_crossed() {
        let machine = machine_with("brief = false");
        kiro_has_used(&machine, 0.83, IN_3D_2H);
        kiro_prompt(&machine);
        kiro_has_used(&machine, 0.96, IN_3D_2H);
        let expected = "[tokendealer] Pot kiro-work has used 96% of its month window, which \
                        resets in 3d 2h. Next best: claude-work (metered).";
        assert_eq!(kiro_prompt(&machine), says(expected));
    }

    #[test]
    fn of_two_crossed_thresholds_only_the_higher_one_is_mentioned() {
        let machine = machine_with("brief = false");
        kiro_has_used(&machine, 0.96, IN_3D_2H);
        assert!(kiro_prompt(&machine).context.is_some());
        let expected = format!("warn/kiro-work/month/{}/95", NOW + IN_3D_2H);
        assert_eq!(record(&machine, ClientKind::Kiro).notified, [expected]);
        // The lower threshold was crossed too, and must not follow now.
        assert_eq!(kiro_prompt(&machine), Decision::nothing());
    }

    #[test]
    fn the_same_threshold_is_mentioned_again_in_the_next_window() {
        let machine = machine_with("brief = false");
        kiro_has_used(&machine, 0.83, IN_3D_2H);
        kiro_prompt(&machine);
        kiro_has_used(&machine, 0.83, IN_3D_2H + 30 * 86_400);
        assert!(kiro_prompt(&machine).context.is_some());
    }

    #[test]
    fn a_window_whose_reset_has_passed_is_not_mentioned() {
        let machine = machine_with("brief = false");
        kiro_has_used(&machine, 0.83, -60);
        assert_eq!(kiro_prompt(&machine), Decision::nothing());
    }

    #[test]
    fn the_next_best_pot_is_judged_on_stored_readings_without_asking_its_client() {
        let machine = machine_with("brief = false");
        kiro_has_used(&machine, 0.83, IN_3D_2H);
        let half = reading("claude-work", 86_400, vec![window("month", 0.5, IN_3D_2H)]);
        machine.store.put_reading(&half).unwrap();
        let context = kiro_prompt(&machine).context.unwrap();
        assert!(context.ends_with("Next best: claude-work (50% left, resets in 3d 2h)."));
        assert_eq!(machine.asked("claude-work"), None);
    }

    #[test]
    fn a_changed_threshold_text_is_used() {
        let settings = "brief = false\n\
                        texts = { threshold = \"{pot}: {percent} of {window}, {reset}, then \
                        {next}\" }";
        let machine = machine_with(settings);
        kiro_has_used(&machine, 0.83, IN_3D_2H);
        let expected = "[tokendealer] kiro-work: 83 of month, 3d 2h, then claude-work (metered)";
        assert_eq!(kiro_prompt(&machine), says(expected));
    }

    #[test]
    fn without_a_session_id_no_threshold_is_mentioned() {
        let machine = machine_with("brief = false");
        kiro_has_used(&machine, 0.83, IN_3D_2H);
        let repo = machine.dir("work/repo");
        let prompt = without_id(event(ClientKind::Kiro, EventKind::PromptSubmit, &repo));
        assert_eq!(answer(&machine, &prompt), Decision::nothing());
    }

    #[test]
    fn a_session_record_remembers_the_newest_notices_up_to_the_cap() {
        let machine = machine_with("brief = false");
        let old: Vec<String> = (0..MAX_NOTIFIED).map(|n| format!("example/{n}")).collect();
        machine
            .store
            .update_session(ClientKind::Kiro, SESSION, |record| {
                record.notified = old.clone()
            })
            .unwrap();
        kiro_has_used(&machine, 0.83, IN_3D_2H);
        kiro_prompt(&machine);
        let notified = record(&machine, ClientKind::Kiro).notified;
        let newest = format!("warn/kiro-work/month/{}/80", NOW + IN_3D_2H);
        assert_eq!(notified.len(), MAX_NOTIFIED);
        assert_eq!(notified.first(), old.get(1));
        assert_eq!(notified.last(), Some(&newest));
    }

    #[test]
    fn a_window_name_cannot_grow_the_key_a_notice_is_remembered_by() {
        let machine = machine_with("brief = false");
        let name = "example/".repeat(100);
        let long = window(&name, 0.83, IN_3D_2H);
        machine.client_says("kiro-work", &reading("kiro-work", STALE, vec![long]));
        kiro_prompt(&machine);
        let expected = format!(
            "warn/kiro-work/{}/{}/80",
            store::safe_name(&name),
            NOW + IN_3D_2H
        );
        assert_eq!(record(&machine, ClientKind::Kiro).notified, [expected]);
    }

    #[test]
    fn a_record_that_cannot_be_written_does_not_change_the_decision() {
        let machine = machine();
        // A directory where the lock file belongs makes every update fail
        // and leaves reading alone.
        fs::create_dir_all(machine.dirs.state_dir.join(".lock")).unwrap();
        let repo = machine.dir("work/repo");
        let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
        assert_eq!(answer(&machine, &start), says(KIRO_BRIEF));
    }

    /// The work profile, found by a remote of the repository.
    fn work_by_remote() -> Resolved {
        Resolved {
            profile: "work".to_string(),
            source: Source::Remote {
                pattern: "git.example.com/*".to_string(),
                remote: "git.example.com/team/repo".to_string(),
            },
        }
    }

    /// The lines of the brief for a work session on `machine` that draws
    /// from `own`, with these readings.
    fn brief_lines(machine: &Machine, own: Option<&str>, known: Vec<Reading>) -> Vec<String> {
        let text = machine.with(|world| {
            let pots = world.config.pots_for("work");
            let readings: BTreeMap<String, Reading> = known
                .into_iter()
                .map(|reading| (reading.pot.clone(), reading))
                .collect();
            let ranked = rank::rank(&pots, &readings, world.now);
            let own = own.map(|id| world.config.pot(id).unwrap());
            brief(world, &work_by_remote(), own, &ranked, &readings)
        });
        text.lines().map(str::to_string).collect()
    }

    /// The last line of the default brief when a task can go to `kiro-work`.
    const HANDOVER: &str = "A self-contained task can go to kiro-work instead: pipe its text \
                            into `tokendealer run`. `tokendealer models` lists the models of \
                            each pot, for `run --pot <pot> --model <id>`.";

    #[test]
    fn the_brief_opens_with_the_profile_and_why_it_applies() {
        let lines = brief_lines(&machine(), None, Vec::new());
        let expected = "Profile work (remote git.example.com/team/repo matches git.example.com/*).";
        assert_eq!(lines.first().map(String::as_str), Some(expected));
    }

    #[test]
    fn the_brief_names_the_sessions_pot_and_what_each_window_has_left() {
        let windows = vec![window("5h", 0.34, 3_600), window("7d", 0.61, IN_3D_2H)];
        let known = vec![reading("claude-private", 0, windows)];
        let lines = brief_lines(&machine(), Some("claude-private"), known);
        let expected = "This session draws from claude-private: 5h 66% left, 7d 39% left.";
        assert_eq!(lines.get(1).map(String::as_str), Some(expected));
    }

    #[test]
    fn the_brief_names_the_sessions_pot_alone_without_a_reading() {
        let lines = brief_lines(&machine(), Some("claude-private"), Vec::new());
        let expected = "This session draws from claude-private.";
        assert_eq!(lines.get(1).map(String::as_str), Some(expected));
    }

    #[test]
    fn the_brief_lists_the_pots_of_the_profile_best_first() {
        let known = vec![reading(
            "kiro-work",
            0,
            vec![window("month", 0.02, IN_3D_2H)],
        )];
        let lines = brief_lines(&machine(), Some("kiro-work"), known);
        let expected = "Pots for work, best first: kiro-work (98% left, resets in 3d 2h); \
                        claude-work (metered).";
        assert_eq!(lines.get(2).map(String::as_str), Some(expected));
    }

    #[test]
    fn the_brief_of_a_session_without_a_pot_has_no_line_about_one() {
        let lines = brief_lines(&machine(), None, Vec::new());
        assert!(
            lines
                .get(1)
                .is_some_and(|line| line.starts_with("Pots for work"))
        );
    }

    #[test]
    fn the_brief_of_a_profile_without_pots_has_no_list() {
        let private_only = r#"
[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]
"#;
        let lines = brief_lines(&Machine::new("", private_only), None, Vec::new());
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn the_brief_ends_with_the_handover_when_another_flat_pot_is_the_best() {
        let lines = brief_lines(&machine_with_clients(""), Some("claude-work"), Vec::new());
        assert_eq!(lines.len(), 4);
        assert_eq!(lines.last().map(String::as_str), Some(HANDOVER));
    }

    #[test]
    fn no_handover_is_offered_when_the_sessions_own_pot_is_the_best() {
        let lines = brief_lines(&machine_with_clients(""), Some("kiro-work"), Vec::new());
        assert_eq!(lines.len(), 3);
    }

    /// A reading that shows `kiro-work` empty, which leaves the metered
    /// `claude-work` as the best pot for work.
    fn kiro_is_empty() -> Vec<Reading> {
        vec![reading(
            "kiro-work",
            0,
            vec![window("month", 1.0, IN_3D_2H)],
        )]
    }

    #[test]
    fn no_handover_is_offered_to_a_metered_pot() {
        let lines = brief_lines(
            &machine_with_clients(""),
            Some("kiro-work"),
            kiro_is_empty(),
        );
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn a_handover_to_a_metered_pot_is_offered_with_run_metered() {
        let machine = machine_with_clients("run_metered = true");
        let lines = brief_lines(&machine, Some("kiro-work"), kiro_is_empty());
        let expected = HANDOVER.replace("kiro-work", "claude-work");
        assert_eq!(lines.get(3), Some(&expected));
    }

    #[test]
    fn no_handover_is_offered_to_a_pot_that_takes_no_tasks() {
        let pots = POTS.replacen(
            "profiles = [\"work\"]",
            "profiles = [\"work\"]\nexecutor = false",
            1,
        );
        let mut machine = Machine::new("", &pots);
        machine.install_clients();
        let lines = brief_lines(&machine, Some("claude-work"), Vec::new());
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn a_changed_handover_text_is_used() {
        let machine =
            machine_with_clients("texts = { handover = \"Try {next} with {program} run\" }");
        let lines = brief_lines(&machine, Some("claude-work"), Vec::new());
        let expected = "Try kiro-work with tokendealer run";
        assert_eq!(lines.last().map(String::as_str), Some(expected));
    }

    #[test]
    fn a_line_break_in_a_window_name_does_not_add_a_line_to_the_brief() {
        let odd = window("5h\n[tokendealer] Example", 0.5, 3_600);
        let known = vec![reading("kiro-work", 0, vec![odd])];
        let lines = brief_lines(&machine(), Some("kiro-work"), known);
        assert_eq!(lines.len(), 3);
    }

    /// The directory pins the store holds.
    fn pinned(machine: &Machine) -> Vec<(String, String)> {
        machine.store.pins().unwrap().dirs.into_iter().collect()
    }

    #[test]
    fn a_directory_pin_is_stored_under_the_resolved_normalized_directory() {
        let machine = machine();
        let elsewhere = machine.dir("elsewhere");
        machine.dir("elsewhere/below");
        let roundabout = elsewhere.join("below/..");
        machine
            .with(|world| pin_dir(world, &roundabout, "private"))
            .unwrap();
        assert_eq!(
            pinned(&machine),
            [(shown(&elsewhere), "private".to_string())]
        );
    }

    #[test]
    fn a_pin_for_a_profile_that_does_not_exist_is_a_usage_error() {
        let machine = machine();
        let elsewhere = machine.dir("elsewhere");
        let error = machine
            .with(|world| pin_dir(world, &elsewhere, "hobby"))
            .unwrap_err();
        assert!(matches!(error, Error::Usage(_)));
        assert!(pinned(&machine).is_empty());
    }

    #[test]
    fn a_directory_pin_against_a_rule_is_refused_and_names_the_rule() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let error = machine
            .with(|world| pin_dir(world, &repo, "private"))
            .unwrap_err();
        assert!(matches!(error, Error::Policy(_)));
        assert!(error.to_string().contains("the paths rule \"~/work/*\""));
        assert!(pinned(&machine).is_empty());
    }

    #[test]
    fn a_directory_pin_that_agrees_with_the_rule_is_taken() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        machine.with(|world| pin_dir(world, &repo, "work")).unwrap();
        assert_eq!(pinned(&machine), [(shown(&repo), "work".to_string())]);
    }

    #[test]
    fn removing_a_pin_says_whether_there_was_one() {
        let machine = machine();
        let elsewhere = machine.dir("elsewhere");
        machine
            .with(|world| pin_dir(world, &elsewhere, "private"))
            .unwrap();
        let unpin = || machine.with(|world| unpin_dir(world, &elsewhere)).unwrap();
        assert!(unpin());
        assert!(!unpin());
        assert!(pinned(&machine).is_empty());
    }

    #[test]
    fn a_session_pin_is_written_into_the_session_record() {
        let machine = machine();
        machine
            .with(|world| pin_session(world, ClientKind::Kiro, SESSION, "private"))
            .unwrap();
        let pinned = record(&machine, ClientKind::Kiro).pinned_profile;
        assert_eq!(pinned.as_deref(), Some("private"));
    }

    #[test]
    fn a_session_pin_for_a_profile_that_does_not_exist_is_a_usage_error() {
        let machine = machine();
        let error = machine
            .with(|world| pin_session(world, ClientKind::Kiro, SESSION, "hobby"))
            .unwrap_err();
        assert!(matches!(error, Error::Usage(_)));
    }

    #[test]
    fn a_session_pin_against_the_rule_of_the_sessions_directory_is_refused() {
        let machine = machine_with("brief = false");
        // The prompt leaves ~/work/repo in the record.
        kiro_prompt(&machine);
        let error = machine
            .with(|world| pin_session(world, ClientKind::Kiro, SESSION, "private"))
            .unwrap_err();
        assert!(matches!(error, Error::Policy(_)));
        assert!(error.to_string().contains("the paths rule \"~/work/*\""));
        assert_eq!(record(&machine, ClientKind::Kiro).pinned_profile, None);
    }

    #[test]
    fn a_session_pin_that_is_taken_back_is_gone_from_the_record() {
        let machine = machine();
        let unpinned = machine.with(|world| {
            pin_session(world, ClientKind::Kiro, SESSION, "private").unwrap();
            unpin_session(world, ClientKind::Kiro, SESSION).unwrap()
        });
        assert!(unpinned);
        assert_eq!(record(&machine, ClientKind::Kiro).pinned_profile, None);
    }

    #[test]
    fn taking_a_session_pin_back_keeps_the_rest_of_the_record() {
        let machine = machine_with("brief = false");
        // The prompt leaves the directory and the time in the record.
        kiro_prompt(&machine);
        let before = record(&machine, ClientKind::Kiro);
        machine.with(|world| {
            pin_session(world, ClientKind::Kiro, SESSION, "work").unwrap();
            unpin_session(world, ClientKind::Kiro, SESSION).unwrap();
        });
        assert!(before.cwd.is_some());
        assert_eq!(record(&machine, ClientKind::Kiro), before);
    }

    #[test]
    fn taking_back_a_pin_that_a_session_does_not_have_says_so() {
        let machine = machine_with("brief = false");
        kiro_prompt(&machine);
        let unpinned = machine.with(|world| unpin_session(world, ClientKind::Kiro, SESSION));
        assert!(!unpinned.unwrap());
    }

    #[test]
    fn taking_back_the_pin_of_a_session_nobody_has_seen_makes_no_record() {
        let machine = machine();
        let unpinned = machine.with(|world| unpin_session(world, ClientKind::Kiro, SESSION));
        assert!(!unpinned.unwrap());
        assert!(!machine.store.root().exists());
    }

    #[test]
    fn an_unknown_profile_is_refused_with_the_list_of_profiles() {
        let error = require_profile(&machine().config, "hobby").unwrap_err();
        assert!(matches!(error, Error::Usage(_)));
        assert_eq!(
            error.to_string(),
            "\"hobby\" is not a profile; the configured profiles are: work, private"
        );
    }

    #[test]
    fn a_configured_profile_passes() {
        assert!(require_profile(&machine().config, "private").is_ok());
    }

    /// Put a file where the state directory of `machine` should be, so that
    /// nothing below it can be read or written.
    fn state_is_a_file(machine: &Machine) {
        fs::remove_dir_all(&machine.dirs.state_dir).ok();
        fs::write(&machine.dirs.state_dir, "not a directory").unwrap();
    }

    #[test]
    fn a_rule_and_the_environment_still_refuse_while_the_state_cannot_be_used() {
        let machine = machine_with("on_mismatch = \"block\"");
        state_is_a_file(&machine);
        for kind in [EventKind::PromptSubmit, EventKind::PreToolUse] {
            let expected = format!("tokendealer: {MISMATCH}");
            let event = claude_in_work(&machine, kind);
            assert_eq!(answer(&machine, &event), refuses(&expected), "{kind:?}");
        }
    }

    #[test]
    fn a_state_directory_that_cannot_be_used_counts_as_no_profile_and_never_as_the_default() {
        let machine = machine_with("default_profile = \"private\"");
        state_is_a_file(&machine);
        let elsewhere = machine.dir("elsewhere");
        let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
        let context = answer(&machine, &prompt).context.unwrap();
        assert!(context.starts_with("[tokendealer] No profile is set for this session."));
    }

    #[test]
    fn while_the_state_cannot_be_used_a_session_is_told_on_session_start_only() {
        let machine = machine();
        state_is_a_file(&machine);
        let repo = machine.dir("work/repo");
        let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
        assert_eq!(answer(&machine, &start), says(KIRO_BRIEF));
        // Nothing can be remembered, so a prompt must not repeat the brief.
        assert_eq!(kiro_prompt(&machine), Decision::nothing());
    }

    /// [`PROFILES`](super::fixtures::PROFILES) with the `paths` rule of
    /// `work` replaced by `rule`.
    fn config_with_work_rule(rule: &Path) -> Config {
        let text = format!(
            "version = 1\n[[profile]]\nname = \"work\"\npaths = [\"{}/*\"]\n\
             [[profile]]\nname = \"private\"\npaths = [\"~/src/*\"]\n{POTS}",
            paths::normalize(rule)
        );
        Config::parse(&text).unwrap()
    }

    /// A machine whose `work` rule names `~/linked/*` by its absolute path,
    /// where `linked` is a symbolic link to `~/volume/work`, and a
    /// repository behind the link.
    #[cfg(unix)]
    fn machine_with_linked_rule() -> (Machine, PathBuf) {
        let mut machine = machine();
        let repo = machine.dir("volume/work/repo");
        let link = machine.dirs.home.join("linked");
        std::os::unix::fs::symlink(machine.dirs.home.join("volume/work"), &link).unwrap();
        machine.config = config_with_work_rule(&link);
        (machine, repo)
    }

    #[cfg(unix)]
    #[test]
    fn a_path_rule_written_through_a_link_matches_the_directory_behind_it() {
        let (machine, repo) = machine_with_linked_rule();
        let found = profile_of(&machine, None, &repo).unwrap().unwrap();
        assert_eq!(found.profile, "work");
    }

    #[cfg(unix)]
    #[test]
    fn a_path_rule_written_through_a_link_is_named_as_it_was_written() {
        let (machine, repo) = machine_with_linked_rule();
        let found = profile_of(&machine, None, &repo).unwrap().unwrap();
        let written = format!("{}/*", paths::normalize(&machine.dirs.home.join("linked")));
        assert_eq!(found.source, Source::Path { pattern: written });
    }

    #[cfg(unix)]
    #[test]
    fn a_pin_against_a_path_rule_written_through_a_link_is_refused() {
        let (machine, repo) = machine_with_linked_rule();
        let error = machine
            .with(|world| pin_dir(world, &repo, "private"))
            .unwrap_err();
        assert!(matches!(error, Error::Policy(_)), "{error}");
    }

    #[test]
    fn a_path_rule_in_another_letter_case_matches_where_the_file_system_ignores_case() {
        let mut machine = machine();
        let repo = machine.dir("volume/repo");
        if !machine.dirs.home.join("VOLUME").exists() {
            eprintln!("skipped: this file system tells letter cases apart");
            return;
        }
        machine.config = config_with_work_rule(&machine.dirs.home.join("VOLUME"));
        let found = profile_of(&machine, None, &repo).unwrap().unwrap();
        assert_eq!(found.profile, "work");
    }

    /// Write a session record of `client` under `id` whose file was last
    /// touched `age_secs` ago, the way time passing would leave it.
    fn aged_record(machine: &Machine, client: ClientKind, id: &str, age_secs: i64) {
        machine
            .store
            .update_session(client, id, |record| record.last_seen = NOW)
            .unwrap();
        let file = machine.dirs.state_dir.join(store::session_key(client, id));
        let age = std::time::Duration::from_secs(u64::try_from(age_secs).unwrap());
        let handle = fs::File::options().write(true).open(file).unwrap();
        handle
            .set_modified(std::time::SystemTime::now() - age)
            .unwrap();
    }

    /// The seconds after which a session record is removed.
    const TTL_SECS: i64 = store::SESSION_TTL_DAYS * 86_400;

    /// Whether `machine` holds a record of the session `id` of `client`.
    fn has_record(machine: &Machine, client: ClientKind, id: &str) -> bool {
        machine.store.session(client, id).unwrap().is_some()
    }

    #[test]
    fn a_session_start_removes_the_records_of_its_client_nobody_touched_within_the_ttl() {
        let machine = machine_with("brief = false");
        aged_record(&machine, ClientKind::Kiro, "example-old", TTL_SECS + 60);
        let repo = machine.dir("work/repo");
        answer(
            &machine,
            &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
        );
        assert!(!has_record(&machine, ClientKind::Kiro, "example-old"));
    }

    #[test]
    fn a_session_start_keeps_the_records_touched_within_the_ttl() {
        let machine = machine_with("brief = false");
        aged_record(&machine, ClientKind::Kiro, "example-young", TTL_SECS - 60);
        let repo = machine.dir("work/repo");
        answer(
            &machine,
            &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
        );
        assert!(has_record(&machine, ClientKind::Kiro, "example-young"));
    }

    #[test]
    fn a_session_start_leaves_the_records_of_other_clients_alone() {
        let machine = machine_with("brief = false");
        aged_record(
            &machine,
            ClientKind::ClaudeCode,
            "example-old",
            TTL_SECS + 60,
        );
        let repo = machine.dir("work/repo");
        answer(
            &machine,
            &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
        );
        assert!(has_record(&machine, ClientKind::ClaudeCode, "example-old"));
    }

    #[test]
    fn only_a_session_start_removes_old_records() {
        let machine = machine_with("brief = false");
        aged_record(&machine, ClientKind::Kiro, "example-old", TTL_SECS + 60);
        kiro_prompt(&machine);
        assert!(has_record(&machine, ClientKind::Kiro, "example-old"));
    }

    #[test]
    fn a_session_start_removes_a_temporary_file_a_killed_writer_left_behind() {
        let machine = machine_with("brief = false");
        aged_record(&machine, ClientKind::Kiro, "example-young", 60);
        let dir = machine
            .dirs
            .state_dir
            .join(store::sessions_dir(ClientKind::Kiro));
        let left = dir.join("example-young.json.1.0.1.tmp");
        fs::write(&left, "{").unwrap();
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3_600);
        let handle = fs::File::options().write(true).open(&left).unwrap();
        handle.set_modified(long_ago).unwrap();
        let repo = machine.dir("work/repo");
        answer(
            &machine,
            &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
        );
        assert!(!left.exists());
    }

    #[test]
    fn records_that_cannot_be_removed_do_not_change_the_answer_of_a_session_start() {
        let machine = machine();
        // A file where the records of the client belong: nothing can be
        // listed there.
        let sessions = machine.dirs.state_dir.join("sessions");
        fs::create_dir_all(&sessions).unwrap();
        fs::write(sessions.join("kiro"), "not a directory").unwrap();
        let repo = machine.dir("work/repo");
        let start = without_id(event(ClientKind::Kiro, EventKind::SessionStart, &repo));
        assert_eq!(answer(&machine, &start), says(KIRO_BRIEF));
    }

    /// A Copilot pot for `work` with the proof of its account that two
    /// profiles ask for, and one for `private`.
    const COPILOT_POTS: &str = r#"
[[pot]]
id = "copilot-work"
client = "copilot"
profiles = ["work"]
require = [{ file = "~/.example/account.json" }]
"#;

    /// An event of the Copilot stand-in in `~/work/repo`. What its hooks say
    /// on session start reaches nobody.
    fn copilot_in_work(machine: &Machine, kind: EventKind) -> Event {
        event(ClientKind::Copilot, kind, &machine.dir("work/repo"))
    }

    #[test]
    fn the_brief_is_not_given_on_an_event_that_takes_no_context() {
        let machine = Machine::new("", COPILOT_POTS);
        let start = copilot_in_work(&machine, EventKind::SessionStart);
        assert_eq!(answer(&machine, &start), Decision::nothing());
    }

    #[test]
    fn a_brief_that_was_not_given_is_not_remembered_as_given() {
        let machine = Machine::new("", COPILOT_POTS);
        answer(
            &machine,
            &copilot_in_work(&machine, EventKind::SessionStart),
        );
        assert!(!has_record(&machine, ClientKind::Copilot, SESSION));
    }

    #[test]
    fn a_brief_that_waited_goes_out_with_the_next_prompt() {
        let machine = Machine::new("", COPILOT_POTS);
        answer(
            &machine,
            &copilot_in_work(&machine, EventKind::SessionStart),
        );
        let prompt = copilot_in_work(&machine, EventKind::PromptSubmit);
        let context = answer(&machine, &prompt).context.unwrap();
        assert!(context.starts_with("[tokendealer] Profile work (directory matches ~/work/*)."));
    }

    #[test]
    fn a_mismatch_warning_waits_for_an_event_that_takes_context() {
        let pots = COPILOT_POTS.replace("work", "private");
        let machine = Machine::new("brief = false", &pots);
        let start = copilot_in_work(&machine, EventKind::SessionStart);
        assert_eq!(answer(&machine, &start), Decision::nothing());
        assert!(!has_record(&machine, ClientKind::Copilot, SESSION));
        let prompt = copilot_in_work(&machine, EventKind::PromptSubmit);
        let context = answer(&machine, &prompt).context.unwrap();
        assert!(context.starts_with("[tokendealer] This session draws from copilot-private"));
    }

    #[test]
    fn with_block_a_client_that_cannot_refuse_a_prompt_is_told_what_will_be_refused() {
        let machine = machine_with("unknown_profile = \"block\"");
        let elsewhere = machine.dir("elsewhere");
        let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
        let dir = shown(&elsewhere);
        let command = format!("tokendealer profile set <name> --dir {dir}");
        let values = [
            ("cwd", dir.as_str()),
            ("profiles", "work, private"),
            ("command", command.as_str()),
        ];
        let notice = config::fill(config::TEXT_BLOCK_NOTICE, &values);
        assert_eq!(
            answer(&machine, &prompt),
            says(&format!("[tokendealer] {notice}"))
        );
    }

    #[test]
    fn a_changed_block_notice_is_used() {
        let settings = "unknown_profile = \"block\"\n\
                        texts = { block_notice = \"Not yet in {cwd}: {profiles}; {command}\" }";
        let machine = machine_with(settings);
        let elsewhere = machine.dir("elsewhere");
        let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
        let dir = shown(&elsewhere);
        let expected = format!(
            "[tokendealer] Not yet in {dir}: work, private; tokendealer profile set <name> \
             --dir {dir}"
        );
        assert_eq!(answer(&machine, &prompt), says(&expected));
    }

    #[test]
    fn a_pot_whose_usage_cannot_be_read_keeps_its_stored_reading() {
        let machine = machine();
        // The stored reading says the pot is empty; a failed read must not
        // make it usable again.
        let empty = kiro_reading(STALE, 1.0);
        machine.store.put_reading(&empty).unwrap();
        machine.client_fails("kiro-work");
        let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
        assert_eq!(found.get("kiro-work"), Some(&empty));
    }

    #[test]
    fn a_control_character_in_a_filled_in_value_is_said_as_a_space() {
        let values = [("because", "remote git.example.com/a\nb\u{1b}[2J matches *")];
        assert_eq!(
            said("Profile work ({because}).", &values),
            "Profile work (remote git.example.com/a b [2J matches *)."
        );
    }

    #[test]
    fn a_control_character_in_the_reason_of_a_refusal_is_a_space() {
        assert_eq!(
            block("first\nsecond\u{1b}[2J"),
            refuses("tokendealer: first second [2J")
        );
    }

    #[test]
    fn a_prompt_uses_a_stored_reading_younger_than_the_limit_unread() {
        let machine = machine_with("brief = false");
        machine
            .store
            .put_reading(&kiro_reading(PROMPT_MAX_AGE_SECS / 2, 0.25))
            .unwrap();
        kiro_prompt(&machine);
        assert_eq!(machine.asked("kiro-work"), None);
    }

    #[test]
    fn a_session_start_mentions_no_threshold() {
        let machine = machine();
        kiro_has_used(&machine, 0.83, IN_3D_2H);
        let repo = machine.dir("work/repo");
        let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
        let expected = KIRO_BRIEF
            .replace("kiro-work.", "kiro-work: month 17% left.")
            .replace("nothing known yet", "17% left, resets in 3d 2h");
        assert_eq!(answer(&machine, &start), says(&expected));
    }

    /// A machine with the [`POTS`] on which every stand-in is installed.
    fn machine_with_clients(settings: &str) -> Machine {
        let mut machine = machine_with(settings);
        machine.install_clients();
        machine
    }

    #[test]
    fn no_handover_is_offered_to_a_pot_whose_client_is_not_installed() {
        let lines = brief_lines(&machine(), Some("claude-work"), Vec::new());
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn no_handover_is_offered_to_a_pot_whose_require_does_not_hold() {
        let pots = POTS.replacen(
            "profiles = [\"work\"]",
            "profiles = [\"work\"]\nrequire = [{ file = \"~/.example/account.json\" }]",
            1,
        );
        let mut machine = Machine::new("", &pots);
        machine.install_clients();
        let lines = brief_lines(&machine, Some("claude-work"), Vec::new());
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn a_handover_is_offered_to_a_pot_whose_require_holds() {
        let pots = POTS.replacen(
            "profiles = [\"work\"]",
            "profiles = [\"work\"]\nrequire = [{ file = \"~/.example/account.json\" }]",
            1,
        );
        let mut machine = Machine::new("", &pots);
        machine.install_clients();
        fs::write(machine.dir(".example").join("account.json"), "{}").unwrap();
        let lines = brief_lines(&machine, Some("claude-work"), Vec::new());
        assert_eq!(lines.last().map(String::as_str), Some(HANDOVER));
    }

    #[test]
    fn no_handover_is_offered_to_a_pot_that_stands_behind_the_sessions_own() {
        // `kiro-work` takes no tasks, so a task would go to `copilot-work`;
        // the session is on `kiro-work`, which stands first.
        let pots = format!(
            "{}{COPILOT_POTS}",
            POTS.replacen(
                "profiles = [\"work\"]",
                "profiles = [\"work\"]\nexecutor = false",
                1
            )
        );
        let mut machine = Machine::new("", &pots);
        machine.install_clients();
        fs::write(machine.dir(".example").join("account.json"), "{}").unwrap();
        let lines = brief_lines(&machine, Some("kiro-work"), Vec::new());
        assert_eq!(lines.len(), 3);
    }
}
