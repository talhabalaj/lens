//! The toolbar of the window, which is the one of macOS with all that it does by itself: the glass
//! that answers to the mouse, the search field, and the menu for what finds no room. The module
//! `toolbar` says what is in it.

use gpui_kit::SharedString;

/// What can be pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    Sidebar,
    Back,
    More,
    New,
    Reply,
    ReplyAll,
    Forward,
    Done,
    Trash,
    Spam,
    Label,
    Star,
    Send,
    Attach,
    Discard,
}

/// The window that it is for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Use {
    Mail,
    /// The one that a mail is written in: no title, and no search.
    Letter,
}

/// How it looks at the moment.
#[derive(Clone, PartialEq)]
pub struct Button {
    pub tool: Tool,
    /// The name of one of Apple's symbols.
    pub icon: &'static str,
    pub name: &'static str,
    pub key: SharedString,
    pub works: bool,
}

/// What the user did there.
#[derive(Debug)]
pub enum Did {
    Press(Tool),
    /// The keyboard is in the search field now.
    Search,
    Type(String),
    /// A key with a meaning of its own while words are typed, by its name in GPUI.
    Key(&'static str),
}

/// Tools beside each other share a sheet of glass.
pub type Group = Vec<Tool>;

/// Everything about it. macOS is only told what is new.
#[derive(Clone, Default, PartialEq)]
pub struct Shown {
    pub title: String,
    pub says: String,
    /// Where the sidebar ends, and where the list does if a message is beside it.
    pub dividers: [Option<f32>; 2],
    pub buttons: Vec<Button>,
    /// At the end of the list, and then above the message.
    pub list: Vec<Group>,
    pub message: Vec<Group>,
    /// The words in the search field, if there is one.
    pub search: Option<String>,
    /// The keyboard belongs in it.
    pub typing: bool,
    /// Unless it is the one of the Mac.
    pub dark: Option<bool>,
    /// The colour of the button to send with.
    pub tint: Option<gpui_kit::Rgba>,
}

#[cfg(target_os = "macos")]
pub use native::Bar;

#[cfg(target_os = "macos")]
mod native {
    use std::{cell::RefCell, collections::HashMap};

    use async_channel::Sender;
    use gpui_kit::Window;
    use objc2::{
        DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
        runtime::ProtocolObject, sel,
    };
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization as _, NSAppearanceNameAqua,
        NSAppearanceNameDarkAqua, NSAutoresizingMaskOptions, NSColor, NSControlTextEditingDelegate,
        NSEvent, NSEventMask, NSEventModifierFlags, NSImage, NSResponder, NSSearchField,
        NSSearchFieldDelegate, NSSearchToolbarItem, NSSplitViewController, NSSplitViewItem,
        NSTextFieldDelegate, NSTitlebarSeparatorStyle, NSToolbar, NSToolbarDelegate,
        NSToolbarDisplayMode, NSToolbarFlexibleSpaceItemIdentifier, NSToolbarItem,
        NSToolbarItemGroup, NSToolbarItemGroupControlRepresentation,
        NSToolbarItemGroupSelectionMode, NSToolbarItemStyle,
        NSToolbarSidebarTrackingSeparatorItemIdentifier, NSTrackingSeparatorToolbarItem, NSView,
        NSViewController, NSWindow, NSWindowOrderingMode, NSWindowTitleVisibility,
        NSWindowToolbarStyle,
    };
    use objc2_foundation::{
        NSArray, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
    };

    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::{Button, Did, Shown, Tool, Use};

    const SEARCH: &str = "search";
    const LIST_END: &str = "list-end";

    struct Hears {
        did: Sender<Did>,
        items: RefCell<HashMap<String, Retained<NSToolbarItem>>>,
        /// The tools in each item.
        groups: RefCell<HashMap<String, Vec<Tool>>>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = Hears]
        struct Hearer;

        unsafe impl NSObjectProtocol for Hearer {}

        unsafe impl NSToolbarDelegate for Hearer {
            #[unsafe(method_id(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:))]
            fn item(
                &self,
                _: &NSToolbar,
                id: &NSString,
                _: bool,
            ) -> Option<Retained<NSToolbarItem>> {
                self.ivars().items.borrow().get(&id.to_string()).cloned()
            }

            #[unsafe(method_id(toolbarDefaultItemIdentifiers:))]
            fn usual(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> {
                NSArray::new()
            }

            #[unsafe(method_id(toolbarAllowedItemIdentifiers:))]
            fn allowed(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> {
                let items = self.ivars().items.borrow();
                let ids: Vec<_> = items.keys().map(|id| NSString::from_str(id)).collect();
                NSArray::from_retained_slice(&ids)
            }
        }

        unsafe impl NSControlTextEditingDelegate for Hearer {
            #[unsafe(method(controlTextDidChange:))]
            fn typed(&self, note: &NSNotification) {
                let field = note.object().and_then(|it| it.downcast::<NSSearchField>().ok());
                if let Some(field) = field {
                    let _ = self.ivars().did.try_send(Did::Type(field.stringValue().to_string()));
                }
            }
        }
        unsafe impl NSTextFieldDelegate for Hearer {}
        unsafe impl NSSearchFieldDelegate for Hearer {}

        impl Hearer {
            #[unsafe(method(press:))]
            fn press(&self, item: &NSToolbarItem) {
                let group = item.downcast_ref::<NSToolbarItemGroup>();
                let at = usize::try_from(group.map_or(0, NSToolbarItemGroup::selectedIndex));
                let id = item.itemIdentifier().to_string();
                let groups = self.ivars().groups.borrow();
                let tool = at.ok().and_then(|at| groups.get(&id)?.get(at));
                if let Some(tool) = tool {
                    let _ = self.ivars().did.try_send(Did::Press(*tool));
                }
            }
        }
    );

    define_class!(
        /// Tells when it gets the keyboard, which a text field of macOS only does at the first letter.
        #[unsafe(super(NSSearchField))]
        #[thread_kind = MainThreadOnly]
        #[ivars = Sender<Did>]
        struct Field;

        impl Field {
            #[unsafe(method(becomeFirstResponder))]
            fn becomes_first(&self) -> bool {
                let _ = self.ivars().try_send(Did::Search);
                // SAFETY: what the method of the same name promises.
                unsafe { msg_send![super(self), becomeFirstResponder] }
            }
        }
    );

    fn window_of(window: &Window) -> Option<Retained<NSWindow>> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };
        // SAFETY: it is the live view that GPUI draws this window in, and this is the main thread.
        unsafe { handle.ns_view.cast::<NSView>().as_ref() }.window()
    }

    pub struct Bar {
        main: MainThreadMarker,
        window: Retained<NSWindow>,
        toolbar: Retained<NSToolbar>,
        hearer: Retained<Hearer>,
        search: Retained<NSSearchToolbarItem>,
        field: Retained<Field>,
        /// Nobody sees it. The dividers in the toolbar follow the ones of a view like this, and the title
        /// begins after its sidebar.
        split: Retained<NSSplitViewController>,
        /// Has the keyboard when the search field does not.
        rest: Option<Retained<NSResponder>>,
        shown: RefCell<Shown>,
    }

    impl Bar {
        pub fn new(window: &Window, place: Use, did: Sender<Did>) -> Option<Self> {
            let main = MainThreadMarker::new()?;
            let window = window_of(window)?;
            let hearer = Hearer::alloc(main).set_ivars(Hears {
                did: did.clone(),
                items: RefCell::default(),
                groups: RefCell::default(),
            });
            // SAFETY: this is how every NSObject begins.
            let hearer: Retained<Hearer> = unsafe { msg_send![super(hearer), init] };

            let frame = NSRect::new(NSPoint::ZERO, NSSize::new(200., 28.));
            let field = Field::alloc(main).set_ivars(did.clone());
            // SAFETY: the initializer of its superclass, with the frame that it takes.
            let field: Retained<Field> = unsafe { msg_send![super(field), initWithFrame: frame] };
            field.setPlaceholderString(Some(&NSString::from_str("Search")));
            // SAFETY: `Bar` keeps the delegate for as long as the field.
            unsafe { field.setDelegate(Some(ProtocolObject::from_ref(&*hearer))) };
            let search = NSSearchToolbarItem::initWithItemIdentifier(
                NSSearchToolbarItem::alloc(main),
                &NSString::from_str(SEARCH),
            );
            search.setSearchField(&field);
            search.setPreferredWidthForSearchField(230.);
            search.setToolTip(Some(&NSString::from_str("Search  /")));

            let content = window.contentView()?;
            let split = NSSplitViewController::new(main);
            for at in 0..3 {
                let part = NSViewController::new(main);
                part.setView(&NSView::new(main));
                let part = match at {
                    0 => NSSplitViewItem::sidebarWithViewController(&part),
                    _ => NSSplitViewItem::splitViewItemWithViewController(&part),
                };
                split.addSplitViewItem(&part);
            }
            let columns = split.view();
            // Wider than any window, because its columns would keep the window from getting narrow.
            let mut frame = content.bounds();
            frame.size.width = 10_000.;
            columns.setFrame(frame);
            columns.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
            content.addSubview_positioned_relativeTo(&columns, NSWindowOrderingMode::Below, None);

            // macOS keeps toolbars of the same name alike: what is taken from one leaves the others too.
            let name = match place {
                Use::Mail => "mail".to_owned(),
                Use::Letter => format!("letter-{}", window.windowNumber()),
            };
            let toolbar =
                NSToolbar::initWithIdentifier(NSToolbar::alloc(main), &NSString::from_str(&name));
            toolbar.setDelegate(Some(ProtocolObject::from_ref(&*hearer)));
            toolbar.setDisplayMode(NSToolbarDisplayMode::IconOnly);
            toolbar.setAllowsUserCustomization(false);
            window.setToolbarStyle(NSWindowToolbarStyle::Unified);
            window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
            window.setTitleVisibility(match place {
                Use::Mail => NSWindowTitleVisibility::Visible,
                Use::Letter => NSWindowTitleVisibility::Hidden,
            });
            window.setToolbar(Some(&toolbar));

            let bar = Self {
                main,
                rest: window.firstResponder(),
                window,
                toolbar,
                hearer,
                search,
                field,
                split,
                shown: RefCell::default(),
            };
            bar.keep(SEARCH, bar.search.clone().into_super());
            let divider = NSTrackingSeparatorToolbarItem::trackingSeparatorToolbarItemWithIdentifier_splitView_dividerIndex(
                &NSString::from_str(LIST_END),
                &bar.split.splitView(),
                1,
            );
            bar.keep(LIST_END, divider.into_super());
            if place == Use::Mail {
                bar.watch_keys(did);
            }
            Some(bar)
        }

        fn keep(&self, id: &str, item: Retained<NSToolbarItem>) {
            self.hearer
                .ivars()
                .items
                .borrow_mut()
                .insert(id.into(), item);
        }

        /// GPUI would take the shortcuts for editing, and the page of a message the arrows. While words
        /// are typed the first belong to this field, and the others mean something in the results.
        fn watch_keys(&self, did: Sender<Did>) {
            let (window, field) = (self.window.clone(), self.field.clone());
            let handler = block2::RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| {
                let pass = event.as_ptr();
                // SAFETY: AppKit passes an event that lives through this call.
                let event = unsafe { event.as_ref() };
                let Some(editor) = field.currentEditor().filter(|_| window.isKeyWindow()) else {
                    return pass;
                };
                let with = event.modifierFlags();
                let key = event.charactersIgnoringModifiers();
                let key = key.map_or_default(|key| key.to_string());
                if with.contains(NSEventModifierFlags::Command) {
                    // SAFETY: each is a method of every text view, for which the sender does not matter.
                    unsafe {
                        match &*key {
                            "a" => editor.selectAll(None),
                            "c" => editor.copy(None),
                            "x" => editor.cut(None),
                            "v" => editor.paste(None),
                            _ => return pass,
                        }
                    }
                    return std::ptr::null_mut();
                }
                // These finish a word in Chinese or Japanese first.
                // SAFETY: the field editor is an NSTextView, which has this method.
                let composing: bool = unsafe { msg_send![&*editor, hasMarkedText] };
                let name = match &*key {
                    _ if composing => return pass,
                    "\u{1b}" => "escape",
                    "\r" | "\u{3}" => "enter",
                    "\t" => "tab",
                    "\u{f701}" => "down",
                    _ => return pass,
                };
                let _ = did.try_send(Did::Key(name));
                std::ptr::null_mut()
            });
            // SAFETY: the handler returns the event that it was given, or none to end it there.
            let monitor = unsafe {
                NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                    NSEventMask::KeyDown,
                    &handler,
                )
            };
            #[expect(clippy::mem_forget, reason = "it stays for as long as the app runs")]
            std::mem::forget(monitor);
        }

        /// Makes it like this.
        pub fn show(&self, new: Shown) {
            let old = self.shown.replace(new.clone());
            if old == new {
                return;
            }
            if old.title != new.title {
                self.window.setTitle(&NSString::from_str(&new.title));
            }
            if old.says != new.says {
                self.window.setSubtitle(&NSString::from_str(&new.says));
            }
            if old.dark != new.dark {
                // SAFETY: the names are constants of AppKit.
                let name = |dark| unsafe {
                    match dark {
                        true => NSAppearanceNameDarkAqua,
                        false => NSAppearanceNameAqua,
                    }
                };
                let look = new
                    .dark
                    .and_then(|it| NSAppearance::appearanceNamed(name(it)));
                self.window.setAppearance(look.as_deref());
            }
            if old.dividers != new.dividers {
                self.divide(new.dividers);
            }
            let arranged = |it: &Shown| {
                let dividers = it.dividers.map(|it| it.is_some());
                let has = it.buttons.iter().map(|it| it.tool).collect::<Vec<_>>();
                (
                    dividers,
                    it.list.clone(),
                    it.message.clone(),
                    it.search.is_some(),
                    has,
                )
            };
            if arranged(&old) != arranged(&new) {
                self.arrange(&new);
            }
            let buttons = new.buttons.iter();
            for button in buttons.filter(|it| !old.buttons.contains(it)) {
                self.dress(button);
            }
            if let Some(words) = &new.search
                && self.field.stringValue().to_string() != *words
            {
                self.field.setStringValue(&NSString::from_str(words));
            }
            if old.typing != new.typing {
                self.give_keyboard(new.typing);
            }
        }

        pub fn give_keyboard(&self, typing: bool) {
            let has = self.field.currentEditor().is_some();
            if typing && !has {
                self.search.beginSearchInteraction();
            } else if !typing && has {
                self.search.endSearchInteraction();
                self.window.makeFirstResponder(self.rest.as_deref());
            }
        }

        fn divide(&self, at: [Option<f32>; 2]) {
            let parts = self.split.splitViewItems().to_vec();
            let [sidebar, list, _] = &*parts else { return };
            sidebar.setCollapsed(at[0].is_none());
            let first = at[0].map_or(0., f64::from);
            for (part, width) in [
                (sidebar, at[0].map(f64::from)),
                (list, at[1].map(|end| f64::from(end) - first)),
            ] {
                let width = width.unwrap_or(1.);
                // The most first, because it is never less than the least.
                part.setMaximumThickness(width.max(part.minimumThickness()));
                part.setMinimumThickness(width);
                part.setMaximumThickness(width);
            }
            // Or the buttons that come next find no room where the columns were before.
            self.split.view().layoutSubtreeIfNeeded();
        }

        /// The name of the item with these tools.
        fn id(group: &[Tool]) -> String {
            group.iter().map(|it| format!("{it:?}")).collect()
        }

        fn arrange(&self, new: &Shown) {
            // SAFETY: a constant of AppKit.
            let space = unsafe { NSToolbarFlexibleSpaceItemIdentifier }.to_string();
            let has = |tool: Tool| new.buttons.iter().any(|it| it.tool == tool);
            let mut order: Vec<String> = vec![];
            if has(Tool::Sidebar) {
                if new.dividers[0].is_some() {
                    order.push(space.clone());
                }
                let id = self.group(&[Tool::Sidebar]);
                // Beside the buttons of the window if it is hidden, before the title.
                if let Some(item) = self.hearer.ivars().items.borrow().get(&id) {
                    item.setNavigational(new.dividers[0].is_none());
                }
                order.push(id);
            }
            if new.dividers[0].is_some() {
                // SAFETY: a constant of AppKit, which makes the item itself.
                let end = unsafe { NSToolbarSidebarTrackingSeparatorItemIdentifier };
                order.push(end.to_string());
            }
            if has(Tool::Back) {
                order.push(self.group(&[Tool::Back]));
            }
            order.push(space.clone());
            order.extend(new.list.iter().map(|group| self.group(group)));
            if new.dividers[1].is_some() {
                order.push(LIST_END.into());
            } else if new.search.is_none() {
                order.push(space.clone());
            }
            order.extend(new.message.iter().map(|group| self.group(group)));
            if new.search.is_some() {
                if new.dividers[1].is_some() {
                    order.push(space);
                }
                order.push(SEARCH.into());
            }
            for ix in (0..self.toolbar.items().len()).rev() {
                self.toolbar.removeItemAtIndex(ix as isize);
            }
            for (ix, id) in order.iter().enumerate() {
                self.toolbar
                    .insertItemWithItemIdentifier_atIndex(&NSString::from_str(id), ix as isize);
            }
        }

        /// The item for these, which is made the first time.
        fn group(&self, tools: &[Tool]) -> String {
            let id = Self::id(tools);
            if self.hearer.ivars().items.borrow().contains_key(&id) {
                return id;
            }
            let name = NSString::from_str(&id);
            let item = match tools {
                [tool] => {
                    let item = NSToolbarItem::initWithItemIdentifier(
                        NSToolbarItem::alloc(self.main),
                        &name,
                    );
                    item.setBordered(true);
                    item.setNavigational(*tool == Tool::Back);
                    // SAFETY: the target has this method, and `Bar` keeps it for as long as the item.
                    unsafe {
                        item.setTarget(Some(&self.hearer));
                        item.setAction(Some(sel!(press:)));
                    }
                    item
                }
                _ => {
                    // The real ones come with the names.
                    let images: Vec<_> = tools.iter().map(|_| NSImage::new()).collect();
                    // SAFETY: as above.
                    let group = unsafe {
                        NSToolbarItemGroup::groupWithItemIdentifier_images_selectionMode_labels_target_action(
                            &name,
                            &NSArray::from_retained_slice(&images),
                            NSToolbarItemGroupSelectionMode::Momentary,
                            None,
                            Some(&self.hearer),
                            Some(sel!(press:)),
                            self.main,
                        )
                    };
                    // By itself it becomes a menu without a name when there is little room.
                    group.setControlRepresentation(
                        NSToolbarItemGroupControlRepresentation::Expanded,
                    );
                    group.into_super()
                }
            };
            item.setAutovalidates(false);
            let groups = &self.hearer.ivars().groups;
            groups.borrow_mut().insert(id.clone(), tools.to_vec());
            self.keep(&id, item);
            for button in &self.shown.borrow().buttons {
                if tools.contains(&button.tool) {
                    self.dress(button);
                }
            }
            id
        }

        /// Gives each item of this tool its symbol and name.
        fn dress(&self, button: &Button) {
            let name = NSString::from_str(button.name);
            let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(button.icon),
                Some(&name),
            );
            let tip = format!("{}  {}", button.name, button.key);
            let tip = NSString::from_str(tip.trim_end());
            let hears = self.hearer.ivars();
            for (id, item) in &*hears.items.borrow() {
                let groups = hears.groups.borrow();
                let at = groups
                    .get(id)
                    .and_then(|it| it.iter().position(|it| *it == button.tool));
                let Some(at) = at else { continue };
                let group = item.downcast_ref::<NSToolbarItemGroup>();
                let item = match group {
                    Some(group) => {
                        // For the menu with what finds no room.
                        if at == 0 {
                            group.setLabel(&name);
                        }
                        group.subitems().objectAtIndex(at)
                    }
                    None => item.clone(),
                };
                item.setAutovalidates(false);
                item.setImage(image.as_deref());
                item.setLabel(&name);
                item.setToolTip(Some(&tip));
                item.setEnabled(button.works);
                // Only macOS 26 and later have it.
                if button.tool == Tool::Send && item.respondsToSelector(sel!(setStyle:)) {
                    let tint = self.shown.borrow().tint.map(|it| {
                        let [red, green, blue] = [it.r, it.g, it.b].map(f64::from);
                        NSColor::colorWithSRGBRed_green_blue_alpha(red, green, blue, 1.)
                    });
                    item.setStyle(NSToolbarItemStyle::Prominent);
                    item.setBackgroundTintColor(tint.as_deref());
                }
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub struct Bar;

#[cfg(not(target_os = "macos"))]
#[expect(clippy::unused_self, reason = "there is none")]
impl Bar {
    pub fn show(&self, _: Shown) {}
    pub fn give_keyboard(&self, _: bool) {}
}
