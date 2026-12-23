// Prints the number of the largest window of a process, for `screencapture -l`.
import CoreGraphics
import Foundation

let pid = Int(CommandLine.arguments[1])!
let windows = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as! [[String: Any]]
let own = windows.filter { $0["kCGWindowOwnerPID"] as? Int == pid }
func area(_ window: [String: Any]) -> Double {
    let bounds = window["kCGWindowBounds"] as! [String: Any]
    return (bounds["Width"] as! Double) * (bounds["Height"] as! Double)
}
if let window = own.max(by: { area($0) < area($1) }), area(window) > 90_000 {
    print(window["kCGWindowNumber"]!)
}
