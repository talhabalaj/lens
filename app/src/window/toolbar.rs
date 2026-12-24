//! The row at the top of the window, as in Apple's apps: what the list shows, and the buttons on glass.

use gpui_kit::component::TitleBar;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    Mail,
    command::Command,
    compose::Act,
    glass::symbol,
    keys,
    lens::{Hint, Scene},
    theme::{Layout, Look, Typeset as _, px},
    tokens::{size, text},
};

/// Which sheet of glass each group of buttons is on.
const BACK: usize = 0;
const CHANGE: usize = 1;
const ANSWER: usize = 2;
const WRITE: usize = 3;
const SEARCH: usize = 4;
const MORE: usize = 5;

/// Says what a button does when the mouse stays on it, and which key does the same.
struct Tip {
    name: SharedString,
    key: SharedString,
    look: Look,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let colors = self.look.colors;
        div()
            .mt(px(6.))
            .flex()
            .gap(px(8.))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(6.))
            .bg(colors.ground)
            .border_1()
            .border_color(colors.line)
            .shadow_md()
            .font_family(text::FAMILY)
            .set(text::SMALL)
            .text_color(colors.text)
            .child(self.name.clone())
            .when(!self.key.is_empty(), |this| {
                this.child(div().text_color(colors.muted).child(self.key.clone()))
            })
    }
}

pub fn tip(
    name: impl Into<SharedString>,
    key: &'static str,
    look: Look,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let name = name.into();
    move |_, cx| {
        let (name, key) = (name.clone(), keys::sign(key));
        cx.new(|_| Tip { name, key, look }).into()
    }
}

impl Mail {
    /// The sidebar is there, and the rest of the window begins after it.
    pub fn has_rail(&self, layout: Layout) -> bool {
        layout == Layout::Wide && !self.is_fresh()
    }

    /// Nobody has signed in yet, or there is no mail to do anything with.
    fn is_fresh(&self) -> bool {
        matches!(
            self.scene(),
            Scene::SignIn | Scene::WaitingForBrowser | Scene::Stuck { .. }
        )
    }

    pub fn render_title_bar(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let Look { colors, layout } = look;
        // macOS draws its buttons in the same size and place whatever the text does.
        let lights = gpui_kit::px(size::TRAFFIC_LIGHTS_W);
        let rail = self.has_rail(layout);
        let fresh = self.is_fresh();
        let left = match layout {
            _ if fresh => div().flex_1(),
            Layout::Wide => self.render_title(look),
            _ => match self.selection_says() {
                Some(says) => div()
                    .flex_1()
                    .min_w_0()
                    .pl(px(11.))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.accent)
                    .child(says),
                None => match self.render_place_title(look) {
                    Some(title) => title,
                    None => self.render_split_tabs(look, cx),
                },
            },
        };
        // Not while words are typed: these keys are letters then, or do nothing.
        let quiet = fresh || self.types_search() || self.is_writing();
        let groups = (!quiet).then(|| self.render_groups(look, cx));
        TitleBar::new()
            .h(gpui_kit::px(size::TITLE_BAR_H))
            .flex_none()
            .bg(transparent_black())
            .border_color(transparent_black())
            .pl(gpui_kit::px(0.))
            .child(
                // The title bar's own box grows with its content. Laid over it, long words
                // are cut instead.
                div()
                    .absolute()
                    .size_full()
                    .pl(if rail { px(size::RAIL_W + 8.) } else { lights })
                    .pr(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .set(text::KEY_NAME)
                    .text_color(colors.text)
                    .children(self.goes_back().then(|| self.render_back(look)))
                    .child(left)
                    .children(groups.into_iter().flatten()),
            )
    }

    /// Buttons that belong together, on one sheet of glass.
    fn group(&self, at: usize, tools: Vec<Stateful<Div>>, look: Look) -> Div {
        let glass = self.glass.group(at, px(size::GROUP_H / 2.), &look.colors);
        div()
            .relative()
            .flex_none()
            .h(px(size::GROUP_H))
            .child(glass)
            .child(
                // The glass would keep the mouse from what is only drawn over it.
                div()
                    .occlude()
                    .relative()
                    .h_full()
                    .px(px(3.))
                    .flex()
                    .items_center()
                    .children(tools),
            )
    }

    /// A symbol to click on. `shown` writes the key beside it.
    fn tool(
        &self,
        icon: &'static str,
        (key, name, command): Hint,
        shown: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = look.colors;
        let works = !command.changes_mail() && !matches!(command, Command::Write(_))
            || command == Command::Write(Act::New)
            || self.can_act() && self.current().is_some() && self.overlay.is_none();
        let color = if works {
            colors.text
        } else {
            colors.text.opacity(0.3)
        };
        div()
            .id(icon)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .h(px(size::GROUP_H - 6.))
            .min_w(px(size::GROUP_H - 2.))
            .rounded_full()
            .role(Role::Button)
            .aria_label(name)
            .child(symbol(icon, 15., 22., color))
            .when(shown, |this| {
                this.pl(px(7.)).pr(px(10.)).child(
                    div()
                        .set(text::KEY_NAME)
                        .text_color(colors.muted)
                        .child(keys::sign(key)),
                )
            })
            // The title bar would otherwise take the press as the start of a window drag, and a
            // field would lose the keyboard.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .tooltip(tip(name, key, look))
            .when(works, |this| {
                this.cursor_pointer()
                    .hover(move |style| style.bg(colors.fill()))
                    .active(move |style| style.bg(colors.fill_hover()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.run(command, window, cx);
                    }))
            })
    }

    fn render_groups(&self, look: Look, cx: &mut Context<Self>) -> Vec<Div> {
        let layout = look.layout;
        let write = |act: Act| Command::Write(act);
        let new = ("C", "New message", write(Act::New));
        let search = ("/", "Search", Command::Search);
        let more = ("⌘K", "All commands", Command::More);
        if layout == Layout::Narrow {
            let tools = vec![
                self.tool("square.and.pencil", new, false, look, cx),
                self.tool("magnifyingglass", search, false, look, cx),
                self.tool("ellipsis", more, false, look, cx),
            ];
            return vec![self.group(WRITE, tools, look)];
        }
        let mut groups = vec![];
        let done = (self.done_icon(), ("E", self.done_name(), Command::Done));
        let trash = ("trash", ("#", "Move to the trash", Command::Trash));
        // In a smaller window the splits need the room more.
        if layout == Layout::Wide || self.reading {
            let starred = self.current().is_some_and(|it| it.starred);
            let star = if starred { "star.fill" } else { "star" };
            let mut tools = vec![done, trash];
            if layout == Layout::Wide {
                tools.push(("tag", ("L", "Label", Command::Label)));
                tools.push((star, ("S", "Star", Command::Star)));
            }
            let tools = tools.into_iter();
            let tools = tools.map(|(icon, hint)| self.tool(icon, hint, false, look, cx));
            let tools = tools.collect();
            groups.push(self.group(CHANGE, tools, look));
        }
        if layout == Layout::Wide {
            let tools = [
                ("arrowshape.turn.up.left", ("R", "Reply", write(Act::Reply))),
                (
                    "arrowshape.turn.up.left.2",
                    ("A", "Reply to all", write(Act::ReplyAll)),
                ),
                (
                    "arrowshape.turn.up.right",
                    ("F", "Forward", write(Act::Forward)),
                ),
            ];
            let tools = tools.map(|(icon, hint)| self.tool(icon, hint, false, look, cx));
            groups.push(self.group(ANSWER, tools.into(), look));
        }
        let tool = self.tool("square.and.pencil", new, true, look, cx);
        groups.push(self.group(WRITE, vec![tool], look));
        let tool = self.tool("ellipsis", more, true, look, cx);
        groups.push(self.group(MORE, vec![tool], look));
        let tool = match layout {
            Layout::Wide => self.search_field(search, look, cx),
            _ => self.tool("magnifyingglass", search, true, look, cx),
        };
        groups.push(self.group(SEARCH, vec![tool], look));
        groups
    }

    /// It looks like a field, and a click on it opens the real one.
    fn search_field(
        &self,
        (key, name, command): Hint,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = look.colors;
        div()
            .id("search")
            .w(px(156.))
            .h(px(size::GROUP_H - 6.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded_full()
            .role(Role::Button)
            .aria_label(name)
            .cursor_text()
            .text_size(px(13.))
            .text_color(colors.muted)
            .child(symbol("magnifyingglass", 13., 20., colors.text_soft))
            .child(div().flex_1().child(name))
            .child(div().pr(px(4.)).child(key))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.run(command, window, cx);
            }))
    }

    /// Whether there is something to leave with Esc, other than a selection.
    fn goes_back(&self) -> bool {
        let covered = self.overlay.is_some() || self.is_writing();
        covered || self.is_away() || self.reading && !self.columns()
    }

    /// For the mouse. It does what Esc does, whatever that is at the moment.
    fn render_back(&self, look: Look) -> Div {
        let button = div()
            .id("back")
            .flex()
            .items_center()
            .justify_center()
            .size(px(size::GROUP_H - 6.))
            .rounded_full()
            .role(Role::Button)
            .aria_label("Back")
            .cursor_pointer()
            .hover(move |style| style.bg(look.colors.fill()))
            .child(symbol("chevron.backward", 15., 22., look.colors.text))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .tooltip(tip("Back", "Esc", look))
            .on_click(crate::lens::press("Esc"));
        self.group(BACK, vec![button], look)
    }

    /// What the list shows, and how much of it is selected or unread, or where in it one is.
    fn render_title(&self, look: Look) -> Div {
        let selected = self.selection_says();
        let color = match selected {
            Some(_) => look.colors.accent,
            None => look.colors.muted,
        };
        let says = selected.unwrap_or_else(|| match self.is_away() {
            true if self.list.is_empty() => "".into(),
            true => self.count_says(),
            false => match self.unread()[self.list.split()] {
                0 => "Nothing unread".into(),
                count => format!("{count} unread").into(),
            },
        });
        div()
            .flex_1()
            .min_w_0()
            .pl(px(4.))
            .child(div().set(text::PLACE).truncate().child(self.place()))
            .when(!says.is_empty(), |this| {
                this.child(
                    div()
                        .text_size(px(11.))
                        .line_height(px(14.))
                        .truncate()
                        .text_color(color)
                        .child(says),
                )
            })
    }

    fn render_split_tabs(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let Look { colors, layout } = look;
        let unread = self.unread();
        let narrow = layout == Layout::Narrow;
        let shown: Vec<usize> = if narrow {
            std::iter::once(self.list.split())
                .chain(self.next_splits().take(usize::from(!self.goes_back())))
                .collect()
        } else {
            (0..unread.len()).collect()
        };
        let next = self.next_splits().next();
        let names = self.mailbox.splits();
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(px(2.))
            .text_size(px(13.))
            .children(shown.into_iter().map(|ix| {
                let active = ix == self.list.split();
                div()
                    .id(names[ix])
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(if narrow { 4. } else { 5. }))
                    .h(px(28.))
                    .px(px(if narrow { 6. } else { 11. }))
                    .rounded_full()
                    .cursor_pointer()
                    .when(active, |this| {
                        this.bg(colors.fill_hover())
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |this| {
                        this.text_color(colors.text_soft)
                            .hover(move |style| style.bg(colors.fill()))
                    })
                    .child(names[ix])
                    .when(unread[ix] > 0, |this| {
                        let count = div().text_size(px(12.)).text_color(colors.muted);
                        this.child(count.child(unread[ix].to_string()))
                    })
                    .when(
                        narrow && Some(ix) == next && !self.types_search() && !self.is_writing(),
                        |this| this.child(div().text_color(colors.muted).child(keys::sign("Tab"))),
                    )
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_compose(window, cx);
                        if !this.is_writing() {
                            this.show_split(ix, cx);
                        }
                    }))
            }))
    }
}
