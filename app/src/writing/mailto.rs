//! Addresses that begin with `mailto:`, which other apps hand to the mail app. Anyone can put one in a
//! web page, so what it says is only a proposal: it opens as a new mail, and nothing is sent.

use gpui_kit::{AnyWindowHandle, App, Application, Context, Entity, Window};

use crate::Mail;

/// The app, passing on the addresses that it is asked to open. The one that started it comes before
/// there is a window, so they wait until `listen`.
pub fn application(opened: async_channel::Sender<Vec<String>>) -> Application {
    let app = gpui_kit::application();
    app.on_open_urls(move |urls| {
        let _ = opened.try_send(urls);
    });
    app
}

pub fn listen(
    addresses: async_channel::Receiver<Vec<String>>,
    window: AnyWindowHandle,
    mail: Entity<Mail>,
    cx: &App,
) {
    cx.spawn(async move |cx| {
        while let Ok(urls) = addresses.recv().await {
            let _ = window.update(cx, |_, window, cx| {
                mail.update(cx, |mail, cx| mail.open_addresses(&urls, window, cx));
            });
        }
    })
    .detach();
}

impl Mail {
    /// Another app asked for these addresses.
    fn open_addresses(&mut self, urls: &[String], window: &mut Window, cx: &mut Context<Self>) {
        cx.activate(true);
        for url in urls {
            if self.write_to(url, window, cx) {
                return;
            }
        }
        if !self.mailbox.can_change() {
            self.say("Sign in first to write mail".into(), cx);
        }
    }
}
