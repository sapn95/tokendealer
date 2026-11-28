//! The text of the brief and the hand-over line.

use super::*;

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
    let machine = machine_with_clients("texts = { handover = \"Try {next} with {program} run\" }");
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

#[test]
fn the_handover_line_says_so_when_the_program_is_not_on_path_as_a_plain_word() {
    let machine = machine_with_clients("");
    let line = |program: &'static str| {
        machine.with(|world| {
            let mut world = world.with_config(world.config);
            world.program = program;
            let pots = world.config.pots_for("work");
            let readings = BTreeMap::new();
            let ranked = rank::rank(&pots, &readings, world.now);
            let own = world.config.pot("claude-work");
            brief(&world, &work_by_remote(), own, &ranked, &readings)
        })
    };
    let note = "put tokendealer on PATH, or link it there, first.";
    assert!(!line("tokendealer").contains(note));
    let unplain = line("'/opt/example tools/tokendealer'");
    assert!(unplain.lines().count() <= 4, "{unplain}");
    assert!(unplain.ends_with(note), "{unplain}");
    // The word of the hooks is named when it is plain.
    let by_path = line("/opt/example/tokendealer");
    assert!(
        by_path.contains("`/opt/example/tokendealer run --"),
        "{by_path}"
    );
    assert!(!by_path.contains(note), "{by_path}");
}
