//! What stands in for mail that is on its way: gray bars where the words will be, and the turning
//! spokes that macOS has for this. Both hold still for whoever asked macOS for less motion.

use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

use gpui_kit::*;

use crate::theme::{Colors, px};

/// Often enough for the eye, and much less work than every frame of the screen.
const BEAT: Duration = Duration::from_millis(50);
/// How long the bars take to fade and come back.
const BREATH: f32 = 1.6;
const SPOKES: u8 = 8;
/// Nobody should see any of it for mail that is here in a moment.
const PATIENCE: f32 = 0.15;
const COMING: f32 = 0.25;

/// Whether the next beat is on its way.
#[derive(Default)]
struct Beating(bool);

impl Global for Beating {}

fn seconds() -> f32 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f32()
}

/// Has the window drawn again soon. Only what is on the screen asks for this, so it ends by itself.
fn beat(window: &Window, cx: &mut App) {
    if cx.reduce_motion() || cx.default_global::<Beating>().0 {
        return;
    }
    cx.set_global(Beating(true));
    let window = window.window_handle();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(BEAT).await;
        cx.update(|cx| cx.set_global(Beating(false)));
        let _ = window.update(cx, |_, window, _| window.refresh());
    })
    .detach();
}

/// How much there is to see of something that began to load then.
pub fn shown_since(began: Instant, cx: &App) -> f32 {
    if cx.reduce_motion() {
        return 1.;
    }
    ((began.elapsed().as_secs_f32() - PATIENCE) / COMING).clamp(0., 1.)
}

/// A bar where words will be. `at` lets those further down follow those above.
pub fn bar(height: f32, at: usize, colors: &Colors, cx: &App) -> Div {
    let strength = match cx.reduce_motion() {
        true => 1.,
        false => breath(seconds() - at as f32 * 0.09),
    };
    div()
        .h(px(height))
        .rounded(px((height / 2.).min(6.)))
        .bg(colors.text.opacity(0.05 + 0.07 * strength))
        .child(canvas(|_, _, _| (), |_, (), window, cx| beat(window, cx)).size_0())
}

/// From 0 to 1 and back, without a corner anywhere.
fn breath(time: f32) -> f32 {
    0.5 - 0.5 * (time / BREATH * std::f32::consts::TAU).cos()
}

/// Which spoke is the strongest now.
fn first_spoke(time: f32) -> u8 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "less than the number of spokes"
    )]
    let spoke = (time.rem_euclid(1.) * f32::from(SPOKES)) as u8;
    spoke % SPOKES
}

/// The turning spokes.
pub fn spinner(side: f32, color: Hsla) -> impl IntoElement {
    let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, cx: &mut App| {
        let first = first_spoke(if cx.reduce_motion() { 0. } else { seconds() });
        let (middle, radius) = (bounds.center(), bounds.size.width / 2.);
        for spoke in 0..SPOKES {
            let angle = f32::from(spoke) / f32::from(SPOKES) * std::f32::consts::TAU;
            let (sin, cos) = angle.sin_cos();
            let place =
                |far: f32| point(middle.x + radius * far * sin, middle.y - radius * far * cos);
            let mut line = PathBuilder::stroke(radius * 0.22);
            line.move_to(place(0.46));
            line.line_to(place(0.96));
            // The ones it has just left fade behind it.
            let behind = (first + SPOKES - spoke) % SPOKES;
            let strength = 1. - f32::from(behind) / f32::from(SPOKES) * 0.85;
            if let Ok(line) = line.build() {
                window.paint_path(line, color.opacity(strength));
            }
        }
        beat(window, cx);
    };
    canvas(|_, _, _| (), paint).flex_none().size(px(side))
}

/// The same with a word beside it, in the middle of the place where something will be.
pub fn loading(word: &'static str, colors: &Colors) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .text_size(px(15.))
        .text_color(colors.muted)
        .child(spinner(16., colors.muted))
        .child(word)
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use gpui_kit::{
        Context, IntoElement, ParentElement as _, Render, TestAppContext, Window, black, div,
    };

    use super::{BEAT, SPOKES, breath, first_spoke, spinner};

    /// Counts how often it is drawn.
    struct Waiting {
        drawn: Rc<Cell<u32>>,
        waits: bool,
    }

    impl Render for Waiting {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.drawn.set(self.drawn.get() + 1);
            div().children(self.waits.then(|| spinner(16., black())))
        }
    }

    #[gpui_kit::test]
    fn it_moves_only_while_something_waits(cx: &mut TestAppContext) {
        let drawn = Rc::new(Cell::new(0));
        let count = drawn.clone();
        let (view, cx) = cx.add_window_view(|_, _| Waiting {
            drawn: count,
            waits: true,
        });
        let after = |cx: &mut gpui_kit::VisualTestContext| {
            let before = drawn.get();
            for _ in 0..10 {
                cx.executor().advance_clock(BEAT);
                cx.run_until_parked();
            }
            drawn.get() - before
        };
        assert!((9..=11).contains(&after(cx)));
        view.update(cx, |view, cx| {
            view.waits = false;
            cx.notify();
        });
        cx.run_until_parked();
        after(cx);
        assert_eq!(after(cx), 0);
    }

    #[test]
    fn the_spokes_go_around_and_the_bars_breathe() {
        let spokes: Vec<_> = (0..16)
            .map(|at| first_spoke(at as f32 / 8. + 0.01))
            .collect();
        assert_eq!(spokes[..8], [0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(spokes[..8], spokes[8..]);
        assert!((0..1000).all(|at| first_spoke(at as f32 * 0.37) < SPOKES));
        assert!((0..100).all(|at| (0. ..=1.).contains(&breath(at as f32 * 0.1 - 2.))));
    }
}
