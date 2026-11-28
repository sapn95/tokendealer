//! Asking clients for their usage.

use super::*;

/// The [`POTS`] and a Copilot pot, whose stand-in has a usage command,
/// with a proof of its account that is not in place.
fn pots_with_copilot() -> String {
    let copilot = r#"
[[pot]]
id = "copilot-work"
client = "copilot"
profiles = ["work"]
require = [{ file = "~/.example-copilot/config.json", contains = "example-work-login" }]
"#;
    format!("{POTS}{copilot}")
}

/// What [`refresh`] reports for these pot ids: each pot with whether its
/// usage could be asked for.
fn refreshed(machine: &Machine, ids: &[&str]) -> Result<Vec<(String, bool)>> {
    let ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
    let results = machine.with(|world| refresh(world, &ids))?;
    Ok(results
        .into_iter()
        .map(|(pot, result)| (pot, result.is_ok()))
        .collect())
}

#[test]
fn refreshing_an_unknown_pot_is_a_usage_error() {
    let result = refreshed(&machine(), &["kiro-hobby"]);
    assert!(matches!(result, Err(Error::Usage(_))));
}

#[test]
fn a_pot_without_a_usage_command_is_not_listed() {
    assert_eq!(refreshed(&machine(), &["kiro-work"]).unwrap(), []);
}

#[test]
fn a_pot_whose_require_does_not_hold_is_reported_as_failed_and_not_started() {
    let machine = Machine::new("", &pots_with_copilot());
    // Asking every pot: the two without a usage command drop out, and
    // the one that has one fails before anything is started.
    let expected = [("copilot-work".to_string(), false)];
    assert_eq!(refreshed(&machine, &[]).unwrap(), expected);
}

#[test]
fn a_refresh_is_refused_by_the_require_rule_before_any_client_is_looked_for() {
    let machine = Machine::new("", &pots_with_copilot());
    let ids = ["copilot-work".to_string()];
    let results = machine.with(|world| refresh(world, &ids)).unwrap();
    let reasons: Vec<String> = results
        .into_iter()
        .map(|(_, result)| refusal(result.map(|_| (String::new(), String::new()))))
        .collect();
    // Without the rule the stand-in would be looked for on `PATH`, and
    // the failure would be that of a client that is not installed.
    assert_eq!(reasons.len(), 1);
    assert!(
        reasons[0]
            .starts_with("the pot copilot-work requires the file ~/.example-copilot/config.json"),
        "{reasons:?}"
    );
}

/// The plan [`usage_plan`] makes for the usage command of the Copilot
/// stand-in, on a machine where the proof of its account is in place.
fn copilot_usage_plan() -> ExecPlan {
    let machine = Machine::new("", &pots_with_copilot());
    let proof = machine.dir(".example-copilot").join("config.json");
    fs::write(proof, "{ \"login\": \"example-work-login\" }").unwrap();
    machine.with(|world| {
        let pot = world.config.pot("copilot-work").unwrap();
        let adapter = (world.clients)(pot.client);
        let command = adapter.usage_command(pot, &world.dirs.home).unwrap();
        usage_plan(world, pot, command).unwrap()
    })
}

#[test]
fn a_usage_command_is_marked_as_a_handed_over_task() {
    let plan = copilot_usage_plan();
    assert_eq!(plan.env.get(DEPTH_ENV).map(String::as_str), Some("1"));
}

#[test]
fn a_usage_command_starts_without_the_account_variables_of_any_client() {
    let plan = copilot_usage_plan();
    for name in [COPILOT_ACCOUNT_ENV, KIRO_ACCOUNT_ENV, CLAUDE_ACCOUNT_ENV] {
        assert!(
            plan.env_remove.contains(&name.to_string()),
            "{name}: {:?}",
            plan.env_remove
        );
    }
}
