//! System notifications for new mail, and the number on the Dock icon. Notifications need an app
//! bundle, so `cargo run` shows none.

use std::collections::HashSet;

use gpui_kit::*;
use mail_core::{Act, NewMail};

use crate::{
    Mail, mac,
    settings::{self, Notices},
};

/// More than this at once, such as after a flight, becomes a single notification.
const SEPARATE: usize = 3;
const SUMMARY: &str = "new-mail";
const ARCHIVE: &str = "archive";
const READ: &str = "read";

/// What the user sees outside the window.
#[derive(Default)]
pub struct Outside {
    /// The messages with a notification of their own that may still be there.
    announced: HashSet<String>,
    /// All that was told in this run. Mail that turns out to be in the primary tab comes twice.
    told: HashSet<String>,
    badge: usize,
}

impl Outside {
    /// These were told in the last run.
    fn are_there(&mut self, tags: impl Iterator<Item = String>) {
        for tag in tags {
            self.told.insert(tag.clone());
            self.announced.insert(tag);
        }
    }
}

fn show(tag: &str, title: String, body: String, actions: &[(&str, &str)], cx: &App) {
    if crate::links::logs_opens() {
        println!("notify {tag}");
    }
    let action = |&(id, label): &(&str, &str)| SystemNotificationAction {
        id: id.to_owned().into(),
        label: label.to_owned().into(),
    };
    cx.show_system_notification(SystemNotification {
        tag: tag.to_owned().into(),
        title: title.into(),
        body: body.into(),
        actions: actions.iter().map(action).collect(),
    });
}

/// The first notification makes macOS ask for permission and is lost meanwhile, so that
/// should not be an email.
pub fn introduce(cx: &App) {
    mac::ask_for_notifications();
    if settings::get(cx).notices != Notices::Off {
        show(
            SUMMARY,
            "You're signed in".into(),
            "New mail will show up here.".into(),
            &[],
            cx,
        );
    }
}

/// Whether to say something about mail in this split, as it is by now.
fn is_wanted(notices: Notices, split: usize, unread: bool, listed: bool) -> bool {
    let chosen = match notices {
        Notices::Off => false,
        Notices::Primary => split == 0,
        Notices::All => true,
    };
    chosen && unread && listed
}

fn senders(new: &[&NewMail]) -> String {
    let mut senders: Vec<&str> = vec![];
    for mail in new.iter().rev() {
        if !senders.contains(&mail.sender.as_str()) {
            senders.push(&mail.sender);
        }
    }
    senders.truncate(SEPARATE);
    senders.join(", ")
}

impl Mail {
    pub fn announce(&mut self, new: &[NewMail], cx: &App) {
        let notices = settings::get(cx).notices;
        let new = new
            .iter()
            .filter(|new| !self.outside.told.contains(&new.id) && self.is_news(&new.id, notices));
        let new: Vec<_> = new.collect();
        self.outside
            .told
            .extend(new.iter().map(|new| new.id.clone()));
        if new.len() > SEPARATE {
            let title = format!("{} new messages", new.len());
            return show(SUMMARY, title, format!("From {}", senders(&new)), &[], cx);
        }
        for mail in new {
            self.outside.announced.insert(mail.id.clone());
            show(
                &mail.id,
                mail.sender.clone(),
                format!("{}\n{}", mail.subject, mail.snippet),
                &[(ARCHIVE, "Archive"), (READ, "Mark as read")],
                cx,
            );
        }
    }

    /// Asks the store: it may have been read on a phone, or here, since it was found.
    fn is_news(&self, id: &str, notices: Notices) -> bool {
        let arrived = self.mailbox.arrived(id);
        arrived.is_some_and(|(message, listed)| {
            let mut parts = message.parts.iter();
            let unread = parts.any(|part| part.key == *id && part.unread);
            is_wanted(notices, message.split, unread, listed)
        })
    }

    /// Runs after everything that may have changed the mail, also while the window is hidden. The
    /// number on the icon is right again, and notifications about read or archived mail go.
    pub fn show_outside(&mut self, cx: &App) {
        let badge = match settings::get(cx).badge {
            true => self.unread().first().copied().unwrap_or_default(),
            false => 0,
        };
        if std::mem::replace(&mut self.outside.badge, badge) != badge {
            if badge > 0 && self.mailbox.status().is_some() {
                // Without this macOS shows no number. It asks the user only once, ever.
                mac::ask_for_notifications();
            }
            mac::set_badge(badge);
        }
        if self.outside.announced.is_empty() {
            return;
        }
        let inbox = self.inbox().iter().filter(|message| !message.done);
        let parts = inbox.flat_map(|message| &message.parts);
        let unread = parts.filter(|part| part.unread).map(|part| &*part.key);
        let unread: HashSet<&str> = unread.collect();
        let announced = self.outside.announced.iter();
        // The list is read in the background, so new mail is in the store before it is there.
        let settled =
            announced.filter(|id| !unread.contains(id.as_str()) && !self.is_news(id, Notices::All));
        for id in settled.cloned().collect::<Vec<_>>() {
            self.outside.announced.remove(&id);
            if crate::links::logs_opens() {
                println!("withdraw {id}");
            }
            cx.dismiss_system_notification(&id).detach();
        }
    }

    /// Those from the last run may be about mail that was read since.
    pub fn find_announced(&self, cx: &mut Context<Self>) {
        // Sample mail announces nothing.
        if self.mailbox.status().is_none() {
            return;
        }
        let (send, answer) = async_channel::bounded(1);
        mac::ask_for_delivered(move |tags| {
            let _ = send.try_send(tags);
        });
        cx.spawn(async move |mail, cx| {
            let Ok(tags) = answer.recv().await else {
                return;
            };
            let _ = mail.update(cx, |mail, cx| {
                let tags = tags.into_iter().filter(|tag| tag != SUMMARY);
                mail.outside.are_there(tags);
                cx.notify();
            });
        })
        .detach();
    }

    /// Someone clicked a notification, or one of its buttons.
    fn answer_notification(
        &mut self,
        response: &SystemNotificationResponse,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let act = match response.action_id.as_deref() {
            None => {
                cx.activate(true);
                if *response.tag != *SUMMARY {
                    self.open_by_key(&response.tag, window, cx);
                }
                return;
            }
            Some(ARCHIVE) => Act::Archive,
            Some(READ) => Act::Unread(false),
            Some(_) => return,
        };
        // The window stays as it is, and where it is.
        self.act_on_message(&response.tag, act, cx);
    }

    /// Changes the conversation of this message, whatever the window shows now.
    fn act_on_message(&mut self, id: &str, act: Act, cx: &mut Context<Self>) {
        let summary = match act {
            Act::Archive => "Done",
            _ => "Marked read",
        };
        let message = self.list.with_part(id).map(|it| it.key.clone());
        let row = message.as_ref().and_then(|key| self.list.row_of(key));
        if let (Some(key), Some(row)) = (message, row) {
            if self.reading && row == self.list.at() && act == Act::Archive {
                // Otherwise the next message would open, and count as read without being seen.
                self.close_message(cx);
            }
            return self.change(vec![key], act, summary.into(), cx);
        }
        // In another split, or behind the results of a search.
        let Some((mut message, _)) = self.mailbox.arrived(id) else {
            return;
        };
        let key = [message.key.clone()];
        match self.mailbox.change(&key, &mut [&mut message], &act) {
            Ok(_) => {
                self.list.touch();
                self.reload(cx);
            }
            Err(error) => self.say(error.to_string().into(), cx),
        }
    }
}

/// Hears about clicks from the start. The one that started the app comes before there is a window, so
/// they wait until `answer_clicks`.
pub fn listen(cx: &App) -> async_channel::Receiver<SystemNotificationResponse> {
    let (send, clicks) = async_channel::unbounded();
    cx.on_system_notification_response(move |response, _| {
        let _ = send.try_send(response);
    });
    clicks
}

pub fn answer_clicks(
    clicks: async_channel::Receiver<SystemNotificationResponse>,
    window: AnyWindowHandle,
    mail: Entity<Mail>,
    cx: &App,
) {
    cx.spawn(async move |cx| {
        while let Ok(response) = clicks.recv().await {
            let _ = window.update(cx, |_, window, cx| {
                mail.update(cx, |mail, cx| {
                    mail.answer_notification(&response, window, cx);
                });
            });
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use mail_core::NewMail;

    use super::{Outside, is_wanted, senders};
    use crate::settings::Notices;

    #[test]
    fn announces_only_what_was_chosen_and_is_still_new() {
        let split = |notices, split| is_wanted(notices, split, true, true);
        assert!(split(Notices::All, 0) && split(Notices::All, 2));
        assert!(split(Notices::Primary, 0) && !split(Notices::Primary, 2));
        assert!(!split(Notices::Off, 0));
        // Read, or archived, on a phone in the meantime.
        assert!(!is_wanted(Notices::All, 0, false, true));
        assert!(!is_wanted(Notices::All, 0, true, false));
    }

    #[test]
    fn what_the_last_run_told_is_not_told_again() {
        let mut outside = Outside::default();
        outside.are_there(["m1".to_owned()].into_iter());
        assert!(outside.told.contains("m1") && outside.announced.contains("m1"));
    }

    #[test]
    fn many_at_once_are_named_once() {
        let new = |sender: &str| NewMail {
            id: String::new(),
            sender: sender.into(),
            subject: String::new(),
            snippet: String::new(),
        };
        let all = ["Di", "Cy", "Bo", "Ann", "Bo", "Ann"].map(new);
        assert_eq!(senders(&all.iter().collect::<Vec<_>>()), "Ann, Bo, Cy");
    }
}
