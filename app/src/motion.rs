//! The short move when another message takes the line. The new one grows into it from the side it
//! came from, and the old one shrinks back into its row, so the eye can follow both.

use std::time::{Duration, Instant};

use crate::tokens::{TextStyle, time};

/// Steps that follow each other faster than this are a held key. Moves would only blur then.
const HELD: Duration = Duration::from_millis(70);

#[derive(Clone, Copy, PartialEq)]
pub enum Rows {
    Both,
    Above,
    Below,
}

pub struct Motion {
    started: Instant,
    forward: bool,
    rows: Rows,
    /// Part of a run of quick steps.
    instant: bool,
}

/// How far a move still has to go, from 1 down to 0.
#[derive(Clone, Copy, Default)]
pub struct Travel {
    pub left: f32,
    forward: bool,
    above: bool,
    below: bool,
}

impl Motion {
    pub fn start(forward: bool, rows: Rows, previous: Option<&Self>) -> Self {
        Self {
            started: Instant::now(),
            forward,
            rows,
            instant: previous.is_some_and(|previous| previous.started.elapsed() < HELD),
        }
    }

    pub fn travel(&self) -> Travel {
        let gone = self.started.elapsed().as_secs_f32() * 1e3 / time::MOVE as f32;
        if self.instant || gone >= 1. {
            return Travel::default();
        }
        Travel {
            left: (1. - gone).powi(3),
            forward: self.forward,
            above: self.rows != Rows::Below,
            below: self.rows != Rows::Above,
        }
    }
}

/// The list parting to show a message, or joining again.
pub struct Opening {
    started: Instant,
    open: bool,
    from: f32,
}

impl Opening {
    /// `from` is how far open it is now, which is in between when the last one was cut short.
    pub fn start(open: bool, from: f32) -> Self {
        Self {
            started: Instant::now(),
            open,
            from,
        }
    }

    /// How far open it is, from 0 to 1. Nothing once it is done.
    pub fn part(&self) -> Option<f32> {
        let (length, to) = if self.open {
            (time::OPEN, 1.)
        } else {
            (time::CLOSE, 0.)
        };
        let gone = self.started.elapsed().as_secs_f32() * 1e3 / length as f32;
        (gone < 1.).then(|| to + (self.from - to) * (1. - gone).powi(3))
    }
}

impl Travel {
    /// Where something on the line is now, for a full move of `distance`.
    pub fn offset(self, distance: f32) -> f32 {
        let offset = self.left * distance;
        if self.forward { offset } else { -offset }
    }

    /// The same for the rows on one side of the line.
    pub fn row_offset(self, above: bool, distance: f32) -> f32 {
        if if above { self.above } else { self.below } {
            self.offset(distance)
        } else {
            0.
        }
    }

    /// How much of the line the row next to it still has, if it just came from there.
    pub fn leaving(self, above: bool) -> f32 {
        let came_from_line = if above {
            self.above && self.forward
        } else {
            self.below && !self.forward
        };
        if came_from_line { self.left } else { 0. }
    }

    /// Half-pixel steps, so that the glyph cache holds a handful of sizes and not hundreds.
    pub fn text_size(from: f32, to: f32, part: f32) -> f32 {
        ((from + (to - from) * part) * 2.).round() / 2.
    }

    /// The style of the subject on the line, which starts at the size it has in a row.
    pub fn growing(self, style: TextStyle, from: TextStyle) -> TextStyle {
        TextStyle {
            size: Self::text_size(style.size, from.size, self.left),
            ..style
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_key_moves_at_once() {
        let first = Motion::start(true, Rows::Both, None);
        assert!(first.travel().left > 0.);
        let second = Motion::start(true, Rows::Both, Some(&first));
        assert_eq!(second.travel().left, 0.);
    }

    #[test]
    fn only_the_row_that_left_the_line_shrinks() {
        let next = Motion::start(true, Rows::Both, None).travel();
        assert!(next.leaving(true) > 0. && next.leaving(false) == 0.);
        assert!(next.row_offset(true, 40.) > 0. && next.row_offset(false, 40.) > 0.);
        // Done: the message is gone, and the rows above stay where they are.
        let done = Motion::start(true, Rows::Below, None).travel();
        assert!(done.leaving(true) == 0. && done.row_offset(true, 40.) == 0.);
        assert!(done.row_offset(false, 40.) > 0.);
    }
}
