//! Writes what the window shows into a file, again and again, for `wander` in `verify-lens`: a program
//! that presses keys at random has to know what came of each. Only in builds with the driver.

use std::{path::PathBuf, time::Duration};

use gpui_kit::*;
use serde_json::{Value, json};

use crate::{
    Mail,
    command::Kind,
    lens::Scene,
    mailbox::{Kept, Message},
    settings,
};

const EVERY: Duration = Duration::from_millis(30);

fn row(message: &Message) -> Value {
    json!({
        "key": &*message.key,
        "people": &*message.people,
        "subject": &*message.subject,
        "unread": message.unread,
        "starred": message.starred,
        "muted": message.muted,
        "done": message.done,
        "labels": message.labels.iter().map(|it| &**it).collect::<Vec<_>>(),
        "parts": message.parts.len(),
        "inbox": message.kept == Kept::Inbox,
    })
}

impl Mail {
    fn report(&self, beat: u64, width: Pixels, cx: &App) -> Value {
        let overlay = self.overlay.as_ref().map(|overlay| {
            json!({
                "kind": match overlay.kind {
                    Kind::Commands => "commands",
                    Kind::Keys => "keys",
                    Kind::Labels => "labels",
                    Kind::Places => "places",
                    Kind::Files => "files",
                    Kind::Brief => "brief",
                },
                "typed": overlay.input.read(cx).value().as_ref(),
                "names": self.entry_names(cx),
                "highlighted": self.highlighted(cx).is_some(),
            })
        });
        let scene = match self.scene() {
            Scene::Message => "message",
            Scene::Empty => "empty",
            Scene::Getting => "getting",
            Scene::FirstSync { .. } => "first sync",
            Scene::SignIn => "sign in",
            Scene::WaitingForBrowser => "browser",
            Scene::Stuck { .. } => "stuck",
        };
        let last = self.last.as_ref().map(|it| it.summary.to_string());
        let said = self.failure.as_ref().or(self.desk.news.as_ref());
        let said = said.map(ToString::to_string).or(last.clone());
        let asked = self.unsubscribing.said.as_ref();
        json!({
            "beat": beat,
            "scene": scene,
            "place": &*self.place(),
            "inbox_split": (!self.is_away()).then(|| self.list.split()),
            "search": self.search_words(cx).map(|it| it.to_string()),
            "types_search": self.types_search(),
            "looked": self.has_looked(),
            "rows": self.list.rows().map(row).collect::<Vec<_>>(),
            "at": self.list.at(),
            "selected": self.selected_rows().map(|it| it.key.to_string()).collect::<Vec<_>>(),
            "count_selected": self.list.selected(),
            "reading": self.reading,
            "shows_message": self.shows_message(),
            "columns": self.columns(),
            "page_shown": self.page_shown,
            "right_page": self.current().is_none_or(|current| {
                self.loaded.as_ref().is_some_and(|(page, _)| *page == *current.page_key())
            }),
            "has_body": self.current().is_some_and(Message::has_body),
            "waits": self.waiting.as_ref().map(|it| it.1.elapsed().as_secs_f32()),
            "overlay": overlay,
            "brief": self.brief_says(),
            "said": self.slip.is_some().then_some(said).flatten(),
            "unsubscribe": asked.map(|it| it.0.to_string()),
            "asks": self.unsubscribing.is_asking() || self.files.is_asking(),
            "files_say": self.files.says().map(ToString::to_string),
            "letters": self.links.has_letters(),
            "going": self.is_going(),
            "can_undo": last,
            "writing": self.is_writing(),
            "letter": self.letter_draft(cx).map(|it| json!({
                "to": it.to, "cc": it.cc, "bcc": it.bcc, "subject": it.subject, "body": it.body,
            })),
            "sees_current": self.sees_current(self.row_layout(width)),
            "settings": settings::get(cx).written(),
            "unread": self.unread(),
            "first_sync": self.first_sync,
            "always_images": self.always_images,
        })
    }
}

/// `asks` takes addresses as if another app wanted Lens to open them. They come from a file beside the
/// report, because macOS would only ask the installed Lens.
pub fn start_if_requested(
    mail: &Entity<Mail>,
    window: AnyWindowHandle,
    asks: async_channel::Sender<Vec<String>>,
    cx: &mut App,
) {
    let Some(file) = std::env::var_os("MAIL_REPORT").map(PathBuf::from) else {
        return;
    };
    let mail = mail.downgrade();
    cx.spawn(async move |cx| {
        let new = file.with_extension("new");
        let open = file.with_file_name("open");
        for beat in 0.. {
            if let Ok(address) = std::fs::read_to_string(&open) {
                let _ = std::fs::remove_file(&open);
                let _ = asks.try_send(vec![address.trim().to_owned()]);
            }
            let report = window.update(cx, |_, window, cx| {
                let width = window.viewport_size().width;
                mail.read_with(cx, |mail, cx| mail.report(beat, width, cx))
            });
            let Ok(Ok(report)) = report else { return };
            // In one step, so that nobody reads half of it.
            if std::fs::write(&new, report.to_string()).is_ok() {
                let _ = std::fs::rename(&new, &file);
            }
            cx.background_executor().timer(EVERY).await;
        }
    })
    .detach();
}
