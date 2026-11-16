//! Tuning when to wake, from how wake-ups turned out. Arithmetic only: no model is
//! asked, so it costs nothing and can be explained in one sentence.

use axon_contracts::notify::Signal;
use axon_contracts::wake::Decision;

/// How one wake-up turned out, as weights for and against waking for the like of it.
/// None when it cannot be told (no reaction, or the run failed).
pub fn outcome(decision: &Decision, signal: Option<Signal>) -> Option<(f64, f64)> {
    match decision.outcome.as_deref() {
        // The model looked and found nothing worth telling.
        Some("quiet") => Some((0.0, 1.0)),
        Some("notified") => match signal? {
            Signal::Up | Signal::Acted => Some((1.0, 0.0)),
            Signal::Opened => Some((0.5, 0.0)),
            Signal::Down => Some((0.0, 1.0)),
            // "Don't disturb me for this kind of thing again."
            Signal::Muted => Some((0.0, 3.0)),
            // Swiping a notification away says nothing: it may have been read.
            Signal::Dismissed => None,
        },
        _ => None,
    }
}

pub struct Bounds {
    /// Judged wake-ups needed before anything moves.
    pub min_samples: u32,
    /// Furthest from `baseline` the threshold may go.
    pub max_shift: f64,
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Where the immediate threshold should be, given how many of the wake-ups it let
/// through were worth it. None: leave it.
///
/// Mostly wasted wake-ups raise it; when nearly all were worth it, and there are
/// enough of them to say so, it is lowered a little, since what stays below the
/// threshold is never seen and so never judged.
pub fn threshold(current: f64, baseline: f64, good: u32, bad: u32, bounds: &Bounds) -> Option<f64> {
    let n = good + bad;
    if n < bounds.min_samples.max(1) {
        return None;
    }
    let worth = good as f64 / n as f64;
    let moved = if worth < 0.4 {
        current + 0.05
    } else if worth < 0.6 {
        current + 0.03
    } else if worth >= 0.9 && n >= bounds.min_samples * 2 {
        current - 0.02
    } else {
        return None;
    };
    let next = round2(
        moved.clamp(baseline - bounds.max_shift, baseline + bounds.max_shift).clamp(0.05, 0.99),
    );
    ((next - current).abs() >= 0.005).then_some(next)
}

/// The address a sender is known by: what stands in `<…>`, else the whole text.
pub fn sender(from: &str) -> Option<String> {
    let inner = match (from.rfind('<'), from.rfind('>')) {
        (Some(a), Some(b)) if a < b => &from[a + 1..b],
        _ => from,
    };
    let s = inner.trim().to_lowercase();
    (!s.is_empty()).then_some(s)
}

/// What to add to P(now) for a sender, given the weight for and against waking for
/// them. None: too little to say. The result stays within ±0.3, and a sender needs a
/// clear record to get near either end.
pub fn prior(pos: f64, neg: f64) -> Option<f64> {
    let total = pos + neg;
    if total < 3.0 {
        return None;
    }
    Some(round2(0.3 * (pos - neg) / (total + 2.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: Bounds = Bounds { min_samples: 8, max_shift: 0.15 };

    #[test]
    fn wasted_wake_ups_raise_the_threshold_and_good_ones_lower_it_slowly() {
        assert_eq!(threshold(0.75, 0.75, 7, 0, &B), None, "too few to say");
        assert_eq!(threshold(0.75, 0.75, 2, 6, &B), Some(0.80));
        assert_eq!(threshold(0.75, 0.75, 4, 4, &B), Some(0.78));
        assert_eq!(threshold(0.75, 0.75, 6, 2, &B), None, "good enough: leave it");
        assert_eq!(threshold(0.75, 0.75, 8, 0, &B), None, "all good, but not yet enough to lower");
        assert_eq!(threshold(0.75, 0.75, 15, 1, &B), Some(0.73));
    }

    #[test]
    fn a_threshold_never_drifts_far_from_where_tuning_began() {
        assert_eq!(threshold(0.88, 0.75, 0, 9, &B), Some(0.90));
        assert_eq!(threshold(0.90, 0.75, 0, 9, &B), None, "at the bound");
        assert_eq!(threshold(0.61, 0.75, 20, 0, &B), Some(0.60));
        assert_eq!(threshold(0.98, 0.95, 0, 9, &B), Some(0.99));
    }

    #[test]
    fn a_sender_needs_a_record_before_it_counts() {
        assert_eq!(prior(1.0, 1.0), None);
        assert_eq!(prior(0.0, 3.0), Some(-0.18));
        assert_eq!(prior(5.0, 0.0), Some(0.21));
        assert_eq!(prior(3.0, 3.0), Some(0.0));
        assert!(prior(0.0, 1000.0).unwrap() >= -0.3);
    }

    #[test]
    fn senders_are_known_by_their_address() {
        assert_eq!(sender("Mei Tanaka <Mei@Example.org>").as_deref(), Some("mei@example.org"));
        assert_eq!(sender(" news@shop.test ").as_deref(), Some("news@shop.test"));
        assert_eq!(sender("  "), None);
    }
}
