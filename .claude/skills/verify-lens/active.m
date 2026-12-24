// Loaded into the test app only. Its windows look as if somebody used them, without taking the keyboard
// from anybody: macOS draws glass, titles and buttons flat and grey in all other windows.
#import <AppKit/AppKit.h>
#import <objc/runtime.h>

static BOOL yes(id self, SEL name) { return YES; }

__attribute__((constructor)) static void look_active(void) {
    for (NSString *name in @[ @"_hasActiveAppearance", @"hasKeyAppearance", @"hasMainAppearance",
                              @"_hasKeyAppearance", @"_hasMainAppearance",
                              @"_hasActiveAppearanceIgnoringKeyFocus" ]) {
        Method method = class_getInstanceMethod(NSWindow.class, NSSelectorFromString(name));
        if (method) method_setImplementation(method, (IMP)yes);
    }
}
