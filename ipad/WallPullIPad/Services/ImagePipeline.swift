import AVFoundation
import CryptoKit
import Foundation
import ImageIO
import SwiftUI
import UIKit

extension NSLock {
    @inline(__always)
    func locked<T>(_ body: () throws -> T) rethrows -> T {
        lock(); defer { unlock() }; return try body()
    }
}

extension UserDefaults {
    func rawEnum<T: RawRepresentable>(_ key: String, default def: T) -> T where T.RawValue == String {
        string(forKey: key).flatMap(T.init(rawValue:)) ?? def
    }
    func bool(_ key: String, default def: Bool) -> Bool { object(forKey: key) == nil ? def : bool(forKey: key) }
}

extension FileManager {
    func fileSize(at url: URL) -> Int64 {
        (try? attributesOfItem(atPath: url.path)[.size] as? NSNumber)?.int64Value ?? 0
    }
    @discardableResult
    func replaceItem(at dst: URL, movingFrom src: URL) -> Bool {
        try? removeItem(at: dst)
        return (try? moveItem(at: src, to: dst)) != nil
    }
    func removeContents(of dir: URL, where shouldRemove: (URL) -> Bool = { _ in true }) {
        for f in (try? contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)) ?? [] where shouldRemove(f) {
            try? removeItem(at: f)
        }
    }
}

extension String {
    var trimmed: String { trimmingCharacters(in: .whitespacesAndNewlines) }
    var nilIfBlank: String? { let t = trimmed; return t.isEmpty ? nil : t }
    var lowerPathExt: String { URL(fileURLWithPath: self).pathExtension.lowercased() }
}

extension SHA256.Digest {
    var hexString: String { map { String(format: "%02x", $0) }.joined() }
}

extension Data {
    var sha256Hex: String { SHA256.hash(data: self).hexString }
}

// MARK: - Cached Haptic Generators
@MainActor
enum Haptics {
    private static let impacts: [UIImpactFeedbackGenerator.FeedbackStyle: UIImpactFeedbackGenerator] = [
        .light: UIImpactFeedbackGenerator(style: .light), .medium: UIImpactFeedbackGenerator(style: .medium),
        .rigid: UIImpactFeedbackGenerator(style: .rigid), .soft: UIImpactFeedbackGenerator(style: .soft),
    ]
    private static let selectionGen = UISelectionFeedbackGenerator()
    private static let notificationGen = UINotificationFeedbackGenerator()

    static func impact(_ style: UIImpactFeedbackGenerator.FeedbackStyle = .light) { (impacts[style] ?? impacts[.light])?.impactOccurred() }
    static func selection() { selectionGen.selectionChanged() }
    static func notify(_ type: UINotificationFeedbackGenerator.FeedbackType) { notificationGen.notificationOccurred(type) }
}

// MARK: - Window, ScrollView & Transaction Helpers
@MainActor
func activeKeyWindow(from view: UIView? = nil) -> UIWindow? {
    if let win = view?.window { return win }
    let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
    return scenes.flatMap(\.windows).first(where: \.isKeyWindow) ?? scenes.first?.windows.first
}
@MainActor
func keyWindowSafeAreaInsets(fallbackTop: CGFloat = 24, fallbackBottom: CGFloat = 20) -> UIEdgeInsets {
    activeKeyWindow()?.safeAreaInsets ?? UIEdgeInsets(top: fallbackTop, left: 0, bottom: fallbackBottom, right: 0)
}
extension UIView {
    var enclosingScrollView: UIScrollView? {
        var cur = superview
        while let v = cur { if let sv = v as? UIScrollView { return sv }; cur = v.superview }
        return nil
    }
}
func withoutAnimation(_ body: () -> Void) { var tx = Transaction(); tx.disablesAnimations = true; withTransaction(tx, body) }

// MARK: - Unified Tiered Memory Image Cache
final class TieredImageCache: @unchecked Sendable {
    struct TierLimits { let lowCount, lowMB, midCount, midMB, highCount, highMB: Int }
    private let cache = NSCache<NSString, UIImage>()
    private var memoryWarningObserver: NSObjectProtocol?

    init(limits: TierLimits) {
        let ramGB = Double(ProcessInfo.processInfo.physicalMemory) / 1_073_741_824.0
        let (count, mb) = ramGB <= 4.5 ? (limits.lowCount, limits.lowMB) : (ramGB <= 6.5 ? (limits.midCount, limits.midMB) : (limits.highCount, limits.highMB))
        cache.countLimit = count; cache.totalCostLimit = mb * 1024 * 1024
        memoryWarningObserver = NotificationCenter.default.addObserver(forName: UIApplication.didReceiveMemoryWarningNotification, object: nil, queue: .main) { [weak self] _ in self?.removeAll() }
    }
    deinit { if let obs = memoryWarningObserver { NotificationCenter.default.removeObserver(obs) } }

    func image(forKey key: String) -> UIImage? { cache.object(forKey: key as NSString) }
    func setImage(_ image: UIImage, forKey key: String) {
        let px = Int((image.size.width * image.scale) * (image.size.height * image.scale))
        cache.setObject(image, forKey: key as NSString, cost: max(1, px * 4))
    }
    func removeAll() { cache.removeAllObjects() }
}

enum RetinaThumbnailCache {
    static let shared = TieredImageCache(limits: .init(lowCount: 200, lowMB: 110, midCount: 280, midMB: 160, highCount: 360, highMB: 220))
    static let remoteFull = TieredImageCache(limits: .init(lowCount: 4, lowMB: 70, midCount: 6, midMB: 110, highCount: 10, highMB: 160))
    static func cacheKey(url: URL, revision: Int, maxPixelSize: CGFloat = 720) -> String { "\(url.path)#\(revision)#\(Int(maxPixelSize.rounded()))" }
}

// MARK: - Unified ImageIO & CoreGraphics Pipeline
enum ImagePipeline {
    private static let noCacheOpts: [CFString: Any] = [kCGImageSourceShouldCache: false, kCGImageSourceShouldCacheImmediately: false]

    static func downsampleCGImage(url: URL, maxPixelSize: Int) -> CGImage? {
        CGImageSourceCreateWithURL(url as CFURL, nil).flatMap { thumbnailFromSource($0, maxPixelSize: maxPixelSize) }
    }

    private static func finish(_ cg: CGImage?, fallback: () -> UIImage?, prepareForDisplay: Bool) -> UIImage? {
        guard let img = cg.map(UIImage.init(cgImage:)) ?? fallback() else { return nil }
        return prepareForDisplay ? (img.preparingForDisplay() ?? img) : img
    }

    static func downsample(url: URL, maxPixelSize: Int, prepareForDisplay: Bool = false) -> UIImage? {
        finish(downsampleCGImage(url: url, maxPixelSize: maxPixelSize), fallback: { UIImage(contentsOfFile: url.path) }, prepareForDisplay: prepareForDisplay)
    }

    static func downsample(data: Data, maxPixelSize: Int, prepareForDisplay: Bool = false) -> UIImage? {
        finish(CGImageSourceCreateWithData(data as CFData, nil).flatMap { thumbnailFromSource($0, maxPixelSize: maxPixelSize) }, fallback: { UIImage(data: data) }, prepareForDisplay: prepareForDisplay)
    }

    static func loadPreviewAndPixelSize(from url: URL, maxPixelSize: Int = 2048) -> (UIImage, CGSize)? {
        guard let src = CGImageSourceCreateWithURL(url as CFURL, noCacheOpts as CFDictionary),
              let cgThumb = thumbnailFromSource(src, maxPixelSize: max(64, maxPixelSize), cacheImmediately: true) else { return nil }
        let pxSize = pixelSize(from: src) ?? CGSize(width: cgThumb.width, height: cgThumb.height)
        return (UIImage(cgImage: cgThumb, scale: 1.0, orientation: .up), pxSize)
    }

    static func loadFullResUpOriented(from url: URL) -> UIImage? {
        guard let src = CGImageSourceCreateWithURL(url as CFURL, noCacheOpts as CFDictionary),
              let cg = CGImageSourceCreateImageAtIndex(src, 0, noCacheOpts as CFDictionary) else { return nil }
        let rawExif = (CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [CFString: Any])?[kCGImagePropertyOrientation] as? UInt32
        return normalizeUpOrientation(UIImage(cgImage: cg, scale: 1.0, orientation: uiImageOrientation(fromExif: rawExif ?? 1)))
    }

    static func pixelSize(from url: URL) -> CGSize? {
        CGImageSourceCreateWithURL(url as CFURL, nil).flatMap(pixelSize(from:))
    }

    static func pixelSize(from src: CGImageSource) -> CGSize? {
        guard let props = CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [CFString: Any],
              let w = props[kCGImagePropertyPixelWidth] as? CGFloat,
              let h = props[kCGImagePropertyPixelHeight] as? CGFloat,
              w > 0, h > 0 else { return nil }
        let orient = (props[kCGImagePropertyOrientation] as? UInt32) ?? 1
        return (5...8).contains(orient) ? CGSize(width: h, height: w) : CGSize(width: w, height: h)
    }

    static func normalizeUpOrientation(_ image: UIImage) -> UIImage {
        if image.imageOrientation == .up, let cg = image.cgImage {
            return abs(image.scale - 1.0) < 0.001 ? image : UIImage(cgImage: cg, scale: 1.0, orientation: .up)
        }
        let size = CGSize(width: max(1, image.size.width * image.scale), height: max(1, image.size.height * image.scale))
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1.0
        format.opaque = false
        return UIGraphicsImageRenderer(size: size, format: format).image { _ in
            image.draw(in: CGRect(origin: .zero, size: size))
        }
    }

    static func withRGBABytes<T>(
        cgImage: CGImage,
        width: Int,
        height: Int,
        fillByte: UInt8 = 0,
        interpolation: CGInterpolationQuality = .default,
        _ body: ([UInt8]) -> T
    ) -> T? {
        var pixels = [UInt8](repeating: fillByte, count: width * height * 4)
        let ok = pixels.withUnsafeMutableBytes { buf -> Bool in
            guard let base = buf.baseAddress,
                  let ctx = CGContext(
                    data: base, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                    space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
                  ) else { return false }
            ctx.interpolationQuality = interpolation
            ctx.setBlendMode(.copy)
            ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: width, height: height))
            return true
        }
        return ok ? body(pixels) : nil
    }

    static func extractVideoThumbnail(asset: AVAsset, durationSeconds: Double, maxDimension: CGFloat = 900) -> CGImage? {
        let gen = AVAssetImageGenerator(asset: asset)
        gen.appliesPreferredTrackTransform = true
        gen.requestedTimeToleranceBefore = CMTime(seconds: 0.5, preferredTimescale: 600)
        gen.requestedTimeToleranceAfter = CMTime(seconds: 0.5, preferredTimescale: 600)
        gen.maximumSize = CGSize(width: maxDimension, height: maxDimension)
        let sec = min(0.5, max(0, durationSeconds.isFinite ? durationSeconds * 0.25 : 0))
        if let cg = try? gen.copyCGImage(at: CMTime(seconds: sec, preferredTimescale: 600), actualTime: nil) { return cg }
        gen.requestedTimeToleranceBefore = .zero
        gen.requestedTimeToleranceAfter = .zero
        return try? gen.copyCGImage(at: .zero, actualTime: nil)
    }

    private static func thumbnailFromSource(_ src: CGImageSource, maxPixelSize: Int, cacheImmediately: Bool = false) -> CGImage? {
        var opts: [CFString: Any] = [
            kCGImageSourceThumbnailMaxPixelSize: max(32, maxPixelSize),
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
        ]
        if cacheImmediately { opts[kCGImageSourceShouldCacheImmediately] = true }
        return CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary)
    }

    private static let exifOrientationMap: [UInt32: UIImage.Orientation] = [
        2: .upMirrored, 3: .down, 4: .downMirrored, 5: .leftMirrored, 6: .right, 7: .rightMirrored, 8: .left,
    ]
    private static func uiImageOrientation(fromExif v: UInt32) -> UIImage.Orientation { exifOrientationMap[v] ?? .up }
}
