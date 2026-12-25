import AVFoundation
import CryptoKit
import Darwin
import Foundation
import ImageIO
import Photos
import SwiftUI
import UIKit
import UniformTypeIdentifiers

// MARK: - Isolated Toast Store (prevents toast updates from invalidating gallery/detail views)
@MainActor
final class VaultToastStore: ObservableObject {
    @Published var toast: ToastBannerState? = nil
    private var dismissTask: Task<Void, Never>?

    func show(_ message: String, isError: Bool = false) {
        dismissTask?.cancel()
        withAnimation(.spring(response: 0.28, dampingFraction: 0.84)) { toast = ToastBannerState(message: message, isError: isError) }
        dismissTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 2_800_000_000)
            guard !Task.isCancelled else { return }
            withAnimation(.easeOut(duration: 0.22)) { self?.toast = nil }
        }
    }
}

private final class CatalogSaveCoalescer: @unchecked Sendable {
    private let queue = DispatchQueue(label: "com.wallpull.ipad.catalog.save", qos: .utility)
    private let lock = NSLock(); private var latestVersion = 0

    func enqueue(snapshot: [VaultItem], targetURL: URL, backupURL: URL) {
        let version = lock.locked { latestVersion += 1; return latestVersion }
        queue.async { [weak self] in
            guard let self, self.lock.locked({ self.latestVersion == version }) else { return }
            Self.writeAtomically(snapshot: snapshot, targetURL: targetURL, backupURL: backupURL)
        }
    }
    func flushSync(snapshot: [VaultItem], targetURL: URL, backupURL: URL) {
        lock.locked { latestVersion += 1 }
        queue.sync { Self.writeAtomically(snapshot: snapshot, targetURL: targetURL, backupURL: backupURL) }
    }
    private static func writeAtomically(snapshot: [VaultItem], targetURL: URL, backupURL: URL) {
        guard let data = try? JSONEncoder().encode(snapshot) else { return }
        let fm = FileManager.default
        if fm.fileExists(atPath: targetURL.path), fm.fileSize(at: targetURL) > 2 {
            let tmpBak = backupURL.appendingPathExtension("tmp")
            try? fm.removeItem(at: tmpBak)
            if (try? fm.copyItem(at: targetURL, to: tmpBak)) != nil { fm.replaceItem(at: backupURL, movingFrom: tmpBak) }
        }
        try? data.write(to: targetURL, options: [.atomic])
    }
}

private final class NonRedirectUpdateDelegate: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) { completionHandler(nil) }
}

private struct LossyVaultItemList: Decodable {
    let items: [VaultItem]
    private struct SkipElement: Decodable {}
    init(from decoder: Decoder) throws {
        var container = try decoder.unkeyedContainer(), decoded: [VaultItem] = []
        while !container.isAtEnd {
            if let item = try? container.decode(VaultItem.self) { decoded.append(item) }
            else { _ = try? container.decode(SkipElement.self) }
        }
        self.items = decoded
    }
}

struct AnalyzedMediaPayload: Sendable {
    let mediaType: VaultMediaType; let width, height: Int; let durationSeconds: Double?; let fileSize: Int64
    let isTransparentCutout: Bool; let thumbFileName, colorBucket: String?; let hasEmbeddedAudio: Bool
}

@MainActor
final class LocalVaultStore: ObservableObject {
    @Published var items: [VaultItem] = [] {
        didSet { guard !suppressItemsDidSet else { return }; rebuildIndexes(); recomputeFilteredItems() }
    }
    @Published var categoryFilter: VaultCategoryFilter { didSet { UserDefaults.standard.set(categoryFilter.rawValue, forKey: "wp_category_filter"); recomputeFilteredItems() } }
    @Published var ratingFilter: ContentRatingFilter { didSet { UserDefaults.standard.set(ratingFilter.rawValue, forKey: "wp_rating_filter"); recomputeFilteredItems() } }
    @Published var specFilter: SpecFilter { didSet { UserDefaults.standard.set(specFilter.rawValue, forKey: "wp_spec_filter"); recomputeFilteredItems() } }
    @Published var colorFilter: ColorBucketKind? { didSet { UserDefaults.standard.set(colorFilter?.rawValue ?? "", forKey: "wp_color_filter"); recomputeFilteredItems() } }
    @Published var sortMode: VaultSortMode { didSet { UserDefaults.standard.set(sortMode.rawValue, forKey: "wp_sort_mode"); recomputeFilteredItems() } }
    @Published var searchText: String = "" { didSet { recomputeFilteredItems() } }
    @Published var columnsCount: Int { didSet { UserDefaults.standard.set(columnsCount, forKey: "wp_columns_count"); recomputeWaterfallColumns() } }
    @Published var thumbRevision: Int = 0
    @Published var newlyLandedIDs: Set<String> = []
    @Published var appearanceModeRaw: String { didSet { UserDefaults.standard.set(appearanceModeRaw, forKey: "wp_appearance_mode") } }
    @Published var statusBarAppearanceModeRaw: String
    @Published var accentHex: String { didSet { cachedAccentColor = Color(hex: accentHex); UserDefaults.standard.set(accentHex, forKey: "wp_accent_hex") } }
    @Published var clipboardHapticEnabled: Bool { didSet { UserDefaults.standard.set(clipboardHapticEnabled, forKey: "wp_clipboard_haptic") } }
    @Published var deviceAlias: String { didSet { UserDefaults.standard.set(deviceAlias, forKey: "wp_device_alias"); onAliasChanged?(deviceAlias) } }
    @Published var showCardCaptions: Bool { didSet { UserDefaults.standard.set(showCardCaptions, forKey: "wp_show_card_captions"); recomputeWaterfallColumns() } }
    @Published var cardAspectModeRaw: String { didSet { UserDefaults.standard.set(cardAspectModeRaw, forKey: "wp_card_aspect_mode"); recomputeFilteredItems() } }
    @Published var autoPlayGalleryVideos: Bool { didSet { UserDefaults.standard.set(autoPlayGalleryVideos, forKey: "wp_autoplay_gallery_videos") } }
    @Published var customDisconnectedLabel: String {
        didSet {
            let clamped = Self.clampDisconnectedBadgeText(customDisconnectedLabel)
            if customDisconnectedLabel != clamped { customDisconnectedLabel = clamped; return }
            UserDefaults.standard.set(clamped, forKey: "wp_custom_disconnected_label")
        }
    }

    let toastStore = VaultToastStore()
    var onAliasChanged: ((String) -> Void)?
    var onItemsDeleted: ((Set<String>) -> Void)?

    nonisolated static let maxDisconnectedBadgeWeight = 70
    nonisolated static let diskThumbnailMaxPx = 900
    nonisolated static let diskThumbnailJPEGQuality: CGFloat = 0.86

    nonisolated static func clampDisconnectedBadgeText(_ raw: String) -> String {
        var out = "", used = 0
        for ch in raw where ch != "\r" && ch != "\n" && ch != "\t" {
            let w = ch.unicodeScalars.allSatisfy(\.isASCII) ? 7 : 10
            if used + w > maxDisconnectedBadgeWeight { break }
            out.append(ch); used += w
        }
        return out
    }

    var effectiveDisconnectedLabel: String { Self.clampDisconnectedBadgeText(customDisconnectedLabel).nilIfBlank ?? "电脑互联" }

    let vaultDir, mediaDir, thumbsDir, previewsDir, audioDir, studioDir, catalogURL, catalogBackupURL: URL

    private(set) var cachedFilteredItems: [VaultItem] = []
    private(set) var cachedWaterfallColumns: [[VaultItem]] = []
    private var debouncedSaveTask, landedCleanupTask, thumbMigrationTask, videoPreviewMigrationTask: Task<Void, Never>?
    private var landedExpirations: [String: Date] = [:]
    private var remoteIDSet: Set<String> = []
    private var remoteIDIndex: [String: VaultItem] = [:]
    private var sha256Index: [String: VaultItem] = [:]
    private var legacyCatalogSignatures: Set<String> = []
    private var cachedAccentColor = Color(hex: "#7C3AED")
    private var cachedTotalStorageBytes: Int64 = 0
    private var cachedHasAnyMusic = false
    private var cachedColorBucketCounts: [ColorBucketKind: Int] = [:]
    private var isBatchUpdatingFilters = false, suppressItemsDidSet = false, catalogLoadFailed = false
    private let catalogSaveCoalescer = CatalogSaveCoalescer()

    var appearanceMode: AppearanceMode { get { AppearanceMode(rawValue: appearanceModeRaw) ?? .system } set { appearanceModeRaw = newValue.rawValue } }
    var statusBarAppearanceMode: AppearanceMode { get { AppearanceMode(rawValue: statusBarAppearanceModeRaw) ?? .system } set { statusBarAppearanceModeRaw = newValue.rawValue } }
    var cardAspectMode: CardAspectMode {
        get { cardAspectModeRaw == "原图" ? .adaptive : (CardAspectMode(rawValue: cardAspectModeRaw) ?? .widescreen) }
        set { cardAspectModeRaw = newValue.rawValue }
    }
    var accentColor: Color { cachedAccentColor }
    var totalStorageBytes: Int64 { cachedTotalStorageBytes }
    var hasAnyMusic: Bool { cachedHasAnyMusic }
    var filteredItems: [VaultItem] { cachedFilteredItems }
    func colorBucketCounts() -> [ColorBucketKind: Int] { cachedColorBucketCounts }

    var activeFilterCount: Int {
        [ratingFilter != .all, specFilter != .all, colorFilter != nil, !searchText.trimmed.isEmpty, sortMode != .newest].filter { $0 }.count
    }

    func resetAllFilters() {
        isBatchUpdatingFilters = true
        ratingFilter = .all; specFilter = .all; colorFilter = nil; searchText = ""; sortMode = .newest
        isBatchUpdatingFilters = false
        recomputeFilteredItems()
    }

    init() {
        let ud = UserDefaults.standard
        categoryFilter = ud.rawEnum("wp_category_filter", default: .all)
        ratingFilter = ud.rawEnum("wp_rating_filter", default: .all)
        specFilter = ud.rawEnum("wp_spec_filter", default: .all)
        colorFilter = ud.string(forKey: "wp_color_filter").flatMap { $0.isEmpty ? nil : ColorBucketKind(rawValue: $0) }
        sortMode = ud.rawEnum("wp_sort_mode", default: .newest)
        let savedCols = ud.integer(forKey: "wp_columns_count")
        columnsCount = (2...6).contains(savedCols) ? savedCols : 3
        let initialAppearance = ud.string(forKey: "wp_appearance_mode") ?? AppearanceMode.system.rawValue
        appearanceModeRaw = initialAppearance; statusBarAppearanceModeRaw = initialAppearance
        let savedAccent = ud.string(forKey: "wp_accent_hex") ?? "#7C3AED"
        accentHex = savedAccent; cachedAccentColor = Color(hex: savedAccent)
        clipboardHapticEnabled = ud.bool("wp_clipboard_haptic", default: true)
        deviceAlias = ud.string(forKey: "wp_device_alias") ?? "WallPull iPad"
        showCardCaptions = ud.bool("wp_show_card_captions", default: true)
        cardAspectModeRaw = ud.string(forKey: "wp_card_aspect_mode") ?? CardAspectMode.widescreen.rawValue
        autoPlayGalleryVideos = ud.bool("wp_autoplay_gallery_videos", default: true)
        customDisconnectedLabel = Self.clampDisconnectedBadgeText(ud.string(forKey: "wp_custom_disconnected_label") ?? "")

        let fm = FileManager.default
        let docs = fm.urls(for: .documentDirectory, in: .userDomainMask).first ?? fm.temporaryDirectory
        vaultDir = docs.appendingPathComponent("Vault", isDirectory: true)
        mediaDir = vaultDir.appendingPathComponent("media", isDirectory: true)
        thumbsDir = vaultDir.appendingPathComponent("thumbs", isDirectory: true)
        previewsDir = vaultDir.appendingPathComponent("previews", isDirectory: true)
        audioDir = vaultDir.appendingPathComponent("audio", isDirectory: true)
        studioDir = vaultDir.appendingPathComponent("studio", isDirectory: true)
        catalogURL = vaultDir.appendingPathComponent("catalog.json")
        catalogBackupURL = vaultDir.appendingPathComponent("catalog.bak")
        [mediaDir, thumbsDir, previewsDir, audioDir, studioDir].forEach { try? fm.createDirectory(at: $0, withIntermediateDirectories: true) }

        loadCatalog(); recomputeFilteredItems(); pruneMissingMediaFilesInBackground()
        migrateRetinaThumbnailsIfNeeded(); upgradeLegacyAndMissingVideoPreviewsIfNeeded(); probeMissingVideoAudioStreamsIfNeeded()
    }

    deinit {
        debouncedSaveTask?.cancel()
        landedCleanupTask?.cancel()
        thumbMigrationTask?.cancel()
        videoPreviewMigrationTask?.cancel()
    }

    // MARK: - Paths & Offline Studio Bundle
    func mediaURL(for item: VaultItem) -> URL { mediaDir.appendingPathComponent(item.fileName) }
    func mediaURL(for item: VaultItem, variantIndex: Int) -> URL {
        let files = item.allMediaFileNames
        return mediaDir.appendingPathComponent(files[max(0, min(variantIndex, files.count - 1))])
    }
    func thumbURL(for item: VaultItem) -> URL? { item.thumbFileName.map { thumbsDir.appendingPathComponent($0) } }
    func galleryPreviewVideoURL(for item: VaultItem) -> URL {
        item.previewVideoFileName?.nilIfBlank.map { previewsDir.appendingPathComponent($0) } ?? mediaURL(for: item)
    }
    func audioURL(for track: VaultAudioTrack) -> URL { audioDir.appendingPathComponent(track.fileName) }
    func studioItemDir(for itemId: String) -> URL { studioDir.appendingPathComponent(itemId, isDirectory: true) }

    nonisolated static func loadOfflineStudioBundle(from studioItemDir: URL) -> OfflineStudioBundle? {
        (try? Data(contentsOf: studioItemDir.appendingPathComponent("bundle.json"))).flatMap { try? JSONDecoder().decode(OfflineStudioBundle.self, from: $0) }
    }

    func saveOfflineStudioBundleAsync(_ bundle: OfflineStudioBundle, groupImages: [String: Data], for itemId: String) async {
        guard items.contains(where: { $0.id == itemId }) else { return }
        let dir = studioItemDir(for: itemId)
        await Task.detached(priority: .userInitiated) {
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            for (fileName, png) in groupImages { try? png.write(to: dir.appendingPathComponent(fileName), options: [.atomic]) }
            if let encoded = try? JSONEncoder().encode(bundle) { try? encoded.write(to: dir.appendingPathComponent("bundle.json"), options: [.atomic]) }
        }.value
        updateItemMetadata(id: itemId) { $0.hasOfflineStudioBundle = true; $0.hasSceneLayers = true }
    }

    // MARK: - Filtering & Waterfall Layout
    private func matchesBaseFilters(_ item: VaultItem, query: String) -> Bool {
        switch categoryFilter {
        case .all: break
        case .image: if item.mediaType != .image { return false }
        case .video: if item.mediaType != .video { return false }
        case .favorite: if !item.isFavorite { return false }
        }
        let cr = (item.contentRating ?? "Everyone").lowercased()
        if (ratingFilter == .everyone && cr != "everyone" && !cr.isEmpty)
            || (ratingFilter == .mature && cr != "questionable" && cr != "mature") { return false }
        switch specFilter {
        case .all: break
        case .uhd4k: if max(item.width, item.height) < 3840 && item.pixelCount < 3840 * 2160 { return false }
        case .landscape: if item.width <= 0 || item.width <= item.height { return false }
        case .portrait: if item.height <= 0 || item.height <= item.width { return false }
        case .audio: if !item.hasMusic { return false }
        case .layered: if !item.supportsLayerStudio { return false }
        }
        return query.isEmpty || item.title.lowercased().contains(query) || item.fileName.lowercased().contains(query)
    }

    private func recomputeFilteredItems() {
        guard !isBatchUpdatingFilters else { return }
        let query = searchText.trimmed.lowercased(), activeColorRaw = colorFilter?.rawValue
        var counts = Dictionary(uniqueKeysWithValues: ColorBucketKind.allCases.map { ($0, 0) })
        var base: [VaultItem] = []; base.reserveCapacity(items.count)
        for item in items where matchesBaseFilters(item, query: query) {
            if let raw = item.colorBucket, let b = ColorBucketKind(rawValue: raw) { counts[b, default: 0] += 1 }
            if activeColorRaw == nil || item.colorBucket == activeColorRaw { base.append(item) }
        }
        cachedColorBucketCounts = counts
        switch sortMode {
        case .newest: base.sort { $0.addedAt > $1.addedAt }
        case .title: base.sort { $0.title.localizedCaseInsensitiveCompare($1.title) == .orderedAscending }
        case .size: base.sort { $0.fileSize > $1.fileSize }
        case .resolution: base.sort { $0.pixelCount != $1.pixelCount ? $0.pixelCount > $1.pixelCount : $0.fileSize > $1.fileSize }
        }
        cachedFilteredItems = base
        if cardAspectMode == .adaptive { recomputeWaterfallColumns() } else { cachedWaterfallColumns = [] }
    }

    private func recomputeWaterfallColumns() {
        let cols = max(2, min(6, columnsCount))
        guard cardAspectMode == .adaptive, !cachedFilteredItems.isEmpty else { cachedWaterfallColumns = []; return }
        var result = Array(repeating: [VaultItem](), count: cols), heights = Array(repeating: CGFloat(0), count: cols)
        let captionH: CGFloat = showCardCaptions ? 0.17 : 0
        for item in cachedFilteredItems {
            var bestCol = 0
            for c in 1..<cols where heights[c] < heights[bestCol] { bestCol = c }
            result[bestCol].append(item)
            heights[bestCol] += (1.0 / max(0.56, min(2.40, item.aspectRatio))) + captionH + 0.06
        }
        cachedWaterfallColumns = result
    }

    func showToast(_ message: String, isError: Bool = false) { toastStore.show(message, isError: isError) }

    // MARK: - Indexing & Persistence
    private func indexItem(_ item: VaultItem) {
        cachedTotalStorageBytes += max(0, item.fileSize)
        if item.hasMusic { cachedHasAnyMusic = true }
        if let rid = item.remoteID?.nilIfBlank {
            remoteIDSet.insert(rid)
            if remoteIDIndex[rid] == nil { remoteIDIndex[rid] = item }
        } else {
            legacyCatalogSignatures.insert("\(item.title)|\(item.mediaType.rawValue)|\(item.fileSize)")
        }
        if let h = item.sha256?.nilIfBlank?.lowercased(), sha256Index[h] == nil { sha256Index[h] = item }
    }

    private func rebuildIndexes() {
        remoteIDSet.removeAll(keepingCapacity: true); remoteIDIndex.removeAll(keepingCapacity: true)
        sha256Index.removeAll(keepingCapacity: true); legacyCatalogSignatures.removeAll(keepingCapacity: true)
        cachedTotalStorageBytes = 0; cachedHasAnyMusic = false
        for item in items { indexItem(item) }
    }

    func loadCatalog() {
        catalogLoadFailed = false
        let rawData = try? Data(contentsOf: catalogURL)
        if let rawData, let decoded = try? JSONDecoder().decode(LossyVaultItemList.self, from: rawData).items,
           (!decoded.isEmpty || rawData.count <= 2) { items = decoded; return }
        if let rawData, rawData.count > 2 {
            try? rawData.write(to: vaultDir.appendingPathComponent("catalog.corrupt.\(Int(Date().timeIntervalSince1970)).json"), options: [.atomic])
        }
        if let bakData = try? Data(contentsOf: catalogBackupURL),
           let decodedBak = try? JSONDecoder().decode(LossyVaultItemList.self, from: bakData).items, !decodedBak.isEmpty {
            items = decodedBak; showToast("目录索引已从备份自动恢复"); return
        }
        if let rawData, rawData.count > 2 { catalogLoadFailed = true }
        items = []
    }

    private func pruneMissingMediaFilesInBackground() {
        let snapshot = items.map { ($0.id, mediaDir.appendingPathComponent($0.fileName).path) }
        guard !snapshot.isEmpty else { return }
        Task.detached(priority: .utility) { [weak self] in
            let fm = FileManager.default
            let missing = Set(snapshot.compactMap { fm.fileExists(atPath: $0.1) ? nil : $0.0 })
            guard !missing.isEmpty else { return }
            await MainActor.run { [weak self] in
                guard let self else { return }
                let before = self.items.count
                self.items.removeAll { missing.contains($0.id) }
                if self.items.count != before { self.saveCatalogDebounced() }
            }
        }
    }

    func saveCatalog() {
        if catalogLoadFailed && items.isEmpty { return }
        if !items.isEmpty { catalogLoadFailed = false }
        catalogSaveCoalescer.enqueue(snapshot: items, targetURL: catalogURL, backupURL: catalogBackupURL)
    }

    func saveCatalogDebounced() {
        debouncedSaveTask?.cancel()
        debouncedSaveTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 900_000_000)
            guard !Task.isCancelled else { return }
            self?.saveCatalog()
        }
    }

    private final class BgTaskToken: @unchecked Sendable {
        private let lock = NSLock()
        private var id: UIBackgroundTaskIdentifier = .invalid
        func set(_ next: UIBackgroundTaskIdentifier) { lock.locked { id = next } }
        func take() -> UIBackgroundTaskIdentifier { lock.locked { let cur = id; id = .invalid; return cur } }
    }

    func flushCatalogSaveNow() {
        debouncedSaveTask?.cancel(); debouncedSaveTask = nil
        if catalogLoadFailed && items.isEmpty { return }
        if !items.isEmpty { catalogLoadFailed = false }
        let token = BgTaskToken()
        let bgID = UIApplication.shared.beginBackgroundTask(withName: "WallPullCatalogFlush") {
            let active = token.take()
            if active != .invalid {
                Task { @MainActor in UIApplication.shared.endBackgroundTask(active) }
            }
        }
        token.set(bgID)
        catalogSaveCoalescer.flushSync(snapshot: items, targetURL: catalogURL, backupURL: catalogBackupURL)
        let remaining = token.take()
        if remaining != .invalid { UIApplication.shared.endBackgroundTask(remaining) }
    }

    func hasImportedCatalogItem(_ pcItem: PCCatalogItem) -> Bool {
        remoteIDSet.contains(pcItem.id) || legacyCatalogSignatures.contains("\(pcItem.title)|\(pcItem.mediaType)|\(pcItem.fileSize)")
    }

    func findDuplicate(sha256: String?, remoteID: String?, isCutoutHint: Bool = false) -> VaultItem? {
        let fm = FileManager.default
        if !isCutoutHint, let rid = remoteID, let existing = remoteIDIndex[rid], fm.fileExists(atPath: mediaURL(for: existing).path) { return existing }
        if let hash = sha256?.nilIfBlank?.lowercased(), let existing = sha256Index[hash], fm.fileExists(atPath: mediaURL(for: existing).path) { return existing }
        return nil
    }

    func markLandedCompleted(_ id: String) { landedExpirations.removeValue(forKey: id); newlyLandedIDs.remove(id) }

    private func registerLandedIDs(_ ids: [String]) {
        guard !ids.isEmpty else { return }
        let expiry = Date().addingTimeInterval(1.5)
        for id in ids { landedExpirations[id] = expiry; newlyLandedIDs.insert(id) }
        scheduleLandedCleanup()
    }

    private func scheduleLandedCleanup() {
        landedCleanupTask?.cancel()
        guard let earliest = landedExpirations.values.min() else { landedCleanupTask = nil; return }
        let delayNS = UInt64((max(0.05, earliest.timeIntervalSinceNow) * 1_000_000_000).rounded())
        landedCleanupTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: delayNS)
            guard !Task.isCancelled, let self else { return }
            let now = Date()
            for id in self.landedExpirations.filter({ $0.value <= now }).map(\.key) {
                self.landedExpirations.removeValue(forKey: id); self.newlyLandedIDs.remove(id)
            }
            self.scheduleLandedCleanup()
        }
    }

    @discardableResult func insertStreamedItem(_ item: VaultItem) -> Bool { insertStreamedItems([item]) > 0 }

    @discardableResult
    func insertStreamedItems(_ batch: [VaultItem]) -> Int {
        guard !batch.isEmpty else { return 0 }
        var accepted: [VaultItem] = []; accepted.reserveCapacity(batch.count)
        for item in batch {
            if findDuplicate(sha256: item.sha256, remoteID: item.remoteID) != nil { removeFilesAsync(allFileURLs(for: item)); continue }
            indexItem(item); accepted.append(item)
        }
        guard !accepted.isEmpty else { return 0 }
        suppressItemsDidSet = true; items.insert(contentsOf: accepted.reversed(), at: 0); suppressItemsDidSet = false
        recomputeFilteredItems(); registerLandedIDs(accepted.map(\.id)); saveCatalogDebounced()
        return accepted.count
    }

    func updateItemMetadata(id: String, mutate: (inout VaultItem) -> Void) {
        guard let idx = items.firstIndex(where: { $0.id == id }) else { return }
        mutate(&items[idx]); saveCatalogDebounced()
    }
    func batchUpdateItems(_ mutate: (inout [VaultItem]) -> Bool) {
        var copy = items; guard mutate(&copy) else { return }
        items = copy; saveCatalogDebounced()
    }
    @discardableResult func patchItems(_ apply: (inout VaultItem) -> Bool) -> Bool {
        var didChange = false
        batchUpdateItems { list in for i in list.indices where apply(&list[i]) { didChange = true }; return didChange }
        return didChange
    }
    private func removeFilesAsync(_ urls: [URL]) {
        guard !urls.isEmpty else { return }
        Task.detached(priority: .utility) { let fm = FileManager.default; for u in urls { try? fm.removeItem(at: u) } }
    }
    private func allFileURLs(for item: VaultItem) -> [URL] {
        var urls: [URL] = [mediaURL(for: item), studioItemDir(for: item.id)]
        urls += (item.additionalFiles ?? []).map { mediaDir.appendingPathComponent($0) }
        if let t = thumbURL(for: item) { urls.append(t) }
        if let pv = item.previewVideoFileName { urls.append(previewsDir.appendingPathComponent(pv)) }
        urls += (item.audioTracks ?? []).map { audioURL(for: $0) }
        return urls
    }

    // MARK: - Import & Media Analysis
    nonisolated static func friendlyImportTitle(
        rawSuggestedName: String, mediaType: VaultMediaType, sourceDevice: String,
        batchIndex: Int? = nil, batchTotal: Int = 1, now: Date = Date()
    ) -> String {
        let stem = URL(fileURLWithPath: rawSuggestedName).deletingPathExtension().lastPathComponent.trimmed, lower = stem.lowercased()
        let opaque = ["img_", "img-", "dsc", "pxl_", "mvimg_", "dji_", "fullsizerender", "renderedimage",
                      "rpreplay", "trim.", "wp_pick_", "mmexport", "wx_camera_", "cimg", "photo_"]
        let isOpaque = stem.isEmpty || stem.allSatisfy(\.isNumber) || opaque.contains(where: { lower.hasPrefix($0) })
            || stem.range(of: #"^[0-9a-fA-F-]{16,}$"#, options: .regularExpression) != nil
        if !isOpaque { return stem }
        let c = Calendar.current.dateComponents([.month, .day, .hour, .minute], from: now)
        let stamp = String(format: "%02d-%02d %02d:%02d", c.month ?? 1, c.day ?? 1, c.hour ?? 0, c.minute ?? 0)
        let prefix = (sourceDevice == "系统相册" ? "相册" : "导入") + (mediaType == .video ? "视频" : "壁纸")
        return batchTotal > 1 ? String(format: "%@ · %@ %02d", prefix, stamp, (batchIndex ?? 0) + 1) : "\(prefix) · \(stamp)"
    }

    func probeMissingVideoAudioStreamsIfNeeded() {
        let pending = items.compactMap { $0.mediaType == .video && $0.hasEmbeddedAudio == nil ? ($0.id, mediaURL(for: $0)) : nil }
        guard !pending.isEmpty else { return }
        Task.detached(priority: .utility) { [weak self] in
            var probed: [String: Bool] = [:]
            for (id, url) in pending where FileManager.default.fileExists(atPath: url.path) {
                probed[id] = !AVURLAsset(url: url).tracks(withMediaType: .audio).isEmpty
            }
            guard !probed.isEmpty else { return }
            let result = probed
            await MainActor.run { [weak self] in
                _ = self?.patchItems { item in
                    guard let flag = result[item.id], item.hasEmbeddedAudio != flag else { return false }
                    item.hasEmbeddedAudio = flag; return true
                }
            }
        }
    }

    func importFile(
        from tempURL: URL, suggestedFileName: String, titleOverride: String? = nil, sourceDevice: String,
        isCutoutHint: Bool = false, sha256: String? = nil, remoteID: String? = nil, hasSceneLayers: Bool = false,
        contentRating: String? = nil, previewVideoFileName: String? = nil, additionalFiles: [String]? = nil,
        audioTracks: [VaultAudioTrack]? = nil, batchIndex: Int? = nil, batchTotal: Int = 1
    ) async -> VaultItem? {
        if let existing = findDuplicate(sha256: sha256, remoteID: remoteID, isCutoutHint: isCutoutHint) {
            if hasSceneLayers && existing.hasSceneLayers != true { updateItemMetadata(id: existing.id) { $0.hasSceneLayers = true } }
            return existing
        }

        let id = UUID().uuidString, ext = suggestedFileName.lowerPathExt
        let safeExt = ext.isEmpty ? (tempURL.pathExtension.isEmpty ? "png" : tempURL.pathExtension.lowercased()) : ext
        let storedFileName = "\(id).\(safeExt)", mDir = mediaDir, tDir = thumbsDir
        guard let analyzed = await Task.detached(priority: .userInitiated, operation: {
            Self.analyzeAndWriteMedia(from: tempURL, id: id, storedFileName: storedFileName, safeExt: safeExt, mediaDir: mDir, thumbsDir: tDir, isCutoutHint: isCutoutHint)
        }).value else { return nil }

        let cleanTitle = titleOverride?.nilIfBlank
            ?? Self.friendlyImportTitle(rawSuggestedName: suggestedFileName, mediaType: analyzed.mediaType, sourceDevice: sourceDevice, batchIndex: batchIndex, batchTotal: batchTotal)
        let item = VaultItem.fromAnalyzed(
            id: id, title: cleanTitle, fileName: storedFileName, analyzed: analyzed, sourceDevice: sourceDevice,
            contentRating: contentRating, sha256: sha256?.lowercased(), remoteID: remoteID, hasSceneLayers: hasSceneLayers,
            previewVideoFileName: previewVideoFileName, additionalFiles: additionalFiles, audioTracks: audioTracks
        )
        insertStreamedItem(item)

        if item.mediaType == .video && previewVideoFileName == nil {
            let pDir = previewsDir, mURL = mDir.appendingPathComponent(storedFileName)
            Task.detached(priority: .utility) { [weak self] in
                if let clip = await Self.generateLightweightVideoPreview(srcURL: mURL, id: id, previewsDir: pDir) {
                    await MainActor.run { [weak self] in self?.updateItemMetadata(id: id) { $0.previewVideoFileName = clip } }
                }
            }
        }
        return item
    }

    nonisolated private static func writeDiskThumbnail(cg: CGImage, id: String, isCutout: Bool, thumbsDir: URL) -> String? {
        let img = UIImage(cgImage: cg)
        let (data, ext): (Data?, String) = isCutout ? (img.pngData(), "png") : (img.jpegData(compressionQuality: diskThumbnailJPEGQuality), "jpg")
        guard let data else { return nil }
        let name = "\(id).\(ext)"
        try? data.write(to: thumbsDir.appendingPathComponent(name), options: [.atomic])
        return name
    }

    nonisolated static func analyzeAndWriteMedia(
        from tempURL: URL, id: String, storedFileName: String, safeExt: String,
        mediaDir: URL, thumbsDir: URL, isCutoutHint: Bool
    ) -> AnalyzedMediaPayload? {
        let fm = FileManager.default, destURL = mediaDir.appendingPathComponent(storedFileName)
        try? fm.removeItem(at: destURL)
        guard (try? fm.copyItem(at: tempURL, to: destURL)) != nil else { return nil }
        let size = fm.fileSize(at: destURL)

        if ["mp4", "mov", "m4v", "webm"].contains(safeExt) {
            let asset = AVURLAsset(url: destURL), dur = CMTimeGetSeconds(asset.duration)
            let sz = asset.tracks(withMediaType: .video).first.map { $0.naturalSize.applying($0.preferredTransform) } ?? .zero
            let cg = ImagePipeline.extractVideoThumbnail(asset: asset, durationSeconds: dur, maxDimension: CGFloat(diskThumbnailMaxPx))
            return AnalyzedMediaPayload(
                mediaType: .video, width: Int(abs(sz.width).rounded()), height: Int(abs(sz.height).rounded()),
                durationSeconds: dur.isFinite ? dur : nil, fileSize: size, isTransparentCutout: false,
                thumbFileName: cg.flatMap { writeDiskThumbnail(cg: $0, id: id, isCutout: false, thumbsDir: thumbsDir) },
                colorBucket: cg.map(classifyColorBucket(cgImage:)), hasEmbeddedAudio: !asset.tracks(withMediaType: .audio).isEmpty
            )
        }
        let px = ImagePipeline.pixelSize(from: destURL)
        let thumbCG = ImagePipeline.downsampleCGImage(url: destURL, maxPixelSize: diskThumbnailMaxPx)
        let hasAlpha = isCutoutHint || (thumbCG.map(detectMeaningfulAlpha(cgImage:)) ?? false)
        return AnalyzedMediaPayload(
            mediaType: .image, width: Int(px?.width ?? 0), height: Int(px?.height ?? 0),
            durationSeconds: nil, fileSize: size, isTransparentCutout: hasAlpha,
            thumbFileName: thumbCG.flatMap { writeDiskThumbnail(cg: $0, id: id, isCutout: hasAlpha, thumbsDir: thumbsDir) },
            colorBucket: thumbCG.map(classifyColorBucket(cgImage:)), hasEmbeddedAudio: false
        )
    }

    nonisolated static func generateLightweightVideoPreview(srcURL: URL, id: String, previewsDir: URL) async -> String? {
        let fm = FileManager.default, outName = "\(id)_prev_hd.mp4", dstURL = previewsDir.appendingPathComponent(outName)
        guard fm.fileExists(atPath: srcURL.path) else { return nil }
        if fm.fileExists(atPath: dstURL.path), fm.fileSize(at: dstURL) > 2048 { return outName }

        let asset = AVURLAsset(url: srcURL)
        let exportSource: AVAsset = {
            guard let srcTrack = asset.tracks(withMediaType: .video).first else { return asset }
            let comp = AVMutableComposition()
            guard let compTrack = comp.addMutableTrack(withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid) else { return asset }
            compTrack.preferredTransform = srcTrack.preferredTransform
            let tDur = CMTimeGetSeconds(srcTrack.timeRange.duration), rawDur = (tDur.isFinite && tDur > 0) ? tDur : CMTimeGetSeconds(asset.duration)
            let range = CMTimeRange(start: .zero, duration: CMTime(seconds: (rawDur.isFinite && rawDur > 0) ? min(rawDur, 12) : 12, preferredTimescale: 600))
            return (try? compTrack.insertTimeRange(range, of: srcTrack, at: .zero)) != nil ? comp : asset
        }()

        for preset in [AVAssetExportPreset1280x720, AVAssetExportPreset960x540] {
            if Task.isCancelled { return nil }
            guard let session = AVAssetExportSession(asset: exportSource, presetName: preset) else { continue }
            let tmpURL = previewsDir.appendingPathComponent("\(id)_\(UUID().uuidString).tmp.mp4")
            try? fm.removeItem(at: tmpURL)
            session.outputURL = tmpURL; session.outputFileType = .mp4; session.shouldOptimizeForNetworkUse = true
            if exportSource === asset {
                let dur = CMTimeGetSeconds(asset.duration)
                if dur.isFinite && dur > 14 { session.timeRange = CMTimeRange(start: .zero, duration: CMTime(seconds: 12, preferredTimescale: 600)) }
            }
            await withTaskCancellationHandler {
                await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in session.exportAsynchronously { cont.resume() } }
            } onCancel: {
                session.cancelExport()
            }
            if !Task.isCancelled, session.status == .completed, fm.fileExists(atPath: tmpURL.path), fm.replaceItem(at: dstURL, movingFrom: tmpURL) { return outName }
            try? fm.removeItem(at: tmpURL)
        }
        return nil
    }

    private func migrateRetinaThumbnailsIfNeeded(announceCompletion: Bool = false) {
        guard UserDefaults.standard.integer(forKey: "wp_thumb_schema") < 3 else { return }
        if items.isEmpty {
            UserDefaults.standard.set(3, forKey: "wp_thumb_schema")
            if announceCompletion { showToast("当前离线库暂无需要重建缩略图的壁纸") }
            return
        }
        let snapshot = items, mDir = mediaDir, tDir = thumbsDir
        thumbMigrationTask?.cancel()
        thumbMigrationTask = Task.detached(priority: .utility) { [weak self] in
            var updatedMap: [String: (String, String)] = [:]
            for item in snapshot {
                if Task.isCancelled { return }
                let srcURL = mDir.appendingPathComponent(item.fileName)
                guard FileManager.default.fileExists(atPath: srcURL.path) else { continue }
                let cg: CGImage? = item.mediaType == .video
                    ? ImagePipeline.extractVideoThumbnail(asset: AVURLAsset(url: srcURL), durationSeconds: item.durationSeconds ?? 1, maxDimension: CGFloat(Self.diskThumbnailMaxPx))
                    : ImagePipeline.downsampleCGImage(url: srcURL, maxPixelSize: Self.diskThumbnailMaxPx)
                if let cg, let name = Self.writeDiskThumbnail(cg: cg, id: item.id, isCutout: item.isTransparentCutout, thumbsDir: tDir) {
                    updatedMap[item.id] = (name, item.colorBucket ?? Self.classifyColorBucket(cgImage: cg))
                }
            }
            let finalMap = updatedMap
            await MainActor.run { [weak self] in
                guard let self, !Task.isCancelled else { return }
                RetinaThumbnailCache.shared.removeAll()
                self.patchItems { item in
                    guard let upd = finalMap[item.id] else { return false }
                    item.thumbFileName = upd.0; item.colorBucket = upd.1; return true
                }
                self.saveCatalog(); self.thumbRevision += 1
                UserDefaults.standard.set(3, forKey: "wp_thumb_schema")
                if announceCompletion { Haptics.notify(.success); self.showToast("已完成 \(finalMap.count) 项高清缩略图重建") }
            }
        }
    }

    private func upgradeLegacyAndMissingVideoPreviewsIfNeeded() {
        let pDir = previewsDir, mDir = mediaDir
        let needsLegacyCleanup = UserDefaults.standard.integer(forKey: "wp_preview_video_schema") < 4
        if needsLegacyCleanup {
            patchItems { item in
                guard item.mediaType == .video, let pv = item.previewVideoFileName, !pv.hasSuffix("_prev_hd.mp4") else { return false }
                item.previewVideoFileName = nil; return true
            }
            UserDefaults.standard.set(4, forKey: "wp_preview_video_schema")
        }
        let videos = items.filter { $0.mediaType == .video }
        guard needsLegacyCleanup || !videos.isEmpty else { return }
        videoPreviewMigrationTask?.cancel()
        videoPreviewMigrationTask = Task.detached(priority: .utility) { [weak self] in
            let fm = FileManager.default
            if needsLegacyCleanup {
                fm.removeContents(of: pDir) { !$0.lastPathComponent.hasSuffix("_prev_hd.mp4") }
            }
            for item in videos {
                if Task.isCancelled { return }
                if let pv = item.previewVideoFileName, pv.hasSuffix("_prev_hd.mp4"), fm.fileExists(atPath: pDir.appendingPathComponent(pv).path) { continue }
                let srcURL = mDir.appendingPathComponent(item.fileName)
                guard fm.fileExists(atPath: srcURL.path),
                      let clip = await Self.generateLightweightVideoPreview(srcURL: srcURL, id: item.id, previewsDir: pDir) else { continue }
                let iid = item.id
                await MainActor.run { [weak self] in
                    guard let self, !Task.isCancelled else { return }
                    self.updateItemMetadata(id: iid) { $0.previewVideoFileName = clip }
                }
            }
        }
    }

    // MARK: - User Actions
    func toggleFavorite(_ item: VaultItem) {
        guard let idx = items.firstIndex(where: { $0.id == item.id }) else { return }
        items[idx].isFavorite.toggle(); saveCatalogDebounced(); Haptics.impact(.light)
    }

    func setFavorite(ids: Set<String>, favorite: Bool) {
        if patchItems({ item in
            guard ids.contains(item.id) && item.isFavorite != favorite else { return false }
            item.isFavorite = favorite; return true
        }) {
            saveCatalog(); Haptics.notify(.success); showToast(favorite ? "已批量设为喜欢" : "已取消所选喜欢标记")
        }
    }

    func deleteItems(ids: Set<String>) {
        let targets = items.filter { ids.contains($0.id) }.flatMap { allFileURLs(for: $0) }
        items.removeAll { ids.contains($0.id) }
        saveCatalog()
        onItemsDeleted?(ids)
        Haptics.notify(.success)
        removeFilesAsync(targets)
    }

    nonisolated private static func preparePasteboardPayload(data: Data, ext: String) -> (String, Data) {
        switch ext.lowercased() {
        case "png": return (UTType.png.identifier, data)
        case "jpg", "jpeg": return (UTType.jpeg.identifier, data)
        default:
            if let png = UIImage(data: data)?.pngData() { return (UTType.png.identifier, png) }
            return (UTType.data.identifier, data)
        }
    }

    private func copyEncodedToPasteboard(
        successMessage: String, respectHapticPref: Bool = false,
        prepare: @escaping @Sendable () -> Result<(String, Data), Error>
    ) {
        Task { [weak self] in
            let res = await Task.detached(priority: .userInitiated, operation: prepare).value
            guard let self else { return }
            switch res {
            case .success(let (uti, bytes)):
                UIPasteboard.general.setItems([[uti: bytes]])
                if !respectHapticPref || self.clipboardHapticEnabled { Haptics.notify(.success) }
                self.showToast(successMessage)
            case .failure(let err): self.showToast(err.localizedDescription, isError: true)
            }
        }
    }

    func copyLosslessToClipboard(item: VaultItem, variantIndex: Int = 0) {
        guard item.mediaType == .image else { showToast("视频暂不支持直接复制到剪贴板，请点「存入相册」保存原视频"); return }
        let url = mediaURL(for: item, variantIndex: variantIndex)
        copyEncodedToPasteboard(successMessage: "已无损复制原图，切去微信直接粘贴发送") {
            guard FileManager.default.fileExists(atPath: url.path) else {
                return .failure(NSError(domain: "WallPull", code: 1, userInfo: [NSLocalizedDescriptionKey: "读取原图失败：源文件已丢失"]))
            }
            do { return .success(Self.preparePasteboardPayload(data: try Data(contentsOf: url, options: [.mappedIfSafe]), ext: url.pathExtension)) }
            catch { return .failure(NSError(domain: "WallPull", code: 2, userInfo: [NSLocalizedDescriptionKey: "读取原图失败：\(error.localizedDescription)"])) }
        }
    }

    func copyUIImageLosslessToClipboard(_ image: UIImage, toastMessage: String = "已无损复制透明立绘到剪贴板，切去微信直接粘贴") {
        copyEncodedToPasteboard(successMessage: toastMessage) {
            guard let png = image.pngData() else {
                return .failure(NSError(domain: "WallPull", code: 3, userInfo: [NSLocalizedDescriptionKey: "编码透明 PNG 失败"]))
            }
            return .success((UTType.png.identifier, png))
        }
    }

    func copyIncomingBytesToClipboard(_ data: Data, fileName: String, senderAlias: String) {
        let ext = fileName.lowerPathExt
        copyEncodedToPasteboard(successMessage: "已收到「\(senderAlias)」推送的图片至剪贴板 · 切去微信直接粘贴", respectHapticPref: true) {
            .success(Self.preparePasteboardPayload(data: data, ext: ext))
        }
    }

    func importCutoutImage(
        _ image: UIImage, title: String, isTransparent: Bool, contentRating: String? = nil,
        sourceDevice: String = "透视拆解台", toastMessage: String = "已将拆图成品收入离线壁纸库"
    ) async -> VaultItem? {
        let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("wp_studio_\(UUID().uuidString).png")
        let wrote = await Task.detached(priority: .userInitiated) {
            image.pngData().map { (try? $0.write(to: tmp, options: [.atomic])) != nil } ?? false
        }.value
        guard wrote else { return nil }
        defer { try? FileManager.default.removeItem(at: tmp) }
        let created = await importFile(from: tmp, suggestedFileName: "\(title).png", titleOverride: title, sourceDevice: sourceDevice, isCutoutHint: isTransparent, contentRating: contentRating)
        if created != nil { Haptics.notify(.success); showToast(toastMessage) }
        return created
    }

    private func addPhotoAssets(_ entries: [(type: PHAssetResourceType, url: URL?, data: Data?)], successMessage: (Int) -> String) async {
        guard await requestPhotoAddPermission() else { showToast("请在系统设置中允许 WallPull 访问「照片」", isError: true); return }
        var saved = 0, lastError: String?
        for e in entries {
            do {
                try await PHPhotoLibrary.shared().performChanges {
                    let req = PHAssetCreationRequest.forAsset()
                    if let url = e.url { req.addResource(with: e.type, fileURL: url, options: nil) }
                    else if let data = e.data { req.addResource(with: e.type, data: data, options: nil) }
                }
                saved += 1
            } catch { lastError = error.localizedDescription }
        }
        if saved > 0 { Haptics.notify(.success); showToast(successMessage(saved)) }
        else { showToast("存入相册失败：\(lastError ?? "未知错误")", isError: true) }
    }

    func saveMediaURLToPhotos(_ fileURL: URL, isVideo: Bool) async {
        guard FileManager.default.fileExists(atPath: fileURL.path) else { showToast("源文件不存在", isError: true); return }
        await addPhotoAssets([(isVideo ? .video : .photo, fileURL, nil)]) { _ in "已无损存入系统相册" }
    }

    func saveToPhotos(items targets: [VaultItem]) async {
        guard !targets.isEmpty else { return }
        let fm = FileManager.default
        let entries: [(PHAssetResourceType, URL?, Data?)] = targets.flatMap { item in
            (0..<max(1, item.allMediaFileNames.count)).compactMap { vIdx in
                let url = mediaURL(for: item, variantIndex: vIdx)
                return fm.fileExists(atPath: url.path) ? (item.mediaType == .video ? .video : .photo, url, nil) : nil
            }
        }
        await addPhotoAssets(entries) { $0 == 1 ? "已无损存入系统相册" : "已无损存入 \($0) 份原文件到系统相册" }
    }

    func saveUIImageToPhotos(_ image: UIImage) async {
        guard let png = await Task.detached(priority: .userInitiated, operation: { image.pngData() }).value else {
            showToast("导出图片编码失败", isError: true); return
        }
        await addPhotoAssets([(.photo, nil, png)]) { _ in "已无损存入系统相册" }
    }

    func clearThumbCache() {
        thumbMigrationTask?.cancel(); videoPreviewMigrationTask?.cancel()
        RetinaThumbnailCache.shared.removeAll(); PCThumbnailCache.shared.clearAll()
        GalleryVideoPreviewCoordinator.shared.clearFailedURLs()
        patchItems { item in
            guard item.mediaType == .video && item.previewVideoFileName != nil else { return false }
            item.previewVideoFileName = nil; return true
        }
        saveCatalog()
        UserDefaults.standard.set(0, forKey: "wp_thumb_schema")
        UserDefaults.standard.set(0, forKey: "wp_preview_video_schema")
        showToast("正在后台重新生成高清 Retina 缩略图与视频轻量预览流…")
        let pDir = previewsDir
        Task.detached(priority: .utility) { [weak self] in
            FileManager.default.removeContents(of: pDir)
            await MainActor.run { [weak self] in
                self?.migrateRetinaThumbnailsIfNeeded(announceCompletion: true)
                self?.upgradeLegacyAndMissingVideoPreviewsIfNeeded()
            }
        }
    }

    private final class LockedBox<T>: @unchecked Sendable {
        private let lock = NSLock()
        private var value: T
        init(_ initial: T) { value = initial }
        func mutate(_ body: (inout T) -> Void) { lock.locked { body(&value) } }
        func snapshot() -> T { lock.locked { value } }
    }

    // MARK: - Parallel O(N) + 9-Band MIH Duplicate Scanner
    func scanDuplicates() async -> DuplicateScanReport {
        let snapshot = items, mDir = mediaDir, tDir = thumbsDir
        let worker = Task.detached(priority: .userInitiated) {
            Self.performDuplicateScan(snapshot: snapshot, mediaDir: mDir, thumbsDir: tDir)
        }
        let (computedFPs, report) = await withTaskCancellationHandler {
            await worker.value
        } onCancel: {
            worker.cancel()
        }
        guard !Task.isCancelled else { return report }
        if !computedFPs.isEmpty {
            patchItems { item in
                guard let fp = computedFPs[item.id] else { return false }
                item.visualFingerprint = fp; return true
            }
        }
        return report
    }

    nonisolated static func streamedFullSHA256(_ url: URL) -> String? {
        let fd = Darwin.open(url.path, O_RDONLY)
        guard fd >= 0 else { return nil }
        defer { Darwin.close(fd) }
        var hasher = SHA256(), buf = [UInt8](repeating: 0, count: 65536)
        while true {
            let n = buf.withUnsafeMutableBytes { ptr in ptr.baseAddress.map { Darwin.read(fd, $0, ptr.count) } ?? -1 }
            if n < 0 { if Darwin.errno == EINTR { continue }; return nil }
            if n == 0 { break }
            buf.withUnsafeBytes { if let b = $0.baseAddress { hasher.update(bufferPointer: UnsafeRawBufferPointer(start: b, count: n)) } }
        }
        return hasher.finalize().hexString
    }

    nonisolated private static let mihBandSpecs: [(shift: UInt64, mask: UInt64)] = [
        (0, 0x7F), (7, 0x7F), (14, 0x7F), (21, 0x7F), (28, 0x7F), (35, 0x7F), (42, 0x7F), (49, 0x7F), (56, 0xFF),
    ]

    nonisolated private static func performDuplicateScan(
        snapshot: [VaultItem], mediaDir mDir: URL, thumbsDir tDir: URL
    ) -> ([String: CachedVisualFingerprint], DuplicateScanReport) {
        let computedBox = LockedBox([CachedVisualFingerprint?](repeating: nil, count: snapshot.count))
        DispatchQueue.concurrentPerform(iterations: snapshot.count) { i in
            if Task.isCancelled { return }
            let item = snapshot[i]
            if let existing = item.visualFingerprint { computedBox.mutate { $0[i] = existing }; return }
            let fm = FileManager.default, mediaPath = mDir.appendingPathComponent(item.fileName)
            let imgURL: URL? = item.thumbFileName.map { tDir.appendingPathComponent($0) }.flatMap { fm.fileExists(atPath: $0.path) ? $0 : nil }
                ?? (item.mediaType == .image && fm.fileExists(atPath: mediaPath.path) ? mediaPath : nil)
            guard let imgURL, let fp = autoreleasepool(invoking: { computeVisualFingerprint(imageURL: imgURL, sourceURL: mediaPath) }) else { return }
            computedBox.mutate { $0[i] = fp }
        }
        let computedByIdx = computedBox.snapshot()

        var newFPs: [String: CachedVisualFingerprint] = [:], entries: [(item: VaultItem, fp: CachedVisualFingerprint)] = []
        entries.reserveCapacity(snapshot.count)
        for i in snapshot.indices {
            guard let fp = computedByIdx[i] else { continue }
            if snapshot[i].visualFingerprint == nil { newFPs[snapshot[i].id] = fp }
            entries.append((snapshot[i], fp))
        }
        let n = entries.count
        guard n >= 2 else { return (newFPs, DuplicateScanReport(groups: [], scannedCount: n, totalRedundantCount: 0, totalReclaimableBytes: 0)) }

        let ranked = entries.indices.sorted { ia, ib in
            let a = entries[ia].item, b = entries[ib].item
            if a.pixelCount != b.pixelCount { return a.pixelCount > b.pixelCount }
            if a.hasMusic != b.hasMusic { return a.hasMusic }
            return a.fileSize != b.fileSize ? a.fileSize > b.fileSize : a.addedAt < b.addedAt
        }
        var rankOf = [Int](repeating: 0, count: n)
        for (pos, entryIdx) in ranked.enumerated() { rankOf[entryIdx] = pos }

        struct ExactKey: Hashable { let type: VaultMediaType; let size: Int64; let prefix: String }
        struct BandKey: Hashable { let type: VaultMediaType; let bandVal: UInt16 }
        func exactKey(_ e: (item: VaultItem, fp: CachedVisualFingerprint)) -> ExactKey? {
            guard e.item.fileSize > 0, let p = e.fp.prefixDigest?.nilIfBlank else { return nil }
            return ExactKey(type: e.item.mediaType, size: e.item.fileSize, prefix: p)
        }
        func bandKey(_ e: (item: VaultItem, fp: CachedVisualFingerprint), _ spec: (shift: UInt64, mask: UInt64)) -> BandKey {
            BandKey(type: e.item.mediaType, bandVal: UInt16((e.fp.dHash >> spec.shift) & spec.mask))
        }

        var exactBuckets: [ExactKey: [Int]] = [:]
        var bandTables = Array(repeating: [BandKey: [Int]](), count: mihBandSpecs.count)
        for idx in ranked {
            let e = entries[idx]
            if let ek = exactKey(e) { exactBuckets[ek, default: []].append(idx) }
            if e.fp.lumaRange >= 14 {
                for (b, spec) in mihBandSpecs.enumerated() { bandTables[b][bandKey(e, spec), default: []].append(idx) }
            }
        }

        let shaBox = LockedBox([Int: String]())
        let colliding = exactBuckets.values.filter { $0.count >= 2 }.flatMap { $0 }
        DispatchQueue.concurrentPerform(iterations: colliding.count) { k in
            if Task.isCancelled { return }
            let idx = colliding[k], item = entries[idx].item
            let digest = item.sha256?.nilIfBlank?.lowercased() ?? streamedFullSHA256(mDir.appendingPathComponent(item.fileName))
            if let digest { shaBox.mutate { $0[idx] = digest } }
        }
        let shaByIdx = shaBox.snapshot()

        var assigned = [Bool](repeating: false, count: n), groups: [DuplicateGroup] = [], totalRedundant = 0, totalReclaimable: Int64 = 0
        for anchorIdx in ranked where !assigned[anchorIdx] {
            let anchor = entries[anchorIdx], anchorRank = rankOf[anchorIdx]
            var cands = Set<Int>()
            func collect(_ list: [Int]?) {
                for c in list ?? [] where c != anchorIdx && !assigned[c] && rankOf[c] > anchorRank { cands.insert(c) }
            }
            collect(exactKey(anchor).flatMap { exactBuckets[$0] })
            if anchor.fp.lumaRange >= 14 {
                for (b, spec) in mihBandSpecs.enumerated() { collect(bandTables[b][bandKey(anchor, spec)]) }
            }

            var matched: [(idx: Int, exact: Bool, sim: Int, reason: String)] = []
            for candIdx in cands.sorted(by: { rankOf[$0] < rankOf[$1] }) {
                let cand = entries[candIdx]
                if anchor.item.fileSize > 0 && anchor.item.fileSize == cand.item.fileSize,
                   let s1 = shaByIdx[anchorIdx], let s2 = shaByIdx[candIdx], s1 == s2 {
                    matched.append((candIdx, anchor.item.width == cand.item.width && anchor.item.height == cand.item.height, 100, "100% 完全一致（重复文件）"))
                    continue
                }
                guard anchor.fp.lumaRange >= 14 && cand.fp.lumaRange >= 14 else { continue }
                let dDist = (anchor.fp.dHash ^ cand.fp.dHash).nonzeroBitCount, aDist = (anchor.fp.aHash ^ cand.fp.aHash).nonzeroBitCount
                let dr = anchor.fp.meanR - cand.fp.meanR, dg = anchor.fp.meanG - cand.fp.meanG, db = anchor.fp.meanB - cand.fp.meanB
                guard dDist <= 8 && aDist <= 10 && (dr * dr + dg * dg + db * db) < 1764 else { continue }
                let sim = min(99, max(50, Int((1.0 - (Double(dDist) * 0.65 + Double(aDist) * 0.35) / 64.0) * 100.0)))
                let reason = (cand.item.pixelCount > 0 && anchor.item.pixelCount > cand.item.pixelCount)
                    ? "疑似低清晰度版本（\(sim)% 相似）" : "画面高度相似（\(sim)%）"
                matched.append((candIdx, false, sim, reason))
            }

            guard !matched.isEmpty else { continue }
            assigned[anchorIdx] = true
            var itemsList = [DuplicateCandidateItem(item: anchor.item, isRecommendedKeep: true, isExactMatch: false, similarityPercent: 100, reason: "最高规格 · 推荐保留")]
            var groupReclaim: Int64 = 0
            for m in matched {
                assigned[m.idx] = true; let ci = entries[m.idx].item
                groupReclaim += max(0, ci.fileSize); totalRedundant += 1
                itemsList.append(DuplicateCandidateItem(item: ci, isRecommendedKeep: false, isExactMatch: m.exact, similarityPercent: m.sim, reason: m.reason))
            }
            totalReclaimable += groupReclaim
            groups.append(DuplicateGroup(id: anchor.item.id, items: itemsList, reclaimableBytes: groupReclaim))
        }
        groups.sort { $0.reclaimableBytes > $1.reclaimableBytes }
        return (newFPs, DuplicateScanReport(groups: groups, scannedCount: n, totalRedundantCount: totalRedundant, totalReclaimableBytes: totalReclaimable))
    }

    nonisolated private static func computeVisualFingerprint(imageURL: URL, sourceURL: URL) -> CachedVisualFingerprint? {
        guard let cg = ImagePipeline.downsampleCGImage(url: imageURL, maxPixelSize: 64) else { return nil }
        return ImagePipeline.withRGBABytes(cgImage: cg, width: 9, height: 8, interpolation: .medium) { raw in
            var luma = [Float](repeating: 0, count: 72), sumR: Float = 0, sumG: Float = 0, sumB: Float = 0, sumL: Float = 0, minL: Float = 255, maxL: Float = 0
            for y in 0..<8 {
                for x in 0..<9 {
                    let i = (y * 9 + x) * 4, r = Float(raw[i]), g = Float(raw[i + 1]), b = Float(raw[i + 2])
                    let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b
                    luma[y * 9 + x] = lum
                    if x < 8 { sumR += r; sumG += g; sumB += b; sumL += lum; minL = min(minL, lum); maxL = max(maxL, lum) }
                }
            }
            let meanL = sumL / 64.0
            var dHash: UInt64 = 0, aHash: UInt64 = 0, bit: UInt64 = 0
            for y in 0..<8 {
                for x in 0..<8 {
                    let v = luma[y * 9 + x]
                    if v > luma[y * 9 + x + 1] { dHash |= (1 << bit) }
                    if v >= meanL { aHash |= (1 << bit) }
                    bit += 1
                }
            }
            var prefixDigest: String?
            let fd = Darwin.open(sourceURL.path, O_RDONLY)
            if fd >= 0 {
                defer { Darwin.close(fd) }
                var pbuf = [UInt8](repeating: 0, count: 65536)
                let n = pbuf.withUnsafeMutableBytes { $0.baseAddress.map { Darwin.read(fd, $0, 65536) } ?? -1 }
                if n > 0 {
                    var hasher = SHA256()
                    pbuf.withUnsafeBytes { ptr in
                        if let base = ptr.baseAddress {
                            hasher.update(bufferPointer: UnsafeRawBufferPointer(start: base, count: n))
                        }
                    }
                    prefixDigest = hasher.finalize().hexString
                }
            }
            return CachedVisualFingerprint(
                dHash: dHash, aHash: aHash, meanR: sumR / 64, meanG: sumG / 64, meanB: sumB / 64,
                lumaRange: UInt8(max(0, min(255, Int((maxL - minL).rounded())))), prefixDigest: prefixDigest
            )
        }
    }

    // MARK: - GitHub Latest Release Check
    func checkForAppUpdate() async -> (hasUpdate: Bool, latestTag: String, releaseURL: URL, errorMessage: String?) {
        let fallbackURL = AppInfoConstants.repoURL.appendingPathComponent("releases/latest")
        let cfg = URLSessionConfiguration.ephemeral; cfg.timeoutIntervalForRequest = 10
        let session = URLSession(configuration: cfg, delegate: NonRedirectUpdateDelegate(), delegateQueue: nil)
        defer { session.invalidateAndCancel() }

        var latestTag: String?
        var req = URLRequest(url: fallbackURL); req.httpMethod = "HEAD"
        if let (_, resp) = try? await session.data(for: req),
           let loc = (resp as? HTTPURLResponse)?.value(forHTTPHeaderField: "Location"),
           let range = loc.range(of: "/releases/tag/") {
            latestTag = String(loc[range.upperBound...]).trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
        }
        if latestTag == nil, let apiURL = URL(string: "https://api.github.com/repos/XiaonanXY/WallPull/releases/latest") {
            var apiReq = URLRequest(url: apiURL, timeoutInterval: 10); apiReq.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
            if let (data, resp) = try? await URLSession.shared.data(for: apiReq), (resp as? HTTPURLResponse)?.statusCode == 200,
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] { latestTag = obj["tag_name"] as? String }
        }
        guard let tag = latestTag?.nilIfBlank else {
            return (false, AppInfoConstants.version, fallbackURL, "无法连接 GitHub 检查更新，请检查网络或代理设置")
        }
        return (Self.compareVersionStrings(remote: tag, local: AppInfoConstants.version) > 0, tag, AppInfoConstants.repoURL.appendingPathComponent("releases/tag/\(tag)"), nil)
    }

    nonisolated private static func compareVersionStrings(remote: String, local: String) -> Int {
        func parse(_ s: String) -> [Int] {
            (s.trimmed.trimmingCharacters(in: CharacterSet(charactersIn: "vV")).split(separator: "-").first.map(String.init) ?? "")
                .split(separator: ".").map { Int($0) ?? 0 }
        }
        let r = parse(remote), l = parse(local)
        for i in 0..<max(r.count, l.count) {
            let rv = i < r.count ? r[i] : 0, lv = i < l.count ? l[i] : 0
            if rv != lv { return rv > lv ? 1 : -1 }
        }
        return 0
    }

    func requestPhotoAddPermission() async -> Bool {
        let cur = PHPhotoLibrary.authorizationStatus(for: .addOnly)
        if cur == .authorized || cur == .limited { return true }
        return await withCheckedContinuation { cont in
            PHPhotoLibrary.requestAuthorization(for: .addOnly) { cont.resume(returning: $0 == .authorized || $0 == .limited) }
        }
    }

    // MARK: - Zero-Copy Offline 2D Scene Compositor + Inward UInt32 Alpha Trim
    nonisolated static func compositeOfflineStudioLayers(
        studioItemDir: URL, bundle: OfflineStudioBundle, visibleGroupKeys: Set<String>, trimBounds: Bool
    ) -> UIImage? {
        let selected = bundle.groups.filter { visibleGroupKeys.contains($0.key) }
        guard !selected.isEmpty else { return nil }
        var canvasW = bundle.canvasWidth, canvasH = bundle.canvasHeight
        if canvasW <= 0 || canvasH <= 0,
           let sz = selected.lazy.compactMap({ ImagePipeline.pixelSize(from: studioItemDir.appendingPathComponent($0.pngFileName)) }).first {
            canvasW = Int(sz.width); canvasH = Int(sz.height)
        }
        guard canvasW > 0, canvasH > 0,
              let ctx = CGContext(data: nil, width: canvasW, height: canvasH, bitsPerComponent: 8, bytesPerRow: canvasW * 4,
                                  space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }

        let rect = CGRect(x: 0, y: 0, width: canvasW, height: canvasH); ctx.clear(rect)
        var drewAny = false
        for g in selected {
            autoreleasepool {
                if let data = try? Data(contentsOf: studioItemDir.appendingPathComponent(g.pngFileName), options: [.mappedIfSafe]),
                   let cg = UIImage(data: data)?.cgImage { ctx.draw(cg, in: rect); drewAny = true }
            }
        }
        guard drewAny, let composed = ctx.makeImage() else { return nil }
        if trimBounds, let rawPtr = ctx.data,
           let cropRect = alphaTrimRect(rgbaBuffer: rawPtr, width: canvasW, height: canvasH, bytesPerRow: canvasW * 4),
           let trimmed = composed.cropping(to: cropRect) { return UIImage(cgImage: trimmed) }
        return UIImage(cgImage: composed)
    }

    nonisolated private static func alphaTrimRect(rgbaBuffer: UnsafeRawPointer, width w: Int, height h: Int, bytesPerRow: Int) -> CGRect? {
        guard w > 4, h > 4 else { return nil }
        let stride32 = bytesPerRow / 4, px = rgbaBuffer.assumingMemoryBound(to: UInt32.self)
        @inline(__always) func opaque(_ y: Int, _ x: Int) -> Bool { ((px[y * stride32 + x] & 0xFF00_0000) >> 24) > 8 }
        guard let minY = (0..<h).first(where: { y in (0..<w).contains { opaque(y, $0) } }),
              let maxY = (minY..<h).reversed().first(where: { y in (0..<w).contains { opaque(y, $0) } }),
              let minX = (0..<w).first(where: { x in (minY...maxY).contains { opaque($0, x) } }),
              let maxX = (minX..<w).reversed().first(where: { x in (minY...maxY).contains { opaque($0, x) } }) else { return nil }
        let pad = 4, cx = max(0, minX - pad), cy = max(0, minY - pad)
        return CGRect(x: cx, y: cy, width: min(w - cx, maxX - minX + 1 + pad * 2), height: min(h - cy, maxY - minY + 1 + pad * 2))
    }

    nonisolated private static func detectMeaningfulAlpha(cgImage: CGImage) -> Bool {
        let a = cgImage.alphaInfo
        guard a != .none && a != .noneSkipFirst && a != .noneSkipLast else { return false }
        return ImagePipeline.withRGBABytes(cgImage: cgImage, width: 48, height: 48) { px in
            stride(from: 3, to: px.count, by: 4).reduce(0) { $0 + (px[$1] < 220 ? 1 : 0) } >= 116
        } ?? false
    }

    nonisolated private static func classifyColorBucket(cgImage: CGImage) -> String {
        ImagePipeline.withRGBABytes(cgImage: cgImage, width: 24, height: 24) { px in
            var rSum = 0.0, gSum = 0.0, bSum = 0.0, weight = 0.0
            for i in stride(from: 0, to: px.count, by: 4) {
                let a = Double(px[i + 3]) / 255.0
                if a < 0.25 { continue }
                rSum += min(255, Double(px[i]) / a) * a; gSum += min(255, Double(px[i + 1]) / a) * a; bSum += min(255, Double(px[i + 2]) / a) * a; weight += a
            }
            guard weight > 0 else { return "dark" }
            let r = rSum / weight / 255, g = gSum / weight / 255, b = bSum / weight / 255
            let maxC = max(r, g, b), minC = min(r, g, b), d = maxC - minC, l = (maxC + minC) * 0.5
            if l < 0.26 { return "dark" }
            if l > 0.78 && d < 0.16 { return "light" }
            if d < 0.10 { return l >= 0.5 ? "light" : "dark" }
            var hue = (maxC == r ? ((g - b) / d).truncatingRemainder(dividingBy: 6) : (maxC == g ? ((b - r) / d) + 2 : ((r - g) / d) + 4)) * 60
            if hue < 0 { hue += 360 }
            if hue >= 180 && hue < 255 { return "blue" }
            if hue >= 255 && hue < 330 { return "purple" }
            return (hue >= 75 && hue < 180) ? "green" : "warm"
        } ?? "dark"
    }
}
