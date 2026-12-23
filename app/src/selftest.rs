//! Checks for step 1, enabled with `MAIL_SELFTEST`:
//! - `timing` switches messages at key-repeat speed, then resizes the window every frame,
//!   and prints frame and load timings;
//! - `blocking` opens the hostile fixture and prints what the page managed to do. Run it with
//!   `MAIL_PROBE_ORIGIN` pointing at a logging server to see what got out.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::*;

use crate::{Mail, email_view, fixtures};

type Frames = Rc<RefCell<Option<Vec<Instant>>>>;

fn record_frames(frames: Frames, window: &mut Window) {
    window.on_next_frame(move |window, _| {
        let recording = match frames.borrow_mut().as_mut() {
            Some(times) => {
                times.push(Instant::now());
                true
            }
            None => false,
        };
        if recording {
            window.refresh();
            record_frames(frames, window);
        }
    });
}

fn report(name: &str, mut samples: Vec<Duration>) {
    if samples.is_empty() {
        println!("{name}: no samples");
        return;
    }
    samples.sort();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a part of the length"
    )]
    let ms = |q: f64| samples[((samples.len() - 1) as f64 * q) as usize].as_secs_f64() * 1e3;
    println!(
        "{name}: n={} p50={:.1}ms p95={:.1}ms p99={:.1}ms max={:.1}ms over25ms={}",
        samples.len(),
        ms(0.5),
        ms(0.95),
        ms(0.99),
        ms(1.0),
        samples.iter().filter(|d| d.as_millis() >= 25).count(),
    );
}

fn intervals(frames: &Frames) -> Vec<Duration> {
    let times = frames.borrow_mut().take().unwrap_or_default();
    times.windows(2).map(|pair| pair[1] - pair[0]).collect()
}

pub fn start_if_requested(window: AnyWindowHandle, mail: Entity<Mail>, cx: &mut App) {
    match std::env::var("MAIL_SELFTEST").as_deref() {
        Ok("timing") => timing(window, mail, cx),
        Ok("blocking") => blocking(mail, cx),
        _ => {}
    }
}

impl Mail {
    /// Opens the first message made from a fixture, whichever split it is in.
    fn open_fixture(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(ix) = (0..self.messages.len()).find(|&ix| fixtures::name(ix) == name) else {
            return;
        };
        self.show_split(self.messages[ix].split, cx);
        let row = self
            .visible
            .iter()
            .position(|&message| message == ix)
            .unwrap_or(0);
        self.select(row, cx);
        self.open_message(cx);
    }
}

/// The message is the page itself, or in a frame of it.
const PAGE_STATE: &str = "(() => { \
    const frame = document.querySelector('iframe[title=Message]'); \
    const page = frame ? frame.contentDocument : document; \
    const get = (name) => Object.getOwnPropertyDescriptor(Document.prototype, name).get.call(page); \
    return JSON.stringify({url: page.location.href, \
        frame: frame && [frame.clientHeight, get('documentElement').scrollHeight], \
        status: page.getElementById('status')?.textContent, \
        images: [...get('images')].filter(i => i.src).map(i => [i.src.slice(0, 40), i.naturalWidth])}) })()";

/// Clicks and submits all there is, as a script in the page would. None of it is a person, so
/// nothing may open.
const PRESS_ALL: &str = "(() => { \
    const frame = document.querySelector('iframe[title=Message]'); \
    const page = frame ? frame.contentDocument : document; \
    const all = [...Document.prototype.querySelectorAll.call(page, 'WHAT')]; \
    const press = (it, after) => setTimeout(() => it.WAY(), after); \
    all.forEach((it, ix) => press(it, ix * 40)); \
    return all.length })()";

fn blocking(mail: Entity<Mail>, cx: &mut App) {
    cx.spawn(async move |cx| {
        let timers = cx.background_executor().clone();
        // Evaluated by the app, which works even though the page's own scripts are off.
        let run = |cx: &mut AsyncApp, step: &'static str, js: &str| {
            mail.update(cx, |mail, cx| {
                let result =
                    mail.webview
                        .read(cx)
                        .raw()
                        .evaluate_script_with_callback(js, move |out| {
                            println!("{step}: {out}");
                        });
                if let Err(error) = result {
                    println!("{step}: failed: {error}");
                }
            });
        };
        timers.timer(Duration::from_secs(1)).await;
        // Framed in a conversation and on its own, first without images from the web.
        for (alone, images) in [(false, false), (true, false), (false, true), (true, true)] {
            println!("alone: {alone}, images: {images}");
            mail.update(cx, |mail, cx| {
                mail.open_fixture("hostile", cx);
                if alone && let Some(ix) = mail.current() {
                    let page = email_view::Page::Message {
                        key: mail.messages[ix].key.to_string(),
                        images,
                    };
                    mail.show_in_webview(&page, cx);
                }
            });
            timers.timer(Duration::from_millis(700)).await;
            run(cx, "after load", PAGE_STATE);
            if images && !alone {
                mail.update(cx, Mail::show_images);
            }
            // The fixture's meta refresh fires after one second.
            timers.timer(Duration::from_millis(1500)).await;
            run(cx, "after meta refresh", PAGE_STATE);
            run(
                cx,
                "click links",
                &PRESS_ALL.replace("WHAT", "a").replace("WAY", "click"),
            );
            timers.timer(Duration::from_millis(1500)).await;
            run(
                cx,
                "submit form",
                &PRESS_ALL
                    .replace("WHAT", "form[action]")
                    .replace("WAY", "submit"),
            );
            timers.timer(Duration::from_millis(700)).await;
            run(cx, "at the end", PAGE_STATE);
        }
        timers.timer(Duration::from_millis(500)).await;
        println!("selftest done");
        cx.update(|cx| cx.quit());
    })
    .detach();
}

fn timing(window: AnyWindowHandle, mail: Entity<Mail>, cx: &mut App) {
    cx.spawn(async move |cx| {
        let timers = cx.background_executor().clone();
        let pause = |ms| timers.timer(Duration::from_millis(ms));
        let begin = |cx: &mut AsyncApp| {
            let frames: Frames = Rc::new(RefCell::new(Some(Vec::new())));
            let handle = frames.clone();
            let _ = window.update(cx, |_, window, _| {
                // GPUI caps inactive windows at 30 frames a second, so an
                // inactive run says nothing about speed.
                println!("window active: {}", window.is_window_active());
                record_frames(handle, window);
                window.refresh();
            });
            frames
        };
        let take_loads = |cx: &mut AsyncApp| {
            mail.update(cx, |mail, _| {
                std::mem::take(&mut mail.loads.borrow_mut().finished)
            })
        };
        let _ = window.update(cx, |_, window, cx| {
            cx.activate(true);
            window.activate_window();
        });
        pause(2000).await;
        mail.update(cx, Mail::open_message);
        pause(300).await;
        take_loads(cx);

        let frames = begin(cx);
        pause(2000).await;
        report("idle frame interval", intervals(&frames));

        for (name, gap, count) in [
            ("switch every 33ms", 33, 300),
            ("switch every 250ms", 250, 40),
        ] {
            let frames = begin(cx);
            for _ in 0..count {
                mail.update(cx, |mail, cx| mail.move_to(mail.selected + 1, cx));
                pause(gap).await;
            }
            pause(300).await;
            report(&format!("{name}: frame interval"), intervals(&frames));
            let loads = take_loads(cx);
            println!(
                "{name}: {} of {count} loads finished before being replaced",
                loads.len()
            );
            report(&format!("{name}: select to load finished"), loads);
        }

        // The newsletter reflows the most, so use that one.
        mail.update(cx, |mail, cx| mail.open_fixture("newsletter", cx));
        pause(500).await;
        let frames = begin(cx);
        for _ in 0..12 {
            mail.update(cx, Mail::close_message);
            pause(250).await;
            mail.update(cx, Mail::open_message);
            pause(250).await;
        }
        report("close and open: frame interval", intervals(&frames));

        let frames = begin(cx);
        for step in 0..300 {
            let wave = ((step as f32) / 25.).sin();
            let _ = window.update(cx, |_, window, _| {
                window.resize(size(px(1000. + 260. * wave), px(700. + 100. * wave)));
            });
            pause(16).await;
        }
        report("resize: frame interval", intervals(&frames));
        println!("selftest done");
    })
    .detach();
}
