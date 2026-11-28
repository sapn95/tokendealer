
use super::*;
use crate::dealer::fixtures::{
    ADAPTER_ENV, ADAPTER_REMOVES, CLAUDE_ACCOUNT_ENV, CLAUDE_DIR_ENV, CLAUDE_EXTRA_ENV,
    CLAUDE_SESSION_ENV, COPILOT_ACCOUNT_ENV, COPILOT_ALLOW_ENV, KIRO_ACCOUNT_ENV, KIRO_SESSION_ENV,
    Machine, reading, window,
};
use crate::store::Session;

/// The pots of the invented user: a flat one and a metered one for work,
/// and one for private.
const POTS: &str = r#"
[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]
reserve_percent = 10

[[pot]]
id = "claude-work"
client = "claude-code"
profiles = ["work"]
cost = "metered"
when_env = { EXAMPLE_BACKEND = "1" }

[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]
when_env = { EXAMPLE_BACKEND = "" }
"#;

/// The id of the session a command is started from.
const SESSION: &str = "example-session-1";

/// The task that is handed over.
const TASK: &str = "Summarise the README.";

/// Three days and two hours in seconds, which reads `3d 2h`.
const IN_3D_2H: i64 = 3 * 86_400 + 2 * 3_600;

/// A lookup that finds every client installed.
fn all_installed(name: &str, _env: Env) -> Option<PathBuf> {
    Some(Path::new("/opt/example/bin").join(name))
}

/// A lookup on a machine where the Kiro stand-in is not installed.
fn kiro_missing(name: &str, env: Env) -> Option<PathBuf> {
    all_installed(name, env).filter(|_| name != "example-kiro")
}

/// The rule of [`crate::process::covers`], for the tests of the
/// environment: a name, or a prefix that ends in `*`.
fn covers(entry: &str, variable: &str) -> bool {
    match entry.strip_suffix('*') {
        Some(prefix) => variable.starts_with(prefix),
        None => entry == variable,
    }
}

/// A machine with the [`POTS`] and default settings.
fn machine() -> Machine {
    Machine::new("", POTS)
}

/// A request to hand [`TASK`] over from `cwd`, with nothing else asked.
fn request(cwd: &Path) -> RunRequest {
    RunRequest {
        profile: None,
        pot: None,
        mode: RunMode::Read,
        task: TASK.to_string(),
        cwd: cwd.to_path_buf(),
        timeout_secs: None,
        model: None,
    }
}

/// The pot and the profile [`choose`] decides on, with `find` saying
/// which clients are installed.
fn chosen_with(
    machine: &Machine,
    request: &RunRequest,
    find: ProgramFinder,
) -> Result<(String, String)> {
    machine.with(|world| {
        let chosen = choose_with(world, request, find)?;
        Ok((chosen.pot.id.clone(), chosen.profile))
    })
}

/// The pot and the profile [`choose`] decides on when every client is
/// installed.
fn chosen(machine: &Machine, request: &RunRequest) -> Result<(String, String)> {
    chosen_with(machine, request, all_installed)
}

/// The decision for `pot` under `profile`.
fn goes_to(pot: &str, profile: &str) -> (String, String) {
    (pot.to_string(), profile.to_string())
}

/// The text of a refusal; panics when the task was allowed or the error
/// is of another kind.
fn refusal(result: Result<(String, String)>) -> String {
    match result {
        Err(Error::Policy(reason)) => reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// Make this command one that is started from the Kiro session
/// [`SESSION`], whose record is changed by `change`.
fn called_from_session(machine: &mut Machine, change: impl FnOnce(&mut Session)) {
    machine.set(KIRO_SESSION_ENV, SESSION);
    machine
        .store
        .update_session(ClientKind::Kiro, SESSION, change)
        .unwrap();
}

/// A directory the way a session record holds it.
fn recorded(dir: &Path) -> Option<String> {
    Some(paths::normalize(&dealer::resolved_dir(dir)))
}

/// Put text that is no JSON where a state file should be.
fn damage(machine: &Machine, key: &str) {
    let file = machine.dirs.state_dir.join(key);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, "{ not json").unwrap();
}

/// Let the Kiro stand-in report that `kiro-work` has used `used` of a
/// month that ends in three days and two hours.
fn kiro_has_used(machine: &Machine, used: f64) {
    let month = window("month", used, IN_3D_2H);
    machine.client_says("kiro-work", &reading("kiro-work", 0, vec![month]));
}

#[test]
fn without_a_calling_session_the_directory_of_the_task_gives_the_profile() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let decision = chosen(&machine, &request(&repo)).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_handed_over_task_does_not_hand_over_again() {
    let mut machine = machine();
    machine.set(DEPTH_ENV, "1");
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.starts_with("this is a handed-over task"));
}

#[test]
fn a_mode_above_max_mode_is_refused() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let write = RunRequest {
        mode: RunMode::Write,
        ..request(&repo)
    };
    let reason = refusal(chosen(&machine, &write));
    assert!(reason.starts_with("the mode write is above settings.max_mode, which is read"));
}

#[test]
fn a_mode_up_to_max_mode_is_allowed() {
    let machine = Machine::new("max_mode = \"write\"", POTS);
    let repo = machine.dir("work/repo");
    let write = RunRequest {
        mode: RunMode::Write,
        ..request(&repo)
    };
    assert!(chosen(&machine, &write).is_ok());
}

#[test]
fn a_profile_flag_must_name_a_configured_profile() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let hobby = RunRequest {
        profile: Some("hobby".to_string()),
        ..request(&repo)
    };
    assert!(matches!(chosen(&machine, &hobby), Err(Error::Usage(_))));
}

#[test]
fn without_any_profile_the_task_goes_nowhere() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let reason = refusal(chosen(&machine, &request(&elsewhere)));
    assert!(reason.starts_with("no profile applies to the directory of the task"));
}

#[test]
fn a_profile_flag_decides_where_no_session_and_no_directory_does() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let private = RunRequest {
        profile: Some("private".to_string()),
        ..request(&elsewhere)
    };
    let decision = chosen(&machine, &private).unwrap();
    assert_eq!(decision, goes_to("claude-private", "private"));
}

#[test]
fn a_profile_flag_may_confirm_the_profile_of_the_directory() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let work = RunRequest {
        profile: Some("work".to_string()),
        ..request(&repo)
    };
    assert_eq!(
        chosen(&machine, &work).unwrap(),
        goes_to("kiro-work", "work")
    );
}

#[test]
fn a_profile_flag_that_contradicts_the_directory_is_refused() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let private = RunRequest {
        profile: Some("private".to_string()),
        ..request(&repo)
    };
    let reason = refusal(chosen(&machine, &private));
    let expected = "--profile private contradicts the profile work, which the paths rule \
                        \"~/work/*\" gives";
    assert!(reason.starts_with(expected));
}

#[test]
fn a_calling_session_runs_under_the_profile_of_the_directory_in_its_record() {
    let mut machine = machine();
    let repo = machine.dir("work/repo");
    let elsewhere = machine.dir("elsewhere");
    called_from_session(&mut machine, |record| record.cwd = recorded(&repo));
    let decision = chosen(&machine, &request(&elsewhere)).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_calling_session_whose_record_has_no_directory_is_judged_by_the_tasks_directory() {
    let mut machine = machine();
    let repo = machine.dir("work/repo");
    machine.set(KIRO_SESSION_ENV, SESSION);
    let decision = chosen(&machine, &request(&repo)).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_calling_session_runs_under_its_pin_where_the_directory_has_no_profile() {
    let mut machine = machine();
    let elsewhere = machine.dir("elsewhere");
    called_from_session(&mut machine, |record| {
        record.pinned_profile = Some("work".to_string());
        record.cwd = recorded(&elsewhere);
    });
    let decision = chosen(&machine, &request(&elsewhere)).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_calling_session_without_a_profile_gets_no_task() {
    let mut machine = machine();
    let elsewhere = machine.dir("elsewhere");
    machine.set(KIRO_SESSION_ENV, SESSION);
    let reason = refusal(chosen(&machine, &request(&elsewhere)));
    let expected = "this kiro session has no profile, so it gets no task; set one with: \
                        tokendealer profile set <name> --client kiro --session example-session-1";
    assert_eq!(reason, expected);
}

#[test]
fn a_profile_flag_does_not_decide_for_a_calling_session() {
    let mut machine = machine();
    let elsewhere = machine.dir("elsewhere");
    machine.set(KIRO_SESSION_ENV, SESSION);
    let private = RunRequest {
        profile: Some("private".to_string()),
        ..request(&elsewhere)
    };
    let reason = refusal(chosen(&machine, &private));
    assert!(reason.starts_with("this kiro session has no profile"));
}

#[test]
fn a_calling_session_cannot_send_a_task_into_a_directory_of_another_profile() {
    let mut machine = machine();
    let repo = machine.dir("work/repo");
    let notes = machine.dir("src/notes");
    called_from_session(&mut machine, |record| record.cwd = recorded(&repo));
    let reason = refusal(chosen(&machine, &request(&notes)));
    let expected = "the directory of the task has the profile private, and the session that \
                        asks works under work";
    assert!(reason.starts_with(expected));
}

#[test]
fn a_session_in_a_work_repository_cannot_run_as_private_from_a_directory_without_rules() {
    let mut machine = machine();
    let repo = machine.dir("work/repo");
    let elsewhere = machine.dir("elsewhere");
    called_from_session(&mut machine, |record| record.cwd = recorded(&repo));
    let private = RunRequest {
        profile: Some("private".to_string()),
        ..request(&elsewhere)
    };
    let reason = refusal(chosen(&machine, &private));
    assert!(reason.starts_with("--profile private contradicts the profile work"));
}

#[test]
fn pins_that_cannot_be_read_are_a_refusal() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    damage(&machine, store::PINS);
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.starts_with("the profile cannot be told for certain"));
}

#[test]
fn a_session_record_that_cannot_be_read_is_a_refusal() {
    let mut machine = machine();
    let repo = machine.dir("work/repo");
    machine.set(KIRO_SESSION_ENV, SESSION);
    damage(&machine, &store::session_key(ClientKind::Kiro, SESSION));
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.starts_with("the profile cannot be told for certain"));
}

/// A request from `cwd` that names a pot.
fn request_for_pot(cwd: &Path, pot: &str) -> RunRequest {
    RunRequest {
        pot: Some(pot.to_string()),
        ..request(cwd)
    }
}

#[test]
fn a_named_pot_must_exist() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let result = chosen(&machine, &request_for_pot(&repo, "kiro-hobby"));
    assert!(matches!(result, Err(Error::Usage(_))));
}

#[test]
fn a_named_pot_must_allow_the_profile() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request_for_pot(&repo, "claude-private")));
    let expected = "the pot claude-private is not for the profile work; the pots of work \
                        are: kiro-work, claude-work";
    assert_eq!(reason, expected);
}

/// The [`POTS`] with `kiro-work` closed to tasks.
fn pots_without_kiro_executor() -> String {
    POTS.replacen("reserve_percent = 10", "executor = false", 1)
}

#[test]
fn a_named_pot_must_be_an_executor() {
    let machine = Machine::new("", &pots_without_kiro_executor());
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request_for_pot(&repo, "kiro-work")));
    assert!(reason.starts_with("the pot kiro-work takes no tasks"));
}

#[test]
fn a_named_pot_may_be_metered() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let decision = chosen(&machine, &request_for_pot(&repo, "claude-work")).unwrap();
    assert_eq!(decision, goes_to("claude-work", "work"));
}

#[test]
fn a_named_pot_is_taken_whatever_it_has_left() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    kiro_has_used(&machine, 1.0);
    let decision = chosen(&machine, &request_for_pot(&repo, "kiro-work")).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_flat_pot_at_its_reserve_is_not_passed_over_for_a_metered_one() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    // 90% used leaves exactly the 10% reserve.
    kiro_has_used(&machine, 0.9);
    let reason = refusal(chosen(&machine, &request(&repo)));
    let expected = "no pot of the profile work can take a task now; the next one, kiro-work, \
                        resets in 3d 2h. Left out: claude-work (metered, and \
                        settings.run_metered is off); kiro-work (only the 10% reserve is left). \
                        Wait for the reset, or name a pot with --pot";
    assert_eq!(reason, expected);
}

#[test]
fn with_run_metered_a_metered_pot_takes_over_from_a_flat_one_at_its_reserve() {
    let machine = Machine::new("run_metered = true", POTS);
    let repo = machine.dir("work/repo");
    kiro_has_used(&machine, 0.9);
    let decision = chosen(&machine, &request(&repo)).unwrap();
    assert_eq!(decision, goes_to("claude-work", "work"));
}

#[test]
fn a_flat_pot_goes_before_a_metered_one_even_with_run_metered() {
    let machine = Machine::new("run_metered = true", POTS);
    let repo = machine.dir("work/repo");
    let decision = chosen(&machine, &request(&repo)).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_pot_whose_program_is_not_on_path_is_left_out() {
    let machine = Machine::new("run_metered = true", POTS);
    let repo = machine.dir("work/repo");
    let decision = chosen_with(&machine, &request(&repo), kiro_missing).unwrap();
    assert_eq!(decision, goes_to("claude-work", "work"));
}

#[test]
fn a_named_pot_whose_program_is_not_on_path_cannot_be_started() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let named = RunRequest {
        pot: Some("kiro-work".to_string()),
        ..request(&repo)
    };
    let checked = |find: ProgramFinder| {
        machine.with(|world| {
            let chosen = choose_with(world, &named, find)?;
            check_installed_with(world, &chosen, find)
        })
    };
    assert!(checked(all_installed).is_ok());
    match checked(kiro_missing) {
        Err(error @ Error::Client(_)) => {
            assert_eq!(error.to_string(), "client: example-kiro is not on PATH");
            assert_eq!(error.exit_code(), 5);
        }
        other => panic!("expected a client error, got {other:?}"),
    }
}

#[test]
fn a_pot_left_out_for_its_program_is_named_when_nothing_else_is_left() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen_with(&machine, &request(&repo), kiro_missing));
    let expected = "no pot of the profile work can take a task now; no reset is known. Left \
                        out: kiro-work (example-kiro is not on PATH); claude-work (metered, and \
                        settings.run_metered is off). Wait for the reset, or name a pot with \
                        --pot";
    assert_eq!(reason, expected);
}

#[test]
fn a_pot_that_takes_no_tasks_is_left_out_when_none_is_named() {
    let machine = Machine::new("", &pots_without_kiro_executor());
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.contains("Left out: kiro-work (takes no tasks);"));
}

#[test]
fn candidates_are_ranked_on_what_the_clients_say_now() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    // A second old, and still too old to decide where a task goes.
    let stored = reading("kiro-work", 1, vec![window("month", 0.5, IN_3D_2H)]);
    machine.store.put_reading(&stored).unwrap();
    kiro_has_used(&machine, 1.0);
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.contains("kiro-work (empty until the reset in 3d 2h)"));
}

/// The [`POTS`] with a `require` entry on `kiro-work`.
fn pots_with_proof(entry: &str) -> String {
    let require = format!("reserve_percent = 10\nrequire = [{entry}]");
    POTS.replacen("reserve_percent = 10", &require, 1)
}

/// A `require` entry for the account file of the Kiro stand-in.
const PROOF: &str = "{ file = \"~/.example-kiro/account.json\", contains = \
                         \"example-work-login\" }";

/// A machine whose `kiro-work` pot has the [`PROOF`] entry, and the
/// directory the account file belongs in.
fn machine_with_proof() -> (Machine, PathBuf) {
    let machine = Machine::new("", &pots_with_proof(PROOF));
    let dir = machine.dir(".example-kiro");
    (machine, dir)
}

#[test]
fn a_pot_whose_required_file_holds_its_text_takes_the_task() {
    let (machine, dir) = machine_with_proof();
    let account = "{\"login\": \"example-work-login\"}";
    fs::write(dir.join("account.json"), account).unwrap();
    let repo = machine.dir("work/repo");
    let decision = chosen(&machine, &request(&repo)).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_pot_whose_required_file_is_missing_gets_no_task() {
    let (machine, _dir) = machine_with_proof();
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request(&repo)));
    let expected = "the pot kiro-work requires the file ~/.example-kiro/account.json, which \
                        is not there as a regular file; sign the client in to the account the \
                        pot is meant for, or correct the require entry";
    assert_eq!(reason, expected);
}

#[test]
fn a_directory_in_place_of_a_required_file_does_not_hold() {
    let (machine, dir) = machine_with_proof();
    fs::create_dir(dir.join("account.json")).unwrap();
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.contains("which is not there as a regular file"));
}

#[test]
fn a_required_file_without_its_text_does_not_hold() {
    let (machine, dir) = machine_with_proof();
    let account = "{\"login\": \"example-user\"}";
    fs::write(dir.join("account.json"), account).unwrap();
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.contains("which does not hold the text the entry asks for"));
    assert!(!reason.contains("example-work-login"));
}

#[test]
fn a_required_file_is_searched_up_to_one_mebibyte() {
    let (machine, dir) = machine_with_proof();
    let filler = " ".repeat(usize::try_from(MAX_REQUIRE_BYTES).unwrap());
    fs::write(dir.join("account.json"), filler + "example-work-login").unwrap();
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.contains("which does not hold the text the entry asks for"));
}

#[test]
fn a_required_file_without_a_text_only_has_to_be_there() {
    let entry = "{ file = \"~/.example-kiro/account.json\" }";
    let machine = Machine::new("", &pots_with_proof(entry));
    fs::write(machine.dir(".example-kiro").join("account.json"), "{}").unwrap();
    let repo = machine.dir("work/repo");
    assert!(chosen(&machine, &request(&repo)).is_ok());
}

#[test]
fn a_required_file_named_by_a_relative_path_does_not_hold() {
    // The tests run in the directory of the crate, where this file is.
    let entry = Require {
        file: "Cargo.toml".to_string(),
        contains: None,
    };
    assert!(Path::new(&entry.file).is_file());
    let fault = require_fault(&entry, Path::new("/home/example-user"));
    assert_eq!(fault, Some("which is not an absolute path"));
}

/// Pots whose variables exercise every part of the environment rule.
const ENV_POTS: &str = r#"
[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]

[pot.when_env]
EXAMPLE_BACKEND = "1"
EXAMPLE_REGION = ""
EXAMPLE_DIR = "~/.example-work"
EXAMPLE_SET_BY = "when_env"

[[pot]]
id = "claude-work"
client = "claude-code"
profiles = ["work"]
when_env = { EXAMPLE_CLOUD_REGION = "" }
env = { EXAMPLE_SET_BY = "pot", EXAMPLE_HOME = "~/.example-work" }
env_pass = ["EXAMPLE_KIRO_ACCOUNT", "EXAMPLE_CLOUD_*"]
args = ["--settings", "~/.example-work/settings.json"]
"#;

/// What the configuration of [`env_machine`] clears for every task.
const ENV_SETTINGS: &str = "env_clear = [\"EXAMPLE_CLOUD_*\", \"EXAMPLE_PROXY\"]";

/// A machine with the [`ENV_POTS`] and the [`ENV_SETTINGS`].
fn env_machine() -> Machine {
    Machine::new(ENV_SETTINGS, ENV_POTS)
}

/// The plan for handing `request` to the pot `pot_id`.
fn planned(machine: &Machine, pot_id: &str, request: &RunRequest) -> ExecPlan {
    machine.with(|world| {
        let chosen = Chosen {
            pot: world.config.pot(pot_id).unwrap(),
            profile: "work".to_string(),
        };
        plan_with(world, &chosen, request, covers)
    })
}

/// Whether `check_model` lets `model` through for the pot `pot_id`.
fn model_check(machine: &Machine, pot_id: &str, model: &str) -> Result<()> {
    let repo = machine.dir("work/repo");
    let request = RunRequest {
        model: Some(model.to_string()),
        ..request(&repo)
    };
    machine.with(|world| {
        let chosen = Chosen {
            pot: world.config.pot(pot_id).unwrap(),
            profile: "work".to_string(),
        };
        check_model(world, &chosen, &request)
    })
}

#[test]
fn a_model_goes_last_on_the_command_line() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let asked = RunRequest {
        model: Some("claude-sonnet-5.5".to_string()),
        ..request(&repo)
    };
    let plan = planned(&machine, "kiro-work", &asked);
    assert_eq!(
        plan.args[plan.args.len() - 2..],
        ["--model", "claude-sonnet-5.5"]
    );
    let without = planned(&machine, "kiro-work", &request(&repo));
    assert!(!without.args.iter().any(|arg| arg == "--model"));
}

#[test]
fn a_model_that_a_stored_list_does_not_name_is_refused() {
    let machine = machine();
    // Nothing stored yet: the pot's models are not known, so any name goes.
    assert!(model_check(&machine, "kiro-work", "example-model").is_ok());
    let list = ModelList {
        observed_at: 1,
        models: vec![Model {
            id: "auto".to_string(),
            note: Some("default".to_string()),
        }],
    };
    machine
        .store
        .write(&models_key("kiro-work"), &list)
        .unwrap();
    assert!(model_check(&machine, "kiro-work", "auto").is_ok());
    let refused = model_check(&machine, "kiro-work", "example-model").unwrap_err();
    assert!(
        refused
            .to_string()
            .starts_with("kiro-work does not offer the model example-model; it offers auto"),
        "{refused}"
    );
    // Claude Code takes full names nothing lists, so only the form counts.
    assert!(model_check(&machine, "claude-work", "claude-example-9").is_ok());
    // A full name as Claude Code takes it on Vertex AI.
    assert!(model_check(&machine, "claude-work", "claude-example-4-5@20251001").is_ok());
}

#[test]
fn a_model_is_refused_for_a_pot_whose_args_pick_one() {
    let pots = POTS.replace(
        "reserve_percent = 10",
        "reserve_percent = 10\nargs = [\"--model\", \"auto\"]",
    );
    let machine = Machine::new("", &pots);
    let refused = model_check(&machine, "kiro-work", "auto").unwrap_err();
    assert!(
        refused.to_string().contains("picks its model in its args"),
        "{refused}"
    );
}

#[test]
fn a_model_name_with_characters_no_model_has_is_refused() {
    let machine = machine();
    for bad in [
        "",
        "a b",
        "x;rm",
        "--trust-all-tools",
        "-p",
        &"m".repeat(101),
    ] {
        let refused = model_check(&machine, "claude-work", bad).unwrap_err();
        assert_eq!(refused.exit_code(), 2, "{bad:?}");
    }
}

/// The plan for handing [`TASK`] to the pot `pot_id` of [`env_machine`].
fn env_plan(pot_id: &str) -> ExecPlan {
    let machine = env_machine();
    let repo = machine.dir("work/repo");
    planned(&machine, pot_id, &request(&repo))
}

/// Whether a plan removes this entry.
fn removes(plan: &ExecPlan, entry: &str) -> bool {
    plan.env_remove.iter().any(|removed| removed == entry)
}

/// The value a plan sets a variable to.
fn set_to<'a>(plan: &'a ExecPlan, name: &str) -> Option<&'a str> {
    plan.env.get(name).map(String::as_str)
}

#[test]
fn the_account_variables_of_every_client_are_removed() {
    let plan = env_plan("kiro-work");
    let accounts = [
        CLAUDE_ACCOUNT_ENV,
        CLAUDE_DIR_ENV,
        KIRO_ACCOUNT_ENV,
        COPILOT_ACCOUNT_ENV,
    ];
    assert!(accounts.iter().all(|name| removes(&plan, name)));
}

#[test]
fn the_session_variables_of_every_client_are_removed() {
    let plan = env_plan("kiro-work");
    assert!(removes(&plan, CLAUDE_SESSION_ENV));
    assert!(removes(&plan, KIRO_SESSION_ENV));
}

#[test]
fn what_the_configuration_clears_is_removed() {
    let plan = env_plan("kiro-work");
    assert!(removes(&plan, "EXAMPLE_CLOUD_*"));
    assert!(removes(&plan, "EXAMPLE_PROXY"));
}

#[test]
fn what_the_adapter_removes_stays_removed() {
    assert!(removes(&env_plan("kiro-work"), ADAPTER_REMOVES));
}

#[test]
fn no_entry_is_removed_twice() {
    let plan = env_plan("kiro-work");
    let mut unique = plan.env_remove.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(plan.env_remove.len(), unique.len());
}

/// Whether a plan keeps this entry.
fn keeps(plan: &ExecPlan, entry: &str) -> bool {
    plan.env_keep.iter().any(|kept| kept == entry)
}

#[test]
fn every_removal_is_planned_whatever_env_pass_says() {
    let plan = env_plan("claude-work");
    assert!(removes(&plan, KIRO_ACCOUNT_ENV));
    assert!(removes(&plan, "EXAMPLE_CLOUD_*"));
}

#[test]
fn what_a_session_hands_to_its_programs_is_removed_for_every_pot() {
    assert!(removes(&env_plan("claude-work"), CLAUDE_EXTRA_ENV));
    assert!(removes(&env_plan("kiro-work"), CLAUDE_EXTRA_ENV));
}

#[test]
fn an_env_pass_entry_is_kept() {
    assert!(keeps(&env_plan("claude-work"), KIRO_ACCOUNT_ENV));
}

#[test]
fn a_pot_without_env_pass_keeps_nothing() {
    assert_eq!(env_plan("kiro-work").env_keep, Vec::<String>::new());
}

/// A machine with default settings, which clear `AWS_*`, and one pot
/// with these lines of its own.
fn machine_with_pot(lines: &str) -> Machine {
    let pot =
        format!("[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n{lines}");
    Machine::new("", &pot)
}

/// The plan for handing [`TASK`] to the one pot of [`machine_with_pot`].
fn plan_of_pot(lines: &str) -> ExecPlan {
    let machine = machine_with_pot(lines);
    let repo = machine.dir("work/repo");
    planned(&machine, "kiro-work", &request(&repo))
}

#[test]
fn a_single_name_in_env_pass_is_kept_while_its_prefix_is_still_removed() {
    let plan = plan_of_pot("env_pass = [\"AWS_PROFILE\"]");
    assert!(removes(&plan, "AWS_*"));
    assert_eq!(plan.env_keep, ["AWS_PROFILE"]);
}

#[test]
fn an_env_pass_name_that_when_env_wants_unset_is_not_kept() {
    let plan = plan_of_pot(
        "env_pass = [\"AWS_PROFILE\", \"AWS_REGION\"]\nwhen_env = { AWS_PROFILE = \"\" }",
    );
    assert_eq!(plan.env_keep, ["AWS_REGION"]);
}

#[test]
fn an_env_pass_prefix_that_covers_what_when_env_wants_unset_is_not_kept() {
    let plan = env_plan("claude-work");
    assert!(!keeps(&plan, "EXAMPLE_CLOUD_*"));
}

#[test]
fn an_env_pass_entry_that_meets_what_the_adapter_removes_is_not_kept() {
    for pass in [
        ADAPTER_REMOVES,
        "EXAMPLE_REMOVED_*",
        "EXAMPLE_REMOVED_BY_ADAPTER*",
    ] {
        let plan = plan_of_pot(&format!("env_pass = [\"{pass}\", \"AWS_PROFILE\"]"));
        assert_eq!(plan.env_keep, ["AWS_PROFILE"], "{pass}");
    }
}

#[test]
fn an_env_pass_entry_that_only_shares_a_start_with_an_absent_variable_is_kept() {
    let plan = plan_of_pot("env_pass = [\"AWS_PROFILE_*\"]\nwhen_env = { AWS_PROFILE = \"\" }");
    assert_eq!(plan.env_keep, ["AWS_PROFILE_*"]);
}

#[test]
fn an_env_pass_entry_that_meets_a_session_or_mode_variable_is_not_kept() {
    for pass in [
        CLAUDE_EXTRA_ENV,
        CLAUDE_SESSION_ENV,
        KIRO_SESSION_ENV,
        COPILOT_ALLOW_ENV,
        "EXAMPLE_COPILOT_*",
    ] {
        let plan = plan_of_pot(&format!("env_pass = [\"{pass}\", \"AWS_PROFILE\"]"));
        assert_eq!(plan.env_keep, ["AWS_PROFILE"], "{pass}");
        assert!(pass.ends_with('*') || removes(&plan, pass), "{pass}");
    }
}

#[test]
fn an_env_pass_entry_is_kept_once() {
    let plan = plan_of_pot("env_pass = [\"AWS_PROFILE\", \"AWS_PROFILE\"]");
    assert_eq!(plan.env_keep, ["AWS_PROFILE"]);
}

#[test]
fn a_when_env_value_is_set_for_the_task() {
    assert_eq!(set_to(&env_plan("kiro-work"), "EXAMPLE_BACKEND"), Some("1"));
}

#[test]
fn an_empty_when_env_value_is_removed_and_not_set() {
    let plan = env_plan("kiro-work");
    assert!(removes(&plan, "EXAMPLE_REGION"));
    assert_eq!(set_to(&plan, "EXAMPLE_REGION"), None);
}

#[test]
fn an_empty_when_env_value_stays_removed_whatever_env_pass_says() {
    let plan = env_plan("claude-work");
    assert!(removes(&plan, "EXAMPLE_CLOUD_REGION"));
    let spared = |kept: &String| covers(kept, "EXAMPLE_CLOUD_REGION");
    assert!(!plan.env_keep.iter().any(spared));
}

#[test]
fn a_tilde_in_a_when_env_value_is_the_home_directory() {
    let machine = env_machine();
    let repo = machine.dir("work/repo");
    let plan = planned(&machine, "kiro-work", &request(&repo));
    let expected = machine.dirs.home.join(".example-work");
    assert_eq!(
        set_to(&plan, "EXAMPLE_DIR"),
        Some(&*expected.to_string_lossy())
    );
}

#[test]
fn a_tilde_in_a_value_of_the_pots_env_is_the_home_directory() {
    let machine = env_machine();
    let repo = machine.dir("work/repo");
    let plan = planned(&machine, "claude-work", &request(&repo));
    let expected = machine.dirs.home.join(".example-work");
    assert_eq!(
        set_to(&plan, "EXAMPLE_HOME"),
        Some(&*expected.to_string_lossy())
    );
}

#[test]
fn what_the_adapter_sets_goes_over_when_env() {
    assert_eq!(set_to(&env_plan("kiro-work"), ADAPTER_ENV), Some("adapter"));
}

#[test]
fn the_pots_env_goes_over_what_the_adapter_sets() {
    assert_eq!(set_to(&env_plan("claude-work"), ADAPTER_ENV), Some("pot"));
}

#[test]
fn the_depth_marker_is_set_last_and_to_one() {
    // The stand-in sets the marker to a value of its own.
    assert_eq!(set_to(&env_plan("kiro-work"), DEPTH_ENV), Some("1"));
}

#[test]
fn program_and_arguments_are_those_of_the_adapter() {
    let machine = env_machine();
    let repo = machine.dir("work/repo");
    let plan = planned(&machine, "claude-work", &request(&repo));
    let settings = machine.dirs.home.join(".example-work/settings.json");
    let args = ["--mode=Read", "--settings", &*settings.to_string_lossy()];
    assert_eq!(plan.program, "example-claude");
    assert_eq!(plan.args, args);
}

/// The default template around `task`, for a task in `cwd` that is told
/// `access`.
fn wrapped(task: &str, cwd: &Path, access: &str) -> String {
    let cwd = dealer::resolved_dir(cwd);
    // The task goes in last, so that braces in it are not read again.
    config::DEFAULT_TEMPLATE
        .replace("{cwd}", &cwd.to_string_lossy())
        .replace("{access}", access)
        .replace("{task}", task)
}

#[test]
fn the_task_is_wrapped_in_the_template() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let plan = planned(&machine, "kiro-work", &request(&repo));
    let expected = wrapped(TASK, &repo, config::TEXT_ACCESS_READ);
    assert_eq!(plan.stdin, Some(expected));
}

#[test]
fn placeholders_inside_the_task_arrive_as_they_were_written() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let task = "Explain what {cwd} and {access} stand for in a {task} template.";
    let literal = RunRequest {
        task: task.to_string(),
        ..request(&repo)
    };
    let plan = planned(&machine, "kiro-work", &literal);
    let expected = wrapped(task, &repo, config::TEXT_ACCESS_READ);
    assert_eq!(plan.stdin, Some(expected));
}

#[test]
fn the_directory_in_the_template_is_the_resolved_one() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let roundabout = repo.join("../repo");
    let plan = planned(&machine, "kiro-work", &request(&roundabout));
    let line = format!(
        "Working directory: {}\n",
        dealer::resolved_dir(&repo).display()
    );
    assert!(plan.stdin.unwrap().contains(&line));
}

/// The line of the default template that tells a task of `mode` its
/// access, on a machine with these settings.
fn access_line(settings: &str, mode: RunMode) -> String {
    let machine = Machine::new(settings, POTS);
    let repo = machine.dir("work/repo");
    let request = RunRequest {
        mode,
        ..request(&repo)
    };
    let prompt = planned(&machine, "kiro-work", &request).stdin.unwrap();
    let line = prompt.lines().find(|line| line.starts_with("Access: "));
    line.unwrap().to_string()
}

#[test]
fn a_reading_task_is_told_that_it_may_only_read() {
    let expected = "Access: read-only. Do not change files and do not run commands.";
    assert_eq!(access_line("", RunMode::Read), expected);
}

#[test]
fn a_writing_task_is_told_that_it_may_edit_files() {
    let expected = "Access: you may create and edit files here. Do not delete files and do \
                        not run commands.";
    assert_eq!(access_line("", RunMode::Write), expected);
}

#[test]
fn a_task_without_limits_is_told_so() {
    let expected = "Access: full. You may change files and run commands.";
    assert_eq!(access_line("", RunMode::Full), expected);
}

#[test]
fn changed_access_texts_are_used() {
    let settings = "texts = { access_read = \"look\", access_write = \"edit\", access_full \
                        = \"anything\" }";
    let lines =
        [RunMode::Read, RunMode::Write, RunMode::Full].map(|mode| access_line(settings, mode));
    assert_eq!(lines, ["Access: look", "Access: edit", "Access: anything"]);
}

#[test]
fn a_changed_template_is_used() {
    let machine = Machine::new("template = \"{access} | {task}\"", POTS);
    let repo = machine.dir("work/repo");
    let plan = planned(&machine, "kiro-work", &request(&repo));
    let expected = format!("{} | {TASK}", config::TEXT_ACCESS_READ);
    assert_eq!(plan.stdin, Some(expected));
}

/// A plan as an adapter and [`plan`] would leave it, with a prompt and
/// values that must not be shown.
fn plan_to_describe() -> ExecPlan {
    let env = [
        ("EXAMPLE_HOME", "/home/example-user/.example-work"),
        (DEPTH_ENV, "1"),
    ];
    ExecPlan {
        program: "example-kiro".to_string(),
        args: ["chat", "--trust-tools=fs_read", "two words", ""]
            .map(str::to_string)
            .to_vec(),
        stdin: Some(TASK.to_string()),
        env: env
            .into_iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
        env_remove: vec!["EXAMPLE_CLOUD_*".to_string(), KIRO_ACCOUNT_ENV.to_string()],
        env_keep: Vec::new(),
    }
}

/// What `run --dry-run` prints for `plan` on its way to `kiro-work`.
fn described(plan: &ExecPlan) -> String {
    let machine = machine();
    let chosen = Chosen {
        pot: machine.config.pot("kiro-work").unwrap(),
        profile: "work".to_string(),
    };
    describe(&chosen, plan)
}

#[test]
fn a_dry_run_shows_pot_profile_command_and_the_names_of_the_variables() {
    let expected = "\
pot: kiro-work (profile work)
runs: example-kiro chat --trust-tools=fs_read \"two words\" \"\"
sets: EXAMPLE_HOME, TOKENDEALER_DEPTH
removes: EXAMPLE_CLOUD_*, EXAMPLE_KIRO_ACCOUNT";
    assert_eq!(described(&plan_to_describe()), expected);
}

#[test]
fn a_dry_run_names_what_the_plan_keeps_on_a_line_of_its_own() {
    let plan = ExecPlan {
        env_keep: vec![
            "EXAMPLE_CLOUD_PROFILE".to_string(),
            "EXAMPLE_PROXY_*".to_string(),
        ],
        ..plan_to_describe()
    };
    let expected = format!(
        "{}\nkeeps: EXAMPLE_CLOUD_PROFILE, EXAMPLE_PROXY_*",
        described(&plan_to_describe())
    );
    assert_eq!(described(&plan), expected);
}

#[test]
fn a_dry_run_never_shows_the_prompt() {
    assert!(!described(&plan_to_describe()).contains(TASK));
}

#[test]
fn a_dry_run_never_shows_the_value_of_a_variable() {
    assert!(!described(&plan_to_describe()).contains(".example-work"));
}

#[test]
fn a_dry_run_says_so_when_no_variable_is_set_or_removed() {
    let bare = ExecPlan {
        program: "example-kiro".to_string(),
        ..ExecPlan::default()
    };
    let expected = "pot: kiro-work (profile work)\nruns: example-kiro\nsets: none\nremoves: none";
    assert_eq!(described(&bare), expected);
}

#[test]
fn a_task_runs_for_the_configured_time_when_none_is_asked_for() {
    assert_eq!(time_limit(None, 900), 900);
}

#[test]
fn a_task_may_ask_for_less_time_than_is_configured() {
    assert_eq!(time_limit(Some(60), 900), 60);
}

#[test]
fn a_task_never_runs_longer_than_is_configured() {
    assert_eq!(time_limit(Some(5_000), 900), 900);
}

#[test]
fn a_task_that_is_refused_is_not_run() {
    let mut machine = machine();
    machine.set(DEPTH_ENV, "1");
    let repo = machine.dir("work/repo");
    let result = machine.with(|world| run(world, &request(&repo)));
    assert!(matches!(result, Err(Error::Policy(_))));
}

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

#[test]
fn a_calling_session_without_a_profile_gets_no_task_for_a_directory_that_has_one() {
    let mut machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let repo = machine.dir("work/repo");
    // The session was last seen where no rule and no pin gives a
    // profile; the task is asked for in a directory of `work`.
    called_from_session(&mut machine, |record| record.cwd = recorded(&elsewhere));
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(
        reason.starts_with("this kiro session has no profile, so it gets no task"),
        "{reason}"
    );
}
