//! The settings, in the place of the list. Each row says what it means and has its values, for the
//! mouse and for the arrows.

use std::path::Path;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail_core::{Helper, Status};

use crate::{
    Mail,
    command::{Choice as Chosen, Command, Entry},
    lens::mark_current,
    links::logs_opens,
    mac, menu,
    replies::short,
    settings::{
        self, Accent, Appearance, Choice, Columns, Effort, HelperChoice, Notices, Settings,
        Suggest, TextSize,
    },
    theme::{self, Layout, Look, Typeset as _, px},
    tokens::{size, text},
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

const VALUE_KEYS: &[(&str, &str)] = &[
    ("Up Down", "Choose"),
    ("Left Right", "Change"),
    ("Esc", "Close"),
];
const BUTTON_KEYS: &[(&str, &str)] = &[("Up Down", "Choose"), ("Enter", "Press"), ("Esc", "Close")];

/// How a setting is changed.
enum Control {
    /// One of these, which is the one at this place now, if one was chosen.
    Values(Vec<SharedString>, Option<usize>),
    /// Pressing it does something. With what the list says beside the name.
    Button(&'static str, SharedString),
}

struct Row {
    item: Item,
    group: &'static str,
    name: &'static str,
    control: Control,
    about: SharedString,
}

fn values<T: Choice>(value: T) -> Control {
    let names = T::names().into_iter().map(Into::into);
    Control::Values(names.collect(), Some(value.place()))
}

fn either(names: [&'static str; 2], on: bool) -> Control {
    Control::Values(names.map(Into::into).into(), Some(on.into()))
}

/// The value at a place, or one step from the current one, around the end.
fn picked<T: Choice>(place: usize) -> T {
    T::ALL[place % T::ALL.len()].0
}

impl Row {
    fn value(&self) -> SharedString {
        match &self.control {
            Control::Values(names, Some(at)) => names[*at].clone(),
            Control::Values(..) => "Not chosen".into(),
            Control::Button(_, value) => value.clone(),
        }
    }
}

impl Mail {
    /// Only settings that do something here.
    fn setting_rows(&self, cx: &App) -> Vec<Row> {
        let settings = settings::get(cx);
        let mut rows = vec![];
        let mut add = |group, item, name, control, about: &str| {
            rows.push(Row {
                item,
                group,
                name,
                control,
                about: about.to_owned().into(),
            });
        };
        let look = "Look";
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
            values(settings.accent),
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
            "Privacy",
            Item::Images,
            "Images from the web",
            either(["Ask", "Always show"], self.always_images),
            "They tell the sender that you opened the message. Asking keeps that from them.",
        );
        let new = "New mail";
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
                "Allowed by macOS",
                Control::Button("Open System Settings", "No".into()),
                "macOS does not let Lens show notifications or a number on its icon.",
            );
        }
        add(
            new,
            Item::Badge,
            "Number on the Dock icon",
            either(["Off", "On"], settings.badge),
            "How many conversations in Primary are unread.",
        );
        let replies = "Help from AI";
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
            "Claude or Codex",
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
                Control::Button("Check again", state.into()),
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
                    Control::Values(logins.iter().map(|it| short(it)).collect(), at),
                    &about,
                );
            }
            add(
                replies,
                Item::OtherLogin,
                "Login in another folder",
                Control::Button("Choose a folder", "".into()),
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
                Control::Values(names, at),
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
                Control::Button("Choose a file", program.map_or("Not found".into(), short)),
                &format!("Lens finds {name} by itself where it is usually installed."),
            );
        }
        let asked = self.overlay.as_ref().is_some_and(|it| it.asked);
        match self.mailbox.status() {
            // Sample mail has no account.
            None => {}
            Some(Status::SignedOut { .. } | Status::WaitingForBrowser) => add(
                "Account",
                Item::Account,
                "Account",
                Control::Button("Sign in with Google", "Signed out".into()),
                "Your browser opens for Google's own page.",
            ),
            Some(_) => add(
                "Account",
                Item::Account,
                "Account",
                Control::Button(
                    if asked { "Yes, sign out" } else { "Sign out" },
                    self.mailbox.account().into(),
                ),
                match (asked, self.mailbox.has_unsent()) {
                    (false, _) => {
                        "Deletes the mail on this Mac, and none at Gmail. These settings stay."
                    }
                    (true, false) => "Really delete the mail on this Mac? Press Enter again.",
                    (true, true) => {
                        "Changes that Gmail does not have yet will be lost. Press Enter again."
                    }
                },
            ),
        }
        if let Some((name, is_this)) = &self.mail_app {
            let about = match is_this {
                true => "Email links in other apps come to Lens. Another mail app can change that.",
                false => "Opens email links from other apps. macOS asks you first.",
            };
            add(
                "This Mac",
                Item::MailApp,
                "Default mail app",
                Control::Button(
                    if *is_this {
                        "It is Lens"
                    } else {
                        "Make it Lens"
                    },
                    name.clone().into(),
                ),
                about,
            );
        }
        add(
            "This Mac",
            Item::Log,
            "Log of errors",
            Control::Button("Show log", "".into()),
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

    pub fn setting_entries(&self, cx: &App) -> Vec<Entry> {
        let rows = self.setting_rows(cx).into_iter();
        let entry = |row: Row| Entry {
            group: row.group,
            name: row.name.into(),
            shortcut: "".into(),
            checked: false,
            note: String::new(),
            choice: Chosen::Setting(row.item),
        };
        rows.map(entry).collect()
    }

    fn highlighted_item(&self, cx: &App) -> Option<Item> {
        match self.highlighted(cx)? {
            Chosen::Setting(item) => Some(item),
            _ => None,
        }
    }

    fn highlighted_setting(&self, cx: &App) -> Option<Row> {
        let item = self.highlighted_item(cx)?;
        self.setting_rows(cx)
            .into_iter()
            .find(|row| row.item == item)
    }

    pub fn setting_keys(&self, cx: &App) -> &'static [(&'static str, &'static str)] {
        match self.highlighted_setting(cx).map(|row| row.control) {
            Some(Control::Button(..)) => BUTTON_KEYS,
            _ => VALUE_KEYS,
        }
    }

    /// For the left arrow.
    pub fn previous_value(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.highlighted_setting(cx)
            && matches!(row.control, Control::Values(..))
        {
            self.next_value(row.item, false, window, cx);
        }
    }

    /// For the right arrow, which presses no button.
    pub fn following_value(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.highlighted_setting(cx)
            && matches!(row.control, Control::Values(..))
        {
            self.next_value(row.item, true, window, cx);
        }
    }

    pub fn next_value(
        &mut self,
        item: Item,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.setting_rows(cx);
        let Some(row) = rows.iter().find(|row| row.item == item) else {
            return;
        };
        let place = match &row.control {
            Control::Values(names, _) if names.is_empty() => return,
            Control::Values(_, None) => 0,
            Control::Values(names, Some(at)) if forward => (at + 1) % names.len(),
            Control::Values(names, Some(at)) => (at + names.len() - 1) % names.len(),
            Control::Button(..) => 0,
        };
        self.set_value(item, place, window, cx);
    }

    fn set_value(&mut self, item: Item, place: usize, window: &mut Window, cx: &mut Context<Self>) {
        let on = place == 1;
        match item {
            Item::Appearance => {
                settings::change(cx, |it| it.appearance = picked::<Appearance>(place));
                theme::follow(window.appearance(), cx);
                let page = self.webview.read(cx);
                let _ = page.set_theme(theme::webview_theme(cx));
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
                settings::change(cx, |it| it.suggest = picked::<Suggest>(place));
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

    /// Signing out takes two presses, because it deletes something.
    fn press_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.mailbox.signed_out() {
            self.close_overlay(window, cx);
            return self.run(Command::SignIn, window, cx);
        }
        let Some(overlay) = &mut self.overlay else {
            return;
        };
        if !std::mem::replace(&mut overlay.asked, true) {
            return;
        }
        self.close_overlay(window, cx);
        // The question was asked here, with the same warning.
        self.sign_out_asked = Some(Instant::now());
        self.run(Command::SignOut, window, cx);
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
        let page = self.webview.read(cx);
        let _ = page.set_zoom(Settings::page_scale(cx).into());
    }

    /// What a setting can be, to click on.
    fn render_control(&self, row: &Row, at: usize, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let item = row.item;
        let button = |ix: usize, name: SharedString, on: bool| {
            div()
                .id(("value", ix))
                .flex_none()
                .px(px(10.))
                .py(px(3.))
                .rounded(px(size::RADIUS_BUTTON))
                .when(on, |this| {
                    this.bg(colors.accent).text_color(colors.on_accent)
                })
                .when(!on, |this| {
                    this.bg(colors.fill())
                        .hover(move |style| style.bg(colors.fill_hover()))
                })
                .cursor_pointer()
                .set(text::BUTTON)
                .when(item == Item::Accent, |this| {
                    let own = theme::accent_of(picked(ix), cx);
                    let dot = div().size(px(10.)).rounded_full();
                    this.flex().items_center().gap(px(6.)).child(dot.bg(if on {
                        colors.on_accent
                    } else {
                        own
                    }))
                })
                .child(name.clone())
                .aria_label(name)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.highlight_setting(item, cx);
                    this.set_value(item, ix, window, cx);
                }))
        };
        let controls = match &row.control {
            Control::Values(names, chosen) => div()
                .id(("values", at))
                .role(Role::RadioGroup)
                .aria_label(row.name)
                .children(names.iter().enumerate().map(|(ix, name)| {
                    let on = Some(ix) == *chosen;
                    let toggled = if on { Toggled::True } else { Toggled::False };
                    button(ix, name.clone(), on)
                        .role(Role::RadioButton)
                        .aria_toggled(toggled)
                })),
            Control::Button(name, says) => div()
                .id(("press", at))
                .items_center()
                .when(!says.is_empty(), |this| {
                    let says = div().min_w_0().truncate().child(says.clone());
                    this.child(says.text_color(colors.muted))
                })
                .child(button(0, SharedString::from(*name), false).role(Role::Button)),
        };
        let wide = look.layout != Layout::Narrow;
        let controls = controls.flex().flex_wrap().gap(px(6.));
        div().child(controls.when(wide, Styled::justify_end))
    }

    fn highlight_setting(&mut self, item: Item, cx: &App) {
        let rows = self.setting_rows(cx);
        if let Some(at) = rows.iter().position(|row| row.item == item) {
            self.highlight(at, cx);
        }
    }

    /// All of them, each with what it can be.
    pub fn render_settings(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Look { colors, layout } = look;
        let Some(overlay) = &self.overlay else {
            return div().into_any_element();
        };
        let highlighted = self.highlighted_item(cx);
        let narrow = layout == Layout::Narrow;
        let mut group = "";
        let rows = self.setting_rows(cx);
        let groups: Vec<_> = rows.iter().map(|row| row.group).collect();
        let rows: Vec<_> = rows
            .into_iter()
            .enumerate()
            .map(|(ix, row)| {
                let first = std::mem::replace(&mut group, row.group) != row.group;
                let value = row.value();
                let item = row.item;
                let highlighted = highlighted == Some(item);
                let last = groups.get(ix + 1) != Some(&row.group);
                // Those that belong together are on one card.
                let round = px(12.);
                let line = div()
                    .relative()
                    .py(px(10.))
                    .px(px(16.))
                    .bg(colors.hover)
                    .when(first, |this| this.rounded_t(round))
                    .when(last, |this| this.rounded_b(round))
                    .when(!first, |this| {
                        let line = div().absolute().top_0().left(px(16.)).right(px(16.));
                        this.child(line.h(gpui_kit::px(1.)).bg(colors.line))
                    })
                    .when(highlighted, |this| this.child(mark_current(&colors)));
                let place = div()
                    .id(("setting", ix))
                    .flex_none()
                    .w_full()
                    .max_w(px(820.))
                    .pl(px(if narrow { 12. } else { 20. }))
                    .pr(px(if narrow { 12. } else { 20. }))
                    .when(last, |this| this.pb(px(14.)))
                    .role(Role::ListBoxOption)
                    .aria_label(match value.is_empty() {
                        true => row.name.into(),
                        false => format!("{}, {value}", row.name),
                    })
                    .aria_description(row.about.clone())
                    .aria_selected(highlighted)
                    .when(highlighted, Stateful::aria_active_descendant)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.highlight_setting(item, cx);
                        cx.notify();
                    }));
                let about = div()
                    .set(text::META)
                    .line_height(px(18.))
                    .text_color(colors.muted)
                    .child(row.about.clone());
                let about = (!row.about.is_empty()).then_some(about);
                let name = div().font_weight(FontWeight::SEMIBOLD).child(row.name);
                let group = div()
                    .px(px(16.))
                    .pb(px(5.))
                    .set(text::SECTION)
                    .text_color(colors.muted)
                    .child(row.group);
                let place = place.when(first, |this| this.child(group));
                let control = self.render_control(&row, ix, look, cx);
                if narrow {
                    let line = line.child(name).children(about);
                    return place.child(line.child(control.mt(px(8.))));
                }
                place.child(
                    line.flex()
                        .items_center()
                        .gap(px(24.))
                        .child(div().flex_1().min_w_0().child(name).children(about))
                        .child(control.flex_none().max_w(relative(0.64))),
                )
            })
            .collect();
        let title = div()
            .flex_none()
            .px(px(24.))
            .pt(px(16.))
            .pb(px(8.))
            .set(text::SPLIT)
            .child("Settings");
        let list = div()
            .id("settings")
            .role(Role::ListBox)
            .aria_label("Settings")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&overlay.scroll)
            .children(rows);
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(title)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .vertical_scrollbar(&overlay.scroll),
            )
            .into_any_element()
    }
}

impl Settings {
    /// How much larger than usual messages are shown.
    pub fn page_scale(cx: &App) -> f32 {
        settings::get(cx).message_text.of_messages()
    }
}
