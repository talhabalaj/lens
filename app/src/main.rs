extern crate gpui_kit as gpui;

mod list;
mod look;
mod macos;
mod reading;
mod samples;
mod window;
mod writing;

#[cfg(test)]
#[path = "../../mail-core/src/hostile.rs"]
mod hostile;
mod log;
mod mailbox;
mod settings;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_webview::WebView;

// So that a file is `crate::files` everywhere, whatever folder it is in.
use list::{mail_list, places, search, selection};
use look::{accent, loading, motion, theme, tokens};
use macos::{bar, glass, mac, notify, panel};
use reading::{brief, email_view, files, links, unsubscribe};
use samples::{fixtures, selftest};
use window::{command, keys, lens, menu, settings_view, sidebar, toolbar};
use writing::{compose, letter, mailto, replies};

use command::{Command, Overlay};
use compose::{Act as WriteAct, Desk};
use email_view::{Gate, LoadLog, Page};
use files::{Act as FileAct, Files};
use links::Links;
use mac::Pointer;
use mail_core::{Act, Place};
use mail_list::MailList;
use mailbox::{Mailbox, Message};
use motion::Motion;
use selection::conversations;
use settings::Columns;
use theme::{Layout, Look, Typeset as _, colors};
use tokens::{size, text, time};
use unsubscribe::Unsubscribing;

actions!(
    mail,
    [
        SelectNext,
        SelectPrevious,
        Up,
        Down,
        First,
        Last,
        Open,
        Back,
        Done,
        Trash,
        Spam,
        Star,
        Unread,
        Label,
        Mute,
        Unsubscribe,
        Select,
        SelectDown,
        SelectUp,
        SelectAll,
        SelectSender,
        Undo,
        ShowCommands,
        ShowKeys,
        ShowSettings,
        ShowSidebar,
        Search,
        Go,
        Sync,
        SignIn,
        ScrollDown,
        ScrollUp,
        Unfold,
        ShowImages,
        AlwaysImages,
        LetterLinks,
        ShowFiles,
        OpenFile,
        SaveFile,
        SaveFileIn,
        NextSplit,
        PreviousSplit,
        OverlayNext,
        OverlayPrevious,
        OverlayConfirm,
        OverlayClose,
        Hide,
        Quit,
        Reply,
        ReplyAll,
        Forward,
        NewMail,
        SendMail,
        AttachFile,
        DetachFile,
        DiscardDraft,
        CloseDraft,
        NextField,
        PreviousField,
        ShowCopies,
        SwitchSender,
        NextSuggestion,
        PreviousSuggestion,
        AcceptSuggestion,
        TakeOffer,
        NextOffer,
        PreviousOffer,
        SumUp,
        CopyFact,
        AskSearch
    ]
);

/// Enough for the window to be on the screen.
const FIRST_PICTURE: Duration = Duration::from_millis(10);
/// How soon signing out again means yes.
const SIGN_OUT_AGAIN: Duration = Duration::from_secs(60);

/// What the last change did, and the conversations as they were before.
struct Change {
    summary: SharedString,
    /// The subject, or how many there were.
    about: SharedString,
    /// Those in the list, each with its place there.
    before: Vec<(usize, Message)>,
    /// The same in the inbox, when this was done to sample mail in another list.
    inbox: Vec<Message>,
    /// `None` for sample mail, where `before` is enough.
    undo: Option<mail_core::Undo>,
}

struct Mail {
    mailbox: Mailbox,
    list: MailList,
    scroller: UniformListScrollHandle,
    hovered: Option<usize>,
    motion: Option<Motion>,
    /// How much of that motion is left in this frame, see `Motion::left`.
    travel: f32,
    /// The message that is not here yet, and since when one looks at it.
    waiting: Option<(SharedString, Instant)>,
    /// The keys are about the open message, and not about the list.
    reading: bool,
    /// How there is room for the message beside the list, if it goes there. See `Mail::columns`.
    beside: Option<Layout>,
    /// How large the window was in the last frame, and how the rows were laid out.
    shape: Option<(Size<Pixels>, Layout)>,
    /// The first download goes on, and nobody has begun to read yet.
    first_sync: bool,
    /// Nobody has chosen a conversation since the mail began to arrive, so the newest is current.
    untouched: bool,
    overlay: Option<Overlay>,
    /// The list shows what this found, and not the inbox.
    search: Option<search::Search>,
    /// The list shows this place, and not the inbox. A search goes on top of it.
    elsewhere: Option<places::Elsewhere>,
    lists: places::Lists,
    /// Waits for whoever moves through the list to stop at a message.
    stopping: Option<Task<()>>,
    /// Waits for them to have read a message beside the list.
    staying: Option<Task<()>>,
    last: Option<Change>,
    /// The mail that the user writes.
    desk: Desk,
    /// Who suggests replies, for the settings.
    assistant: replies::Assistant,
    /// Runs while the row below the list tells what the last change did.
    slip: Option<Task<()>>,
    /// Shown there instead, when a change did not work out.
    failure: Option<SharedString>,
    unsubscribing: Unsubscribing,
    /// When signing out was last held back, to ask whether it was meant.
    sign_out_asked: Option<Instant>,
    notifications_off: bool,
    /// The app that opens email addresses, and whether that is Lens.
    mail_app: Option<(String, bool)>,
    outside: notify::Outside,
    /// Someone can see the window, so what it shows counts as read.
    seen: bool,
    /// The window with the list. The one for writing shows `Mail` too.
    home: AnyWindowHandle,
    focus: FocusHandle,
    sidebar: Option<glass::Sidebar>,
    /// Under the commands, and under what the app says.
    panel_glass: Option<glass::Sheet>,
    slip_glass: Option<glass::Sheet>,
    /// What covers the ends of the list.
    covered: lens::Covered,
    bar: Option<Rc<bar::Bar>>,
    /// What the toolbar was last told to show.
    bar_shown: bar::Shown,
    /// The window with the settings, once somebody opened it.
    panel: Option<Rc<panel::Panel>>,
    /// Comes after the first picture of the window.
    webview: Option<Entity<WebView>>,
    gate: Gate,
    links: Links,
    files: Files,
    /// What a helper made of a conversation.
    brief: Option<brief::Briefing>,
    page_shown: bool,
    /// The conversations whose images the user asked for.
    with_images: HashSet<SharedString>,
    always_images: bool,
    /// The current conversation refers to images on the web.
    has_images: bool,
    /// The key of the conversation in the webview, and how many messages it had.
    loaded: Option<(SharedString, usize)>,
    /// How many of these had their text by then.
    loaded_texts: usize,
    /// Who the open message went to and what is attached, or who wrote and when.
    details: (SharedString, SharedString),
    loads: Rc<RefCell<LoadLog>>,
    positions: async_channel::Sender<String>,
    _page_loads: Task<()>,
    _pointer: Task<()>,
    _scrolling: [Task<()>; 2],
    _appearance: Subscription,
    _activation: Subscription,
}

impl Mail {
    fn new(window: &mut Window, cx: &mut App) -> Entity<Self> {
        theme::follow(window.appearance(), cx);
        cx.new(|cx| {
            let mut mailbox = mailbox::open(cx);
            let loads = Rc::new(RefCell::new(LoadLog::default()));
            let (page_loaded, page_loads) = async_channel::unbounded();
            let gate = Gate::default();
            let files = Files::new(mailbox.opened());
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            let appearance = cx.observe_window_appearance(window, |this: &mut Self, window, cx| {
                theme::follow(window.appearance(), cx);
                this.match_page_background(cx);
                cx.notify();
            });
            // People change the setting in another app, so look again whenever this one is back.
            let activation = cx.observe_window_activation(window, |this: &mut Self, window, cx| {
                this.seen = window.is_window_active();
                if this.seen {
                    this.check_notifications(cx);
                    this.look_for_mail_app(cx);
                    // What came into the open conversation while nobody was looking.
                    if this.reading {
                        this.mark_read();
                    }
                }
            });
            let (points, pointer) = async_channel::unbounded();
            let (positions, scrolling) = Self::follow_scrolling(points, window, cx);
            let page_loads = cx.spawn(async move |mail, cx| {
                while let Ok(finished) = page_loads.recv().await {
                    if mail
                        .update(cx, |mail, cx| mail.fit_page(finished, cx))
                        .is_err()
                    {
                        return;
                    }
                }
            });
            // The choice was kept with the mail once.
            if settings::get(cx).images.is_none() && mailbox.shows_images() {
                settings::change(cx, |it| it.images = Some(true));
            }
            // Whatever changes the mail also has the window drawn again.
            cx.observe_self(|this: &mut Self, cx| this.show_outside(cx))
                .detach();
            let desk = Desk::new(&mailbox, window, cx);
            let sidebar = glass::Sidebar::new(window, cx);
            let bar = Self::make_bar(window, cx);
            let mut this = Self {
                desk,
                list: MailList::new(mailbox.messages()),
                with_images: HashSet::new(),
                always_images: settings::get(cx).images.unwrap_or(false),
                has_images: false,
                mailbox,
                reading: false,
                beside: None,
                shape: None,
                scroller: UniformListScrollHandle::new(),
                hovered: None,
                motion: None,
                travel: 0.,
                waiting: None,
                first_sync: false,
                untouched: false,
                overlay: None,
                search: None,
                elsewhere: None,
                lists: places::Lists::default(),
                stopping: None,
                staying: None,
                last: None,
                slip: None,
                failure: None,
                assistant: replies::Assistant::default(),
                unsubscribing: Unsubscribing::default(),
                sign_out_asked: None,
                notifications_off: false,
                mail_app: None,
                outside: Default::default(),
                seen: true,
                home: window.window_handle(),
                focus,
                sidebar,
                panel_glass: glass::Sheet::new(window),
                slip_glass: glass::Sheet::new(window),
                covered: lens::Covered::default(),
                bar,
                bar_shown: bar::Shown::default(),
                panel: None,
                webview: None,
                gate,
                links: Links::default(),
                files,
                brief: None,
                page_shown: false,
                loaded: None,
                loaded_texts: 0,
                details: Default::default(),
                loads,
                positions,
                _page_loads: page_loads,
                _pointer: links::follow_pointer(pointer, cx),
                _scrolling: scrolling,
                _appearance: appearance,
                _activation: activation,
            };
            this.show_split(0, cx);
            this.find_announced(cx);
            this.desk_changed(cx);
            this.check_notifications(cx);
            // macOS takes longer to make a web view than everything else together, so the list is
            // on the screen first.
            cx.spawn_in(window, async move |mail, cx| {
                cx.background_executor().timer(FIRST_PICTURE).await;
                let _ = update_here(&mail, cx, |mail, window, cx| {
                    mail.make_page(page_loaded, window, cx);
                    mail.look_for_mail_app(cx);
                });
            })
            .detach();
            this
        })
    }

    /// Makes the view for the text of mails, and shows the current one in it.
    fn make_page(
        &mut self,
        page_loaded: async_channel::Sender<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (sources, loads, gate) = (
            self.mailbox.sources(),
            self.loads.clone(),
            self.gate.clone(),
        );
        let shown = self.page_shown;
        self.webview = Some(cx.new(|cx| {
            let loaded = move |finished| {
                let _ = page_loaded.try_send(finished);
            };
            let view = email_view::build(sources, loads, gate, loaded, window, cx)
                .expect("failed to create the email webview");
            let _ = view.set_visible(shown);
            let _ = view.set_theme(theme::webview_theme(cx));
            let _ = view.set_zoom(settings::Settings::page_scale(cx).into());
            view
        }));
        self.load_page(cx);
        cx.notify();
    }

    /// Nothing right after the start.
    fn page<'a>(&self, cx: &'a App) -> Option<&'a WebView> {
        self.webview.as_ref().map(|page| page.read(cx))
    }

    fn run_in_page(&self, script: &str, cx: &App) {
        if let Some(page) = self.page(cx) {
            let _ = page.raw().evaluate_script(script);
        }
    }

    fn check_notifications(&self, cx: &mut Context<Self>) {
        let (send, answer) = async_channel::bounded(1);
        mac::ask_if_notifications_are_off(move |off| {
            let _ = send.try_send(off);
        });
        cx.spawn(async move |mail, cx| {
            if let Ok(off) = answer.recv().await {
                let _ = mail.update(cx, |mail, cx| {
                    mail.notifications_off = off;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Asks the page where it is after anything that may have scrolled it. Its own scripts are
    /// off, so it cannot tell.
    fn follow_scrolling(
        points: async_channel::Sender<Pointer>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (async_channel::Sender<String>, [Task<()>; 2]) {
        let (moved, moves) = async_channel::bounded(1);
        mac::watch_input(move |pointer| {
            // Only moving over the page scrolls nothing.
            if !matches!(pointer, Some(Pointer::Over(_))) {
                let _ = moved.try_send(());
            }
            if let Some(pointer) = pointer {
                let _ = points.try_send(pointer);
            }
        });
        let ask = cx.spawn(async move |mail, cx| {
            while moves.recv().await.is_ok() {
                for _ in 0..2 {
                    if mail.update(cx, |mail, cx| mail.ask_selected(cx)).is_err() {
                        return;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(120))
                        .await;
                }
            }
        });
        let (send, answers) = async_channel::unbounded::<String>();
        let receive = cx.spawn_in(window, async move |mail, cx| {
            while let Ok(answer) = answers.recv().await {
                let heard = update_here(&mail, cx, |mail, window, cx| {
                    mail.receive_selected(&answer, window, cx);
                });
                if heard.is_err() {
                    return;
                }
            }
        });
        (send, [ask, receive])
    }

    fn ask_selected(&self, cx: &App) {
        if !self.page_shown {
            return;
        }
        let Some(page) = self.page(cx) else {
            return;
        };
        let send = self.positions.clone();
        let tell = move |answer| {
            let _ = send.try_send(answer);
        };
        let _ = page
            .raw()
            .evaluate_script_with_callback(&email_view::selected(), tell);
    }

    fn receive_selected(&mut self, answer: &str, window: &mut Window, cx: &mut Context<Self>) {
        let answer = answer.trim_matches('"');
        // A click in the page takes the keyboard there. It is only of use to copy something.
        if answer.ends_with("false")
            && let Some(page) = self.page(cx)
        {
            let _ = page.raw().focus_parent();
            if page.focus_handle(cx).is_focused(window) {
                self.focus.focus(window, cx);
            }
        }
    }

    /// The frames of a conversation cannot size themselves.
    fn fit_page(&self, finished: bool, cx: &App) {
        if matches!(self.loaded, Some((_, parts)) if parts > 1) {
            let script = match finished {
                true => email_view::fit_frames(),
                false => email_view::follow_frames(),
            };
            self.run_in_page(&script, cx);
            // The key may have come before the page.
            let message = self.current();
            if finished && message.is_some_and(|it| self.shows_images(it)) {
                self.run_in_page(&email_view::show_images(), cx);
            }
        }
    }

    fn in_page(&self, script: &str, cx: &App) {
        if self.page_shown && self.in_conversation() {
            self.run_in_page(&email_view::in_conversation(script), cx);
            self.ask_selected(cx);
        }
    }

    fn in_conversation(&self) -> bool {
        self.current().is_some_and(Message::is_conversation)
    }

    /// Moves between mail in the list. In open mail it scrolls, and in a conversation it also goes
    /// on to the next message.
    fn arrow(&mut self, down: bool, cx: &mut Context<Self>) {
        if !self.reading {
            self.step(down, cx);
        } else if self.in_conversation() {
            let script = if down {
                email_view::DOWN
            } else {
                email_view::UP
            };
            self.in_page(script, cx);
        } else {
            let by = if down { 80 } else { -80 };
            self.scroll(&format!("scrollBy(0, {by})"), cx);
        }
    }

    /// By almost a screen.
    fn scroll_page(&self, direction: f32, cx: &App) {
        self.scroll(
            &format!("scrollBy(0, {direction} * Math.max(innerHeight - 60, 40))"),
            cx,
        );
    }

    fn scroll(&self, script: &str, cx: &App) {
        if self.page_shown {
            self.run_in_page(script, cx);
            self.ask_selected(cx);
        }
    }

    fn current(&self) -> Option<&Message> {
        self.list.current()
    }

    fn show_split(&mut self, split: usize, cx: &mut Context<Self>) {
        self.end_search(cx);
        self.leave_place(cx);
        self.stop_going(cx);
        self.motion = None;
        self.list.show_split(split);
        self.close_message(cx);
        self.arrive(cx);
    }

    /// Shows the mailbox as it is now, staying on the same message.
    fn reload(&mut self, cx: &mut Context<Self>) {
        if !self.mailbox.has_mail() {
            // Signed out.
            self.forget_lists();
        }
        if self.search.is_some() {
            return self.refresh_results(cx);
        }
        if self.elsewhere.is_some() && !self.mailbox.has_mail() {
            return self.show_split(0, cx);
        }
        self.refresh_label_list(cx);
        self.read_again(cx);
    }

    /// The list is a new one. Whether it still has the current conversation, see `MailList::replace`.
    fn stay(&mut self, stays: bool, cx: &mut Context<Self>) {
        if stays {
            // There may be more messages in the conversation now.
            self.load_current(cx);
            if self.reading && self.seen {
                self.mark_read();
            }
            cx.notify();
        } else {
            // Someone read or archived it elsewhere: back to the list, at the same place.
            let first_sync = self.first_sync;
            self.close_message(cx);
            self.arrive(cx);
            self.first_sync = first_sync;
        }
    }

    /// To the next or the previous conversation.
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let row = match (self.first_sync, forward) {
            (true, _) => 0,
            (_, true) => self.list.at() + 1,
            (_, false) => self.list.at().saturating_sub(1),
        };
        self.move_to(row, cx);
    }

    /// Selects a row of the same list, showing which way the mail went.
    fn move_to(&mut self, row: usize, cx: &mut Context<Self>) {
        self.untouched = false;
        let before = self.list.at();
        self.list.go_to(row);
        let row = self.list.at();
        if row != before && self.reading {
            self.start_motion(row > before);
        }
        self.arrive(cx);
        self.read_if_staying(cx);
    }

    /// Beside the list, a message is open as soon as it is the current one. That alone does not mean
    /// that somebody read it.
    fn read_if_staying(&mut self, cx: &mut Context<Self>) {
        self.staying = None;
        let key = self.current().map(|it| it.key.clone());
        if self.reading || !self.columns() || self.elsewhere() == Some(&Place::Drafts) {
            return;
        }
        self.staying = Some(cx.spawn(async move |mail, cx| {
            let wait = Duration::from_millis(time::STAY);
            cx.background_executor().timer(wait).await;
            let _ = mail.update(cx, |mail, cx| {
                let stayed = mail.current().map(|it| it.key.clone()) == key;
                if stayed && mail.seen && mail.shows_columns() {
                    mail.mark_read();
                    cx.notify();
                }
            });
        }));
    }

    /// A click on a row. Beside the list the message is there already, and the keys stay in the list.
    fn click_row(&mut self, row: usize, cx: &mut Context<Self>) {
        self.move_to(row, cx);
        if self.columns() && self.elsewhere() != Some(&Place::Drafts) {
            self.staying = None;
            self.want_current_bodies();
            self.mark_read();
            cx.notify();
        } else {
            self.open_message(cx);
        }
    }

    fn start_motion(&mut self, forward: bool) {
        // The list beside it shows where the message was.
        if self.columns() {
            return;
        }
        self.motion = Some(Motion::start(forward, self.motion.as_ref()));
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        self.list.go_to(row);
        self.arrive(cx);
    }

    /// Another conversation is the current one. Loads its body right away, so opening it needs no
    /// wait.
    fn arrive(&mut self, cx: &mut Context<Self>) {
        self.first_sync = false;
        self.hovered = None;
        self.unsubscribing
            .leave_unless(self.list.current().map(|it| &it.key));
        let row = self.list.at();
        self.scroller.scroll_to_item(row, ScrollStrategy::Nearest);
        cx.notify();
        // Also if nothing is left here, because Gmail may have older mail.
        self.near_row(row, true, cx);
        if self.current().is_none() {
            return self.close_message(cx);
        }
        // First, because it unfolds what is unread.
        self.load_current(cx);
        // Also if its page is there from before. The text may be late, or here without this list
        // knowing it.
        self.want_bodies_soon(cx);
        if self.reading {
            self.mark_read();
        }
    }

    /// Puts the current conversation in the webview, unless it is there already.
    fn load_current(&mut self, cx: &mut Context<Self>) {
        let Some(message) = self.current() else {
            return;
        };
        let page: SharedString = message.page_key().into();
        let wanted = Some((page.clone(), message.parts.len()));
        // The page has no way to tell that a text came later.
        let texts = message.parts.iter().filter(|it| it.has_body).count();
        if self.loaded != wanted || self.loaded_texts != texts {
            let same = self.loaded.as_ref().map(|(key, _)| key) == Some(&page);
            if !same {
                self.files.forget();
            }
            self.loaded = wanted;
            self.loaded_texts = texts;
            self.load_page(cx);
            self.load_details();
            self.want_bodies_soon(cx);
        }
    }

    fn shows_images(&self, message: &Message) -> bool {
        self.always_images || self.with_images.contains(&message.key)
    }

    /// The open message has images that are not shown.
    fn hides_images(&self) -> bool {
        let message = self.current();
        self.shows_message() && self.has_images && message.is_some_and(|it| !self.shows_images(it))
    }

    fn show_images(&mut self, cx: &mut Context<Self>) {
        let Some(message) = self.current().filter(|_| self.hides_images()) else {
            return;
        };
        let key = message.key.clone();
        self.with_images.insert(key);
        self.reload_with_images(cx);
    }

    fn reload_with_images(&mut self, cx: &mut Context<Self>) {
        if self.in_conversation() {
            self.gate.allow_images();
            self.run_in_page(&email_view::show_images(), cx);
        } else {
            self.load_page(cx);
        }
        cx.notify();
    }

    fn switch_images(&mut self, cx: &mut Context<Self>) {
        let hidden = self.hides_images();
        self.always_images = !self.always_images;
        let always = self.always_images;
        settings::change(cx, |it| it.images = Some(always));
        if hidden {
            self.reload_with_images(cx);
        }
        cx.notify();
    }

    fn load_details(&mut self) {
        let Some(message) = self.list.current() else {
            return;
        };
        let pages = self.mailbox.pages();
        self.has_images = message.parts.iter().any(|part| {
            let page = Page::Message {
                key: part.key.to_string(),
                images: false,
            };
            !part.is_text && pages(&page).is_some_and(|html| email_view::has_web_images(&html))
        });
        self.files.set(self.mailbox.files(message));
        let (first, second) = self.mailbox.details(message);
        self.details = (first.into(), second.into());
    }

    fn load_page(&mut self, cx: &mut Context<Self>) {
        self.links.forget();
        let Some(message) = self.current() else {
            return;
        };
        let images = self.shows_images(message);
        let page = match &message.parts[..] {
            [part] => Page::Message {
                key: part.key.to_string(),
                images,
            },
            _ => Page::Conversation {
                key: message.page_key(),
                unfold_from: message.unfold_from(),
                images,
            },
        };
        self.show_in_webview(&page, cx);
    }

    fn show_in_webview(&self, page: &Page, cx: &mut Context<Self>) {
        let Some(view) = &self.webview else {
            // `make_page` does it.
            return;
        };
        let url = self.gate.open(page);
        self.match_page_background(cx);
        self.loads.borrow_mut().request(&url);
        view.update(cx, |view, _| view.load_url(&url));
    }

    /// Whoever only passes by does not need the text, and each costs a share of what Gmail allows
    /// in a minute.
    fn want_bodies_soon(&mut self, cx: &mut Context<Self>) {
        if self.reading {
            self.stopping = None;
            return self.want_current_bodies();
        }
        self.stopping = Some(cx.spawn(async move |mail, cx| {
            let wait = Duration::from_millis(time::STOP);
            cx.background_executor().timer(wait).await;
            let _ = mail.update(cx, |mail, _| mail.want_current_bodies());
        }));
    }

    fn want_current_bodies(&self) {
        let Some(message) = self.current() else {
            return;
        };
        let parts = message.parts.iter();
        let missing: Vec<_> = parts
            .filter(|part| !part.has_body)
            .map(|part| part.key.to_string())
            .collect();
        if !missing.is_empty() {
            self.mailbox.want_bodies(missing);
        }
    }

    /// Notes which messages can be read now, and shows the current one if it is among them.
    fn receive_bodies(&mut self, bodies: &[(String, bool)], cx: &mut Context<Self>) {
        let loaded = self.loaded.as_ref().map(|(key, _)| key);
        let mut described = false;
        self.list.fill(|message| {
            let is_loaded = loaded
                .is_some_and(|page| page.starts_with(&*message.key) && *page == message.page_key());
            for part in &mut message.parts {
                let Some((_, html)) = bodies.iter().find(|(id, _)| *part.key == **id) else {
                    continue;
                };
                // Also when only the attachments were missing.
                described |= is_loaded;
                part.has_body = true;
                part.is_text = !html;
            }
        });
        if described {
            self.load_details();
            self.load_current(cx);
        }
        cx.notify();
    }

    fn open_by_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.end_search(cx);
        self.leave_place(cx);
        self.stop_going(cx);
        if self.list.with_part(key).is_none()
            && let Some((message, true)) = self.mailbox.arrived(key)
        {
            // It came in a moment ago, and the list is being read.
            self.list.put_back(vec![(0, message)]);
            self.read_again(cx);
        }
        let found = self.list.with_part(key).map(|it| it.key.clone());
        self.close_overlay(window, cx);
        self.motion = None;
        self.list.clear_selection();
        // In whichever split it is.
        if !found.is_some_and(|key| self.list.show(&key)) {
            self.close_message(cx);
            return self.say("That message is not in the inbox any more".into(), cx);
        }
        self.arrive(cx);
        self.open_message(cx);
    }

    /// The color behind the page while it loads or overscrolls. Sender HTML assumes white.
    fn match_page_background(&self, cx: &App) {
        let colors = colors(cx);
        let color = match self.current() {
            Some(message) if message.is_conversation() => colors.well,
            Some(message) if message.is_text() || !message.has_body() => colors.raised,
            _ => colors.paper,
        }
        .to_rgb();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "colors go from 0 to 1"
        )]
        let byte = |value: f32| (value * 255.).round() as u8;
        let color = (byte(color.r), byte(color.g), byte(color.b), 255);
        if let Some(page) = self.page(cx) {
            let _ = page.raw().set_background_color(color);
        }
    }

    /// Whoever sees the current conversation has read it.
    fn mark_read(&mut self) {
        let Some(key) = self.current().map(|it| it.key.clone()) else {
            return;
        };
        match self.is_away() {
            true => self.mailbox.complete(&key),
            false => self.mailbox.complete_if_left(&key),
        }
        let unread = self.list.mark_read(&key);
        if !unread.is_empty() {
            self.mailbox.mark_read(unread.iter());
        }
    }

    fn open_message(&mut self, cx: &mut Context<Self>) {
        if self.elsewhere() == Some(&Place::Drafts) {
            let current = self.current();
            if let Some(id) = current.and_then(|it| self.desk.draft_id(&it.key)) {
                return self.open_draft_later(id, cx);
            }
        }
        if self.current().is_none() {
            return;
        }
        self.motion = None;
        self.reading = true;
        self.first_sync = false;
        self.want_current_bodies();
        self.mark_read();
        cx.notify();
    }

    fn close_message(&mut self, cx: &mut Context<Self>) {
        self.reading = false;
        cx.notify();
    }

    /// Notes since when the text of the message in view is missing.
    fn note_waiting(&mut self) {
        let current = self.current().filter(|_| self.shows_message());
        let key = current.filter(|it| !it.has_body()).map(|it| it.key.clone());
        if self.waiting.as_ref().map(|(key, _)| key) != key.as_ref() {
            self.waiting = key.map(|key| (key, Instant::now()));
        }
    }

    /// The page shows only with something to show and nothing else in its place.
    fn show_page(&mut self, cx: &mut Context<Self>) {
        if self.shows_message() {
            // A row can also come to be beside the list by itself: as the first result, from Gmail or because
            // those above it left, or as the window gets wider.
            self.load_current(cx);
        }
        let show = self.shows_message() && self.current().is_some_and(Message::has_body);
        if std::mem::replace(&mut self.page_shown, show) != show {
            if let Some(page) = &self.webview {
                page.update(cx, |view, _| if show { view.show() } else { view.hide() });
            }
            if !show {
                self.stop_letters(cx);
                self.links.forget();
            }
        }
    }

    /// Changes these conversations, remembering how to undo all of it at once.
    fn change(
        &mut self,
        keys: Vec<SharedString>,
        act: Act,
        summary: SharedString,
        cx: &mut Context<Self>,
    ) {
        if keys.is_empty() {
            return;
        }
        if matches!(act, Act::Unread(_)) {
            // Whoever says so means it.
            self.staying = None;
        }
        let wanted: HashSet<_> = keys.iter().cloned().collect();
        let before = self.list.find(&wanted);
        // An open message is a read one, so back to the list, as in Gmail.
        let is_current = self.current().is_some_and(|it| wanted.contains(&it.key));
        let closes = self.reading && is_current && act == Act::Unread(true);
        let (mailbox, searches) = (&self.mailbox, self.search.is_some());
        let (changed, stays) = self.list.change(&wanted, |messages| {
            let undo = mailbox.change(&keys, messages, &act)?;
            if searches {
                // A result still matches when it is not in the inbox any more.
                for message in messages {
                    message.done = matches!(act, Act::Trash | Act::Spam);
                }
            }
            Ok::<_, mail_core::Error>(undo)
        });
        let undo = match changed {
            Ok(undo) => undo,
            Err(error) => return self.say(error.to_string().into(), cx),
        };
        let inbox = match self.is_away() {
            true => self.change_inbox(&wanted, &act, cx),
            false => vec![],
        };
        let about = match (&before[..], &act) {
            ([_], Act::Mute(true)) if keys.len() == 1 => "Stays out while Lens runs".into(),
            (_, Act::Mute(true)) => format!("{} stay out while Lens runs", keys.len()).into(),
            ([(_, one)], _) if keys.len() == 1 => one.subject.clone(),
            _ => conversations(keys.len()).into(),
        };
        self.last = Some(Change {
            summary,
            about,
            before,
            inbox,
            undo,
        });
        self.failure = None;
        self.unsubscribing.said = None;
        self.desk.news = None;
        self.show_slip(cx);
        if closes {
            self.close_message(cx);
        }
        // When the current message left, the next one takes its place, so triage can carry on.
        if !stays {
            self.arrive(cx);
            self.read_if_staying(cx);
        }
        cx.notify();
    }

    /// Keeps the row below the list for a message from the app, for a while.
    fn show_slip(&mut self, cx: &mut Context<Self>) {
        self.slip = Some(cx.spawn(async move |mail, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(time::SLIP_VISIBLE))
                .await;
            let _ = mail.update(cx, |mail, cx| {
                mail.slip = None;
                mail.failure = None;
                mail.unsubscribing.said = None;
                mail.desk.news = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Tells that a change did not work out.
    fn say(&mut self, failure: SharedString, cx: &mut Context<Self>) {
        self.last = None;
        self.failure = Some(failure);
        self.show_slip(cx);
    }

    fn run_on(&mut self, mut keys: Vec<SharedString>, command: Command, cx: &mut Context<Self>) {
        if self.lists_drafts() && command == Command::Trash {
            return self.throw_away(&keys, cx);
        }
        let wanted: HashSet<_> = keys.iter().cloned().collect();
        let mut messages = vec![];
        let mut here = None;
        let mut refused = None;
        for message in self.list.all().iter().filter(|it| wanted.contains(&it.key)) {
            match self.act_here(message, command) {
                Ok(other) => {
                    here = other;
                    messages.push(message);
                }
                Err(why) => refused = Some(why),
            }
        }
        if let Some(why) = refused {
            if messages.is_empty() {
                return self.refuse(why, cx);
            }
            // The others of a selection still can.
            keys.retain(|key| messages.iter().any(|it| it.key == *key));
        }
        if let Some((act, summary)) = here {
            return self.change(keys, act, summary.into(), cx);
        }
        // What switches something does the same to all of them.
        let all = |is: fn(&&Message) -> bool| messages.iter().all(is);
        let (act, summary) = match command {
            Command::Done => (Act::Archive, "Done"),
            Command::Trash => (Act::Trash, "Moved to the trash"),
            Command::Spam => (Act::Spam, "Marked as spam"),
            Command::Mute if all(|it| it.muted) => (Act::Mute(false), "Unmuted"),
            Command::Mute => (Act::Mute(true), "Muted"),
            Command::Star if all(|it| it.starred) => (Act::Star(false), "Star removed"),
            Command::Star => (Act::Star(true), "Starred"),
            _ if !all(|it| !it.unread) => (Act::Unread(false), "Marked read"),
            _ => (Act::Unread(true), "Marked unread"),
        };
        self.change(keys, act, summary.into(), cx);
    }

    /// Runs a command on a row that may not be the current one.
    fn act_on(
        &mut self,
        row: usize,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.untouched = false;
        if let Command::Label = command {
            self.move_to(row, cx);
            self.run(command, window, cx);
        } else {
            let key = self.list.row(row).map(|it| it.key.clone());
            self.run_on(key.into_iter().collect(), command, cx);
        }
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(last) = self.last.take() else {
            return;
        };
        self.slip = None;
        self.failure = None;
        if let Some(undo) = &last.undo
            && let Err(error) = self.mailbox.undo(undo)
        {
            return self.say(error.to_string().into(), cx);
        }
        let is_done = |(_, it): &(usize, Message)| self.list.get(&it.key).is_none_or(|it| it.done);
        let was_done = last.before.iter().any(is_done);
        let several = last.before.len() > 1;
        // The first one, unless it was deleted elsewhere meanwhile.
        let Some(first) = self.restore(last, cx) else {
            return self.reload(cx);
        };
        if several && !was_done {
            // None of them left, so there is nothing to go back to.
            return cx.notify();
        }
        if first.unread {
            self.close_message(cx);
        }
        let (split, row) = (self.list.split(), self.list.at());
        self.list.show(&first.key);
        // To another split nothing moves.
        self.motion = None;
        if self.list.split() == split && self.list.at() != row && self.reading {
            self.start_motion(self.list.at() > row);
        }
        self.arrive(cx);
    }

    /// Puts the conversations of a change back as they are now that it is undone, also those that
    /// left the list. Gives the first.
    fn restore(&mut self, last: Change, cx: &mut Context<Self>) -> Option<Message> {
        let now = |(place, before): (usize, Message)| {
            let message = match &last.undo {
                Some(_) => self.mailbox.message(&before.key, &before.place)?,
                None => before,
            };
            Some((place, message))
        };
        let before: Vec<_> = last.before.into_iter().filter_map(now).collect();
        let first = before.first().map(|(_, it)| it.clone());
        self.list.put_back(before);
        let inbox: HashMap<_, _> = last.inbox.iter().map(|it| (&it.key, it)).collect();
        let keys = last.inbox.iter().map(|it| it.key.clone()).collect();
        self.list.change_aside(&keys, |messages| {
            for message in messages {
                **message = inbox[&message.key].clone();
            }
        });
        // Asks for the results again, in case an answer from before is on its way.
        if last.undo.is_some() {
            self.reload(cx);
        }
        first
    }

    fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        self.untouched = false;
        // During the first sync progress is shown, and not the message it would act on.
        if command.changes_mail() && (!self.mailbox.can_change() || self.first_sync) {
            return;
        }
        // A question is about what was there until now.
        if !matches!(command, Command::Unsubscribe) {
            self.unsubscribing.leave();
        }
        if self.run_selection(command, cx)
            || self.run_in_search(command, window, cx)
            || self.run_in_place(command, window, cx)
        {
            return;
        }
        match command {
            // Handled above.
            Command::Search
            | Command::Muted
            | Command::AskSearch
            | Command::Go
            | Command::To(_)
            | Command::Select
            | Command::SelectDown
            | Command::SelectUp
            | Command::SelectAll
            | Command::SelectSender => {}
            Command::Open if self.list.has_nothing() && self.mailbox.signed_out() => {
                self.mailbox.sign_in();
            }
            Command::Open if self.first_sync => self.select(0, cx),
            Command::Open if self.reading => self.in_page(email_view::TOGGLE_PART, cx),
            Command::Open => self.open_message(cx),
            Command::Next => self.step(true, cx),
            Command::Previous => self.step(false, cx),
            Command::ScrollDown => self.scroll_page(1., cx),
            Command::ScrollUp => self.scroll_page(-1., cx),
            Command::Images => self.show_images(cx),
            Command::AlwaysImages => self.switch_images(cx),
            Command::Links => self.letter_links(cx),
            Command::Files => self.open_overlay(command::Kind::Files, window, cx),
            Command::Brief => self.sum_up(window, cx),
            Command::Down => self.arrow(true, cx),
            Command::Up => self.arrow(false, cx),
            Command::TogglePart => self.in_page(email_view::TOGGLE_PART, cx),
            Command::Unfold => self.in_page(email_view::TOGGLE_FOLDS, cx),
            Command::NextSplit => self.step_split(1, cx),
            Command::PreviousSplit => self.step_split(self.mailbox.splits().len() - 1, cx),
            Command::SignIn => {
                if self.mailbox.signed_out() {
                    self.mailbox.sign_in();
                }
            }
            Command::SignOut if self.holds_back_sign_out() => {
                self.sign_out_asked = Some(Instant::now());
                self.refuse(
                    match self.mailbox.has_unsent() {
                        true => "Unsent changes. Sign out again to lose them.",
                        false => "Sign out again to delete the mail on this Mac",
                    },
                    cx,
                );
            }
            Command::SignOut => {
                self.sign_out_asked = None;
                // The mail goes, and its subject with it.
                self.last = None;
                self.slip = None;
                self.files.sign_out();
                self.brief = None;
                self.mailbox.sign_out();
            }
            Command::Sync => self.mailbox.sync(),
            Command::Notifications => cx.open_url(&mac::notification_settings()),
            Command::Keys => self.open_overlay(command::Kind::Keys, window, cx),
            // The same key closes them.
            Command::Settings => self.open_settings(cx),
            Command::Sidebar => {
                settings::change(cx, |it| it.sidebar = !it.sidebar);
                cx.notify();
            }
            Command::Log => menu::show_log(cx),
            Command::Back => self.close_message(cx),
            Command::Done
            | Command::Trash
            | Command::Spam
            | Command::Star
            | Command::Unread
            | Command::Mute => {
                let is_selection = self.acts_on_selection();
                self.run_on(self.targets(), command, cx);
                // So that nothing is done to them by the way later.
                if is_selection && self.failure.is_none() {
                    self.list.clear_selection();
                }
            }
            Command::Unsubscribe => self.unsubscribe(cx),
            Command::Label => self.open_overlay(command::Kind::Labels, window, cx),
            Command::More => self.open_overlay(command::Kind::Commands, window, cx),
            Command::Undo if self.last.is_none() => self.take_back(window, cx),
            Command::Undo => self.undo(cx),
            Command::Write(act) => self.write(act, window, cx),
            Command::Split(split) => self.show_split(split, cx),
        }
    }

    /// For keys, and for the menu bar, which also works while commands cover the list.
    /// They close first, so that nothing happens behind them.
    fn press(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        // These change nothing in the window.
        let aside = matches!(command, Command::Settings | Command::Sidebar);
        let covered = self.overlay.is_some() && !aside;
        if covered {
            self.close_overlay(window, cx);
            if command == Command::Back {
                return;
            }
        }
        self.run(command, window, cx);
    }

    /// The mail on this Mac goes, and with it all changes that Gmail has not heard of. So the first
    /// try only says so.
    fn holds_back_sign_out(&self) -> bool {
        let asked = self.sign_out_asked;
        asked.is_none_or(|at| at.elapsed() > SIGN_OUT_AGAIN)
    }

    fn step_split(&mut self, by: usize, cx: &mut Context<Self>) {
        self.show_split((self.list.split() + by) % self.mailbox.splits().len(), cx);
    }
}

/// Changes it with the window that the task began in. `update_in` takes the last window that showed
/// anything of it, which for `Mail` may be the one for writing, and fails when that is closed.
pub fn update_here<T: 'static>(
    view: &WeakEntity<T>,
    cx: &mut AsyncWindowContext,
    change: impl FnOnce(&mut T, &mut Window, &mut Context<T>),
) -> Result<()> {
    cx.update(|window, cx| view.update(cx, |view, cx| change(view, window, cx)))?
}

impl Mail {
    fn make_bar(window: &Window, cx: &mut Context<Self>) -> Option<Rc<bar::Bar>> {
        let (did, heard) = async_channel::unbounded();
        let bar = bar::Bar::new(window, bar::Use::Mail, did)?;
        cx.spawn_in(window, async move |mail, cx| {
            while let Ok(did) = heard.recv().await {
                let hear = update_here(&mail, cx, |mail, window, cx| {
                    mail.hear_bar(did, window, cx);
                });
                if hear.is_err() {
                    return;
                }
            }
        })
        .detach();
        Some(Rc::new(bar))
    }

    /// Everything beside the rail.
    fn render_pane(&mut self, look: Look, cx: &mut Context<Self>) -> Div {
        // Without a sidebar the splits are above the list.
        let splits = !self.has_rail(look.layout, cx) && self.shows_splits();
        let look = look.beside_rail();
        let columns = self.beside.filter(|_| self.shows_columns());
        let open = self.reading;
        let alone = columns.is_none();
        let header = self.render_header(look, cx);
        let news = self.render_news(look, cx);
        // The list goes on under the toolbar, whose glass then has something to bend.
        let search_line = !alone && self.render_search_line(look, cx).is_some();
        let under_bar = !splits && !search_line && (!alone || header.is_none());
        let rows = if alone { look.layout } else { Layout::Narrow };
        if news.is_some() && !self.covered.bottom && self.sees_current(rows) {
            // It would be under what the app says now.
            let row = self.list.at();
            self.scroller.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        self.covered = lens::Covered {
            top: under_bar,
            bottom: news.is_some(),
        };
        let body = div().flex_1().min_h_0().w_full().flex();
        let body = body.when(open && alone, |this| {
            this.bg(self.behind_page(&look.colors))
        });
        let body = match columns {
            Some(layout) => body.children(self.render_columns(layout, splits, look, cx)),
            None => body.child(self.render_body(look, cx)),
        };
        // Beside each other they begin at the top of the window, under the toolbar.
        let above = div()
            .flex_none()
            .h(px(size::TITLE_BAR_H))
            .when(open && alone, |this| {
                this.bg(self.behind_page(&look.colors))
            });
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .children((alone && !under_bar).then_some(above))
            .children((alone && splits).then(|| self.render_split_tabs(look, cx)))
            .children(header)
            .child(body)
            .children(news)
    }

    /// How the rows of the list are laid out in a window of this width.
    pub fn row_layout(&self, width: Pixels) -> Layout {
        match self.columns() {
            true => Layout::Narrow,
            false => Layout::of(width),
        }
    }

    /// In another size of the window the rows are elsewhere. The current one stays in the picture,
    /// unless the user had scrolled away from it.
    fn keep_current_in_sight(&mut self, size: Size<Pixels>) {
        let new = (size, self.row_layout(size.width));
        let old = self.shape.replace(new).filter(|it| *it != new);
        if old.is_some_and(|(_, rows)| self.sees_current(rows)) {
            let row = self.list.at();
            self.scroller.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    /// Whether the current row was in the list's window, and not scrolled away.
    pub fn sees_current(&self, layout: Layout) -> bool {
        let state = self.scroller.0.borrow();
        if state.deferred_scroll_to_item.is_some() {
            return false;
        }
        let height = layout.row_height();
        let top = height * self.list.at() + state.base_handle.offset().y;
        top + height > px(0.) && top < state.base_handle.bounds().size.height
    }

    /// The part above the message does not scroll itself, so the wheel scrolls the page.
    pub fn wheel_page(&self, event: &ScrollEvent, window: &Window, cx: &App) {
        let by = event.delta.pixel_delta(window.line_height()).y;
        let by = f32::from(by) / settings::Settings::page_scale(cx);
        self.scroll(&format!("scrollBy(0, {})", -by), cx);
    }
}

impl Render for Mail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let still = cx.reduce_motion();
        let width = window.viewport_size().width;
        let columns = settings::get(cx).columns == Columns::Three;
        self.beside = (columns && Layout::of(width) == Layout::Wide).then(|| {
            let rail = self.has_rail(Layout::Wide, cx);
            let rail = if rail { size::RAIL_W } else { 0. };
            Layout::of(width - theme::px(rail + size::LIST_W))
        });
        self.keep_current_in_sight(window.viewport_size());
        self.leave_old_brief(window, cx);
        self.note_waiting();
        self.show_page(cx);
        let left = self.motion.as_ref().filter(|_| !still);
        let left = left.and_then(Motion::left);
        self.travel = left.unwrap_or_default();
        if left.is_some() {
            window.request_animation_frame();
        }
        let look = Look {
            colors: colors(cx),
            layout: Layout::of(width),
        };
        self.show_bar(look.layout, cx);
        self.refresh_settings(cx);
        macro_rules! command {
            ($command:expr) => {
                cx.listener(|this, _, window, cx| this.press($command, window, cx))
            };
        }
        div()
            .id("mail")
            // VoiceOver follows the highlighted row only inside something that it knows.
            .role(Role::Group)
            .aria_label("Mail")
            .size_full()
            .flex()
            .flex_col()
            .bg(look.colors.ground)
            .text_color(look.colors.text)
            .font_family(text::FAMILY)
            .set(text::ROW)
            // Letter shortcuts must not fire while the overlay's input has the keyboard.
            .key_context(
                if self.files.is_asking()
                    || self.links.has_letters()
                    || self.is_going()
                    || self.unsubscribing.is_asking()
                {
                    // Has no shortcuts. These take the keys as they come.
                    "MailKeys"
                } else if self.shows_brief() {
                    "MailBrief"
                } else if self.overlay.is_some() {
                    "MailOverlay"
                } else if self.types_search() {
                    "MailSearch"
                } else {
                    "Mail"
                },
            )
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, window, cx| {
                if this.files.is_asking() {
                    this.answer(event, window, cx);
                } else if this.unsubscribing.is_asking() {
                    this.answer_unsubscribe(event, cx);
                } else if this.is_going() {
                    this.go_by_key(event, window, cx);
                } else {
                    this.type_letter(event, cx);
                }
            }))
            .on_action::<SelectNext>(command!(Command::Next))
            .on_action::<SelectPrevious>(command!(Command::Previous))
            .on_action::<ScrollUp>(command!(Command::ScrollUp))
            .on_action::<Down>(command!(Command::Down))
            .on_action::<Up>(command!(Command::Up))
            .on_action(cx.listener(|this, _: &First, _, cx| match this.reading {
                true => this.scroll("scrollTo(0, 0)", cx),
                false => this.move_to(0, cx),
            }))
            .on_action(cx.listener(|this, _: &Last, _, cx| match this.reading {
                true => this.scroll("scrollTo(0, 1e9)", cx),
                false => this.move_to(usize::MAX, cx),
            }))
            // In the list there is nothing to scroll, so it selects.
            .on_action::<ScrollDown>(cx.listener(|this, _, window, cx| {
                let command = match this.reading {
                    true => Command::ScrollDown,
                    false => Command::Select,
                };
                this.press(command, window, cx);
            }))
            .on_action::<Unfold>(command!(Command::Unfold))
            .on_action::<ShowImages>(command!(Command::Images))
            .on_action::<AlwaysImages>(command!(Command::AlwaysImages))
            .on_action::<LetterLinks>(command!(Command::Links))
            .on_action::<ShowFiles>(command!(Command::Files))
            .on_action::<OpenFile>(cx.listener(|this, _, window, cx| {
                this.act_on_highlighted(FileAct::Open, window, cx);
            }))
            .on_action::<SaveFile>(cx.listener(|this, _, window, cx| {
                this.act_on_highlighted(FileAct::Save, window, cx);
            }))
            .on_action::<SaveFileIn>(cx.listener(|this, _, window, cx| {
                this.act_on_highlighted(FileAct::SaveIn, window, cx);
            }))
            .on_action::<NextSplit>(command!(Command::NextSplit))
            .on_action::<PreviousSplit>(command!(Command::PreviousSplit))
            .on_action::<Sync>(command!(Command::Sync))
            .on_action::<SignIn>(command!(Command::SignIn))
            .on_action::<Open>(command!(Command::Open))
            .on_action::<Back>(command!(Command::Back))
            .on_action::<Done>(command!(Command::Done))
            .on_action::<Trash>(command!(Command::Trash))
            .on_action::<Spam>(command!(Command::Spam))
            .on_action::<Star>(command!(Command::Star))
            .on_action::<Unread>(command!(Command::Unread))
            .on_action::<Label>(command!(Command::Label))
            .on_action::<Mute>(command!(Command::Mute))
            .on_action::<Unsubscribe>(command!(Command::Unsubscribe))
            .on_action::<Select>(command!(Command::Select))
            .on_action::<SelectDown>(command!(Command::SelectDown))
            .on_action::<SelectUp>(command!(Command::SelectUp))
            .on_action::<SelectAll>(command!(Command::SelectAll))
            .on_action::<SelectSender>(command!(Command::SelectSender))
            .on_action::<Undo>(command!(Command::Undo))
            .on_action::<ShowCommands>(command!(Command::More))
            .on_action::<ShowKeys>(command!(Command::Keys))
            .on_action::<ShowSettings>(command!(Command::Settings))
            .on_action::<ShowSidebar>(command!(Command::Sidebar))
            .on_action::<Search>(command!(Command::Search))
            .on_action::<AskSearch>(command!(Command::AskSearch))
            .on_action::<SumUp>(command!(Command::Brief))
            .on_action::<CopyFact>(cx.listener(|this, _, _, cx| this.copy_highlighted(cx)))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                command!(Command::Back),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                command!(Command::Open),
            )
            .on_action::<Go>(command!(Command::Go))
            .on_action::<Reply>(command!(Command::Write(WriteAct::Reply)))
            .on_action::<ReplyAll>(command!(Command::Write(WriteAct::ReplyAll)))
            .on_action::<Forward>(command!(Command::Write(WriteAct::Forward)))
            .on_action::<NewMail>(command!(Command::Write(WriteAct::New)))
            .on_action(cx.listener(|this, _: &Quit, _, cx| this.quit(cx)))
            .on_action::<OverlayNext>(cx.listener(|this, _, _, cx| this.move_highlight(true, cx)))
            .on_action::<OverlayPrevious>(
                cx.listener(|this, _, _, cx| this.move_highlight(false, cx)),
            )
            .on_action::<OverlayConfirm>(
                cx.listener(|this, _, window, cx| this.choose(None, window, cx)),
            )
            .on_action::<OverlayClose>(
                cx.listener(|this, _, window, cx| this.close_overlay(window, cx)),
            )
            .relative()
            .children(self.render_rail_ground(look, cx))
            .child(
                // The view under it would keep the mouse from what is only drawn over it.
                div()
                    .occlude()
                    .relative()
                    .size_full()
                    .flex()
                    .children(self.render_rail(look, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(self.render_pane(look, cx).min_h_0()),
                    ),
            )
            .children(self.render_palette(window, look, cx))
            .child(glass::Sidebar::sweep(self.sidebar.as_ref()))
            .child(glass::Sheet::sweep([
                self.panel_glass.as_ref(),
                self.slip_glass.as_ref(),
            ]))
    }
}

fn main() {
    selftest::began();
    mailbox::read_ahead();
    let (opened, addresses) = async_channel::unbounded();
    #[cfg(feature = "driver")]
    let asks = opened.clone();
    mailto::application(opened)
        .with_assets(assets::Assets)
        .run(|cx| {
            init(cx);
            log::start();
            settings::start(cx);
            theme::set_scale(cx);
            let clicks = notify::listen(cx);
            let brief = Some("MailBrief");
            let mail = Some("Mail");
            // Same depth as the input's own context, and bound later, so these win.
            let overlay = Some("MailOverlay > Input");
            let search = Some("MailSearch > Input");
            let suggest = Some("MailSuggest > Input");
            cx.bind_keys([
                KeyBinding::new("down", Down, mail),
                KeyBinding::new("up", Up, mail),
                KeyBinding::new("j", SelectNext, mail),
                KeyBinding::new("k", SelectPrevious, mail),
                KeyBinding::new("home", First, mail),
                KeyBinding::new("end", Last, mail),
                KeyBinding::new("enter", Open, mail),
                KeyBinding::new("escape", Back, mail),
                KeyBinding::new("e", Done, mail),
                KeyBinding::new("#", Trash, mail),
                KeyBinding::new("delete", Trash, mail),
                // The last one is the one that the menu bar shows.
                KeyBinding::new("backspace", Trash, mail),
                KeyBinding::new("!", Spam, mail),
                KeyBinding::new("s", Star, mail),
                KeyBinding::new("u", Unread, mail),
                KeyBinding::new("l", Label, mail),
                KeyBinding::new("m", Mute, mail),
                KeyBinding::new("cmd-u", Unsubscribe, mail),
                KeyBinding::new("x", Select, mail),
                KeyBinding::new("shift-down", SelectDown, mail),
                KeyBinding::new("shift-up", SelectUp, mail),
                KeyBinding::new("shift-j", SelectDown, mail),
                KeyBinding::new("shift-k", SelectUp, mail),
                KeyBinding::new("cmd-a", SelectAll, mail),
                KeyBinding::new("shift-x", SelectSender, mail),
                KeyBinding::new("z", Undo, mail),
                KeyBinding::new("cmd-r", Sync, mail),
                KeyBinding::new("cmd-i", SignIn, mail),
                KeyBinding::new("space", ScrollDown, mail),
                KeyBinding::new("o", Unfold, mail),
                KeyBinding::new("i", ShowImages, mail),
                KeyBinding::new("shift-i", AlwaysImages, mail),
                KeyBinding::new("v", LetterLinks, mail),
                KeyBinding::new("d", ShowFiles, mail),
                KeyBinding::new("cmd-enter", OpenFile, overlay),
                KeyBinding::new("cmd-s", SaveFile, overlay),
                KeyBinding::new("cmd-shift-s", SaveFileIn, overlay),
                KeyBinding::new("shift-space", ScrollUp, mail),
                KeyBinding::new("tab", NextSplit, mail),
                KeyBinding::new("shift-tab", PreviousSplit, mail),
                KeyBinding::new("cmd-k", ShowCommands, mail),
                KeyBinding::new("?", ShowKeys, mail),
                KeyBinding::new("cmd-,", ShowSettings, None),
                KeyBinding::new("ctrl-cmd-s", ShowSidebar, None),
                KeyBinding::new("/", Search, mail),
                KeyBinding::new("g", Go, mail),
                KeyBinding::new("enter", Open, search),
                KeyBinding::new("down", Down, search),
                KeyBinding::new("escape", Back, search),
                KeyBinding::new("tab", AskSearch, search),
                KeyBinding::new("down", OverlayNext, overlay),
                KeyBinding::new("up", OverlayPrevious, overlay),
                KeyBinding::new("enter", OverlayConfirm, overlay),
                KeyBinding::new("escape", OverlayClose, overlay),
                KeyBinding::new("cmd-k", OverlayClose, overlay),
                KeyBinding::new("cmd-w", Hide, None),
                KeyBinding::new("cmd-q", Quit, None),
            ]);
            cx.bind_keys([
                KeyBinding::new("r", Reply, mail),
                KeyBinding::new("a", ReplyAll, mail),
                KeyBinding::new("f", Forward, mail),
                KeyBinding::new("c", NewMail, mail),
                KeyBinding::new("b", SumUp, mail),
                KeyBinding::new("down", OverlayNext, brief),
                KeyBinding::new("j", OverlayNext, brief),
                KeyBinding::new("up", OverlayPrevious, brief),
                KeyBinding::new("k", OverlayPrevious, brief),
                KeyBinding::new("enter", OverlayConfirm, brief),
                KeyBinding::new("cmd-c", CopyFact, brief),
                KeyBinding::new("escape", OverlayClose, brief),
                KeyBinding::new("b", OverlayClose, brief),
                KeyBinding::new("r", Reply, brief),
                KeyBinding::new("a", ReplyAll, brief),
                KeyBinding::new("cmd-k", ShowCommands, brief),
                KeyBinding::new("down", NextSuggestion, suggest),
                KeyBinding::new("up", PreviousSuggestion, suggest),
            ]);
            // Also when none of the fields has the keyboard.
            for writing in ["MailCompose", "MailSuggest"] {
                let field = format!("{writing} > Input");
                for place in [writing, &field] {
                    let place = Some(place);
                    cx.bind_keys([
                        KeyBinding::new("cmd-enter", SendMail, place),
                        KeyBinding::new("cmd-u", AttachFile, place),
                        KeyBinding::new("cmd-shift-u", DetachFile, place),
                        KeyBinding::new("cmd-shift-backspace", DiscardDraft, place),
                        KeyBinding::new("escape", CloseDraft, place),
                        KeyBinding::new("tab", NextField, place),
                        KeyBinding::new("shift-tab", PreviousField, place),
                        KeyBinding::new("cmd-shift-b", ShowCopies, place),
                        KeyBinding::new("cmd-shift-f", SwitchSender, place),
                    ]);
                }
            }
            cx.bind_keys([
                KeyBinding::new("enter", AcceptSuggestion, suggest),
                KeyBinding::new("tab", AcceptSuggestion, suggest),
                KeyBinding::new("tab", TakeOffer, Some("MailOffer > Input")),
                KeyBinding::new("down", NextOffer, Some("MailOffers > Input")),
                KeyBinding::new("up", PreviousOffer, Some("MailOffers > Input")),
            ]);
            cx.bind_keys(menu::keys());
            menu::start(cx);
            cx.on_action(|_: &Hide, cx| {
                if !panel::close_current() {
                    cx.hide();
                }
            });
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.on_app_quit(|_| {
                log::quit();
                async {}
            })
            .detach();
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1240.), px(800.)), cx)),
                window_min_size: Some(size(px(375.), px(420.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Lens".into()),
                    appears_transparent: true,
                    // macOS knows where they go in a window with a toolbar.
                    traffic_light_position: None,
                }),
                ..WindowOptions::default()
            };
            let opening = open_window(options, cx, |window, cx| {
                // Without a window there would be nobody to notice new mail.
                if cfg!(target_os = "macos") {
                    window.on_window_should_close(cx, |_, cx| {
                        cx.hide();
                        false
                    });
                }
                Mail::new(window, cx)
            });
            cx.spawn(async move |cx| {
                let (window, mail) = opening.await.expect("failed to open window");
                cx.update(|cx| {
                    menu::show(cx);
                    cx.activate(true);
                    notify::answer_clicks(clicks, window, mail.clone(), cx);
                    mailto::listen(addresses, window, mail.clone(), cx);
                    #[cfg(feature = "driver")]
                    samples::report::start_if_requested(&mail, window, asks, cx);
                    selftest::start_if_requested(window, mail, cx);
                });
            })
            .detach();
        });
}
