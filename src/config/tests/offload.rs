//! The `[offload]` table.

use super::*;

/// A configuration whose private Claude Code pot work may offload to, with
/// these lines in its `[offload]` table.
fn offload_text(lines: &str) -> String {
    format!(
        "version = 1\n\
         [[profile]]\nname = \"work\"\n\
         [[profile]]\nname = \"private\"\n\
         [[pot]]\nid = \"claude-max\"\nclient = \"claude-code\"\nprofiles = [\"private\"]\n\
         [[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n\
         [offload]\n{lines}\n"
    )
}

#[test]
fn without_the_table_there_is_no_offload() {
    assert_eq!(Config::parse(VALID).unwrap().offload, None);
}

#[test]
fn the_table_defaults_to_off_and_to_the_limits_of_the_design() {
    let offload = Config::parse(&offload_text("")).unwrap().offload.unwrap();
    assert_eq!(offload, Offload::default());
    assert!(!offload.enabled);
    assert_eq!(offload.pot, "claude-max");
    assert_eq!(offload.from, ["work"]);
    assert_eq!(offload.max_mode, RunMode::Write);
    assert_eq!(offload.min_left_percent, 25);
    assert_eq!(offload.max_runs_per_day, 6);
    assert!((offload.max_daily_usd - 5.0).abs() < f64::EPSILON);
    assert!(offload.refresh_between_runs);
    assert!(offload.hosts.is_empty() && offload.collected_markers.is_empty());
}

#[test]
fn every_key_can_be_set() {
    let text = offload_text(
        "enabled = true\npot = \"claude-max\"\nfrom = [\"work\"]\nmax_mode = \"read\"\n\
         min_left_percent = 40\nmax_reading_age_hours = 2\nrefresh_between_runs = false\n\
         max_runs_per_day = 3\nmax_daily_usd = 1.5\ntimeout_secs = 60\nbudget_usd = 0.5\n\
         max_task_bytes = 100\nmax_code_lines = 0\nmax_output_bytes = 2048\nmax_files = 0\n\
         keep_hours = 1\ndir = \"~/runs\"\nprogram = \"/opt/claude\"\n\
         hosts = [\"example.com\"]\nticket_prefixes = [\"ABC\"]\nmarkers = [\"example-team\"]\n\
         collected_markers = [\"example-repo\"]",
    );
    let offload = Config::parse(&text).unwrap().offload.unwrap();
    assert!(offload.enabled);
    assert_eq!(offload.max_mode, RunMode::Read);
    assert_eq!(offload.dir, "~/runs");
    assert_eq!(offload.markers, ["example-team"]);
}

#[test]
fn an_unknown_key_is_refused() {
    let message = refusal(&offload_text("home = \"~/.other\""));
    assert!(message.contains("unknown key"), "{message}");
}

#[test]
fn the_pot_must_be_a_claude_code_pot_that_takes_tasks() {
    let missing = refusal(&offload_text("pot = \"other\""));
    assert!(missing.contains("not a pot"), "{missing}");
    let kiro = refusal(&offload_text("pot = \"kiro-work\"\nfrom = [\"private\"]"));
    assert!(kiro.contains("not a claude-code pot"), "{kiro}");
    let text = offload_text("").replace(
        "profiles = [\"private\"]\n",
        "profiles = [\"private\"]\nexecutor = false\n",
    );
    assert!(refusal(&text).contains("executor = false"));
}

#[test]
fn from_must_name_profiles_the_pot_is_not_for() {
    assert!(refusal(&offload_text("from = []")).contains("offload.from is empty"));
    assert!(refusal(&offload_text("from = [\"nobody\"]")).contains("not a profile"));
    assert!(refusal(&offload_text("from = [\"private\"]")).contains("may use offload.pot"));
}

#[test]
fn the_mode_full_is_never_allowed() {
    assert!(refusal(&offload_text("max_mode = \"full\"")).contains("offload.max_mode is full"));
}

#[test]
fn each_number_outside_its_range_is_refused() {
    for (line, key) in [
        ("min_left_percent = 0", "min_left_percent"),
        ("min_left_percent = 100", "min_left_percent"),
        ("max_reading_age_hours = 0", "max_reading_age_hours"),
        ("max_reading_age_hours = 169", "max_reading_age_hours"),
        ("max_runs_per_day = 0", "max_runs_per_day"),
        ("max_runs_per_day = 101", "max_runs_per_day"),
        ("timeout_secs = 0", "timeout_secs"),
        ("timeout_secs = 3601", "timeout_secs"),
        ("max_task_bytes = 0", "max_task_bytes"),
        ("max_task_bytes = 65537", "max_task_bytes"),
        ("max_code_lines = 1001", "max_code_lines"),
        ("max_output_bytes = 1023", "max_output_bytes"),
        ("max_output_bytes = 16777217", "max_output_bytes"),
        ("max_files = 501", "max_files"),
        ("keep_hours = 0", "keep_hours"),
        ("keep_hours = 169", "keep_hours"),
        ("max_daily_usd = 0.0", "max_daily_usd"),
        ("max_daily_usd = 1000.5", "max_daily_usd"),
        ("budget_usd = -1.0", "max_daily_usd and budget_usd"),
        ("budget_usd = nan", "max_daily_usd and budget_usd"),
        ("budget_usd = inf", "max_daily_usd and budget_usd"),
    ] {
        let message = refusal(&offload_text(line));
        assert!(
            message.contains(&format!("offload.{key}")),
            "{line}: {message}"
        );
    }
}

#[test]
fn paths_must_be_absolute_or_below_home() {
    for line in [
        "dir = \"runs\"",
        "dir = \"$TOKENDEALER_STATE/x\"",
        "dir = \"/tmp/TOKENDEALER_x\"",
        "program = \"claude\"",
        "program = \"/opt/a\\nb\"",
    ] {
        let message = refusal(&offload_text(line));
        assert!(
            message.contains("must be an absolute path"),
            "{line}: {message}"
        );
    }
    for line in ["dir = \"/srv/runs\"", "dir = \"~/runs\"", "program = \"\""] {
        assert!(Config::parse(&offload_text(line)).is_ok(), "{line}");
    }
}

#[test]
fn a_bad_list_entry_is_named_by_its_place_and_never_quoted() {
    for (line, key) in [
        ("hosts = [\"example.com\", \"x\"]", "hosts entry 2"),
        ("markers = [\" example-team\"]", "markers entry 1"),
        (
            "collected_markers = [\"a\\tb\"]",
            "collected_markers entry 1",
        ),
    ] {
        let message = refusal(&offload_text(line));
        assert!(
            message.contains(&format!("offload.{key}")),
            "{line}: {message}"
        );
        assert!(!message.contains("example"), "{message}");
    }
    let prefix = refusal(&offload_text("ticket_prefixes = [\"AB-1\"]"));
    assert!(
        prefix.contains("offload.ticket_prefixes entry 1"),
        "{prefix}"
    );
    let long = format!("markers = [\"{}\"]", "m".repeat(101));
    assert!(refusal(&offload_text(&long)).contains("offload.markers entry 1"));
}

#[test]
fn the_lists_together_hold_at_most_the_limit() {
    let entries: Vec<String> = (0..=MAX_MARKERS).map(|n| format!("\"m{n}\"")).collect();
    let message = refusal(&offload_text(&format!("markers = [{}]", entries.join(","))));
    assert!(message.contains("2001 entries together"), "{message}");
}

#[test]
fn the_settings_switch_is_on_by_default() {
    assert!(Config::parse(VALID).unwrap().settings.offload);
}
