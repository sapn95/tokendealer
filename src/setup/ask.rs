//! Asking questions: one small trait, and the three ways to answer it.
//!
//! The questions of `setup` never touch a stream. They ask an [`Ask`], which
//! a person answers at a terminal ([`Terminal`]), a flag answers with every
//! default ([`Defaults`]), and a test answers from a script. Only two things
//! are needed of it, to say a line and to ask for one; choices, numbers and
//! yes-or-no questions are built on those two below.

#[cfg(test)]
use std::collections::VecDeque;
use std::io::{BufRead, Write};

/// Somebody who can be told things and asked for a line of text.
pub trait Ask {
    /// Tell the person a text, which may span lines.
    fn say(&mut self, text: &str);

    /// Show what a question needs to be understood: its explanation, and the
    /// numbered choices it offers. A person reads it; where nobody is asked
    /// it has no reader, so [`Defaults`] leaves it out of its record.
    fn menu(&mut self, text: &str) {
        self.say(text);
    }

    /// Ask a question and return the answer, trimmed. An empty answer, or no
    /// answer at all, is `default`. A non-empty `default` is shown behind the
    /// question in brackets.
    fn line(&mut self, question: &str, default: &str) -> String;
}

/// The question as it is put to the person: with its default in brackets.
fn prompt(question: &str, default: &str) -> String {
    if default.is_empty() {
        format!("{question}: ")
    } else {
        format!("{question} [{default}]: ")
    }
}

/// A person at a terminal: questions go out on `output`, answers come in
/// from `input`, one line each. The end of the input answers every question
/// with its default, so that a closed pipe finishes instead of hanging.
pub struct Terminal<R, W> {
    /// Where the answers are read.
    input: R,
    /// Where the questions are written.
    output: W,
}

impl<R: BufRead, W: Write> Terminal<R, W> {
    /// A terminal that reads `input` and writes `output`.
    pub fn new(input: R, output: W) -> Self {
        Self { input, output }
    }

    /// What was written so far, for a test to read.
    #[cfg(test)]
    pub(crate) fn into_output(self) -> W {
        self.output
    }
}

impl<R: BufRead, W: Write> Ask for Terminal<R, W> {
    /// Write the text and a line end. A reader that has gone away is no
    /// reason to fail.
    fn say(&mut self, text: &str) {
        let _ = writeln!(self.output, "{text}");
    }

    /// Write the question, flush it so that it shows before the person
    /// types, and read one line.
    fn line(&mut self, question: &str, default: &str) -> String {
        let _ = write!(self.output, "{}", prompt(question, default));
        let _ = self.output.flush();
        let mut answer = String::new();
        let read = self.input.read_line(&mut answer).unwrap_or(0);
        let answer = answer.trim();
        if read == 0 || answer.is_empty() {
            return default.to_string();
        }
        answer.to_string()
    }
}

/// Nobody: every question gets its default and none is put. What is said,
/// the findings and the notes about what was left out, is written to
/// `output`; the explanation of a question is not.
pub struct Defaults<W> {
    /// Where the record is written.
    output: W,
}

impl<W: Write> Defaults<W> {
    /// Accept every default and write the record to `output`.
    pub fn new(output: W) -> Self {
        Self { output }
    }
}

impl<W: Write> Ask for Defaults<W> {
    /// Write the text and a line end.
    fn say(&mut self, text: &str) {
        let _ = writeln!(self.output, "{text}");
    }

    /// Nothing is asked, so there is nothing to explain.
    fn menu(&mut self, _text: &str) {}

    /// Take the default, silently.
    fn line(&mut self, _question: &str, default: &str) -> String {
        default.to_string()
    }
}

/// Answers from a script, for a test: each question takes the next answer,
/// and one that is asked after the script ran out takes its default. What was
/// said and asked is kept, to be read afterwards.
#[cfg(test)]
pub(crate) struct Scripted {
    /// The answers still to give.
    answers: VecDeque<String>,
    /// Answers to a question by what it says, each given once, wherever the
    /// question comes in the interview.
    keyed: Vec<(String, String)>,
    /// Everything said, and every question as it was put.
    pub(crate) said: String,
}

#[cfg(test)]
impl Scripted {
    /// A script of these answers; an empty one is Enter.
    pub(crate) fn new(answers: &[&str]) -> Self {
        Self {
            answers: answers.iter().map(ToString::to_string).collect(),
            keyed: Vec::new(),
            said: String::new(),
        }
    }

    /// Answer the first question that contains `question` with `answer`,
    /// wherever it comes.
    pub(crate) fn when(mut self, question: &str, answer: &str) -> Self {
        self.keyed.push((question.to_string(), answer.to_string()));
        self
    }

    /// How many answers have not been asked for.
    pub(crate) fn left(&self) -> usize {
        self.answers.len()
    }
}

#[cfg(test)]
impl Ask for Scripted {
    fn say(&mut self, text: &str) {
        self.said.push_str(text);
        self.said.push('\n');
    }

    fn line(&mut self, question: &str, default: &str) -> String {
        self.said.push_str(&prompt(question, default));
        self.said.push('\n');
        if let Some(at) = self
            .keyed
            .iter()
            .position(|(part, _)| question.contains(part.as_str()))
        {
            return self.keyed.remove(at).1;
        }
        match self.answers.pop_front() {
            Some(answer) if !answer.trim().is_empty() => answer.trim().to_string(),
            _ => default.to_string(),
        }
    }
}

/// Ask for a text until `check` accepts it. A refusal is said, with its
/// reason, and the question is put again; the default must be one that
/// `check` accepts, or a person who only presses Enter would never get on.
pub(super) fn text(
    ask: &mut dyn Ask,
    question: &str,
    default: &str,
    check: impl Fn(&str) -> Result<(), String>,
) -> String {
    loop {
        let answer = ask.line(question, default);
        match check(&answer) {
            Ok(()) => return answer,
            Err(reason) => ask.say(&format!("  {reason}")),
        }
    }
}

/// Ask a yes-or-no question. `y`, `yes`, `n` and `no` are understood in any
/// case; anything else is asked again.
pub fn confirm(ask: &mut dyn Ask, question: &str, default: bool) -> bool {
    let shown = if default { "y" } else { "n" };
    let question = format!("{question} (y/n)");
    loop {
        match ask.line(&question, shown).to_ascii_lowercase().as_str() {
            "y" | "yes" => return true,
            "n" | "no" => return false,
            _ => ask.say("  Answer y or n."),
        }
    }
}

/// One choice offered to the person: the word a configuration holds, and a
/// few words on what it means.
pub(super) struct Choice {
    /// What the answer is called, and what is written to the file.
    name: String,
    /// What it means, shown behind the name.
    about: String,
}

impl Choice {
    /// A choice called `name` that means `about`.
    pub(super) fn new(name: &str, about: &str) -> Self {
        Self {
            name: name.to_string(),
            about: about.to_string(),
        }
    }
}

/// Offer numbered choices and return the index of the one picked, by its
/// number or by its name. `default` is the index taken on Enter.
pub(super) fn choose(
    ask: &mut dyn Ask,
    question: &str,
    options: &[Choice],
    default: usize,
) -> usize {
    ask.menu(question);
    for (index, option) in options.iter().enumerate() {
        let about = match option.about.is_empty() {
            true => String::new(),
            false => format!(": {}", option.about),
        };
        ask.menu(&format!("  {}) {}{about}", index + 1, option.name));
    }
    let default = default.min(options.len().saturating_sub(1));
    let shown = (default + 1).to_string();
    loop {
        let answer = ask.line("Choice", &shown);
        let by_number = answer.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
        let by_name = options.iter().position(|option| option.name == answer);
        match by_number.filter(|index| *index < options.len()).or(by_name) {
            Some(index) => return index,
            None => ask.say(&format!("  Pick a number from 1 to {}.", options.len())),
        }
    }
}

/// Offer numbered items and return the indexes of those picked, in the order
/// of the items and each once. The answer is numbers separated by spaces or
/// commas; `defaults` are the indexes taken on Enter. An answer that picks
/// nothing, or a number there is no item for, is asked again.
pub(super) fn pick_many(
    ask: &mut dyn Ask,
    question: &str,
    items: &[String],
    defaults: &[usize],
) -> Vec<usize> {
    ask.menu(question);
    for (index, item) in items.iter().enumerate() {
        ask.menu(&format!("  {}) {item}", index + 1));
    }
    let shown: Vec<String> = defaults
        .iter()
        .map(|index| (index + 1).to_string())
        .collect();
    loop {
        let answer = ask.line("Numbers, separated by spaces", &shown.join(" "));
        match numbers(&answer, items.len()) {
            Some(picked) if !picked.is_empty() => return picked,
            _ => ask.say(&format!(
                "  Give one or more numbers from 1 to {}.",
                items.len()
            )),
        }
    }
}

/// The numbers in `answer`, separated by spaces or commas, as sorted indexes
/// without repeats. `None` when a word is no number from 1 to `count`.
pub(super) fn numbers(answer: &str, count: usize) -> Option<Vec<usize>> {
    let mut picked: Vec<usize> = Vec::new();
    for word in answer.split([' ', ',']).filter(|word| !word.is_empty()) {
        let index = word.parse::<usize>().ok()?.checked_sub(1)?;
        if index >= count {
            return None;
        }
        picked.push(index);
    }
    picked.sort_unstable();
    picked.dedup();
    Some(picked)
}

/// The words of an answer separated by spaces or commas, for a question that
/// takes a list of patterns.
pub(super) fn words(answer: &str) -> Vec<String> {
    answer
        .split([' ', ','])
        .filter(|word| !word.is_empty())
        .map(ToString::to_string)
        .collect()
}
