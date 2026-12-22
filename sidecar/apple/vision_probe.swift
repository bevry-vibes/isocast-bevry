import Foundation
import Vision
import CoreImage
import ImageIO
import UniformTypeIdentifiers

func nowSeconds() -> Double { CFAbsoluteTimeGetCurrent() }
func fail(_ message: String) -> Never {
    fputs(message + "\n", stderr)
    exit(1)
}

let args = Array(CommandLine.arguments.dropFirst())
guard args.count >= 2, !args[0].hasPrefix("--") else {
    fputs("usage: vision_probe <input-image> <mask-output.png> [--quality fast|balanced|accurate] [--warm N] [--runs N] [--metrics metrics.json]\n", stderr)
    exit(2)
}
let inputURL = URL(fileURLWithPath: args[0])
let maskURL = URL(fileURLWithPath: args[1])
var quality = "accurate"
var warm = 0
var runs = 1
var metricsPath: String? = nil
var index = 2
while index < args.count {
    let flag = args[index]
    guard index + 1 < args.count else { fail("missing value for \(flag)") }
    let value = args[index + 1]
    switch flag {
    case "--quality": quality = value
    case "--warm": warm = Int(value) ?? 0
    case "--runs": runs = Int(value) ?? 1
    case "--metrics": metricsPath = value
    default: fail("unknown option \(flag)")
    }
    index += 2
}
guard let source = CGImageSourceCreateWithURL(inputURL as CFURL, nil),
      let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
    fail("could not load \(inputURL.path)")
}
let qualityLevel: VNGeneratePersonSegmentationRequest.QualityLevel
switch quality {
case "fast": qualityLevel = .fast
case "balanced": qualityLevel = .balanced
case "accurate": qualityLevel = .accurate
default: fail("quality must be fast, balanced, or accurate")
}

func makeFaceRequest() -> VNDetectFaceRectanglesRequest {
    VNDetectFaceRectanglesRequest()
}
func makeSegRequest() -> VNGeneratePersonSegmentationRequest {
    let request = VNGeneratePersonSegmentationRequest()
    request.qualityLevel = qualityLevel
    request.outputPixelFormat = kCVPixelFormatType_OneComponent8
    return request
}

var faceTimes: [Double] = []
var segTimes: [Double] = []
var faceBoxes: [[String: Any]] = []
var lastMask: CIImage? = nil
var maskWidth = 0
var maskHeight = 0
for run in 0..<(warm + runs) {
    let measure = run >= warm
    let faceRequest = makeFaceRequest()
    let faceHandler = VNImageRequestHandler(cgImage: image, options: [:])
    let faceStart = nowSeconds()
    do { try faceHandler.perform([faceRequest]) } catch { fail("face request failed: \(error)") }
    let faceMs = (nowSeconds() - faceStart) * 1000.0
    if measure {
        faceTimes.append(faceMs)
        faceBoxes = (faceRequest.results ?? []).map { observation in
            let box = observation.boundingBox
            return [
                "x": box.origin.x,
                "y": 1.0 - box.origin.y - box.size.height,
                "w": box.size.width,
                "h": box.size.height,
                "confidence": observation.confidence,
            ]
        }
    }

    let segRequest = makeSegRequest()
    let segHandler = VNImageRequestHandler(cgImage: image, options: [:])
    let segStart = nowSeconds()
    do { try segHandler.perform([segRequest]) } catch { fail("segmentation request failed: \(error)") }
    let segMs = (nowSeconds() - segStart) * 1000.0
    guard let observation = segRequest.results?.first else { fail("no person mask returned") }
    if measure {
        segTimes.append(segMs)
    }
    if run == warm + runs - 1 {
        let buffer = observation.pixelBuffer
        maskWidth = CVPixelBufferGetWidth(buffer)
        maskHeight = CVPixelBufferGetHeight(buffer)
        var mask = CIImage(cvPixelBuffer: buffer)
        let scaleX = CGFloat(image.width) / CGFloat(maskWidth)
        let scaleY = CGFloat(image.height) / CGFloat(maskHeight)
        mask = mask.transformed(by: CGAffineTransform(scaleX: scaleX, y: scaleY))
        lastMask = mask
    }
}
guard let mask = lastMask else { fail("no mask rendered") }
let context = CIContext(options: [.useSoftwareRenderer: false])
guard let maskImage = context.createCGImage(mask, from: CGRect(x: 0, y: 0, width: image.width, height: image.height)) else {
    fail("could not render mask")
}
guard let destination = CGImageDestinationCreateWithURL(maskURL as CFURL, UTType.png.identifier as CFString, 1, nil) else {
    fail("could not create \(maskURL.path)")
}
CGImageDestinationAddImage(destination, maskImage, nil)
guard CGImageDestinationFinalize(destination) else { fail("could not write \(maskURL.path)") }

func summary(_ values: [Double]) -> [String: Double] {
    guard !values.isEmpty else { return ["min_ms": 0, "mean_ms": 0, "max_ms": 0] }
    let sorted = values.sorted()
    return [
        "min_ms": sorted.first ?? 0,
        "mean_ms": values.reduce(0, +) / Double(values.count),
        "max_ms": sorted.last ?? 0,
        "p50_ms": sorted[sorted.count / 2],
    ]
}
let metrics: [String: Any] = [
    "input": inputURL.path,
    "width": image.width,
    "height": image.height,
    "quality": quality,
    "warm": warm,
    "runs": runs,
    "face": summary(faceTimes),
    "face_ms": faceTimes,
    "face_boxes": faceBoxes,
    "segmentation": summary(segTimes),
    "segmentation_ms": segTimes,
    "mask_width": maskWidth,
    "mask_height": maskHeight,
]
let data = try JSONSerialization.data(withJSONObject: metrics, options: [.prettyPrinted, .sortedKeys])
if let metricsPath = metricsPath {
    try data.write(to: URL(fileURLWithPath: metricsPath))
}
print(String(data: data, encoding: .utf8) ?? "{}")
