//! Several conversations at once. The rows are marked, the title of the list says how many there
//! are, and every command that changes mail changes all of them.

use gpui_kit::*;

use crate::{
    Mail,
    command::Command,
    lens::{checkbox, unread_dot},
    mailbox::Message,
    theme::{Layout, Look, px},
    tokens::size,
    toolbar::tip,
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
        let selects = matches!(
            command,
            Command::Select
                | Command::SelectDown
                | Command::SelectUp
                | Command::SelectAll
                | Command::SelectSender
        );
        if selects && self.reading {
            // The list is still there beside the message.
            self.back_to_list_beside();
            if self.reading {
                self.refuse("Go back to the list to select", cx);
            }
        }
        let works = !self.reading
            && !self.first_sync
            && !self.types_search()
            && self.mailbox.can_change()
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
        if self.types_search() || self.reading || !self.mailbox.can_change() {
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
        if !(selecting || hovered && self.mailbox.can_change()) {
            let half = size::UNREAD_DOT / 2.;
            let dot = unread_dot(message, &colors)?;
            let dot = dot.left(px(size::BOX_LEFT + 8. - half));
            return Some(dot.top(px(middle - half)).into_any_element());
        }
        let selected = selecting && self.list.is_selected(&message.key);
        let border = if selected {
            colors.accent
        } else {
            colors.border
        };
        let id = SharedString::from(format!("select-{row}"));
        // All of the room before the sender, because next to it a click opens the message.
        Some(
            div()
                .id(("select", row))
                .tooltip(tip("Select", "X", look))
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
                        .group_hover(id, move |style| style.border_color(colors.accent)),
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

    /// How many are selected, where the title of the list is otherwise.
    pub fn selection_says(&self) -> Option<SharedString> {
        let selecting = self.acts_on_selection();
        selecting.then(|| format!("{} selected", self.list.selected()).into())
    }
}
