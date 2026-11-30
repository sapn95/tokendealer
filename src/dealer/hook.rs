//! The decision a hook answers: who it is about, what the session was told
//! already, and which notices are due.

use std::path::PathBuf;

use super::handover::handover_answer;
use super::notices::usage_notices;
use super::outside::{mismatch_key, outside_text};
use super::overrides;
use super::resolve::{effective_in, profile_in, resolved_dir, ruled};
use super::session::{SessionPot, session_pot};
use super::text::{block, context};
use super::unprofiled::without_profile;
use super::{MAX_NOTIFIED, World, handed_over};
use crate::clients::{ClientKind, Decision, Event, EventKind, Tool};
use crate::config::{OnMismatch, Pot};
use crate::paths;
use crate::profile::Resolved;
use crate::store::{self, Session};
use crate::time;

/// A hook event that gets an answer, reduced to what the answer depends on.
pub(super) struct Scene<'e> {
    /// The client that fired the hook.
    pub(super) client: ClientKind,
    /// What happened; one of session start, prompt and tool use.
    pub(super) kind: EventKind,
    /// The session's id. An empty one is none: it would name the same record
    /// for every session that has none.
    pub(super) session: Option<&'e str>,
    /// The session's directory after [`resolved_dir`].
    pub(super) dir: PathBuf,
    /// `dir` in [`crate::paths::normalize`]d form, as records and commands
    /// hold it.
    pub(super) cwd: String,
    /// The tool of a tool-use event, as far as the payload named it.
    pub(super) tool: Option<&'e Tool>,
    /// Whether the prompt of a prompt event asks to lift the guard.
    pub(super) override_asked: bool,
    /// The client's id for the tool call of a tool event.
    pub(super) tool_use_id: Option<&'e str>,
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
        // The end of a tool call only matters to a call that was put to the
        // user, and only the global settings can turn asking on.
        let acted_on = match event.kind {
            EventKind::SessionStart | EventKind::PromptSubmit | EventKind::PreToolUse => true,
            EventKind::PostToolUse => world.config.settings.override_by_asking,
            EventKind::Stop | EventKind::SessionEnd | EventKind::Other => false,
        };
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
            tool: event.tool.as_ref(),
            override_asked: event.override_asked,
            tool_use_id: event.tool_use_id.as_deref().filter(|id| !id.is_empty()),
        })
    }

    /// The session as the store names it, when it has an id.
    pub(super) fn session(&self) -> Option<(ClientKind, &'e str)> {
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
            tool: self.tool,
            override_asked: self.override_asked,
            tool_use_id: self.tool_use_id,
        }
    }
}

/// What a session has been told already, and whether it can be told
/// anything now, so that each notice is given once and where it is heard.
pub(super) struct Told<'a> {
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
    pub(super) fn due(&self, key: &str) -> bool {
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
pub(super) struct Notes {
    /// The lines, without their prefix.
    lines: Vec<String>,
    /// The keys of the notices that are among the lines.
    keys: Vec<String>,
}

impl Notes {
    /// Add the notice `text`, one line or several, unless the session was
    /// told already.
    pub(super) fn once(&mut self, told: &Told, key: String, text: &str) {
        if told.due(&key) {
            self.lines.extend(text.split('\n').map(str::to_string));
            self.keys.push(key);
        }
    }

    /// Add the notice `text` whether or not the session was told before. It
    /// has no key, so nothing remembers it.
    pub(super) fn always(&mut self, text: &str) {
        self.lines.extend(text.split('\n').map(str::to_string));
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
/// 1. With [`super::DEPTH_ENV`] set, nothing: the session is a handed-over task and
///    was checked when it was started. Nothing either when the configuration
///    has no profile: there is nothing to keep apart then.
/// 2. An event without a working directory, and any event other than session
///    start, prompt and tool use, is answered with nothing. The end of a tool
///    call is looked at only with `settings.override_by_asking`, and only
///    for step 5.
/// 3. The profile is [`super::session_profile`] for the event's session and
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
///    Before that, a session whose guard the user lifted with one of
///    `settings.override_words` skips this step:
///    its tool calls go through and are logged, and its prompt hears
///    `texts.override_notice` once, under the key
///    `override/<profile>/<pot id or none>`. With
///    `settings.override_by_asking`, a tool call this step would refuse is
///    put to the user with `texts.override_ask` where the client can ask,
///    and the end of that call, which comes only when the user let it run,
///    lifts the guard the same way.
/// 6. Tool use ends here, with nothing.
/// 7. **The brief**, with `settings.brief`: on the first event that takes
///    context after the profile became known, once per session. It rests on
///    [`readings`](fn@super::readings) of the profile's pots with [`super::PROMPT_MAX_AGE_SECS`].
/// 8. **A prompt** updates the session record (pot, directory, last seen) and
///    then looks at the session's own pot only, through [`readings`](fn@super::readings) with
///    [`super::PROMPT_MAX_AGE_SECS`]: when a window has crossed a `warn_at` threshold
///    that this session was not told about, `texts.threshold` as context,
///    naming the next pot of the profile ([`crate::rank::best`] of the other
///    pots) from the stored readings. Of several thresholds a window has
///    crossed, the highest one counts.
/// 9. **A session start** then renews the record of its own session, if it
///    has one, and removes the session records of its client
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
    // The settings are those of the directory the session works in, which
    // the project file of its tree may have adjusted.
    let effective = effective_in(world, &scene.dir);
    let world = &world.with_config(&effective.config);
    let decision = decide(world, &scene);
    if scene.kind == EventKind::SessionStart {
        renew_this_session(world, &scene);
        forget_old_sessions(world, scene.client);
    }
    decision
}

/// Renew the record of the session that is starting, if it has one, so that
/// the sweep that follows does not take it for old. A resumed session can
/// start with a record nobody touched for longer than the time to live, and
/// nothing else writes to it at a session start: its pin would be lost.
fn renew_this_session(world: &World, scene: &Scene) {
    let Some((client, id)) = scene.session() else {
        return;
    };
    if matches!(world.store.session(client, id), Ok(Some(_))) {
        // Saved as it is: what dates a record is the time of its file.
        let _ = world.store.update_session(client, id, |_| ());
    }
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

/// Steps 5 to 8 of [`handle`]: what a session with a profile is told.
fn with_profile(
    world: &World,
    scene: &Scene,
    profile: &Resolved,
    record: Option<&Session>,
) -> Decision {
    let pot = session_pot(world, scene.client);
    if scene.kind == EventKind::PostToolUse {
        overrides::confirm(world, scene, profile, pot, record);
        return Decision::nothing();
    }
    let told = Told::of(world, scene, record);
    let mut notes = Notes::default();
    if overrides::in_force(world, scene, profile, pot, record) {
        if scene.kind == EventKind::PreToolUse {
            overrides::log_tool(world, scene, profile, pot);
            return Decision::nothing();
        }
        let text = overrides::notice(world, profile, pot);
        notes.once(&told, overrides::notice_key(profile, pot), &text);
    } else if let Some(refusal) = mismatch_answer(world, scene, profile, pot, &told, &mut notes) {
        return overrides::or_ask(world, scene, profile, pot, refusal);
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

/// Step 5 of [`handle`]: what `settings.on_mismatch` makes of a session
/// whose pot is outside its profile. A refusal is returned; a warning is
/// added to `notes`, once, and nothing is returned.
fn mismatch_answer(
    world: &World,
    scene: &Scene,
    profile: &Resolved,
    pot: SessionPot,
    told: &Told,
    notes: &mut Notes,
) -> Option<Decision> {
    // The text ranks the profile's pots from stored readings, so it is only
    // put together when it will be used: for a refusal, or for a warning
    // that is still due. A session that was warned reads nothing more.
    let key = mismatch_key(&profile.profile, pot.pot());
    let mode = world.config.settings.on_mismatch;
    if mode == OnMismatch::Handover {
        return handover_answer(world, scene, profile, pot, notes);
    }
    let refusing = mode == OnMismatch::Block
        && matches!(scene.kind, EventKind::PromptSubmit | EventKind::PreToolUse);
    let warning = mode == OnMismatch::Warn && told.due(&key);
    if !(refusing || warning) {
        return None;
    }
    let text = outside_text(world, scene.client, profile, pot)?;
    if refusing {
        return Some(block(&text));
    }
    // Whether the event takes a warning is `told`'s to say.
    notes.once(told, key, &text);
    None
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
