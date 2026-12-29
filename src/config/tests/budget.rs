//! The `[pot.budget]` table: its defaults and what it refuses.

use super::*;

/// [`VALID`] with a budget of these lines on the Kiro pot.
fn budgeted(lines: &str) -> String {
    with(
        "limit = { amount = 1000 }",
        &format!("limit = {{ amount = 1000 }}\n[pot.budget]\n{lines}"),
    )
}

#[test]
fn a_budget_takes_every_key() {
    let pot = first_pot(&budgeted(
        "max_per_run = 40\nmax_per_hour = 60.5\nmax_per_day = 100\nmax_parallel = 2\n\
         default_model = \"example-small\"\nmodels = [\"example-*\"]\n\
         expensive = [\"*-large\"]\nmax_expensive_per_day = 50",
    ));
    let expected = Budget {
        max_per_run: Some(40.0),
        max_per_hour: Some(60.5),
        max_per_day: Some(100.0),
        max_parallel: Some(2),
        default_model: Some("example-small".to_string()),
        models: vec!["example-*".to_string()],
        expensive: vec!["*-large".to_string()],
        max_expensive_per_day: Some(50.0),
    };
    assert_eq!(pot.budget, Some(expected.clone()));
    assert_eq!(pot.guarded_by(), Some(expected));
}

#[test]
fn a_pot_that_counts_an_amount_is_guarded_without_a_table() {
    assert_eq!(first_pot(VALID).guarded_by(), Some(Budget::default()));
}

#[test]
fn a_claude_code_pot_has_no_budget_and_may_not_be_given_one() {
    let config = Config::parse(VALID).unwrap();
    assert_eq!(config.pot("claude-private").unwrap().guarded_by(), None);
    let message = refusal(&format!("{VALID}\n[pot.budget]\nmax_per_run = 1"));
    assert!(message.contains("claude-private"), "{message}");
    assert!(message.contains("in percent"), "{message}");
}

#[test]
fn an_amount_has_to_be_a_finite_number_above_zero() {
    let keys = [
        "max_per_run",
        "max_per_hour",
        "max_per_day",
        "max_expensive_per_day",
    ];
    for key in keys {
        for amount in ["0", "-1", "nan", "inf"] {
            let message = refusal(&budgeted(&format!("{key} = {amount}")));
            assert!(message.contains(&format!("budget.{key} is")), "{message}");
        }
    }
}

#[test]
fn a_budget_that_lets_no_run_start_is_refused() {
    let message = refusal(&budgeted("max_parallel = 0"));
    assert!(message.contains("it must be at least 1"), "{message}");
}

#[test]
fn an_empty_glob_is_refused() {
    for key in ["models", "expensive"] {
        let message = refusal(&budgeted(&format!("{key} = [\" \"]")));
        assert!(message.contains(&format!("budget.{key} has")), "{message}");
    }
}

#[test]
fn a_default_model_that_every_run_would_be_refused_for_is_refused() {
    let message = refusal(&budgeted("default_model = \"example-opus-1\""));
    assert!(message.contains("budget.expensive"), "{message}");
    let message = refusal(&budgeted(
        "default_model = \"example-a\"\nmodels = [\"example-b\"]",
    ));
    assert!(message.contains("not among budget.models"), "{message}");
}

#[test]
fn a_default_model_beside_a_model_in_the_arguments_is_refused() {
    let text = budgeted("default_model = \"example-a\"").replace(
        "id = \"kiro-work\"",
        "id = \"kiro-work\"\nargs = [\"--model\", \"example-b\"]",
    );
    let message = refusal(&text);
    assert!(message.contains("args already picks a model"), "{message}");
}

#[test]
fn an_unknown_key_of_a_budget_is_refused() {
    let message = refusal(&budgeted("max_per_week = 1"));
    assert!(message.contains("max_parallel"), "{message}");
}

#[test]
fn the_models_are_matched_whatever_the_case() {
    let budget = Budget {
        models: vec!["Example-*".to_string()],
        ..Budget::default()
    };
    assert!(budget.allows("example-opus-1") && !budget.allows("other"));
    assert!(budget.is_expensive("Example-Opus-1") && !budget.is_expensive("example-small"));
    assert!(Budget::default().allows("anything"));
}

#[test]
fn the_model_in_the_arguments_of_a_pot_is_found_in_both_spellings() {
    let model = |args: &str| {
        let text = with("id = \"kiro-work\"", &format!("id = \"kiro-work\"\n{args}"));
        first_pot(&text).model_in_args().map(str::to_string)
    };
    let found = Some("example-a".to_string());
    assert_eq!(model("args = [\"--model\", \"example-a\"]"), found);
    assert_eq!(model("args = [\"--model=example-a\"]"), found);
    assert_eq!(model("args = [\"--agent\", \"example\"]"), None);
}

#[test]
fn a_default_model_has_to_be_spelled_like_one() {
    for model in ["", "-example", "two words"] {
        let message = refusal(&budgeted(&format!("default_model = \"{model}\"")));
        assert!(message.contains("not a model name"), "{message}");
    }
}

#[test]
fn arguments_that_pick_two_models_are_refused() {
    let message = refusal(&with(
        "id = \"kiro-work\"",
        "id = \"kiro-work\"\nargs = [\"--model\", \"example-a\", \"--model=example-b\"]",
    ));
    assert!(message.contains("more than once"), "{message}");
}
