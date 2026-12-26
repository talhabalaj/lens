// Presses what macOS draws in a window of Lens: the toolbar, the search field and the settings. It asks the
// controls themselves, as VoiceOver does, so the mouse stays where it is and no window comes to the front.
//
//     native.swift PID list                 what there is: kind, name, value, and whether it is off
//     native.swift PID trusted              whether this may ask at all
//     native.swift PID press NAME           a button, a checkbox, a tab, a menu item
//     native.swift PID choose NAME ITEM     in a pop-up menu
//     native.swift PID type NAME TEXT       into a field
import ApplicationServices
import Foundation

func fail(_ why: String) -> Never {
    print(why)
    exit(1)
}

let arguments = Array(CommandLine.arguments.dropFirst())
guard arguments.count > 1, let pid = pid_t(arguments[0]) else { fail("Which process, and what?") }
guard AXIsProcessTrusted() else {
    fail("Allow Accessibility for the program that runs this, in System Settings, Privacy & Security")
}
// Behind the lock, macOS draws no windows, and what it says about them has no end.
let session = CGSessionCopyCurrentDictionary() as? [String: Any]
if session?["CGSSessionScreenIsLocked"] as? Bool == true { fail("The screen is locked") }
if arguments[1] == "trusted" { exit(0) }

func get(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    AXUIElementCopyAttributeValue(element, name as CFString, &value)
    return value
}
func children(_ element: AXUIElement) -> [AXUIElement] {
    get(element, kAXChildrenAttribute) as? [AXUIElement] ?? []
}
func role(_ element: AXUIElement) -> String {
    (get(element, kAXRoleAttribute) as? String ?? "?").replacingOccurrences(of: "AX", with: "")
}
func names(_ element: AXUIElement) -> [String] {
    // The search field and the three round buttons of a window only have a kind.
    let all = [kAXSubroleAttribute, kAXTitleAttribute, kAXDescriptionAttribute, kAXHelpAttribute, kAXIdentifierAttribute]
    let own = all.compactMap { get(element, $0) as? String }
    // A pop-up has its name in a text beside it.
    let label = get(element, kAXTitleUIElementAttribute).flatMap {
        get($0 as! AXUIElement, kAXValueAttribute) as? String
    }
    let given = (own + [label].compactMap { $0 }).filter { !$0.isEmpty && $0 != "AXToolbarButton" }
    return given.map { $0.hasPrefix("AX") ? String($0.dropFirst(2)) : $0 }
}

let useful = [
    "Button", "CheckBox", "RadioButton", "PopUpButton", "MenuButton", "TextField", "MenuItem", "Sheet", "StaticText",
]
var found: [(window: String, element: AXUIElement)] = []
var seen = Set<AXUIElement>()
let end = Date() + 15
func walk(_ element: AXUIElement, _ window: String, _ depth: Int) {
    // Something can be its own grandchild.
    guard seen.insert(element).inserted else { return }
    if Date() > end { fail("macOS takes too long to say what is in the window") }
    let what = role(element)
    if useful.contains(what) { found.append((window, element)) }
    if what == "?" || what == "WebArea" { return }
    if depth < 14 { children(element).forEach { walk($0, window, depth + 1) } }
}
// For every element. The page with a message belongs to another process, which may be asleep.
AXUIElementSetMessagingTimeout(AXUIElementCreateSystemWide(), 1)
let app = AXUIElementCreateApplication(pid)
for window in get(app, kAXWindowsAttribute) as? [AXUIElement] ?? [] {
    walk(window, get(window, kAXTitleAttribute) as? String ?? "", 0)
}

func one(_ name: String, _ roles: [String]) -> AXUIElement {
    let fits = found.filter { roles.contains(role($0.element)) }
    let exact = fits.first { names($0.element).contains(name) }
    let begins = fits.first { names($0.element).contains { $0.hasPrefix(name) } }
    guard let it = exact ?? begins else { fail("There is no “\(name)”. Ask for the list") }
    return it.element
}
func press(_ element: AXUIElement) {
    if get(element, kAXEnabledAttribute) as? Bool == false { fail("It is off") }
    let result = AXUIElementPerformAction(element, kAXPressAction as CFString)
    // An action that opens a question does not answer until that is closed.
    guard result == .success || result == .cannotComplete else { fail("It can't be pressed: \(result.rawValue)") }
}

switch (arguments[1], arguments.count) {
case ("list", 2):
    for (window, element) in found {
        let value = get(element, kAXValueAttribute).map { " = \($0)" } ?? ""
        let off = get(element, kAXEnabledAttribute) as? Bool == false ? " (off)" : ""
        print("[\(window)] \(role(element)) \(names(element).joined(separator: " | "))\(value)\(off)")
    }
case ("press", 3):
    press(one(arguments[2], ["Button", "CheckBox", "RadioButton", "MenuButton", "MenuItem"]))
case ("choose", 4):
    let menu = one(arguments[2], ["PopUpButton", "MenuButton"])
    press(menu)
    // It opens in its own time, and is empty until then.
    var items: [AXUIElement] = []
    for _ in 0..<40 where items.isEmpty {
        usleep(100_000)
        items = children(menu).flatMap(children)
    }
    guard let item = items.first(where: { names($0).contains(arguments[3]) }) else {
        // Or the next press would only close it.
        children(menu).forEach { AXUIElementPerformAction($0, kAXCancelAction as CFString) }
        fail("It has: " + items.flatMap(names).joined(separator: ", "))
    }
    press(item)
case ("type", 4):
    let field = one(arguments[2], ["TextField"])
    AXUIElementSetAttributeValue(field, kAXFocusedAttribute as CFString, kCFBooleanTrue)
    usleep(300_000)
    let result = AXUIElementSetAttributeValue(field, kAXValueAttribute as CFString, arguments[3] as CFString)
    guard result == .success else { fail("Nothing can be typed there: \(result.rawValue)") }
default:
    fail("What is \(arguments.dropFirst().joined(separator: " "))?")
}
