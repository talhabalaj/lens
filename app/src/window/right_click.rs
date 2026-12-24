//! The menu of a conversation, for the right mouse button. It shows the keys too.

use gpui_kit::*;

use crate::{
    Mail,
    command::Command,
    compose::Act,
    links::logs_opens,
    mac::{self, Entry},
};

type Item = Option<(Command, String, &'static str)>;

impl Mail {
    /// What can be done with the conversation in this row, or with all that are selected.
    fn menu_items(&self, row: usize) -> Vec<Item> {
        let Some(message) = self.list.row(row) else {
            return vec![];
        };
        let several = self.selects_row(row);
        let all = |is: fn(&crate::Message) -> bool| match several {
            true => self.selected_rows().all(is),
            false => is(message),
        };
        let item = |command: Command, name: &str, key| Some((command, name.to_owned(), key));
        let can_act = self.can_act();
        let mut items = vec![];
        if several {
            let count = self.list.selected();
            items.push(item(
                Command::Back,
                &format!("Clear the Selection of {count}"),
                "Esc",
            ));
            items.push(None);
        } else {
            if !self.reading {
                items.push(item(Command::Open, "Open", "Enter"));
            }
            if can_act {
                items.push(item(Command::Write(Act::Reply), "Reply", "R"));
                items.push(item(Command::Write(Act::ReplyAll), "Reply to All", "A"));
                items.push(item(Command::Write(Act::Forward), "Forward", "F"));
                items.push(None);
            }
            items.push(item(Command::Brief, "Sum Up", "B"));
            if !self.reading && self.mailbox.can_change() {
                items.push(item(Command::Select, "Select", "X"));
            }
            if !self.reading && can_act {
                let sender = "Select All from This Sender";
                items.push(item(Command::SelectSender, sender, ""));
            }
        }
        if can_act {
            let star = match all(|it| it.starred) {
                true => "Remove the Star",
                false => "Star",
            };
            let unread = match all(|it| !it.unread) {
                true => "Mark as Unread",
                false => "Mark as Read",
            };
            let mute = if all(|it| it.muted) { "Unmute" } else { "Mute" };
            items.push(None);
            items.extend([
                item(Command::Done, self.done_name(), "E"),
                item(Command::Star, star, "S"),
                item(Command::Unread, unread, "U"),
                item(Command::Label, "Label…", "L"),
                item(Command::Mute, mute, "M"),
                None,
                item(Command::Trash, self.trash_name(), "Delete"),
                item(Command::Spam, "Mark as Spam", "!"),
            ]);
            if !several {
                items.push(item(Command::Unsubscribe, "Unsubscribe…", "⌘U"));
            }
        } else if self.can_do(Command::Trash) {
            items.push(None);
            items.push(item(Command::Trash, self.trash_name(), "Delete"));
        }
        items
    }

    fn selects_row(&self, row: usize) -> bool {
        let message = self.list.row(row);
        self.acts_on_selection() && message.is_some_and(|it| self.list.is_selected(&it.key))
    }

    pub fn show_menu(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.menu_items(row);
        let Some(key) = self.list.row(row).map(|it| it.key.clone()) else {
            return;
        };
        if logs_opens() {
            let names = items.iter().flatten().map(|(_, name, _)| name.as_str());
            println!("menu {}", names.collect::<Vec<_>>().join(", "));
            return;
        }
        // macOS waits in here until the menu is gone, so the window must not be busy.
        cx.spawn_in(window, async move |mail, cx| {
            let entry = |item: &Item| {
                let (_, name, key) = item.as_ref()?;
                let name = name.clone();
                Some(Entry { name, key })
            };
            let entries: Vec<_> = items.iter().map(entry).collect();
            let chosen = mac::menu(&entries).and_then(|at| items.get(at)?.as_ref());
            if let Some(&(command, ..)) = chosen {
                let _ = crate::update_here(&mail, cx, |mail, window, cx| {
                    mail.run_from_menu(&key, command, window, cx);
                });
            }
        })
        .detach();
    }

    /// The list may have changed while the menu was open, so this finds the conversation again.
    fn run_from_menu(
        &mut self,
        key: &SharedString,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.list.row_of(key) else {
            return;
        };
        self.close_overlay(window, cx);
        if self.selects_row(row) {
            return self.run(command, window, cx);
        }
        self.show_results(row, cx);
        if command.changes_mail() {
            return self.act_on(row, command, window, cx);
        }
        self.move_to(row, cx);
        self.run(command, window, cx);
    }
}
