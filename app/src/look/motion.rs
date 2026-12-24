//! The short move from an open message to the next or the previous one: the page comes in from the
//! side it was on in the list, so the eye can tell which it was. Opening one from the list is instant.

use std::time::{Duration, Instant};

use crate::tokens::time;

/// Steps that follow each other faster than this are a held key. Moves would only blur then.
const HELD: Duration = Duration::from_millis(70);

pub struct Motion {
    started: Instant,
    forward: bool,
    /// Part of a run of quick steps.
    instant: bool,
}

impl Motion {
    pub fn start(forward: bool, previous: Option<&Self>) -> Self {
        Self {
            started: Instant::now(),
            forward,
            instant: previous.is_some_and(|previous| previous.started.elapsed() < HELD),
        }
    }

    /// How much of the move is left, from 1 to 0, and less than 0 on the way back. Nothing once it
    /// is done.
    pub fn left(&self) -> Option<f32> {
        let gone = self.started.elapsed().as_secs_f32() * 1e3 / time::MOVE as f32;
        if self.instant || gone >= 1. {
            return None;
        }
        let left = (1. - gone).powi(3);
        Some(if self.forward { left } else { -left })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_key_moves_at_once() {
        let first = Motion::start(true, None);
        assert!(first.left().is_some_and(|left| left > 0.));
        assert_eq!(Motion::start(true, Some(&first)).left(), None);
        assert!(
            Motion::start(false, None)
                .left()
                .is_some_and(|left| left < 0.)
        );
    }
}
