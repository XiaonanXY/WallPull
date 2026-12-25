import AVFoundation
import Combine
import CryptoKit
import ImageIO
import PhotosUI
import SwiftUI
import UIKit
import UniformTypeIdentifiers
import VisionKit

struct StickerPressButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? 0.965 : 1)
            .opacity(configuration.isPressed ? 0.92 : 1)
            .animation(.interactiveSpring(response: 0.22, dampingFraction: 0.8), value: configuration.isPressed)
    }
}

// MARK: - Checkerboard Pattern
private enum CheckerboardTileCache {
    private static let lock = NSLock()
    private static var cache: [String: UIImage] = [:]

    static func tile(isDark: Bool, squareSize: CGFloat) -> UIImage {
        let cell = max(6, Int(squareSize.rounded()))
        let key = "\(isDark ? "d" : "l")_\(cell)"
        if let hit = lock.locked({ cache[key] }) { return hit }
        let side = CGFloat(cell * 2)
        let light = UIColor(white: isDark ? 0.20 : 0.92, alpha: 1)
        let dark = UIColor(white: isDark ? 0.14 : 0.84, alpha: 1)
        let img = UIGraphicsImageRenderer(size: CGSize(width: side, height: side)).image { ctx in
            let half = CGFloat(cell)
            light.setFill(); ctx.fill(CGRect(x: 0, y: 0, width: side, height: side))
            dark.setFill()
            ctx.fill(CGRect(x: 0, y: 0, width: half, height: half))
            ctx.fill(CGRect(x: half, y: half, width: half, height: half))
        }
        lock.locked { cache[key] = img }
        return img
    }
}

struct CheckerboardView: View {
    @Environment(\.colorScheme) private var colorScheme
    var squareSize: CGFloat = 14
    var body: some View {
        Image(uiImage: CheckerboardTileCache.tile(isDark: colorScheme == .dark, squareSize: squareSize))
            .resizable(resizingMode: .tile)
    }
}

// MARK: - Bounded Off-Main Decode Concurrency Limiter
private actor AsyncDecodeLimiter {
    static let shared = AsyncDecodeLimiter(limit: 4)
    private let limit: Int
    private var running = 0
    private var waiters: [(id: UUID, cont: CheckedContinuation<Bool, Never>)] = []
    init(limit: Int) { self.limit = limit }

    nonisolated func withSlot<T: Sendable>(_ work: @Sendable () async -> T?) async -> T? {
        guard await acquire() else { return nil }
        let result = await work()
        await release()
        return result
    }

    private func acquire() async -> Bool {
        if Task.isCancelled { return false }
        if running < limit { running += 1; return true }
        let id = UUID()
        return await withTaskCancellationHandler {
            await withCheckedContinuation { cont in
                if Task.isCancelled { cont.resume(returning: false) } else { waiters.append((id, cont)) }
            }
        } onCancel: { Task { await self.cancelWaiter(id: id) } }
    }
    private func cancelWaiter(id: UUID) {
        if let idx = waiters.firstIndex(where: { $0.id == id }) { waiters.remove(at: idx).cont.resume(returning: false) }
    }
    private func release() {
        if let next = waiters.popLast() { next.cont.resume(returning: true) } else { running = max(0, running - 1) }
    }
}

// MARK: - PC Thumbnail Memory + Disk LRU Cache (120 MB cap)
final class PCThumbnailCache: @unchecked Sendable {
    static let shared = PCThumbnailCache()
    private static let maxDiskBytes: Int64 = 120 * 1024 * 1024
    private let memCache = TieredImageCache(limits: .init(lowCount: 180, lowMB: 65, midCount: 260, midMB: 100, highCount: 360, highMB: 140))
    private let writeLock = NSLock(); private var writesSincePrune = 0
    private let diskDir: URL = {
        let fm = FileManager.default
        let dir = (fm.urls(for: .cachesDirectory, in: .userDomainMask).first ?? fm.temporaryDirectory).appendingPathComponent("pc_thumbs_v2", isDirectory: true)
        try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }()

    struct FetchResult: Sendable { let image: UIImage?; let unauthorized: Bool }

    private init() { let dir = diskDir; Task.detached(priority: .background) { Self.pruneDiskLRU(in: dir, limitBytes: Self.maxDiskBytes) } }
    func image(forKey key: String) -> UIImage? { memCache.image(forKey: key) }
    func setImage(_ image: UIImage, forKey key: String) { memCache.setImage(image, forKey: key) }
    func clearAll() { memCache.removeAll(); let dir = diskDir; Task.detached(priority: .utility) { FileManager.default.removeContents(of: dir) } }
    private func diskFileURL(forKey key: String) -> URL { diskDir.appendingPathComponent("\(Data(key.utf8).sha256Hex).jpg") }

    private func noteDiskWrite() {
        guard writeLock.locked({ writesSincePrune += 1; if writesSincePrune >= 40 { writesSincePrune = 0; return true }; return false }) else { return }
        let dir = diskDir
        Task.detached(priority: .background) { Self.pruneDiskLRU(in: dir, limitBytes: Self.maxDiskBytes) }
    }

    nonisolated private static func pruneDiskLRU(in dir: URL, limitBytes: Int64) {
        let fm = FileManager.default, keys: [URLResourceKey] = [.fileSizeKey, .contentModificationDateKey]
        guard let urls = try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: keys, options: [.skipsHiddenFiles]) else { return }
        var total: Int64 = 0
        var entries: [(url: URL, size: Int64, mtime: Date)] = urls.map { u in
            let v = try? u.resourceValues(forKeys: Set(keys)), sz = Int64(v?.fileSize ?? 0); total += sz
            return (u, sz, v?.contentModificationDate ?? .distantPast)
        }
        guard total > limitBytes else { return }
        entries.sort { $0.mtime < $1.mtime }
        let target = Int64(Double(limitBytes) * 0.8)
        for e in entries where total > target { try? fm.removeItem(at: e.url); total -= e.size }
    }

    func loadOrFetch(cacheKey: String, request: URLRequest, session: URLSession) async -> FetchResult {
        if let hit = image(forKey: cacheKey) { return FetchResult(image: hit, unauthorized: false) }
        let diskURL = diskFileURL(forKey: cacheKey)
        if let local = await AsyncDecodeLimiter.shared.withSlot({ () -> UIImage? in
            guard !Task.isCancelled, FileManager.default.fileExists(atPath: diskURL.path) else { return nil }
            return ImagePipeline.downsample(url: diskURL, maxPixelSize: 600, prepareForDisplay: true)
        }) { setImage(local, forKey: cacheKey); return FetchResult(image: local, unauthorized: false) }
        guard !Task.isCancelled, let (data, resp) = try? await session.data(for: request), let http = resp as? HTTPURLResponse else {
            return FetchResult(image: nil, unauthorized: false)
        }
        if http.statusCode == 401 { return FetchResult(image: nil, unauthorized: true) }
        guard http.statusCode == 200, !data.isEmpty, !Task.isCancelled else { return FetchResult(image: nil, unauthorized: false) }
        let decoded = await AsyncDecodeLimiter.shared.withSlot { () -> UIImage? in
            guard !Task.isCancelled else { return nil }
            try? data.write(to: diskURL, options: [.atomic])
            return ImagePipeline.downsample(data: data, maxPixelSize: 600, prepareForDisplay: true)
        }
        if let decoded { setImage(decoded, forKey: cacheKey); noteDiskWrite() }
        return FetchResult(image: decoded, unauthorized: false)
    }
}

// MARK: - Unified UIView Anchor & Zero-Intrinsic Thumbnail View
struct UIViewAnchor: UIViewRepresentable {
    let onAttach: (UIView) -> Void
    final class Coordinator { weak var lastView: UIView? }
    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeUIView(context: Context) -> UIView {
        let v = UIView(); v.backgroundColor = .clear; v.isUserInteractionEnabled = false
        context.coordinator.lastView = v; DispatchQueue.main.async { onAttach(v) }; return v
    }
    func updateUIView(_ uiView: UIView, context: Context) {
        if context.coordinator.lastView !== uiView { context.coordinator.lastView = uiView; DispatchQueue.main.async { onAttach(uiView) } }
    }
}

final class ZeroIntrinsicImageContainerView: UIView {
    let imageView = UIImageView(); private let placeholderView = UIImageView()
    private var lastLayoutBounds: CGRect = .zero, lastLayoutCutout = false
    var isCutout = false {
        didSet { guard oldValue != isCutout else { return }; imageView.contentMode = isCutout ? .scaleAspectFit : .scaleAspectFill; setNeedsLayout() }
    }
    override var intrinsicContentSize: CGSize { CGSize(width: UIView.noIntrinsicMetric, height: UIView.noIntrinsicMetric) }

    override init(frame: CGRect) {
        super.init(frame: frame); clipsToBounds = true; backgroundColor = .clear
        for axis in [NSLayoutConstraint.Axis.horizontal, .vertical] {
            setContentHuggingPriority(.defaultLow, for: axis); setContentCompressionResistancePriority(.defaultLow, for: axis)
        }
        imageView.clipsToBounds = true; imageView.contentMode = .scaleAspectFill
        imageView.layer.minificationFilter = .trilinear; imageView.layer.magnificationFilter = .trilinear
        imageView.layer.contentsScale = max(1, traitCollection.displayScale); addSubview(imageView)
        placeholderView.contentMode = .center; placeholderView.tintColor = .secondaryLabel.withAlphaComponent(0.55)
        placeholderView.isHidden = true; addSubview(placeholderView)
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func didMoveToWindow() {
        super.didMoveToWindow(); if let scale = window?.screen.scale { imageView.layer.contentsScale = scale }
    }
    func setLoadedImage(_ image: UIImage) { if imageView.image !== image { imageView.image = image }; placeholderView.isHidden = true }
    func showPlaceholder(symbol: String?) {
        imageView.image = nil
        if let symbol, !symbol.isEmpty {
            placeholderView.image = UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 20, weight: .medium))
            placeholderView.isHidden = false
        } else { placeholderView.image = nil; placeholderView.isHidden = true }
    }
    override func layoutSubviews() {
        super.layoutSubviews()
        guard bounds != lastLayoutBounds || isCutout != lastLayoutCutout else { return }
        lastLayoutBounds = bounds; lastLayoutCutout = isCutout
        imageView.frame = isCutout ? bounds.insetBy(dx: 8, dy: 8) : bounds; placeholderView.frame = bounds
    }
}

struct AsyncThumbView: UIViewRepresentable {
    enum Source {
        case local(url: URL, revision: Int, isCutout: Bool, fallbackSymbol: String)
        case remote(cacheKey: String, request: URLRequest?, session: URLSession, isVideo: Bool, onUnauthorized: (() -> Void)?)
    }

    let source: Source
    static func local(url: URL, isCutout: Bool, revision: Int, fallbackSymbol: String = "photo") -> AsyncThumbView {
        AsyncThumbView(source: .local(url: url, revision: revision, isCutout: isCutout, fallbackSymbol: fallbackSymbol))
    }
    static func remote(cacheKey: String, request: URLRequest?, session: URLSession, isVideo: Bool, onUnauthorized: (() -> Void)? = nil) -> AsyncThumbView {
        AsyncThumbView(source: .remote(cacheKey: cacheKey, request: request, session: session, isVideo: isVideo, onUnauthorized: onUnauthorized))
    }

    final class Coordinator { var currentKey = "", failedKey = ""; var loadTask: Task<Void, Never>? }
    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIView(context: Context) -> ZeroIntrinsicImageContainerView {
        let v = ZeroIntrinsicImageContainerView()
        if case .remote = source { v.backgroundColor = .secondarySystemBackground }
        apply(view: v, coordinator: context.coordinator)
        return v
    }

    func updateUIView(_ uiView: ZeroIntrinsicImageContainerView, context: Context) { apply(view: uiView, coordinator: context.coordinator) }

    static func dismantleUIView(_ uiView: ZeroIntrinsicImageContainerView, coordinator: Coordinator) {
        coordinator.loadTask?.cancel(); coordinator.loadTask = nil; coordinator.currentKey = ""; coordinator.failedKey = ""
    }

    private func apply(view: ZeroIntrinsicImageContainerView, coordinator: Coordinator) {
        let key: String, cached: UIImage?, placeholder: String?
        switch source {
        case .local(let url, let rev, let isCutout, _):
            view.isCutout = isCutout
            key = RetinaThumbnailCache.cacheKey(url: url, revision: rev, maxPixelSize: 720)
            cached = RetinaThumbnailCache.shared.image(forKey: key); placeholder = nil
        case .remote(let cacheKey, _, _, let isVideo, _):
            view.isCutout = false
            key = cacheKey; cached = PCThumbnailCache.shared.image(forKey: cacheKey); placeholder = isVideo ? "film" : "photo"
        }
        if coordinator.currentKey == key && (view.imageView.image != nil || coordinator.failedKey == key) { return }
        coordinator.loadTask?.cancel(); coordinator.loadTask = nil; coordinator.currentKey = key; coordinator.failedKey = ""
        if let cached { view.setLoadedImage(cached); return }
        view.showPlaceholder(symbol: placeholder)

        switch source {
        case .local(let url, _, _, let fallbackSym):
            coordinator.loadTask = Task(priority: .userInitiated) {
                let loaded = await AsyncDecodeLimiter.shared.withSlot { () -> UIImage? in
                    guard !Task.isCancelled else { return nil }
                    return ImagePipeline.downsample(url: url, maxPixelSize: 720, prepareForDisplay: true)
                }
                guard !Task.isCancelled else { return }
                if let loaded { RetinaThumbnailCache.shared.setImage(loaded, forKey: key) }
                await MainActor.run {
                    guard coordinator.currentKey == key else { return }
                    if let loaded { view.setLoadedImage(loaded) } else { coordinator.failedKey = key; view.showPlaceholder(symbol: fallbackSym) }
                }
            }
        case .remote(_, let request, let session, _, let on401):
            guard let request else { coordinator.failedKey = key; return }
            coordinator.loadTask = Task(priority: .userInitiated) {
                let res = await PCThumbnailCache.shared.loadOrFetch(cacheKey: key, request: request, session: session)
                guard !Task.isCancelled else { return }
                await MainActor.run {
                    if res.unauthorized { on401?() }
                    guard coordinator.currentKey == key else { return }
                    if let img = res.image { view.setLoadedImage(img) } else { coordinator.failedKey = key }
                }
            }
        }
    }
}

// MARK: - Off-Main Clean Share Sheet Helper
enum WallPullShareHelper {
    nonisolated static func cleanShareURLs(for sources: [(url: URL, suggestedName: String)]) -> [URL] {
        let fm = FileManager.default
        let rootDir = fm.temporaryDirectory.appendingPathComponent("WallPullShare", isDirectory: true)
        try? fm.createDirectory(at: rootDir, withIntermediateDirectories: true)
        let cutoff = Date().addingTimeInterval(-3600)
        for child in (try? fm.contentsOfDirectory(at: rootDir, includingPropertiesForKeys: [.creationDateKey, .contentModificationDateKey], options: [.skipsHiddenFiles])) ?? [] {
            let v = try? child.resourceValues(forKeys: [.contentModificationDateKey, .creationDateKey])
            if (v?.contentModificationDate ?? v?.creationDate ?? .distantPast) < cutoff { try? fm.removeItem(at: child) }
        }
        let dir = rootDir.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
        var used: Set<String> = [], out: [URL] = []
        let invalid = CharacterSet(charactersIn: "/\\:*?\"<>|\r\n")
        for src in sources where fm.fileExists(atPath: src.url.path) {
            let ext = src.url.pathExtension.isEmpty ? "png" : src.url.pathExtension
            var stem = src.suggestedName.components(separatedBy: invalid).joined(separator: "_").trimmingCharacters(in: .whitespacesAndNewlines)
            if stem.isEmpty { stem = "WallPull" }
            var name = "\(stem).\(ext)", n = 2
            while used.contains(name) { name = "\(stem) (\(n)).\(ext)"; n += 1 }
            used.insert(name)
            let dst = dir.appendingPathComponent(name)
            if (try? fm.linkItem(at: src.url, to: dst)) == nil { try? fm.copyItem(at: src.url, to: dst) }
            out.append(fm.fileExists(atPath: dst.path) ? dst : src.url)
        }
        return out
    }

    @MainActor
    static func presentShareSheet(items: [Any], sourceView: UIView? = nil) {
        var top = activeKeyWindow(from: sourceView)?.rootViewController
        while let next = top?.presentedViewController { top = next }
        guard !items.isEmpty, let hostVC = top, !(hostVC.presentedViewController is UIActivityViewController) else { return }
        let ac = UIActivityViewController(activityItems: items, applicationActivities: nil)
        if let pop = ac.popoverPresentationController {
            pop.sourceView = sourceView ?? hostVC.view
            pop.sourceRect = sourceView?.bounds ?? CGRect(x: hostVC.view.bounds.midX, y: max(80, hostVC.view.bounds.maxY - 90), width: 1, height: 1)
            pop.permittedArrowDirections = [.up, .down]
        }
        hostVC.present(ac, animated: true)
    }
}

struct UIKitSharePopoverButton<Label: View>: View {
    let buildSources: () -> [(url: URL, suggestedName: String)]
    @ViewBuilder let label: () -> Label
    @State private var anchorView: UIView?
    var body: some View {
        Button {
            let sources = buildSources(), anchor = anchorView
            Task {
                let urls = await Task.detached(priority: .userInitiated) { WallPullShareHelper.cleanShareURLs(for: sources) }.value
                WallPullShareHelper.presentShareSheet(items: urls, sourceView: anchor)
            }
        } label: { label().background(UIViewAnchor { if anchorView !== $0 { anchorView = $0 } }) }
        .buttonStyle(StickerPressButtonStyle())
    }
}

// MARK: - Zoomable Image View with VisionKit Subject Lifting (iPadOS 16+)
@available(iOS 16.0, *) @MainActor
private enum SubjectLiftShared { static let analyzer: ImageAnalyzer? = ImageAnalyzer.isSupported ? ImageAnalyzer() : nil }

struct ZoomableScrollImageView: UIViewRepresentable {
    let image: UIImage
    @Binding var isZoomed: Bool
    var fillMode = false, enableSubjectLifting = true, isCurrentPage = true
    var externalZoomScale: Binding<CGFloat>? = nil

    final class ZoomContainerScrollView: UIScrollView {
        weak var zoomTarget: UIImageView?; var fillModeEnabled = false
        private var lastBoundsSize: CGSize = .zero, lastFillMode = false, lastImageSize: CGSize = .zero

        func layoutImageFrameIfNeeded(force: Bool = false) {
            guard let iv = zoomTarget, bounds.size != .zero else { return }
            let imgSize = iv.image?.size ?? .zero
            if !force && bounds.size == lastBoundsSize && fillModeEnabled == lastFillMode && imgSize == lastImageSize { return }
            lastBoundsSize = bounds.size; lastFillMode = fillModeEnabled; lastImageSize = imgSize
            guard zoomScale <= 1.01 else { return }
            if fillModeEnabled && imgSize.width > 1 && imgSize.height > 1 {
                let scale = max(bounds.width / imgSize.width, bounds.height / imgSize.height)
                let w = max(bounds.width, imgSize.width * scale), h = max(bounds.height, imgSize.height * scale)
                iv.frame = CGRect(x: 0, y: 0, width: w, height: h); contentSize = CGSize(width: w, height: h)
                contentOffset = CGPoint(x: max(0, (w - bounds.width) * 0.5), y: max(0, (h - bounds.height) * 0.5))
            } else { iv.frame = CGRect(origin: .zero, size: bounds.size); contentSize = bounds.size; contentOffset = .zero }
        }
        override func layoutSubviews() { super.layoutSubviews(); layoutImageFrameIfNeeded() }
    }

    func makeCoordinator() -> Coordinator { Coordinator(isZoomed: $isZoomed, externalZoomScale: externalZoomScale) }
    func makeUIView(context: Context) -> ZoomContainerScrollView {
        let s = ZoomContainerScrollView()
        s.backgroundColor = .clear; s.delegate = context.coordinator; s.minimumZoomScale = 1; s.maximumZoomScale = 5
        s.bouncesZoom = true; s.showsHorizontalScrollIndicator = false; s.showsVerticalScrollIndicator = false
        s.decelerationRate = .fast; s.contentInsetAdjustmentBehavior = .never; s.fillModeEnabled = fillMode
        let iv = UIImageView(image: image)
        iv.isUserInteractionEnabled = true; iv.contentMode = fillMode ? .scaleAspectFill : .scaleAspectFit
        iv.clipsToBounds = true; iv.layer.minificationFilter = .trilinear; iv.layer.magnificationFilter = .trilinear
        s.addSubview(iv); s.zoomTarget = iv; context.coordinator.scrollView = s; context.coordinator.imageView = iv
        if enableSubjectLifting && isCurrentPage { installAndAnalyzeSubjectIfSupported(on: iv, image: image, coordinator: context.coordinator) }
        let dbl = UITapGestureRecognizer(target: context.coordinator, action: #selector(Coordinator.handleDoubleTap(_:)))
        dbl.numberOfTapsRequired = 2; s.addGestureRecognizer(dbl); return s
    }

    func updateUIView(_ uiView: ZoomContainerScrollView, context: Context) {
        let c = context.coordinator; guard let iv = c.imageView else { return }
        var needsRelayout = false
        if iv.image !== image {
            iv.image = image; uiView.setZoomScale(1, animated: false); needsRelayout = true
            if #available(iOS 16.0, *) { (c.subjectInteractionObj as? ImageAnalysisInteraction)?.analysis = nil }
            c.analyzedImageRef = nil; DispatchQueue.main.async { if isZoomed { isZoomed = false } }
        }
        if enableSubjectLifting && isCurrentPage {
            if c.analyzedImageRef !== image { installAndAnalyzeSubjectIfSupported(on: iv, image: image, coordinator: c) }
        } else {
            c.analysisTask?.cancel(); c.analysisTask = nil
            if #available(iOS 16.0, *), (c.subjectInteractionObj as? ImageAnalysisInteraction)?.analysis == nil {
                c.analyzedImageRef = nil
            }
        }
        if uiView.fillModeEnabled != fillMode {
            uiView.fillModeEnabled = fillMode; iv.contentMode = fillMode ? .scaleAspectFill : .scaleAspectFit
            uiView.setZoomScale(1, animated: false); needsRelayout = true
        }
        c.externalZoomScale = externalZoomScale
        if !needsRelayout, let targetZoom = externalZoomScale?.wrappedValue {
            let clamped = max(uiView.minimumZoomScale, min(uiView.maximumZoomScale, targetZoom))
            if abs(uiView.zoomScale - clamped) > 0.03 {
                c.isApplyingExternalZoom = true; uiView.setZoomScale(clamped, animated: false); c.isApplyingExternalZoom = false
            }
        } else if needsRelayout, let binding = externalZoomScale {
            DispatchQueue.main.async { if abs(binding.wrappedValue - 1) > 0.02 { binding.wrappedValue = 1 } }
        }
        uiView.layoutImageFrameIfNeeded(force: needsRelayout)
    }

    static func dismantleUIView(_ uiView: ZoomContainerScrollView, coordinator: Coordinator) { coordinator.analysisTask?.cancel(); coordinator.analysisTask = nil }

    @MainActor
    private func installAndAnalyzeSubjectIfSupported(on imageView: UIImageView, image: UIImage, coordinator: Coordinator) {
        guard #available(iOS 16.0, *), let analyzer = SubjectLiftShared.analyzer else { return }
        let interaction = (coordinator.subjectInteractionObj as? ImageAnalysisInteraction) ?? {
            let created = ImageAnalysisInteraction(); created.preferredInteractionTypes = .imageSubject
            imageView.addInteraction(created); coordinator.subjectInteractionObj = created; return created
        }()
        guard coordinator.analyzedImageRef !== image else { return }
        coordinator.analysisTask?.cancel(); coordinator.analyzedImageRef = image
        coordinator.analysisTask = Task {
            try? await Task.sleep(nanoseconds: 250_000_000)
            guard !Task.isCancelled else {
                await MainActor.run { if coordinator.analyzedImageRef === image { coordinator.analyzedImageRef = nil } }
                return
            }
            guard let analysis = try? await analyzer.analyze(image, configuration: ImageAnalyzer.Configuration([.text, .visualLookUp])), !Task.isCancelled else {
                await MainActor.run { if coordinator.analyzedImageRef === image { coordinator.analyzedImageRef = nil } }
                return
            }
            await MainActor.run {
                guard !Task.isCancelled, coordinator.imageView?.image === image else { return }
                interaction.preferredInteractionTypes = .imageSubject; interaction.analysis = analysis
            }
        }
    }

    final class Coordinator: NSObject, UIScrollViewDelegate {
        @Binding var isZoomed: Bool; var externalZoomScale: Binding<CGFloat>?; var isApplyingExternalZoom = false
        weak var scrollView: UIScrollView?; weak var imageView: UIImageView?; weak var analyzedImageRef: UIImage?
        var subjectInteractionObj: AnyObject?; var analysisTask: Task<Void, Never>?; private var lastZoomSyncTime: CFTimeInterval = 0

        init(isZoomed: Binding<Bool>, externalZoomScale: Binding<CGFloat>? = nil) { _isZoomed = isZoomed; self.externalZoomScale = externalZoomScale }
        func viewForZooming(in scrollView: UIScrollView) -> UIView? { imageView }
        func scrollViewDidZoom(_ scrollView: UIScrollView) { syncZoom(scrollView.zoomScale, throttled: true) }
        func scrollViewDidEndZooming(_ scrollView: UIScrollView, with view: UIView?, atScale scale: CGFloat) { syncZoom(scale, throttled: false) }

        private func syncZoom(_ scale: CGFloat, throttled: Bool) {
            let zoomed = scale > 1.04, now = CACurrentMediaTime()
            let needScale = !isApplyingExternalZoom && externalZoomScale != nil && (!throttled || now - lastZoomSyncTime >= 0.032)
            guard isZoomed != zoomed || needScale else { return }
            if needScale { lastZoomSyncTime = now }
            DispatchQueue.main.async {
                if self.isZoomed != zoomed { self.isZoomed = zoomed }
                if !self.isApplyingExternalZoom, let ext = self.externalZoomScale, abs(ext.wrappedValue - scale) > 0.015 { ext.wrappedValue = scale }
            }
        }
        @objc func handleDoubleTap(_ gesture: UITapGestureRecognizer) {
            guard let s = scrollView, let iv = imageView else { return }
            if s.zoomScale > 1.05 { s.setZoomScale(1, animated: true); return }
            let pt = gesture.location(in: iv), w = s.bounds.width / 2.4, h = s.bounds.height / 2.4
            s.zoom(to: CGRect(x: pt.x - w / 2, y: pt.y - h / 2, width: w, height: h), animated: true)
        }
    }
}

// MARK: - Shared AVPlayerLayer Host, Observer Bag & Event-Driven Gallery Video Coordinator
final class AVPlayerLayerView: UIView {
    override static var layerClass: AnyClass { AVPlayerLayer.self }
    var playerLayer: AVPlayerLayer? { layer as? AVPlayerLayer }
    var onAttachedToWindow: ((UIView) -> Void)?
    override func didMoveToWindow() { super.didMoveToWindow(); if window != nil { onAttachedToWindow?(self) } }
}

@MainActor
private final class AVPlayerSlot {
    var player: AVPlayer?
    private var readyObs, statusObs: NSKeyValueObservation?
    private var observers: [NSObjectProtocol] = []
    private var timeObserver: Any?

    func attach(
        item: AVPlayerItem, player p: AVPlayer, to view: AVPlayerLayerView,
        gravity: AVLayerVideoGravity, fadeDuration: TimeInterval,
        onStatus: @escaping @MainActor (AVPlayerItem.Status, Double, AVPlayer) -> Void,
        resolveLoop: @escaping @MainActor () -> (AVPlayer, Float)?
    ) {
        player = p
        view.alpha = 0; view.playerLayer?.player = p; view.playerLayer?.videoGravity = gravity
        readyObs = view.playerLayer?.observe(\.isReadyForDisplay, options: [.new, .initial]) { [weak view] l, _ in
            if l.isReadyForDisplay {
                DispatchQueue.main.async {
                    guard let view, view.playerLayer?.player != nil else { return }
                    UIView.animate(withDuration: fadeDuration) { view.alpha = 1 }
                }
            }
        }
        statusObs = item.observe(\.status, options: [.new, .initial]) { [weak p] obs, _ in
            let status = obs.status, dur = CMTimeGetSeconds(obs.duration)
            Task { @MainActor [weak p] in guard let p else { return }; onStatus(status, dur, p) }
        }
        addObserver(forName: .AVPlayerItemDidPlayToEndTime, object: item) { _ in
            Task { @MainActor in
                guard let (lp, _) = resolveLoop() else { return }
                lp.seek(to: .zero, toleranceBefore: .zero, toleranceAfter: .zero) { done in
                    Task { @MainActor in
                        guard done, let (liveP, rate) = resolveLoop(), liveP === lp else { return }
                        if abs(rate - 1) < 0.01 { liveP.play() } else { liveP.playImmediately(atRate: rate) }
                    }
                }
            }
        }
    }

    func addObserver(forName name: Notification.Name, object: Any?, handler: @escaping @Sendable (Notification) -> Void) {
        observers.append(NotificationCenter.default.addObserver(forName: name, object: object, queue: .main, using: handler))
    }

    func addPeriodicTime(seconds: Double, handler: @escaping @MainActor (CMTime) -> Void) {
        timeObserver = player?.addPeriodicTimeObserver(forInterval: CMTime(seconds: seconds, preferredTimescale: 600), queue: .main) { cm in
            MainActor.assumeIsolated { handler(cm) }
        }
    }

    func teardown(view: AVPlayerLayerView?) {
        readyObs?.invalidate(); readyObs = nil; statusObs?.invalidate(); statusObs = nil
        observers.forEach(NotificationCenter.default.removeObserver); observers.removeAll()
        if let obs = timeObserver, let p = player { p.removeTimeObserver(obs) }; timeObserver = nil
        player?.pause(); player = nil
        view?.playerLayer?.player = nil; view?.alpha = 0
    }
}

@MainActor
final class GalleryVideoPreviewCoordinator {
    static let shared = GalleryVideoPreviewCoordinator()
    private let maxSlots = 6, maxRawFallbackSlots = 2
    private var entries: [ObjectIdentifier: GalleryInlineVideoView.Coordinator] = [:]
    private var pinnedCardCounts: [String: Int] = [:]
    private var failedURLs: Set<URL> = []
    private var pendingRebalance, scrollSettleWork: DispatchWorkItem?
    private var scrollObservers: [ObjectIdentifier: (scrollView: WeakScrollBox, obs: NSKeyValueObservation)] = [:]
    private var lastScrollOffsets: [ObjectIdentifier: CGPoint] = [:]
    private var isActivelyScrolling = false
    private var pauseReasons: Set<String> = []
    private var isPaused: Bool { !pauseReasons.isEmpty }
    private var watchdogTimer: Timer?

    private final class WeakScrollBox { weak var view: UIScrollView?; init(_ v: UIScrollView) { view = v } }
    private final class ScrollTickGate: @unchecked Sendable {
        private let lock = NSLock(); private var lastTick: CFTimeInterval = 0
        func shouldEmit(_ minInterval: CFTimeInterval = 0.07) -> Bool {
            let now = CACurrentMediaTime()
            return lock.locked { if now - lastTick < minInterval { return false }; lastTick = now; return true }
        }
    }

    func markFailed(_ url: URL) { failedURLs.insert(url) }
    func hasFailed(_ url: URL) -> Bool { failedURLs.contains(url) }
    func clearFailedURLs() { failedURLs.removeAll() }

    private func isCardPinned(_ cardID: String) -> Bool { (pinnedCardCounts[cardID] ?? 0) > 0 }

    func activePlayer(forCardID id: String) -> AVPlayer? {
        guard !isPaused else { return nil }
        for coord in entries.values where coord.cardID == id && coord.isCurrentlyActive {
            if let p = coord.player, p.currentItem?.status != .failed { return p }
        }
        return nil
    }

    func pinCardID(_ id: String) { pinnedCardCounts[id, default: 0] += 1 }

    func unpinCardID(_ id: String) {
        guard let count = pinnedCardCounts[id] else { return }
        if count <= 1 { pinnedCardCounts.removeValue(forKey: id) } else { pinnedCardCounts[id] = count - 1 }
        if !isPaused && !isActivelyScrolling && !entries.isEmpty { scheduleRebalance(delay: 0.12) }
    }

    func register(_ coord: GalleryInlineVideoView.Coordinator) {
        entries[ObjectIdentifier(coord)] = coord
        if let pv = coord.playerView { attachScrollObserverIfNeeded(from: pv) }
        entries = entries.filter { $0.value.playerView != nil }
        updateWatchdogState()
        if !isPaused && !isActivelyScrolling { scheduleRebalance(delay: 0.12) }
    }

    func unregister(_ coord: GalleryInlineVideoView.Coordinator) {
        entries.removeValue(forKey: ObjectIdentifier(coord))
        coord.teardownPlayer()
        entries = entries.filter { $0.value.playerView != nil }
        if entries.isEmpty { scrollObservers.removeAll(); lastScrollOffsets.removeAll(); stopWatchdog() }
        else if !isActivelyScrolling { scheduleRebalance(delay: 0.08) }
    }

    func setPaused(_ paused: Bool, reason: String) {
        let wasPaused = isPaused
        if paused { pauseReasons.insert(reason) } else { pauseReasons.remove(reason) }
        if isPaused {
            stopWatchdog()
            pendingRebalance?.cancel(); pendingRebalance = nil; scrollSettleWork?.cancel(); scrollSettleWork = nil
            isActivelyScrolling = false; entries.values.forEach { $0.teardownPlayer() }
        } else if wasPaused && !entries.isEmpty { updateWatchdogState(); scheduleRebalance(delay: 0.10) }
    }

    private func stopWatchdog() { watchdogTimer?.invalidate(); watchdogTimer = nil }

    private func updateWatchdogState() {
        guard !isPaused && !entries.isEmpty else { stopWatchdog(); return }
        guard watchdogTimer == nil else { return }
        watchdogTimer = Timer.scheduledTimer(withTimeInterval: 0.75, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in self?.watchdogTick() }
        }
    }

    private func watchdogTick() {
        guard !isPaused && !entries.isEmpty else { stopWatchdog(); return }
        guard !isActivelyScrolling else { return }
        var needsRebalance = false
        for coord in entries.values {
            guard coord.isCurrentlyActive, let pv = coord.playerView else { continue }
            guard let p = coord.player else {
                if let win = pv.window, !pv.isHidden, pv.bounds.width > 10, pv.bounds.height > 10 {
                    let r = pv.convert(pv.bounds, to: win), inter = win.bounds.intersection(r)
                    if (inter.width * inter.height) / max(1, r.width * r.height) >= 0.08 { needsRebalance = true }
                }
                continue
            }
            guard let item = p.currentItem else { continue }
            if item.status == .failed { coord.handlePlaybackFailure(in: pv); continue }
            guard item.status == .readyToPlay else { continue }
            let cur = CMTimeGetSeconds(p.currentTime()), dur = CMTimeGetSeconds(item.duration)
            if cur.isFinite && dur.isFinite && dur > 0.2 && cur >= dur - 0.05 && p.rate == 0 {
                p.seek(to: .zero, toleranceBefore: .zero, toleranceAfter: .zero) { [weak self, weak coord, weak p] _ in
                    Task { @MainActor [weak self, weak coord, weak p] in
                        guard let self, !self.isPaused, let coord, let p, coord.player === p else { return }
                        p.play()
                    }
                }
                coord.stalledTicks = 0; coord.lastObservedSeconds = 0; continue
            }
            if p.rate == 0 { p.play() }
            if cur.isFinite {
                if abs(cur - coord.lastObservedSeconds) < 0.02 {
                    coord.stalledTicks += 1
                    if coord.stalledTicks >= 5, let u = coord.currentURL {
                        coord.stalledTicks = 0; coord.lastObservedSeconds = -1
                        coord.setupPlayer(url: u, in: pv)
                    }
                } else { coord.lastObservedSeconds = cur; coord.stalledTicks = 0 }
            }
        }
        if needsRebalance { rebalanceNow() }
    }

    fileprivate func attachScrollObserverIfNeeded(from view: UIView) {
        scrollObservers = scrollObservers.filter { $0.value.scrollView.view != nil }
        lastScrollOffsets = lastScrollOffsets.filter { scrollObservers[$0.key] != nil }
        guard let sv = view.enclosingScrollView else { return }
        let svID = ObjectIdentifier(sv)
        guard scrollObservers[svID] == nil else { return }
        lastScrollOffsets[svID] = sv.contentOffset
        let gate = ScrollTickGate()
        let obs = sv.observe(\.contentOffset, options: [.new]) { [weak self] scrollView, _ in
            guard gate.shouldEmit() else { return }
            Task { @MainActor [weak self, weak scrollView] in
                guard let self, let sv = scrollView else { return }
                let id = ObjectIdentifier(sv), prev = self.lastScrollOffsets[id] ?? sv.contentOffset, cur = sv.contentOffset
                if abs(cur.y - prev.y) > 1.5 || abs(cur.x - prev.x) > 1.5 { self.lastScrollOffsets[id] = cur; self.noteScrollActivity() }
            }
        }
        scrollObservers[svID] = (WeakScrollBox(sv), obs)
    }

    private func schedule(_ slot: inout DispatchWorkItem?, after delay: TimeInterval, _ action: @escaping () -> Void) {
        slot?.cancel()
        let work = DispatchWorkItem(block: action)
        slot = work; DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: work)
    }
    private func noteScrollActivity() {
        isActivelyScrolling = true; pendingRebalance?.cancel(); pendingRebalance = nil
        schedule(&scrollSettleWork, after: 0.22) { [weak self] in self?.isActivelyScrolling = false; self?.rebalanceNow() }
    }
    fileprivate func scheduleRebalance(delay: TimeInterval) {
        schedule(&pendingRebalance, after: delay) { [weak self] in self?.rebalanceNow() }
    }

    func rebalanceNow() {
        entries = entries.filter { $0.value.playerView != nil }
        if entries.isEmpty { return }
        if isPaused { entries.values.forEach { $0.teardownPlayer() }; return }

        struct Candidate { let key: ObjectIdentifier; let coord: GalleryInlineVideoView.Coordinator; let minY, minX: CGFloat; let isRaw: Bool }
        var visible: [Candidate] = []
        for (key, coord) in entries {
            let pinned = isCardPinned(coord.cardID)
            guard coord.isCurrentlyActive, let pv = coord.playerView, let win = pv.window,
                  !pv.isHidden, pv.bounds.width > 10, pv.bounds.height > 10 else { if !pinned { coord.teardownPlayer() }; continue }
            let r = pv.convert(pv.bounds, to: win), inter = win.bounds.intersection(r)
            if (inter.width * inter.height) / max(1, r.width * r.height) >= 0.08 {
                visible.append(Candidate(key: key, coord: coord, minY: r.minY, minX: r.minX, isRaw: coord.targetURL != nil && coord.targetURL == coord.fallbackURL))
            } else if !pinned { coord.teardownPlayer() }
        }
        if isActivelyScrolling { return }

        visible.sort {
            let rL = Int(($0.minY / 32).rounded()), rR = Int(($1.minY / 32).rounded())
            if rL != rR { return rL < rR }
            return abs($0.minX - $1.minX) > 8 ? $0.minX < $1.minX : $0.coord.cardID < $1.coord.cardID
        }
        var winners: [Candidate] = [], rawCount = 0
        for c in visible {
            if winners.count >= maxSlots { break }
            if c.isRaw { if rawCount >= maxRawFallbackSlots { continue }; rawCount += 1 }
            winners.append(c)
        }
        let winnerKeys = Set(winners.map(\.key))
        for (key, coord) in entries where !winnerKeys.contains(key) && !isCardPinned(coord.cardID) { coord.teardownPlayer() }

        var newlyStarted = 0, deferred = false
        for c in winners {
            let coord = c.coord
            guard let targetURL = coord.targetURL, let pv = coord.playerView else { continue }
            let primaryFailed = hasFailed(targetURL), fallbackFailed = coord.fallbackURL.map(hasFailed) ?? true
            if primaryFailed && fallbackFailed { coord.teardownPlayer(); continue }
            let needsSetup = coord.player == nil || (coord.boundTargetURL != targetURL && coord.failedPrimaryURL != targetURL && !primaryFailed)
            if needsSetup {
                if newlyStarted >= 2 { deferred = true; continue }
                newlyStarted += 1
                if primaryFailed, let fb = coord.fallbackURL, !hasFailed(fb) {
                    coord.failedPrimaryURL = targetURL; coord.setupPlayer(url: fb, in: pv)
                } else { coord.setupPlayer(url: targetURL, in: pv) }
            } else if let p = coord.player {
                p.isMuted = true
                if pv.playerLayer?.isReadyForDisplay == true && pv.alpha < 1 { pv.alpha = 1 }
                if p.currentItem?.status == .readyToPlay && p.rate == 0 { p.play() }
            }
        }
        if deferred { scheduleRebalance(delay: 0.055) }
    }
}

struct GalleryInlineVideoView: UIViewRepresentable {
    let id: String; let url: URL; var fallbackURL: URL? = nil; let isActive: Bool

    @MainActor
    final class Coordinator {
        var cardID = "", isCurrentlyActive = false
        var lastObservedSeconds: Double = -1, stalledTicks = 0
        private let slot = AVPlayerSlot()
        var player: AVPlayer? { slot.player }
        var currentURL, boundTargetURL, targetURL, fallbackURL, failedPrimaryURL: URL?
        weak var playerView: AVPlayerLayerView?

        func setupPlayer(url playURL: URL, in view: AVPlayerLayerView) {
            teardownPlayer()
            let item = AVPlayerItem(asset: AVURLAsset(url: playURL, options: [AVURLAssetPreferPreciseDurationAndTimingKey: false]))
            item.preferredForwardBufferDuration = 1.2
            let p = AVPlayer(playerItem: item)
            p.isMuted = true; p.actionAtItemEnd = .none; p.preventsDisplaySleepDuringVideoPlayback = false; p.automaticallyWaitsToMinimizeStalling = false
            currentURL = playURL; boundTargetURL = targetURL
            slot.attach(item: item, player: p, to: view, gravity: .resizeAspectFill, fadeDuration: 0.16, onStatus: { [weak self, weak view] status, _, lp in
                guard let self, self.player === lp else { return }
                if status == .readyToPlay, self.isCurrentlyActive {
                    lp.isMuted = true; lp.play()
                    if view?.playerLayer?.isReadyForDisplay == true { UIView.animate(withDuration: 0.16) { view?.alpha = 1 } }
                } else if status == .failed { self.handlePlaybackFailure(in: view) }
            }, resolveLoop: { [weak self, weak p] in
                guard let self, let p, self.isCurrentlyActive, self.player === p else { return nil }; return (p, 1.0)
            })
            slot.addObserver(forName: .AVPlayerItemPlaybackStalled, object: item) { [weak self, weak p] _ in
                Task { @MainActor [weak self, weak p] in guard let self, let p, self.isCurrentlyActive, self.player === p else { return }; p.play() }
            }
            slot.addObserver(forName: .AVPlayerItemFailedToPlayToEndTime, object: item) { [weak self, weak view] _ in
                Task { @MainActor [weak self, weak view] in self?.handlePlaybackFailure(in: view) }
            }
            p.play()
        }

        fileprivate func handlePlaybackFailure(in view: AVPlayerLayerView?) {
            if let cur = currentURL { GalleryVideoPreviewCoordinator.shared.markFailed(cur) }
            guard isCurrentlyActive, let pv = view, let fb = fallbackURL, currentURL != fb, !GalleryVideoPreviewCoordinator.shared.hasFailed(fb) else {
                teardownPlayer(); return
            }
            failedPrimaryURL = boundTargetURL; setupPlayer(url: fb, in: pv)
        }

        func teardownPlayer() { slot.teardown(view: playerView); currentURL = nil; boundTargetURL = nil; lastObservedSeconds = -1; stalledTicks = 0 }
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIView(context: Context) -> AVPlayerLayerView {
        let v = AVPlayerLayerView(); v.backgroundColor = .clear; v.alpha = 0; v.playerLayer?.videoGravity = .resizeAspectFill
        let c = context.coordinator
        v.onAttachedToWindow = { [weak c] view in
            GalleryVideoPreviewCoordinator.shared.attachScrollObserverIfNeeded(from: view)
            if let c { GalleryVideoPreviewCoordinator.shared.register(c) }
        }
        c.playerView = v; c.cardID = id; c.targetURL = url; c.fallbackURL = fallbackURL; c.isCurrentlyActive = isActive
        GalleryVideoPreviewCoordinator.shared.register(c); return v
    }

    func updateUIView(_ uiView: AVPlayerLayerView, context: Context) {
        let c = context.coordinator
        if c.playerView === uiView && c.cardID == id && c.targetURL == url && c.fallbackURL == fallbackURL && c.isCurrentlyActive == isActive { return }
        if !c.cardID.isEmpty && c.cardID != id { c.teardownPlayer(); c.failedPrimaryURL = nil }
        if c.targetURL != url { c.failedPrimaryURL = nil }
        c.playerView = uiView; c.cardID = id; c.targetURL = url; c.fallbackURL = fallbackURL; c.isCurrentlyActive = isActive
        if !isActive { c.teardownPlayer() }
        GalleryVideoPreviewCoordinator.shared.register(c)
    }

    static func dismantleUIView(_ uiView: AVPlayerLayerView, coordinator: Coordinator) {
        coordinator.isCurrentlyActive = false; GalleryVideoPreviewCoordinator.shared.unregister(coordinator)
    }
}

/// Interactive detail-page video player — lives on Coordinator state (zero stale SwiftUI struct capture).
struct InlineLoopVideoView: UIViewRepresentable {
    let url: URL; var fallbackURL: URL? = nil
    let muted, isPlaying: Bool; var isCurrentPage = true
    let playbackSpeed: Float; let fillMode: Bool
    @Binding var seekRequestSeconds: Double?
    var onTimeUpdate: ((Double, Double) -> Void)? = nil

    @MainActor
    final class Coordinator {
        private let slot = AVPlayerSlot()
        var player: AVPlayer? { slot.player }
        var currentURL, boundTargetURL, fallbackURL: URL?
        var desiredPlaying = true, lastMuted = true, fillMode = false, holdsUnmutedSession = false
        var desiredRate: Float = 1
        var onTimeUpdate: ((Double, Double) -> Void)?
        weak var playerView: AVPlayerLayerView?

        func setUnmutedSession(_ active: Bool) {
            if active && !holdsUnmutedSession { holdsUnmutedSession = true; WallPullAudioSessionCoordinator.shared.pushVideoUnmuted() }
            else if !active && holdsUnmutedSession { holdsUnmutedSession = false; WallPullAudioSessionCoordinator.shared.popVideoUnmuted() }
        }

        func configure(url targetURL: URL, boundTarget: URL, fallback: URL?, in view: AVPlayerLayerView) {
            teardown()
            setUnmutedSession(!lastMuted)
            let item = AVPlayerItem(asset: AVURLAsset(url: targetURL)), p = AVPlayer(playerItem: item)
            p.isMuted = lastMuted; p.actionAtItemEnd = .none; p.automaticallyWaitsToMinimizeStalling = !targetURL.isFileURL
            currentURL = targetURL; boundTargetURL = boundTarget; fallbackURL = fallback
            slot.attach(item: item, player: p, to: view, gravity: fillMode ? .resizeAspectFill : .resizeAspect, fadeDuration: 0.18, onStatus: { [weak self, weak view] status, dur, _ in
                guard let self else { return }
                if status == .readyToPlay {
                    if dur.isFinite && dur > 0 { self.onTimeUpdate?(0, dur) }
                    if self.desiredPlaying { self.player?.playImmediately(atRate: self.desiredRate) }
                    if view?.playerLayer?.isReadyForDisplay == true { UIView.animate(withDuration: 0.18) { view?.alpha = 1 } }
                } else if status == .failed, let pv = view, let fb = self.fallbackURL, let bound = self.boundTargetURL, self.currentURL != fb {
                    self.configure(url: fb, boundTarget: bound, fallback: nil, in: pv)
                }
            }, resolveLoop: { [weak self] in
                guard let self, let lp = self.player, self.desiredPlaying else { return nil }; return (lp, self.desiredRate)
            })
            slot.addPeriodicTime(seconds: 0.12) { [weak self] cmTime in
                guard let self, let curItem = self.player?.currentItem else { return }
                let cur = CMTimeGetSeconds(cmTime), dur = CMTimeGetSeconds(curItem.duration)
                if cur.isFinite { self.onTimeUpdate?(max(0, cur), dur.isFinite && dur > 0 ? dur : 0) }
            }
            slot.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil) { [weak self, weak p] _ in
                Task { @MainActor [weak self, weak p] in
                    guard let self, let p, self.player === p, self.desiredPlaying, p.rate == 0 else { return }
                    p.playImmediately(atRate: self.desiredRate)
                }
            }
            if desiredPlaying { p.playImmediately(atRate: desiredRate) }
        }

        func teardown() {
            slot.teardown(view: playerView); setUnmutedSession(false)
            currentURL = nil; boundTargetURL = nil; fallbackURL = nil
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIView(context: Context) -> AVPlayerLayerView {
        let view = AVPlayerLayerView(); view.backgroundColor = .clear; view.alpha = 0
        let c = context.coordinator
        c.playerView = view; c.onTimeUpdate = onTimeUpdate; c.desiredPlaying = isPlaying; c.desiredRate = playbackSpeed; c.lastMuted = muted; c.fillMode = fillMode
        if isCurrentPage { c.configure(url: url, boundTarget: url, fallback: fallbackURL, in: view) }
        return view
    }

    func updateUIView(_ uiView: AVPlayerLayerView, context: Context) {
        let c = context.coordinator
        c.playerView = uiView; c.onTimeUpdate = onTimeUpdate; c.desiredPlaying = isPlaying; c.desiredRate = playbackSpeed; c.fillMode = fillMode; c.fallbackURL = fallbackURL
        if !isCurrentPage { c.teardown(); return }
        if c.lastMuted != muted { c.lastMuted = muted; c.setUnmutedSession(!muted) }
        if c.player == nil || c.boundTargetURL != url { c.configure(url: url, boundTarget: url, fallback: fallbackURL, in: uiView) }
        uiView.playerLayer?.videoGravity = fillMode ? .resizeAspectFill : .resizeAspect
        guard let p = c.player else { return }
        p.isMuted = muted
        if let seekSec = seekRequestSeconds {
            p.seek(to: CMTime(seconds: max(0, seekSec), preferredTimescale: 600), toleranceBefore: .zero, toleranceAfter: .zero)
            DispatchQueue.main.async { seekRequestSeconds = nil }
        }
        if isPlaying {
            if p.currentItem?.status == .readyToPlay && abs(p.rate - playbackSpeed) > 0.01 { p.playImmediately(atRate: playbackSpeed) }
        } else if p.timeControlStatus != .paused { p.pause() }
        if uiView.playerLayer?.isReadyForDisplay == true && uiView.alpha < 1 { uiView.alpha = 1 }
    }

    static func dismantleUIView(_ uiView: AVPlayerLayerView, coordinator: Coordinator) { coordinator.teardown() }
}

// MARK: - Unified Stable UIKit TextField & Photo Library Picker
struct StableTextField: UIViewRepresentable {
    let placeholder: String; @Binding var text: String
    var fontSize: CGFloat = 14.5, weight: UIFont.Weight = .regular
    var returnKeyType: UIReturnKeyType = .search, clearButtonMode: UITextField.ViewMode = .never
    var transform: ((String) -> String)? = nil

    func makeCoordinator() -> Coordinator { Coordinator(text: $text, transform: transform) }
    func makeUIView(context: Context) -> UITextField {
        let tf = UITextField()
        tf.placeholder = placeholder; tf.text = text; tf.font = .systemFont(ofSize: fontSize, weight: weight)
        tf.borderStyle = .none; tf.clearButtonMode = clearButtonMode; tf.returnKeyType = returnKeyType
        tf.autocorrectionType = .no; tf.autocapitalizationType = .none; tf.delegate = context.coordinator
        tf.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        tf.addTarget(context.coordinator, action: #selector(Coordinator.editingChanged(_:)), for: .editingChanged)
        return tf
    }
    func updateUIView(_ uiView: UITextField, context: Context) {
        let c = context.coordinator
        c.text = $text; c.transform = transform
        let textChanged = c.lastObservedText != text
        c.lastObservedText = text
        if textChanged && text.isEmpty && !(uiView.text ?? "").isEmpty { uiView.unmarkText(); uiView.text = "" }
        else if uiView.markedTextRange == nil && uiView.text != text { uiView.text = text }
        if uiView.placeholder != placeholder { uiView.placeholder = placeholder }
    }

    final class Coordinator: NSObject, UITextFieldDelegate {
        var text: Binding<String>; var transform: ((String) -> String)?
        var lastObservedText: String
        init(text: Binding<String>, transform: ((String) -> String)?) {
            self.text = text; self.transform = transform; self.lastObservedText = text.wrappedValue
        }
        private func sync(_ sender: UITextField) {
            let next = transform?(sender.text ?? "") ?? (sender.text ?? "")
            if sender.text != next { sender.text = next }
            lastObservedText = next
            if text.wrappedValue != next { text.wrappedValue = next }
        }
        @objc func editingChanged(_ sender: UITextField) { if sender.markedTextRange == nil { sync(sender) } }
        func textFieldDidEndEditing(_ textField: UITextField) { sync(textField) }
        func textFieldShouldReturn(_ textField: UITextField) -> Bool { textField.resignFirstResponder(); return true }
    }
}

struct PhotoLibraryPicker: UIViewControllerRepresentable {
    var onPickedURLs: ([URL], [String]) -> Void
    func makeCoordinator() -> Coordinator { Coordinator(onPickedURLs: onPickedURLs) }
    func makeUIViewController(context: Context) -> PHPickerViewController {
        var cfg = PHPickerConfiguration(photoLibrary: .shared()); cfg.selectionLimit = 0; cfg.filter = .any(of: [.images, .videos])
        let vc = PHPickerViewController(configuration: cfg); vc.delegate = context.coordinator; return vc
    }
    func updateUIViewController(_ uiViewController: PHPickerViewController, context: Context) {}

    final class Coordinator: NSObject, PHPickerViewControllerDelegate {
        let onPickedURLs: ([URL], [String]) -> Void
        init(onPickedURLs: @escaping ([URL], [String]) -> Void) { self.onPickedURLs = onPickedURLs }
        func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
            picker.dismiss(animated: true); guard !results.isEmpty else { return }
            let group = DispatchGroup(), lock = NSLock(); var urls: [URL] = [], names: [String] = []
            for res in results {
                let p = res.itemProvider
                guard let uti = [UTType.movie.identifier, UTType.png.identifier, UTType.image.identifier].first(where: { p.hasItemConformingToTypeIdentifier($0) }) else { continue }
                group.enter()
                p.loadFileRepresentation(forTypeIdentifier: uti) { url, _ in
                    defer { group.leave() }
                    guard let url else { return }
                    let ext = url.pathExtension.isEmpty ? "png" : url.pathExtension
                    let dst = FileManager.default.temporaryDirectory.appendingPathComponent("wp_pick_\(UUID().uuidString).\(ext)")
                    guard (try? FileManager.default.copyItem(at: url, to: dst)) != nil else { return }
                    let suggested = p.suggestedName?.trimmed ?? ""
                    let name = suggested.isEmpty ? url.lastPathComponent : (suggested.lowercased().hasSuffix(".\(ext.lowercased())") ? suggested : "\(suggested).\(ext)")
                    lock.locked { urls.append(dst); names.append(name) }
                }
            }
            group.notify(queue: .main) { self.onPickedURLs(urls, names) }
        }
    }
}
