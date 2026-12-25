import SwiftUI
import UIKit

struct PCCatalogPreviewSession: Identifiable {
    let id: String; let catalogList: [PCCatalogItem]; let peer: LocalSendPeer
}

struct PCCatalogPreviewView: View {
    @ObservedObject var vault: LocalVaultStore
    @ObservedObject var localSend: LocalSendService
    var musicPlayer: MusicPlayerManager = .idlePlaceholder
    let peer: LocalSendPeer
    let catalogList: [PCCatalogItem]
    @State var currentID: String
    var isClosing = false
    var onCurrentIDChanged: ((String) -> Void)? = nil
    let onClose: () -> Void

    @State private var isCleanImmersive = false
    @State private var fillMode = false
    @State private var isMuted = false
    @State private var videoPlaying = true
    @State private var videoSpeed: Float = 1
    @StateObject private var videoClock = LightboxVideoClock()
    @State private var videoSeekRequest: Double?
    @State private var isScrubbingVideo = false
    @State private var isCurrentPageZoomed = false
    @State private var selectedVariantIdx = 0
    @State private var pullingID: String?
    @State private var loadedImageKey: String?

    var body: some View {
        let currentItem = catalogList.first(where: { $0.id == currentID }) ?? catalogList.first
        let chromeFG = Color.white, chromeFill = Color.white.opacity(0.14)

        LightboxScaffold(isCleanImmersive: $isCleanImmersive, fillMode: fillMode, isZoomed: isCurrentPageZoomed, usesLightChrome: false, onClose: onClose) {
            Color(red: 0.05, green: 0.05, blue: 0.07)
        } pages: {
            TabView(selection: $currentID) {
                ForEach(catalogList) { item in
                    RemoteCatalogMediaPage(
                        item: item, variantIndex: item.id == currentID ? selectedVariantIdx : 0, peer: peer, localSend: localSend,
                        muted: isMuted, isPlaying: videoPlaying && !isClosing && item.id == currentID,
                        isCurrentPage: item.id == currentID, playbackSpeed: videoSpeed, fillMode: fillMode,
                        seekRequestSeconds: item.id == currentID ? $videoSeekRequest : .constant(nil), isZoomed: $isCurrentPageZoomed,
                        onTimeUpdate: { cur, dur in
                            if item.id == currentID && !isScrubbingVideo { videoClock.record(current: cur, duration: dur) }
                        }, onFullImageLoaded: { loadedImageKey = $0 }
                    )
                    .ignoresSafeArea(.all).tag(item.id)
                }
            }
            .tabViewStyle(.page(indexDisplayMode: .never))
            .onChange(of: currentID) { newID in
                isCurrentPageZoomed = false; videoClock.reset(); videoPlaying = true; selectedVariantIdx = 0
                if !isMuted && catalogList.first(where: { $0.id == newID })?.isVideo == true && musicPlayer.isPlaying { musicPlayer.pausePlayback() }
                onCurrentIDChanged?(newID)
            }
        } topBar: {
            if let item = currentItem {
                let crLower = (item.contentRating ?? "everyone").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                LightboxTopBar(title: item.title, chromeForeground: chromeFG, chromePillFill: chromeFill, fillMode: $fillMode, accentColor: vault.accentColor, onClose: onClose) {
                    if item.isPCFavorite {
                        HStack(spacing: 3) {
                            Image(systemName: "heart.fill").font(.system(size: 9.5, weight: .bold))
                            Text("电脑收藏").font(.system(size: 10, weight: .bold))
                        }
                        .wallPullPill(foreground: .white, fill: Color(hex: "#FF4D6D").opacity(0.92), hPad: 7, vPad: 2)
                    }
                    if crLower == "mature" {
                        Text("18+").font(.system(size: 10, weight: .bold)).wallPullPill(foreground: .white, fill: Color(hex: "#EF4444").opacity(0.92), hPad: 6, vPad: 2)
                    } else if crLower == "questionable" {
                        Text("擦边").font(.system(size: 10, weight: .bold)).wallPullPill(foreground: .white, fill: Color.orange.opacity(0.92), hPad: 6, vPad: 2)
                    }
                } subtitle: {
                    HStack(spacing: 6) {
                        if let res = item.resolution { Text(res) }
                        Text(formatFileSize(item.fileSize))
                        if (item.assetCount ?? 1) > 1 { Text("\(item.assetCount ?? 1) 张差分") }
                        if item.supportsStudio { Text("✦ 可拆图层") }
                        if item.hasMusic { Text("♪ 含配乐") }
                    }
                } trailingControls: { EmptyView() }
            }
        } bottomHUD: {
            if let item = currentItem {
                VStack(spacing: 10) {
                    if item.isVideo {
                        LightboxVideoBar(
                            clock: videoClock, fallbackDuration: 1,
                            isPlaying: $videoPlaying, speed: $videoSpeed, isMuted: $isMuted, isScrubbing: $isScrubbingVideo,
                            accentColor: vault.accentColor, chromeForeground: chromeFG, chromePillFill: chromeFill,
                            onSeek: { videoSeekRequest = $0 }, onUnmutePauseRadio: { if musicPlayer.isPlaying { musicPlayer.pausePlayback() } }
                        ) { EmptyView() }
                    }
                    if !item.isVideo && (item.assetCount ?? 1) > 1 {
                        LightboxVariantBar(count: max(1, item.assetCount ?? 1), selectedIndex: $selectedVariantIdx, accentColor: vault.accentColor, chromeForeground: chromeFG, chromePillFill: chromeFill)
                    }
                    bottomDock(item: item)
                }
            }
        }
        .onAppear { if !isMuted && currentItem?.isVideo == true && musicPlayer.isPlaying { musicPlayer.pausePlayback() } }
    }

    private func bottomDock(item: PCCatalogItem) -> some View {
        let owned = vault.hasImportedCatalogItem(item)
        let isPulling = pullingID == item.id || localSend.activePullIDs.contains(item.id)
        let _ = loadedImageKey
        let loadedImg = RetinaThumbnailCache.remoteFull.image(forKey: "\(peer.ip):\(item.id):\(selectedVariantIdx)")

        return HStack(spacing: 10) {
            if owned {
                Label("已在平板库中", systemImage: "checkmark.circle.fill").font(.system(size: 13.5, weight: .semibold))
                    .wallPullPill(foreground: .white, fill: Color.green.opacity(0.86), hPad: 16, vPad: 10)
            } else {
                WallPullPillButton(
                    title: isPulling ? "正在收入平板…" : "收入平板", systemImage: "arrow.down.circle.fill",
                    foreground: .white, fill: vault.accentColor, hPad: 16, vPad: 10, isBusy: isPulling
                ) {
                    pullingID = item.id
                    Task { await localSend.pullCatalogItemsToVault([item], from: peer); if pullingID == item.id { pullingID = nil } }
                }.disabled(pullingID != nil)
            }
            WallPullPillButton(title: "设为电脑桌面", systemImage: "desktopcomputer", foreground: .white, fill: Color.white.opacity(0.14), vPad: 10) {
                Task { await localSend.remoteApplyOnPC(itemID: item.id, assetIndex: selectedVariantIdx, to: peer) }
            }
            if !item.isVideo, let loadedImg {
                WallPullPillButton(title: "复制原图（贴微信）", systemImage: "doc.on.doc.fill", foreground: .white, fill: Color.white.opacity(0.14), vPad: 10) {
                    vault.copyUIImageLosslessToClipboard(loadedImg)
                }
            }
        }
        .wallPullCenteredDock(border: Color.white.opacity(0.14), hPad: 8, vPad: 8, outerHPad: 16)
    }
}

private struct RemoteCatalogMediaPage: View {
    let item: PCCatalogItem; let variantIndex: Int; let peer: LocalSendPeer; let localSend: LocalSendService
    let muted, isPlaying, isCurrentPage: Bool; let playbackSpeed: Float; let fillMode: Bool
    @Binding var seekRequestSeconds: Double?; @Binding var isZoomed: Bool
    let onTimeUpdate: (Double, Double) -> Void; let onFullImageLoaded: (String) -> Void

    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @State private var fullImage: UIImage?; @State private var loadedKey = ""; @State private var loadFailed = false; @State private var retryNonce = 0
    private var cacheKey: String { "\(peer.ip):\(item.id):\(variantIndex)" }

    var body: some View {
        GeometryReader { geo in
            ZStack {
                if item.isVideo {
                    if let thumb = localSend.cachedThumbImage(for: item, peer: peer) {
                        Image(uiImage: thumb).resizable().aspectRatio(contentMode: fillMode ? .fill : .fit)
                            .frame(width: geo.size.width, height: geo.size.height).clipped()
                    }
                    if let assetURL = localSend.pcAssetURL(for: item, peer: peer, variantIndex: 0) {
                        InlineLoopVideoView(
                            url: assetURL, fallbackURL: localSend.pcPreviewVideoURL(for: item, peer: peer),
                            muted: muted, isPlaying: isPlaying, isCurrentPage: isCurrentPage,
                            playbackSpeed: playbackSpeed, fillMode: fillMode,
                            seekRequestSeconds: $seekRequestSeconds, onTimeUpdate: onTimeUpdate
                        )
                        .frame(width: geo.size.width, height: geo.size.height)
                    }
                } else if let fullImage, loadedKey == cacheKey {
                    ZoomableScrollImageView(image: fullImage, isZoomed: $isZoomed, fillMode: fillMode, isCurrentPage: isCurrentPage)
                        .frame(width: geo.size.width, height: geo.size.height)
                } else {
                    ZStack {
                        if let thumb = localSend.cachedThumbImage(for: item, peer: peer) {
                            Image(uiImage: thumb).resizable().aspectRatio(contentMode: fillMode ? .fill : .fit)
                                .frame(width: geo.size.width, height: geo.size.height).clipped()
                        }
                        HStack(spacing: 8) {
                            if !loadFailed { ProgressView().controlSize(.small).tint(.white) }
                            Text(loadFailed ? "电脑原图加载失败，请确认连接正常" : "正在加载高清原图…").font(.system(size: 13, weight: .semibold)).foregroundStyle(.white)
                            if loadFailed {
                                Button { loadFailed = false; retryNonce += 1 } label: {
                                    Text("重试").font(.system(size: 12, weight: .semibold)).wallPullPill(foreground: .white, fill: Color.white.opacity(0.22), hPad: 10, height: 26)
                                }.buttonStyle(.plain)
                            }
                        }
                        .padding(.horizontal, 14).padding(.vertical, 8)
                        .background {
                            if reduceTransparency { Capsule().fill(Color.black.opacity(0.84)) }
                            else { Capsule().fill(.ultraThinMaterial) }
                        }
                    }
                }
            }
        }
        .ignoresSafeArea(.all)
        .task(id: "\(cacheKey)#\(isCurrentPage)#\(retryNonce)") {
            guard !item.isVideo else { return }
            guard isCurrentPage else { fullImage = nil; loadedKey = ""; return }
            if let cached = RetinaThumbnailCache.remoteFull.image(forKey: cacheKey) {
                fullImage = cached; loadedKey = cacheKey; loadFailed = false; onFullImageLoaded(cacheKey); return
            }
            if loadedKey != cacheKey { fullImage = nil; loadedKey = "" }
            guard let url = localSend.pcAssetURL(for: item, peer: peer, variantIndex: variantIndex) else { loadFailed = true; return }
            loadFailed = false
            var req = URLRequest(url: url, timeoutInterval: 25); req.cachePolicy = .returnCacheDataElseLoad
            localSend.applyAuthHeader(&req, for: peer)
            guard let (data, resp) = try? await localSend.lanURLSession.data(for: req), let http = resp as? HTTPURLResponse else { loadFailed = true; return }
            if http.statusCode == 401 { localSend.pairingRequiredPeer = peer; loadFailed = true; return }
            guard (http.statusCode == 200 || http.statusCode == 206),
                  let decoded = await Task.detached(priority: .userInitiated, operation: { UIImage(data: data).map { $0.preparingForDisplay() ?? $0 } }).value else {
                loadFailed = true; return
            }
            guard !Task.isCancelled else { return }
            localSend.touchPeerAlive(fingerprint: peer.fingerprint)
            RetinaThumbnailCache.remoteFull.setImage(decoded, forKey: cacheKey)
            fullImage = decoded; loadedKey = cacheKey; onFullImageLoaded(cacheKey)
        }
    }
}
