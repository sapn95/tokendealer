//! Rules between pots: limits, twins and variables that exclude each other.

use super::*;

/// A pot of the profile `work` as it stands in a file, with `lines`
/// after the keys every pot needs.
fn pot_text(id: &str, client: &str, lines: &str) -> String {
    let needed = format!("id = \"{id}\"\nclient = \"{client}\"\nprofiles = [\"work\"]");
    format!("\n[[pot]]\n{needed}\n{lines}\n")
}

/// [`VALID`], which has the profiles `work` and `private`, with one more
/// pot; see [`pot_text`].
fn valid_and_pot(id: &str, client: &str, lines: &str) -> String {
    format!("{VALID}{}", pot_text(id, client, lines))
}

#[test]
fn a_kiro_limit_in_requests_is_refused_by_pot_id() {
    let limit = "limit = { amount = 1000, unit = \"requests\" }";
    let message = refusal(&with("limit = { amount = 1000 }", limit));
    assert_eq!(
        message,
        "pot \"kiro-work\": limit.unit must be \"credits\", because that is what Kiro counts"
    );
}

#[test]
fn a_kiro_limit_in_credits_is_accepted() {
    let limit = "limit = { amount = 1000, unit = \"credits\" }";
    let pot = first_pot(&with("limit = { amount = 1000 }", limit));
    assert_eq!(pot.limit.map(|limit| limit.unit), Some(Unit::Credits));
}

#[test]
fn a_limit_on_a_claude_code_pot_is_refused_by_pot_id() {
    let lines = "profiles = [\"private\"]\nlimit = { amount = 100 }";
    let message = refusal(&with("profiles = [\"private\"]", lines));
    assert_eq!(
        message,
        "pot \"claude-private\": limit is set, but Claude Code reports its own limits; \
             remove it"
    );
}

#[test]
fn a_copilot_limit_may_count_requests() {
    let lines = "limit = { amount = 300, unit = \"requests\" }\n\
                     require = [{ file = \"~/.copilot/config.json\" }]";
    let config = Config::parse(&valid_and_pot("copilot-work", "copilot", lines)).unwrap();
    let limit = config.pot("copilot-work").and_then(|pot| pot.limit);
    assert_eq!(limit.map(|limit| limit.unit), Some(Unit::Requests));
}

#[test]
fn two_pots_no_session_could_tell_apart_are_refused_by_both_ids() {
    let message = refusal(&valid_and_pot("claude-second", "claude-code", ""));
    let expected = "pots \"claude-private\" and \"claude-second\" are both claude-code pots \
                        with the same home and the same when_env, so no session could be told \
                        apart; give one of them a home or a when_env entry of its own";
    assert_eq!(message, expected);
}

#[test]
fn two_pots_with_the_same_home_and_the_same_variables_are_refused_too() {
    let same = "home = \"~/.claude-example\"\nwhen_env = { EXAMPLE_MODE = \"1\" }";
    let second = valid_and_pot("claude-second", "claude-code", same);
    let third = pot_text("claude-third", "claude-code", same);
    let message = refusal(&format!("{second}{third}"));
    let expected = "pots \"claude-second\" and \"claude-third\" are both claude-code pots";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_variable_tells_two_pots_of_one_client_apart() {
    let lines = "when_env = { EXAMPLE_MODE = \"1\" }";
    let config = Config::parse(&valid_and_pot("kiro-second", "kiro", lines)).unwrap();
    assert_eq!(config.pots_for("work").len(), 2);
}

#[test]
fn a_different_value_of_the_same_variable_tells_two_pots_apart() {
    let second = valid_and_pot("kiro-second", "kiro", "when_env = { EXAMPLE_MODE = \"\" }");
    let third = pot_text("kiro-third", "kiro", "when_env = { EXAMPLE_MODE = \"1\" }");
    let config = Config::parse(&format!("{second}{third}")).unwrap();
    assert_eq!(config.pots_for("work").len(), 3);
}

#[test]
fn a_home_tells_two_pots_apart_where_the_client_can_be_pointed_at_one() {
    let lines = "home = \"~/.claude-example\"";
    let config = Config::parse(&valid_and_pot("claude-second", "claude-code", lines)).unwrap();
    assert_eq!(config.pots.len(), 3);
}

#[test]
fn a_home_does_not_tell_two_kiro_pots_apart() {
    let lines = "home = \"~/.kiro-example\"";
    let message = refusal(&valid_and_pot("kiro-second", "kiro", lines));
    let expected = "pots \"kiro-work\" and \"kiro-second\" are both kiro pots with the same \
                        when_env. Kiro has one sign-in and no variable that moves it, so home \
                        cannot tell two Kiro pots apart";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn two_kiro_pots_are_told_that_one_sign_in_is_one_pot() {
    let message = refusal(&valid_and_pot("kiro-second", "kiro", ""));
    let advice = "apart. One kiro-cli sign-in is one pot, so keep one of the two. A second \
                      Kiro pot only makes sense behind a when_env variable that really selects \
                      another account for kiro-cli; a variable made up for the purpose leaves \
                      both pots on the same sign-in";
    assert!(message.ends_with(advice), "{message}");
}

#[test]
fn the_refusal_of_two_kiro_pots_does_not_advise_an_entry_of_its_own() {
    let message = refusal(&valid_and_pot("kiro-second", "kiro", ""));
    assert!(!message.contains("of its own"), "{message}");
}

#[test]
fn two_kiro_pots_with_a_home_each_are_refused_like_two_without() {
    let second = valid_and_pot("kiro-second", "kiro", "home = \"~/.kiro-second\"");
    let third = pot_text("kiro-third", "kiro", "home = \"~/.kiro-third\"");
    let message = refusal(&format!("{second}{third}"));
    let expected = "pots \"kiro-work\" and \"kiro-second\" are both kiro pots with the same \
                        when_env.";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_kiro_pot_may_still_name_a_home_when_a_variable_tells_it_apart() {
    let lines = "home = \"~/.kiro-example\"\nwhen_env = { EXAMPLE_MODE = \"1\" }";
    let config = Config::parse(&valid_and_pot("kiro-second", "kiro", lines)).unwrap();
    let home = config
        .pot("kiro-second")
        .and_then(|pot| pot.home.as_deref());
    assert_eq!(home, Some("~/.kiro-example"));
}

#[test]
fn only_kiro_cannot_be_pointed_at_a_directory() {
    let fixed: Vec<ClientKind> = ClientKind::ALL
        .into_iter()
        .filter(|client| !home_moves(*client))
        .collect();
    assert_eq!(fixed, [ClientKind::Kiro]);
}

#[test]
fn a_pot_whose_env_sets_what_its_when_env_wants_unset_is_refused_by_pot_and_variable() {
    let lines = "when_env = { EXAMPLE_BACKEND = \"\" }\nenv = { EXAMPLE_BACKEND = \"1\" }";
    let message = refusal(&with("limit = { amount = 1000 }", lines));
    let expected = "pot \"kiro-work\": env sets \"EXAMPLE_BACKEND\", which when_env wants \
                        unset; a handed-over task would start with the variable this pot is \
                        defined not to have";
    assert_eq!(message, expected);
}

#[test]
fn env_and_when_env_are_compared_without_regard_to_case() {
    let lines = "when_env = { Example_Backend = \"\" }\nenv = { EXAMPLE_BACKEND = \"1\" }";
    let message = refusal(&with("limit = { amount = 1000 }", lines));
    let expected = "pot \"kiro-work\": env sets \"EXAMPLE_BACKEND\", which when_env wants";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn setting_a_variable_to_nothing_is_setting_it() {
    let lines = "when_env = { EXAMPLE_BACKEND = \"\" }\nenv = { EXAMPLE_BACKEND = \"\" }";
    let message = refusal(&with("limit = { amount = 1000 }", lines));
    let expected = "pot \"kiro-work\": env sets \"EXAMPLE_BACKEND\", which when_env wants";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn env_may_set_a_variable_that_when_env_wants_set() {
    let lines = "when_env = { EXAMPLE_BACKEND = \"1\" }\nenv = { EXAMPLE_BACKEND = \"1\" }";
    let pot = first_pot(&with("limit = { amount = 1000 }", lines));
    assert_eq!(pot.env, pot.when_env);
}

#[test]
fn env_may_set_a_variable_that_when_env_does_not_name() {
    let lines = "when_env = { EXAMPLE_BACKEND = \"\" }\nenv = { EXAMPLE_REGION = \"x\" }";
    let pot = first_pot(&with("limit = { amount = 1000 }", lines));
    assert_eq!(pot.env.keys().collect::<Vec<_>>(), ["EXAMPLE_REGION"]);
}

#[test]
fn pots_of_different_clients_are_never_taken_for_each_other() {
    // Neither pot of the fixture has a home or a variable to go by.
    let config = Config::parse(VALID).unwrap();
    let homes: Vec<&Option<String>> = config.pots.iter().map(|pot| &pot.home).collect();
    assert_eq!(homes, [&None, &None]);
    assert!(config.pots.iter().all(|pot| pot.when_env.is_empty()));
}

#[test]
fn with_two_profiles_a_copilot_pot_without_a_required_file_is_refused() {
    let message = refusal(&valid_and_pot("copilot-work", "copilot", ""));
    assert!(
        message.starts_with(
            "pot \"copilot-work\": require is empty, but there is more than one profile."
        ),
        "{message}"
    );
    assert!(
        message.contains("answers with another GitHub sign-in found on the machine"),
        "{message}"
    );
}

#[test]
fn with_two_profiles_a_copilot_pot_with_a_required_file_is_accepted() {
    let lines = "require = [{ file = \"~/.copilot/config.json\", contains = \"example-user\" }]";
    let config = Config::parse(&valid_and_pot("copilot-work", "copilot", lines)).unwrap();
    assert_eq!(
        config.pot("copilot-work").map(|pot| pot.require.len()),
        Some(1)
    );
}

#[test]
fn with_one_profile_a_copilot_pot_needs_no_required_file() {
    let pot = pot_text("copilot-work", "copilot", "");
    let text = format!("version = 1\n[[profile]]\nname = \"work\"\n{pot}");
    let config = Config::parse(&text).unwrap();
    assert_eq!(config.profiles.len(), 1);
    assert!(config.pots.iter().all(|pot| pot.require.is_empty()));
}

#[test]
fn with_two_profiles_a_pot_of_another_client_needs_no_required_file() {
    let config = Config::parse(VALID).unwrap();
    assert_eq!(config.profiles.len(), 2);
    assert!(config.pots.iter().all(|pot| pot.require.is_empty()));
}
