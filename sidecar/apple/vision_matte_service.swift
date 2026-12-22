import Foundation
import Vision
import CoreVideo
import CoreImage

// Persistent Apple Vision person-segmentation worker for the Isocast matte
// filter. Requests: 320x180 BGRA bytes on stdin. Responses: 192x192 8-bit
// alpha mask bytes on stdout, one response per request.
let inWidth = 320
let inHeight = 180
let outWidth = 192
let outHeight = 192
let inBytes = inWidth * inHeight * 4
let outBytes = outWidth * outHeight

let request = VNGeneratePersonSegmentationRequest()
request.qualityLevel = .accurate
request.outputPixelFormat = kCVPixelFormatType_OneComponent8
let ciContext = CIContext(options: [.useSoftwareRenderer: false])
let colorSpace = CGColorSpaceCreateDeviceGray()

func readExact(_ handle: FileHandle, _ count: Int) -> Data? {
    var data = Data()
    while data.count < count {
        guard let chunk = try? handle.read(upToCount: count - data.count) else { return nil }
        if chunk.isEmpty { return nil }
        data.append(chunk)
    }
    return data
}

func makePixelBuffer(_ data: Data) -> CVPixelBuffer? {
    var pixelBuffer: CVPixelBuffer?
    let attributes = [kCVPixelBufferIOSurfacePropertiesKey: [:]] as CFDictionary
    guard CVPixelBufferCreate(kCFAllocatorDefault, inWidth, inHeight, kCVPixelFormatType_32BGRA, attributes, &pixelBuffer) == kCVReturnSuccess,
          let buffer = pixelBuffer else { return nil }
    CVPixelBufferLockBaseAddress(buffer, [])
    defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
    guard let destination = CVPixelBufferGetBaseAddress(buffer) else { return nil }
    let rowBytes = CVPixelBufferGetBytesPerRow(buffer)
    data.withUnsafeBytes { raw in
        guard let source = raw.bindMemory(to: UInt8.self).baseAddress else { return }
        for y in 0..<inHeight {
            memcpy(destination.advanced(by: y * rowBytes), source.advanced(by: y * inWidth * 4), inWidth * 4)
        }
    }
    return buffer
}

let input = FileHandle.standardInput
let output = FileHandle.standardOutput
while true {
    guard let frame = readExact(input, inBytes) else { break }
    guard let buffer = makePixelBuffer(frame) else {
        fputs("could not allocate Vision input buffer\n", stderr)
        exit(1)
    }
    let handler = VNImageRequestHandler(cvPixelBuffer: buffer, orientation: .up, options: [:])
    do {
        try handler.perform([request])
    } catch {
        fputs("Vision person segmentation failed: \(error)\n", stderr)
        exit(1)
    }
    var mask = [UInt8](repeating: 0, count: outBytes)
    if let observation = request.results?.first {
        var image = CIImage(cvPixelBuffer: observation.pixelBuffer)
        let scaleX = CGFloat(outWidth) / image.extent.width
        let scaleY = CGFloat(outHeight) / image.extent.height
        image = image.transformed(by: CGAffineTransform(scaleX: scaleX, y: scaleY))
        mask.withUnsafeMutableBytes { raw in
            ciContext.render(
                image,
                toBitmap: raw.baseAddress!,
                rowBytes: outWidth,
                bounds: CGRect(x: 0, y: 0, width: outWidth, height: outHeight),
                format: .L8,
                colorSpace: colorSpace
            )
        }
    }
    do {
        try output.write(contentsOf: Data(mask))
    } catch {
        break
    }
}
