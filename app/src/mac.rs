//! The two things the app needs from macOS that GPUI does not offer. Elsewhere they do nothing.

/// Where macOS lets people allow this app's notifications.
pub const NOTIFICATION_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=me.balaj.Lens";

/// Tells whether the user, or macOS for them, refused notifications from this app.
#[cfg(target_os = "macos")]
pub fn ask_if_notifications_are_off(answer: impl Fn(bool) + Send + 'static) {
    use std::ptr::NonNull;

    use block2::RcBlock;
    use objc2_foundation::NSBundle;
    use objc2_user_notifications::{
        UNAuthorizationStatus, UNNotificationSettings, UNUserNotificationCenter,
    };

    // The notification center aborts programs that are not in an app bundle.
    if NSBundle::mainBundle().bundleIdentifier().is_none() {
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

/// Calls `moved` on every scroll, key press and click in the app, before anything reacts to it. The
/// page takes these for itself, so GPUI never sees them.
#[cfg(target_os = "macos")]
pub fn watch_scrolling(moved: impl Fn() + 'static) {
    use block2::RcBlock;
    use objc2_app_kit::{NSEvent, NSEventMask};

    let handler = RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| {
        // SAFETY: AppKit passes an event that lives through this call.
        take_keyboard(unsafe { event.as_ref() });
        moved();
        event.as_ptr()
    });
    // SAFETY: the handler returns the event it was given. Called on the main thread, where
    // AppKit also calls the handler.
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(
            NSEventMask::ScrollWheel | NSEventMask::KeyDown | NSEventMask::LeftMouseUp,
            &handler,
        )
    };
    // It stays for as long as the app runs.
    std::mem::forget(monitor);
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
pub fn watch_scrolling(_: impl Fn() + 'static) {}
