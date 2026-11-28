//! What the preview shows of a plan.

use super::*;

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
