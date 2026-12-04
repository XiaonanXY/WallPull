import AVFoundation
import Foundation
import UIKit

enum VideoFrameCaptureError: LocalizedError {
    case fileMissing, generatorFailed(String)
    var errorDescription: String? {
        switch self {
        case .fileMissing: return "视频原文件不存在，无法截取当前帧。"
        case .generatorFailed(let detail): return "截取视频帧失败：\(detail)"
        }
    }
}

enum VideoFrameCaptureHelper {
    private final class GeneratorBox: @unchecked Sendable {
        private let lock = NSLock()
        private var generator: AVAssetImageGenerator?
        private var cancelled = false

        func install(_ gen: AVAssetImageGenerator) -> Bool {
            let shouldCancel = lock.locked { () -> Bool in
                if cancelled { return true }
                generator = gen
                return false
            }
            if shouldCancel { gen.cancelAllCGImageGeneration(); return false }
            return true
        }

        func cancel() {
            let gen: AVAssetImageGenerator? = lock.locked {
                cancelled = true
                let current = generator
                generator = nil
                return current
            }
            gen?.cancelAllCGImageGeneration()
        }
    }

    /// Extract an uncompressed full-resolution UIImage frame compatible with iPadOS 15.4+.
    static func captureFrame(from url: URL, atSeconds seconds: Double) async throws -> UIImage {
        let targetSec = max(0.0, seconds.isFinite ? seconds : 0.0)
        let box = GeneratorBox()
        let worker = Task.detached(priority: .userInitiated) { () throws -> UIImage in
            try Task.checkCancellation()
            guard FileManager.default.fileExists(atPath: url.path) else { throw VideoFrameCaptureError.fileMissing }
            let gen = AVAssetImageGenerator(asset: AVURLAsset(url: url))
            gen.appliesPreferredTrackTransform = true
            gen.requestedTimeToleranceBefore = .zero; gen.requestedTimeToleranceAfter = .zero
            guard box.install(gen) else { throw CancellationError() }

            let cmTime = CMTime(seconds: targetSec, preferredTimescale: 600)
            if let cg = try? gen.copyCGImage(at: cmTime, actualTime: nil) { return UIImage(cgImage: cg) }
            try Task.checkCancellation()
            gen.requestedTimeToleranceBefore = CMTime(seconds: 0.5, preferredTimescale: 600)
            gen.requestedTimeToleranceAfter = CMTime(seconds: 0.5, preferredTimescale: 600)
            do { return UIImage(cgImage: try gen.copyCGImage(at: cmTime, actualTime: nil)) }
            catch { try Task.checkCancellation(); throw VideoFrameCaptureError.generatorFailed(error.localizedDescription) }
        }
        return try await withTaskCancellationHandler {
            try await worker.value
        } onCancel: {
            worker.cancel()
            box.cancel()
        }
    }
}
