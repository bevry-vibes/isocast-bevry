import Foundation
import FoundationModels

let instructions = "You are a translator. Translate the user's English text into Indonesian. Preserve meaning, names, and tone. Reply with only the Indonesian translation."
let model = SystemLanguageModel.default
if case .unavailable(let reason) = model.availability {
    fputs("foundation models unavailable: \(reason)\n", stderr)
    exit(1)
}
func emit(_ value: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: value),
          let line = String(data: data, encoding: .utf8) else { return }
    print(line)
    fflush(stdout)
}
let semaphore = DispatchSemaphore(value: 0)
Task {
    let session = LanguageModelSession(instructions: instructions)
    emit(["ready": true])
    while let line = readLine(strippingNewline: true) {
        if line.isEmpty { continue }
        guard let data = line.data(using: .utf8),
              let request = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let text = request["text"] as? String else {
            emit(["error": "bad request"])
            continue
        }
        let started = CFAbsoluteTimeGetCurrent()
        do {
            let response = try await session.respond(to: text)
            let ms = (CFAbsoluteTimeGetCurrent() - started) * 1000.0
            emit(["translation": response.content, "ms": ms])
        } catch {
            emit(["error": String(describing: error)])
        }
    }
    semaphore.signal()
}
semaphore.wait()
