//! System notifications for new mail. They need an app bundle, so `cargo run` shows none.

use gpui_kit::*;
use mail_core::NewMail;

use crate::Mail;

/// More than this at once, such as after a flight, becomes a single notification.
const SEPARATE: usize = 3;
const SUMMARY: &str = "new-mail";

fn show(tag: &str, title: String, body: String, cx: &App) {
    cx.show_system_notification(SystemNotification {
        tag: tag.to_owned().into(),
        title: title.into(),
        body: body.into(),
        actions: vec![],
    });
}

/// The first notification makes macOS ask for permission and is lost meanwhile, so that
/// should not be an email.
pub fn introduce(cx: &App) {
    show(
        SUMMARY,
        "You're signed in".into(),
        "New mail will show up here.".into(),
        cx,
    );
}

pub fn new_mail(new: &[NewMail], cx: &App) {
    if new.len() <= SEPARATE {
        for mail in new {
            show(
                &mail.id,
                mail.sender.clone(),
                format!("{}\n{}", mail.subject, mail.snippet),
                cx,
            );
        }
        return;
    }
    let mut senders: Vec<&str> = vec![];
    for mail in new.iter().rev() {
        if !senders.contains(&mail.sender.as_str()) {
            senders.push(&mail.sender);
        }
    }
    senders.truncate(SEPARATE);
    show(
        SUMMARY,
        format!("{} new messages", new.len()),
        format!("From {}", senders.join(", ")),
        cx,
    );
}

/// Opens the message whose notification was clicked.
pub fn open_on_click(window: AnyWindowHandle, mail: Entity<Mail>, cx: &App) {
    cx.on_system_notification_response(move |response, cx| {
        cx.activate(true);
        let _ = window.update(cx, |_, window, cx| {
            mail.update(cx, |mail, cx| mail.open_by_key(&response.tag, window, cx))
        });
    });
}
