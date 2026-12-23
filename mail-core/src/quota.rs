//! Keeps count of what Gmail was asked. Gmail allows 6,000 units in a minute for one user, whatever
//! asks for them. Downloads that can wait leave some of that free, so that new mail and what the
//! user does never have to.

use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::Hold as _;

/// For what nobody is waiting for: the text of mail that was not opened, and whole conversations.
pub const BACKGROUND: u32 = 4_800;
/// For the next part of a list. The user waits for it, but new mail and changes still go first.
pub const LISTS: u32 = 5_500;

pub struct Meter {
    minute: Duration,
    spent: Mutex<VecDeque<(Instant, u32)>>,
}

impl Meter {
    /// Tests have shorter minutes.
    pub fn new(minute: Duration) -> Self {
        Self {
            minute,
            spent: Mutex::default(),
        }
    }

    pub fn note(&self, units: u32) {
        self.spent.hold().push_back((Instant::now(), units));
    }

    /// How long until `units` more stay below `limit`. Nothing if they do now.
    fn wait_for(&self, units: u32, limit: u32) -> Option<Duration> {
        let mut spent = self.spent.hold();
        while spent
            .front()
            .is_some_and(|(at, _)| at.elapsed() >= self.minute)
        {
            spent.pop_front();
        }
        let mut used: u32 = spent.iter().map(|(_, units)| units).sum();
        for (at, freed) in &*spent {
            if used + units <= limit {
                return None;
            }
            used -= freed;
            if used + units <= limit {
                return Some(self.minute.saturating_sub(at.elapsed()));
            }
        }
        None
    }

    /// Waits until there is room for a request of this size, but no longer than `most`.
    pub fn make_room(&self, units: u32, limit: u32, most: Duration) {
        let start = Instant::now();
        while let Some(wait) = self.wait_for(units, limit) {
            let left = most.saturating_sub(start.elapsed());
            if left.is_zero() {
                return;
            }
            // Others may have asked for something by then, so look again.
            std::thread::sleep(wait.min(left).max(Duration::from_millis(1)));
        }
    }

    pub fn minute(&self) -> Duration {
        self.minute
    }
}

/// What a request costs, by Google's list.
pub fn cost(path: &str, query: &str) -> u32 {
    let summary = query.contains("format=metadata");
    let mut parts = path.trim_start_matches('/').split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("drafts"), Some("send"), _) => 100,
        (Some("drafts"), Some(_), None) => 60,
        (Some("messages"), None, _) => 5,
        (Some("messages"), Some("batchModify"), _) => 50,
        (Some("messages"), Some(_), None) if summary => 20,
        (Some("messages"), Some(_), None) => 60,
        (Some("threads"), Some(_), None) if summary => 40,
        (Some("threads"), Some(_), None) => 120,
        (_, _, Some("trash" | "untrash")) => 20,
        (_, _, Some("modify")) => 10,
        (_, _, Some("attachments")) => 20,
        _ => 5,
    }
}

/// What this many requests of the same kind cost.
pub fn units(each: u32, count: usize) -> u32 {
    u32::try_from(count).map_or(u32::MAX, |count| count.saturating_mul(each))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_room_for_what_matters_more() {
        let minute = Duration::from_millis(80);
        let meter = Meter::new(minute);
        let took = |units, limit| {
            let start = Instant::now();
            meter.make_room(units, limit, Duration::from_secs(5));
            start.elapsed()
        };
        assert!(took(1500, BACKGROUND) < minute);
        meter.note(4_500);
        // Still possible for a list, but not for what can wait.
        assert!(took(505, LISTS) < Duration::from_millis(40));
        assert!(took(505, BACKGROUND) >= Duration::from_millis(30));
        // More than there ever is room for must not wait forever.
        assert!(took(9_000, LISTS) < Duration::from_secs(1));
        meter.note(6_000);
        let start = Instant::now();
        meter.make_room(1, LISTS, Duration::from_millis(5));
        assert!(start.elapsed() < Duration::from_millis(60));
    }

    #[test]
    fn costs() {
        assert_eq!(cost("/messages", "maxResults=500"), 5);
        assert_eq!(cost("messages/a", "format=metadata&fields=id"), 20);
        assert_eq!(cost("messages/a", "format=full"), 60);
        assert_eq!(cost("threads/a", "format=metadata"), 40);
        assert_eq!(cost("/threads/a/modify", ""), 10);
        assert_eq!(cost("/threads/a/trash", ""), 20);
        assert_eq!(cost("/messages/batchModify", ""), 50);
        assert_eq!(cost("/messages/a/attachments/b", ""), 20);
        assert_eq!(cost("/history", ""), 5);
    }
}
