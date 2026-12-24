import Combine
import Foundation
import SwiftUI

enum AppLanguage: String, CaseIterable, Identifiable {
    case zh
    case en
    case ja

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .zh: return "简体中文"
        case .en: return "English"
        case .ja: return "日本語"
        }
    }

    var skylineAssetName: String {
        switch self {
        case .zh: return "SkylineZh"
        case .en: return "SkylineEn"
        case .ja: return "SkylineJa"
        }
    }
}

@MainActor
final class WallPullI18n: ObservableObject {
    private static let storageKey = "wp_app_language"

    @Published var language: AppLanguage {
        didSet {
            UserDefaults.standard.set(language.rawValue, forKey: Self.storageKey)
        }
    }

    init() {
        let saved = UserDefaults.standard.string(forKey: Self.storageKey)
        if let saved, let parsed = AppLanguage(rawValue: saved) {
            self.language = parsed
        } else {
            self.language = .zh
        }
    }

    var t: LocalizedStrings {
        switch language {
        case .zh: return .zh
        case .en: return .en
        case .ja: return .ja
        }
    }
}

struct LocalizedStrings {
    let languageTitle: String
    let catAll: String
    let catImages: String
    let catVideos: String
    let catFavorites: String

    let importLabel: String
    let importFromPhotos: String
    let importFromFiles: String
    let filterAndSort: String
    let select: String
    let done: String
    let connectPC: String
    let languageA11y: String

    let emptyTitle: String
    let emptyFilteredTitle: String
    let emptyBody: String
    let emptyFilteredBody: String
    let resetFilters: String
    let connectOrTransfer: String
    let pickFromPC: (String) -> String

    let selectAll: String
    let deselectAll: String
    let batchFav: String
    let batchUnfav: String
    let saveToPhotos: String
    let sendToDevice: String
    let holdDelete: String
    let selectedPrefix: String
    let selectedSuffix: String

    let settingsTitle: String
    let appearanceGroup: String
    let appearanceMode: String
    let cardAspect: String
    let accentColor: String
    let autoPlayVideos: String
    let showCaptions: String
    let lanGroup: String
    let deviceAlias: String
    let disconnectedBadge: String
    let restoreDefault: String
    let clipHaptic: String
    let aboutGroup: String
    let author: (String) -> String
    let githubLink: String
    let feedback: String
    let checkUpdate: String
    let checkingUpdate: String
    let languageRow: String

    let appearanceLabels: (AppearanceMode) -> String
    let aspectLabels: (CardAspectMode) -> String

    let lanTitle: String
    let tabDevices: String
    let tabCatalog: String
    let scanQRPair: String
    let scanBtn: String
    let refreshScan: String
    let localReceiver: String
    let standby: String
    let pairPin: String
    let rotatePin: String
    let unpairAll: (Int) -> String
    let onlineDevices: (Int) -> String
    let noPeers: String
    let browseCatalog: String
    let sendToPC: String
    let manualIPTitle: String
    let connectBtn: String
    let cancel: String
    let confirmPair: String
    let pairTitle: (String) -> String
    let pairSubtitle: String

    let qrHintScanning: String
    let qrConnecting: (String) -> String
    let qrVerifyingPin: String
    let qrPaired: (String) -> String
    let qrInvalid: String
    let qrUnreachable: (String) -> String
    let qrGalleryEmpty: String
    let qrNoCamera: String
    let qrNoPermission: String
    let qrFallbackHint: String
    let qrOpenSettings: String
    let qrFromGallery: String
    let qrGalleryBtn: String
    let qrNeedsPinToast: (String) -> String

    func categoryLabel(_ cat: VaultCategoryFilter) -> String {
        switch cat {
        case .all: return catAll
        case .image: return catImages
        case .video: return catVideos
        case .favorite: return catFavorites
        }
    }

    static let zh = LocalizedStrings(
        languageTitle: "语言",
        catAll: "全部", catImages: "图片", catVideos: "视频", catFavorites: "收藏",
        importLabel: "导入壁纸", importFromPhotos: "从系统相册导入", importFromFiles: "从「文件」导入",
        filterAndSort: "筛选与排序", select: "选择", done: "完成", connectPC: "电脑互联", languageA11y: "切换语言",
        emptyTitle: "你的 iPad 离线壁纸库还是空的",
        emptyFilteredTitle: "没有符合当前筛选的壁纸",
        emptyBody: "这里只保存你收进平板的 2D 场景原画、动态视频与配乐——断开电脑也能离线秒开。现在就能连接电脑一键挑图，或在电脑右键「发到平板」。",
        emptyFilteredBody: "换个分类、清空搜索词或重置全部筛选试试。",
        resetFilters: "重置全部筛选", connectOrTransfer: "连接电脑 / 跨端传输",
        pickFromPC: { "从「\($0)」挑壁纸入库" },
        selectAll: "全选", deselectAll: "全不选", batchFav: "批量喜欢", batchUnfav: "取消喜欢",
        saveToPhotos: "存入相册", sendToDevice: "发到设备", holdDelete: "按住删除",
        selectedPrefix: "已选 ", selectedSuffix: " 项",
        settingsTitle: "设置", appearanceGroup: "外观与画廊", appearanceMode: "外观模式",
        cardAspect: "画廊卡片比例", accentColor: "界面主题色",
        autoPlayVideos: "画廊卡片自动静音循环播放视频", showCaptions: "显示壁纸标题与分辨率",
        lanGroup: "跨端互联", deviceAlias: "本机显示名称", disconnectedBadge: "未连接时顶栏按钮署名",
        restoreDefault: "恢复默认", clipHaptic: "收到电脑剪贴板推送时震动提示",
        aboutGroup: "关于与反馈", author: { "作者：\($0)" },
        githubLink: "GitHub 仓库", feedback: "交流反馈", checkUpdate: "检查更新", checkingUpdate: "检查中…",
        languageRow: "界面语言",
        appearanceLabels: { $0.rawValue },
        aspectLabels: { $0.displayTitle },
        lanTitle: "跨端互联", tabDevices: "跨端连接", tabCatalog: "从电脑挑图",
        scanQRPair: "扫码配对", scanBtn: "扫码", refreshScan: "刷新扫描",
        localReceiver: "本机接收服务", standby: "待命中", pairPin: "配对码", rotatePin: "换码",
        unpairAll: { "解除配对 (\($0))" },
        onlineDevices: { "同网段在线设备（\($0)）" },
        noPeers: "暂未发现电脑端设备，请确认电脑与平板处于同一局域网。",
        browseCatalog: "挑图入库", sendToPC: "传给电脑", manualIPTitle: "手动输入 IP 直连",
        connectBtn: "连接", cancel: "取消", confirmPair: "确认配对",
        pairTitle: { "配对「\($0)」" },
        pairSubtitle: "输入电脑「局域网传图」中显示的 4 位配对码",
        qrHintScanning: "对准电脑「局域网传图」二维码",
        qrConnecting: { "正在连接 \($0)…" },
        qrVerifyingPin: "正在校验配对码…",
        qrPaired: { "已配对 · \($0)" },
        qrInvalid: "未识别到 WallPull 配对二维码",
        qrUnreachable: { "未能在 \($0) 检测到 WallPull 服务" },
        qrGalleryEmpty: "照片中未识别到二维码",
        qrNoCamera: "当前设备未检测到可用后置相机",
        qrNoPermission: "未开启相机权限",
        qrFallbackHint: "仍可从相册选取电脑端「局域网传图」二维码截图完成一键配对。",
        qrOpenSettings: "前往设置", qrFromGallery: "从相册识码", qrGalleryBtn: "相册",
        qrNeedsPinToast: { "已发现「\($0)」，请输入 4 位配对码" }
    )

    static let en = LocalizedStrings(
        languageTitle: "Language",
        catAll: "All", catImages: "Images", catVideos: "Videos", catFavorites: "Favorites",
        importLabel: "Import", importFromPhotos: "From Photos", importFromFiles: "From Files",
        filterAndSort: "Filter & Sort", select: "Select", done: "Done", connectPC: "Connect PC", languageA11y: "Language",
        emptyTitle: "Your offline vault is empty",
        emptyFilteredTitle: "No matching wallpapers",
        emptyBody: "Saved 2D scenes, videos, and soundtracks live here for instant offline access. Pair with your PC to browse and pull wallpapers anytime.",
        emptyFilteredBody: "Try another category, clear your search, or reset filters.",
        resetFilters: "Reset Filters", connectOrTransfer: "Connect PC / Transfer",
        pickFromPC: { "Browse \"\($0)\"" },
        selectAll: "Select All", deselectAll: "Clear", batchFav: "Favorite", batchUnfav: "Unfavorite",
        saveToPhotos: "Save to Photos", sendToDevice: "Send", holdDelete: "Hold to Delete",
        selectedPrefix: "", selectedSuffix: " selected",
        settingsTitle: "Settings", appearanceGroup: "Appearance & Gallery", appearanceMode: "Appearance",
        cardAspect: "Card Aspect", accentColor: "Accent Color",
        autoPlayVideos: "Auto-play muted videos in gallery", showCaptions: "Show title & resolution",
        lanGroup: "LAN Transfer", deviceAlias: "Device Name", disconnectedBadge: "Disconnected badge label",
        restoreDefault: "Default", clipHaptic: "Haptic feedback on clipboard push",
        aboutGroup: "About & Support", author: { "Author: \($0)" },
        githubLink: "GitHub", feedback: "Community", checkUpdate: "Check Updates", checkingUpdate: "Checking…",
        languageRow: "Language",
        appearanceLabels: {
            switch $0 {
            case .system: return "Auto"
            case .light: return "Light"
            case .dark: return "Dark"
            }
        },
        aspectLabels: {
            switch $0 {
            case .widescreen: return "16:10"
            case .square: return "Square"
            case .adaptive: return "Original"
            }
        },
        lanTitle: "LAN Transfer", tabDevices: "Devices", tabCatalog: "PC Library",
        scanQRPair: "Scan QR", scanBtn: "Scan", refreshScan: "Refresh",
        localReceiver: "Local Receiver", standby: "Ready", pairPin: "PIN", rotatePin: "New PIN",
        unpairAll: { "Unpair (\($0))" },
        onlineDevices: { "Nearby Devices (\($0))" },
        noPeers: "No PC found on this Wi-Fi yet. Make sure both devices share the same network.",
        browseCatalog: "Browse", sendToPC: "Send to PC", manualIPTitle: "Connect by IP",
        connectBtn: "Connect", cancel: "Cancel", confirmPair: "Pair",
        pairTitle: { "Pair \"\($0)\"" },
        pairSubtitle: "Enter the 4-digit PIN shown on your PC under LAN Transfer",
        qrHintScanning: "Align PC LAN Transfer QR code",
        qrConnecting: { "Connecting to \($0)…" },
        qrVerifyingPin: "Verifying PIN…",
        qrPaired: { "Paired · \($0)" },
        qrInvalid: "Not a WallPull pairing QR code",
        qrUnreachable: { "No WallPull server at \($0)" },
        qrGalleryEmpty: "No QR code found in photo",
        qrNoCamera: "No rear camera available",
        qrNoPermission: "Camera access is off",
        qrFallbackHint: "You can still pick a screenshot of the PC QR code from Photos to pair.",
        qrOpenSettings: "Open Settings", qrFromGallery: "From Photos", qrGalleryBtn: "Photos",
        qrNeedsPinToast: { "Found \"\($0)\" — enter the 4-digit PIN" }
    )

    static let ja = LocalizedStrings(
        languageTitle: "言語",
        catAll: "すべて", catImages: "画像", catVideos: "動画", catFavorites: "お気に入り",
        importLabel: "インポート", importFromPhotos: "写真から追加", importFromFiles: "ファイルから追加",
        filterAndSort: "絞り込み", select: "選択", done: "完了", connectPC: "PC 接続", languageA11y: "言語を切り替え",
        emptyTitle: "オフラインライブラリは空です",
        emptyFilteredTitle: "一致する壁紙がありません",
        emptyBody: "取り込んだ 2D シーン・動画・BGM は PC がオフでもすぐ開けます。PC と接続して壁紙をまとめて転送しましょう。",
        emptyFilteredBody: "カテゴリ変更や検索クリア、条件リセットをお試しください。",
        resetFilters: "条件をリセット", connectOrTransfer: "PC に接続 / 転送",
        pickFromPC: { "「\($0)」から選ぶ" },
        selectAll: "全選択", deselectAll: "解除", batchFav: "お気に入り", batchUnfav: "解除",
        saveToPhotos: "写真に保存", sendToDevice: "送信", holdDelete: "長押し削除",
        selectedPrefix: "選択 ", selectedSuffix: " 件",
        settingsTitle: "設定", appearanceGroup: "外観・ギャラリー", appearanceMode: "外観モード",
        cardAspect: "カード比率", accentColor: "アクセント色",
        autoPlayVideos: "一覧で動画を消音ループ再生", showCaptions: "タイトルと解像度を表示",
        lanGroup: "LAN 転送", deviceAlias: "端末名", disconnectedBadge: "未接続時のボタン表記",
        restoreDefault: "既定", clipHaptic: "クリップボード受信時に触覚通知",
        aboutGroup: "情報・サポート", author: { "作者：\($0)" },
        githubLink: "GitHub", feedback: "コミュニティ", checkUpdate: "更新を確認", checkingUpdate: "確認中…",
        languageRow: "表示言語",
        appearanceLabels: {
            switch $0 {
            case .system: return "自動"
            case .light: return "ライト"
            case .dark: return "ダーク"
            }
        },
        aspectLabels: {
            switch $0 {
            case .widescreen: return "16:10"
            case .square: return "正方形"
            case .adaptive: return "元比率"
            }
        },
        lanTitle: "LAN 転送", tabDevices: "接続機器", tabCatalog: "PC ライブラリ",
        scanQRPair: "QR 読取", scanBtn: "QR", refreshScan: "再検索",
        localReceiver: "受信サービス", standby: "待機中", pairPin: "PIN", rotatePin: "変更",
        unpairAll: { "解除 (\($0))" },
        onlineDevices: { "同一 LAN の機器（\($0)）" },
        noPeers: "PC がまだ見つかりません。同じ Wi-Fi に接続されているか確認してください。",
        browseCatalog: "一覧を見る", sendToPC: "PC へ送信", manualIPTitle: "IP を手入力して接続",
        connectBtn: "接続", cancel: "キャンセル", confirmPair: "ペアリング",
        pairTitle: { "「\($0)」とペアリング" },
        pairSubtitle: "PC の「LAN 転送」に表示された 4 桁の PIN を入力",
        qrHintScanning: "PC の LAN 転送 QR に合わせてください",
        qrConnecting: { "\($0) に接続中…" },
        qrVerifyingPin: "PIN を確認中…",
        qrPaired: { "接続完了 · \($0)" },
        qrInvalid: "WallPull の QR コードではありません",
        qrUnreachable: { "\($0) で WallPull が応答しません" },
        qrGalleryEmpty: "写真から QR を検出できません",
        qrNoCamera: "背面カメラが見つかりません",
        qrNoPermission: "カメラの権限がオフです",
        qrFallbackHint: "PC の QR スクリーンショットを写真から選んでも接続できます。",
        qrOpenSettings: "設定を開く", qrFromGallery: "写真から読取", qrGalleryBtn: "写真",
        qrNeedsPinToast: { "「\($0)」を検出しました。PIN を入力してください" }
    )
}
