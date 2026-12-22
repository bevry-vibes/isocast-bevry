import Foundation
import FoundationModels

let args = CommandLine.arguments
guard args.count >= 3 else {
    fputs("usage: foundation_translate_json <captions.json> <output.json> [--fresh]\n", stderr)
    exit(2)
}
let inputURL = URL(fileURLWithPath: args[1])
let outputURL = URL(fileURLWithPath: args[2])
let freshEach = args.contains("--fresh")
guard let data = try? Data(contentsOf: inputURL),
      var root = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
      let segments = root["segments"] as? [[String: Any]] else {
    fputs("could not parse captions JSON\n", stderr)
    exit(1)
}
let semaphore = DispatchSemaphore(value: 0)
Task {
    let model = SystemLanguageModel.default
    if case .unavailable(let reason) = model.availability {
        fputs("foundation models unavailable: \(reason)\n", stderr)
        semaphore.signal()
        return
    }
    let instructions = "You are a translator. Translate the user's English text into Indonesian. Preserve meaning, names, and tone. Reply with only the Indonesian translation."
    var translated: [[String: Any]] = []
    var times: [Double] = []
    let started = CFAbsoluteTimeGetCurrent()
    var sharedSession = LanguageModelSession(instructions: instructions)
    for segment in segments {
        let text = segment["text"] as? String ?? ""
        let session = freshEach ? LanguageModelSession(instructions: instructions) : sharedSession
        let start = CFAbsoluteTimeGetCurrent()
        do {
            let response = try await session.respond(to: text)
            let elapsed = (CFAbsoluteTimeGetCurrent() - start) * 1000.0
            times.append(elapsed)
            var copy = segment
            copy["translation"] = response.content
            copy["translation_ms"] = elapsed
            translated.append(copy)
            if freshEach {
                print(String(format: "%.0f ms | %@", elapsed, response.content))
            } else {
                print(String(format: "%.0f ms | %@", elapsed, response.content))
            }
        } catch {
            fputs("segment failed: \(error)\n", stderr)
            var copy = segment
            copy["translation"] = ""
            copy["translation_error"] = String(describing: error)
            translated.append(copy)
        }
        if !freshEach && segment["text"] as? String == segments.last?["text"] as? String {
            _ = sharedSession
        }
    }
    let total = CFAbsoluteTimeGetCurrent() - started
    root["segments"] = translated
    root["translation"] = [
        "model": "Apple Foundation Models (on-device, macOS 27)",
        "seconds": total,
        "per_segment_ms": times,
        "fresh_session_each": freshEach,
    ]
    let output = try JSONSerialization.data(withJSONObject: root, options: [.prettyPrinted, .sortedKeys])
    try output.write(to: outputURL)
    fputs(String(format: "total_seconds=%.2f\n", total), stderr)
    semaphore.signal()
}
semaphore.wait()
