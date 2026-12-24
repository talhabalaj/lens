//! Several conversations at once. The rows are marked, the row below the list says how many there
//! are, and every command that changes mail changes all of them.

use std::collections::HashSet;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    Mail,
    command::Command,
    lens::{bold, checkbox, unread_dot},
    mailbox::Message,
    theme::{Layout, Look, px},
    tokens::size,
};

pub fn conversations(count: usize) -> String {
    match count {
        1 => "1 conversation".into(),
        _ => format!("{count} conversations"),
    }
}

impl Mail {
    /// Commands are about the selection, and not about the current message. An open message
    /// is changed on its own; the selection waits in the list.
    pub fn acts_on_selection(&self) -> bool {
        self.list.selected() > 0 && !self.reading && !self.types_search()
    }

    /// The conversations that a command changes.
    pub fn targets(&self) -> Vec<SharedString> {
        let keys =
            |rows: &mut dyn Iterator<Item = &Message>| rows.map(|it| it.key.clone()).collect();
        match self.acts_on_selection() {
            true => keys(&mut self.selected_rows()),
            false => keys(&mut self.current().into_iter()),
        }
    }

    pub fn selected_rows(&self) -> impl Iterator<Item = &Message> {
        let list = &self.list;
        list.rows().filter(|it| list.is_selected(&it.key))
    }

    /// Whether the command was one of these.
    pub fn run_selection(&mut self, command: Command, cx: &mut Context<Self>) -> bool {
        let works = !self.reading
            && !self.first_sync
            && !self.types_search()
            && self.can_act()
            && !self.list.is_empty();
        match command {
            Command::Back if self.acts_on_selection() => {
                self.list.clear_selection();
                cx.notify();
            }
            Command::Select if works => self.toggle_row(self.list.at(), cx),
            Command::SelectDown if works => self.extend(true, cx),
            Command::SelectUp if works => self.extend(false, cx),
            Command::SelectAll if works => self.select_where(|_| true, cx),
            Command::SelectSender if works => {
                let current = self.current().map(|it| it.address.clone());
                self.select_where(|it| Some(&it.address) == current.as_ref(), cx);
            }
            Command::Select
            | Command::SelectDown
            | Command::SelectUp
            | Command::SelectAll
            | Command::SelectSender => {}
            _ => return false,
        }
        true
    }

    fn toggle_row(&mut self, row: usize, cx: &mut Context<Self>) {
        if self.list.toggle(row) {
            self.untouched = false;
            // The row that it was in says how many there are now.
            self.slip = None;
            cx.notify();
        }
    }

    fn select_where(&mut self, is_one: impl Fn(&Message) -> bool, cx: &mut Context<Self>) {
        self.list.select_where(is_one);
        self.slip = None;
        cx.notify();
    }

    /// Moves on, and takes the range from where this began along.
    fn extend(&mut self, down: bool, cx: &mut Context<Self>) {
        self.list.extend(down);
        self.slip = None;
        self.arrive(cx);
    }

    /// As in other lists: with ⌘ one more, with ⇧ all up to here. Tells whether it was that.
    pub fn select_by_click(&mut self, row: usize, with: Modifiers, cx: &mut Context<Self>) -> bool {
        if self.types_search() || self.reading || !self.can_act() {
            return false;
        }
        if with.platform {
            self.toggle_row(row, cx);
        } else if with.shift {
            self.list.select_to(row);
            self.slip = None;
            cx.notify();
        } else {
            return false;
        }
        true
    }

    /// Before the sender: whether it is unread, or a box to select it. Both have their place in every
    /// row, so nothing moves when one takes the place of the other.
    pub fn render_mark(
        &self,
        row: usize,
        message: &Message,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let colors = look.colors;
        let selecting = self.acts_on_selection();
        let free = !self.reading || self.columns();
        let hovered = self.hovered == Some(row) && free && !self.types_search();
        // In the middle of the first line of text.
        let middle = match look.layout {
            Layout::Narrow => 19.,
            _ => size::ROW_H / 2.,
        };
        if !(selecting || hovered && self.can_act()) {
            let half = size::UNREAD_DOT / 2.;
            let dot = unread_dot(message, &colors)?;
            let dot = dot.left(px(size::BOX_LEFT + 8. - half));
            return Some(dot.top(px(middle - half)).into_any_element());
        }
        let selected = selecting && self.list.is_selected(&message.key);
        let border = if selected { colors.gold } else { colors.border };
        let id = SharedString::from(format!("select-{row}"));
        // All of the room before the sender, because next to it a click opens the message.
        Some(
            div()
                .id(("select", row))
                .group(id.clone())
                .absolute()
                .left_0()
                .top_0()
                .w(px(size::SENDER_LEFT - 4.))
                .h(px(middle * 2.))
                .pl(px(size::BOX_LEFT))
                .flex()
                .items_center()
                .cursor_pointer()
                .child(
                    checkbox(selected, border, &colors)
                        .group_hover(id, move |style| style.border_color(colors.gold)),
                )
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.back_to_list_beside();
                    if !event.modifiers().shift || !this.select_by_click(row, event.modifiers(), cx)
                    {
                        this.toggle_row(row, cx);
                    }
                }))
                .into_any_element(),
        )
    }

    /// The row below the list while something is selected: how many, and from whom.
    pub fn render_selected(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let Look { colors, layout } = look;
        if !self.acts_on_selection() {
            return None;
        }
        let count = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .text_color(colors.gold)
            .child(checkbox(true, colors.gold, &colors))
            .child(bold(format!("{} selected", self.list.selected())));
        Some(
            div()
                .flex_none()
                .h(px(size::ROW_H))
                .pl(px(size::BOX_LEFT))
                .pr(layout.margin())
                .flex()
                .items_center()
                .gap(px(16.))
                .border_t_1()
                .border_color(colors.line)
                .child(count)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.text_soft)
                        .child(self.selected_senders()),
                )
                // Over a list to choose from, the keys mean something else.
                .when(self.overlay.is_none(), |this| {
                    let all = ("⌘A", "all", Command::SelectAll);
                    let all =
                        (layout != Layout::Narrow).then(|| self.render_hint("all", all, look, cx));
                    let clear = ("Esc", "clear", Command::Back);
                    this.children(all)
                        .child(self.render_hint("clear", clear, look, cx))
                }),
        )
    }

    /// From Priya Shah, Jonas Weber and 3 others.
    fn selected_senders(&self) -> String {
        let mut known = HashSet::new();
        let mut names: Vec<&str> = vec![];
        for message in self.selected_rows() {
            if known.insert(&message.address) {
                names.push(&message.sender);
            }
        }
        match names[..] {
            [] => String::new(),
            [one] => format!("From {one}"),
            [one, other] => format!("From {one} and {other}"),
            [one, other, _] => format!("From {one}, {other} and 1 other"),
            [one, other, ref rest @ ..] => {
                format!("From {one}, {other} and {} others", rest.len())
            }
        }
    }
}
