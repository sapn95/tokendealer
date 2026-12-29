//! The rules that apply to one pot: its numbers, its variables, its
//! arguments and what its client can do.

use std::fmt::Display;

use crate::clients::{self, ClientKind};
use crate::error::Result;
use crate::paths;

use super::check::{PATTERN_RULE, invalid, quote, shown, valid_pattern, valid_variable};
use super::schema::{Config, Pot, Unit};

/// The most a pot may hold back, so that a typo cannot switch a pot off.
pub(super) const MAX_RESERVE_PERCENT: u8 = 90;

/// How the variables start that tokendealer reads itself: where its files
/// are, and whether a session is a handed-over task.
const OWN_PREFIX: &str = "TOKENDEALER_";

impl Pot {
    /// Check this pot against the profiles of `config`, against the ranges
    /// of its own fields and against what its client can do.
    pub(super) fn check(&self, config: &Config) -> Result<()> {
        self.check_profiles(config)?;
        self.check_numbers()?;
        self.check_limit()?;
        self.check_budget()?;
        self.check_variables()?;
        self.check_own_variables()?;
        self.check_unset_variables()?;
        self.check_always_absent()?;
        self.check_home()?;
        self.check_args()?;
        self.check_read_tools()?;
        self.check_proof(config)
    }

    /// A pot nobody may use is a mistake, and so is one that names a profile
    /// the file does not define: both would silently never be dealt out.
    fn check_profiles(&self, config: &Config) -> Result<()> {
        if self.profiles.is_empty() {
            return self.invalid("profiles is empty; list at least one profile");
        }
        match self.profiles.iter().find(|name| !config.has_profile(name)) {
            Some(name) => self.invalid(format!(
                "profiles names {}, which is not a profile",
                quote(name)
            )),
            None => Ok(()),
        }
    }

    /// Keep the numbers inside the range the quota arithmetic is written for.
    fn check_numbers(&self) -> Result<()> {
        if self.reserve_percent > MAX_RESERVE_PERCENT {
            return self.invalid(format!(
                "reserve_percent is {}; at most {MAX_RESERVE_PERCENT} is allowed",
                self.reserve_percent
            ));
        }
        if let Some(limit) = self.limit
            && !(limit.amount.is_finite() && limit.amount > 0.0)
        {
            return self.invalid(format!(
                "limit.amount is {}; it must be a finite number greater than zero",
                limit.amount
            ));
        }
        Ok(())
    }

    /// A limit is what tokendealer counts against where the client does not
    /// say how much there is. Claude Code reports its own limits, so a limit
    /// written here could only contradict them. Kiro counts credits and
    /// nothing else, so a limit in requests would be compared with a number
    /// that means something different.
    fn check_limit(&self) -> Result<()> {
        match (self.client, self.limit) {
            (ClientKind::ClaudeCode, Some(_)) => {
                self.invalid("limit is set, but Claude Code reports its own limits; remove it")
            }
            (ClientKind::Kiro, Some(limit)) if limit.unit != Unit::Credits => {
                self.invalid("limit.unit must be \"credits\", because that is what Kiro counts")
            }
            _ => Ok(()),
        }
    }

    /// Refuse a `read_tools` entry that could trust more than one named tool,
    /// or that the client's list of trusted tools cannot hold. Kiro is the
    /// only client whose hand-over takes such a list.
    fn check_read_tools(&self) -> Result<()> {
        if self.read_tools.is_empty() {
            return Ok(());
        }
        if self.client != ClientKind::Kiro {
            return self.invalid(format!(
                "read_tools is set, but only a kiro pot takes it, not a {} pot",
                self.client
            ));
        }
        match self.read_tools.iter().find(|tool| !valid_read_tool(tool)) {
            Some(tool) => self.invalid(format!(
                "read_tools has {}; an entry is one MCP tool, written @server/tool, \
                 with letters, digits, _, - and . only, and no wildcard",
                shown("entry", tool)
            )),
            None => Ok(()),
        }
    }

    /// Keep a handed-over task where its mode puts it. A pot's `args` may
    /// only carry the flags of [`allowed_flags`], each followed by its value,
    /// as `--flag value` or `--flag=value`. Every other entry is refused: a
    /// flag that is not listed, a value that is missing, empty or starts with
    /// `-`, and a word that is no value of a flag before it. Claude Code's
    /// `--settings` names a file; a value that starts with `{` is inline
    /// JSON, which could grant anything, and is refused as well.
    fn check_args(&self) -> Result<()> {
        let allowed = allowed_flags(self.client);
        let mut args = self.args.iter();
        while let Some(arg) = args.next() {
            if !arg.starts_with('-') {
                return self.invalid(format!(
                    "args has {}, which is no value of a flag before it; {}",
                    shown("entry", arg),
                    allowed_text(allowed)
                ));
            }
            let (flag, inline) = match arg.split_once('=') {
                Some((flag, value)) => (flag, Some(value)),
                None => (arg.as_str(), None),
            };
            if !allowed.contains(&flag) {
                return self.invalid(format!(
                    "args has the flag {}; {}",
                    quote(flag),
                    allowed_text(allowed)
                ));
            }
            let value = inline.or_else(|| args.next().map(String::as_str));
            let Some(value) = value.filter(|value| !value.is_empty() && !value.starts_with('-'))
            else {
                return self.invalid(format!(
                    "args has the flag {} without a value; it takes one, and a value does not \
                     start with -",
                    quote(flag)
                ));
            };
            if flag == "--settings" {
                self.check_settings_file(value, inline.is_some())?;
            }
        }
        Ok(())
    }

    /// Refuse a `--settings` value that is not the path of a file the pot
    /// owner controls. A value that starts with `{` is inline JSON, which
    /// could grant anything. A relative path would be read in the directory
    /// of the task, which the repository and the assistant control, and a
    /// settings file can hold hooks that run commands. A leading `~` is expanded
    /// in the separate form only, so `--settings=~/x` would reach the client
    /// as written; `inline` says the value came after an `=`.
    fn check_settings_file(&self, value: &str, inline: bool) -> Result<()> {
        if value.trim_start().starts_with('{') {
            return self.invalid(
                "args has --settings with inline JSON; it takes the path of a settings file",
            );
        }
        if !is_anchored(value) {
            return self.invalid(
                "args has --settings with a relative path; write it from the root or from ~/",
            );
        }
        if inline && is_below_home(value) {
            return self.invalid(
                "args has --settings=<path> with a path that starts at ~; write the path from \
                 the root, or give --settings and the path as two entries",
            );
        }
        Ok(())
    }

    /// Refuse a `home` that is not an absolute path once a leading `~` is
    /// the home directory. A relative one would name another directory in
    /// every place a task is started from, and one the assistant can write.
    fn check_home(&self) -> Result<()> {
        let Some(home) = &self.home else {
            return Ok(());
        };
        if is_anchored(home) {
            return Ok(());
        }
        self.invalid(format!(
            "home is {}, which is not an absolute path; write it from the root or from ~/",
            quote(home)
        ))
    }

    /// Refuse a variable in `when_env`, `env` or `env_pass` that no
    /// handed-over task may start with: one that lifts the limits of a mode,
    /// such as `COPILOT_ALLOW_ALL`, or one through which a session names
    /// itself or reaches the programs it starts; see
    /// [`crate::clients::always_absent`]. An `env_pass` prefix that covers
    /// one is refused too. Names are compared without regard to ASCII case,
    /// as Windows compares them.
    fn check_always_absent(&self) -> Result<()> {
        let absent = clients::always_absent(clients::client);
        let covers = |entry: &str, name: &str| match entry.strip_suffix('*') {
            Some(prefix) => name
                .get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix)),
            None => entry.eq_ignore_ascii_case(name),
        };
        let env_pass = self.env_pass.iter().map(|entry| ("env_pass", entry));
        let mut entries = self.names().chain(env_pass);
        let found = entries.find_map(|(table, entry)| {
            let name = absent.iter().find(|name| covers(entry, name))?;
            Some((table, entry, *name))
        });
        match found {
            Some((table, entry, name)) => self.invalid(format!(
                "{table} names {}, which covers {name}; a handed-over task always starts \
                 without it, because it lifts the limits of the mode or names the calling \
                 session",
                quote(entry)
            )),
            None => Ok(()),
        }
    }

    /// Refuse variable names the operating system would refuse or misread
    /// when a client is started, while the file can still be pointed at.
    /// `env_pass` is a list of names and prefixes rather than of names.
    fn check_variables(&self) -> Result<()> {
        if let Some((table, name)) = self.names().find(|(_, name)| !valid_variable(name)) {
            return self.invalid(format!(
                "{table} has {}; a name is not empty and holds neither = nor NUL",
                shown("variable name", name)
            ));
        }
        match self.env_pass.iter().find(|entry| !valid_pattern(entry)) {
            Some(entry) => self.invalid(format!(
                "env_pass has {}; {PATTERN_RULE}",
                shown("entry", entry)
            )),
            None => Ok(()),
        }
    }

    /// Keep tokendealer's own variables out of a pot's hands. They say where
    /// the configuration and the state are and mark a handed-over task; a pot
    /// that set, passed or selected on one of them could point a task at
    /// another configuration or let it hand over again.
    fn check_own_variables(&self) -> Result<()> {
        let names = self.names().find(|(_, name)| is_own(name));
        let passed = self.env_pass.iter().find(|entry| covers_own(entry));
        match names.or(passed.map(|entry| ("env_pass", entry))) {
            Some((table, name)) => self.invalid(format!(
                "{table} names {}; variables that start with {OWN_PREFIX} are tokendealer's own",
                quote(name)
            )),
            None => Ok(()),
        }
    }

    /// Refuse an `env` that sets a variable `when_env` wants unset. The pot
    /// is defined by that variable being absent, and `env` is applied last,
    /// so a handed-over task would start with it all the same. A value of
    /// nothing is refused too: a client may tell a variable that is set to
    /// nothing from one that is not there. Names are compared without regard
    /// to ASCII case, as Windows compares them; see [`is_own`].
    fn check_unset_variables(&self) -> Result<()> {
        let unset = self.when_env.iter().filter(|(_, value)| value.is_empty());
        let unset: Vec<&String> = unset.map(|(name, _)| name).collect();
        let is_unset = |name: &&String| unset.iter().any(|other| other.eq_ignore_ascii_case(name));
        match self.env.keys().find(is_unset) {
            Some(name) => self.invalid(format!(
                "env sets {}, which when_env wants unset; a handed-over task would start \
                 with the variable this pot is defined not to have",
                quote(name)
            )),
            None => Ok(()),
        }
    }

    /// The variable names this pot selects on and sets, each with the key it
    /// stands under, for the checks that treat both alike.
    fn names(&self) -> impl Iterator<Item = (&'static str, &String)> {
        let when_env = self.when_env.keys().map(|name| ("when_env", name));
        let env = self.env.keys().map(|name| ("env", name));
        when_env.chain(env)
    }

    /// A Copilot pot has to prove which account it is as soon as there is
    /// more than one profile to keep apart: a Copilot directory without a
    /// sign-in of its own does not stop the client, it answers with another
    /// GitHub sign-in found on the machine.
    fn check_proof(&self, config: &Config) -> Result<()> {
        let needed = self.client == ClientKind::Copilot && config.profiles.len() > 1;
        if needed && self.require.is_empty() {
            return self.invalid(
                "require is empty, but there is more than one profile. A Copilot directory \
                 without a sign-in of its own answers with another GitHub sign-in found on the \
                 machine, so the pot has to prove which account it is: add a require entry \
                 with a file of its directory and the account name that file contains",
            );
        }
        Ok(())
    }

    /// A violation in this pot, led by the pot's id so the user can find it.
    pub(super) fn invalid<T>(&self, problem: impl Display) -> Result<T> {
        invalid(format!("pot {}: {problem}", quote(&self.id)))
    }
}

/// The flags a Claude Code pot's `args` may carry, each with a value:
/// another model, a fallback model, and a settings file. Everything else
/// could widen what the mode allows: permissions, tools, directories, MCP
/// servers, plugins or agents.
const CLAUDE_FLAGS: [&str; 3] = ["--model", "--fallback-model", "--settings"];

/// The flags a Copilot pot's `args` may carry, each with a value.
const COPILOT_FLAGS: [&str; 2] = ["--model", "--agent"];

/// The flags a Kiro pot's `args` may carry, each with a value. An agent file
/// can grant tools of its own; what it grants is the pot owner's choice.
const KIRO_FLAGS: [&str; 2] = ["--agent", "--model"];

/// The flags a pot of `client` may put into its `args`.
fn allowed_flags(client: ClientKind) -> &'static [&'static str] {
    match client {
        ClientKind::ClaudeCode => &CLAUDE_FLAGS,
        ClientKind::Kiro => &KIRO_FLAGS,
        ClientKind::Copilot => &COPILOT_FLAGS,
    }
}

/// What a refusal of `args` says the pot may carry instead.
fn allowed_text(allowed: &[&str]) -> String {
    format!(
        "args may only carry {}, each with a value",
        allowed.join(", ")
    )
}

/// Whether text names exactly one MCP tool as Kiro writes it: `@`, a server
/// name, `/`, a tool name, each of ASCII letters, digits, `_`, `-` and `.`.
/// No wildcard and no comma, which would end the entry in the flag.
fn valid_read_tool(text: &str) -> bool {
    let part = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    };
    text.strip_prefix('@')
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(server, tool)| part(server) && part(tool))
}

/// Whether a variable is one of tokendealer's own. Case is ignored, because
/// Windows ignores it and a file that is valid on one system should be valid
/// on all of them.
pub(super) fn is_own(name: &str) -> bool {
    name.get(..OWN_PREFIX.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(OWN_PREFIX))
}

/// Whether an `env_pass` entry covers a variable of tokendealer's own. A
/// prefix does so when it starts with the own prefix, and also when the own
/// prefix starts with it: `TOKEN*` covers `TOKENDEALER_CONFIG` all the same.
fn covers_own(entry: &str) -> bool {
    match entry.strip_suffix('*') {
        Some(prefix) => {
            is_own(prefix)
                || OWN_PREFIX
                    .get(..prefix.len())
                    .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        }
        None => is_own(entry),
    }
}

/// Whether `path` is the home directory or lies below it. `~\` counts on
/// Windows only, as `paths` expands it.
fn is_below_home(path: &str) -> bool {
    path == "~" || path.starts_with("~/") || (cfg!(windows) && path.starts_with("~\\"))
}

/// Whether a configured path names the same place wherever a task starts: it
/// is absolute, or it starts at the home directory.
fn is_anchored(path: &str) -> bool {
    is_below_home(path) || paths::is_absolute(path, cfg!(windows))
}
