//! Several conversations at once. The rows are marked, the row above the line says how many there
//! are, and every command that changes mail changes all of them.

use std::collections::{HashMap, HashSet};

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

/// The conversations, each with the newest message it had when it was selected.
type Chosen = HashMap<SharedString, SharedString>;

#[derive(Default)]
pub struct Selection {
    chosen: Chosen,
    /// Where a range begins.
    anchor: Option<SharedString>,
    /// What was selected before the range that is being drawn, so that it can also shrink.
    before: Option<Chosen>,
}

fn entry(message: &Message) -> (SharedString, SharedString) {
    let newest = message.parts.last().map(|part| part.key.clone());
    (message.key.clone(), newest.unwrap_or_default())
}

impl Selection {
    pub fn len(&self) -> usize {
        self.chosen.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chosen.is_empty()
    }

    pub fn has(&self, key: &SharedString) -> bool {
        self.chosen.contains_key(key)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The next range begins somewhere else.
    pub fn end_range(&mut self) {
        self.before = None;
    }

    fn toggle(&mut self, message: &Message) {
        let (key, newest) = entry(message);
        self.anchor = Some(key.clone());
        self.before = None;
        if self.chosen.remove(&key).is_none() {
            self.chosen.insert(key, newest);
        }
    }

    fn add<'a>(&mut self, messages: impl Iterator<Item = &'a Message>) {
        self.before = None;
        self.chosen.extend(messages.map(entry));
    }

    /// Selects these, and drops what else the range had until now.
    fn set_range<'a>(&mut self, messages: impl Iterator<Item = &'a Message>) {
        let mut chosen = self.before.clone().unwrap_or_default();
        chosen.extend(messages.map(entry));
        self.chosen = chosen;
    }

    /// Drops what is not in the list any more, and conversations that got a message since: nobody
    /// has selected that one.
    pub fn keep<'a>(&mut self, shown: impl Iterator<Item = &'a Message>) {
        if !self.chosen.is_empty() {
            let shown: Chosen = shown.map(entry).collect();
            self.chosen
                .retain(|key, newest| shown.get(key) == Some(newest));
        }
    }
}

pub fn conversations(count: usize) -> String {
    match count {
        1 => "1 conversation".into(),
        _ => format!("{count} conversations"),
    }
}

impl Mail {
    /// Commands are about the selection, and not about the message on the line. An open message
    /// is changed on its own; the selection waits in the list.
    pub fn acts_on_selection(&self) -> bool {
        !self.selection.is_empty() && !self.reading && !self.types_search()
    }

    /// The conversations that a command changes.
    pub fn targets(&self) -> Vec<SharedString> {
        let keys = |rows: &mut dyn Iterator<Item = usize>| {
            rows.map(|ix| self.messages[ix].key.clone()).collect()
        };
        if self.acts_on_selection() {
            let selected = |ix: &usize| self.selection.has(&self.messages[*ix].key);
            keys(&mut self.visible.iter().copied().filter(selected))
        } else {
            keys(&mut self.current().into_iter())
        }
    }

    /// Whether the command was one of these.
    pub fn run_selection(&mut self, command: Command, cx: &mut Context<Self>) -> bool {
        let works = !self.reading
            && !self.first_sync
            && !self.types_search()
            && self.can_act()
            && !self.visible.is_empty();
        match command {
            Command::Back if self.acts_on_selection() => {
                self.selection.clear();
                cx.notify();
            }
            Command::Select if works => self.toggle_row(self.selected, cx),
            Command::SelectDown if works => self.extend(true, cx),
            Command::SelectUp if works => self.extend(false, cx),
            Command::SelectAll if works => self.select_where(|_| true, cx),
            Command::SelectSender if works => {
                let current = self.current().map(|ix| self.messages[ix].address.clone());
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
        if let Some(&ix) = self.visible.get(row) {
            self.selection.toggle(&self.messages[ix]);
            // The row that it was in says how many there are now.
            self.slip = None;
            cx.notify();
        }
    }

    fn select_where(&mut self, is_one: impl Fn(&Message) -> bool, cx: &mut Context<Self>) {
        let messages = self.visible.iter().map(|&ix| &self.messages[ix]);
        self.selection.add(messages.filter(|it| is_one(it)));
        self.slip = None;
        cx.notify();
    }

    /// Moves on, and takes the range from where this began along.
    fn extend(&mut self, down: bool, cx: &mut Context<Self>) {
        let current = self.current().map(|ix| self.messages[ix].key.clone());
        if self.selection.before.is_none() {
            self.selection.anchor = current;
        }
        let before = self.selection.before.take();
        let before = before.unwrap_or_else(|| self.selection.chosen.clone());
        // This ends the range, as every other way of moving should.
        self.step(down, cx);
        self.selection.before = Some(before);
        self.select_to(self.selected, cx);
    }

    fn select_to(&mut self, row: usize, cx: &mut Context<Self>) {
        let key = |ix: &usize| Some(&self.messages[*ix].key) == self.selection.anchor.as_ref();
        let from = self.visible.iter().position(key).unwrap_or(self.selected);
        let rows = from.min(row)..=from.max(row);
        let rows = self.visible.get(rows).unwrap_or_default();
        let messages = rows.iter().map(|&ix| &self.messages[ix]);
        self.selection.set_range(messages);
        self.slip = None;
        cx.notify();
    }

    /// As in other lists: with ⌘ one more, with ⇧ all up to here. Tells whether it was that.
    pub fn select_by_click(&mut self, row: usize, with: Modifiers, cx: &mut Context<Self>) -> bool {
        if self.types_search() || self.reading || !self.can_act() {
            return false;
        }
        if with.platform {
            self.toggle_row(row, cx);
        } else if with.shift {
            if self.selection.anchor.is_none() {
                self.selection.anchor = self.current().map(|ix| self.messages[ix].key.clone());
            }
            if self.selection.before.is_none() {
                self.selection.before = Some(self.selection.chosen.clone());
            }
            self.select_to(row, cx);
        } else {
            return false;
        }
        true
    }

    /// Before the sender: whether it is selected, or whether it is unread. `left` and `top` are
    /// where the dot goes, and the sender begins 20 (16 if not wide) after the dot does.
    pub fn render_mark(
        &self,
        row: usize,
        message: &Message,
        (left, top): (f32, f32),
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let colors = look.colors;
        let selecting = self.acts_on_selection();
        let hovered = self.hovered == Some(row) && !self.reading && !self.types_search();
        if !selecting && !(hovered && self.can_act()) {
            let dot = unread_dot(message, &colors)?;
            return Some(dot.left(px(left)).top(px(top)).into_any_element());
        }
        let selected = selecting && self.selection.has(&message.key);
        let border = if selected { colors.gold } else { colors.border };
        // With 10 between the box and the sender. There is less room in a smaller window, until the
        // senders move over for a selection.
        let left = match look.layout {
            Layout::Wide => left - 6.,
            _ if selecting => left,
            _ => left - 6.,
        };
        // Easier to hit than the box alone, because next to it a click opens the message.
        let around = left.clamp(0., 8.);
        Some(
            div()
                .id(("select", row))
                .absolute()
                .left(px(left - around))
                .top(px(top - 12.))
                .pl(px(around))
                .pr(px(4.))
                .py(px(8.))
                .child(checkbox(selected, border, &colors))
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if !event.modifiers().shift || !this.select_by_click(row, event.modifiers(), cx)
                    {
                        this.toggle_row(row, cx);
                    }
                }))
                .into_any_element(),
        )
    }

    /// How far the senders move over in a smaller window, to have room for the boxes.
    pub fn indent(&self, layout: Layout) -> f32 {
        match layout {
            Layout::Wide => 0.,
            _ if self.acts_on_selection() => 10.,
            _ => 0.,
        }
    }

    /// The row above the line while something is selected: how many, and from whom.
    pub fn render_selected(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let Look { colors, layout } = look;
        if !self.acts_on_selection() {
            return None;
        }
        let wide = layout == Layout::Wide;
        let count = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .text_color(colors.gold)
            .child(checkbox(true, colors.gold, &colors))
            .child(bold(format!("{} selected", self.selection.len())));
        Some(
            div()
                .flex_none()
                .h(px(size::ROW_H))
                .pl(px(if wide { size::RAIL_W - 6. } else { 8. }))
                .pr(layout.margin())
                .flex()
                .items_center()
                .gap(px(16.))
                .border_t_1()
                .border_color(colors.line)
                .child(count.when(wide, |this| this.min_w(px(size::SENDER_W - 10.))))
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
        for &ix in &self.visible {
            let message = &self.messages[ix];
            if self.selection.has(&message.key) && known.insert(&message.address) {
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

#[cfg(test)]
mod tests {
    use super::{Message, Selection};
    use crate::mailbox::Part;

    fn message(key: &str, parts: &[&str]) -> Message {
        let part = |key: &&str| Part {
            key: key.to_string().into(),
            sender: "Bo".into(),
            address: "bo@x.example".into(),
            unread: false,
            has_body: true,
            is_text: true,
        };
        Message {
            key: key.to_owned().into(),
            ..Message::default()
        }
        .with_parts(parts.iter().map(part).collect())
    }

    fn list() -> Vec<Message> {
        let one = |ix: usize| message(&format!("t{ix}"), &[&format!("m{ix}")]);
        (0..6).map(one).collect()
    }

    fn keys(selection: &Selection) -> Vec<&str> {
        let mut keys: Vec<_> = selection.chosen.keys().map(|key| &**key).collect();
        keys.sort();
        keys
    }

    #[test]
    fn a_range_grows_and_shrinks_and_leaves_the_rest_alone() {
        let list = list();
        let mut selection = Selection::default();
        selection.toggle(&list[0]);
        selection.before = Some(selection.chosen.clone());
        selection.set_range(list[2..=4].iter());
        assert_eq!(keys(&selection), ["t0", "t2", "t3", "t4"]);
        selection.set_range(list[2..=3].iter());
        assert_eq!(keys(&selection), ["t0", "t2", "t3"]);
        selection.toggle(&list[2]);
        assert_eq!(keys(&selection), ["t0", "t3"]);
    }

    #[test]
    fn drops_what_left_the_list_and_what_got_new_mail() {
        let mut list = list();
        let mut selection = Selection::default();
        selection.add(list.iter());
        list.remove(1);
        // An older message was only not here yet, but a newer one is news.
        list[1] = message("t2", &["m1", "m2"]);
        list[2] = message("t3", &["m3", "m9"]);
        list.push(message("t7", &["m7"]));
        selection.keep(list.iter());
        assert_eq!(keys(&selection), ["t0", "t2", "t4", "t5"]);
        selection.keep([].iter());
        assert!(selection.is_empty());
    }
}
