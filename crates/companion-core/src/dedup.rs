//! Drops repeats of the same event. The game often writes one notification
//! several times (added, shown, faded, removed).

use crate::Event;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

/// The window the Go build uses.
pub const DEFAULT_COOLDOWN: Duration = Duration::from_secs(10);

/// Forgets old entries once this many are held.
const PRUNE_AT: usize = 1024;

pub struct Deduplicator {
    cooldown: Duration,
    seen: HashMap<u64, Instant>,
}

impl Deduplicator {
    pub fn new(cooldown: Duration) -> Self {
        Self { cooldown, seen: HashMap::new() }
    }

    /// True when an event of the same type and data was seen within the
    /// cooldown. Otherwise remembers this one and returns false.
    pub fn is_duplicate(&mut self, event: &Event) -> bool {
        self.is_duplicate_at(event, Instant::now())
    }

    fn is_duplicate_at(&mut self, event: &Event, now: Instant) -> bool {
        let key = fingerprint(event);
        if self.seen.get(&key).is_some_and(|&at| now.duration_since(at) < self.cooldown) {
            return true;
        }
        if self.seen.len() >= PRUNE_AT {
            let cooldown = self.cooldown;
            self.seen.retain(|_, &mut at| now.duration_since(at) < cooldown);
        }
        self.seen.insert(key, now);
        false
    }
}

/// Type and data, not source or time: the same notification read twice is
/// the same event.
fn fingerprint(event: &Event) -> u64 {
    let mut h = DefaultHasher::new();
    event.kind.hash(&mut h);
    // BTreeMap iterates in key order, so equal data hashes equally.
    event.data.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Source;

    fn armistice() -> Event {
        Event::new("armistice_entered", Source::Log, None)
    }

    #[test]
    fn repeat_inside_the_window_is_dropped() {
        let mut d = Deduplicator::new(DEFAULT_COOLDOWN);
        let t = Instant::now();
        assert!(!d.is_duplicate_at(&armistice(), t));
        assert!(d.is_duplicate_at(&armistice(), t + Duration::from_secs(9)));
    }

    #[test]
    fn repeat_after_the_window_is_kept() {
        let mut d = Deduplicator::new(DEFAULT_COOLDOWN);
        let t = Instant::now();
        d.is_duplicate_at(&armistice(), t);
        assert!(!d.is_duplicate_at(&armistice(), t + Duration::from_secs(11)));
    }

    #[test]
    fn different_data_is_a_different_event() {
        let mut d = Deduplicator::new(DEFAULT_COOLDOWN);
        let t = Instant::now();
        let to = |who: &str| Event::new("money_sent", Source::Log, None).with("recipient", who);
        assert!(!d.is_duplicate_at(&to("A"), t));
        assert!(!d.is_duplicate_at(&to("B"), t));
        assert!(d.is_duplicate_at(&to("A"), t));
    }

    #[test]
    fn old_entries_are_forgotten() {
        let mut d = Deduplicator::new(DEFAULT_COOLDOWN);
        let t = Instant::now();
        for i in 0..PRUNE_AT {
            d.is_duplicate_at(&armistice().with("n", i.to_string()), t);
        }
        d.is_duplicate_at(&armistice(), t + Duration::from_secs(60));
        assert_eq!(d.seen.len(), 1);
    }
}
