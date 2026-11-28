//! Quoting a program and an argument for each shell.

use super::*;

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
    // A trailing backslash would escape the closing quote of the word.
    assert_eq!(shown_word(r"C:\Example User\", true), PLACEHOLDER);
    // A POSIX shell gets the path in single quotes, which expand nothing.
    assert_eq!(shown_word("/srv/100% $(x)", false), "'/srv/100% $(x)'");
}

// b64_encode and b64_decode
