// Prints the number of a window of a process, for `screencapture -l`: the one in front that is as wide
// and as high as asked, or any if nothing is given.
import CoreGraphics
import Foundation

let pid = Int(CommandLine.arguments[1])!
let width = CommandLine.arguments.count > 2 ? Double(CommandLine.arguments[2]) : nil
let height = CommandLine.arguments.count > 3 ? Double(CommandLine.arguments[3]) : nil
// From the front to the back.
let windows = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as! [[String: Any]]
let found = windows.first {
    let bounds = $0["kCGWindowBounds"] as! [String: Any]
    let (wide, high) = (bounds["Width"] as! Double, bounds["Height"] as! Double)
    return $0["kCGWindowOwnerPID"] as? Int == pid && $0["kCGWindowLayer"] as? Int == 0
        && wide * high > 90_000 && (width == nil || wide == width) && (height == nil || high == height)
}
if let found { print(found["kCGWindowNumber"]!) }
