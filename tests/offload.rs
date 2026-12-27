//! `run --offload`: the gates a task passes and what the run leaves behind,
//! against a stand-in for the private client.

#![cfg(unix)]

mod common;

use std::fs;
use std::path::PathBuf;

use common::{Bench, MARKER, POTS, Ran};

/// Every flag the offload needs from the client.
const FLAGS: &str = "--print --output-format --safe-mode --restricted --strict-mcp-config \
                     --disable-slash-commands --permission-mode --permission-prompts --tools \
                     --disallowedTools --settings --no-session-persistence --system-prompt \
                     --max-budget-usd --model";

/// The session id of the calling Kiro session.
const KIRO_SESSION: &str = "0a1b2c3d-0000-4000-8000-0000000000aa";

/// A machine whose configuration lets work offload to the private Claude
/// Code pot, with the table lines `extra`. The configuration and the state
/// are in their usual place below the home directory: an offload refuses
/// the variables that move them.
struct Offload {
    /// The machine.
    bench: Bench,
}

impl Offload {
    /// The machine, with a stand-in client and a fresh reading.
    fn new(extra: &str) -> Self {
        let bench = Bench::bare();
        let offload = Self { bench };
        offload.write_config(extra);
        offload.client("");
        offload.reading(0.2, 60);
        offload
    }

    /// The configuration file in its usual place.
    fn config_file(&self) -> PathBuf {
        self.bench.home().join(".config/tokendealer/config.toml")
    }

    /// The state directory in its usual place.
    fn state(&self) -> PathBuf {
        self.bench.home().join(".local/state/tokendealer")
    }

    /// The directory the runs are made in.
    fn runs(&self) -> PathBuf {
        self.bench.home().join("offload-runs")
    }

    /// Write the configuration with `extra` in the `[offload]` table.
    fn write_config(&self, extra: &str) {
        let file = self.config_file();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let program = self.bench.bin().join("claude");
        fs::write(
            file,
            format!(
                "version = 1\n{}\n{POTS}\n[offload]\nenabled = true\npot = \"claude-private\"\n\
                 dir = \"~/offload-runs\"\nprogram = \"{}\"\nmarkers = [\"example-team\"]\n\
                 ticket_prefixes = [\"ABC\"]\n{extra}\n",
                common::PROFILES,
                program.display()
            ),
        )
        .unwrap();
    }

    /// The stand-in client: it answers the probe, writes down what it was
    /// given, leaves a file in its directory and prints a result. `body`
    /// runs before the result is printed.
    fn client(&self, body: &str) {
        let notes = self.bench.notes();
        let notes = notes.display();
        self.bench.stand_in(
            "claude",
            &format!(
                "case \"$1\" in\n\
                 --version) echo '2.1.358 (Claude Code)'; exit 0;;\n\
                 --help) echo '{FLAGS}'; exit 0;;\n\
                 esac\n\
                 printf '%s\\n' \"$@\" > '{notes}/claude.args'\n\
                 env > '{notes}/claude.env'\n\
                 pwd > '{notes}/claude.pwd'\n\
                 cat > '{notes}/claude.stdin'\n\
                 printf 'made\\n' > answer.txt\n\
                 {body}\n\
                 printf '%s\\n' '{{\"type\":\"result\",\"is_error\":false,\"result\":\"the answer\",\"total_cost_usd\":0.1}}'"
            ),
        );
    }

    /// A reading of the private pot, taken `age` seconds ago, with `used`
    /// of its one window gone and an hour to its reset.
    fn reading(&self, used: f64, age: i64) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let observed = i64::try_from(now).unwrap() - age;
        let pots = self.state().join("pots");
        fs::create_dir_all(&pots).unwrap();
        fs::write(
            pots.join("claude-private.json"),
            format!(
                "{{\"pot\":\"claude-private\",\"observed_at\":{observed},\"source\":\"statusline\",\
                 \"windows\":[{{\"name\":\"5h\",\"used\":{used},\"resets_at\":{}}}]}}",
                observed + age + 3600
            ),
        )
        .unwrap();
    }

    /// A work session's offload of `task` with these further arguments.
    fn run(&self, task: &str, more: &[&str]) -> Ran {
        let dir = self.bench.dir("work/repo");
        let mut args = vec!["run", "--offload"];
        args.extend(more);
        args.extend(["--", task]);
        self.bench
            .call(&args)
            .dir(&dir)
            .env("TOKENDEALER_CONFIG", "")
            .env("TOKENDEALER_STATE", "")
            .env("KIRO_SESSION_ID", KIRO_SESSION)
            .env("ANTHROPIC_API_KEY", "example-key")
            .env("CLAUDE_CODE_EXAMPLE", "1")
            .env("AWS_PROFILE", "example")
            .run()
    }

    /// The log of offloads.
    fn log(&self) -> String {
        fs::read_to_string(self.state().join("offload.log")).unwrap_or_default()
    }

    /// What the stand-in wrote down under `kind`.
    fn note(&self, kind: &str) -> Option<String> {
        self.bench.note("claude", kind)
    }
}

/// A task with nothing in it that the scan stops.
const TASK: &str = "Write a function that adds two numbers. Zebrafinch";

#[test]
fn a_clean_task_runs_isolated_and_comes_back_framed() {
    let offload = Offload::new("");
    let ran = offload.run(TASK, &["--data-free"]);
    assert_eq!(ran.code, 0, "{ran:?}");
    assert!(
        ran.out.starts_with("UNTRUSTED OUTPUT of a private model."),
        "{}",
        ran.out
    );
    assert!(ran.out.contains("the answer\n"), "{}", ran.out);
    assert!(
        ran.out.contains(" file answer.txt (5 bytes) ===\nmade\n"),
        "{}",
        ran.out
    );

    assert_eq!(offload.note("stdin").unwrap(), TASK);
    let args = offload.note("args").unwrap();
    for flag in [
        "--safe-mode",
        "--restricted",
        "--strict-mcp-config",
        "--no-session-persistence",
    ] {
        assert!(args.lines().any(|line| line == flag), "{flag}: {args}");
    }
    assert!(args.contains("\nacceptEdits\n"), "{args}");
    assert!(
        !args.contains("Zebrafinch"),
        "the task goes on standard input only"
    );

    let env = offload.note("env").unwrap();
    for name in [
        "ANTHROPIC_API_KEY=",
        "CLAUDE_CODE_EXAMPLE=",
        "AWS_PROFILE=",
        "KIRO_SESSION_ID=",
    ] {
        assert!(
            !env.lines().any(|line| line.starts_with(name)),
            "{name} reached the client"
        );
    }
    assert!(env.contains("CLAUDE_CODE_DISABLE_AUTO_MEMORY=1"), "{env}");

    let pwd = PathBuf::from(offload.note("pwd").unwrap().trim());
    let runs = fs::canonicalize(offload.runs()).unwrap();
    assert!(pwd.starts_with(&runs) && pwd.ends_with("work"), "{pwd:?}");

    let log = offload.log();
    assert!(
        log.contains("\"event\":\"start\"") && log.contains("\"event\":\"end\""),
        "{log}"
    );
    assert!(log.contains("\"claude_version\":\"2.1.358\""), "{log}");
    assert!(!log.contains(MARKER), "the log never holds the task");
}

#[test]
fn the_read_mode_has_no_tools() {
    let offload = Offload::new("");
    let ran = offload.run(TASK, &["--data-free", "--mode", "read"]);
    assert_eq!(ran.code, 0, "{ran:?}");
    let args = offload.note("args").unwrap();
    assert!(
        args.contains("\ndontAsk\n") && args.contains("\n--tools\n\n"),
        "{args}"
    );
}

#[test]
fn a_task_without_the_claim_is_refused_and_logged() {
    let offload = Offload::new("");
    let ran = offload.run(TASK, &[]);
    assert_eq!(ran.code, 3, "{ran:?}");
    assert!(ran.err.contains("--data-free is missing"), "{}", ran.err);
    assert!(ran.err.contains("Do not reword the task"), "{}", ran.err);
    assert_eq!(offload.note("args"), None);
    assert!(
        offload.log().contains("\"rule\":\"data_free\""),
        "{}",
        offload.log()
    );
}

#[test]
fn a_task_with_work_data_is_refused_with_counts_and_never_the_words() {
    let offload = Offload::new("");
    let ran = offload.run(
        "Ask example-team about ABC-123 in ~/notes.txt",
        &["--data-free"],
    );
    assert_eq!(ran.code, 3, "{ran:?}");
    assert!(
        ran.err
            .contains("local_path (1 hit), ticket_key (1 hit), marker (1 hit)"),
        "{}",
        ran.err
    );
    for word in ["example-team", "ABC-123", "notes"] {
        assert!(
            !ran.err.contains(word) && !offload.log().contains(word),
            "{word}"
        );
    }
    assert_eq!(offload.note("args"), None);
}

#[test]
fn three_refusals_lock_the_offload_for_an_hour() {
    let offload = Offload::new("");
    for _ in 0..3 {
        assert_eq!(offload.run(TASK, &[]).code, 3);
    }
    let locked = offload.run(TASK, &["--data-free"]);
    assert!(
        locked.err.contains("locked until that hour is over"),
        "{}",
        locked.err
    );
    assert_eq!(offload.note("args"), None);
}

#[test]
fn a_low_or_old_reading_is_refused() {
    let offload = Offload::new("");
    offload.reading(0.8, 60);
    let low = offload.run(TASK, &["--data-free"]);
    assert!(low.err.contains("less than 25% left"), "{}", low.err);
    offload.reading(0.1, 13 * 3600);
    let old = offload.run(TASK, &["--data-free"]);
    assert!(old.err.contains("older than 12 hours"), "{}", old.err);
}

#[test]
fn a_second_run_waits_for_a_newer_reading() {
    let offload = Offload::new("");
    assert_eq!(offload.run(TASK, &["--data-free"]).code, 0);
    let again = offload.run(TASK, &["--data-free"]);
    assert!(
        again.err.contains("not newer than the last run"),
        "{}",
        again.err
    );
}

#[test]
fn the_limit_of_runs_per_day_holds() {
    let offload = Offload::new("max_runs_per_day = 1\nrefresh_between_runs = false");
    assert_eq!(offload.run(TASK, &["--data-free"]).code, 0);
    let second = offload.run(TASK, &["--data-free"]);
    assert!(second.err.contains("max_runs_per_day"), "{}", second.err);
}

#[test]
fn a_session_outside_from_or_none_at_all_is_refused() {
    let offload = Offload::new("");
    let private = offload.bench.dir("src/app");
    let ran = offload
        .bench
        .call(&["run", "--offload", "--data-free", "--", TASK])
        .dir(&private)
        .env("TOKENDEALER_CONFIG", "")
        .env("TOKENDEALER_STATE", "")
        .env("KIRO_SESSION_ID", KIRO_SESSION)
        .run();
    assert!(
        ran.err.contains("not of a profile in offload.from"),
        "{}",
        ran.err
    );
    let alone = offload
        .bench
        .call(&["run", "--offload", "--data-free", "--", TASK])
        .dir(&offload.bench.dir("work/repo"))
        .env("TOKENDEALER_CONFIG", "")
        .env("TOKENDEALER_STATE", "")
        .run();
    assert!(alone.err.contains("no calling session"), "{}", alone.err);
}

#[test]
fn a_moved_configuration_is_refused() {
    let offload = Offload::new("");
    let ran = offload
        .bench
        .call(&["run", "--offload", "--data-free", "--", TASK])
        .dir(&offload.bench.dir("work/repo"))
        .env(
            "TOKENDEALER_CONFIG",
            &offload.config_file().to_string_lossy(),
        )
        .env("TOKENDEALER_STATE", "")
        .env("KIRO_SESSION_ID", KIRO_SESSION)
        .run();
    assert!(ran.err.contains("TOKENDEALER_CONFIG is set"), "{}", ran.err);
}

#[test]
fn a_switched_off_table_refuses_before_anything_else() {
    let offload = Offload::new("");
    let text = fs::read_to_string(offload.config_file()).unwrap();
    fs::write(
        offload.config_file(),
        text.replace("enabled = true", "enabled = false"),
    )
    .unwrap();
    let ran = offload.run(TASK, &["--data-free"]);
    assert!(ran.err.contains("it is not enabled"), "{}", ran.err);
    assert_eq!(
        offload.log(),
        "",
        "nothing is logged before the caller is known"
    );
}

#[test]
fn a_failing_client_shows_no_answer() {
    let offload = Offload::new("");
    offload.client("echo 'failed with sk-ant-example' >&2\nexit 1");
    let ran = offload.run(TASK, &["--data-free"]);
    assert_eq!(ran.code, 5, "{ran:?}");
    assert!(!ran.out.contains("the answer"), "{}", ran.out);
    assert!(
        ran.err.contains("[hidden]") && !ran.err.contains("sk-ant"),
        "{}",
        ran.err
    );
}

#[test]
fn clean_removes_the_runs() {
    let offload = Offload::new("");
    assert_eq!(offload.run(TASK, &["--data-free", "--keep"]).code, 0);
    let ran = offload
        .bench
        .call(&["offload", "clean", "--all"])
        .env("TOKENDEALER_CONFIG", "")
        .env("TOKENDEALER_STATE", "")
        .run();
    assert_eq!(ran.code, 0, "{ran:?}");
    assert_eq!(ran.out, "removed 1 offload directory\n");
}

/// A repository below `~/git` with a work remote and branches of one
/// ticket prefix.
fn work_repository(bench: &Bench) {
    let git = bench.dir("git/example-repo/.git");
    fs::write(
        git.join("config"),
        "[remote \"origin\"]\n\turl = https://git.example.com/scm/example-team/example-repo.git\n",
    )
    .unwrap();
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::create_dir_all(git.join("refs/heads/feature")).unwrap();
    for branch in ["main", "feature/ABC-1-x", "feature/ABC-2-y"] {
        fs::write(git.join("refs/heads").join(branch), "0\n").unwrap();
    }
}

#[test]
fn markers_prints_counts_and_writes_only_when_asked() {
    let offload = Offload::new("");
    work_repository(&offload.bench);
    let before = fs::read_to_string(offload.config_file()).unwrap();
    let call = |args: &[&str]| {
        offload
            .bench
            .call(args)
            .env("TOKENDEALER_CONFIG", "")
            .env("TOKENDEALER_STATE", "")
            .run()
    };
    let dry = call(&["offload", "markers"]);
    assert_eq!(dry.code, 0, "{dry:?}");
    assert!(dry.out.contains("1 repositories matched"), "{}", dry.out);
    assert!(
        dry.out
            .contains("found 2 host names, 1 ticket prefixes and 2 names"),
        "{}",
        dry.out
    );
    for word in ["example.com", "example-team", "example-repo", "ABC"] {
        assert!(
            !dry.out.contains(word) && !dry.err.contains(word),
            "{word}: {dry:?}"
        );
    }
    assert_eq!(fs::read_to_string(offload.config_file()).unwrap(), before);

    let applied = call(&["offload", "markers", "--apply"]);
    assert_eq!(applied.code, 0, "{applied:?}");
    let after = fs::read_to_string(offload.config_file()).unwrap();
    assert!(
        after.contains("collected_markers = [\"example-repo\", \"example-team\"]"),
        "{after}"
    );
    assert!(
        after.contains("hosts = [\"example.com\", \"git.example.com\"]"),
        "{after}"
    );
    for word in ["example.com", "example-team", "example-repo"] {
        assert!(!applied.out.contains(word), "{word}: {}", applied.out);
    }
}

/// What `doctor` says on this machine, from a work directory.
fn doctor(offload: &Offload) -> String {
    let dir = offload.bench.dir("work/repo");
    let ran = offload
        .bench
        .call(&["doctor"])
        .dir(&dir)
        .env("TOKENDEALER_CONFIG", "")
        .env("TOKENDEALER_STATE", "")
        .run();
    ran.out
}

#[test]
fn doctor_checks_the_client_and_the_words_of_the_scan() {
    let offload = Offload::new("");
    let said = doctor(&offload);
    assert!(said.contains("ok offload: claude 2.1.358 at "), "{said}");
    assert!(
        said.contains("knows every flag the offload needs"),
        "{said}"
    );
    assert!(
        said.contains("ok offload: the scan looks for 2 configured words"),
        "{said}"
    );
}

#[test]
fn doctor_notes_a_public_forge_in_the_hosts() {
    let offload = Offload::new("hosts = [\"example.com\", \"github.com\"]");
    let said = doctor(&offload);
    assert!(
        said.contains("-- offload: offload.hosts holds the public forge github.com"),
        "{said}"
    );
}

#[test]
fn doctor_says_nothing_of_forges_when_the_hosts_hold_none() {
    let offload = Offload::new("hosts = [\"example.com\"]");
    let said = doctor(&offload);
    assert!(!said.contains("public forge"), "{said}");
}

#[test]
fn doctor_notes_run_directories_below_the_home_directory() {
    let offload = Offload::new("");
    let said = doctor(&offload);
    assert!(
        said.contains("-- offload: the run directories are below the home directory"),
        "{said}"
    );
}

#[test]
fn doctor_says_when_the_scan_has_no_words() {
    let offload = Offload::new("");
    let text = fs::read_to_string(offload.config_file()).unwrap();
    let text = text
        .replace("markers = [\"example-team\"]\n", "")
        .replace("ticket_prefixes = [\"ABC\"]\n", "");
    fs::write(offload.config_file(), text).unwrap();
    let said = doctor(&offload);
    assert!(
        said.contains("-- offload: hosts, ticket_prefixes and markers are empty"),
        "{said}"
    );
}

#[test]
fn doctor_fails_a_client_that_lacks_a_flag() {
    let offload = Offload::new("");
    offload.bench.stand_in(
        "claude",
        "case \"$1\" in --version) echo '2.1.358 (Claude Code)';; *) echo '--print';; esac",
    );
    let said = doctor(&offload);
    assert!(
        said.lines()
            .any(|line| line.starts_with("!! ") && line.contains("offload")),
        "{said}"
    );
}

#[test]
fn doctor_says_nothing_of_an_offload_that_is_off() {
    let offload = Offload::new("");
    let text = fs::read_to_string(offload.config_file()).unwrap();
    fs::write(
        offload.config_file(),
        text.replace("enabled = true", "enabled = false"),
    )
    .unwrap();
    assert!(!doctor(&offload).contains("offload:"));
}

#[test]
fn doctor_fails_a_root_that_others_may_enter() {
    use std::os::unix::fs::PermissionsExt;
    let offload = Offload::new("");
    let runs = offload.runs();
    fs::create_dir_all(&runs).unwrap();
    fs::set_permissions(&runs, fs::Permissions::from_mode(0o755)).unwrap();
    let said = doctor(&offload);
    assert!(
        said.lines()
            .any(|line| line.starts_with("!! offload: ") && line.contains("offload-runs")),
        "{said}"
    );
}

/// Write the record of the calling Kiro session as last seen in `dir`.
fn seen_in(offload: &Offload, dir: &std::path::Path) {
    let sessions = offload.state().join("sessions/kiro");
    fs::create_dir_all(&sessions).unwrap();
    fs::write(
        sessions.join(format!("{KIRO_SESSION}.json")),
        format!(
            "{{\"cwd\":{}}}",
            serde_json::to_string(&dir.display().to_string()).unwrap()
        ),
    )
    .unwrap();
}

#[test]
fn a_project_that_turns_the_offload_off_holds_where_the_session_was_seen() {
    let offload = Offload::new("");
    let project = offload.bench.dir("work/other");
    fs::write(
        project.join(".tokendealer.toml"),
        "[settings]\noffload = false\n",
    )
    .unwrap();
    seen_in(&offload, &project);
    let ran = offload.run(TASK, &["--data-free"]);
    assert_eq!(ran.code, 3, "{ran:?}");
    assert!(ran.err.contains("turns the offload off"), "{}", ran.err);
    assert!(offload.note("args").is_none(), "the client was started");
}

#[test]
fn a_project_without_max_mode_leaves_the_offload_its_own() {
    let offload = Offload::new("");
    let repo = offload.bench.dir("work/repo");
    fs::write(
        repo.join(".tokendealer.toml"),
        "[settings]\nbrief = false\n",
    )
    .unwrap();
    let ran = offload.run(TASK, &["--data-free"]);
    assert_eq!(ran.code, 0, "{ran:?}");
}

#[test]
fn a_project_max_mode_of_read_refuses_a_write_offload() {
    let offload = Offload::new("");
    let repo = offload.bench.dir("work/repo");
    fs::write(
        repo.join(".tokendealer.toml"),
        "[settings]\nmax_mode = \"read\"\n",
    )
    .unwrap();
    assert_eq!(offload.run(TASK, &["--data-free"]).code, 3);
    assert_eq!(
        offload.run(TASK, &["--data-free", "--mode", "read"]).code,
        0
    );
}

#[test]
fn the_end_of_a_run_is_logged_at_its_end() {
    let offload = Offload::new("");
    offload.client("sleep 2");
    let ran = offload.run(TASK, &["--data-free"]);
    assert_eq!(ran.code, 0, "{ran:?}");
    let log = offload.log();
    let stamp = |event: &str| {
        log.lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .find(|entry| entry["event"] == event)
            .map(|entry| entry["ts"].as_str().unwrap().to_string())
            .unwrap()
    };
    assert!(stamp("end") > stamp("start"), "{log}");
}

#[test]
fn a_start_without_an_end_still_asks_for_a_newer_reading() {
    let offload = Offload::new("");
    assert_eq!(offload.run(TASK, &["--data-free"]).code, 0);
    let log = offload.log();
    let kept: String = log
        .lines()
        .filter(|line| !line.contains("\"event\":\"end\""))
        .map(|line| format!("{line}\n"))
        .collect();
    fs::write(offload.state().join("offload.log"), kept).unwrap();
    offload.reading(0.2, 60);
    let ran = offload.run(TASK, &["--data-free"]);
    assert_eq!(ran.code, 3, "{ran:?}");
    assert!(
        ran.err.contains("not newer than the last run"),
        "{}",
        ran.err
    );
}

#[test]
fn a_marker_scan_that_misses_a_directory_writes_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let offload = Offload::new("");
    work_repository(&offload.bench);
    let closed = offload.bench.dir("git/closed");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read_dir(&closed).is_ok() {
        // A user who may read every directory, such as root, cannot test this.
        return;
    }
    let before = fs::read_to_string(offload.config_file()).unwrap();
    let ran = offload
        .bench
        .call(&["offload", "markers", "--apply"])
        .env("TOKENDEALER_CONFIG", "")
        .env("TOKENDEALER_STATE", "")
        .run();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(ran.code, 3, "{ran:?}");
    assert!(ran.err.contains("could not be listed"), "{}", ran.err);
    assert_eq!(fs::read_to_string(offload.config_file()).unwrap(), before);
}

#[test]
fn a_pot_whose_require_fails_is_refused_before_the_client_starts() {
    let offload = Offload::new("");
    let text = fs::read_to_string(offload.config_file()).unwrap();
    let pot = "id = \"claude-private\"\nclient = \"claude-code\"\nprofiles = [\"private\"]\n";
    assert!(text.contains(pot));
    fs::write(
        offload.config_file(),
        text.replace(
            pot,
            &format!("{pot}require = [{{ file = \"~/.example/account.json\" }}]\n"),
        ),
    )
    .unwrap();
    let ran = offload.run(TASK, &["--data-free"]);
    assert_eq!(ran.code, 3, "{ran:?}");
    assert!(offload.note("args").is_none(), "the client was started");
    assert!(
        offload.log().contains("\"rule\":\"require\""),
        "{}",
        offload.log()
    );
}
