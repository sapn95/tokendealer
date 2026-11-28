//! The notices that need usage: the brief and the thresholds.

use super::brief::brief;
use super::hook::{Notes, Scene, Told};
use super::readings::{readings, stored_readings};
use super::text::said;
use super::{BRIEF_KEY, NONE, PROMPT_MAX_AGE_SECS, ROUNDING, UNKNOWN_RESET, World};
use crate::clients::EventKind;
use crate::config::Pot;
use crate::profile::Resolved;
use crate::quota::{Reading, Window};
use crate::rank;
use crate::render;
use crate::store;
use crate::time::{self, Unix};

/// Steps 7 and 8 of [`handle`](super::handle): the notices that need usage. Usage is read
/// here and nowhere before, and only for the pots a due notice is about.
pub(super) fn usage_notices(
    world: &World,
    scene: &Scene,
    profile: &Resolved,
    own: Option<&Pot>,
    told: &Told,
    notes: &mut Notes,
) {
    let pots = world.config.pots_for(&profile.profile);
    let brief_due = world.config.settings.brief && told.due(BRIEF_KEY);
    // A threshold is a matter of a prompt, and of a session that can
    // remember what it was told.
    let prompt = scene.kind == EventKind::PromptSubmit && scene.session.is_some();
    let watched = own.filter(|_| prompt);
    let wanted = if brief_due {
        with_own(&pots, own)
    } else {
        watched.into_iter().collect()
    };
    let readings = readings(world, &wanted, PROMPT_MAX_AGE_SECS);
    if brief_due {
        let ranked = rank::rank(&pots, &readings, world.now);
        let text = brief(world, profile, own, &ranked, &readings);
        notes.once(told, BRIEF_KEY.to_string(), &text);
    }
    if let Some(own) = watched {
        let reading = readings.get(&own.id);
        for (key, line) in threshold_notices(world, profile, own, reading, told) {
            notes.once(told, key, &line);
        }
    }
}

/// `pots` and the session's own pot, which is not among them when the
/// session runs on a pot outside its profile.
pub(crate) fn with_own<'a>(pots: &[&'a Pot], own: Option<&'a Pot>) -> Vec<&'a Pot> {
    let missing = own.filter(|own| !pots.iter().any(|pot| pot.id == own.id));
    pots.iter().copied().chain(missing).collect()
}

/// The threshold notices a prompt owes its session: one for each window of
/// its own pot that has crossed a threshold the session was not told about,
/// as the key to remember and the line to say.
fn threshold_notices(
    world: &World,
    profile: &Resolved,
    own: &Pot,
    reading: Option<&Reading>,
    told: &Told,
) -> Vec<(String, String)> {
    let warn_at = &world.config.settings.warn_at;
    let windows = reading.into_iter().flat_map(|reading| &reading.windows);
    let due: Vec<(&Window, String)> = windows
        .filter_map(|window| {
            let threshold = crossed(window, warn_at, world.now)?;
            Some((window, threshold_key(own, window, threshold)))
        })
        .filter(|(_, key)| told.due(key))
        .collect();
    if due.is_empty() {
        return Vec::new();
    }
    // Naming the next best pot reads the stored readings of the profile's
    // other pots, so it is done only when there is something to say.
    let next = next_best(world, &profile.profile, own);
    due.into_iter()
        .map(|(window, key)| (key, threshold_line(world, own, window, &next)))
        .collect()
}

/// The highest `warn_at` threshold a window has reached at `now`, if any.
/// The highest one counts, so that a pot found at 96% is mentioned once and
/// not once per threshold on the way there.
fn crossed(window: &Window, warn_at: &[u8], now: Unix) -> Option<u8> {
    let used_percent = used(window, now) * 100.0;
    warn_at
        .iter()
        .copied()
        .filter(|threshold| used_percent >= f64::from(*threshold) - ROUNDING)
        .max()
}

/// The share of a window that is used at `now`, between 0.0 and 1.0. It is
/// derived from [`Window::left`], so that a window whose reset has passed
/// counts as untouched here as it does in the ranking.
fn used(window: &Window, now: Unix) -> f64 {
    1.0 - window.left(now)
}

/// The key under which a threshold notice is remembered. The reset time is
/// part of it, so that the same threshold is mentioned again in the next
/// window.
fn threshold_key(own: &Pot, window: &Window, threshold: u8) -> String {
    let reset = window
        .resets_at
        .map_or_else(|| NONE.to_string(), |reset| reset.to_string());
    let name = store::safe_name(&window.name);
    format!("warn/{}/{name}/{reset}/{threshold}", own.id)
}

/// `texts.threshold` for one window of the session's own pot.
fn threshold_line(world: &World, own: &Pot, window: &Window, next: &str) -> String {
    let percent = render::percent(used(window, world.now));
    // A window whose reset has passed counts as untouched and crosses no
    // threshold, so a reset that is known lies ahead.
    let reset = window
        .resets_at
        .map(|reset| reset.saturating_sub(world.now))
        .map_or_else(|| UNKNOWN_RESET.to_string(), time::human_duration);
    let values = [
        ("pot", own.id.as_str()),
        // The text puts its own percent sign behind the number.
        ("percent", percent.trim_end_matches('%')),
        ("window", &window.name),
        ("reset", &reset),
        ("next", next),
    ];
    said(&world.config.settings.texts.threshold, &values)
}

/// The next pot of `profile` for a session whose own pot runs low: the
/// first usable one of the others in ranked order ([`crate::rank::best`],
/// the rule `tokendealer next` and the status line go by), as
/// [`crate::render::pot_summary`] writes it, judged on stored readings alone.
/// It names the subscription to turn to, not where `run` would send a task.
fn next_best(world: &World, profile: &str, own: &Pot) -> String {
    let others: Vec<&Pot> = world
        .config
        .pots_for(profile)
        .into_iter()
        .filter(|pot| pot.id != own.id)
        .collect();
    let ranked = rank::rank(&others, &stored_readings(world, &others), world.now);
    rank::best(&ranked).map_or_else(
        || NONE.to_string(),
        |best| render::pot_summary(best, world.now),
    )
}
