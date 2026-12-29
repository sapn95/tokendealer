//! How fast a pot may be used up by handed-over tasks.
//!
//! A monthly quota that eight runs can empty in a quarter of an hour needs
//! more than a look at what is left. So every run on a pot that counts an
//! amount passes four gates before it starts, and is watched while it runs:
//!
//! 1. The **model policy**: the pot's allowed models, and `--allow-expensive`
//!    for the large ones, which also have an allowance of their own.
//! 2. The **estimate**: what a run on that model is likely to use, by the
//!    runs before it. It has to fit the limit per run and what is left of the
//!    hour, the day and the period.
//! 3. The **slots**: how many runs may be under way at once.
//! 4. The **probe**: while no run on a model has been measured within the
//!    last hour, one run goes ahead and the others wait for its real cost.
//!
//! What a run used is kept per pot in the `ledger`, numbers and model
//! names only. [`crate::exec`] makes the runs; everything here decides from
//! counts it is given. See `docs/adr/0010-*`.

mod alive;
mod estimate;
mod guard;
mod ledger;
mod limits;
mod spend;
mod ticket;

pub(crate) use guard::Guard;
pub(crate) use spend::unit_name;
pub use spend::{Spend, spend};

/// An amount for people: one decimal, and none for a whole number.
pub(crate) fn amount(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").unwrap_or(&text).to_string()
}

#[cfg(test)]
mod tests;
