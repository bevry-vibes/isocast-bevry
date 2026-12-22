import AVFoundation
import Foundation

// Persistent Siri voice renderer for the Isocast live sidecar. This runs
// through the system Swift interpreter so AVSpeechSynthesizer can use
// installed Siri natural voices, following bevry-vibes/say-voice.
// Requests: {"text": "...", "voice": "com.apple.siri.natural.X", "rate": 0.5, "output": "/path/out.caf"}
func emit(_ value: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: value),
          let line = String(data: data, encoding: .utf8) else { return }
    print(line)
    fflush(stdout)
}

func render(text: String, voiceIdentifier: String, rate: Float, output: URL) throws -> Double {
    guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
        throw NSError(domain: "isocast-siri", code: 1, userInfo: [NSLocalizedDescriptionKey: "no text"])
    }
    guard let avVoice = AVSpeechSynthesisVoice(identifier: voiceIdentifier) else {
        throw NSError(domain: "isocast-siri", code: 2, userInfo: [NSLocalizedDescriptionKey: "the voice is not available: \(voiceIdentifier)"])
    }
    try? FileManager.default.removeItem(at: output)
    let started = CFAbsoluteTimeGetCurrent()
    let lock = NSLock()
    var finished = false
    var receivedAudio = false
    var lastBufferDate = Date()
    var audioFile: AVAudioFile?
    let synthesizer = AVSpeechSynthesizer()
    let utterance = AVSpeechUtterance(string: text)
    utterance.voice = avVoice
    utterance.rate = max(0, min(1, rate))
    utterance.volume = 1.0
    synthesizer.write(utterance) { buffer in
        guard let pcm = buffer as? AVAudioPCMBuffer else { return }
        lock.lock()
        defer { lock.unlock() }
        if pcm.frameLength == 0 {
            finished = true
            return
        }
        receivedAudio = true
        lastBufferDate = Date()
        if audioFile == nil {
            audioFile = try? AVAudioFile(forWriting: output, settings: pcm.format.settings)
        }
        try? audioFile?.write(from: pcm)
    }
    let idleFinish: TimeInterval = 1.0
    let deadline = Date().addingTimeInterval(60)
    while true {
        lock.lock()
        let done = finished
        let idle = receivedAudio && Date().timeIntervalSince(lastBufferDate) >= idleFinish
        lock.unlock()
        if done || idle { break }
        if Date() >= deadline {
            throw NSError(domain: "isocast-siri", code: 3, userInfo: [NSLocalizedDescriptionKey: "speech timed out"])
        }
        RunLoop.current.run(until: Date().addingTimeInterval(0.02))
    }
    guard let attributes = try? FileManager.default.attributesOfItem(atPath: output.path),
          let size = attributes[.size] as? NSNumber,
          size.intValue > 0 else {
        throw NSError(domain: "isocast-siri", code: 4, userInfo: [NSLocalizedDescriptionKey: "the synthesizer produced no audio"])
    }
    return (CFAbsoluteTimeGetCurrent() - started) * 1000.0
}

while let line = readLine(strippingNewline: true) {
    if line.isEmpty { continue }
    guard let data = line.data(using: .utf8),
          let request = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
          let text = request["text"] as? String,
          let voice = request["voice"] as? String,
          let outputPath = request["output"] as? String else {
        emit(["error": "bad request"])
        continue
    }
    let rate = Float(request["rate"] as? Double ?? 0.5)
    do {
        let ms = try render(text: text, voiceIdentifier: voice, rate: rate, output: URL(fileURLWithPath: outputPath))
        emit(["ok": true, "ms": ms])
    } catch {
        emit(["error": String(describing: error)])
    }
}
