//! What there is to set, and what happens when it is. The window for it is in `panel`.

use std::{path::Path, rc::Rc, time::Instant};

use gpui_kit::*;
use mail_core::{Helper, Status};

use crate::{
    Mail, accent,
    command::Command,
    links::logs_opens,
    mac, menu,
    panel::{Ask, Control, Page, Panel, Row},
    replies::short,
    settings::{
        self, Accent, Appearance, Choice, Columns, Effort, HelperChoice, Notices, Settings,
        Suggest, TextSize,
    },
    theme,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    Appearance,
    Accent,
    Columns,
    Text,
    MessageText,
    Images,
    Notices,
    /// macOS itself does not let Lens announce anything.
    Allow,
    Badge,
    Suggest,
    /// Whether the one that suggests works.
    Helper,
    Login,
    OtherLogin,
    Model,
    Effort,
    Program,
    Account,
    MailApp,
    Log,
}

fn values<T: Choice>(value: T) -> Control {
    let names = T::names().into_iter().map(Into::into);
    several(names.collect(), Some(value.place()))
}

fn several(names: Vec<SharedString>, at: Option<usize>) -> Control {
    let colors = vec![];
    Control::Values { names, at, colors }
}

fn button(name: &'static str, says: impl Into<SharedString>) -> Control {
    let says = says.into();
    Control::Button {
        name,
        says,
        ask: None,
    }
}

/// The value at a place.
fn picked<T: Choice>(place: usize) -> T {
    T::ALL[place % T::ALL.len()].0
}

impl Mail {
    /// Only settings that do something here.
    fn setting_rows(&self, cx: &App) -> Vec<Row> {
        let settings = settings::get(cx);
        let mut rows = vec![];
        let mut add = |page, item, name, control, about: &str| {
            rows.push(Row {
                item,
                page,
                name,
                control,
                about: about.to_owned().into(),
            });
        };
        let look = Page::Look;
        add(
            look,
            Item::Appearance,
            "Appearance",
            values(settings.appearance),
            "System follows your Mac. Mail that senders designed stays as they made it.",
        );
        add(
            look,
            Item::Accent,
            "Accent",
            Control::Values {
                names: Accent::names().into_iter().map(Into::into).collect(),
                at: Some(settings.accent.place()),
                colors: Accent::ALL.iter().map(|it| accent::spot(it.0)).collect(),
            },
            "For what is current and what you can press. The whole window takes a little of it.",
        );
        add(
            look,
            Item::Columns,
            "Layout",
            values(settings.columns),
            "Three columns show the message beside the list. In a small window there is one at a time.",
        );
        add(
            look,
            Item::Text,
            "Text size",
            values(settings.text),
            "The list and all else around a message.",
        );
        add(
            look,
            Item::MessageText,
            "Text size of messages",
            values(settings.message_text),
            "The text of messages, together with their pictures.",
        );
        add(
            Page::General,
            Item::Images,
            "Images",
            Control::Check("Always download images from the web", self.always_images),
            "They tell the sender that you opened the message. Otherwise Lens asks each time.",
        );
        let new = Page::General;
        add(
            new,
            Item::Notices,
            "Notifications",
            values(settings.notices),
            "Primary leaves out the other tabs, such as Promotions.",
        );
        if self.notifications_off {
            add(
                new,
                Item::Allow,
                "",
                button("Open System Settings…", ""),
                "macOS does not let Lens show notifications or a number on its icon.",
            );
        }
        add(
            new,
            Item::Badge,
            "Dock icon",
            Control::Check("Show the number of unread conversations", settings.badge),
            "Those in Primary.",
        );
        let replies = Page::Ai;
        let helper = settings.suggest.helper();
        let promise = match helper {
            None => {
                "Suggests replies, sums mail up and understands searches in your own words, with the Claude or Codex on this Mac. Off asks nobody.".into()
            }
            Some(helper) => format!(
                "R, A and B send the conversation to {}, and Tab in a search only its words. Nothing else does. It uses your own login.",
                helper.company()
            ),
        };
        add(
            replies,
            Item::Suggest,
            "Get help from",
            values(settings.suggest),
            &promise,
        );
        if let Some(helper) = helper {
            let choice = settings.helper(helper);
            let name = helper.name();
            let (state, about) = self.assistant.state(settings);
            add(
                replies,
                Item::Helper,
                match helper {
                    Helper::Claude => "Claude on this Mac",
                    Helper::Codex => "Codex on this Mac",
                },
                button("Check Again", state),
                &about,
            );
            let logins = self.assistant.logins();
            if !logins.is_empty() {
                let at = match &choice.login {
                    Some(chosen) => logins.iter().position(|it| it == Path::new(chosen)),
                    None => (logins.len() == 1).then_some(0),
                };
                let about = match self.assistant.who() {
                    Some(who) => format!("{who}."),
                    None => format!("The folders where {name} keeps its logins."),
                };
                add(
                    replies,
                    Item::Login,
                    "Login",
                    several(logins.iter().map(|it| short(it)).collect(), at),
                    &about,
                );
            }
            add(
                replies,
                Item::OtherLogin,
                "",
                button("Choose Another Folder…", ""),
                match helper {
                    Helper::Claude => {
                        "The one that CLAUDE_CONFIG_DIR names when you use it in Terminal."
                    }
                    Helper::Codex => "The one that CODEX_HOME names when you use it in Terminal.",
                },
            );
            let (names, at) = self.model_names(helper, choice);
            add(
                replies,
                Item::Model,
                "Model",
                several(names, at),
                match helper {
                    Helper::Claude => {
                        "Always the newest of its kind. Sonnet answers in about 3 seconds."
                    }
                    // Its names need the room.
                    Helper::Codex => "",
                },
            );
            add(
                replies,
                Item::Effort,
                "Effort",
                values(choice.effort),
                "More thinking takes longer and uses more of your plan. Low is enough for most mail.",
            );
            let program = self.assistant.program();
            add(
                replies,
                Item::Program,
                "Program",
                button("Choose…", program.map_or("Not found".into(), short)),
                &format!("Lens finds {name} by itself where it is usually installed."),
            );
        }
        match self.mailbox.status() {
            // Sample mail has no account.
            None => {}
            Some(Status::SignedOut { .. } | Status::WaitingForBrowser) => add(
                Page::Account,
                Item::Account,
                "Gmail",
                button("Sign in with Google…", "Signed out"),
                "Your browser opens for Google's own page.",
            ),
            Some(_) => add(
                Page::Account,
                Item::Account,
                "Gmail",
                Control::Button {
                    name: "Sign Out…",
                    says: self.mailbox.account().into(),
                    ask: Some(Ask {
                        question: "Sign out and delete the mail on this Mac?",
                        about: match self.mailbox.has_unsent() {
                            true => "Changes that Gmail does not have yet will be lost.",
                            false => "Your mail at Gmail stays as it is, and so do these settings.",
                        },
                        yes: "Sign Out",
                    }),
                },
                "Signing out deletes the mail on this Mac, and none at Gmail.",
            ),
        }
        if let Some((name, is_this)) = &self.mail_app {
            let about = match is_this {
                true => "Email links in other apps come to Lens. Another mail app can change that.",
                false => "Opens email links from other apps. macOS asks you first.",
            };
            add(
                Page::General,
                Item::MailApp,
                "Default email app",
                match is_this {
                    true => several(vec!["Lens".into()], Some(0)),
                    false => button("Use Lens…", name.clone()),
                },
                about,
            );
        }
        add(
            Page::General,
            Item::Log,
            "Errors",
            button("Show Log in Finder", ""),
            "A small file on this Mac, with nothing from your mail in it. Nobody gets it.",
        );
        rows
    }

    /// The models to choose from, and the place of the chosen one.
    fn model_names(
        &self,
        helper: Helper,
        choice: &HelperChoice,
    ) -> (Vec<SharedString>, Option<usize>) {
        let models = self.model_ids(helper, choice);
        let at = models.iter().position(|it| it.0 == choice.model);
        // The one that is used when nobody chose.
        let usual = || {
            models
                .iter()
                .position(|it| it.0.as_deref() == Some("sonnet"))
        };
        let at = at.or_else(usual);
        (models.into_iter().map(|it| it.1).collect(), at)
    }

    fn model_ids(
        &self,
        helper: Helper,
        choice: &HelperChoice,
    ) -> Vec<(Option<String>, SharedString)> {
        let known = self.assistant.models().iter();
        let automatic = (helper == Helper::Codex).then(|| (None, "Automatic".into()));
        let mut models: Vec<_> = automatic
            .into_iter()
            .chain(known.map(|(id, name)| (Some(id.clone()), name.clone())))
            .collect();
        if let Some(chosen) = &choice.model
            && !models.iter().any(|it| it.0.as_ref() == Some(chosen))
        {
            models.push((Some(chosen.clone()), chosen.clone().into()));
        }
        models
    }

    /// Changes how the helper that suggests is run.
    fn change_helper(&mut self, change: impl FnOnce(&mut HelperChoice), cx: &mut Context<Self>) {
        if let Some(helper) = settings::get(cx).suggest.helper() {
            settings::change(cx, |it| change(it.helper_mut(helper)));
        }
    }

    fn set_value(&mut self, item: Item, place: usize, window: &mut Window, cx: &mut Context<Self>) {
        let on = place == 1;
        match item {
            Item::Appearance => {
                settings::change(cx, |it| it.appearance = picked::<Appearance>(place));
                theme::follow(window.appearance(), cx);
                if let Some(page) = self.page(cx) {
                    let _ = page.set_theme(theme::webview_theme(cx));
                }
                self.match_page_background(cx);
            }
            Item::Accent => {
                settings::change(cx, |it| it.accent = picked::<Accent>(place));
                theme::follow(window.appearance(), cx);
                self.match_page_background(cx);
                // Its colors are written into it.
                self.load_page(cx);
            }
            Item::Columns => {
                settings::change(cx, |it| it.columns = picked::<Columns>(place));
            }
            Item::Text => {
                settings::change(cx, |it| it.text = picked::<TextSize>(place));
                theme::set_scale(cx);
            }
            Item::MessageText => {
                settings::change(cx, |it| it.message_text = picked::<TextSize>(place));
                self.zoom_page(cx);
            }
            Item::Images if on != self.always_images => self.switch_images(cx),
            Item::Images => {}
            Item::Notices => settings::change(cx, |it| it.notices = picked::<Notices>(place)),
            Item::Allow => self.run(Command::Notifications, window, cx),
            // The count follows on its own, see `notify`.
            Item::Badge => settings::change(cx, |it| it.badge = on),
            Item::Suggest => {
                let before = settings::get(cx).suggest;
                settings::change(cx, |it| it.suggest = picked::<Suggest>(place));
                if settings::get(cx).suggest != before {
                    self.stop_helpers();
                }
                self.look_for_helper(cx);
            }
            Item::Helper => self.look_for_helper(cx),
            Item::Login => {
                let login = self.assistant.logins().get(place);
                if let Some(login) = login.and_then(|it| it.to_str()).map(str::to_owned) {
                    self.change_helper(|it| it.login = Some(login), cx);
                    self.look_for_helper(cx);
                }
            }
            Item::OtherLogin => self.choose_for_helper(true, |it, path| it.login = Some(path), cx),
            Item::Model => {
                let settings = settings::get(cx);
                if let Some(helper) = settings.suggest.helper() {
                    let models = self.model_ids(helper, settings.helper(helper));
                    if let Some((model, _)) = models.into_iter().nth(place) {
                        self.change_helper(|it| it.model = model, cx);
                    }
                }
            }
            Item::Effort => self.change_helper(|it| it.effort = picked::<Effort>(place), cx),
            Item::Program => self.choose_for_helper(false, |it, path| it.program = Some(path), cx),
            Item::Account => return self.press_account(window, cx),
            Item::MailApp => self.become_mail_app(cx),
            Item::Log => menu::show_log(cx),
        }
        cx.notify();
    }

    /// The window asks before it signs out.
    fn press_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mailbox.signed_out() {
            return self.run(Command::SignIn, window, cx);
        }
        self.sign_out_asked = Some(Instant::now());
        self.run(Command::SignOut, window, cx);
        cx.notify();
    }

    /// Opens the window with the settings, or brings it to the front.
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.look_for_helper(cx);
        if self.panel.is_none() {
            let (did, changes) = async_channel::unbounded();
            self.panel = Panel::new(did).map(Rc::new);
            // Not the window they were opened from: one for writing closes, and the settings stay.
            let home = self.home;
            cx.spawn(async move |mail, cx| {
                while let Ok((item, place)) = changes.recv().await {
                    let set = home.update(cx, |_, window, cx| {
                        mail.update(cx, |mail, cx| mail.set_value(item, place, window, cx))
                    });
                    if !matches!(set, Ok(Ok(()))) {
                        return;
                    }
                }
            })
            .detach();
        }
        self.show_settings(true, cx);
    }

    /// Something that the window shows may be different now.
    pub fn refresh_settings(&self, cx: &Context<Self>) {
        if self.panel.as_ref().is_some_and(|it| it.is_open()) {
            self.show_settings(false, cx);
        }
    }

    fn show_settings(&self, open: bool, cx: &Context<Self>) {
        let Some(panel) = self.panel.clone() else {
            return;
        };
        let rows = self.setting_rows(cx);
        let dark = settings::get(cx).appearance.dark();
        // macOS may call back into GPUI, which is busy now.
        cx.spawn(async move |_, _| {
            panel.show(rows, dark);
            if open {
                panel.open();
            }
        })
        .detach();
    }

    /// macOS asks the user, and may be told no.
    fn become_mail_app(&mut self, cx: &mut Context<Self>) {
        if matches!(self.mail_app, Some((_, true))) {
            return;
        }
        if logs_opens() {
            println!("open default mail app");
            return;
        }
        let answer = cx.register_url_scheme("mailto");
        cx.spawn(async move |mail, cx| {
            let _ = answer.await;
            let _ = mail.update(cx, Mail::look_for_mail_app);
        })
        .detach();
    }

    /// Only an app bundle can be one, so there is nothing to say without.
    pub fn look_for_mail_app(&mut self, cx: &mut Context<Self>) {
        self.mail_app = mac::bundle_id().and_then(|_| mac::mail_app());
        cx.notify();
    }

    pub fn zoom_page(&self, cx: &App) {
        if let Some(page) = self.page(cx) {
            let _ = page.set_zoom(Settings::page_scale(cx).into());
        }
    }
}

impl Settings {
    /// How much larger than usual messages are shown.
    pub fn page_scale(cx: &App) -> f32 {
        settings::get(cx).message_text.of_messages()
    }
}
