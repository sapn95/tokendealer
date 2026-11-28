use super::*;

#[test]
fn every_remote_section_counts() {
    let upstream = "https://git.example.com/platform/repo.git";
    let config = config_with(&[("origin", ORIGIN), ("upstream", upstream)]);
    assert_eq!(remote_urls(&config), [ORIGIN, upstream]);
}

#[test]
fn a_remote_with_several_urls_gives_all_of_them() {
    let mirror = "https://mirror.example.com/team/repo.git";
    let config = format!("[remote \"origin\"]\n\turl = {ORIGIN}\n\turl = {mirror}\n");
    assert_eq!(remote_urls(&config), [ORIGIN, mirror]);
}

#[test]
fn a_section_name_is_read_in_any_case() {
    assert_eq!(urls_below("[REMOTE \"origin\"]"), [ORIGIN]);
    assert_eq!(urls_below("[Remote \"origin\"]"), [ORIGIN]);
}

#[test]
fn spaces_and_tabs_around_a_section_header_do_not_matter() {
    assert_eq!(urls_below("[remote \t  \"origin\"]"), [ORIGIN]);
    assert_eq!(urls_below(" \t[remote \"origin\"]  "), [ORIGIN]);
}

#[test]
fn an_escaped_quote_does_not_end_a_subsection_name() {
    assert_eq!(urls_below("[remote \"the \\\"old\\\" one\"]"), [ORIGIN]);
    assert_eq!(urls_below("[remote \"back\\\\slash\"]"), [ORIGIN]);
}

#[test]
fn a_bracket_in_a_subsection_name_does_not_end_the_header() {
    assert_eq!(urls_below("[remote \"a]b\"]"), [ORIGIN]);
}

#[test]
fn the_old_dotted_header_names_a_remote_too() {
    assert_eq!(urls_below("[remote.origin]"), [ORIGIN]);
}

#[test]
fn a_remote_section_without_a_name_does_not_count() {
    assert_eq!(urls_below("[remote]"), Vec::<String>::new());
}

#[test]
fn a_header_that_cannot_be_read_starts_no_remote() {
    assert_eq!(urls_below("[remote \"origin\""), Vec::<String>::new());
    assert_eq!(urls_below("[remote \"origin]"), Vec::<String>::new());
    assert_eq!(urls_below("[remote origin]"), Vec::<String>::new());
}

#[test]
fn a_header_that_cannot_be_read_ends_the_remote_before_it() {
    let config = format!("[remote \"origin\"]\n[broken\n\turl = {ORIGIN}\n");
    assert_eq!(remote_urls(&config), Vec::<String>::new());
}

#[test]
fn a_url_key_in_another_section_is_ignored() {
    let config = format!(
        "[submodule \"lib\"]\n\turl = https://git.example.com/team/library.git\n\
             [url \"git@git.example.com:\"]\n\tinsteadOf = https://git.example.com/\n\
             [remote-settings \"origin\"]\n\turl = https://git.example.com/team/other.git\n\
             [remote \"origin\"]\n\turl = {ORIGIN}\n\
             [branch \"main\"]\n\turl = https://git.example.com/team/branch.git\n"
    );
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_url_key_before_any_section_is_ignored() {
    let config = format!(
        "url = https://git.example.com/team/stray.git\n[remote \"origin\"]\n\turl = {ORIGIN}\n"
    );
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn pushurl_is_ignored() {
    let config = format!(
        "[remote \"origin\"]\n\tpushurl = git@push.example.com:team/repo.git\n\
             \turl = {ORIGIN}\n"
    );
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_key_is_read_in_any_case() {
    assert_eq!(urls_of_line(&format!("\tURL = {ORIGIN}")), [ORIGIN]);
}

#[test]
fn blanks_around_a_key_and_its_value_do_not_matter() {
    assert_eq!(urls_of_line(&format!("url={ORIGIN}")), [ORIGIN]);
    assert_eq!(
        urls_of_line(&format!(" \t url \t = \t {ORIGIN} \t ")),
        [ORIGIN]
    );
}

#[test]
fn a_key_may_follow_its_header_on_the_same_line() {
    let config = format!("[remote \"origin\"] url = {ORIGIN}\n");
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_key_without_a_value_is_not_a_url() {
    assert_eq!(urls_of_line("\turl"), Vec::<String>::new());
}

#[test]
fn a_comment_line_is_ignored() {
    let config = format!(
        "[remote \"origin\"]\n\t# url = https://git.example.com/team/hash.git\n\
             \t; url = https://git.example.com/team/semicolon.git\n\turl = {ORIGIN}\n"
    );
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_comment_after_a_value_is_not_part_of_it() {
    assert_eq!(
        urls_of_line(&format!("\turl = {ORIGIN} # the main one")),
        [ORIGIN]
    );
    assert_eq!(
        urls_of_line(&format!("\turl = {ORIGIN} ; the main one")),
        [ORIGIN]
    );
}

#[test]
fn a_comment_after_a_header_is_ignored() {
    assert_eq!(
        urls_below("[remote \"origin\"] # url = elsewhere"),
        [ORIGIN]
    );
}

#[test]
fn quotes_around_a_value_are_not_part_of_it() {
    assert_eq!(urls_of_line(&format!("\turl = \"{ORIGIN}\"")), [ORIGIN]);
}

#[test]
fn a_quoted_value_keeps_its_blanks_and_comment_characters() {
    let url = "https://git.example.com/team/a repo; #1 ";
    assert_eq!(urls_of_line(&format!("\turl = \"{url}\" # note")), [url]);
}

#[test]
fn an_escaped_character_in_a_value_stands_for_itself() {
    assert_eq!(
        urls_of_line("\turl = \"https://git.example.com/team/a\\\"b\\\\c\""),
        ["https://git.example.com/team/a\"b\\c"]
    );
}

#[test]
fn the_escapes_git_defines_are_read() {
    assert_eq!(urls_of_line("\turl = \"a\\tb\\nc\\bd\""), ["a\tb\nc\u{8}d"]);
}

#[test]
fn a_backslash_before_another_character_makes_the_value_invalid() {
    // Git rejects the line; read as `repo` it would be another repository.
    assert_eq!(
        urls_of_line("\turl = https://git.example.com/team/re\\po"),
        Vec::<String>::new()
    );
}

#[test]
fn a_rejected_value_does_not_hide_the_keys_after_it() {
    let config =
        format!("[remote \"origin\"]\n\turl = https://git.example.com/re\\po\n\turl = {ORIGIN}\n");
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_rejected_value_uses_up_the_lines_it_continues_on() {
    // The second line is part of the invalid value, not a key of its own.
    let config = format!(
        "[remote \"origin\"]\n\turl = https://git.example.com/\\x\\\nurl = https://git.example.com/other\n\
         \turl = {ORIGIN}\n"
    );
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_quote_that_is_not_closed_makes_the_value_invalid() {
    assert_eq!(
        urls_of_line("\turl = \"https://git.example.com/team/repo"),
        Vec::<String>::new()
    );
}

#[test]
fn a_quote_closed_on_a_continuation_line_is_fine() {
    let config = format!(
        "[remote \"origin\"]\n\turl = \"{}\\\n{}\"\n",
        &ORIGIN[..10],
        &ORIGIN[10..]
    );
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_continuation_without_a_next_line_makes_the_value_invalid() {
    // As the bound on reading a config leaves it when it cuts the second
    // line of `url = git@git.example.com:team/repo\` + `-private.git`.
    let config = "[remote \"origin\"]\n\turl = git@git.example.com:team/repo\\\n";
    assert_eq!(remote_urls(config), Vec::<String>::new());
}

#[test]
fn a_backslash_at_the_end_of_a_line_continues_the_value() {
    let (first, second) = ORIGIN.split_at(ORIGIN.len() / 2);
    let config = format!(
        "[remote \"origin\"]\n\turl = {first}\\\n{second}\n\
             \tfetch = +refs/heads/*:refs/remotes/origin/*\n"
    );
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_continued_value_of_another_key_hides_no_url() {
    let config = format!(
        "[remote \"origin\"]\n\tfetch = +refs/heads/*:\\\nrefs/remotes/origin/*\n\
             \turl = {ORIGIN}\n"
    );
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_comment_that_ends_in_a_backslash_does_not_swallow_the_next_line() {
    let config = format!("[remote \"origin\"]\n\t# C:\\repos\\\n\turl = {ORIGIN}\n");
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn crlf_line_endings_are_read_like_lf() {
    let config = config_with(&[("origin", ORIGIN)]).replace('\n', "\r\n");
    assert!(config.contains("\r\n"));
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn a_byte_order_mark_before_the_first_header_is_skipped() {
    let config = format!("\u{feff}[remote \"origin\"]\n\turl = {ORIGIN}\n");
    assert_eq!(remote_urls(&config), [ORIGIN]);
}

#[test]
fn the_scp_form_becomes_host_and_path() {
    assert_eq!(normalize_remote(ORIGIN).as_deref(), Some(ORIGIN_SHORT));
    assert_eq!(
        normalize_remote("git.example.com:team/repo").as_deref(),
        Some(ORIGIN_SHORT)
    );
}

#[test]
fn a_repository_with_an_include_is_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let config = format!(
        "{}[include]\n\tpath = ~/example.inc\n",
        config_with(&[("origin", ORIGIN)])
    );
    repository(&root, config);
    assert!(has_include(&root.join("src"), tmp.path()));
    let plain = tmp.path().join("plain");
    repository(&plain, config_with(&[("origin", ORIGIN)]));
    assert!(!has_include(&plain, tmp.path()));
}
