//! What the app needs from macOS that GPUI does not offer. Elsewhere it does nothing.

/// Where macOS lets people allow this app's notifications.
pub fn notification_settings() -> String {
    let app = bundle_id().unwrap_or_else(|| "me.balaj.Lens".into());
    format!("x-apple.systempreferences:com.apple.Notifications-Settings.extension?id={app}")
}

/// The name macOS knows this app by. `cargo run` has none, and then macOS offers less.
#[cfg(target_os = "macos")]
pub fn bundle_id() -> Option<String> {
    let id = objc2_foundation::NSBundle::mainBundle().bundleIdentifier()?;
    Some(id.to_string())
}

#[cfg(not(target_os = "macos"))]
pub fn bundle_id() -> Option<String> {
    None
}

/// Asks macOS for all that Lens needs, which it shows to the user the first time only. A number on
/// the Dock icon takes the same permission as notifications.
#[cfg(target_os = "macos")]
pub fn ask_for_notifications() {
    use objc2_user_notifications::{UNAuthorizationOptions, UNUserNotificationCenter};

    // The notification center aborts programs that are not in an app bundle.
    if bundle_id().is_none() {
        return;
    }
    let answer = block2::RcBlock::new(|_, _| {});
    UNUserNotificationCenter::currentNotificationCenter()
        .requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert
                | UNAuthorizationOptions::Sound
                | UNAuthorizationOptions::Badge,
            &answer,
        );
}

#[cfg(not(target_os = "macos"))]
pub fn ask_for_notifications() {}

/// Tells the tags of the notifications that are still in Notification Center, also from an earlier
/// run.
#[cfg(target_os = "macos")]
pub fn ask_for_delivered(answer: impl Fn(Vec<String>) + Send + 'static) {
    use std::ptr::NonNull;

    use objc2_foundation::NSArray;
    use objc2_user_notifications::{UNNotification, UNUserNotificationCenter};

    if bundle_id().is_none() {
        return;
    }
    let answer = block2::RcBlock::new(move |shown: NonNull<NSArray<UNNotification>>| {
        // SAFETY: the system passes a list that lives through this call.
        let shown = unsafe { shown.as_ref() }.iter();
        answer(
            shown
                .map(|it| it.request().identifier().to_string())
                .collect(),
        );
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .getDeliveredNotificationsWithCompletionHandler(&answer);
}

#[cfg(not(target_os = "macos"))]
pub fn ask_for_delivered(_: impl Fn(Vec<String>) + Send + 'static) {}

/// Puts a number on the icon in the Dock, or takes it away for 0.
#[cfg(target_os = "macos")]
pub fn set_badge(count: usize) {
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;

    if let Some(main) = objc2::MainThreadMarker::new() {
        let count = (count > 0).then(|| NSString::from_str(&count.to_string()));
        let dock = NSApplication::sharedApplication(main).dockTile();
        dock.setBadgeLabel(count.as_deref());
    }
}

#[cfg(not(target_os = "macos"))]
pub fn set_badge(_: usize) {}

/// The usual window with the name, the icon and the version.
#[cfg(target_os = "macos")]
pub fn about() {
    if let Some(main) = objc2::MainThreadMarker::new() {
        objc2_app_kit::NSApplication::sharedApplication(main).orderFrontStandardAboutPanel(None);
    }
}

#[cfg(not(target_os = "macos"))]
pub fn about() {}

/// The app that opens `mailto:` addresses, and whether that is this one.
#[cfg(target_os = "macos")]
pub fn mail_app() -> Option<(String, bool)> {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSBundle, NSString, NSURL};

    let address = NSURL::URLWithString(&NSString::from_str("mailto:a@example.com"))?;
    let app = NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&address)?;
    let path = app.path()?.to_string();
    let name = std::path::Path::new(&path).file_stem()?;
    let id = NSBundle::bundleWithURL(&app).and_then(|it| it.bundleIdentifier());
    let is_this = id.is_some_and(|id| Some(id.to_string()) == bundle_id());
    Some((name.to_string_lossy().into_owned(), is_this))
}

#[cfg(not(target_os = "macos"))]
pub fn mail_app() -> Option<(String, bool)> {
    None
}

/// Tells whether the user, or macOS for them, refused notifications from this app.
#[cfg(target_os = "macos")]
pub fn ask_if_notifications_are_off(answer: impl Fn(bool) + Send + 'static) {
    use std::ptr::NonNull;

    use block2::RcBlock;
    use objc2_user_notifications::{
        UNAuthorizationStatus, UNNotificationSettings, UNUserNotificationCenter,
    };

    // The notification center aborts programs that are not in an app bundle.
    if bundle_id().is_none() {
        return;
    }
    let answer = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
        // SAFETY: the system passes a settings object that lives through this call.
        let status = unsafe { settings.as_ref() }.authorizationStatus();
        answer(status == UNAuthorizationStatus::Denied);
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .getNotificationSettingsWithCompletionHandler(&answer);
}

#[cfg(not(target_os = "macos"))]
pub fn ask_if_notifications_are_off(_: impl Fn(bool) + Send + 'static) {}

/// What the mouse did with the page, in points from its top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pointer {
    /// It is here now, or no longer over the page.
    Over(Option<(f32, f32)>),
    /// Pressed and let go in the same place.
    Click(f32, f32),
    /// The page moved under it.
    Scroll(Option<(f32, f32)>),
    /// The button on the side of the mouse that goes back.
    Back,
}

/// Calls `heard` on every scroll, key press and use of the mouse in the app, before anything reacts
/// to it. The page takes these for itself, so GPUI never sees them.
#[cfg(target_os = "macos")]
pub fn watch_input(heard: impl Fn(Option<Pointer>) + 'static) {
    use std::cell::Cell;

    use block2::RcBlock;
    use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSEventType};

    /// How far a hand may move during a click. Farther is a selection.
    const STEADY: f32 = 4.;

    let pressed = Cell::new(None);
    let handler = RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| {
        // SAFETY: AppKit passes an event that lives through this call.
        let it = unsafe { event.as_ref() };
        take_keyboard(it);
        let kind = it.r#type();
        match kind {
            NSEventType::LeftMouseDown => {
                // With Control it opens a menu, and the second click of two selects a word.
                let plain = it.clickCount() == 1
                    && !it.modifierFlags().contains(NSEventModifierFlags::Control);
                pressed.set(place_in_page(it).filter(|_| plain));
            }
            NSEventType::LeftMouseUp => {
                let down: Option<(f32, f32)> = pressed.take();
                let click = down.zip(place_in_page(it)).filter(|(down, up)| {
                    (down.0 - up.0).abs() < STEADY && (down.1 - up.1).abs() < STEADY
                });
                heard(click.map(|(_, (x, y))| Pointer::Click(x, y)));
            }
            NSEventType::ScrollWheel => heard(Some(Pointer::Scroll(place_in_page(it)))),
            NSEventType::KeyDown => heard(None),
            // Everywhere else GPUI hears it.
            NSEventType::OtherMouseDown => {
                if it.buttonNumber() == 3 && place_in_page(it).is_some() {
                    heard(Some(Pointer::Back));
                }
            }
            _ => heard(Some(Pointer::Over(place_in_page(it)))),
        }
        event.as_ptr()
    });
    // SAFETY: the handler returns the event it was given. Called on the main thread, where
    // AppKit also calls the handler.
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(
            NSEventMask::ScrollWheel
                | NSEventMask::KeyDown
                | NSEventMask::LeftMouseDown
                | NSEventMask::LeftMouseUp
                | NSEventMask::OtherMouseDown
                | NSEventMask::MouseMoved
                | NSEventMask::MouseExited,
            &handler,
        )
    };
    // It stays for as long as the app runs.
    #[expect(clippy::mem_forget, reason = "dropping it would end it")]
    std::mem::forget(monitor);
}

/// Where in the page a mouse event is, unless something else is there.
#[cfg(target_os = "macos")]
fn place_in_page(event: &objc2_app_kit::NSEvent) -> Option<(f32, f32)> {
    use objc2::{
        MainThreadMarker,
        runtime::{AnyClass, NSObjectProtocol},
    };

    let window = event.window(MainThreadMarker::new()?)?;
    let at = event.locationInWindow();
    let page = AnyClass::get(c"WKWebView")?;
    let mut view = window.contentView()?.hitTest(at)?;
    while !view.isKindOfClass(page) {
        // SAFETY: the views are in a window, which keeps them.
        view = unsafe { view.superview() }?;
    }
    let at = view.convertPoint_fromView(at, None);
    let bounds = view.bounds();
    let inside = at.x >= 0. && at.y >= 0. && at.x < bounds.size.width && at.y < bounds.size.height;
    // WebKit's view counts from the top, like pages do.
    #[expect(clippy::cast_possible_truncation, reason = "a place in a window fits")]
    (inside && view.isFlipped()).then_some((at.x as f32, at.y as f32))
}

/// The page has the keyboard after a click, but only copies with it. All other keys are ours.
#[cfg(target_os = "macos")]
fn take_keyboard(event: &objc2_app_kit::NSEvent) {
    use objc2::{
        MainThreadMarker,
        runtime::{AnyClass, NSObjectProtocol},
    };
    use objc2_app_kit::{NSEventModifierFlags, NSEventType, NSView};

    if event.r#type() != NSEventType::KeyDown {
        return;
    }
    let command = event
        .modifierFlags()
        .contains(NSEventModifierFlags::Command);
    let key = event.charactersIgnoringModifiers();
    if command && key.is_some_and(|key| matches!(&*key.to_string(), "c" | "a")) {
        return;
    }
    let Some(window) = MainThreadMarker::new().and_then(|main| event.window(main)) else {
        return;
    };
    let view = window.firstResponder();
    let view = view.and_then(|responder| responder.downcast::<NSView>().ok());
    if let (Some(view), Some(page)) = (view, AnyClass::get(c"WKWebView"))
        && view.isKindOfClass(page)
    {
        // SAFETY: the views are in a window, which keeps them.
        let above = |view: &NSView| unsafe { view.superview() };
        let mut view = above(&view);
        while view.as_ref().is_some_and(|it| !it.acceptsFirstResponder()) {
            view = view.and_then(|it| above(&it));
        }
        window.makeFirstResponder(view.as_deref().map(|view| &**view));
    }
}

#[cfg(not(target_os = "macos"))]
pub fn watch_input(_: impl Fn(Option<Pointer>) + 'static) {}

/// Shows a file in Quick Look, which runs nothing in it.
#[cfg(target_os = "macos")]
pub fn quick_look(path: &std::path::Path, _: &gpui_kit::App) {
    use std::cell::RefCell;

    use objc2::{
        DefinedClass as _, MainThreadMarker, MainThreadOnly as _, define_class, msg_send,
        rc::Retained,
        runtime::{AnyClass, AnyObject, NSObject},
    };
    use objc2_foundation::{NSInteger, NSObjectProtocol, NSString, NSURL};

    #[link(name = "Quartz", kind = "framework")]
    unsafe extern "C" {}

    // The panel asks this what to show.
    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = objc2::MainThreadOnly]
        #[ivars = Retained<NSURL>]
        struct Shown;

        unsafe impl NSObjectProtocol for Shown {}

        impl Shown {
            #[unsafe(method(numberOfPreviewItemsInPreviewPanel:))]
            fn count(&self, _panel: &AnyObject) -> NSInteger {
                1
            }

            #[unsafe(method_id(previewPanel:previewItemAtIndex:))]
            fn item(&self, _panel: &AnyObject, _ix: NSInteger) -> Retained<NSURL> {
                self.ivars().clone()
            }
        }
    );

    thread_local! {
        /// The panel does not keep it.
        static SHOWN: RefCell<Option<Retained<Shown>>> = const { RefCell::new(None) };
    }

    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let Some(class) = AnyClass::get(c"QLPreviewPanel") else {
        return;
    };
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let shown = Shown::alloc(main).set_ivars(url);
    // SAFETY: the messages and their types are the ones that QLPreviewPanel documents. It is used
    // on the main thread, and what it shows outlives its use of it.
    unsafe {
        let shown: Retained<Shown> = msg_send![super(shown), init];
        let panel: Option<Retained<AnyObject>> = msg_send![class, sharedPreviewPanel];
        let Some(panel) = panel else { return };
        let () = msg_send![&panel, setDataSource: &*shown];
        SHOWN.set(Some(shown));
        let () = msg_send![&panel, reloadData];
        let () = msg_send![&panel, makeKeyAndOrderFront: None::<&AnyObject>];
    }
}

#[cfg(not(target_os = "macos"))]
pub fn quick_look(path: &std::path::Path, cx: &gpui_kit::App) {
    cx.open_with_system(path);
}

/// An entry of a menu: its name, and the key that does the same, which is shown beside it.
pub struct Entry {
    pub name: String,
    pub key: &'static str,
}

/// Shows a menu where the mouse is and waits until it is gone. Tells which entry was chosen. `None`
/// among the entries is a line. macOS draws it, because the page covers everything that GPUI draws.
#[cfg(target_os = "macos")]
pub fn menu(entries: &[Option<Entry>]) -> Option<usize> {
    use std::cell::Cell;

    use objc2::{
        DefinedClass as _, MainThreadMarker, MainThreadOnly as _, define_class, msg_send,
        rc::Retained, runtime::NSObject, sel,
    };
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSMenu, NSMenuItem};
    use objc2_foundation::{NSObjectProtocol, NSString};

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = objc2::MainThreadOnly]
        #[ivars = Cell<Option<usize>>]
        struct Chosen;

        unsafe impl NSObjectProtocol for Chosen {}

        impl Chosen {
            #[unsafe(method(choose:))]
            fn choose(&self, item: &NSMenuItem) {
                self.ivars().set(usize::try_from(item.tag()).ok());
            }
        }
    );

    let main = MainThreadMarker::new()?;
    let chosen = Chosen::alloc(main).set_ivars(Cell::new(None));
    // SAFETY: this is how every NSObject begins.
    let chosen: Retained<Chosen> = unsafe { msg_send![super(chosen), init] };
    let menu = NSMenu::new(main);
    for (ix, entry) in entries.iter().enumerate() {
        let Some(entry) = entry else {
            menu.addItem(&NSMenuItem::separatorItem(main));
            continue;
        };
        let key = entry.key.trim_start_matches('⌘');
        let with = match key == entry.key {
            true => NSEventModifierFlags::empty(),
            false => NSEventModifierFlags::Command,
        };
        // Names of keys, such as "Enter", are not something to type.
        let key = match key {
            "Delete" => "\u{8}",
            _ if key.chars().count() == 1 => key,
            _ => "",
        };
        // SAFETY: the target has this method, and lives until the menu is gone.
        unsafe {
            let item = menu.addItemWithTitle_action_keyEquivalent(
                &NSString::from_str(&entry.name),
                Some(sel!(choose:)),
                &NSString::from_str(&key.to_lowercase()),
            );
            item.setKeyEquivalentModifierMask(with);
            item.setTarget(Some(&chosen));
            item.setTag(ix as isize);
        }
    }
    menu.popUpMenuPositioningItem_atLocation_inView(None, NSEvent::mouseLocation(), None);
    chosen.ivars().get()
}

#[cfg(not(target_os = "macos"))]
pub fn menu(_: &[Option<Entry>]) -> Option<usize> {
    None
}
