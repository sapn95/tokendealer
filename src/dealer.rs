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
mod tests;
