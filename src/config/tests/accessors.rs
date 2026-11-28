//! Looking things up in a loaded configuration.

use super::*;

#[test]
fn a_pot_is_found_by_its_id() {
    let config = Config::parse(VALID).unwrap();
    assert_eq!(
        config.pot("claude-private").map(|pot| pot.client),
        Some(ClientKind::ClaudeCode)
    );
    assert!(config.pot("claude").is_none());
}

#[test]
fn a_profile_is_known_by_its_exact_name() {
    let config = Config::parse(VALID).unwrap();
    assert!(config.has_profile("work"));
    assert!(!config.has_profile("Work"));
    assert!(!config.has_profile("kiro-work"));
}

#[test]
fn the_pots_of_a_profile_come_in_file_order() {
    let shared = "profiles = [\"private\", \"work\"]";
    let config = Config::parse(&with("profiles = [\"private\"]", shared)).unwrap();
    let ids = |profile: &str| -> Vec<String> {
        let pots = config.pots_for(profile);
        pots.iter().map(|pot| pot.id.clone()).collect()
    };
    assert_eq!(ids("work"), ["kiro-work", "claude-private"]);
    assert_eq!(ids("private"), ["claude-private"]);
    assert!(ids("hobby").is_empty());
}

#[test]
fn a_pot_allows_only_the_profiles_it_lists() {
    let pot = first_pot(VALID);
    assert!(pot.allows("work"));
    assert!(!pot.allows("private"));
}

#[test]
fn a_pot_without_a_label_goes_by_its_id() {
    assert_eq!(first_pot(VALID).name(), "kiro-work");
}

#[test]
fn a_pot_with_a_label_goes_by_the_label() {
    let pot = first_pot(&with(
        "limit = { amount = 1000 }",
        "label = \"Example seat\"",
    ));
    assert_eq!(pot.name(), "Example seat");
}
