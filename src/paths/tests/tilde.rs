//! The home directory written as `~`.

use super::*;

#[test]
fn a_leading_tilde_in_a_value_is_the_home_directory() {
    let home = Path::new("/home/example-user");
    assert_eq!(home_text("~", home), "/home/example-user");
    assert_eq!(
        home_text("~/.example", home),
        Path::new("/home/example-user")
            .join(".example")
            .to_string_lossy()
    );
}

#[test]
fn on_windows_a_leading_tilde_and_backslash_in_a_value_is_the_home_directory() {
    let home = Path::new(WINDOWS_HOME);
    let expanded = home_text_on("~\\.example", home, true);
    assert_eq!(expanded, format!("{WINDOWS_HOME}\\.example"));
    assert_eq!(home_text_on("~\\.example", home, false), "~\\.example");
}

#[test]
fn a_tilde_and_backslash_is_the_home_directory_on_windows_only() {
    let home = Path::new("/home/example-user");
    assert_eq!(
        expand_tilde_on("~\\work", Path::new(WINDOWS_HOME), true).as_os_str(),
        "C:\\Users\\example-user\\work"
    );
    assert_eq!(
        expand_tilde_on("~\\work", home, false),
        Path::new("~\\work")
    );
    assert_eq!(
        expand_tilde_on("~/work", home, false).as_os_str(),
        "/home/example-user/work"
    );
}

#[test]
fn a_tilde_is_expanded_with_the_separator_of_the_platform_asked_about() {
    // Compared as text: a path compares equal to another spelling of
    // itself on Windows, and the spelling is what is tested.
    let unix = Path::new("/home/example-user");
    assert_eq!(
        expand_tilde_on("~/work/*", unix, false).as_os_str(),
        "/home/example-user/work/*"
    );
    assert_eq!(
        expand_tilde_on("~/", Path::new("/home/example-user/"), false).as_os_str(),
        "/home/example-user/"
    );
    let windows = Path::new("C:\\Users\\example-user");
    assert_eq!(
        expand_tilde_on("~/work", windows, true).as_os_str(),
        "C:\\Users\\example-user\\work"
    );
    assert_eq!(
        expand_tilde_on("~/work", Path::new("C:\\"), true).as_os_str(),
        "C:\\work"
    );
}

#[test]
fn a_tilde_anywhere_else_in_a_value_stays_as_it_is() {
    let home = Path::new("/home/example-user");
    for text in ["a~/b", "~user/x", "plain", ""] {
        assert_eq!(home_text(text, home), text);
    }
}

#[test]
fn a_lone_tilde_is_the_home_directory() {
    let home = Path::new(UNIX_HOME);
    assert_eq!(expand_tilde("~", home), home);
}

#[test]
fn a_leading_tilde_and_slash_is_replaced_by_the_home_directory() {
    let home = Path::new(UNIX_HOME);
    assert_eq!(expand_tilde("~/work/repo", home), home.join("work/repo"));
    assert_eq!(expand_tilde("~/", home), home);
}

#[test]
fn a_leading_tilde_and_backslash_is_replaced_by_the_home_directory() {
    let home = Path::new(WINDOWS_HOME);
    let expanded = expand_tilde_on("~\\work", home, true);
    assert_eq!(expanded.as_os_str(), "C:\\Users\\example-user\\work");
}

#[test]
fn a_tilde_with_a_user_name_is_not_expanded() {
    let home = Path::new(UNIX_HOME);
    assert_eq!(
        expand_tilde("~example-user/work", home),
        Path::new("~example-user/work")
    );
}

#[test]
fn a_tilde_that_does_not_lead_is_not_expanded() {
    let home = Path::new(UNIX_HOME);
    assert_eq!(expand_tilde("/srv/~/work", home), Path::new("/srv/~/work"));
    assert_eq!(expand_tilde("work/~", home), Path::new("work/~"));
}

#[test]
fn text_without_a_tilde_is_returned_unchanged() {
    let home = Path::new(UNIX_HOME);
    assert_eq!(expand_tilde("/srv/work", home), Path::new("/srv/work"));
    assert_eq!(expand_tilde("work", home), Path::new("work"));
    assert_eq!(expand_tilde("", home), Path::new(""));
}

#[test]
fn an_expanded_tilde_never_leaves_the_home_directory() {
    let home = Path::new(UNIX_HOME);
    assert_eq!(
        expand_tilde("~//etc/example", home),
        home.join("etc/example")
    );
    let on_windows = expand_tilde_on("~/\\etc\\example", Path::new(WINDOWS_HOME), true);
    assert_eq!(
        on_windows.as_os_str(),
        "C:\\Users\\example-user\\etc\\example"
    );
    // Off Windows the backslash starts a name below the home directory.
    assert_eq!(
        expand_tilde_on("~/\\etc\\example", home, false).as_os_str(),
        "/home/example-user/\\etc\\example"
    );
}

#[test]
fn nothing_is_put_before_the_rest_when_the_home_directory_is_empty() {
    assert_eq!(
        expand_tilde_on("~/work", Path::new(""), false),
        PathBuf::from("work")
    );
}
