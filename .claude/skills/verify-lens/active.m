// Loaded into the test app only. Its windows look as if somebody used them, without taking the keyboard
// from anybody: macOS draws glass, titles and buttons flat and grey in all other windows.
//
// And nobody sees them, because they are behind the picture of the desktop. There they are still drawn, answer
// to Accessibility and can be photographed, unlike hidden ones. `LENS_SHOW=1 lens start` leaves them in front.
#import <AppKit/AppKit.h>
#import <objc/runtime.h>

static BOOL yes(id self, SEL name) { return YES; }
static void nothing(id self, SEL name) {}
static void nothing_with(id self, SEL name, BOOL others) {}

static void (*set_level)(id, SEL, NSInteger);
static void (*order)(id, SEL, NSWindowOrderingMode, NSInteger);

static NSInteger behind(void) { return CGWindowLevelForKey(kCGDesktopWindowLevelKey) - 1; }
static void set_level_behind(id self, SEL name, NSInteger level) { set_level(self, name, behind()); }
static void order_behind(id self, SEL name, NSWindowOrderingMode mode, NSInteger other) {
    if (mode != NSWindowOut) set_level(self, @selector(setLevel:), behind());
    order(self, name, mode, other);
}

// Not in the Dock, and never the app in front.
static BOOL (*set_policy)(id, SEL, NSInteger);
static BOOL stay_accessory(id self, SEL name, NSInteger policy) {
    return set_policy(self, name, NSApplicationActivationPolicyAccessory);
}

// An open menu takes the keyboard from everybody, also one that nobody sees. So `lens native choose` says
// what it wants as the value of the button, and gets the same as with a click on that item.
static void choose(NSPopUpButton *button, SEL name, id value) {
    NSInteger at = [value isKindOfClass:NSString.class] ? [button indexOfItemWithTitle:value] : -1;
    if (at < 0 || !button.enabled || ![button itemAtIndex:at].enabled) return;
    [button selectItemAtIndex:at];
    [button sendAction:button.action to:button.target];
}
static void choose_in_cell(NSPopUpButtonCell *cell, SEL name, id value) {
    choose((NSPopUpButton *)cell.controlView, name, value);
}
typedef BOOL (*Allowed)(id, SEL, SEL);
static Allowed allowed, allowed_in_cell;
static BOOL can_choose(id self, SEL name, SEL asked) {
    return asked == @selector(setAccessibilityValue:) || allowed(self, name, asked);
}
static BOOL can_choose_in_cell(id self, SEL name, SEL asked) {
    return asked == @selector(setAccessibilityValue:) || allowed_in_cell(self, name, asked);
}
// Tells what the class did before, which may be what it has from the one above it.
static IMP add(Class class, SEL name, IMP with) {
    Method method = class_getInstanceMethod(class, name);
    IMP before = method_getImplementation(method);
    if (!class_addMethod(class, name, with, method_getTypeEncoding(method))) method_setImplementation(method, with);
    return before;
}

static IMP replace(Class class, SEL name, IMP with) {
    Method method = class_getInstanceMethod(class, name);
    return method ? method_setImplementation(method, with) : NULL;
}

__attribute__((constructor)) static void look_active(void) {
    // Not into the programs that it starts. macOS sees to that for its own, but not on a Mac without its protection,
    // such as those of Namespace, and there /bin/sh ends at once with this in it.
    unsetenv("DYLD_INSERT_LIBRARIES");
    for (NSString *name in @[ @"_hasActiveAppearance", @"hasKeyAppearance", @"hasMainAppearance",
                              @"_hasKeyAppearance", @"_hasMainAppearance",
                              @"_hasActiveAppearanceIgnoringKeyFocus" ])
        replace(NSWindow.class, NSSelectorFromString(name), (IMP)yes);
    if (getenv("LENS_SHOW")) return;
    set_level = (void *)replace(NSWindow.class, @selector(setLevel:), (IMP)set_level_behind);
    order = (void *)replace(NSWindow.class, @selector(orderWindow:relativeTo:), (IMP)order_behind);
    set_policy = (void *)replace(NSApplication.class, @selector(setActivationPolicy:), (IMP)stay_accessory);
    add(NSPopUpButton.class, @selector(setAccessibilityValue:), (IMP)choose);
    add(NSPopUpButtonCell.class, @selector(setAccessibilityValue:), (IMP)choose_in_cell);
    allowed = (Allowed)add(NSPopUpButton.class, @selector(isAccessibilitySelectorAllowed:), (IMP)can_choose);
    allowed_in_cell =
        (Allowed)add(NSPopUpButtonCell.class, @selector(isAccessibilitySelectorAllowed:), (IMP)can_choose_in_cell);
    replace(NSApplication.class, @selector(activate), (IMP)nothing);
    replace(NSApplication.class, @selector(activateIgnoringOtherApps:), (IMP)nothing_with);
}
