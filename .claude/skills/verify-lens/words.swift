// Prints the words in a picture, one line of text for each line.
import AppKit
import Vision

guard let image = NSImage(contentsOfFile: CommandLine.arguments[1])?.cgImage(forProposedRect: nil, context: nil, hints: nil)
else { exit(1) }
let request = VNRecognizeTextRequest()
request.recognitionLevel = .accurate
request.usesLanguageCorrection = false
try VNImageRequestHandler(cgImage: image).perform([request])
for found in request.results ?? [] { print(found.topCandidates(1).first?.string ?? "") }
