//! The files attached to the open conversation: looking at one, opening it in another app, and
//! saving it. Nothing is downloaded before somebody asks for it.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail_core::files::{self, Opened, Risk};

use crate::{
    Mail,
    command::{Command, Kind},
    lens::{bold, mark_current},
    links::logs_opens,
    mac,
    mailbox::{Attached, describe_size},
    theme::{Glyph, Layout, Look, Typeset as _, glyph, px},
    tokens::{size, text, time},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    /// Quick Look, which shows a file without starting its app.
    Look,
    Open,
    /// To the Downloads folder.
    Save,
    /// To a folder that the user chooses.
    SaveIn,
}

pub struct Files {
    list: Vec<Attached>,
    opened: Arc<Opened>,
    /// What waits for a yes, because the file can do harm.
    asked: Option<(usize, Act)>,
    /// What is being downloaded.
    getting: Option<(usize, Act)>,
    /// What happened last, for a while.
    says: Option<SharedString>,
    says_until: Task<()>,
}

pub const KEYS: &[(&str, &str)] = &[
    ("Enter", "Look"),
    ("⌘ Enter", "Open"),
    ("⌘S", "Save"),
    ("Esc", "Close"),
];

impl Files {
    pub fn new(opened: Opened) -> Self {
        Self {
            list: vec![],
            opened: Arc::new(opened),
            asked: None,
            getting: None,
            says: None,
            says_until: Task::ready(()),
        }
    }

    pub fn set(&mut self, list: Vec<Attached>) {
        let places = |list: &[Attached]| -> Vec<_> {
            let place = |it: &Attached| (it.message.clone(), it.file.part.clone());
            list.iter().map(place).collect()
        };
        // A yes must be about the file that the question was about.
        if places(&self.list) != places(&list) {
            self.asked = None;
            self.getting = None;
        }
        self.list = list;
    }

    pub fn list(&self) -> &[Attached] {
        &self.list
    }

    pub fn is_asking(&self) -> bool {
        self.asked.is_some()
    }

    /// Shows something that Lens made in the app for it, such as a date in Calendar.
    pub fn open_made(&self, name: &str, bytes: &[u8], cx: &App) -> std::io::Result<()> {
        let path = self.opened.put(name, bytes)?;
        show(&path, Act::Open, cx);
        Ok(())
    }

    /// For when the list of files closes.
    pub fn stop_asking(&mut self) {
        self.asked = None;
    }

    pub fn says(&self) -> Option<&SharedString> {
        self.says.as_ref()
    }

    /// When another conversation is open. What is being saved still gets there.
    pub fn forget(&mut self) {
        self.list.clear();
        self.asked = None;
        self.getting = None;
        self.says = None;
    }

    pub fn sign_out(&mut self) {
        self.forget();
        self.opened.clear();
    }
}

/// Why this needs a yes first, if it does.
fn warning(name: &str, act: Act) -> Option<&'static str> {
    match (files::risk(name), act) {
        (_, Act::Save | Act::SaveIn) | (Risk::None, _) => None,
        // Quick Look runs nothing, but it may load what a page asks for.
        (Risk::Program | Risk::Unknown, Act::Look) => None,
        (Risk::Program, Act::Open) => {
            Some("This can run or install software, or change settings on your Mac.")
        }
        (Risk::Page, _) => {
            Some("Pages can load more from the web, which tells the sender that you opened it.")
        }
        (Risk::Unknown, Act::Open) => {
            Some("Lens does not know this kind of file, so it cannot tell what will happen.")
        }
    }
}

/// A word for the list, for files that are not only something to look at.
fn kind(name: &str) -> &'static str {
    match files::risk(name) {
        Risk::None => "",
        Risk::Program => "Can run software",
        Risk::Page => "Web page",
        Risk::Unknown => "Unknown kind",
    }
}

/// In a test nothing may end up among the user's own files.
fn downloads() -> Option<PathBuf> {
    if !logs_opens() {
        return Some(std::env::home_dir()?.join("Downloads"));
    }
    let folder = std::env::var_os("MAIL_SAVE_FOLDER").map(PathBuf::from);
    let folder = folder.unwrap_or_else(|| std::env::temp_dir().join("lens-saved"));
    std::fs::create_dir_all(&folder).ok()?;
    Some(folder)
}

impl Mail {
    /// Looks at a file from outside the list, which opens for everything else.
    fn look_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.open_overlay(Kind::Files, window, cx);
        self.highlight(ix, cx);
        self.act_on_file(ix, Act::Look, window, cx);
    }

    /// Does this to the file that is highlighted in the list.
    pub fn act_on_highlighted(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.highlighted_file(cx) {
            self.act_on_file(ix, act, window, cx);
        }
    }

    pub fn act_on_file(
        &mut self,
        ix: usize,
        act: Act,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(attached) = self.files.list.get(ix) else {
            return;
        };
        if warning(&attached.file.name, act).is_some() {
            self.files.asked = Some((ix, act));
            // The answer is a key, not something to type.
            self.focus.focus(window, cx);
            cx.notify();
            return;
        }
        self.do_with_file(ix, act, cx);
    }

    fn do_with_file(&mut self, ix: usize, act: Act, cx: &mut Context<Self>) {
        match act {
            Act::Look | Act::Open => self.get_file(ix, act, None, cx),
            Act::Save => match downloads() {
                Some(folder) => self.get_file(ix, act, Some(folder), cx),
                None => self.tell("There is no Downloads folder", cx),
            },
            Act::SaveIn if logs_opens() => self.do_with_file(ix, Act::Save, cx),
            Act::SaveIn => {
                let chosen = cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some("Save here".into()),
                });
                let loaded = self.loaded.clone();
                cx.spawn(async move |mail, cx| {
                    let chosen = chosen.await.ok()?.ok()??.pop()?;
                    mail.update(cx, |mail, cx| {
                        if mail.loaded == loaded {
                            mail.get_file(ix, act, Some(chosen), cx);
                        }
                    })
                    .ok()
                })
                .detach();
            }
        }
    }

    /// Takes every key while a question is open. Only Y is a yes: Enter is too easily pressed twice.
    pub fn answer(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let with = event.keystroke.modifiers;
        if with.control || with.alt || with.platform || with.function {
            return;
        }
        cx.stop_propagation();
        match event.keystroke.key.as_str() {
            "y" if !event.is_held => self.answer_with(true, window, cx),
            "n" | "escape" => self.answer_with(false, window, cx),
            _ => {}
        }
    }

    fn answer_with(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let asked = self.files.asked.take();
        self.focus_overlay(window, cx);
        if let Some((ix, act)) = asked.filter(|_| yes) {
            self.do_with_file(ix, act, cx);
        }
        cx.notify();
    }

    /// Downloads a file and saves it in this folder, or shows it.
    fn get_file(&mut self, ix: usize, act: Act, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(attached) = self.files.list.get(ix) else {
            return;
        };
        if self.files.getting == Some((ix, act)) {
            return;
        }
        let name = attached.file.name.clone();
        let (send, answer) = async_channel::bounded(1);
        let opened = self.files.opened.clone();
        let got = {
            let name = name.clone();
            move |bytes: mail_core::Result<Arc<Vec<u8>>>| {
                let put = |bytes: &[u8]| match &folder {
                    Some(folder) => files::save(folder, &name, bytes),
                    None => opened.put(&name, bytes),
                };
                let result = match bytes {
                    Ok(bytes) => put(&bytes).map_err(|error| error.to_string()),
                    Err(mail_core::Error::SignedOut) => Err("Sign in again first".into()),
                    Err(error) => Err(error.to_string()),
                };
                let _ = send.try_send(result);
            }
        };
        self.mailbox.get_file(attached, Box::new(got));
        self.files.getting = Some((ix, act));
        self.files.says = Some(format!("Getting {name}").into());
        self.files.says_until = Task::ready(());
        let loaded = self.loaded.clone();
        cx.spawn(async move |mail, cx| {
            let result = answer.recv().await;
            let result = result.unwrap_or_else(|_| Err("Lens was interrupted".into()));
            let _ = mail.update(cx, |mail, cx| {
                let is_here = mail.loaded == loaded;
                if is_here {
                    mail.files.getting = None;
                }
                match result {
                    Ok(path) if matches!(act, Act::Save | Act::SaveIn) => {
                        mail.tell(saved(&path), cx);
                    }
                    // Nobody expects a window about a message that they already left.
                    Ok(path) if !is_here => {
                        let _ = std::fs::remove_file(path);
                    }
                    Ok(path) => {
                        mail.files.says = None;
                        show(&path, act, cx);
                        cx.notify();
                    }
                    Err(error) => mail.tell(format!("{error}: {name}"), cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// In the bottom row, or in the list of files while that is open.
    pub fn tell(&mut self, what: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.files.says = Some(what.into());
        self.files.says_until = cx.spawn(async move |mail, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(time::SLIP_VISIBLE))
                .await;
            let _ = mail.update(cx, |mail, cx| {
                mail.files.says = None;
                cx.notify();
            });
        });
        cx.notify();
    }

    /// The files above the message, as far as there is room.
    pub fn render_files_bar(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let Look { colors, layout } = look;
        let most = match layout {
            Layout::Wide | Layout::Medium => 3,
            Layout::Narrow => 1,
        };
        let files = self.files.list.iter().enumerate().take(most);
        let more = self.files.list.len().saturating_sub(most);
        div()
            .flex_none()
            .h(px(44.))
            .px(px(24.))
            .flex()
            .items_center()
            .gap(px(if layout == Layout::Narrow { 12. } else { 20. }))
            .bg(colors.raised)
            .border_b_1()
            .border_color(colors.line)
            .set(text::META)
            .child(glyph(Glyph::Clip, size::ICON_SMALL, colors.muted))
            .children(files.map(|(ix, attached)| {
                div()
                    .id(("file", ix))
                    .flex()
                    .min_w_0()
                    .max_w(px(280.))
                    .gap(px(8.))
                    .py(px(8.))
                    .cursor_pointer()
                    .hover(move |style| style.text_color(colors.accent))
                    .child(bold(attached.file.name.clone()).min_w_0().truncate())
                    .child(
                        div()
                            .flex_none()
                            .text_color(colors.muted)
                            .child(describe_size(attached.file.bytes)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.look_at(ix, window, cx)))
            }))
            .when(more > 0, |this| {
                this.child(
                    div()
                        .flex_none()
                        .text_color(colors.muted)
                        .child(format!("+{more}")),
                )
            })
            .child(div().flex_1())
            .child(self.render_hint("files", ("D", "Files", Command::Files), look, cx))
    }

    /// The list of files, in place of the list.
    pub fn render_files(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let overlay = self.overlay.as_ref()?;
        let Look { colors, layout } = look;
        let narrow = layout == Layout::Narrow;
        let shown = self.shown_files(cx);
        let count = self.files.list.len();
        let note: SharedString = match &self.files.says {
            Some(says) => says.clone(),
            None if count == 1 => "1 file".into(),
            None => format!("{count} files").into(),
        };
        let filter = div()
            .flex_none()
            .h(px(size::ROW_H))
            .mr(layout.margin())
            .ml(px(if narrow { 24. } else { 20. }))
            .flex()
            .items_center()
            .gap(px(12.))
            .border_b_1()
            .border_color(colors.border)
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&overlay.input)
                        .appearance(false)
                        .h(px(24.))
                        .p_0()
                        .set(text::ROW),
                ),
            )
            .child(
                div()
                    .min_w_0()
                    .max_w(relative(0.7))
                    .truncate()
                    .set(text::META)
                    .text_color(colors.muted)
                    .child(note),
            );
        let highlighted = self.highlighted_file(cx);
        let rows = shown
            .iter()
            .map(|&ix| self.render_file(ix, highlighted == Some(ix), look, cx));
        let rows: Vec<_> = rows.collect();
        let list = div()
            .id("choices")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&overlay.scroll)
            .children(rows)
            .when(shown.is_empty(), |this| {
                this.child(
                    div()
                        .py(px(10.))
                        .pl(px(20.))
                        .text_color(colors.muted)
                        .child("Nothing matches"),
                )
            });
        let content = match self.files.asked {
            Some((ix, act)) => self.render_question(ix, act, look, cx),
            None => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(filter)
                .child(list),
        };
        let about = div()
            .flex_none()
            .w(px(164.))
            .pl(px(24.))
            .pr(px(12.))
            .pt(px(10.))
            .child(bold("Attached files").text_color(colors.accent))
            .when(!self.files.is_asking(), |this| {
                this.children(
                    [
                        ("Enter", "looks at it"),
                        ("⌘ Enter", "opens it"),
                        ("⌘S", "saves it in Downloads"),
                        ("⇧⌘S", "asks where"),
                    ]
                    .map(|(key, does)| {
                        div()
                            .mt(px(4.))
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(colors.muted)
                            .child(bold(key).text_color(colors.text))
                            .child(does)
                    }),
                )
            });
        Some(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .when(!narrow, |this| this.child(about))
                .child(content)
                .into_any_element(),
        )
    }

    fn render_file(
        &self,
        ix: usize,
        highlighted: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Look { colors, layout } = look;
        let narrow = layout == Layout::Narrow;
        let Attached { sender, file, .. } = &self.files.list[ix];
        let small = |content: SharedString| {
            div()
                .flex_none()
                .set(text::META)
                .text_color(colors.muted)
                .child(content)
        };
        let button = |name: &'static str, act: Act| {
            div()
                .id((name, ix))
                .flex_none()
                .px(px(8.))
                .py(px(8.))
                .mx(px(-8.))
                .cursor_pointer()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.accent)
                .hover(move |style| style.text_color(colors.text))
                .child(name)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.act_on_file(ix, act, window, cx);
                }))
        };
        let kind = kind(&file.name);
        let about = div()
            .flex()
            .min_w_0()
            .overflow_hidden()
            .gap(px(12.))
            .child(small(describe_size(file.bytes).into()))
            .when(!kind.is_empty(), |this| {
                this.child(small(kind.into()).text_color(colors.text))
            })
            .when(self.in_conversation() && !narrow, |this| {
                this.child(small(format!("from {sender}").into()))
            });
        div()
            .id(("choice", ix))
            .flex_none()
            .h(px(if narrow {
                size::ROW_H_NARROW
            } else {
                size::ROW_H
            }))
            .pl(px(if narrow { 24. } else { 20. }))
            .pr(layout.margin())
            .flex()
            .items_center()
            .gap(px(16.))
            .relative()
            .hover(move |style| style.bg(colors.hover))
            .when(highlighted, |this| {
                this.bg(colors.raised).child(mark_current(&colors))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .when(narrow, Styled::flex_col)
                    .when(!narrow, |this| this.items_center().gap(px(16.)))
                    .child(div().min_w_0().truncate().child(file.name.clone()))
                    .child(about),
            )
            .child(button("Look", Act::Look))
            .child(button("Open", Act::Open))
            .child(button("Save", Act::Save))
            .on_click(
                cx.listener(move |this, _, window, cx| this.act_on_file(ix, Act::Look, window, cx)),
            )
    }

    /// Asks before something happens that cannot be taken back.
    fn render_question(&self, ix: usize, act: Act, look: Look, cx: &mut Context<Self>) -> Div {
        let Look { colors, layout } = look;
        let Attached { sender, file, .. } = &self.files.list[ix];
        let button = |id: &'static str, key: &'static str, name: &'static str, yes: bool| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .h(px(size::BUTTON_H_TITLE_BAR))
                .px(px(14.))
                .rounded(px(size::RADIUS_BUTTON))
                .border_1()
                .border_color(if yes { colors.border } else { colors.accent })
                .cursor_pointer()
                .hover(move |style| style.bg(colors.hover))
                .child(bold(key).text_color(colors.accent))
                .child(name)
                .on_click(cx.listener(move |this, _, window, cx| this.answer_with(yes, window, cx)))
        };
        div()
            .flex_1()
            .min_w_0()
            .px(px(24.))
            .pr(layout.margin())
            .pt(px(10.))
            .child(
                div()
                    .set(text::SENDER)
                    .max_w(px(size::MESSAGE_MAX_W))
                    .child(format!("Open {}?", file.name)),
            )
            .child(
                div()
                    .mt(px(6.))
                    .max_w(px(size::MESSAGE_MAX_W))
                    .text_color(colors.text_soft)
                    .child(warning(&file.name, act).unwrap_or_default())
                    .child(format!(
                        "Open it only if you expected it from {sender}. Anyone can put any name on a message."
                    )),
            )
            .child(
                div()
                    .mt(px(16.))
                    .flex()
                    .flex_wrap()
                    .gap(px(12.))
                    .child(button("no", "Esc", "Don't open", false))
                    .child(button("yes", "Y", "Open anyway", true)),
            )
    }
}

fn saved(path: &Path) -> String {
    let folder = path.parent().map_or_default(files::name_of);
    format!("Saved {} in {folder}", files::name_of(path))
}

fn show(path: &Path, act: Act, cx: &App) {
    if logs_opens() {
        println!("{act:?} at {}", path.display());
    } else if act == Act::Look {
        mac::quick_look(path, cx);
    } else {
        cx.open_with_system(path);
    }
}

#[cfg(test)]
mod tests {
    use super::{Act, warning};

    #[test]
    fn warns_before_opening_and_never_before_saving() {
        let warns = |name, act| warning(name, act).is_some();
        for name in ["setup.dmg", "a.command", "a.html", "README"] {
            assert!(warns(name, Act::Open), "{name}");
            assert!(!warns(name, Act::Save) && !warns(name, Act::SaveIn));
        }
        assert!(!warns("plan.pdf", Act::Open) && !warns("plan.pdf", Act::Look));
        assert!(warns("a.html", Act::Look) && !warns("setup.dmg", Act::Look));
    }
}
