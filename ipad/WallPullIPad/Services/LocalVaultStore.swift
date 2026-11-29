import AVFoundation
import CryptoKit
import Foundation
import ImageIO
import Photos
import SwiftUI
import UIKit
import UniformTypeIdentifiers

final class RetinaThumbnailCache: @unchecked Sendable {
    static let shared = RetinaThumbnailCache()
    private let cache: NSCache<NSString, UIImage>
    private var memoryWarningObserver: NSObjectProtocol?

    private init() {
        let c = NSCache<NSString, UIImage>()
        let ramGB = Double(ProcessInfo.processInfo.physicalMemory) / 1_073_741_824.0
        if ramGB <= 4.5 {
            c.countLimit = 200
            c.totalCostLimit = 110 * 1024 * 1024
        } else if ramGB <= 6.5 {
            c.countLimit = 280
            c.totalCostLimit = 160 * 1024 * 1024
        } else {
            c.countLimit = 360
            c.totalCostLimit = 220 * 1024 * 1024
        }
        self.cache = c
        self.memoryWarningObserver = NotificationCenter.default.addObserver(
            forName: UIApplication.didReceiveMemoryWarningNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            self?.removeAll()
        }
    }

    func image(forKey key: String) -> UIImage? {
        cache.object(forKey: key as NSString)
    }

    func setImage(_ image: UIImage, forKey key: String) {
        let px = Int((image.size.width * image.scale) * (image.size.height * image.scale))
        cache.setObject(image, forKey: key as NSString, cost: max(1, px * 4))
    }

    static func cacheKey(url: URL, revision: Int, maxPixelSize: CGFloat = 720) -> String {
        "\(url.path)#\(revision)#\(Int(maxPixelSize.rounded()))"
    }

    func removeAll() {
        cache.removeAllObjects()
    }
}

private final class CatalogSaveCoalescer: @unchecked Sendable {
    private let queue = DispatchQueue(label: "com.wallpull.ipad.catalog.save", qos: .utility)
    private let lock = NSLock()
    private var latestVersion: Int = 0

    func enqueue(snapshot: [VaultItem], targetURL: URL, backupURL: URL) {
        lock.lock()
        latestVersion += 1
        let version = latestVersion
        lock.unlock()

        queue.async { [weak self] in
            guard let self else { return }
            self.lock.lock()
            let current = self.latestVersion
            self.lock.unlock()
            guard version == current else { return }

            let enc = JSONEncoder()
            if let data = try? enc.encode(snapshot) {
                if FileManager.default.fileExists(atPath: targetURL.path),
                   let curSize = (try? FileManager.default.attributesOfItem(atPath: targetURL.path)[.size] as? NSNumber)?.int64Value,
                   curSize > 2 {
                    let tmpBak = backupURL.appendingPathExtension("tmp")
                    try? FileManager.default.removeItem(at: tmpBak)
                    if (try? FileManager.default.copyItem(at: targetURL, to: tmpBak)) != nil {
                        try? FileManager.default.removeItem(at: backupURL)
                        try? FileManager.default.moveItem(at: tmpBak, to: backupURL)
                    }
                }
                try? data.write(to: targetURL, options: [.atomic])
            }
        }
    }
}

private final class NonRedirectUpdateDelegate: NSObject, URLSessionTaskDelegate {
    func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping (URLRequest?) -> Void
    ) {
        completionHandler(nil)
    }
}

private struct LossyVaultItemList: Decodable {
    let items: [VaultItem]

    private struct SkipElement: Decodable {}

    init(from decoder: Decoder) throws {
        var container = try decoder.unkeyedContainer()
        var decoded: [VaultItem] = []
        while !container.isAtEnd {
            if let item = try? container.decode(VaultItem.self) {
                decoded.append(item)
            } else {
                _ = try? container.decode(SkipElement.self)
            }
        }
        self.items = decoded
    }
}

struct AnalyzedMediaPayload: Sendable {
    let mediaType: VaultMediaType
    let width: Int
    let height: Int
    let durationSeconds: Double?
    let fileSize: Int64
    let isTransparentCutout: Bool
    let thumbFileName: String?
    let colorBucket: String?
    let hasEmbeddedAudio: Bool
}

@MainActor
final class LocalVaultStore: ObservableObject {
    @Published var items: [VaultItem] = [] {
        didSet {
            rebuildRemoteIDSet()
            recomputeFilteredItems()
        }
    }
    @Published var categoryFilter: VaultCategoryFilter {
        didSet {
            UserDefaults.standard.set(categoryFilter.rawValue, forKey: "wp_category_filter")
            recomputeFilteredItems()
        }
    }
    @Published var ratingFilter: ContentRatingFilter {
        didSet {
            UserDefaults.standard.set(ratingFilter.rawValue, forKey: "wp_rating_filter")
            recomputeFilteredItems()
        }
    }
    @Published var specFilter: SpecFilter {
        didSet {
            UserDefaults.standard.set(specFilter.rawValue, forKey: "wp_spec_filter")
            recomputeFilteredItems()
        }
    }
    @Published var colorFilter: ColorBucketKind? {
        didSet {
            UserDefaults.standard.set(colorFilter?.rawValue ?? "", forKey: "wp_color_filter")
            recomputeFilteredItems()
        }
    }
    @Published var sortMode: VaultSortMode {
        didSet {
            UserDefaults.standard.set(sortMode.rawValue, forKey: "wp_sort_mode")
            recomputeFilteredItems()
        }
    }
    @Published var searchText: String = "" {
        didSet { recomputeFilteredItems() }
    }
    private(set) var cachedFilteredItems: [VaultItem] = []
    private(set) var cachedWaterfallColumns: [[VaultItem]] = []
    @Published var columnsCount: Int {
        didSet {
            UserDefaults.standard.set(columnsCount, forKey: "wp_columns_count")
            recomputeWaterfallColumns()
        }
    }
    @Published var toast: ToastBannerState? = nil
    @Published var thumbRevision: Int = 0
    @Published var newlyLandedIDs: Set<String> = []

    @Published var appearanceModeRaw: String {
        didSet { UserDefaults.standard.set(appearanceModeRaw, forKey: "wp_appearance_mode") }
    }
    @Published var statusBarAppearanceModeRaw: String
    @Published var accentHex: String {
        didSet {
            cachedAccentColor = Color(hex: accentHex)
            UserDefaults.standard.set(accentHex, forKey: "wp_accent_hex")
        }
    }
    @Published var clipboardHapticEnabled: Bool {
        didSet { UserDefaults.standard.set(clipboardHapticEnabled, forKey: "wp_clipboard_haptic") }
    }
    @Published var deviceAlias: String {
        didSet {
            UserDefaults.standard.set(deviceAlias, forKey: "wp_device_alias")
            onAliasChanged?(deviceAlias)
        }
    }
    @Published var showCardCaptions: Bool {
        didSet {
            UserDefaults.standard.set(showCardCaptions, forKey: "wp_show_card_captions")
            recomputeWaterfallColumns()
        }
    }
    @Published var cardAspectModeRaw: String {
        didSet {
            UserDefaults.standard.set(cardAspectModeRaw, forKey: "wp_card_aspect_mode")
            recomputeFilteredItems()
        }
    }
    @Published var autoPlayGalleryVideos: Bool {
        didSet { UserDefaults.standard.set(autoPlayGalleryVideos, forKey: "wp_autoplay_gallery_videos") }
    }
    @Published var customDisconnectedLabel: String {
        didSet {
            let clamped = Self.clampDisconnectedBadgeText(customDisconnectedLabel)
            if customDisconnectedLabel != clamped {
                customDisconnectedLabel = clamped
                return
            }
            UserDefaults.standard.set(clamped, forKey: "wp_custom_disconnected_label")
        }
    }

    var onAliasChanged: ((String) -> Void)? = nil
    var onItemsDeleted: ((Set<String>) -> Void)? = nil

    nonisolated static let maxDisconnectedBadgeWeight = 70 // 10 ASCII chars (7 each) or 7 non-ASCII/Chinese chars (10 each)

    nonisolated static func disconnectedBadgeWeight(_ raw: String) -> (weight: Int, maxWeight: Int) {
        let cleaned = raw.replacingOccurrences(of: "\r", with: "")
            .replacingOccurrences(of: "\n", with: "")
            .replacingOccurrences(of: "\t", with: "")
        var total = 0
        for ch in cleaned {
            let w = ch.unicodeScalars.allSatisfy(\.isASCII) ? 7 : 10
            total += w
        }
        return (total, maxDisconnectedBadgeWeight)
    }

    nonisolated static func clampDisconnectedBadgeText(_ raw: String) -> String {
        let cleaned = raw.replacingOccurrences(of: "\r", with: "")
            .replacingOccurrences(of: "\n", with: "")
            .replacingOccurrences(of: "\t", with: "")
        var out = ""
        var used = 0
        for ch in cleaned {
            let w = ch.unicodeScalars.allSatisfy(\.isASCII) ? 7 : 10
            if used + w > maxDisconnectedBadgeWeight { break }
            out.append(ch)
            used += w
        }
        return out
    }

    var effectiveDisconnectedLabel: String {
        let trimmed = Self.clampDisconnectedBadgeText(customDisconnectedLabel)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? "电脑互联" : trimmed
    }

    let vaultDir: URL
    let mediaDir: URL
    let thumbsDir: URL
    let previewsDir: URL
    let audioDir: URL
    let studioDir: URL
    let catalogURL: URL
    let catalogBackupURL: URL

    private var toastDismissTask: Task<Void, Never>? = nil
    private var debouncedSaveTask: Task<Void, Never>? = nil
    private var thumbMigrationTask: Task<Void, Never>? = nil
    private var videoPreviewMigrationTask: Task<Void, Never>? = nil
    private var remoteIDSet: Set<String> = []
    private var remoteIDIndex: [String: VaultItem] = [:]
    private var sha256Index: [String: VaultItem] = [:]
    private var legacyCatalogSignatures: Set<String> = []
    private var cachedAccentColor: Color = Color(hex: "#7C3AED")
    private var cachedTotalStorageBytes: Int64 = 0
    private var cachedHasAnyMusic: Bool = false
    private var cachedColorBucketCounts: [ColorBucketKind: Int] = [:]
    private var isBatchUpdatingFilters: Bool = false
    private var catalogLoadFailed: Bool = false
    private let catalogSaveCoalescer = CatalogSaveCoalescer()

    var appearanceMode: AppearanceMode {
        get { AppearanceMode(rawValue: appearanceModeRaw) ?? .system }
        set { appearanceModeRaw = newValue.rawValue }
    }

    var statusBarAppearanceMode: AppearanceMode {
        get { AppearanceMode(rawValue: statusBarAppearanceModeRaw) ?? .system }
        set { statusBarAppearanceModeRaw = newValue.rawValue }
    }

    var cardAspectMode: CardAspectMode {
        get { CardAspectMode(rawValue: cardAspectModeRaw) ?? .widescreen }
        set { cardAspectModeRaw = newValue.rawValue }
    }

    var accentColor: Color {
        cachedAccentColor
    }

    var totalStorageBytes: Int64 {
        cachedTotalStorageBytes
    }

    var hasAnyMusic: Bool {
        cachedHasAnyMusic
    }

    var activeFilterCount: Int {
        var count = 0
        if ratingFilter != .all { count += 1 }
        if specFilter != .all { count += 1 }
        if colorFilter != nil { count += 1 }
        if !searchText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { count += 1 }
        if sortMode != .newest { count += 1 }
        return count
    }

    func resetAllFilters() {
        isBatchUpdatingFilters = true
        ratingFilter = .all
        specFilter = .all
        colorFilter = nil
        searchText = ""
        sortMode = .newest
        isBatchUpdatingFilters = false
        recomputeFilteredItems()
    }

    init() {
        let ud = UserDefaults.standard
        self.categoryFilter = ud.string(forKey: "wp_category_filter").flatMap(VaultCategoryFilter.init(rawValue:)) ?? .all
        self.ratingFilter = ud.string(forKey: "wp_rating_filter").flatMap(ContentRatingFilter.init(rawValue:)) ?? .all
        self.specFilter = ud.string(forKey: "wp_spec_filter").flatMap(SpecFilter.init(rawValue:)) ?? .all
        self.colorFilter = ud.string(forKey: "wp_color_filter").flatMap { $0.isEmpty ? nil : ColorBucketKind(rawValue: $0) }
        self.sortMode = ud.string(forKey: "wp_sort_mode").flatMap(VaultSortMode.init(rawValue:)) ?? .newest
        let savedCols = ud.integer(forKey: "wp_columns_count")
        self.columnsCount = (2...6).contains(savedCols) ? savedCols : 3

        let initialAppearanceRaw = ud.string(forKey: "wp_appearance_mode") ?? AppearanceMode.system.rawValue
        self.appearanceModeRaw = initialAppearanceRaw
        self.statusBarAppearanceModeRaw = initialAppearanceRaw
        let savedAccent = ud.string(forKey: "wp_accent_hex") ?? "#7C3AED"
        self.accentHex = savedAccent
        self.cachedAccentColor = Color(hex: savedAccent)
        self.clipboardHapticEnabled = ud.object(forKey: "wp_clipboard_haptic") == nil ? true : ud.bool(forKey: "wp_clipboard_haptic")
        self.deviceAlias = ud.string(forKey: "wp_device_alias") ?? "WallPull iPad"
        self.showCardCaptions = ud.object(forKey: "wp_show_card_captions") == nil ? true : ud.bool(forKey: "wp_show_card_captions")
        self.cardAspectModeRaw = ud.string(forKey: "wp_card_aspect_mode") ?? CardAspectMode.widescreen.rawValue
        self.autoPlayGalleryVideos = ud.object(forKey: "wp_autoplay_gallery_videos") == nil ? true : ud.bool(forKey: "wp_autoplay_gallery_videos")
        self.customDisconnectedLabel = Self.clampDisconnectedBadgeText(ud.string(forKey: "wp_custom_disconnected_label") ?? "")

        let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first!
        vaultDir = docs.appendingPathComponent("Vault", isDirectory: true)
        mediaDir = vaultDir.appendingPathComponent("media", isDirectory: true)
        thumbsDir = vaultDir.appendingPathComponent("thumbs", isDirectory: true)
        previewsDir = vaultDir.appendingPathComponent("previews", isDirectory: true)
        audioDir = vaultDir.appendingPathComponent("audio", isDirectory: true)
        studioDir = vaultDir.appendingPathComponent("studio", isDirectory: true)
        catalogURL = vaultDir.appendingPathComponent("catalog.json")
        catalogBackupURL = vaultDir.appendingPathComponent("catalog.bak")
        try? FileManager.default.createDirectory(at: mediaDir, withIntermediateDirectories: true)
        try? FileManager.default.createDirectory(at: thumbsDir, withIntermediateDirectories: true)
        try? FileManager.default.createDirectory(at: previewsDir, withIntermediateDirectories: true)
        try? FileManager.default.createDirectory(at: audioDir, withIntermediateDirectories: true)
        try? FileManager.default.createDirectory(at: studioDir, withIntermediateDirectories: true)
        loadCatalog()
        recomputeFilteredItems()
        migrateRetinaThumbnailsIfNeeded()
        upgradeLegacyAndMissingVideoPreviewsIfNeeded()
        probeMissingVideoAudioStreamsIfNeeded()
    }

    func mediaURL(for item: VaultItem) -> URL {
        mediaDir.appendingPathComponent(item.fileName)
    }

    func mediaURL(for item: VaultItem, variantIndex: Int) -> URL {
        let files = item.allMediaFileNames
        let safeIdx = max(0, min(variantIndex, files.count - 1))
        return mediaDir.appendingPathComponent(files[safeIdx])
    }

    func thumbURL(for item: VaultItem) -> URL? {
        guard let t = item.thumbFileName else { return nil }
        return thumbsDir.appendingPathComponent(t)
    }

    func galleryPreviewVideoURL(for item: VaultItem) -> URL {
        if let pName = item.previewVideoFileName, !pName.isEmpty {
            return previewsDir.appendingPathComponent(pName)
        }
        return mediaURL(for: item)
    }

    func audioURL(for track: VaultAudioTrack) -> URL {
        audioDir.appendingPathComponent(track.fileName)
    }

    func studioItemDir(for itemId: String) -> URL {
        studioDir.appendingPathComponent(itemId, isDirectory: true)
    }

    func loadOfflineStudioBundle(for itemId: String) -> OfflineStudioBundle? {
        let manifestURL = studioItemDir(for: itemId).appendingPathComponent("bundle.json")
        guard let data = try? Data(contentsOf: manifestURL) else { return nil }
        return try? JSONDecoder().decode(OfflineStudioBundle.self, from: data)
    }

    func saveOfflineStudioBundle(_ bundle: OfflineStudioBundle, groupImages: [String: Data], for itemId: String) {
        guard items.contains(where: { $0.id == itemId }) else { return }
        let dir = studioItemDir(for: itemId)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        for (fileName, pngData) in groupImages {
            try? pngData.write(to: dir.appendingPathComponent(fileName), options: [.atomic])
        }
        if let encoded = try? JSONEncoder().encode(bundle) {
            try? encoded.write(to: dir.appendingPathComponent("bundle.json"), options: [.atomic])
        }
        if let idx = items.firstIndex(where: { $0.id == itemId }) {
            var updated = items
            updated[idx].hasOfflineStudioBundle = true
            updated[idx].hasSceneLayers = true
            items = updated
            saveCatalogDebounced()
        }
    }

    func saveOfflineStudioBundleAsync(_ bundle: OfflineStudioBundle, groupImages: [String: Data], for itemId: String) async {
        guard items.contains(where: { $0.id == itemId }) else { return }
        let dir = studioItemDir(for: itemId)
        await Task.detached(priority: .userInitiated) {
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            for (fileName, pngData) in groupImages {
                try? pngData.write(to: dir.appendingPathComponent(fileName), options: [.atomic])
            }
            if let encoded = try? JSONEncoder().encode(bundle) {
                try? encoded.write(to: dir.appendingPathComponent("bundle.json"), options: [.atomic])
            }
        }.value
        if let idx = items.firstIndex(where: { $0.id == itemId }) {
            var updated = items
            updated[idx].hasOfflineStudioBundle = true
            updated[idx].hasSceneLayers = true
            items = updated
            saveCatalogDebounced()
        }
    }

    private func matchesBaseFilters(_ item: VaultItem, normalizedQuery: String, ignoreColor: Bool = false) -> Bool {
        switch categoryFilter {
        case .all: break
        case .image:
            if item.mediaType != .image { return false }
        case .video:
            if item.mediaType != .video { return false }
        case .favorite:
            if !item.isFavorite { return false }
        }

        switch ratingFilter {
        case .all: break
        case .everyone:
            let cr = (item.contentRating ?? "Everyone").lowercased()
            if cr != "everyone" && !cr.isEmpty { return false }
        case .mature:
            let cr = (item.contentRating ?? "Everyone").lowercased()
            if cr != "questionable" && cr != "mature" { return false }
        }

        switch specFilter {
        case .all: break
        case .uhd4k:
            if max(item.width, item.height) < 3840 && item.pixelCount < 3840 * 2160 { return false }
        case .landscape:
            if item.width <= 0 || item.width <= item.height { return false }
        case .portrait:
            if item.height <= 0 || item.height <= item.width { return false }
        case .audio:
            if !item.hasMusic { return false }
        case .layered:
            if !item.supportsLayerStudio { return false }
        }

        if !ignoreColor, let cf = colorFilter, item.colorBucket != cf.rawValue {
            return false
        }

        if !normalizedQuery.isEmpty && !item.title.lowercased().contains(normalizedQuery) && !item.fileName.lowercased().contains(normalizedQuery) {
            return false
        }
        return true
    }

    func colorBucketCounts() -> [ColorBucketKind: Int] {
        cachedColorBucketCounts
    }

    var filteredItems: [VaultItem] {
        cachedFilteredItems
    }

    private func recomputeFilteredItems() {
        guard !isBatchUpdatingFilters else { return }
        let normalizedQuery = searchText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        var counts: [ColorBucketKind: Int] = [:]
        for b in ColorBucketKind.allCases { counts[b] = 0 }
        var base: [VaultItem] = []
        base.reserveCapacity(items.count)
        let activeColorRaw = colorFilter?.rawValue

        for item in items {
            if matchesBaseFilters(item, normalizedQuery: normalizedQuery, ignoreColor: true) {
                if let raw = item.colorBucket, let b = ColorBucketKind(rawValue: raw) {
                    counts[b, default: 0] += 1
                }
                if activeColorRaw == nil || item.colorBucket == activeColorRaw {
                    base.append(item)
                }
            }
        }
        cachedColorBucketCounts = counts

        let ordered: [VaultItem]
        switch sortMode {
        case .newest:
            ordered = base.sorted { $0.addedAt > $1.addedAt }
        case .title:
            ordered = base.sorted { $0.title.localizedCaseInsensitiveCompare($1.title) == .orderedAscending }
        case .size:
            ordered = base.sorted { $0.fileSize > $1.fileSize }
        case .resolution:
            ordered = base.sorted {
                if $0.pixelCount != $1.pixelCount { return $0.pixelCount > $1.pixelCount }
                return $0.fileSize > $1.fileSize
            }
        }

        cachedFilteredItems = ordered
        if cardAspectMode == .adaptive {
            recomputeWaterfallColumns()
        } else {
            cachedWaterfallColumns = []
        }
    }

    private func recomputeWaterfallColumns() {
        let cols = max(2, min(6, columnsCount))
        guard cardAspectMode == .adaptive, !cachedFilteredItems.isEmpty else {
            cachedWaterfallColumns = []
            return
        }
        var result = Array(repeating: [VaultItem](), count: cols)
        var heights = Array(repeating: CGFloat(0), count: cols)
        let captionH: CGFloat = showCardCaptions ? 0.17 : 0.0
        let normalizedGap: CGFloat = 0.06
        for item in cachedFilteredItems {
            let ratio = max(0.56, min(2.40, item.aspectRatio))
            let cardH = (1.0 / ratio) + captionH + normalizedGap
            var bestCol = 0
            var minH = heights[0]
            for c in 1..<cols where heights[c] < minH {
                minH = heights[c]
                bestCol = c
            }
            result[bestCol].append(item)
            heights[bestCol] += cardH
        }
        cachedWaterfallColumns = result
    }

    func showToast(_ message: String, isError: Bool = false) {
        toastDismissTask?.cancel()
        withAnimation(.spring(response: 0.28, dampingFraction: 0.84)) {
            toast = ToastBannerState(message: message, isError: isError)
        }
        toastDismissTask = Task {
            try? await Task.sleep(nanoseconds: 2_800_000_000)
            guard !Task.isCancelled else { return }
            withAnimation(.easeOut(duration: 0.22)) {
                toast = nil
            }
        }
    }

    private func rebuildRemoteIDSet() {
        var ids: Set<String> = []
        var byRemote: [String: VaultItem] = [:]
        var bySha: [String: VaultItem] = [:]
        var legacy: Set<String> = []
        var totalBytes: Int64 = 0
        var anyMusic = false
        ids.reserveCapacity(items.count)
        byRemote.reserveCapacity(items.count)
        for item in items {
            totalBytes += max(0, item.fileSize)
            if !anyMusic && item.hasMusic { anyMusic = true }
            if let rid = item.remoteID, !rid.isEmpty {
                ids.insert(rid)
                if byRemote[rid] == nil { byRemote[rid] = item }
            } else {
                legacy.insert("\(item.title)|\(item.mediaType.rawValue)|\(item.fileSize)")
            }
            if let hash = item.sha256?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(), !hash.isEmpty {
                if bySha[hash] == nil { bySha[hash] = item }
            }
        }
        remoteIDSet = ids
        remoteIDIndex = byRemote
        sha256Index = bySha
        legacyCatalogSignatures = legacy
        cachedTotalStorageBytes = totalBytes
        cachedHasAnyMusic = anyMusic
    }

    func loadCatalog() {
        catalogLoadFailed = false
        let rawData = try? Data(contentsOf: catalogURL)
        let decodedPrimary: [VaultItem]? = rawData.flatMap {
            try? JSONDecoder().decode(LossyVaultItemList.self, from: $0).items
        }
        if let decodedPrimary, (!decodedPrimary.isEmpty || (rawData?.count ?? 0) <= 2) {
            items = decodedPrimary.filter { FileManager.default.fileExists(atPath: mediaURL(for: $0).path) }
            return
        }

        if let rawData, rawData.count > 2 {
            let ts = Int(Date().timeIntervalSince1970)
            let corruptURL = vaultDir.appendingPathComponent("catalog.corrupt.\(ts).json")
            try? rawData.write(to: corruptURL, options: [.atomic])
        }

        if let bakData = try? Data(contentsOf: catalogBackupURL),
           let decodedBak = try? JSONDecoder().decode(LossyVaultItemList.self, from: bakData).items,
           !decodedBak.isEmpty {
            items = decodedBak.filter { FileManager.default.fileExists(atPath: mediaURL(for: $0).path) }
            showToast("目录索引已从备份自动恢复")
            return
        }

        if let rawData, rawData.count > 2 {
            catalogLoadFailed = true
        }
        items = []
    }

    func saveCatalog() {
        if catalogLoadFailed && items.isEmpty {
            return
        }
        if !items.isEmpty {
            catalogLoadFailed = false
        }
        catalogSaveCoalescer.enqueue(snapshot: items, targetURL: catalogURL, backupURL: catalogBackupURL)
    }

    func hasImportedCatalogItem(_ pcItem: PCCatalogItem) -> Bool {
        if remoteIDSet.contains(pcItem.id) {
            return true
        }
        return legacyCatalogSignatures.contains("\(pcItem.title)|\(pcItem.mediaType)|\(pcItem.fileSize)")
    }

    func findDuplicate(sha256: String?, remoteID: String?, isCutoutHint: Bool = false) -> VaultItem? {
        if !isCutoutHint,
           let rid = remoteID,
           let existing = remoteIDIndex[rid],
           FileManager.default.fileExists(atPath: mediaURL(for: existing).path) {
            return existing
        }
        if let hash = sha256?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           !hash.isEmpty,
           let existing = sha256Index[hash],
           FileManager.default.fileExists(atPath: mediaURL(for: existing).path) {
            return existing
        }
        return nil
    }

    func saveCatalogDebounced() {
        debouncedSaveTask?.cancel()
        debouncedSaveTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 900_000_000)
            guard !Task.isCancelled else { return }
            self?.saveCatalog()
        }
    }

    func flushCatalogSaveNow() {
        debouncedSaveTask?.cancel()
        debouncedSaveTask = nil
        saveCatalog()
    }

    func markLandedCompleted(_ id: String) {
        newlyLandedIDs.remove(id)
    }

    @discardableResult
    func insertStreamedItem(_ item: VaultItem) -> Bool {
        if findDuplicate(sha256: item.sha256, remoteID: item.remoteID) != nil {
            cleanupOrphanFiles(for: item)
            return false
        }
        newlyLandedIDs.insert(item.id)
        items.insert(item, at: 0)
        saveCatalogDebounced()
        let iid = item.id
        Task { [weak self] in
            try? await Task.sleep(nanoseconds: 1_500_000_000)
            self?.newlyLandedIDs.remove(iid)
        }
        return true
    }

    private func cleanupOrphanFiles(for item: VaultItem) {
        try? FileManager.default.removeItem(at: mediaURL(for: item))
        for extra in item.additionalFiles ?? [] {
            try? FileManager.default.removeItem(at: mediaDir.appendingPathComponent(extra))
        }
        if let t = thumbURL(for: item) {
            try? FileManager.default.removeItem(at: t)
        }
        if let pv = item.previewVideoFileName {
            try? FileManager.default.removeItem(at: previewsDir.appendingPathComponent(pv))
        }
        for track in item.audioTracks ?? [] {
            try? FileManager.default.removeItem(at: audioURL(for: track))
        }
        try? FileManager.default.removeItem(at: studioItemDir(for: item.id))
    }

    func commitBatch(_ newItems: [VaultItem]) {
        guard !newItems.isEmpty else { return }
        var toPrepend: [VaultItem] = []
        var seenRemote = remoteIDSet
        var seenSha = Set(sha256Index.keys)
        var landed: Set<String> = []
        for item in newItems {
            let dupRemote = item.remoteID.map { seenRemote.contains($0) } ?? false
            let normSha = item.sha256?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let dupSha = normSha.map { !$0.isEmpty && seenSha.contains($0) } ?? false
            if !dupRemote && !dupSha {
                toPrepend.append(item)
                landed.insert(item.id)
                if let rid = item.remoteID, !rid.isEmpty { seenRemote.insert(rid) }
                if let sha = normSha, !sha.isEmpty { seenSha.insert(sha) }
            }
        }
        if !toPrepend.isEmpty {
            newlyLandedIDs.formUnion(landed)
            items = toPrepend + items
            saveCatalog()
            Task { [weak self] in
                try? await Task.sleep(nanoseconds: 1_500_000_000)
                self?.newlyLandedIDs.subtract(landed)
            }
        }
    }

    func updateItemMetadata(id: String, mutate: (inout VaultItem) -> Void) {
        guard let idx = items.firstIndex(where: { $0.id == id }) else { return }
        mutate(&items[idx])
        saveCatalogDebounced()
    }

    nonisolated static func friendlyImportTitle(
        rawSuggestedName: String,
        mediaType: VaultMediaType,
        sourceDevice: String,
        batchIndex: Int? = nil,
        batchTotal: Int = 1,
        now: Date = Date()
    ) -> String {
        let stem = URL(fileURLWithPath: rawSuggestedName)
            .deletingPathExtension()
            .lastPathComponent
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let lower = stem.lowercased()
        let isOpaqueName: Bool = {
            if stem.isEmpty { return true }
            if stem.allSatisfy(\.isNumber) { return true }
            let opaquePrefixes = [
                "img_", "img-", "dsc", "pxl_", "mvimg_", "dji_",
                "fullsizerender", "renderedimage", "rpreplay", "trim.",
                "wp_pick_", "mmexport", "wx_camera_", "cimg", "photo_",
            ]
            if opaquePrefixes.contains(where: { lower.hasPrefix($0) }) { return true }
            if stem.range(of: #"^[0-9a-fA-F-]{16,}$"#, options: .regularExpression) != nil {
                return true
            }
            return false
        }()
        if !isOpaqueName {
            return stem
        }
        let comps = Calendar.current.dateComponents([.month, .day, .hour, .minute], from: now)
        let stamp = String(
            format: "%02d-%02d %02d:%02d",
            comps.month ?? 1,
            comps.day ?? 1,
            comps.hour ?? 0,
            comps.minute ?? 0
        )
        let prefix: String
        if sourceDevice == "系统相册" {
            prefix = (mediaType == .video) ? "相册视频" : "相册壁纸"
        } else {
            prefix = (mediaType == .video) ? "导入视频" : "导入壁纸"
        }
        if batchTotal > 1 {
            return String(format: "%@ · %@ %02d", prefix, stamp, (batchIndex ?? 0) + 1)
        }
        return "\(prefix) · \(stamp)"
    }

    func probeMissingVideoAudioStreamsIfNeeded() {
        let pending = items.compactMap { item -> (String, URL)? in
            guard item.mediaType == .video, item.hasEmbeddedAudio == nil else { return nil }
            let url = mediaURL(for: item)
            guard FileManager.default.fileExists(atPath: url.path) else { return nil }
            return (item.id, url)
        }
        guard !pending.isEmpty else { return }
        Task.detached(priority: .utility) { [weak self] in
            var probed: [String: Bool] = [:]
            probed.reserveCapacity(pending.count)
            for (id, url) in pending {
                let asset = AVURLAsset(url: url)
                let hasAudio = !asset.tracks(withMediaType: .audio).isEmpty
                probed[id] = hasAudio
            }
            await MainActor.run { [weak self] in
                guard let self else { return }
                var updated = self.items
                var changed = false
                for idx in updated.indices {
                    if let flag = probed[updated[idx].id], updated[idx].hasEmbeddedAudio != flag {
                        updated[idx].hasEmbeddedAudio = flag
                        changed = true
                    }
                }
                if changed {
                    self.items = updated
                    self.saveCatalogDebounced()
                }
            }
        }
    }

    func importFile(
        from tempURL: URL,
        suggestedFileName: String,
        titleOverride: String? = nil,
        sourceDevice: String,
        isCutoutHint: Bool = false,
        sha256: String? = nil,
        remoteID: String? = nil,
        hasSceneLayers: Bool = false,
        contentRating: String? = nil,
        previewVideoFileName: String? = nil,
        additionalFiles: [String]? = nil,
        audioTracks: [VaultAudioTrack]? = nil,
        batchIndex: Int? = nil,
        batchTotal: Int = 1
    ) async -> VaultItem? {
        if let existing = findDuplicate(sha256: sha256, remoteID: remoteID, isCutoutHint: isCutoutHint) {
            if hasSceneLayers && existing.hasSceneLayers != true {
                updateItemMetadata(id: existing.id) {
                    $0.hasSceneLayers = true
                }
            }
            return existing
        }

        let id = UUID().uuidString
        let ext = URL(fileURLWithPath: suggestedFileName).pathExtension.lowercased()
        let safeExt = ext.isEmpty ? (tempURL.pathExtension.isEmpty ? "png" : tempURL.pathExtension.lowercased()) : ext
        let storedFileName = "\(id).\(safeExt)"
        let mDir = mediaDir
        let tDir = thumbsDir

        let analyzed = await Task.detached(priority: .userInitiated) {
            Self.analyzeAndWriteMedia(
                from: tempURL,
                id: id,
                storedFileName: storedFileName,
                safeExt: safeExt,
                mediaDir: mDir,
                thumbsDir: tDir,
                isCutoutHint: isCutoutHint
            )
        }.value

        guard let analyzed else { return nil }

        let cleanTitle = (titleOverride?.trimmingCharacters(in: .whitespacesAndNewlines)).flatMap { $0.isEmpty ? nil : $0 }
            ?? Self.friendlyImportTitle(
                rawSuggestedName: suggestedFileName,
                mediaType: analyzed.mediaType,
                sourceDevice: sourceDevice,
                batchIndex: batchIndex,
                batchTotal: batchTotal
            )
        let item = VaultItem(
            id: id,
            title: cleanTitle,
            mediaType: analyzed.mediaType,
            fileName: storedFileName,
            thumbFileName: analyzed.thumbFileName,
            previewVideoFileName: previewVideoFileName,
            width: analyzed.width,
            height: analyzed.height,
            durationSeconds: analyzed.durationSeconds,
            fileSize: analyzed.fileSize,
            isTransparentCutout: analyzed.isTransparentCutout,
            colorBucket: analyzed.colorBucket,
            contentRating: contentRating,
            isFavorite: false,
            addedAt: Date(),
            sourceDevice: sourceDevice,
            sha256: sha256?.lowercased(),
            remoteID: remoteID,
            audioTracks: audioTracks,
            additionalFiles: additionalFiles,
            hasSceneLayers: hasSceneLayers,
            hasOfflineStudioBundle: false,
            hasEmbeddedAudio: analyzed.mediaType == .video ? analyzed.hasEmbeddedAudio : nil,
            visualFingerprint: nil
        )
        insertStreamedItem(item)

        if item.mediaType == .video && previewVideoFileName == nil {
            let pDir = previewsDir
            let mURL = mDir.appendingPathComponent(storedFileName)
            Task.detached(priority: .utility) { [weak self] in
                if let clipName = await Self.generateLightweightVideoPreview(srcURL: mURL, id: id, previewsDir: pDir) {
                    await MainActor.run { [weak self] in
                        self?.updateItemMetadata(id: id) { $0.previewVideoFileName = clipName }
                    }
                }
            }
        }
        return item
    }

    nonisolated static func analyzeAndWriteMedia(
        from tempURL: URL,
        id: String,
        storedFileName: String,
        safeExt: String,
        mediaDir: URL,
        thumbsDir: URL,
        isCutoutHint: Bool
    ) -> AnalyzedMediaPayload? {
        let destURL = mediaDir.appendingPathComponent(storedFileName)
        do {
            if FileManager.default.fileExists(atPath: destURL.path) {
                try? FileManager.default.removeItem(at: destURL)
            }
            try FileManager.default.copyItem(at: tempURL, to: destURL)
        } catch {
            return nil
        }

        let size = (try? FileManager.default.attributesOfItem(atPath: destURL.path)[.size] as? NSNumber)?.int64Value ?? 0
        let isVideo = ["mp4", "mov", "m4v", "webm"].contains(safeExt)

        if isVideo {
            let asset = AVURLAsset(url: destURL)
            let durationSec = CMTimeGetSeconds(asset.duration)
            let hasEmbeddedAudio = !asset.tracks(withMediaType: .audio).isEmpty
            var w = 0
            var h = 0
            if let track = asset.tracks(withMediaType: .video).first {
                let transformed = track.naturalSize.applying(track.preferredTransform)
                w = Int(abs(transformed.width).rounded())
                h = Int(abs(transformed.height).rounded())
            }
            var thumbName: String? = nil
            var bucket: String? = nil
            let gen = AVAssetImageGenerator(asset: asset)
            gen.appliesPreferredTrackTransform = true
            gen.requestedTimeToleranceBefore = CMTime(seconds: 0.5, preferredTimescale: 600)
            gen.requestedTimeToleranceAfter = CMTime(seconds: 0.5, preferredTimescale: 600)
            gen.maximumSize = CGSize(width: 1600, height: 1600)
            let thumbTime = CMTime(seconds: min(0.5, max(0, durationSec * 0.25)), preferredTimescale: 600)
            var cgImage = try? gen.copyCGImage(at: thumbTime, actualTime: nil)
            if cgImage == nil {
                gen.requestedTimeToleranceBefore = .zero
                gen.requestedTimeToleranceAfter = .zero
                cgImage = try? gen.copyCGImage(at: .zero, actualTime: nil)
            }
            if let cg = cgImage {
                bucket = classifyColorBucket(cgImage: cg)
                let ui = UIImage(cgImage: cg)
                if let jpg = ui.jpegData(compressionQuality: 0.95) {
                    let name = "\(id).jpg"
                    try? jpg.write(to: thumbsDir.appendingPathComponent(name), options: [.atomic])
                    thumbName = name
                }
            }
            return AnalyzedMediaPayload(
                mediaType: .video,
                width: w,
                height: h,
                durationSeconds: durationSec.isFinite ? durationSec : nil,
                fileSize: size,
                isTransparentCutout: false,
                thumbFileName: thumbName,
                colorBucket: bucket,
                hasEmbeddedAudio: hasEmbeddedAudio
            )
        } else {
            var w = 0
            var h = 0
            var hasAlpha = isCutoutHint
            var bucket: String? = nil
            var thumbName: String? = nil
            if let src = CGImageSourceCreateWithURL(destURL as CFURL, nil) {
                if let props = CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [CFString: Any] {
                    w = props[kCGImagePropertyPixelWidth] as? Int ?? 0
                    h = props[kCGImagePropertyPixelHeight] as? Int ?? 0
                }
                let opts: [CFString: Any] = [
                    kCGImageSourceThumbnailMaxPixelSize: 2048,
                    kCGImageSourceCreateThumbnailFromImageAlways: true,
                    kCGImageSourceCreateThumbnailWithTransform: true,
                ]
                if let thumbCG = CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary) {
                    bucket = classifyColorBucket(cgImage: thumbCG)
                    if !hasAlpha {
                        hasAlpha = detectMeaningfulAlpha(cgImage: thumbCG)
                    }
                    if hasAlpha {
                        if let png = UIImage(cgImage: thumbCG).pngData() {
                            let name = "\(id).png"
                            try? png.write(to: thumbsDir.appendingPathComponent(name), options: [.atomic])
                            thumbName = name
                        }
                    } else if let jpg = UIImage(cgImage: thumbCG).jpegData(compressionQuality: 0.95) {
                        let name = "\(id).jpg"
                        try? jpg.write(to: thumbsDir.appendingPathComponent(name), options: [.atomic])
                        thumbName = name
                    }
                }
            }
            return AnalyzedMediaPayload(
                mediaType: .image,
                width: w,
                height: h,
                durationSeconds: nil,
                fileSize: size,
                isTransparentCutout: hasAlpha,
                thumbFileName: thumbName,
                colorBucket: bucket,
                hasEmbeddedAudio: false
            )
        }
    }

    nonisolated static func generateLightweightVideoPreview(srcURL: URL, id: String, previewsDir: URL) async -> String? {
        guard FileManager.default.fileExists(atPath: srcURL.path) else { return nil }
        let outName = "\(id)_prev_hd.mp4"
        let dstURL = previewsDir.appendingPathComponent(outName)
        if FileManager.default.fileExists(atPath: dstURL.path),
           let sz = (try? FileManager.default.attributesOfItem(atPath: dstURL.path)[.size] as? NSNumber)?.int64Value,
           sz > 2048 {
            return outName
        }

        let asset = AVURLAsset(url: srcURL)
        // Build a clean video-only composition to prevent unusual audio tracks from failing AVAssetExportSession
        let exportSourceAsset: AVAsset
        if let srcTrack = asset.tracks(withMediaType: .video).first {
            let comp = AVMutableComposition()
            if let compTrack = comp.addMutableTrack(withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid) {
                compTrack.preferredTransform = srcTrack.preferredTransform
                let trackDur = CMTimeGetSeconds(srcTrack.timeRange.duration)
                let assetDur = CMTimeGetSeconds(asset.duration)
                let rawDur = (trackDur.isFinite && trackDur > 0) ? trackDur : assetDur
                let clippedDur = rawDur.isFinite && rawDur > 0 ? min(rawDur, 12.0) : 12.0
                let range = CMTimeRange(start: .zero, duration: CMTime(seconds: clippedDur, preferredTimescale: 600))
                if (try? compTrack.insertTimeRange(range, of: srcTrack, at: .zero)) != nil {
                    exportSourceAsset = comp
                } else {
                    exportSourceAsset = asset
                }
            } else {
                exportSourceAsset = asset
            }
        } else {
            exportSourceAsset = asset
        }

        let presets = [AVAssetExportPreset1280x720, AVAssetExportPreset960x540]
        for preset in presets {
            guard let session = AVAssetExportSession(asset: exportSourceAsset, presetName: preset) else {
                continue
            }
            let tmpURL = previewsDir.appendingPathComponent("\(id)_\(UUID().uuidString).tmp.mp4")
            try? FileManager.default.removeItem(at: tmpURL)
            session.outputURL = tmpURL
            session.outputFileType = .mp4
            session.shouldOptimizeForNetworkUse = true
            if exportSourceAsset === asset {
                let durSec = CMTimeGetSeconds(asset.duration)
                if durSec.isFinite && durSec > 14 {
                    session.timeRange = CMTimeRange(start: .zero, duration: CMTime(seconds: 12, preferredTimescale: 600))
                }
            }

            await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
                session.exportAsynchronously {
                    cont.resume()
                }
            }
            if session.status == .completed, FileManager.default.fileExists(atPath: tmpURL.path) {
                try? FileManager.default.removeItem(at: dstURL)
                do {
                    try FileManager.default.moveItem(at: tmpURL, to: dstURL)
                    return outName
                } catch {
                    try? FileManager.default.removeItem(at: tmpURL)
                }
            } else {
                try? FileManager.default.removeItem(at: tmpURL)
            }
        }
        return nil
    }

    private func migrateRetinaThumbnailsIfNeeded(announceCompletion: Bool = false) {
        let schemaVer = UserDefaults.standard.integer(forKey: "wp_thumb_schema")
        guard schemaVer < 3 else { return }
        if items.isEmpty {
            UserDefaults.standard.set(3, forKey: "wp_thumb_schema")
            if announceCompletion {
                showToast("当前离线库暂无需要重建缩略图的壁纸")
            }
            return
        }
        let snapshot = items
        let mDir = mediaDir
        let tDir = thumbsDir
        thumbMigrationTask?.cancel()
        thumbMigrationTask = Task.detached(priority: .utility) { [weak self] in
            var updatedMap: [String: (String?, String?)] = [:]
            for item in snapshot {
                let srcURL = mDir.appendingPathComponent(item.fileName)
                guard FileManager.default.fileExists(atPath: srcURL.path) else { continue }
                var thumbOut: String? = nil
                var bucketOut: String? = nil

                if item.mediaType == .video {
                    let asset = AVURLAsset(url: srcURL)
                    let gen = AVAssetImageGenerator(asset: asset)
                    gen.appliesPreferredTrackTransform = true
                    gen.requestedTimeToleranceBefore = .zero
                    gen.requestedTimeToleranceAfter = .zero
                    gen.maximumSize = CGSize(width: 2048, height: 2048)
                    let sec = min(0.5, max(0, (item.durationSeconds ?? 1.0) * 0.25))
                    if let cg = try? gen.copyCGImage(at: CMTime(seconds: sec, preferredTimescale: 600), actualTime: nil),
                       let jpg = UIImage(cgImage: cg).jpegData(compressionQuality: 0.95) {
                        let name = "\(item.id).jpg"
                        try? jpg.write(to: tDir.appendingPathComponent(name), options: [.atomic])
                        thumbOut = name
                        bucketOut = item.colorBucket ?? Self.classifyColorBucket(cgImage: cg)
                    }
                } else if let src = CGImageSourceCreateWithURL(srcURL as CFURL, nil) {
                    let opts: [CFString: Any] = [
                        kCGImageSourceThumbnailMaxPixelSize: 2048,
                        kCGImageSourceCreateThumbnailFromImageAlways: true,
                        kCGImageSourceCreateThumbnailWithTransform: true,
                    ]
                    if let cg = CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary) {
                        if item.isTransparentCutout, let png = UIImage(cgImage: cg).pngData() {
                            let name = "\(item.id).png"
                            try? png.write(to: tDir.appendingPathComponent(name), options: [.atomic])
                            thumbOut = name
                            bucketOut = item.colorBucket ?? Self.classifyColorBucket(cgImage: cg)
                        } else if let jpg = UIImage(cgImage: cg).jpegData(compressionQuality: 0.95) {
                            let name = "\(item.id).jpg"
                            try? jpg.write(to: tDir.appendingPathComponent(name), options: [.atomic])
                            thumbOut = name
                            bucketOut = item.colorBucket ?? Self.classifyColorBucket(cgImage: cg)
                        }
                    }
                }
                if thumbOut != nil || bucketOut != nil {
                    updatedMap[item.id] = (thumbOut, bucketOut)
                }
            }
            let finalUpdatedMap = updatedMap
            await MainActor.run { [weak self] in
                guard let self, !Task.isCancelled else { return }
                RetinaThumbnailCache.shared.removeAll()
                var updated = self.items
                var changed = false
                for idx in updated.indices {
                    let iid = updated[idx].id
                    if let upd = finalUpdatedMap[iid] {
                        if let t = upd.0 { updated[idx].thumbFileName = t; changed = true }
                        if let b = upd.1 { updated[idx].colorBucket = b; changed = true }
                    }
                }
                if changed {
                    self.items = updated
                }
                self.saveCatalog()
                self.thumbRevision += 1
                UserDefaults.standard.set(3, forKey: "wp_thumb_schema")
                if announceCompletion {
                    UINotificationFeedbackGenerator().notificationOccurred(.success)
                    self.showToast("已完成 \(finalUpdatedMap.count) 项高清缩略图重建")
                }
            }
        }
    }

    private func upgradeLegacyAndMissingVideoPreviewsIfNeeded() {
        let pDir = previewsDir
        let mDir = mediaDir
        if UserDefaults.standard.integer(forKey: "wp_preview_video_schema") < 4 {
            let existingFiles = (try? FileManager.default.contentsOfDirectory(at: pDir, includingPropertiesForKeys: nil)) ?? []
            for f in existingFiles where !f.lastPathComponent.hasSuffix("_prev_hd.mp4") {
                try? FileManager.default.removeItem(at: f)
            }
            var updated = items
            var mutated = false
            for idx in updated.indices where updated[idx].mediaType == .video {
                if let pv = updated[idx].previewVideoFileName, !pv.hasSuffix("_prev_hd.mp4") {
                    updated[idx].previewVideoFileName = nil
                    mutated = true
                }
            }
            if mutated {
                items = updated
                saveCatalog()
            }
            UserDefaults.standard.set(4, forKey: "wp_preview_video_schema")
        }

        let snapshot = items.filter { item in
            guard item.mediaType == .video else { return false }
            if let pv = item.previewVideoFileName,
               pv.hasSuffix("_prev_hd.mp4"),
               FileManager.default.fileExists(atPath: pDir.appendingPathComponent(pv).path) {
                return false
            }
            return FileManager.default.fileExists(atPath: mDir.appendingPathComponent(item.fileName).path)
        }
        guard !snapshot.isEmpty else { return }

        videoPreviewMigrationTask?.cancel()
        videoPreviewMigrationTask = Task.detached(priority: .utility) { [weak self] in
            for item in snapshot {
                if Task.isCancelled { return }
                let srcURL = mDir.appendingPathComponent(item.fileName)
                if let clipName = await Self.generateLightweightVideoPreview(srcURL: srcURL, id: item.id, previewsDir: pDir) {
                    let itemId = item.id
                    await MainActor.run { [weak self] in
                        guard let self, !Task.isCancelled else { return }
                        if let idx = self.items.firstIndex(where: { $0.id == itemId }) {
                            self.items[idx].previewVideoFileName = clipName
                            self.saveCatalogDebounced()
                        }
                    }
                }
            }
        }
    }

    func toggleFavorite(_ item: VaultItem) {
        guard let idx = items.firstIndex(where: { $0.id == item.id }) else { return }
        items[idx].isFavorite.toggle()
        saveCatalogDebounced()
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
    }

    func setFavorite(ids: Set<String>, favorite: Bool) {
        var updated = items
        var changed = false
        for idx in updated.indices where ids.contains(updated[idx].id) {
            if updated[idx].isFavorite != favorite {
                updated[idx].isFavorite = favorite
                changed = true
            }
        }
        if changed {
            items = updated
            saveCatalog()
            UINotificationFeedbackGenerator().notificationOccurred(.success)
            showToast(favorite ? "已批量设为喜欢" : "已取消所选喜欢标记")
        }
    }

    func deleteItems(ids: Set<String>) {
        let toDelete = items.filter { ids.contains($0.id) }
        var urlsToRemove: [URL] = []
        urlsToRemove.reserveCapacity(toDelete.count * 3)
        for item in toDelete {
            urlsToRemove.append(mediaURL(for: item))
            for extra in item.additionalFiles ?? [] {
                urlsToRemove.append(mediaDir.appendingPathComponent(extra))
            }
            if let t = thumbURL(for: item) {
                urlsToRemove.append(t)
            }
            if let pv = item.previewVideoFileName {
                urlsToRemove.append(previewsDir.appendingPathComponent(pv))
            }
            for track in item.audioTracks ?? [] {
                urlsToRemove.append(audioURL(for: track))
            }
            urlsToRemove.append(studioItemDir(for: item.id))
        }
        items.removeAll { ids.contains($0.id) }
        saveCatalog()
        onItemsDeleted?(ids)
        UINotificationFeedbackGenerator().notificationOccurred(.success)
        if !urlsToRemove.isEmpty {
            let targets = urlsToRemove
            Task.detached(priority: .utility) {
                let fm = FileManager.default
                for url in targets {
                    try? fm.removeItem(at: url)
                }
            }
        }
    }

    func copyLosslessToClipboard(item: VaultItem, variantIndex: Int = 0) {
        let url = mediaURL(for: item, variantIndex: variantIndex)
        guard FileManager.default.fileExists(atPath: url.path) else {
            showToast("源文件已丢失", isError: true)
            return
        }
        guard item.mediaType == .image else {
            showToast("视频暂不支持直接复制到剪贴板，请点「存入相册」保存原视频", isError: false)
            return
        }
        do {
            let raw = try Data(contentsOf: url, options: [.mappedIfSafe])
            let ext = url.pathExtension.lowercased()
            let uti: String = (ext == "png") ? UTType.png.identifier : UTType.jpeg.identifier
            if ext == "png" || ext == "jpg" || ext == "jpeg" {
                UIPasteboard.general.setItems([[uti: raw]])
            } else if let img = UIImage(data: raw), let png = img.pngData() {
                UIPasteboard.general.setItems([[UTType.png.identifier: png]])
            } else {
                UIPasteboard.general.setItems([[UTType.data.identifier: raw]])
            }
            UINotificationFeedbackGenerator().notificationOccurred(.success)
            showToast("已无损复制原图，切去微信直接粘贴发送")
        } catch {
            showToast("读取原图失败：\(error.localizedDescription)", isError: true)
        }
    }

    func saveMediaURLToPhotos(_ fileURL: URL, isVideo: Bool) async {
        let authorized = await requestPhotoAddPermission()
        guard authorized else {
            showToast("请在系统设置中允许 WallPull 访问「照片」", isError: true)
            return
        }
        guard FileManager.default.fileExists(atPath: fileURL.path) else {
            showToast("源文件不存在", isError: true)
            return
        }
        do {
            try await PHPhotoLibrary.shared().performChanges {
                let req = PHAssetCreationRequest.forAsset()
                req.addResource(with: isVideo ? .video : .photo, fileURL: fileURL, options: nil)
            }
            UINotificationFeedbackGenerator().notificationOccurred(.success)
            showToast("已无损存入系统相册")
        } catch {
            showToast("存入相册失败：\(error.localizedDescription)", isError: true)
        }
    }

    func copyUIImageLosslessToClipboard(
        _ image: UIImage,
        toastMessage: String = "已无损复制透明立绘到剪贴板，切去微信直接粘贴"
    ) {
        Task { [weak self] in
            let png = await Task.detached(priority: .userInitiated) {
                image.pngData()
            }.value
            guard let self else { return }
            guard let png else {
                self.showToast("编码透明 PNG 失败", isError: true)
                return
            }
            UIPasteboard.general.setItems([[UTType.png.identifier: png]])
            UINotificationFeedbackGenerator().notificationOccurred(.success)
            self.showToast(toastMessage)
        }
    }

    func copyIncomingBytesToClipboard(_ data: Data, fileName: String, senderAlias: String) {
        let ext = URL(fileURLWithPath: fileName).pathExtension.lowercased()
        let uti = (ext == "png") ? UTType.png.identifier : UTType.jpeg.identifier
        if ext == "png" || ext == "jpg" || ext == "jpeg" {
            UIPasteboard.general.setItems([[uti: data]])
        } else if let img = UIImage(data: data), let png = img.pngData() {
            UIPasteboard.general.setItems([[UTType.png.identifier: png]])
        } else {
            UIPasteboard.general.setItems([[UTType.data.identifier: data]])
        }
        if clipboardHapticEnabled {
            UINotificationFeedbackGenerator().notificationOccurred(.success)
        }
        showToast("已收到「\(senderAlias)」推送的图片至剪贴板 · 切去微信直接粘贴")
    }

    func importCutoutImage(
        _ image: UIImage,
        title: String,
        isTransparent: Bool,
        contentRating: String? = nil,
        sourceDevice: String = "透视拆解台",
        toastMessage: String = "已将拆图成品收入离线壁纸库"
    ) async -> VaultItem? {
        let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("wp_studio_\(UUID().uuidString).png")
        let wrote = await Task.detached(priority: .userInitiated) { () -> Bool in
            guard let png = image.pngData() else { return false }
            return (try? png.write(to: tmp, options: [.atomic])) != nil
        }.value
        guard wrote else { return nil }
        defer { try? FileManager.default.removeItem(at: tmp) }
        let created = await importFile(
            from: tmp,
            suggestedFileName: "\(title).png",
            titleOverride: title,
            sourceDevice: sourceDevice,
            isCutoutHint: isTransparent,
            contentRating: contentRating
        )
        if created != nil {
            UINotificationFeedbackGenerator().notificationOccurred(.success)
            showToast(toastMessage)
        }
        return created
    }

    func saveToPhotos(items targets: [VaultItem]) async {
        guard !targets.isEmpty else { return }
        let authorized = await requestPhotoAddPermission()
        guard authorized else {
            showToast("请在系统设置中允许 WallPull 访问「照片」", isError: true)
            return
        }
        var saved = 0
        var lastError: String? = nil
        for item in targets {
            let totalVariants = max(1, item.allMediaFileNames.count)
            for vIdx in 0..<totalVariants {
                let fileURL = mediaURL(for: item, variantIndex: vIdx)
                guard FileManager.default.fileExists(atPath: fileURL.path) else { continue }
                do {
                    try await PHPhotoLibrary.shared().performChanges {
                        let req = PHAssetCreationRequest.forAsset()
                        let resType: PHAssetResourceType = (item.mediaType == .video) ? .video : .photo
                        req.addResource(with: resType, fileURL: fileURL, options: nil)
                    }
                    saved += 1
                } catch {
                    lastError = error.localizedDescription
                }
            }
        }
        if saved > 0 {
            UINotificationFeedbackGenerator().notificationOccurred(.success)
            showToast(saved == 1 ? "已无损存入系统相册" : "已无损存入 \(saved) 份原文件到系统相册")
        } else {
            showToast("存入相册失败：\(lastError ?? "未知错误")", isError: true)
        }
    }

    func saveUIImageToPhotos(_ image: UIImage) async {
        let authorized = await requestPhotoAddPermission()
        guard authorized else {
            showToast("请在系统设置中允许 WallPull 访问「照片」", isError: true)
            return
        }
        let png = await Task.detached(priority: .userInitiated) {
            image.pngData()
        }.value
        guard let png else {
            showToast("导出图片编码失败", isError: true)
            return
        }
        do {
            try await PHPhotoLibrary.shared().performChanges {
                let req = PHAssetCreationRequest.forAsset()
                req.addResource(with: .photo, data: png, options: nil)
            }
            UINotificationFeedbackGenerator().notificationOccurred(.success)
            showToast("已无损存入系统相册")
        } catch {
            showToast("存入相册失败：\(error.localizedDescription)", isError: true)
        }
    }

    func clearThumbCache() {
        thumbMigrationTask?.cancel()
        videoPreviewMigrationTask?.cancel()
        RetinaThumbnailCache.shared.removeAll()
        PCThumbnailCache.shared.clearAll()
        var updated = items
        var changed = false
        for idx in updated.indices where updated[idx].mediaType == .video {
            if updated[idx].previewVideoFileName != nil {
                updated[idx].previewVideoFileName = nil
                changed = true
            }
        }
        if changed {
            items = updated
        }
        saveCatalog()
        UserDefaults.standard.set(0, forKey: "wp_thumb_schema")
        UserDefaults.standard.set(0, forKey: "wp_preview_video_schema")
        showToast("正在后台重新生成高清 Retina 缩略图与视频轻量预览流…")
        let pDir = previewsDir
        Task.detached(priority: .utility) { [weak self] in
            let prevFiles = (try? FileManager.default.contentsOfDirectory(at: pDir, includingPropertiesForKeys: nil)) ?? []
            for f in prevFiles {
                try? FileManager.default.removeItem(at: f)
            }
            await MainActor.run { [weak self] in
                self?.migrateRetinaThumbnailsIfNeeded(announceCompletion: true)
                self?.upgradeLegacyAndMissingVideoPreviewsIfNeeded()
            }
        }
    }

    // MARK: - Duplicate Scanner (1:1 port of src/duplicates.rs)
    func scanDuplicates() async -> DuplicateScanReport {
        let snapshot = items
        let mDir = mediaDir
        let tDir = thumbsDir

        let (computedFPs, report) = await Task.detached(priority: .userInitiated) {
            Self.performDuplicateScan(snapshot: snapshot, mediaDir: mDir, thumbsDir: tDir)
        }.value

        if !computedFPs.isEmpty {
            var updated = items
            var changed = false
            for idx in updated.indices {
                if let fp = computedFPs[updated[idx].id] {
                    updated[idx].visualFingerprint = fp
                    changed = true
                }
            }
            if changed {
                items = updated
                saveCatalogDebounced()
            }
        }
        return report
    }

    nonisolated static func streamedFullSHA256(_ url: URL) -> String? {
        guard let fh = try? FileHandle(forReadingFrom: url) else { return nil }
        defer { try? fh.close() }
        var hasher = SHA256()
        while true {
            let chunk = fh.readData(ofLength: 65536)
            if chunk.isEmpty { break }
            hasher.update(data: chunk)
        }
        return hasher.finalize().map { String(format: "%02x", $0) }.joined()
    }

    nonisolated private static func performDuplicateScan(
        snapshot: [VaultItem],
        mediaDir mDir: URL,
        thumbsDir tDir: URL
    ) -> ([String: CachedVisualFingerprint], DuplicateScanReport) {
        var newFPs: [String: CachedVisualFingerprint] = [:]
        var entries: [(item: VaultItem, fp: CachedVisualFingerprint)] = []
        for item in snapshot {
            if let existing = item.visualFingerprint {
                entries.append((item, existing))
                continue
            }
            let thumbPath = item.thumbFileName.map { tDir.appendingPathComponent($0) }
            let mediaPath = mDir.appendingPathComponent(item.fileName)
            let probeImgURL: URL?
            if let tp = thumbPath, FileManager.default.fileExists(atPath: tp.path) {
                probeImgURL = tp
            } else if item.mediaType == .image, FileManager.default.fileExists(atPath: mediaPath.path) {
                probeImgURL = mediaPath
            } else {
                probeImgURL = nil
            }
            guard let imgURL = probeImgURL,
                  let fp = computeVisualFingerprint(imageURL: imgURL, sourceURL: mediaPath) else {
                continue
            }
            newFPs[item.id] = fp
            entries.append((item, fp))
        }

        let n = entries.count
        guard n >= 2 else {
            return (newFPs, DuplicateScanReport(groups: [], scannedCount: n, totalRedundantCount: 0, totalReclaimableBytes: 0))
        }

        let rankedIndices = entries.indices.sorted { ia, ib in
            let a = entries[ia].item
            let b = entries[ib].item
            if a.pixelCount != b.pixelCount { return a.pixelCount > b.pixelCount }
            if a.hasMusic != b.hasMusic { return a.hasMusic }
            if a.fileSize != b.fileSize { return a.fileSize > b.fileSize }
            return a.addedAt < b.addedAt
        }

        var shaCache: [String: String] = [:]
        func fullSHA(for item: VaultItem) -> String? {
            if let cached = shaCache[item.id] { return cached }
            if let stored = item.sha256, !stored.isEmpty {
                shaCache[item.id] = stored.lowercased()
                return stored.lowercased()
            }
            if let digest = streamedFullSHA256(mDir.appendingPathComponent(item.fileName)) {
                shaCache[item.id] = digest
                return digest
            }
            return nil
        }

        var assigned = [Bool](repeating: false, count: n)
        var groups: [DuplicateGroup] = []
        var totalRedundant = 0
        var totalReclaimable: Int64 = 0

        for anchorIdx in rankedIndices where !assigned[anchorIdx] {
            let anchor = entries[anchorIdx]
            var matchedIndices: [(idx: Int, exact: Bool, sim: Int, reason: String)] = []

            for candIdx in rankedIndices where candIdx != anchorIdx && !assigned[candIdx] {
                let cand = entries[candIdx]
                guard anchor.item.mediaType == cand.item.mediaType else { continue }

                if anchor.item.fileSize > 0 && anchor.item.fileSize == cand.item.fileSize,
                   let da = anchor.fp.prefixDigest, let db = cand.fp.prefixDigest, !da.isEmpty, da == db,
                   let s1 = fullSHA(for: anchor.item), let s2 = fullSHA(for: cand.item), s1 == s2 {
                    let exactSpecs = anchor.item.width == cand.item.width && anchor.item.height == cand.item.height
                    matchedIndices.append((candIdx, exactSpecs, 100, "100% 完全一致（重复文件）"))
                    continue
                }

                guard anchor.fp.lumaRange >= 14 && cand.fp.lumaRange >= 14 else { continue }
                let dDist = (anchor.fp.dHash ^ cand.fp.dHash).nonzeroBitCount
                if dDist > 8 { continue }
                let aDist = (anchor.fp.aHash ^ cand.fp.aHash).nonzeroBitCount
                if aDist > 10 { continue }
                let dr = anchor.fp.meanR - cand.fp.meanR
                let dg = anchor.fp.meanG - cand.fp.meanG
                let db = anchor.fp.meanB - cand.fp.meanB
                let rgbDist = sqrt(dr * dr + dg * dg + db * db)
                guard rgbDist < 42.0 else { continue }

                let rawSim = Int((1.0 - (Double(dDist) * 0.65 + Double(aDist) * 0.35) / 64.0) * 100.0)
                let sim = min(99, max(50, rawSim))
                let reason = (cand.item.pixelCount > 0 && anchor.item.pixelCount > cand.item.pixelCount)
                    ? "疑似低清晰度版本（\(sim)% 相似）"
                    : "画面高度相似（\(sim)%）"
                matchedIndices.append((candIdx, false, sim, reason))
            }

            guard !matchedIndices.isEmpty else { continue }
            assigned[anchorIdx] = true
            var candidates: [DuplicateCandidateItem] = [
                DuplicateCandidateItem(
                    item: anchor.item,
                    isRecommendedKeep: true,
                    isExactMatch: false,
                    similarityPercent: 100,
                    reason: "最高规格 · 推荐保留"
                ),
            ]
            var groupReclaim: Int64 = 0
            for match in matchedIndices {
                assigned[match.idx] = true
                let candItem = entries[match.idx].item
                groupReclaim += max(0, candItem.fileSize)
                totalRedundant += 1
                candidates.append(DuplicateCandidateItem(
                    item: candItem,
                    isRecommendedKeep: false,
                    isExactMatch: match.exact,
                    similarityPercent: match.sim,
                    reason: match.reason
                ))
            }
            totalReclaimable += groupReclaim
            groups.append(DuplicateGroup(
                id: anchor.item.id,
                items: candidates,
                reclaimableBytes: groupReclaim
            ))
        }

        groups.sort { $0.reclaimableBytes > $1.reclaimableBytes }
        return (newFPs, DuplicateScanReport(
            groups: groups,
            scannedCount: n,
            totalRedundantCount: totalRedundant,
            totalReclaimableBytes: totalReclaimable
        ))
    }

    nonisolated private static func computeVisualFingerprint(imageURL: URL, sourceURL: URL) -> CachedVisualFingerprint? {
        guard let src = CGImageSourceCreateWithURL(imageURL as CFURL, nil) else { return nil }
        let opts: [CFString: Any] = [
            kCGImageSourceThumbnailMaxPixelSize: 64,
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
        ]
        guard let cg = CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary) else { return nil }

        let w = 9
        let h = 8
        var raw = [UInt8](repeating: 0, count: w * h * 4)
        let drew = raw.withUnsafeMutableBytes { buf -> Bool in
            guard let base = buf.baseAddress,
                  let ctx = CGContext(
                    data: base,
                    width: w,
                    height: h,
                    bitsPerComponent: 8,
                    bytesPerRow: w * 4,
                    space: CGColorSpaceCreateDeviceRGB(),
                    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
                  ) else { return false }
            ctx.interpolationQuality = .medium
            ctx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
            return true
        }
        guard drew else { return nil }

        var luma = [Float](repeating: 0, count: w * h)
        var sumR: Float = 0
        var sumG: Float = 0
        var sumB: Float = 0
        var sumL: Float = 0
        var minL: Float = 255
        var maxL: Float = 0

        for y in 0..<h {
            for x in 0..<w {
                let idx = (y * w + x) * 4
                let r = Float(raw[idx])
                let g = Float(raw[idx + 1])
                let b = Float(raw[idx + 2])
                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b
                luma[y * w + x] = lum
                if x < 8 {
                    sumR += r
                    sumG += g
                    sumB += b
                    sumL += lum
                    minL = min(minL, lum)
                    maxL = max(maxL, lum)
                }
            }
        }

        var dHash: UInt64 = 0
        var dBit: UInt64 = 0
        for y in 0..<8 {
            for x in 0..<8 {
                if luma[y * 9 + x] > luma[y * 9 + x + 1] {
                    dHash |= (1 << dBit)
                }
                dBit += 1
            }
        }

        let meanL = sumL / 64.0
        var aHash: UInt64 = 0
        var aBit: UInt64 = 0
        for y in 0..<8 {
            for x in 0..<8 {
                if luma[y * 9 + x] >= meanL {
                    aHash |= (1 << aBit)
                }
                aBit += 1
            }
        }

        var prefixDigest: String? = nil
        if let fh = try? FileHandle(forReadingFrom: sourceURL) {
            let chunk = fh.readData(ofLength: 65536)
            try? fh.close()
            if !chunk.isEmpty {
                prefixDigest = SHA256.hash(data: chunk).map { String(format: "%02x", $0) }.joined()
            }
        }

        return CachedVisualFingerprint(
            dHash: dHash,
            aHash: aHash,
            meanR: sumR / 64.0,
            meanG: sumG / 64.0,
            meanB: sumB / 64.0,
            lumaRange: UInt8(max(0, min(255, Int((maxL - minL).rounded())))),
            prefixDigest: prefixDigest
        )
    }

    // MARK: - GitHub Latest Release Check (zero API quota via 302 Location)
    func checkForAppUpdate() async -> (hasUpdate: Bool, latestTag: String, releaseURL: URL, errorMessage: String?) {
        let fallbackURL = AppInfoConstants.repoURL.appendingPathComponent("releases/latest")
        let delegate = NonRedirectUpdateDelegate()
        let cfg = URLSessionConfiguration.ephemeral
        cfg.timeoutIntervalForRequest = 10
        let session = URLSession(configuration: cfg, delegate: delegate, delegateQueue: nil)
        defer { session.invalidateAndCancel() }

        var latestTag: String? = nil
        var req = URLRequest(url: fallbackURL)
        req.httpMethod = "HEAD"
        if let (_, resp) = try? await session.data(for: req),
           let http = resp as? HTTPURLResponse,
           let loc = http.value(forHTTPHeaderField: "Location"),
           let tagRange = loc.range(of: "/releases/tag/") {
            latestTag = String(loc[tagRange.upperBound...])
                .trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
        }

        if latestTag == nil {
            let apiURL = URL(string: "https://api.github.com/repos/XiaonanXY/WallPull/releases/latest")!
            var apiReq = URLRequest(url: apiURL, timeoutInterval: 10)
            apiReq.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
            if let (data, resp) = try? await URLSession.shared.data(for: apiReq),
               let http = resp as? HTTPURLResponse, http.statusCode == 200,
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
               let tag = obj["tag_name"] as? String {
                latestTag = tag
            }
        }

        guard let tag = latestTag, !tag.isEmpty else {
            return (false, AppInfoConstants.version, fallbackURL, "无法连接 GitHub 检查更新，请检查网络或代理设置")
        }
        let hasNewer = Self.compareVersionStrings(remote: tag, local: AppInfoConstants.version) > 0
        let targetURL = AppInfoConstants.repoURL.appendingPathComponent("releases/tag/\(tag)")
        return (hasNewer, tag, targetURL, nil)
    }

    nonisolated private static func compareVersionStrings(remote: String, local: String) -> Int {
        func parse(_ s: String) -> [Int] {
            let clean = s.trimmingCharacters(in: .whitespacesAndNewlines)
                .trimmingCharacters(in: CharacterSet(charactersIn: "vV"))
                .split(separator: "-").first.map(String.init) ?? ""
            return clean.split(separator: ".").map { Int($0) ?? 0 }
        }
        let r = parse(remote)
        let l = parse(local)
        let count = max(r.count, l.count)
        for i in 0..<count {
            let rv = i < r.count ? r[i] : 0
            let lv = i < l.count ? l[i] : 0
            if rv != lv { return rv > lv ? 1 : -1 }
        }
        return 0
    }

    func requestPhotoAddPermission() async -> Bool {
        let current = PHPhotoLibrary.authorizationStatus(for: .addOnly)
        if current == .authorized || current == .limited { return true }
        return await withCheckedContinuation { cont in
            PHPhotoLibrary.requestAuthorization(for: .addOnly) { status in
                cont.resume(returning: status == .authorized || status == .limited)
            }
        }
    }

    nonisolated static func compositeOfflineStudioLayers(
        studioItemDir: URL,
        bundle: OfflineStudioBundle,
        visibleGroupKeys: Set<String>,
        trimBounds: Bool
    ) -> UIImage? {
        let selected = bundle.groups.filter { visibleGroupKeys.contains($0.key) }
        guard !selected.isEmpty else { return nil }

        var canvasW = bundle.canvasWidth
        var canvasH = bundle.canvasHeight
        if canvasW <= 0 || canvasH <= 0 {
            for g in selected {
                let url = studioItemDir.appendingPathComponent(g.pngFileName)
                if let src = CGImageSourceCreateWithURL(url as CFURL, nil),
                   let props = CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [CFString: Any],
                   let pw = props[kCGImagePropertyPixelWidth] as? Int,
                   let ph = props[kCGImagePropertyPixelHeight] as? Int,
                   pw > 0, ph > 0 {
                    canvasW = pw
                    canvasH = ph
                    break
                }
            }
        }
        guard canvasW > 0, canvasH > 0 else { return nil }

        let colorSpace = CGColorSpaceCreateDeviceRGB()
        guard let ctx = CGContext(
            data: nil,
            width: canvasW,
            height: canvasH,
            bitsPerComponent: 8,
            bytesPerRow: canvasW * 4,
            space: colorSpace,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else { return nil }

        let rect = CGRect(x: 0, y: 0, width: canvasW, height: canvasH)
        ctx.clear(rect)
        var drewAny = false
        for g in selected {
            autoreleasepool {
                let url = studioItemDir.appendingPathComponent(g.pngFileName)
                if let data = try? Data(contentsOf: url, options: [.mappedIfSafe]),
                   let ui = UIImage(data: data),
                   let cg = ui.cgImage {
                    ctx.draw(cg, in: rect)
                    drewAny = true
                }
            }
        }
        guard drewAny, let composed = ctx.makeImage() else { return nil }
        if trimBounds, let trimmed = trimAlphaBounds(composed) {
            return UIImage(cgImage: trimmed)
        }
        return UIImage(cgImage: composed)
    }

    nonisolated static func trimAlphaBounds(_ cg: CGImage) -> CGImage? {
        let w = cg.width
        let h = cg.height
        guard w > 4, h > 4 else { return nil }
        var pixels = [UInt8](repeating: 0, count: w * h * 4)
        let drew = pixels.withUnsafeMutableBytes { buf -> Bool in
            guard let base = buf.baseAddress,
                  let ctx = CGContext(
                    data: base,
                    width: w,
                    height: h,
                    bitsPerComponent: 8,
                    bytesPerRow: w * 4,
                    space: CGColorSpaceCreateDeviceRGB(),
                    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
                  ) else { return false }
            ctx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
            return true
        }
        guard drew else { return nil }
        var minX = w
        var minY = h
        var maxX = -1
        var maxY = -1
        for y in 0..<h {
            let rowStart = y * w * 4
            for x in 0..<w {
                if pixels[rowStart + x * 4 + 3] > 8 {
                    if x < minX { minX = x }
                    if x > maxX { maxX = x }
                    if y < minY { minY = y }
                    if y > maxY { maxY = y }
                }
            }
        }
        guard maxX >= minX, maxY >= minY else { return nil }
        let pad = 4
        let cx = max(0, minX - pad)
        let cy = max(0, minY - pad)
        let cw = min(w - cx, maxX - minX + 1 + pad * 2)
        let ch = min(h - cy, maxY - minY + 1 + pad * 2)
        return cg.cropping(to: CGRect(x: cx, y: cy, width: cw, height: ch))
    }

    nonisolated private static func detectMeaningfulAlpha(cgImage: CGImage) -> Bool {
        let alpha = cgImage.alphaInfo
        guard alpha != .none && alpha != .noneSkipFirst && alpha != .noneSkipLast else {
            return false
        }
        let w = 48
        let h = 48
        var pixels = [UInt8](repeating: 255, count: w * h * 4)
        let drew = pixels.withUnsafeMutableBytes { buf -> Bool in
            guard let base = buf.baseAddress,
                  let ctx = CGContext(
                    data: base,
                    width: w,
                    height: h,
                    bitsPerComponent: 8,
                    bytesPerRow: w * 4,
                    space: CGColorSpaceCreateDeviceRGB(),
                    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
                  ) else { return false }
            ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: w, height: h))
            return true
        }
        guard drew else { return false }
        var transparentCount = 0
        for i in stride(from: 3, to: pixels.count, by: 4) {
            if pixels[i] < 220 { transparentCount += 1 }
        }
        return Double(transparentCount) / Double(w * h) >= 0.05
    }

    nonisolated private static func classifyColorBucket(cgImage: CGImage) -> String {
        let w = 24
        let h = 24
        var pixels = [UInt8](repeating: 0, count: w * h * 4)
        let drew = pixels.withUnsafeMutableBytes { buf -> Bool in
            guard let base = buf.baseAddress,
                  let ctx = CGContext(
                    data: base,
                    width: w,
                    height: h,
                    bitsPerComponent: 8,
                    bytesPerRow: w * 4,
                    space: CGColorSpaceCreateDeviceRGB(),
                    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
                  ) else { return false }
            ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: w, height: h))
            return true
        }
        guard drew else { return "dark" }
        var rSum = 0.0, gSum = 0.0, bSum = 0.0, weight = 0.0
        for i in stride(from: 0, to: pixels.count, by: 4) {
            let a = Double(pixels[i + 3]) / 255.0
            if a < 0.25 { continue }
            let rawR = min(255.0, Double(pixels[i]) / a)
            let rawG = min(255.0, Double(pixels[i + 1]) / a)
            let rawB = min(255.0, Double(pixels[i + 2]) / a)
            rSum += rawR * a
            gSum += rawG * a
            bSum += rawB * a
            weight += a
        }
        guard weight > 0 else { return "dark" }
        let r = rSum / weight / 255.0
        let g = gSum / weight / 255.0
        let b = bSum / weight / 255.0
        let maxC = max(r, g, b)
        let minC = min(r, g, b)
        let delta = maxC - minC
        let l = (maxC + minC) * 0.5
        if l < 0.26 { return "dark" }
        if l > 0.78 && delta < 0.16 { return "light" }
        if delta < 0.10 { return l >= 0.5 ? "light" : "dark" }
        var hue: Double = 0
        if maxC == r {
            hue = ((g - b) / delta).truncatingRemainder(dividingBy: 6) * 60
        } else if maxC == g {
            hue = (((b - r) / delta) + 2) * 60
        } else {
            hue = (((r - g) / delta) + 4) * 60
        }
        if hue < 0 { hue += 360 }
        if hue >= 180 && hue < 255 { return "blue" }
        if hue >= 255 && hue < 330 { return "purple" }
        if hue >= 75 && hue < 180 { return "green" }
        return "warm"
    }
}
