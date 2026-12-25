//! The menu bar. The shortcuts beside the names come from the key bindings, so they are always the ones
//! that work. While something is typed the letters are text, and only a click chooses those entries.

use gpui_kit::component::input;
use gpui_kit::*;

use crate::{
    AlwaysImages, Back, Done, Forward, Hide, Label, LetterLinks, Mute, NewMail, NextSplit, Open,
    PreviousSplit, Quit, Reply, ReplyAll, Search, SelectNext, SelectPrevious, ShowCommands,
    ShowFiles, ShowImages, ShowKeys, ShowSettings, ShowSidebar, Spam, Star, SumUp, Sync, Trash,
    Undo, Unread, Unsubscribe, log, mac, panel,
};

actions!(
    menu_bar,
    [
        About, HideApp, HideOthers, ShowAll, Minimize, Zoom, FullScreen, Website, Privacy, ShowLog
    ]
);

const WEBSITE: &str = "https://lens.apps.balaj.me";

/// The keys that only a Mac app has. Those for mail are in `main`.
pub fn keys() -> [KeyBinding; 4] {
    [
        KeyBinding::new("cmd-h", HideApp, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("ctrl-cmd-f", FullScreen, None),
    ]
}

/// Call this after the keys are bound.
pub fn start(cx: &mut App) {
    cx.on_action(|_: &About, _| mac::about());
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Minimize, cx| {
        if !panel::minimize_current() {
            in_window(cx, |window| window.minimize_window());
        }
    });
    cx.on_action(|_: &Zoom, cx| in_window(cx, |window| window.zoom_window()));
    cx.on_action(|_: &FullScreen, cx| in_window(cx, |window| window.toggle_fullscreen()));
    cx.on_action(|_: &Website, cx| open_page(WEBSITE, cx));
    cx.on_action(|_: &Privacy, cx| open_page(&format!("{WEBSITE}/privacy"), cx));
    cx.on_action(|_: &ShowLog, cx| show_log(cx));
}

/// Apart from `start`, because macOS takes a while and nobody sees the menus before the window.
pub fn show(cx: &App) {
    cx.set_menus(menus());
}

fn open_page(address: &str, cx: &App) {
    if crate::links::logs_opens() {
        println!("open {address}");
    } else {
        cx.open_url(address);
    }
}

/// In Finder, from where it can be read or sent to somebody. A click never opens anything else.
pub fn show_log(cx: &App) {
    if crate::links::logs_opens() {
        println!("open {}", log::file().display());
    } else {
        cx.reveal_path(&log::file());
    }
}

fn in_window(cx: &mut App, act: impl FnOnce(&mut Window)) {
    if let Some(window) = cx.active_window().or(cx.windows().first().copied()) {
        let _ = window.update(cx, |_, window, _| act(window));
    }
}

fn menus() -> Vec<Menu> {
    let line = MenuItem::separator;
    vec![
        Menu::new("Lens").items([
            MenuItem::action("About Lens", About),
            line(),
            MenuItem::action("Settings…", ShowSettings),
            line(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            line(),
            MenuItem::action("Hide Lens", HideApp),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            line(),
            MenuItem::action("Quit Lens", Quit),
        ]),
        // These work on what is typed, and copying also on what is selected in a message.
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
            MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
            line(),
            MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
            MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
            line(),
            MenuItem::action("Search Mail", Search),
        ]),
        Menu::new("Message").items([
            MenuItem::action("New Message", NewMail),
            MenuItem::action("Reply", Reply),
            MenuItem::action("Reply to All", ReplyAll),
            MenuItem::action("Forward", Forward),
            line(),
            MenuItem::action("Open", Open),
            MenuItem::action("Back to the List", Back),
            line(),
            MenuItem::action("Next Conversation", SelectNext),
            MenuItem::action("Previous Conversation", SelectPrevious),
            line(),
            MenuItem::action("Done", Done),
            MenuItem::action("Star or Remove the Star", Star),
            MenuItem::action("Mark as Read or Unread", Unread),
            MenuItem::action("Label…", Label),
            MenuItem::action("Mute or Unmute", Mute),
            MenuItem::action("Move to the Trash", Trash),
            MenuItem::action("Mark as Spam", Spam),
            MenuItem::action("Unsubscribe…", Unsubscribe),
            MenuItem::action("Undo the Last Change", Undo),
            line(),
            MenuItem::action("Sum Up", SumUp),
            MenuItem::action("Open a Link", LetterLinks),
            MenuItem::action("Attached Files…", ShowFiles),
            MenuItem::action("Download Images", ShowImages),
        ]),
        Menu::new("View").items([
            MenuItem::action("All Commands", ShowCommands),
            line(),
            MenuItem::action("Show or Hide the Sidebar", ShowSidebar),
            line(),
            MenuItem::action("Next Split", NextSplit),
            MenuItem::action("Previous Split", PreviousSplit),
            MenuItem::action("Refresh Mail", Sync),
            line(),
            MenuItem::action("Always Download Images, or Ask", AlwaysImages),
            line(),
            MenuItem::action("Enter or Leave Full Screen", FullScreen),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Close Window", Hide),
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
        ]),
        Menu::new("Help").items([
            MenuItem::action("All Keys", ShowKeys),
            MenuItem::action("Show Log", ShowLog),
            line(),
            MenuItem::action("Lens Website", Website),
            MenuItem::action("Privacy", Privacy),
        ]),
    ]
}
