//! What is in the toolbar at the top of the window, as in Apple's apps: what the list shows, and the
//! buttons for it. macOS draws it, see `bar`.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    Mail,
    bar::{Button, Did, Shown, Tool},
    command::Command,
    compose::Act,
    glass::symbol,
    keys,
    lens::{Scene, press_key},
    settings,
    sidebar::icon_of_split,
    theme::{Layout, Look, Typeset as _, px},
    tokens::{size, text},
};

/// Says what a button does when the mouse stays on it, and which key does the same.
struct Tip {
    name: SharedString,
    key: SharedString,
    look: Look,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let colors = self.look.colors;
        div()
            .mt(px(6.))
            .flex()
            .gap(px(8.))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(6.))
            .bg(colors.ground)
            .border_1()
            .border_color(colors.line)
            .shadow_md()
            .font_family(text::FAMILY)
            .set(text::SMALL)
            .text_color(colors.text)
            .child(self.name.clone())
            .when(!self.key.is_empty(), |this| {
                this.child(div().text_color(colors.muted).child(self.key.clone()))
            })
    }
}

pub fn tip(
    name: impl Into<SharedString>,
    key: &'static str,
    look: Look,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let name = name.into();
    move |_, cx| {
        let (name, key) = (name.clone(), keys::sign(key));
        cx.new(|_| Tip { name, key, look }).into()
    }
}

impl Mail {
    /// The sidebar is there, and the rest of the window begins after it.
    pub fn has_rail(&self, layout: Layout, cx: &App) -> bool {
        layout == Layout::Wide && !self.is_fresh() && settings::get(cx).sidebar
    }

    /// Nobody has signed in yet, or there is no mail to do anything with.
    fn is_fresh(&self) -> bool {
        matches!(
            self.scene(),
            Scene::SignIn | Scene::WaitingForBrowser | Scene::Stuck { .. }
        )
    }

    /// Makes the toolbar fit what the window shows.
    pub fn show_bar(&mut self, layout: Layout, cx: &mut Context<Self>) {
        let Some(bar) = self.bar.clone() else { return };
        let new = self.describe_bar(layout, cx);
        if new == self.bar_shown {
            return;
        }
        self.bar_shown = new.clone();
        // macOS may call back into GPUI, which is busy as long as this frame is made.
        cx.spawn(async move |_, _| bar.show(new)).detach();
    }

    fn describe_bar(&self, layout: Layout, cx: &App) -> Shown {
        let settings = settings::get(cx);
        let dark = settings.appearance.dark();
        if self.is_fresh() {
            return Shown {
                title: "Lens".into(),
                dark,
                ..Shown::default()
            };
        }
        let rail = self
            .has_rail(layout, cx)
            .then(|| f32::from(px(size::RAIL_W)));
        // The buttons stay where they are while something else is over the columns.
        let list = self.beside.map(|_| f32::from(px(size::LIST_W)));
        let list = list.map(|width| rail.unwrap_or_default() + width);
        let answer = vec![Tool::Reply, Tool::ReplyAll, Tool::Forward];
        let change = vec![Tool::Done, Tool::Trash, Tool::Spam];
        let mark = vec![Tool::Label, Tool::Star];
        let (new, more) = (vec![Tool::New], vec![Tool::More]);
        let (list_end, message) = match (list, layout) {
            (Some(_), _) if rail.is_some() => (vec![more], vec![new, answer, change, mark]),
            // Above the list there is only room for the title then.
            (Some(_), _) => (vec![], vec![new, answer, change, mark, more]),
            (None, Layout::Narrow) => (vec![], vec![new, more]),
            (None, _) if !self.reading => (vec![], vec![new, change, mark, more]),
            (None, _) => (vec![], vec![new, answer, change, mark, more]),
        };
        let mut tools: Vec<Tool> = list_end.iter().chain(&message).flatten().copied().collect();
        if layout == Layout::Wide {
            tools.push(Tool::Sidebar);
        }
        if self.goes_back() {
            tools.push(Tool::Back);
        }
        Shown {
            title: self.place().to_string(),
            says: self.title_says().to_string(),
            dividers: [rail, list],
            buttons: tools.into_iter().map(|it| self.button(it)).collect(),
            list: list_end,
            message,
            search: Some(self.search_words(cx).unwrap_or_default().to_string()),
            typing: self.types_search() && self.overlay.is_none(),
            dark,
            tint: None,
        }
    }

    fn button(&self, tool: Tool) -> Button {
        let starred = self.current().is_some_and(|it| it.starred);
        let (icon, name, key) = match tool {
            // Those are in the window for writing.
            Tool::Send | Tool::Attach | Tool::Discard => ("", "", ""),
            Tool::Sidebar => ("sidebar.leading", "Show or Hide the Sidebar", ""),
            Tool::Back => ("chevron.backward", "Back", "Esc"),
            Tool::More => ("ellipsis", "All Commands", "⌘K"),
            Tool::New => ("square.and.pencil", "New Message", "C"),
            Tool::Reply => ("arrowshape.turn.up.left", "Reply", "R"),
            Tool::ReplyAll => ("arrowshape.turn.up.left.2", "Reply to All", "A"),
            Tool::Forward => ("arrowshape.turn.up.right", "Forward", "F"),
            Tool::Done => (self.done_icon(), self.done_name(), "E"),
            Tool::Trash => ("trash", self.trash_name(), "Delete"),
            Tool::Spam => ("xmark.bin", "Mark as Spam", "!"),
            Tool::Label => ("tag", "Label", "L"),
            Tool::Star if starred => ("star.fill", "Remove the Star", "S"),
            Tool::Star => ("star", "Star", "S"),
        };
        let key = match tool {
            Tool::Sidebar => "⌃⌘S".into(),
            _ => keys::sign(key),
        };
        let command = command_of(tool);
        let is_free = command.is_none_or(|it| !it.is_about_mail());
        // Not while words are typed: it would be about something else than what one looks at.
        let can = command.is_some_and(|it| self.can_do(it));
        let has_mail = can && self.current().is_some();
        let has_mail = has_mail && self.overlay.is_none();
        Button {
            tool,
            icon,
            name,
            key,
            works: is_free || has_mail && !self.types_search(),
        }
    }

    /// The user did something in the toolbar.
    pub fn hear_bar(&mut self, did: Did, window: &mut Window, cx: &mut Context<Self>) {
        match did {
            // What it does depends on what there is to leave, like that of the key.
            Did::Press(Tool::Back) => press_key("escape", window, cx),
            Did::Press(tool) => {
                if let Some(command) = command_of(tool) {
                    self.press(command, window, cx);
                }
            }
            Did::Search if self.bar_shown.typing => {}
            Did::Search => {
                self.press(Command::Search, window, cx);
                // Nothing to search in, or something else keeps the keyboard.
                if !self.types_search()
                    && let Some(bar) = self.bar.clone()
                {
                    cx.spawn(async move |_, _| bar.give_keyboard(false))
                        .detach();
                }
            }
            Did::Type(words) => self.type_search(words.into(), window, cx),
            Did::Key(name) => {
                let command = match name {
                    "enter" => Command::Open,
                    "down" => Command::Down,
                    "tab" => Command::AskSearch,
                    _ => Command::Back,
                };
                self.press(command, window, cx);
            }
        }
    }

    /// Whether there is something to leave with Esc, other than a selection.
    fn goes_back(&self) -> bool {
        self.is_away() || self.reading && !self.columns()
    }

    /// How much of the list is selected or unread, or where in it one is.
    fn title_says(&self) -> SharedString {
        self.selection_says()
            .unwrap_or_else(|| match self.is_away() {
                true if self.list.is_empty() => "".into(),
                true => self.count_says(),
                false => match self.unread()[self.list.split()] {
                    0 => "Nothing unread".into(),
                    count => format!("{count} unread").into(),
                },
            })
    }

    /// There is a list of the inbox, and nothing over it.
    pub fn shows_splits(&self) -> bool {
        let covered = self.search.is_some();
        let covered = covered || self.is_away() || self.reading && !self.columns();
        !covered && !self.is_fresh()
    }

    /// The splits above the list, when there is no sidebar for them. The current one says its name.
    pub fn render_split_tabs(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let next = self.next_splits().next();
        let names = self.mailbox.splits();
        let tabs = (0..names.len()).map(|ix| {
            let active = ix == self.list.split();
            let color = if active {
                colors.on_accent
            } else {
                colors.text_soft
            };
            div()
                .id(names[ix])
                .flex()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .h(px(30.))
                .rounded_full()
                .role(Role::Button)
                .aria_label(names[ix])
                .cursor_pointer()
                .when(active, |this| {
                    this.flex_1()
                        .bg(colors.accent)
                        .text_color(color)
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!active, |this| {
                    this.flex_none()
                        .w(px(56.))
                        .bg(colors.fill())
                        .hover(move |style| style.bg(colors.fill_hover()))
                })
                .child(symbol(icon_of_split(names[ix]), 14., 22., color))
                .when(active, |this| this.child(names[ix]))
                .tooltip(tip(
                    names[ix],
                    if Some(ix) == next { "Tab" } else { "" },
                    look,
                ))
                .on_click(cx.listener(move |this, _, _, cx| this.show_split(ix, cx)))
        });
        div()
            .flex_none()
            .w_full()
            .max_w(px(440.))
            .px(px(12.))
            .pb(px(8.))
            .flex()
            .gap(px(6.))
            .text_size(px(13.))
            .children(tabs)
    }
}

fn command_of(tool: Tool) -> Option<Command> {
    Some(match tool {
        Tool::Back | Tool::Send | Tool::Attach | Tool::Discard => return None,
        Tool::Sidebar => Command::Sidebar,
        Tool::More => Command::More,
        Tool::New => Command::Write(Act::New),
        Tool::Reply => Command::Write(Act::Reply),
        Tool::ReplyAll => Command::Write(Act::ReplyAll),
        Tool::Forward => Command::Write(Act::Forward),
        Tool::Done => Command::Done,
        Tool::Trash => Command::Trash,
        Tool::Spam => Command::Spam,
        Tool::Label => Command::Label,
        Tool::Star => Command::Star,
    })
}
