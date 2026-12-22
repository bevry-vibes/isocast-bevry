import Foundation
import FoundationModels

let text = CommandLine.arguments.dropFirst().joined(separator: " ")
guard !text.isEmpty else {
    fputs("usage: foundation_translate <text>\n", stderr)
    exit(2)
}
let semaphore = DispatchSemaphore(value: 0)
Task {
    let model = SystemLanguageModel.default
    switch model.availability {
    case .available:
        break
    case .unavailable(let reason):
        print("unavailable: \(reason)")
        semaphore.signal()
        return
    @unknown default:
        print("unavailable: unknown")
        semaphore.signal()
        return
    }
    let start = CFAbsoluteTimeGetCurrent()
    let session = LanguageModelSession(instructions: "Translate the user's English text into Indonesian. Reply with only the translation.")
    do {
        let response = try await session.respond(to: text)
        print(response.content)
        fputs(String(format: "foundation_ms=%.1f\n", (CFAbsoluteTimeGetCurrent() - start) * 1000.0), stderr)
    } catch {
        fputs("error: \(error)\n", stderr)
    }
    semaphore.signal()
}
semaphore.wait()
