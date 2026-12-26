// Prints the words in a picture, one line of text for each line.
import AppKit
import Vision

guard let image = NSImage(contentsOfFile: CommandLine.arguments[1])?.cgImage(forProposedRect: nil, context: nil, hints: nil)
else { exit(1) }
let request = VNRecognizeTextRequest()
request.recognitionLevel = .accurate
request.usesLanguageCorrection = false
do {
    try VNImageRequestHandler(cgImage: image).perform([request])
} catch {
    // The better way needs a model that macOS sometimes fails to load. This one has none.
    request.recognitionLevel = .fast
    try VNImageRequestHandler(cgImage: image).perform([request])
}
for found in request.results ?? [] { print(found.topCandidates(1).first?.string ?? "") }
