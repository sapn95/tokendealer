//! What `run --dry-run` prints.

use crate::clients::ExecPlan;

use super::Chosen;

/// What `run --dry-run` prints: the pot and profile, the program with its
/// arguments, and the names of the variables the program would get and lose.
/// Never the prompt, and never the value of a variable.
///
/// Four lines: `pot: <id> (profile <name>)`, `runs: <program> <arguments>`,
/// `sets: <names>` and `removes: <entries>`, and a fifth, `keeps: <entries>`,
/// when the plan spares something from what it removes. The entries are those
/// of the plan, a prefix such as `AWS_*` included: which variables a prefix
/// means is only known where the program is started. What the plan holds for
/// standard input is never looked at, and every adapter hands the prompt over
/// there.
pub fn describe(chosen: &Chosen, plan: &ExecPlan) -> String {
    let words: Vec<String> = std::iter::once(&plan.program)
        .chain(&plan.args)
        .map(|word| shown_word(word))
        .collect();
    let sets: Vec<&str> = plan.env.keys().map(String::as_str).collect();
    let removes: Vec<&str> = plan.env_remove.iter().map(String::as_str).collect();
    let keeps: Vec<&str> = plan.env_keep.iter().map(String::as_str).collect();
    let mut lines = vec![
        format!("pot: {} (profile {})", chosen.pot.id, chosen.profile),
        format!("runs: {}", words.join(" ")),
        format!("sets: {}", list_or_none(&sets)),
        format!("removes: {}", list_or_none(&removes)),
    ];
    // A line that said `keeps: none` on every run would be noise: most pots
    // pass nothing on.
    if !keeps.is_empty() {
        lines.push(format!("keeps: {}", list_or_none(&keeps)));
    }
    lines.join("\n")
}

/// One word of a command for people: as it is, or in quotes with escapes
/// when it is empty or holds a space, a quote or a control character, so
/// that the words can still be told apart.
fn shown_word(word: &str) -> String {
    let plain = |c: char| !c.is_whitespace() && !c.is_control() && !matches!(c, '"' | '\\');
    if !word.is_empty() && word.chars().all(plain) {
        word.to_string()
    } else {
        format!("{word:?}")
    }
}

/// Names as a list for people; `none` when there are none.
fn list_or_none(names: &[&str]) -> String {
    if names.is_empty() {
        "none".to_string()
    } else {
        names.join(", ")
    }
}
