//! The conversations in the list: which of them have a row, which one the keys are about, and which
//! are selected. Every change goes through here, so that these always fit together. It knows nothing
//! of the window.

use std::collections::{HashMap, HashSet};

use gpui_kit::SharedString;

use crate::mailbox::Message;

/// The conversations, each with the newest message it had when it was selected.
type Chosen = HashMap<SharedString, SharedString>;

#[derive(Default)]
struct Selection {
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

/// The new ones may have been read from the disk before a text arrived that is known here. Nobody would
/// tell of it again.
fn keep_bodies(known: &[Message], new: &mut [Message]) {
    let parts = new.iter_mut().flat_map(|it| &mut it.parts);
    let mut without: HashMap<_, _> = parts
        .filter(|part| !part.has_body)
        .map(|part| (part.key.clone(), part))
        .collect();
    if without.is_empty() {
        return;
    }
    for part in known.iter().flat_map(|it| &it.parts) {
        if part.has_body
            && let Some(new) = without.get_mut(&part.key)
        {
            new.has_body = true;
            new.is_text = part.is_text;
        }
    }
}

#[derive(Default)]
pub struct MailList {
    /// All there are, also those of the other splits and those that just left.
    messages: Vec<Message>,
    /// Which of them have a row, by their place in `messages`.
    visible: Vec<usize>,
    /// The current row.
    at: usize,
    split: usize,
    /// The inbox, while the list shows something else. That has no splits.
    aside: Option<Vec<Message>>,
    selection: Selection,
    /// Goes up when the list becomes something else than what was on the disk a moment ago.
    version: usize,
}

impl MailList {
    pub fn new(inbox: Vec<Message>) -> Self {
        let mut list = Self::default();
        list.start(inbox);
        list
    }

    // What there is

    /// How many rows.
    pub fn len(&self) -> usize {
        self.visible.len()
    }

    /// There are no rows. Another split may have some.
    pub fn is_empty(&self) -> bool {
        self.visible.is_empty()
    }

    /// There is nothing in any split.
    pub fn has_nothing(&self) -> bool {
        self.messages.is_empty()
    }

    pub fn rows(&self) -> impl Iterator<Item = &Message> {
        self.visible.iter().map(|&ix| &self.messages[ix])
    }

    pub fn row(&self, row: usize) -> Option<&Message> {
        self.visible.get(row).map(|&ix| &self.messages[ix])
    }

    pub fn row_of(&self, key: &str) -> Option<usize> {
        self.rows().position(|it| *it.key == *key)
    }

    /// The conversation that the keys are about.
    pub fn current(&self) -> Option<&Message> {
        self.row(self.at)
    }

    /// The row of that.
    pub fn at(&self) -> usize {
        self.at
    }

    /// The conversation, also if it has no row.
    pub fn get(&self, key: &str) -> Option<&Message> {
        self.messages.iter().find(|it| *it.key == *key)
    }

    /// The conversation with this message, also if it has no row.
    pub fn with_part(&self, key: &str) -> Option<&Message> {
        let has = |it: &&Message| it.parts.iter().any(|part| *part.key == *key);
        self.messages.iter().find(has)
    }

    /// All there are, also those without a row.
    pub fn all(&self) -> &[Message] {
        &self.messages
    }

    pub fn split(&self) -> usize {
        self.split
    }

    /// The list shows something else than the inbox.
    pub fn is_away(&self) -> bool {
        self.aside.is_some()
    }

    /// The mail of the inbox, also while the list shows something else.
    pub fn inbox(&self) -> &[Message] {
        self.aside.as_ref().unwrap_or(&self.messages)
    }

    pub fn version(&self) -> usize {
        self.version
    }

    /// The mail changed in a way that does not show here. What is being read may be from before.
    pub fn touch(&mut self) {
        self.version += 1;
    }

    // Moving

    /// Makes a row the current one, or the last if there are not so many.
    pub fn go_to(&mut self, row: usize) {
        self.at = row.min(self.len().saturating_sub(1));
        self.selection.before = None;
    }

    /// Shows another split, from the top.
    pub fn show_split(&mut self, split: usize) {
        self.split = split;
        self.clear_selection();
        self.filter();
        self.go_to(0);
    }

    /// Goes to this conversation in whichever split it is. `false` if it has no row.
    pub fn show(&mut self, key: &str) -> bool {
        let Some(split) = self.get(key).map(|it| it.split) else {
            return false;
        };
        if !self.is_away() && self.split != split {
            self.show_split(split);
        }
        match self.row_of(key) {
            Some(row) => {
                self.go_to(row);
                true
            }
            None => false,
        }
    }

    // What it shows

    /// Shows these, from the top.
    pub fn start(&mut self, messages: Vec<Message>) {
        self.messages = messages;
        self.clear_selection();
        self.filter();
        self.go_to(0);
    }

    /// Shows these, which are the same list as it is now. `false` if the current conversation is not
    /// in it any more. Then the one that was below it is current.
    pub fn replace(&mut self, mut messages: Vec<Message>) -> bool {
        let below = self.below();
        keep_bodies(&self.messages, &mut messages);
        self.messages = messages;
        self.settle(&below)
    }

    /// The same for some of them: those that were asked about and not found are gone, and the others
    /// stay as they are.
    pub fn refresh(&mut self, asked: &HashSet<SharedString>, mut found: Vec<Message>) -> bool {
        let below = self.below();
        keep_bodies(&self.messages, &mut found);
        let mut found: HashMap<_, _> = found.into_iter().map(|it| (it.key.clone(), it)).collect();
        self.messages
            .retain_mut(|message| match found.remove(&message.key) {
                Some(new) => {
                    *message = new;
                    true
                }
                None => !asked.contains(&message.key),
            });
        self.settle(&below)
    }

    /// Puts those that are not here yet below the others. Tells how many.
    pub fn add(&mut self, messages: Vec<Message>) -> usize {
        let known: HashSet<_> = self.messages.iter().map(|it| it.key.clone()).collect();
        let before = self.messages.len();
        let new = messages.into_iter().filter(|it| !known.contains(&it.key));
        self.messages.extend(new);
        self.filter();
        self.messages.len() - before
    }

    /// Empties the list for something else. The inbox waits until `bring_back`.
    pub fn set_aside(&mut self) {
        self.touch();
        let messages = std::mem::take(&mut self.messages);
        self.aside.get_or_insert(messages);
        self.start(vec![]);
    }

    /// Shows the inbox again.
    pub fn bring_back(&mut self) {
        if let Some(inbox) = self.aside.take() {
            self.touch();
            self.start(inbox);
        }
    }

    /// The inbox as it is now, while it waits.
    pub fn replace_aside(&mut self, inbox: Vec<Message>) {
        if let Some(aside) = &mut self.aside {
            *aside = inbox;
        }
    }

    // Changing mail

    /// These, each with its place, for `put_back`.
    pub fn find(&self, keys: &HashSet<SharedString>) -> Vec<(usize, Message)> {
        let messages = self.messages.iter().enumerate();
        let found = messages.filter(|(_, it)| keys.contains(&it.key));
        found.map(|(ix, it)| (ix, it.clone())).collect()
    }

    /// Changes these conversations. Also tells whether the current one is still there, see `replace`.
    pub fn change<T>(
        &mut self,
        keys: &HashSet<SharedString>,
        change: impl FnOnce(&mut [&mut Message]) -> T,
    ) -> (T, bool) {
        self.touch();
        let below = self.below();
        let messages = self.messages.iter_mut();
        let mut messages: Vec<_> = messages.filter(|it| keys.contains(&it.key)).collect();
        let result = change(&mut messages);
        (result, self.settle(&below))
    }

    /// The same in the inbox while that waits. Gives back how they were.
    pub fn change_aside(
        &mut self,
        keys: &HashSet<SharedString>,
        change: impl FnOnce(&mut [&mut Message]),
    ) -> Vec<Message> {
        self.touch();
        let inbox = self.aside.iter_mut().flatten();
        let mut messages: Vec<_> = inbox.filter(|it| keys.contains(&it.key)).collect();
        let before = messages.iter().map(|it| (**it).clone()).collect();
        change(&mut messages);
        before
    }

    /// Puts conversations where they were, also those that left the list. The first ones come first,
    /// so that each finds its place again.
    pub fn put_back(&mut self, before: Vec<(usize, Message)>) {
        self.touch();
        let below = self.below();
        for (place, message) in before {
            match self.messages.iter_mut().find(|it| it.key == message.key) {
                Some(here) => *here = message,
                None => {
                    let place = place.min(self.messages.len());
                    self.messages.insert(place, message);
                }
            }
        }
        self.settle(&below);
    }

    /// Notes that a conversation was read. Gives the messages in it that were unread.
    pub fn mark_read(&mut self, key: &str) -> Vec<SharedString> {
        let mut read = vec![];
        let waiting = self.aside.iter_mut().flatten();
        for message in waiting.chain(&mut self.messages) {
            if *message.key == *key {
                message.unread = false;
                read.clear();
                let unread = message.parts.iter_mut().filter(|it| it.unread);
                read.extend(unread.map(|part| {
                    part.unread = false;
                    part.key.clone()
                }));
            }
        }
        if !read.is_empty() {
            self.touch();
        }
        read
    }

    /// Fills in what does not decide which rows there are.
    pub fn fill(&mut self, fill: impl FnMut(&mut Message)) {
        self.messages.iter_mut().for_each(fill);
    }

    // Selecting

    /// How many are selected.
    pub fn selected(&self) -> usize {
        self.selection.chosen.len()
    }

    pub fn is_selected(&self, key: &str) -> bool {
        self.selection.chosen.contains_key(key)
    }

    pub fn clear_selection(&mut self) {
        self.selection = Selection::default();
    }

    /// `false` if there is no such row.
    pub fn toggle(&mut self, row: usize) -> bool {
        let Some((key, newest)) = self.row(row).map(entry) else {
            return false;
        };
        let selection = &mut self.selection;
        selection.anchor = Some(key.clone());
        selection.before = None;
        if selection.chosen.remove(&key).is_none() {
            selection.chosen.insert(key, newest);
        }
        true
    }

    /// Selects all of these as well.
    pub fn select_where(&mut self, is_one: impl Fn(&Message) -> bool) {
        let more: Chosen = self.rows().filter(|it| is_one(it)).map(entry).collect();
        self.selection.before = None;
        self.selection.chosen.extend(more);
    }

    /// Moves a row on, and takes the range from where this began along.
    pub fn extend(&mut self, down: bool) {
        if self.selection.before.is_none() {
            self.selection.anchor = self.current().map(|it| it.key.clone());
        }
        let before = self.selection.before.take();
        let before = before.unwrap_or_else(|| self.selection.chosen.clone());
        self.go_to(match down {
            true => self.at + 1,
            false => self.at.saturating_sub(1),
        });
        self.selection.before = Some(before);
        self.select_to(self.at);
    }

    /// Selects all from where the range began to this row, and drops what else the range had until
    /// now.
    pub fn select_to(&mut self, row: usize) {
        if self.selection.anchor.is_none() {
            self.selection.anchor = self.current().map(|it| it.key.clone());
        }
        let anchor = self.selection.anchor.as_ref();
        let from = anchor.and_then(|key| self.row_of(key)).unwrap_or(self.at);
        let rows = self.rows().map(entry).enumerate();
        let range = rows.filter(|(ix, _)| (from.min(row)..=from.max(row)).contains(ix));
        let range: Vec<_> = range.map(|(_, entry)| entry).collect();
        let selection = &mut self.selection;
        let before = selection.before.get_or_insert(selection.chosen.clone());
        selection.chosen = before.clone();
        selection.chosen.extend(range);
    }

    // What makes it fit together

    /// The current conversation and all below it, in case it leaves.
    fn below(&self) -> Vec<SharedString> {
        let rows = self.rows().skip(self.at);
        rows.map(|it| it.key.clone()).collect()
    }

    /// Stays on the first of these that still has a row. `true` if that is the first of all.
    fn settle(&mut self, below: &[SharedString]) -> bool {
        self.filter();
        let rows: HashMap<_, _> = self
            .rows()
            .enumerate()
            .map(|(row, it)| (&it.key, row))
            .collect();
        let found = below.iter().position(|key| rows.contains_key(key));
        self.at = match found {
            Some(first) => rows[&below[first]],
            None => self.len().saturating_sub(1),
        };
        found == Some(0)
    }

    fn filter(&mut self) {
        let (messages, everywhere, split) = (&self.messages, self.is_away(), self.split);
        let has_row = |&ix: &usize| {
            let message = &messages[ix];
            !message.done && (everywhere || message.split == split)
        };
        self.visible = (0..messages.len()).filter(has_row).collect();
        self.at = self.at.min(self.len().saturating_sub(1));
        // What has no row any more is not selected, and neither are conversations that got a message
        // since: nobody has selected that one.
        if !self.selection.chosen.is_empty() {
            let shown: Chosen = self.rows().map(entry).collect();
            let chosen = &mut self.selection.chosen;
            chosen.retain(|key, newest| shown.get(key) == Some(newest));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{MailList, Message, SharedString};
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

    /// Conversations with these names. One with a digit at its end is in that split.
    fn mail(keys: &[&str]) -> Vec<Message> {
        let one = |key: &&str| {
            let mut message = message(key, &[&format!("m-{key}")]);
            let split = key.chars().next_back().and_then(|it| it.to_digit(10));
            message.split = split.unwrap_or_default() as usize;
            message
        };
        keys.iter().map(one).collect()
    }

    fn keys(list: &MailList) -> Vec<&str> {
        list.rows().map(|it| &*it.key).collect()
    }

    fn selected(list: &MailList) -> Vec<&str> {
        let rows = list.rows().filter(|it| list.is_selected(&it.key));
        rows.map(|it| &*it.key).collect()
    }

    fn these(keys: &[&str]) -> HashSet<SharedString> {
        keys.iter().map(|it| it.to_string().into()).collect()
    }

    fn current(list: &MailList) -> &str {
        &list.current().unwrap().key
    }

    #[test]
    fn a_text_that_arrived_is_not_forgotten() {
        let before_it_came = || {
            let mut mail = mail(&["a", "b"]);
            for part in mail.iter_mut().flat_map(|it| &mut it.parts) {
                (part.has_body, part.is_text) = (false, false);
            }
            mail
        };
        let mut list = MailList::new(before_it_came());
        list.fill(|message| {
            if *message.key == *"a" {
                (message.parts[0].has_body, message.parts[0].is_text) = (true, true);
            }
        });
        let bodies = |list: &MailList| -> Vec<_> {
            let parts = list.rows().flat_map(|it| &it.parts);
            parts.map(|it| (it.has_body, it.is_text)).collect()
        };
        list.replace(before_it_came());
        assert_eq!(bodies(&list), [(true, true), (false, false)]);
        let asked = ["a", "b"].map(|key| SharedString::from(key.to_owned()));
        list.refresh(&HashSet::from(asked), before_it_came());
        assert_eq!(bodies(&list), [(true, true), (false, false)]);
    }

    #[test]
    fn stays_on_a_conversation_when_others_come_and_go() {
        let mut list = MailList::new(mail(&["a", "b", "c", "d"]));
        list.go_to(2);
        assert!(list.replace(mail(&["new", "a", "b", "c", "d"])));
        assert_eq!((current(&list), list.at()), ("c", 3));
        assert!(list.replace(mail(&["c", "d"])));
        assert_eq!((current(&list), list.at()), ("c", 0));
    }

    #[test]
    fn the_next_one_takes_the_place_of_one_that_leaves() {
        let mut list = MailList::new(mail(&["a", "b", "c", "d"]));
        list.go_to(1);
        // One arrives above at the same time.
        assert!(!list.replace(mail(&["new", "a", "c", "d"])));
        assert_eq!(current(&list), "c");
        assert!(!list.replace(mail(&["new", "a"])));
        assert_eq!(current(&list), "a");
        assert!(!list.replace(vec![]));
        assert!(list.current().is_none() && list.at() == 0);
        assert!(!list.replace(mail(&["b"])));
        assert_eq!(current(&list), "b");
    }

    #[test]
    fn what_is_done_has_no_row_until_it_is_put_back() {
        let mut list = MailList::new(mail(&["a", "b", "c", "d"]));
        list.go_to(1);
        let before = list.find(&these(&["a", "b"]));
        let ((), stays) = list.change(&these(&["a", "b"]), |messages| {
            for message in messages {
                message.done = true;
            }
        });
        assert!(!stays);
        assert_eq!((keys(&list), current(&list)), (vec!["c", "d"], "c"));
        // As when it was read again since.
        list.replace(mail(&["c", "d"]));
        list.put_back(before);
        assert_eq!(
            (keys(&list), current(&list)),
            (vec!["a", "b", "c", "d"], "c")
        );
        assert!(list.show("b") && current(&list) == "b");
        assert!(!list.show("gone") && current(&list) == "b");
    }

    #[test]
    fn a_split_shows_its_own_and_another_place_shows_all() {
        let mut list = MailList::new(mail(&["a", "b1", "c", "d1"]));
        assert_eq!(keys(&list), ["a", "c"]);
        list.show_split(1);
        assert_eq!(keys(&list), ["b1", "d1"]);
        list.set_aside();
        assert!(list.is_away() && list.is_empty() && list.inbox().len() == 4);
        list.start(mail(&["x", "b1"]));
        assert_eq!(keys(&list), ["x", "b1"]);
        // A search in there, which must not take the place of the inbox.
        list.set_aside();
        assert_eq!(list.inbox().len(), 4);
        list.replace_aside(mail(&["b1"]));
        list.bring_back();
        assert_eq!(keys(&list), ["b1"]);
        assert!(!list.is_away());
        assert!(list.replace(mail(&["b1", "a"])));
        assert!(list.show("a") && list.split() == 0);
    }

    #[test]
    fn results_that_came_in_since_the_question_stay() {
        let mut list = MailList::default();
        list.set_aside();
        list.start(mail(&["a", "b"]));
        let asked = these(&["a", "b"]);
        assert_eq!(list.add(mail(&["b", "late"])), 1);
        list.go_to(2);
        assert!(list.refresh(&asked, mail(&["b"])));
        assert_eq!((keys(&list), current(&list)), (vec!["b", "late"], "late"));
    }

    #[test]
    fn notices_what_makes_an_older_answer_wrong() {
        let mut messages = mail(&["a", "b"]);
        messages[0].unread = true;
        messages[0].parts[0].unread = true;
        let mut list = MailList::new(messages);
        let version = list.version();
        assert!(list.mark_read("b").is_empty());
        assert_eq!(list.version(), version);
        assert_eq!(list.mark_read("a"), ["m-a"]);
        assert!(!list.current().unwrap().unread);
        assert_ne!(list.version(), version);
    }

    #[test]
    fn a_range_grows_and_shrinks_and_leaves_the_rest_alone() {
        let mut list = MailList::new(mail(&["a", "b", "c", "d", "e", "f"]));
        list.toggle(0);
        list.go_to(2);
        list.extend(true);
        list.extend(true);
        assert_eq!(selected(&list), ["a", "c", "d", "e"]);
        list.extend(false);
        assert_eq!(selected(&list), ["a", "c", "d"]);
        list.toggle(2);
        assert_eq!(selected(&list), ["a", "d"]);
        // With ⇧ and the mouse, from there.
        list.select_to(4);
        assert_eq!(selected(&list), ["a", "c", "d", "e"]);
        list.select_to(1);
        assert_eq!(selected(&list), ["a", "b", "c", "d"]);
    }

    #[test]
    fn drops_what_left_the_list_and_what_got_new_mail() {
        let mut messages = mail(&["a", "b", "c", "d", "e"]);
        let mut list = MailList::new(messages.clone());
        list.select_where(|_| true);
        messages.remove(1);
        // An older message was only not here yet, but a newer one is news.
        messages[1] = message("c", &["old", "m-c"]);
        messages[2] = message("d", &["m-d", "new"]);
        messages.extend(mail(&["f"]));
        list.replace(messages);
        assert_eq!(selected(&list), ["a", "c", "e"]);
        list.replace(vec![]);
        assert_eq!(list.selected(), 0);
    }
}
