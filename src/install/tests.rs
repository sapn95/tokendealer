
use super::*;
use crate::clients::{
    Client, Decision, Event, EventKind, ExecPlan, HookOutput, RunMode, SourceCtx,
};
use crate::config::{Config, Pot, Settings, VERSION};
use crate::paths::{Dirs, Env};
use crate::quota::Reading;
use crate::store::Store;

/// A time `apply` can be told it is.
const NOW: Unix = 1_800_000_000;

/// Every shell a command line can be written for.
const SHELLS: [Shell; 3] = [Shell::Posix, Shell::Cmd, Shell::PowerShell];

/// A plan to turn `before` into `content` at `path`, for a file that is
/// shared with others and so gets a backup.
fn plan(path: &Path, before: Option<&str>, content: &str) -> FilePlan {
    FilePlan {
        path: path.to_path_buf(),
        content: content.to_string(),
        what: "hooks for Example".to_string(),
        before: before.map(str::to_string),
        backup: true,
    }
}

/// A plan to delete the file at `path`, which is ours alone and held
/// `before` when the plan was made.
fn removal(path: &Path, before: Option<&str>) -> FilePlan {
    FilePlan {
        backup: false,
        ..plan(path, before, "")
    }
}

/// A plan to replace `old` with `new` in a file that is ours alone, so
/// that no backup is asked for.
fn own_file(path: &Path, old: &str, new: &str) -> FilePlan {
    FilePlan {
        backup: false,
        ..plan(path, Some(old), new)
    }
}

/// The names of the entries of a directory, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// `count` numbered lines, each with a line ending.
fn numbered(count: usize) -> Vec<String> {
    (1..=count).map(|n| format!("line {n}\n")).collect()
}

/// Lines as a diff shows them when all carry the same mark.
fn marked(prefix: &str, lines: &[String]) -> String {
    lines.iter().map(|line| format!("{prefix}{line}")).collect()
}

/// Whether a result is the error a refused command line gets.
fn is_usage_error(result: &Result<String>) -> bool {
    matches!(result, Err(Error::Usage(_)))
}

/// Whether a result is an I/O error that names `path`.
fn is_io_error_at<T>(result: &Result<T>, path: &Path) -> bool {
    matches!(result, Err(Error::Io { path: named, .. }) if named == path)
}

/// ASCII text of exactly `len` bytes, different for every length.
fn text_of(len: usize) -> String {
    let text: String = (0..len)
        .map(|at| char::from(b'!' + ((at * 7 + len) % 94) as u8))
        .collect();
    assert_eq!(text.len(), len);
    text
}

/// An adapter that plans one file from exactly what it is handed, so that
/// a test can see what `plans` passed on. Everything else about it is as
/// plain as the trait allows.
struct Echo;

impl Client for Echo {
    fn client_dirs(&self, _config: &Config, _home: &Path) -> Vec<PathBuf> {
        Vec::new()
    }

    fn kind(&self) -> ClientKind {
        ClientKind::Kiro
    }

    fn program(&self) -> &'static str {
        "example-client"
    }

    fn account_env(&self) -> &'static [&'static str] {
        &[]
    }

    fn session_env(&self) -> Option<&'static str> {
        None
    }

    fn owns_session(&self, _: &Pot, _: Env, _: &Path) -> bool {
        true
    }

    fn parse_event(&self, _: Option<&str>, _: &str) -> Result<Event> {
        Err(Error::Client("the example client has no events".into()))
    }

    fn can_block(&self, _: EventKind) -> bool {
        false
    }

    fn render(&self, _: &Event, _: &Decision) -> HookOutput {
        HookOutput::default()
    }

    fn read_usage(&self, _: &Pot, _: &SourceCtx) -> Result<Option<Reading>> {
        Ok(None)
    }

    fn usage_command(&self, _: &Pot, _: &Path) -> Option<ExecPlan> {
        None
    }

    fn absorb_usage(&self, _: &Pot, _: &str, _: &SourceCtx) -> Result<Option<Reading>> {
        Ok(None)
    }

    fn exec_plan(&self, _: &Pot, _: RunMode, _: &str, _: &Path) -> ExecPlan {
        ExecPlan::default()
    }

    fn install_plan(
        &self,
        config: &Config,
        exe: &Path,
        home: &Path,
        remove: bool,
    ) -> Result<Vec<FilePlan>> {
        Ok(vec![FilePlan {
            path: home.join("example-hooks.json"),
            content: format!("{}\n", exe.display()),
            what: format!("{} pots, remove {remove}", config.pots.len()),
            before: None,
            backup: false,
        }])
    }
}

/// The adapter of every client in the worlds of these tests.
fn echo(_: ClientKind) -> &'static dyn Client {
    &Echo
}

/// What `plans` returns in a world without pots whose home is `home` and
/// whose only adapter is [`Echo`].
fn echoed_plan(home: &Path, exe: &Path, remove: bool) -> FilePlan {
    let config = Config {
        version: VERSION,
        settings: Settings::default(),
        profiles: Vec::new(),
        pots: Vec::new(),
    };
    let dirs = Dirs {
        home: home.to_path_buf(),
        config_file: home.join("config.toml"),
        state_dir: home.join("state"),
    };
    let store = Store::open(&dirs.state_dir).unwrap();
    let world = World {
        config: &config,
        store: &store,
        dirs: &dirs,
        env: &|_| None,
        clients: echo,
        program: "tokendealer",
        max_bytes: None,
        now: NOW,
    };
    let mut planned = plans(&world, ClientKind::Kiro, exe, remove).unwrap();
    assert_eq!(planned.len(), 1);
    planned.remove(0)
}

// plans

#[test]
fn plans_are_asked_of_the_adapter_the_world_names() {
    let home = tempfile::tempdir().unwrap();
    let planned = echoed_plan(home.path(), Path::new("/opt/example/tokendealer"), false);
    assert_eq!(planned.path, home.path().join("example-hooks.json"));
}

#[test]
fn plans_are_made_for_the_program_the_caller_names() {
    let home = tempfile::tempdir().unwrap();
    let planned = echoed_plan(home.path(), Path::new("/opt/example/tokendealer"), false);
    assert_eq!(planned.content, "/opt/example/tokendealer\n");
}

#[test]
fn plans_pass_on_whether_our_entries_are_to_be_removed() {
    let home = tempfile::tempdir().unwrap();
    let exe = Path::new("/opt/example/tokendealer");
    let whats = [false, true].map(|remove| echoed_plan(home.path(), exe, remove).what);
    assert_eq!(whats, ["0 pots, remove false", "0 pots, remove true"]);
}

// hook_command

#[test]
fn a_hook_command_is_the_program_then_hook_and_the_client() {
    let exe = Path::new("/usr/local/bin/tokendealer");
    let command = hook_command(exe, Shell::Posix, ClientKind::ClaudeCode, None).unwrap();
    assert_eq!(command, "/usr/local/bin/tokendealer hook claude-code");
}

#[test]
fn a_hook_command_ends_with_the_event_when_one_is_given() {
    let exe = Path::new("tokendealer");
    let event = Some("sessionStart");
    let command = hook_command(exe, Shell::Cmd, ClientKind::Copilot, event).unwrap();
    assert_eq!(command, "tokendealer hook copilot sessionStart");
}

#[test]
fn a_hook_command_quotes_its_program_for_the_shell_that_reads_it() {
    let exe = Path::new(r"C:\Users\Example User\bin\tokendealer.exe");
    let event = Some("preToolUse");
    let command = hook_command(exe, Shell::PowerShell, ClientKind::Copilot, event).unwrap();
    assert_eq!(
        command,
        r"& 'C:\Users\Example User\bin\tokendealer.exe' hook copilot preToolUse"
    );
}

#[test]
fn an_event_name_with_anything_but_ascii_letters_is_refused() {
    let exe = Path::new("/usr/local/bin/tokendealer");
    for event in [
        "pre-tool",
        "pre tool",
        "tool2",
        "stop;date",
        "$(date)",
        "arrêt",
    ] {
        let command = hook_command(exe, Shell::Posix, ClientKind::Kiro, Some(event));
        assert!(is_usage_error(&command), "{event}");
    }
}

#[test]
fn an_empty_event_name_is_refused() {
    let exe = Path::new("/usr/local/bin/tokendealer");
    let command = hook_command(exe, Shell::Posix, ClientKind::Kiro, Some(""));
    assert!(is_usage_error(&command));
}

#[test]
fn a_td_command_for_a_program_with_a_backtick_or_a_line_break_is_refused() {
    for path in [
        "/srv/a`b/tokendealer",
        "/srv/a\nb/tokendealer",
        "/srv/a\rb/tokendealer",
    ] {
        for client in ClientKind::ALL {
            let file = command_file(client, Path::new(path), &["work"], false);
            assert!(is_usage_error(&file), "{client} {path:?}");
        }
    }
    let fine = command_file(
        ClientKind::Kiro,
        Path::new("/srv/it's/tokendealer"),
        &[],
        false,
    );
    assert!(fine.is_ok());
}

#[test]
fn a_hook_command_for_a_program_that_cannot_be_quoted_is_refused() {
    let exe = Path::new(r"C:\100%\tokendealer.exe");
    let command = hook_command(exe, Shell::Cmd, ClientKind::Copilot, None);
    assert!(is_usage_error(&command));
}

#[test]
fn every_hook_command_we_write_is_recognised_as_ours() {
    let programs = [
        "/usr/local/bin/tokendealer",
        "/Users/example user/bin/tokendealer",
        "/home/o'brien/bin/tokendealer",
        r"C:\Tools\tokendealer.exe",
        r"C:\Users\Example User\bin\tokendealer.exe",
        r"C:\Users\O'Brien\bin\tokendealer.exe",
    ];
    for exe in programs.map(Path::new) {
        for shell in SHELLS {
            for client in ClientKind::ALL {
                for event in [None, Some("preToolUse")] {
                    let command = hook_command(exe, shell, client, event).unwrap();
                    assert!(is_ours(&command), "{command}");
                }
            }
        }
    }
}

// is_ours

#[test]
fn a_hook_command_with_a_directory_is_ours() {
    assert!(is_ours("/usr/local/bin/tokendealer hook claude-code"));
}

#[test]
fn a_hook_command_without_a_directory_is_ours() {
    assert!(is_ours("tokendealer hook kiro"));
}

#[test]
fn a_hook_command_with_a_quoted_program_is_ours() {
    assert!(is_ours(
        r#""/Users/example user/bin/tokendealer" hook copilot sessionStart"#
    ));
}

#[test]
fn a_hook_command_with_a_windows_program_is_ours() {
    assert!(is_ours(
        r#""C:\Program Files\tokendealer\tokendealer.exe" hook copilot preToolUse"#
    ));
}

#[test]
fn a_hook_command_in_the_powershell_form_is_ours() {
    assert!(is_ours(
        r"& 'C:\Users\Example User\bin\tokendealer.exe' hook copilot preToolUse"
    ));
}

#[test]
fn a_doubled_quote_inside_a_powershell_path_does_not_hide_our_program() {
    assert!(is_ours(
        r"& 'C:\Users\O''Brien\bin\tokendealer.exe' hook copilot sessionStart"
    ));
}

#[test]
fn another_program_behind_the_call_operator_is_not_ours() {
    assert!(!is_ours(
        r"& 'C:\Users\Example User\bin\othertool.exe' hook copilot preToolUse"
    ));
}

#[test]
fn a_statusline_command_with_a_chain_is_ours() {
    let chain = b64_encode("/home/example-user/bin/other-status.sh --short");
    assert!(is_ours(&format!(
        "tokendealer statusline --chain-b64 {chain}"
    )));
}

#[test]
fn a_posix_path_in_single_quotes_is_ours() {
    assert!(is_ours("'/opt/example tools/tokendealer' hook kiro"));
}

#[test]
fn an_escaped_quote_inside_a_posix_path_does_not_hide_our_program() {
    assert!(is_ours(r"'/home/o'\''brien/bin/tokendealer' hook kiro"));
}

#[test]
fn a_program_whose_name_only_contains_ours_is_not_ours() {
    assert!(!is_ours("python3 /opt/tokendealer_helper.py hook"));
    assert!(!is_ours("tokendealerx hook kiro"));
}

#[test]
fn another_program_with_the_same_arguments_is_not_ours() {
    assert!(!is_ours("/opt/bin/othertool hook claude-code"));
}

#[test]
fn our_name_as_an_argument_of_another_program_is_not_ours() {
    assert!(!is_ours("echo tokendealer hook"));
}

#[test]
fn a_command_of_ours_that_is_not_a_hook_is_not_ours() {
    assert!(!is_ours("tokendealer status"));
    assert!(!is_ours("tokendealer"));
}

#[test]
fn an_empty_command_is_not_ours() {
    assert!(!is_ours(""));
}

#[test]
fn text_glued_to_the_closing_quote_makes_another_program() {
    // A shell would run `/opt/example/tokendealerhook` with the argument `kiro`.
    assert!(!is_ours(r#""/opt/example/tokendealer"hook kiro"#));
    assert!(!is_ours("'/opt/example/tokendealer'hook kiro"));
}

#[test]
fn a_quote_that_never_closes_is_not_ours() {
    assert!(!is_ours(r#""/opt/example/tokendealer hook kiro"#));
    assert!(!is_ours("'/opt/example/tokendealer hook kiro"));
}

// quote_program

#[test]
fn a_plain_program_path_is_not_quoted_in_any_shell() {
    let path = "/usr/local/bin/tokendealer-0.1_x";
    for shell in SHELLS {
        assert_eq!(quote_program(Path::new(path), shell).unwrap(), path);
    }
}

#[test]
fn a_plain_windows_path_is_not_quoted_in_the_windows_shells() {
    let path = r"C:\Tools\tokendealer-0.1_x\tokendealer.exe";
    for shell in [Shell::Cmd, Shell::PowerShell] {
        assert_eq!(quote_program(Path::new(path), shell).unwrap(), path);
    }
}

#[test]
fn a_path_with_a_drive_letter_gets_forward_slashes_for_a_posix_shell() {
    let path = Path::new(r"C:\Tools\tokendealer.exe");
    let quoted = quote_program(path, Shell::Posix).unwrap();
    assert_eq!(quoted, "C:/Tools/tokendealer.exe");
}

#[test]
fn a_path_with_a_drive_letter_and_a_space_gets_slashes_and_single_quotes_on_posix() {
    let path = Path::new(r"C:\Users\Example User\bin\tokendealer.exe");
    let quoted = quote_program(path, Shell::Posix).unwrap();
    assert_eq!(quoted, "'C:/Users/Example User/bin/tokendealer.exe'");
}

#[test]
fn a_backslash_in_a_path_without_a_drive_letter_is_kept_and_quoted_on_posix() {
    let path = Path::new(r"/opt/odd\name/tokendealer");
    let quoted = quote_program(path, Shell::Posix).unwrap();
    assert_eq!(quoted, r"'/opt/odd\name/tokendealer'");
}

#[test]
fn a_program_path_with_a_space_gets_single_quotes_on_posix() {
    let path = Path::new("/Users/example user/bin/tokendealer");
    let quoted = quote_program(path, Shell::Posix).unwrap();
    assert_eq!(quoted, "'/Users/example user/bin/tokendealer'");
}

#[test]
fn a_single_quote_in_a_program_path_is_closed_escaped_and_reopened_on_posix() {
    let path = Path::new("/home/o'brien/bin/tokendealer");
    let quoted = quote_program(path, Shell::Posix).unwrap();
    assert_eq!(quoted, r"'/home/o'\''brien/bin/tokendealer'");
}

#[test]
fn a_program_path_with_a_space_gets_double_quotes_in_cmd() {
    let path = Path::new(r"C:\Program Files\tokendealer\tokendealer.exe");
    let quoted = quote_program(path, Shell::Cmd).unwrap();
    assert_eq!(quoted, r#""C:\Program Files\tokendealer\tokendealer.exe""#);
}

#[test]
fn a_program_path_with_a_space_gets_the_call_operator_and_single_quotes_in_powershell() {
    let path = Path::new(r"C:\Users\Example User\bin\tokendealer.exe");
    let quoted = quote_program(path, Shell::PowerShell).unwrap();
    assert_eq!(quoted, r"& 'C:\Users\Example User\bin\tokendealer.exe'");
}

#[test]
fn a_single_quote_in_a_program_path_is_doubled_in_powershell() {
    let path = Path::new(r"C:\Users\O'Brien\bin\tokendealer.exe");
    let quoted = quote_program(path, Shell::PowerShell).unwrap();
    assert_eq!(quoted, r"& 'C:\Users\O''Brien\bin\tokendealer.exe'");
}

#[test]
fn a_program_path_with_other_letters_is_quoted_in_every_shell() {
    let path = Path::new("/home/example-user/Büro/tokendealer");
    let quoted = SHELLS.map(|shell| quote_program(path, shell).unwrap());
    let expected = [
        "'/home/example-user/Büro/tokendealer'",
        "\"/home/example-user/Büro/tokendealer\"",
        "& '/home/example-user/Büro/tokendealer'",
    ];
    assert_eq!(quoted, expected);
}

#[test]
fn a_program_path_with_a_comma_or_an_equals_sign_is_quoted_in_every_shell() {
    for path in ["/opt/a,b/tokendealer", "/opt/a=b/tokendealer"] {
        let quoted = SHELLS.map(|shell| quote_program(Path::new(path), shell).unwrap());
        let expected = [
            format!("'{path}'"),
            format!("\"{path}\""),
            format!("& '{path}'"),
        ];
        assert_eq!(quoted, expected);
    }
}

#[test]
fn a_program_path_with_a_double_quote_is_refused_in_cmd() {
    let path = Path::new("C:\\Ex\"ample\\tokendealer.exe");
    assert!(is_usage_error(&quote_program(path, Shell::Cmd)));
}

#[test]
fn a_program_path_with_a_percent_sign_is_refused_in_cmd() {
    let path = Path::new(r"C:\100%\tokendealer.exe");
    assert!(is_usage_error(&quote_program(path, Shell::Cmd)));
}

#[test]
fn a_quoted_program_path_may_not_end_in_a_backslash_in_cmd() {
    let path = Path::new(r"C:\Example Tools\");
    assert!(is_usage_error(&quote_program(path, Shell::Cmd)));
}

#[test]
fn an_empty_program_path_is_refused_in_every_shell() {
    for shell in SHELLS {
        assert!(is_usage_error(&quote_program(Path::new(""), shell)));
    }
}

#[cfg(unix)]
#[test]
fn a_program_path_that_is_not_unicode_is_refused_in_every_shell() {
    use std::os::unix::ffi::OsStrExt;
    let path = Path::new(std::ffi::OsStr::from_bytes(b"/opt/example\xff/tokendealer"));
    for shell in SHELLS {
        assert!(is_usage_error(&quote_program(path, shell)));
    }
}

// quote_arg

#[test]
fn text_of_the_plain_characters_of_posix_is_not_quoted_there() {
    let text = "AZaz09/._-:+=,@%";
    assert_eq!(quote_arg(text, Shell::Posix).unwrap(), text);
}

#[test]
fn text_of_the_plain_characters_of_cmd_is_not_quoted_there() {
    let text = r"AZaz09/\._-:+=,@";
    assert_eq!(quote_arg(text, Shell::Cmd).unwrap(), text);
}

#[test]
fn text_of_the_plain_characters_of_powershell_is_not_quoted_there() {
    let text = r"AZaz09/\._-:+=";
    assert_eq!(quote_arg(text, Shell::PowerShell).unwrap(), text);
}

#[test]
fn a_backslash_is_not_plain_on_posix() {
    let quoted = quote_arg(r"C:\Tools", Shell::Posix).unwrap();
    assert_eq!(quoted, r"'C:\Tools'");
}

#[test]
fn an_argument_with_a_space_gets_single_quotes_on_posix() {
    let quoted = quote_arg("/home/example user/status.sh", Shell::Posix).unwrap();
    assert_eq!(quoted, "'/home/example user/status.sh'");
}

#[test]
fn a_single_quote_is_closed_escaped_and_reopened_on_posix() {
    let quoted = quote_arg("it's", Shell::Posix).unwrap();
    assert_eq!(quoted, r"'it'\''s'");
}

#[test]
fn what_a_posix_shell_would_expand_is_kept_literal_by_single_quotes() {
    let quoted = quote_arg("echo \"$HOME\" `date` ~ *", Shell::Posix).unwrap();
    assert_eq!(quoted, "'echo \"$HOME\" `date` ~ *'");
}

#[cfg(unix)]
#[test]
fn a_posix_shell_reads_a_quoted_argument_back_as_the_text_it_was() {
    let texts = [
        "it's",
        "'",
        "/home/example user/status.sh",
        "echo \"$HOME\" `date` ~ * \\ 100%",
        "two\nlines",
        "a=b,c@d:e+f%",
        "Büro",
        "",
    ];
    for text in texts {
        let quoted = quote_arg(text, Shell::Posix).unwrap();
        let read_back = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("printf %s {quoted}")])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(read_back.stdout).unwrap(), text);
    }
}

#[test]
fn an_argument_with_a_space_gets_double_quotes_in_cmd() {
    let quoted = quote_arg(r"C:\Example Tools\status.cmd", Shell::Cmd).unwrap();
    assert_eq!(quoted, r#""C:\Example Tools\status.cmd""#);
}

#[test]
fn an_argument_with_a_double_quote_is_refused_in_cmd() {
    assert!(is_usage_error(&quote_arg("say \"hi\"", Shell::Cmd)));
}

#[test]
fn an_argument_with_a_percent_sign_is_refused_in_cmd() {
    assert!(is_usage_error(&quote_arg("%EXAMPLE%", Shell::Cmd)));
}

#[test]
fn an_argument_that_needs_quotes_and_ends_in_a_backslash_is_refused_in_cmd() {
    assert!(is_usage_error(&quote_arg(r"C:\Example Tools\", Shell::Cmd)));
}

#[test]
fn a_plain_argument_may_end_in_a_backslash_in_cmd() {
    let text = r"C:\Tools\";
    assert_eq!(quote_arg(text, Shell::Cmd).unwrap(), text);
}

#[test]
fn an_argument_with_a_line_break_is_refused_in_cmd() {
    assert!(is_usage_error(&quote_arg("two\nlines", Shell::Cmd)));
    assert!(is_usage_error(&quote_arg("two\r\nlines", Shell::Cmd)));
}

#[test]
fn dollar_backtick_and_single_quote_are_kept_by_double_quotes_in_cmd() {
    let quoted = quote_arg("it's $HOME `date`", Shell::Cmd).unwrap();
    assert_eq!(quoted, "\"it's $HOME `date`\"");
}

#[test]
fn an_argument_with_a_space_gets_single_quotes_in_powershell() {
    let quoted = quote_arg(r"C:\Example Tools\status.ps1", Shell::PowerShell).unwrap();
    assert_eq!(quoted, r"'C:\Example Tools\status.ps1'");
}

#[test]
fn a_single_quote_is_doubled_in_powershell() {
    let quoted = quote_arg("it's", Shell::PowerShell).unwrap();
    assert_eq!(quoted, "'it''s'");
}

#[test]
fn a_typographic_single_quote_is_doubled_in_powershell() {
    for quote in ['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'] {
        let quoted = quote_arg(&format!("O{quote}Brien"), Shell::PowerShell).unwrap();
        assert_eq!(quoted, format!("'O{quote}{quote}Brien'"));
    }
}

#[test]
fn what_powershell_would_expand_is_kept_literal_by_single_quotes() {
    let quoted = quote_arg("say \"$env:HOME\" `n 100%", Shell::PowerShell).unwrap();
    assert_eq!(quoted, "'say \"$env:HOME\" `n 100%'");
}

#[test]
fn a_comma_and_an_at_sign_are_quoted_in_powershell() {
    assert_eq!(quote_arg("a,b", Shell::PowerShell).unwrap(), "'a,b'");
    assert_eq!(quote_arg("@name", Shell::PowerShell).unwrap(), "'@name'");
}

#[test]
fn an_argument_that_starts_with_a_dash_and_holds_a_dot_is_quoted_in_powershell() {
    let quoted = quote_arg("-config.file", Shell::PowerShell).unwrap();
    assert_eq!(quoted, "'-config.file'");
}

#[test]
fn an_option_without_a_dot_is_plain_in_powershell() {
    let text = "--chain-b64";
    assert_eq!(quote_arg(text, Shell::PowerShell).unwrap(), text);
}

#[test]
fn an_argument_with_other_letters_is_quoted_in_every_shell() {
    let quoted = SHELLS.map(|shell| quote_arg("Büro", shell).unwrap());
    assert_eq!(quoted, ["'Büro'", "\"Büro\"", "'Büro'"]);
}

#[test]
fn an_empty_argument_is_quoted_so_that_it_does_not_vanish() {
    let quoted = SHELLS.map(|shell| quote_arg("", shell).unwrap());
    assert_eq!(quoted, ["''", "\"\"", "''"]);
}

// shown_word

/// What `/bin/sh` takes the word `word` for: the one argument it hands
/// a command that is given nothing else.
#[cfg(unix)]
fn read_by_sh(word: &str) -> String {
    let script = format!("printf '%s' {word}");
    let output = std::process::Command::new("/bin/sh")
        .args(["-c", &script])
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn a_plain_path_is_shown_as_it_is() {
    let path = "/home/example-user/.local/bin/tokendealer";
    assert_eq!(shown_word(path, false), path);
}

#[test]
fn a_plain_windows_path_is_shown_as_it_is_for_cmd() {
    let path = r"C:\Users\example-user\bin\tokendealer.exe";
    assert_eq!(shown_word(path, true), path);
}

#[cfg(unix)]
#[test]
fn a_shell_reads_every_shown_word_as_the_path_it_was_made_from() {
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("mark");
    let substitution = format!("/srv/$(touch {})/bin", mark.display());
    let paths = [
        "/srv/it's/tokendealer",
        "/srv/Example User/tokendealer",
        "/srv/a \"quoted\" `date` name",
        "/srv/a=b,c/tokendealer",
        "/srv/back\\slash",
        substitution.as_str(),
    ];
    for path in paths {
        assert_eq!(read_by_sh(&shown_word(path, false)), path);
    }
    // Nothing inside a word was run on the way.
    assert!(!mark.exists());
}

#[test]
fn a_word_with_an_equals_sign_is_quoted_because_it_may_stand_first() {
    assert_eq!(shown_word("/srv/a=b/tool", false), "'/srv/a=b/tool'");
}

#[test]
fn a_windows_path_with_a_space_is_shown_in_double_quotes() {
    let path = r"C:\Example Tools\tokendealer.exe";
    assert_eq!(shown_word(path, true), format!("\"{path}\""));
}

#[test]
fn a_windows_path_that_a_shell_there_would_expand_is_shown_as_a_placeholder() {
    for path in [
        r"C:\Users\example-user\100% done",
        r"C:\Users\example-user\$(example)",
        r"C:\Users\example-user\$env:EXAMPLE",
        r"C:\Users\example-user\`example`",
        "C:\\Users\\example-user\\a\u{201c}; calc; \u{201d}b",
        "C:\\Users\\example-user\\a\u{201e}b",
        r"C:\Users\exämple-user\bin",
    ] {
        assert_eq!(shown_word(path, true), PLACEHOLDER, "{path}");
    }
    // A POSIX shell gets the path in single quotes, which expand nothing.
    assert_eq!(shown_word("/srv/100% $(x)", false), "'/srv/100% $(x)'");
}

// b64_encode and b64_decode

/// The test vectors of RFC 4648 section 10, without their padding.
const RFC_4648: [(&str, &str); 7] = [
    ("", ""),
    ("f", "Zg"),
    ("fo", "Zm8"),
    ("foo", "Zm9v"),
    ("foob", "Zm9vYg"),
    ("fooba", "Zm9vYmE"),
    ("foobar", "Zm9vYmFy"),
];

#[test]
fn base64_encodes_the_test_vectors_of_rfc_4648() {
    for (text, encoded) in RFC_4648 {
        assert_eq!(b64_encode(text), encoded);
    }
}

#[test]
fn base64_decodes_the_test_vectors_of_rfc_4648() {
    for (text, encoded) in RFC_4648 {
        assert_eq!(b64_decode(encoded).as_deref(), Some(text));
    }
}

#[test]
fn base64_writes_62_and_63_with_the_url_safe_characters() {
    // The standard alphabet would end these in `+` and `/`.
    assert_eq!(b64_encode("~~~"), "fn5-");
    assert_eq!(b64_encode("???"), "Pz8_");
}

#[test]
fn base64_reads_the_url_safe_characters_as_62_and_63() {
    assert_eq!(b64_decode("fn5-").as_deref(), Some("~~~"));
    assert_eq!(b64_decode("Pz8_").as_deref(), Some("???"));
}

#[test]
fn base64_brings_back_text_of_every_byte_length_from_0_to_64() {
    for len in 0..=64 {
        let text = text_of(len);
        assert_eq!(b64_decode(&b64_encode(&text)), Some(text));
    }
}

#[test]
fn base64_without_padding_is_four_characters_for_every_three_bytes_rounded_up() {
    for len in 0..=64 {
        let encoded = b64_encode(&text_of(len));
        assert_eq!(encoded.len(), (len * 4).div_ceil(3), "{len} bytes");
    }
}

#[test]
fn base64_brings_back_text_that_is_not_ascii() {
    let text = "'/home/example-user/Büro/status ✓.sh' --label \"🚂 100%\"";
    assert_eq!(b64_decode(&b64_encode(text)).as_deref(), Some(text));
}

#[test]
fn base64_text_needs_no_quoting_in_any_shell() {
    for len in 1..=64 {
        let encoded = b64_encode(&text_of(len));
        for shell in SHELLS {
            assert_eq!(quote_arg(&encoded, shell).unwrap(), encoded);
        }
    }
}

#[test]
fn base64_with_a_character_outside_the_alphabet_is_refused() {
    for encoded in ["Zm+v", "Zm/v", "Zg==", "Zm 9v", "Zm9v\n", "Zmé"] {
        assert_eq!(b64_decode(encoded), None, "{encoded:?}");
    }
}

#[test]
fn base64_of_a_length_no_text_encodes_to_is_refused() {
    for encoded in ["Z", "Zm9vY", "Zm9vYmFyZ"] {
        assert_eq!(b64_decode(encoded), None, "{encoded}");
    }
}

#[test]
fn base64_of_bytes_that_are_not_utf8_is_refused() {
    // 0xff, and 0x80 without a byte that leads it.
    for encoded in ["_w", "gA"] {
        assert_eq!(b64_decode(encoded), None, "{encoded}");
    }
}

// read_text

#[test]
fn a_missing_file_reads_as_none() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(read_text(&dir.path().join("missing.json")).unwrap(), None);
}

#[test]
fn a_text_file_reads_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, "{\r\n  \"example\": \"Büro\"\r\n}").unwrap();
    let text = read_text(&path).unwrap();
    assert_eq!(text.as_deref(), Some("{\r\n  \"example\": \"Büro\"\r\n}"));
}

#[test]
fn a_file_at_the_size_limit_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.json");
    fs::write(&path, vec![b' '; MAX_TEXT_BYTES]).unwrap();
    let text = read_text(&path).unwrap().unwrap();
    assert_eq!(text.len(), MAX_TEXT_BYTES);
}

#[test]
fn a_file_above_the_size_limit_is_refused_with_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.json");
    fs::write(&path, vec![b' '; MAX_TEXT_BYTES + 1]).unwrap();
    let error = read_text(&path).unwrap_err();
    assert!(matches!(error, Error::Io { path: named, .. } if named == path));
}

#[test]
fn a_file_that_is_not_text_is_refused_with_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, [b'{', 0xff, b'}']).unwrap();
    let error = read_text(&path).unwrap_err();
    assert!(matches!(error, Error::Io { path: named, .. } if named == path));
}

// diff

#[test]
fn texts_that_do_not_differ_show_none_of_their_lines() {
    assert_eq!(diff("a\nb\n", "a\nb\n"), "  ...\n");
}

#[test]
fn two_empty_texts_have_an_empty_diff() {
    assert_eq!(diff("", ""), "");
}

#[test]
fn added_lines_start_with_a_plus() {
    assert_eq!(diff("a\n", "a\nb\nc\n"), "  a\n+ b\n+ c\n");
}

#[test]
fn a_text_that_was_empty_is_all_additions() {
    assert_eq!(diff("", "a\nb\n"), "+ a\n+ b\n");
}

#[test]
fn removed_lines_start_with_a_minus() {
    assert_eq!(diff("a\nb\nc\n", "c\n"), "- a\n- b\n  c\n");
}

#[test]
fn a_changed_line_is_removed_and_then_added() {
    assert_eq!(diff("a\nb\nc\n", "a\nx\nc\n"), "  a\n- b\n+ x\n  c\n");
}

#[test]
fn lines_that_only_moved_position_are_kept() {
    let shown = diff("x\na\nb\nc\n", "a\nb\nc\ny\n");
    assert_eq!(shown, "- x\n  a\n  b\n  c\n+ y\n");
}

#[test]
fn the_longest_common_part_is_kept_not_the_first_match() {
    // Keeping the first `a` would leave one common line; the longest
    // common part is the two lines `b` and `a`.
    let shown = diff("a\nb\na\n", "b\na\nc\n");
    assert_eq!(shown, "- a\n  b\n  a\n+ c\n");
}

#[test]
fn the_three_lines_before_a_change_are_shown_whole() {
    let lines = numbered(3);
    let old = lines.concat();
    let new = format!("{old}added\n");
    let expected = format!("{}+ added\n", marked("  ", &lines));
    assert_eq!(diff(&old, &new), expected);
}

#[test]
fn of_the_lines_before_a_change_only_the_last_three_are_shown() {
    let old = numbered(4).concat();
    let new = format!("{old}added\n");
    let expected = ["  ...\n", "  line 2\n  line 3\n  line 4\n", "+ added\n"];
    assert_eq!(diff(&old, &new), expected.concat());
}

#[test]
fn of_the_lines_after_a_change_only_the_first_three_are_shown() {
    let old = numbered(4).concat();
    let new = format!("added\n{old}");
    let expected = ["+ added\n", "  line 1\n  line 2\n  line 3\n", "  ...\n"];
    assert_eq!(diff(&old, &new), expected.concat());
}

/// Two texts that differ in one line, with `between` unchanged lines
/// after it and one more change behind those.
fn two_changes(between: usize) -> (String, String) {
    let lines = numbered(between).concat();
    (format!("old\n{lines}"), format!("new\n{lines}added\n"))
}

#[test]
fn six_unchanged_lines_between_two_changes_are_shown_whole() {
    let (old, new) = two_changes(6);
    let lines = marked("  ", &numbered(6));
    let expected = format!("- old\n+ new\n{lines}+ added\n");
    assert_eq!(diff(&old, &new), expected);
}

#[test]
fn seven_unchanged_lines_between_two_changes_are_shortened_to_three_and_three() {
    let (old, new) = two_changes(7);
    let expected = [
        "- old\n+ new\n",
        "  line 1\n  line 2\n  line 3\n",
        "  ...\n",
        "  line 5\n  line 6\n  line 7\n",
        "+ added\n",
    ];
    assert_eq!(diff(&old, &new), expected.concat());
}

#[test]
fn the_head_and_the_tail_of_a_text_are_context_of_nothing() {
    let lines = numbered(20);
    let (first, second) = lines.split_at(10);
    let old = format!("{}old\n{}", first.concat(), second.concat());
    let new = format!("{}new\n{}", first.concat(), second.concat());
    let expected = [
        "  ...\n  line 8\n  line 9\n  line 10\n",
        "- old\n+ new\n",
        "  line 11\n  line 12\n  line 13\n  ...\n",
    ];
    assert_eq!(diff(&old, &new), expected.concat());
}

#[test]
fn long_runs_of_changed_lines_are_never_shortened() {
    let lines = numbered(10);
    assert_eq!(diff(&lines.concat(), ""), marked("- ", &lines));
    assert_eq!(diff("", &lines.concat()), marked("+ ", &lines));
}

#[test]
fn a_final_newline_that_goes_missing_is_a_change() {
    let shown = diff("a\nb\n", "a\nb");
    assert_eq!(shown, "  a\n- b\n+ b\n\\ No newline at end of file\n");
}

#[test]
fn a_final_newline_that_is_added_is_a_change() {
    let shown = diff("a\nb", "a\nb\nc\n");
    assert_eq!(shown, "  a\n- b\n\\ No newline at end of file\n+ b\n+ c\n");
}

#[test]
fn a_last_line_without_a_newline_in_both_texts_is_unchanged() {
    let shown = diff("a\nb", "x\nb");
    assert_eq!(shown, "- a\n+ x\n  b\n\\ No newline at end of file\n");
}

#[test]
fn a_line_ending_that_changes_is_spelled_out() {
    assert_eq!(diff("a\r\nb\n", "a\nb\n"), "- a\\r\n+ a\n  b\n");
}

#[test]
fn an_escape_sequence_in_a_file_is_shown_not_sent_to_the_terminal() {
    assert_eq!(diff("", "\u{1b}[2Jx\ty\n"), "+ \\u{1b}[2Jx\ty\n");
}

#[test]
fn texts_at_the_size_limit_are_still_compared_line_by_line() {
    let lines = numbered(2000);
    assert_eq!(lines.len() * lines.len(), MAX_DIFF_CELLS);
    let text = lines.concat();
    // Compared line by line the texts are equal; above the limit every
    // line would show as removed and added.
    assert_eq!(diff(&text, &text), "  ...\n");
}

#[test]
fn texts_above_the_size_limit_are_shown_as_removed_and_added_in_whole() {
    let old = numbered(2001);
    let new = numbered(2000);
    assert!(old.len() * new.len() > MAX_DIFF_CELLS);
    let expected = format!("{}{}", marked("- ", &old), marked("+ ", &new));
    assert_eq!(diff(&old.concat(), &new.concat()), expected);
}

// preview

#[test]
fn the_preview_of_an_unchanged_file_is_one_line() {
    let path = Path::new("/home/example-user/.example/hooks.json");
    let shown = preview(&plan(path, Some("{}\n"), "{}\n"));
    let expected = format!("{}: hooks for Example (unchanged)\n", path.display());
    assert_eq!(shown, expected);
}

#[test]
fn the_preview_of_a_changed_file_is_path_purpose_and_diff() {
    let path = Path::new("/home/example-user/.example/hooks.json");
    let shown = preview(&plan(path, Some("a\nb\n"), "a\nc\n"));
    let expected = format!(
        "{}: hooks for Example\n{}",
        path.display(),
        diff("a\nb\n", "a\nc\n")
    );
    assert_eq!(shown, expected);
}

#[test]
fn the_preview_of_a_missing_file_says_new_and_adds_every_line() {
    let path = Path::new("/home/example-user/.example/hooks.json");
    let shown = preview(&plan(path, None, "a\nb\n"));
    let expected = format!(
        "{}: hooks for Example (new file)\n+ a\n+ b\n",
        path.display()
    );
    assert_eq!(shown, expected);
}

#[test]
fn the_preview_of_a_removal_says_removed_and_takes_every_line_away() {
    let path = Path::new("/home/example-user/.example/hooks.json");
    let shown = preview(&removal(path, Some("a\nb\n")));
    let expected = format!(
        "{}: hooks for Example (removed)\n- a\n- b\n",
        path.display()
    );
    assert_eq!(shown, expected);
}

#[test]
fn the_preview_of_a_removal_without_a_file_says_unchanged() {
    let path = Path::new("/home/example-user/.example/hooks.json");
    let shown = preview(&removal(path, None));
    let expected = format!("{}: hooks for Example (unchanged)\n", path.display());
    assert_eq!(shown, expected);
}

#[test]
fn a_preview_compares_with_what_the_plan_was_made_from_not_with_the_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "changed since\n").unwrap();
    let shown = preview(&plan(&path, Some("old\n"), "new\n"));
    let expected = format!("{}: hooks for Example\n- old\n+ new\n", path.display());
    assert_eq!(shown, expected);
}

#[test]
fn every_preview_ends_with_a_newline() {
    let path = Path::new("/home/example-user/.example/hooks.json");
    let plans = [
        plan(path, Some("same"), "same"),
        plan(path, Some("old"), "new"),
        plan(path, None, "new"),
        plan(path, None, ""),
        plan(path, Some("old"), ""),
        removal(path, Some("old")),
        removal(path, Some("")),
        removal(path, None),
    ];
    for planned in plans {
        let shown = preview(&planned);
        assert!(shown.ends_with('\n'), "{shown:?}");
    }
}

/// A settings file as a client keeps it: a variable with its value at
/// its head, another value at its tail, and `filler` lines of other
/// settings between each of them and the one line a plan changes.
fn settings_with_values(filler: usize, changed: &str) -> String {
    let other: String = (1..=filler)
        .map(|n| format!("  \"example{n}\": {n},\n"))
        .collect();
    let head = "{\n  \"env\": {\n    \"EXAMPLE_TOKEN\": \"Zebrafinch-head\"\n  },\n";
    let tail = "  \"helper\": \"Zebrafinch-tail\"\n}\n";
    format!("{head}{other}  \"statusLine\": \"{changed}\",\n{other}{tail}")
}

#[test]
fn a_preview_shows_no_value_from_the_head_or_the_tail_of_the_file() {
    let path = Path::new("/home/example-user/.example/settings.json");
    let old = settings_with_values(8, "example-statusline");
    let new = settings_with_values(8, "tokendealer statusline");
    let shown = preview(&plan(path, Some(&old), &new));
    assert!(shown.contains("+   \"statusLine\": \"tokendealer statusline\","));
    assert!(!shown.contains("Zebrafinch"), "{shown}");
}

#[test]
fn a_preview_shows_three_lines_around_a_change_and_nothing_else() {
    let path = Path::new("/home/example-user/.example/settings.json");
    let old = settings_with_values(8, "example-statusline");
    let new = settings_with_values(8, "tokendealer statusline");
    let shown = preview(&plan(path, Some(&old), &new));
    let expected = [
        "/home/example-user/.example/settings.json: hooks for Example\n",
        "  ...\n",
        "    \"example6\": 6,\n    \"example7\": 7,\n    \"example8\": 8,\n",
        "-   \"statusLine\": \"example-statusline\",\n",
        "+   \"statusLine\": \"tokendealer statusline\",\n",
        "    \"example1\": 1,\n    \"example2\": 2,\n    \"example3\": 3,\n",
        "  ...\n",
    ];
    assert_eq!(shown, expected.concat());
}

/// A settings file whose last member is an `env` object, right behind
/// the one line a plan changes, so that its values are context of the
/// change.
fn settings_ending_in_env(changed: &str) -> String {
    [
        "{\n",
        &format!("  \"statusLine\": \"{changed}\",\n"),
        "  \"env\": {\n",
        "    \"EXAMPLE_TOKEN\": \"Zebrafinch-env\"\n",
        "  }\n",
        "}\n",
    ]
    .concat()
}

#[test]
fn a_preview_hides_a_value_of_env_that_stands_next_to_a_change() {
    let path = Path::new("/home/example-user/.example/settings.json");
    let old = settings_ending_in_env("example-statusline");
    let new = settings_ending_in_env("tokendealer statusline");
    let shown = preview(&plan(path, Some(&old), &new));
    assert!(!shown.contains("Zebrafinch"), "{shown}");
}

#[test]
fn a_line_with_a_hidden_value_stays_where_it_was_in_the_diff() {
    let path = Path::new("/home/example-user/.example/settings.json");
    let old = settings_ending_in_env("example-statusline");
    let new = settings_ending_in_env("tokendealer statusline");
    let shown = preview(&plan(path, Some(&old), &new));
    let expected = [
        "/home/example-user/.example/settings.json: hooks for Example\n",
        "  {\n",
        "-   \"statusLine\": \"example-statusline\",\n",
        "+   \"statusLine\": \"tokendealer statusline\",\n",
        "    \"env\": {\n",
        "      \"EXAMPLE_TOKEN\": \"…\"\n",
        "    }\n",
        "  ...\n",
    ];
    assert_eq!(shown, expected.concat());
}

#[test]
fn a_preview_hides_the_value_of_api_key_helper_on_a_line_that_changes() {
    let path = Path::new("/home/example-user/.example/settings.json");
    // A file on one line is removed and added as that one line.
    let old = "{\"apiKeyHelper\":\"echo Zebrafinch-helper\",\"statusLine\":\"example\"}\n";
    let new = "{\n  \"apiKeyHelper\": \"echo Zebrafinch-helper\",\n  \"statusLine\": \"x\"\n}\n";
    let shown = preview(&plan(path, Some(old), new));
    let expected = [
        "/home/example-user/.example/settings.json: hooks for Example\n",
        "- {\"apiKeyHelper\":\"…\",\"statusLine\":\"example\"}\n",
        "+ {\n+   \"apiKeyHelper\": \"…\",\n+   \"statusLine\": \"x\"\n+ }\n",
    ];
    assert_eq!(shown, expected.concat());
}

#[test]
fn a_preview_hides_a_value_of_env_in_a_file_that_is_removed() {
    let path = Path::new("/home/example-user/.example/settings.json");
    let old = settings_ending_in_env("example-statusline");
    let shown = preview(&removal(path, Some(&old)));
    assert!(!shown.contains("Zebrafinch"), "{shown}");
}

#[test]
fn a_preview_hides_a_value_of_env_in_a_file_that_is_new() {
    let path = Path::new("/home/example-user/.example/settings.json");
    let new = settings_ending_in_env("tokendealer statusline");
    let shown = preview(&plan(path, None, &new));
    assert!(!shown.contains("Zebrafinch"), "{shown}");
}

// masked

#[test]
fn a_text_value_inside_an_env_object_is_hidden() {
    let shown = masked("{\"env\": {\"EXAMPLE_TOKEN\": \"Zebrafinch\"}}");
    assert_eq!(shown, "{\"env\": {\"EXAMPLE_TOKEN\": \"…\"}}");
}

#[test]
fn an_empty_text_inside_an_env_object_is_hidden_like_any_other() {
    assert_eq!(
        masked("{\"env\": {\"A\": \"\"}}"),
        "{\"env\": {\"A\": \"…\"}}"
    );
}

#[test]
fn a_value_inside_an_env_object_that_is_no_text_is_kept() {
    let text = "{\"env\": {\"A\": 1, \"B\": true, \"C\": null}}";
    assert_eq!(masked(text), text);
}

#[test]
fn a_text_deeper_inside_an_env_object_is_hidden() {
    let shown = masked("{\"env\": {\"A\": [\"Zebrafinch\", {\"B\": \"Zebrafinch\"}]}}");
    assert_eq!(shown, "{\"env\": {\"A\": [\"…\", {\"B\": \"…\"}]}}");
}

#[test]
fn an_env_object_inside_another_member_is_hidden_as_well() {
    let shown = masked("{\"outer\": {\"env\": {\"A\": \"Zebrafinch\"}}}");
    assert_eq!(shown, "{\"outer\": {\"env\": {\"A\": \"…\"}}}");
}

#[test]
fn a_text_behind_an_env_object_is_kept() {
    let shown = masked("{\"env\": {\"A\": \"Zebrafinch\"}, \"model\": \"example-model\"}");
    assert_eq!(
        shown,
        "{\"env\": {\"A\": \"…\"}, \"model\": \"example-model\"}"
    );
}

#[test]
fn a_value_that_is_the_word_env_hides_nothing() {
    let text = "{\"kind\": \"env\", \"model\": {\"name\": \"example-model\"}}";
    assert_eq!(masked(text), text);
}

#[test]
fn a_list_named_env_is_no_env_object_and_is_kept() {
    let text = "{\"env\": [\"EXAMPLE=1\"]}";
    assert_eq!(masked(text), text);
}

#[test]
fn a_key_spelled_with_an_escape_is_still_env() {
    let shown = masked("{\"\\u0065nv\": {\"A\": \"Zebrafinch\"}}");
    assert_eq!(shown, "{\"\\u0065nv\": {\"A\": \"…\"}}");
}

#[test]
fn the_text_value_of_api_key_helper_is_hidden() {
    let shown = masked("{\"apiKeyHelper\": \"echo Zebrafinch\", \"model\": \"example\"}");
    assert_eq!(shown, "{\"apiKeyHelper\": \"…\", \"model\": \"example\"}");
}

#[test]
fn the_command_of_a_status_line_is_hidden_and_nothing_else_of_it() {
    let text = "{\"statusLine\": {\"type\": \"command\", \"command\": \"example --token Zebrafinch\", \
                    \"padding\": 0}, \"command\": \"example\", \"hooks\": {\"command\": \"x\"}}";
    let shown = masked(text);
    assert_eq!(
        shown,
        "{\"statusLine\": {\"type\": \"command\", \"command\": \"…\", \"padding\": 0}, \
             \"command\": \"example\", \"hooks\": {\"command\": \"x\"}}"
    );
}

#[test]
fn an_escaped_quote_does_not_end_a_hidden_value() {
    let shown = masked("{\"apiKeyHelper\": \"echo \\\"Zebrafinch\\\" x\"}");
    assert_eq!(shown, "{\"apiKeyHelper\": \"…\"}");
}

#[test]
fn a_hidden_value_that_never_ends_is_hidden_to_the_end() {
    let shown = masked("{\"apiKeyHelper\": \"Zebrafinch");
    assert_eq!(shown, "{\"apiKeyHelper\": \"…\"");
}

#[test]
fn hiding_keeps_every_line_of_a_text() {
    let text = settings_ending_in_env("example-statusline");
    assert_eq!(masked(&text).lines().count(), text.lines().count());
}

#[test]
fn a_line_break_inside_a_hidden_value_is_kept() {
    let shown = masked("{\"apiKeyHelper\": \"Zebra\nfinch\"}\n");
    assert_eq!(shown, "{\"apiKeyHelper\": \"…\"\n}\n");
}

#[test]
fn a_text_without_an_env_object_and_an_api_key_helper_is_kept_as_it_is() {
    let text = settings_with_values(2, "example-statusline").replace("\"env\"", "\"other\"");
    assert_eq!(masked(&text), text);
}

#[test]
fn a_text_that_is_not_json_is_kept_as_it_is() {
    let text = "#!/bin/sh\nprintf '%s\\n' \"example\" }]\n";
    assert_eq!(masked(text), text);
}

// shown_edits

#[test]
fn a_kept_line_that_the_old_text_hides_is_shown_hidden() {
    let edits = [(Mark::Keep, "same\n")];
    let shown = shown_edits(&edits, &["masked\n"], &["same\n"]);
    assert_eq!(shown, [(Mark::Keep, "masked\n")]);
}

#[test]
fn a_kept_line_that_the_new_text_hides_is_shown_hidden() {
    let edits = [(Mark::Keep, "same\n")];
    let shown = shown_edits(&edits, &["same\n"], &["masked\n"]);
    assert_eq!(shown, [(Mark::Keep, "masked\n")]);
}

#[test]
fn a_line_without_a_masked_form_is_never_shown_as_the_file_has_it() {
    let edits = [(Mark::Remove, "Zebrafinch\n"), (Mark::Add, "Zebrafinch\n")];
    let shown = shown_edits(&edits, &[], &[]);
    let hidden = [(Mark::Remove, HIDDEN_LINE), (Mark::Add, HIDDEN_LINE)];
    assert_eq!(shown, hidden);
}

// apply

#[test]
fn unchanged_content_writes_nothing_and_makes_no_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "{}\n").unwrap();
    let outcome = apply(&plan(&path, Some("{}\n"), "{}\n"), NOW).unwrap();
    let expected = Outcome {
        path: path.clone(),
        changed: false,
        backup: None,
    };
    assert_eq!(outcome, expected);
    assert_eq!(names(dir.path()), ["hooks.json"]);
}

#[test]
fn changed_content_is_put_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "old\n").unwrap();
    let outcome = apply(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
    assert!(outcome.changed);
    assert_eq!(fs::read(&path).unwrap(), b"new\n");
}

#[test]
fn a_file_changed_since_the_plan_was_made_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, "edited by the user\n").unwrap();
    let refused = apply(&plan(&path, Some("old\n"), "new\n"), NOW);
    assert!(is_io_error_at(&refused, &path));
    assert_eq!(fs::read(&path).unwrap(), b"edited by the user\n");
    assert_eq!(names(dir.path()), ["settings.json"]);
}

#[test]
fn a_file_that_grew_since_the_plan_was_made_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, "old\nand more\n").unwrap();
    let refused = apply(&plan(&path, Some("old\n"), "new\n"), NOW);
    assert!(is_io_error_at(&refused, &path));
    assert_eq!(fs::read(&path).unwrap(), b"old\nand more\n");
}

#[test]
fn a_file_that_appeared_since_the_plan_was_made_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "").unwrap();
    let refused = apply(&plan(&path, None, "new\n"), NOW);
    assert!(is_io_error_at(&refused, &path));
    assert_eq!(fs::read(&path).unwrap(), b"");
}

#[test]
fn a_file_that_vanished_since_the_plan_was_made_is_not_written_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    let refused = apply(&plan(&path, Some("old\n"), "new\n"), NOW);
    assert!(is_io_error_at(&refused, &path));
    assert_eq!(names(dir.path()), [""; 0]);
}

#[test]
fn a_file_that_already_holds_the_planned_content_by_another_hand_is_still_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "new\n").unwrap();
    let refused = apply(&plan(&path, Some("old\n"), "new\n"), NOW);
    assert!(is_io_error_at(&refused, &path));
}

#[test]
fn the_backup_holds_the_old_bytes_exactly() {
    let old = "{\r\n  \"example\": \"Büro\"\r\n}";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, old).unwrap();
    let outcome = apply(&plan(&path, Some(old), "{}\n"), NOW).unwrap();
    assert_eq!(fs::read(outcome.backup.unwrap()).unwrap(), old.as_bytes());
}

#[test]
fn the_backup_is_named_after_the_file_and_the_time() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "old\n").unwrap();
    let outcome = apply(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
    let expected = dir
        .path()
        .join(format!("hooks.json.tokendealer-backup-{NOW}"));
    assert_eq!(outcome.backup, Some(expected));
}

#[test]
fn a_file_that_is_ours_alone_is_replaced_without_a_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tokendealer.json");
    fs::write(&path, "old\n").unwrap();
    let outcome = apply(&own_file(&path, "old\n", "new\n"), NOW).unwrap();
    let expected = Outcome {
        path: path.clone(),
        changed: true,
        backup: None,
    };
    assert_eq!(outcome, expected);
    assert_eq!(names(dir.path()), ["tokendealer.json"]);
    assert_eq!(fs::read(&path).unwrap(), b"new\n");
}

#[test]
fn a_new_file_in_a_missing_directory_is_created_without_a_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example").join("hooks").join("hooks.json");
    let outcome = apply(&plan(&path, None, "new\n"), NOW).unwrap();
    let expected = Outcome {
        path: path.clone(),
        changed: true,
        backup: None,
    };
    assert_eq!(outcome, expected);
    assert_eq!(fs::read(&path).unwrap(), b"new\n");
}

#[test]
fn no_temporary_file_is_left_behind() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "old\n").unwrap();
    apply(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
    let backup = format!("hooks.json.tokendealer-backup-{NOW}");
    assert_eq!(names(dir.path()), ["hooks.json".to_string(), backup]);
}

/// Change the file at `path` from `old` to `new` at [`NOW`] and return
/// where its backup went.
fn changed_with_backup(path: &Path, old: &str, new: &str) -> PathBuf {
    let outcome = apply(&plan(path, Some(old), new), NOW).unwrap();
    outcome.backup.unwrap()
}

#[test]
fn a_backup_from_the_same_second_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "first\n").unwrap();
    let backup = changed_with_backup(&path, "first\n", "second\n");
    changed_with_backup(&path, "second\n", "third\n");
    assert_eq!(fs::read(&backup).unwrap(), b"first\n");
}

#[test]
fn a_second_change_in_the_same_second_gets_a_numbered_backup_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "first\n").unwrap();
    changed_with_backup(&path, "first\n", "second\n");
    let second = changed_with_backup(&path, "second\n", "third\n");
    let third = changed_with_backup(&path, "third\n", "fourth\n");
    let numbered = |count: u32| {
        dir.path()
            .join(format!("hooks.json.tokendealer-backup-{NOW}.{count}"))
    };
    assert_eq!((second.clone(), third), (numbered(1), numbered(2)));
    assert_eq!(fs::read(second).unwrap(), b"second\n");
    assert_eq!(fs::read(&path).unwrap(), b"fourth\n");
}

#[test]
fn a_change_is_refused_once_one_second_holds_too_many_backups() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "old\n").unwrap();
    let taken = |suffix: String| {
        let name = format!("hooks.json.tokendealer-backup-{NOW}{suffix}");
        fs::write(dir.path().join(name), "kept\n").unwrap();
    };
    taken(String::new());
    (1..MAX_BACKUPS_PER_SECOND).for_each(|count| taken(format!(".{count}")));
    let refused = apply(&plan(&path, Some("old\n"), "new\n"), NOW);
    assert!(is_io_error_at(&refused, &path));
    assert_eq!(fs::read(&path).unwrap(), b"old\n");
}

#[test]
fn empty_content_with_a_backup_empties_the_file_and_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "old\n").unwrap();
    let outcome = apply(&plan(&path, Some("old\n"), ""), NOW).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"");
    assert_eq!(fs::read(outcome.backup.unwrap()).unwrap(), b"old\n");
}

#[test]
fn a_removal_deletes_the_file_and_says_that_it_changed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tokendealer.json");
    fs::write(&path, "ours\n").unwrap();
    let outcome = apply(&removal(&path, Some("ours\n")), NOW).unwrap();
    let expected = Outcome {
        path: path.clone(),
        changed: true,
        backup: None,
    };
    assert_eq!(outcome, expected);
    assert_eq!(names(dir.path()), [""; 0]);
}

#[test]
fn a_removal_deletes_a_file_that_is_already_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tokendealer.json");
    fs::write(&path, "").unwrap();
    let outcome = apply(&removal(&path, Some("")), NOW).unwrap();
    assert!(outcome.changed);
    assert_eq!(names(dir.path()), [""; 0]);
}

#[test]
fn a_removal_of_a_file_that_is_not_there_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks").join("tokendealer.json");
    let outcome = apply(&removal(&path, None), NOW).unwrap();
    let expected = Outcome {
        path: path.clone(),
        changed: false,
        backup: None,
    };
    assert_eq!(outcome, expected);
    assert_eq!(names(dir.path()), [""; 0]);
}

#[test]
fn a_removal_leaves_a_file_that_changed_since_the_plan_was_made() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tokendealer.json");
    fs::write(&path, "edited by the user\n").unwrap();
    let refused = apply(&removal(&path, Some("ours\n")), NOW);
    assert!(is_io_error_at(&refused, &path));
    assert_eq!(fs::read(&path).unwrap(), b"edited by the user\n");
}

#[cfg(unix)]
#[test]
fn a_replaced_file_keeps_its_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, "old\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    apply(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
}

#[cfg(unix)]
#[test]
fn a_backup_can_be_read_by_its_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, "old\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let outcome = apply(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
    let backup = fs::metadata(outcome.backup.unwrap()).unwrap();
    assert_eq!(backup.permissions().mode() & 0o777, 0o600);
}

/// A settings file that holds `old`, kept in a directory of the user's own
/// and linked into the client's directory by a relative symbolic link, the
/// way a dotfiles repository does it. Returns the link and the real file.
#[cfg(unix)]
fn linked_file(dir: &Path, old: &str) -> (PathBuf, PathBuf) {
    let real = dir.join("dotfiles").join("settings.json");
    let link = dir.join("client").join("settings.json");
    fs::create_dir(dir.join("dotfiles")).unwrap();
    fs::create_dir(dir.join("client")).unwrap();
    fs::write(&real, old).unwrap();
    std::os::unix::fs::symlink("../dotfiles/settings.json", &link).unwrap();
    (link, real)
}

/// Whether there is a symbolic link at `path`.
#[cfg(unix)]
fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|entry| entry.file_type().is_symlink())
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_stays_a_link_when_its_file_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let (link, _) = linked_file(dir.path(), "old\n");
    apply(&plan(&link, Some("old\n"), "new\n"), NOW).unwrap();
    assert!(is_link(&link));
}

#[cfg(unix)]
#[test]
fn the_file_a_symbolic_link_leads_to_gets_the_new_content() {
    let dir = tempfile::tempdir().unwrap();
    let (link, real) = linked_file(dir.path(), "old\n");
    apply(&plan(&link, Some("old\n"), "new\n"), NOW).unwrap();
    assert_eq!(fs::read(&real).unwrap(), b"new\n");
}

#[cfg(unix)]
#[test]
fn the_backup_of_a_linked_file_lies_next_to_the_real_file() {
    let dir = tempfile::tempdir().unwrap();
    let (link, _) = linked_file(dir.path(), "old\n");
    apply(&plan(&link, Some("old\n"), "new\n"), NOW).unwrap();
    let backup = format!("settings.json.tokendealer-backup-{NOW}");
    assert_eq!(names(&dir.path().join("client")), ["settings.json"]);
    assert_eq!(
        names(&dir.path().join("dotfiles")),
        ["settings.json".to_string(), backup]
    );
}

#[cfg(unix)]
#[test]
fn the_outcome_names_the_path_of_the_plan_not_the_real_file() {
    let dir = tempfile::tempdir().unwrap();
    let (link, _) = linked_file(dir.path(), "old\n");
    let outcome = apply(&plan(&link, Some("old\n"), "new\n"), NOW).unwrap();
    assert_eq!(outcome.path, link);
}

#[cfg(unix)]
#[test]
fn a_linked_file_changed_since_the_plan_was_made_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let (link, real) = linked_file(dir.path(), "edited by the user\n");
    let refused = apply(&plan(&link, Some("old\n"), "new\n"), NOW);
    assert!(is_io_error_at(&refused, &link));
    assert_eq!(fs::read(&real).unwrap(), b"edited by the user\n");
}

#[cfg(unix)]
#[test]
fn a_link_to_a_file_that_is_not_there_yet_stays_a_link_and_gets_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let (link, real) = linked_file(dir.path(), "old\n");
    fs::remove_file(&real).unwrap();
    apply(&plan(&link, None, "new\n"), NOW).unwrap();
    assert!(is_link(&link));
    assert_eq!(fs::read(&real).unwrap(), b"new\n");
}

#[cfg(unix)]
#[test]
fn a_link_that_leads_to_a_link_is_followed_to_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let (link, real) = linked_file(dir.path(), "old\n");
    let outer = dir.path().join("settings.json");
    std::os::unix::fs::symlink(&link, &outer).unwrap();
    apply(&plan(&outer, Some("old\n"), "new\n"), NOW).unwrap();
    assert!(is_link(&outer) && is_link(&link));
    assert_eq!(fs::read(&real).unwrap(), b"new\n");
}

#[cfg(unix)]
#[test]
fn links_that_lead_in_a_circle_are_an_error_that_names_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let (one, other) = (dir.path().join("one.json"), dir.path().join("other.json"));
    std::os::unix::fs::symlink("other.json", &one).unwrap();
    std::os::unix::fs::symlink("one.json", &other).unwrap();
    let refused = apply(&plan(&one, None, "new\n"), NOW);
    assert!(is_io_error_at(&refused, &one));
}

#[cfg(unix)]
#[test]
fn a_removal_deletes_the_link_and_not_the_file_it_leads_to() {
    let dir = tempfile::tempdir().unwrap();
    let (link, real) = linked_file(dir.path(), "ours\n");
    let outcome = apply(&removal(&link, Some("ours\n")), NOW).unwrap();
    assert!(outcome.changed);
    assert_eq!(names(&dir.path().join("client")), [""; 0]);
    assert_eq!(fs::read(&real).unwrap(), b"ours\n");
}

#[test]
fn a_path_without_a_file_name_is_an_error_that_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing").join("..");
    let refused = apply(&plan(&path, None, "new\n"), NOW);
    assert!(is_io_error_at(&refused, &path));
}
