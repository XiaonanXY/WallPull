import Foundation
import SwiftUI
import UIKit

enum VaultMediaType: String, Codable, Hashable { case image, video }

enum ColorBucketKind: String, Codable, CaseIterable, Identifiable {
    case dark, light, blue, purple, green, warm
    var id: String { rawValue }
    private var meta: (label: String, hex: String) {
        switch self {
        case .dark: return ("曜石暗色", "#23232F")
        case .light: return ("纯净浅白", "#F1F1F7")
        case .blue: return ("冰川冷蓝", "#3B82F6")
        case .purple: return ("赛博紫粉", "#A855F7")
        case .green: return ("森系青绿", "#10B981")
        case .warm: return ("落日暖色", "#F97316")
        }
    }
    var label: String { meta.label }
    var swatchColor: Color { Color(hex: meta.hex) }
}

enum VaultCategoryFilter: String, CaseIterable, Identifiable {
    case all = "全部", image = "图片", video = "视频", favorite = "♥ 收藏"
    var id: String { rawValue }
}

enum VaultSortMode: String, CaseIterable, Identifiable {
    case newest = "最近入库", title = "名称 A–Z", size = "占用空间优先", resolution = "分辨率优先"
    var id: String { rawValue }
}

enum ContentRatingFilter: String, CaseIterable, Identifiable {
    case all = "全部分级", everyone = "全年龄安全", mature = "擦边 / 限制级"
    var id: String { rawValue }
}

enum SpecFilter: String, CaseIterable, Identifiable {
    case all = "全部规格", uhd4k = "4K+ 超清", landscape = "横屏宽幅", portrait = "竖屏立绘", audio = "♪ 含配乐", layered = "✦ 可拆图层"
    var id: String { rawValue }
}

enum CardAspectMode: String, Codable, CaseIterable, Identifiable {
    case widescreen = "16:10 横屏", adaptive = "原图比例", square = "1:1 方形"
    var id: String { rawValue }
    var displayTitle: String {
        switch self {
        case .widescreen: return "16:10"
        case .adaptive: return "原图"
        case .square: return "1:1"
        }
    }
}

enum AppearanceMode: String, Codable, CaseIterable, Identifiable {
    case system = "跟随系统", light = "浅色白纸", dark = "曜石暗夜"
    var id: String { rawValue }
    var colorScheme: ColorScheme? { self == .system ? nil : (self == .light ? .light : .dark) }
    var uiUserInterfaceStyle: UIUserInterfaceStyle { self == .system ? .unspecified : (self == .light ? .light : .dark) }
}

struct CachedVisualFingerprint: Codable, Hashable {
    var dHash, aHash: UInt64; var meanR, meanG, meanB: Float; var lumaRange: UInt8; var prefixDigest: String?
}
struct DuplicateCandidateItem: Identifiable, Hashable {
    var id: String { item.id }
    let item: VaultItem; let isRecommendedKeep, isExactMatch: Bool; let similarityPercent: Int; let reason: String
}
struct TrustedLanPeerRecord: Codable, Hashable {
    let fingerprint: String; var alias, incomingToken, outgoingToken: String
}
struct DuplicateGroup: Identifiable, Hashable {
    let id: String; let items: [DuplicateCandidateItem]; let reclaimableBytes: Int64
}
struct DuplicateScanReport {
    let groups: [DuplicateGroup]; let scannedCount, totalRedundantCount: Int; let totalReclaimableBytes: Int64
}
struct VaultAudioTrack: Codable, Hashable, Identifiable {
    let id: String; var title, fileName: String; var durationSeconds: Double?
}
struct OfflineStudioGroupLayer: Codable, Hashable, Identifiable {
    let key: String; var title, role: String; var defaultVisible: Bool; var pngFileName: String
    var id: String { key }
}
struct OfflineStudioBundle: Codable, Hashable {
    var canvasWidth, canvasHeight: Int; var groups: [OfflineStudioGroupLayer]
}

struct VaultItem: Identifiable, Codable, Hashable {
    let id: String
    var title: String
    var mediaType: VaultMediaType
    var fileName: String
    var thumbFileName, previewVideoFileName: String?
    var width, height: Int
    var durationSeconds: Double?
    var fileSize: Int64
    var isTransparentCutout: Bool
    var colorBucket, contentRating: String?
    var isFavorite: Bool
    var addedAt: Date
    var sourceDevice: String
    var sha256, remoteID: String?
    var audioTracks: [VaultAudioTrack]?
    var additionalFiles: [String]?
    var hasSceneLayers, hasOfflineStudioBundle: Bool?
    var hasEmbeddedAudio: Bool? = nil
    var visualFingerprint: CachedVisualFingerprint?

    static func fromAnalyzed(
        id: String, title: String, fileName: String, analyzed: AnalyzedMediaPayload,
        sourceDevice: String, contentRating: String? = nil, isFavorite: Bool = false,
        sha256: String? = nil, remoteID: String? = nil, hasSceneLayers: Bool = false,
        previewVideoFileName: String? = nil, additionalFiles: [String]? = nil, audioTracks: [VaultAudioTrack]? = nil
    ) -> VaultItem {
        VaultItem(
            id: id, title: title, mediaType: analyzed.mediaType, fileName: fileName,
            thumbFileName: analyzed.thumbFileName, previewVideoFileName: previewVideoFileName,
            width: analyzed.width, height: analyzed.height, durationSeconds: analyzed.durationSeconds,
            fileSize: analyzed.fileSize, isTransparentCutout: analyzed.isTransparentCutout,
            colorBucket: analyzed.colorBucket, contentRating: contentRating, isFavorite: isFavorite,
            addedAt: Date(), sourceDevice: sourceDevice, sha256: sha256, remoteID: remoteID,
            audioTracks: audioTracks, additionalFiles: additionalFiles,
            hasSceneLayers: hasSceneLayers, hasOfflineStudioBundle: false,
            hasEmbeddedAudio: analyzed.mediaType == .video ? analyzed.hasEmbeddedAudio : nil, visualFingerprint: nil
        )
    }

    var resolutionText: String? { width > 0 && height > 0 ? "\(width) × \(height)" : nil }
    var durationText: String? { durationSeconds.flatMap { $0 > 0 ? formatClock($0) : nil } }
    var aspectRatio: CGFloat { width > 0 && height > 0 ? CGFloat(width) / CGFloat(height) : 16.0 / 10.0 }
    var pixelCount: Int64 { Int64(max(0, width)) * Int64(max(0, height)) }
    var allMediaFileNames: [String] { [fileName] + (additionalFiles ?? []) }
    var contentRatingLabel: String {
        switch (contentRating ?? "Everyone").lowercased() {
        case "mature": return "限制级 18+"
        case "questionable": return "擦边 / 轻微敏感"
        default: return "全年龄安全"
        }
    }
    var hasMusic: Bool { !(audioTracks ?? []).isEmpty || (mediaType == .video && hasEmbeddedAudio == true) }
    var supportsLayerStudio: Bool { hasSceneLayers == true || hasOfflineStudioBundle == true }
}

struct LocalSendDeviceInfo: Codable, Hashable {
    let alias, version: String
    let deviceModel, deviceType: String?
    let fingerprint: String
    let port: Int?
    let protocolName: String?
    let download, announce: Bool?
    let wallpullChannel: String?

    enum CodingKeys: String, CodingKey {
        case alias, version, deviceModel, deviceType, fingerprint, port, download, announce, wallpullChannel
        case protocolName = "protocol"
    }

    var isWallPullDevice: Bool {
        wallpullChannel == "wallpull-lan-v2" || (deviceModel ?? "").lowercased().contains("wallpull")
    }
}

struct LocalSendPeer: Identifiable, Hashable {
    var id: String { fingerprint }
    let fingerprint: String
    var alias: String
    var deviceModel, deviceType: String?
    var ip: String
    var port: Int
    var scheme: String
    var supportsWallPullCatalog: Bool
    var lastSeen: Date

    var isWallPullPC: Bool {
        let model = (deviceModel ?? "").lowercased(), dtype = (deviceType ?? "").lowercased()
        if dtype == "mobile" || model.contains("ipad") || model.contains("iphone") { return false }
        return supportsWallPullCatalog || model.contains("windows") || dtype == "desktop"
    }
}

struct CatalogAudioTrackDTO: Codable, Hashable, Identifiable {
    let index: Int; let name, fileName, mimeType: String; let size: Int64; let isEmbedded: Bool?
    var id: Int { index }
}

struct PCCatalogItem: Identifiable, Codable, Hashable {
    let id, workshopId, title, mediaType: String
    let resolution, duration: String?
    let fileSize: Int64
    let colorBucket: String?
    let fileName, mimeType: String
    let contentRating: String?
    let hasPreviewVideo, hasSceneLayers: Bool?
    let assetCount: Int?
    let audioTracks: [CatalogAudioTrackDTO]?
    let isFavorite: Bool?

    enum CodingKeys: String, CodingKey {
        case id, workshopId, title, resolution, duration, fileSize, colorBucket, fileName, mimeType
        case contentRating, hasPreviewVideo, hasSceneLayers, assetCount, audioTracks, isFavorite
        case mediaType = "type"
    }

    var isVideo: Bool { mediaType == "video" }
    var hasMusic: Bool { !(audioTracks ?? []).isEmpty }
    var supportsStudio: Bool { hasSceneLayers == true }
    var isPCFavorite: Bool { isFavorite == true }
}

struct StudioLayerDTO: Codable, Hashable, Identifiable {
    let index, nodeId: Int; let name, groupKey, groupTitle, role: String; let defaultVisible, hasPuppetMesh: Bool; let blendMode: String
    var id: Int { index }
}
struct StudioGroupDTO: Codable, Hashable, Identifiable {
    let key, title, role: String; let layerIndices: [Int]; let defaultVisible: Bool
    var id: String { key }
}
struct StudioManifestDTO: Codable, Hashable {
    let canvasWidth, canvasHeight: Int; let layers: [StudioLayerDTO]; let groups: [StudioGroupDTO]
}
struct OfflineBundleGroupDTO: Codable { let key, title, role: String; let defaultVisible: Bool; let pngBase64: String }
struct OfflineBundleResponseDTO: Codable { let manifest: StudioManifestDTO; let groups: [OfflineBundleGroupDTO] }

struct TransferProgressState: Equatable {
    var title: String; var currentFileIndex, totalFiles: Int; var fraction: Double
    var bytesTransferred: Int64 = 0; var totalBytes: Int64 = 0; var bytesPerSecond: Double = 0; var stageHint: String? = nil
}
struct ToastBannerState: Equatable { let id = UUID(); let message: String; let isError: Bool }

enum AppInfoConstants {
    static let version = "1.0.7"
    static let author = "Xiaonan"
    static let license = "GNU GPL-3.0"
    static let repoURL = URL(string: "https://github.com/XiaonanXY/WallPull") ?? URL(fileURLWithPath: "/")
    static let feedbackURL = URL(string: "https://qm.qq.com/q/aYrBqaDlDi") ?? URL(fileURLWithPath: "/")
    static let feedbackGroupNumber = "471426180"
    static let themePalette = ["#7C3AED", "#2563EB", "#00BFE8", "#FF1744", "#FF2D8D", "#F59E0B"]
}

extension Color {
    init(hex: String) {
        var value: UInt64 = 0, digits = 0
        for byte in hex.utf8 {
            let nibble: UInt64
            switch byte {
            case 48...57: nibble = UInt64(byte - 48)
            case 65...70: nibble = UInt64(byte - 55)
            case 97...102: nibble = UInt64(byte - 87)
            default: continue
            }
            value = (value << 4) | nibble; digits += 1
            if digits == 6 { break }
        }
        let (r, g, b): (UInt64, UInt64, UInt64) = digits == 6 ? (value >> 16, (value >> 8) & 0xFF, value & 0xFF) : (124, 58, 237)
        self.init(.sRGB, red: Double(r) / 255, green: Double(g) / 255, blue: Double(b) / 255, opacity: 1)
    }
}

func normalizeHexColor(_ raw: String) -> String? {
    let cleaned = raw.trimmingCharacters(in: CharacterSet.alphanumerics.inverted).uppercased()
    guard cleaned.count == 6, cleaned.allSatisfy(\.isHexDigit) else { return nil }
    return "#\(cleaned)"
}

func formatFileSize(_ bytes: Int64) -> String {
    guard bytes > 0 else { return "0 MB" }
    let v = Double(bytes)
    if bytes < 1_000 { return "\(bytes) B" }
    if bytes < 1_000_000 { return String(format: "%.0f KB", v / 1_000) }
    if bytes < 1_000_000_000 { return String(format: "%.1f MB", v / 1_000_000) }
    return String(format: "%.2f GB", v / 1_000_000_000)
}

func formatClock(_ seconds: Double) -> String {
    guard seconds.isFinite && seconds > 0 else { return "0:00" }
    let t = Int(seconds.rounded())
    return String(format: "%d:%02d", t / 60, t % 60)
}
