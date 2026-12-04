import AVFoundation
import SwiftUI
import UIKit

enum StudioBackdrop: String, CaseIterable, Identifiable {
    case dark = "纯黑", checker = "透明棋盘", light = "纯白"
    var id: String { rawValue }
}

struct WallpaperDetailView: View {
    @ObservedObject var vault: LocalVaultStore
    let localSend: LocalSendService
    @ObservedObject var musicPlayer: MusicPlayerManager
    let allItems: [VaultItem]
    @State var currentID: String
    var isClosing = false
    let onOpenStudio: (VaultItem) -> Void
    var onCurrentIDChanged: ((String) -> Void)? = nil
    let onClose: () -> Void

    @Environment(\.horizontalSizeClass) private var hSizeClass
    @State private var backdrop: StudioBackdrop = .checker
    @State private var isCleanImmersive = false
    @State private var fillMode = false
    @State private var isMuted = false
    @State private var isExtractingBGM = false
    @State private var isCapturingFrame = false
    @State private var isPreparingCrop = false
    @State private var videoPlaying = true
    @State private var videoSpeed: Float = 1
    @StateObject private var videoClock = LightboxVideoClock()
    @State private var videoSeekRequest: Double?
    @State private var isScrubbingVideo = false
    @State private var isCurrentPageZoomed = false
    @State private var showPeerPicker = false
    @State private var activeSheet: ActiveDetailSheet?
    @State private var pendingCropPayload: DetailCropPayload?
    @State private var showSingleDeleteConfirm = false
    @State private var selectedTrackIdx = 0
    @State private var selectedVariantIdx = 0
    @State private var sessionItemIDs: [String] = []
    @State private var bgmExtractTask: Task<Void, Never>?
    @State private var frameCaptureTask: Task<Void, Never>?
    @State private var cropPrepTask: Task<Void, Never>?

    private enum ActiveDetailSheet: Identifiable {
        case info(VaultItem), capturedFrame(CapturedFramePayload), crop(DetailCropPayload)
        var id: String {
            switch self {
            case .info(let i): return "info-\(i.id)"
            case .capturedFrame(let p): return "frame-\(p.id.uuidString)"
            case .crop(let p): return "crop-\(p.id.uuidString)"
            }
        }
    }

    private struct CapturedFramePayload: Identifiable { let id = UUID(); let image: UIImage; let timestampSeconds: Double; let item: VaultItem }
    private struct DetailCropPayload: Identifiable {
        let id = UUID(); let image: UIImage; let titleText: String; let isTransparent: Bool
        let contentRating: String?; let nativePixelSizeOverride: CGSize?; let fullResImageProvider: (() async -> UIImage?)?
    }

    private func computeResolvedItems() -> [VaultItem] {
        guard !sessionItemIDs.isEmpty else { return allItems }
        let live = Dictionary(uniqueKeysWithValues: vault.items.map { ($0.id, $0) })
        let fallback = Dictionary(uniqueKeysWithValues: allItems.map { ($0.id, $0) })
        let mapped = sessionItemIDs.compactMap { live[$0] ?? fallback[$0] }
        return mapped.isEmpty ? allItems : mapped
    }

    private func activeMediaURL(for item: VaultItem) -> URL {
        vault.mediaURL(for: item, variantIndex: item.id == currentID ? selectedVariantIdx : 0)
    }

    private func cancelInFlightWork() {
        bgmExtractTask?.cancel(); bgmExtractTask = nil; isExtractingBGM = false
        frameCaptureTask?.cancel(); frameCaptureTask = nil; isCapturingFrame = false
        cropPrepTask?.cancel(); cropPrepTask = nil; isPreparingCrop = false
    }

    var body: some View {
        let pages = computeResolvedItems()
        let activeIdx = pages.firstIndex(where: { $0.id == currentID }) ?? 0
        let currentItem = pages.indices.contains(activeIdx) ? pages[activeIdx] : pages.first
        let usesLight = currentItem?.isTransparentCutout == true && backdrop == .light
        let chromeFG: Color = usesLight ? Color(hex: "#18181B") : .white
        let chromeFill: Color = usesLight ? Color.black.opacity(0.08) : Color.white.opacity(0.14)

        LightboxScaffold(isCleanImmersive: $isCleanImmersive, fillMode: fillMode, isZoomed: isCurrentPageZoomed, usesLightChrome: usesLight, onClose: onClose) {
            if currentItem?.isTransparentCutout == true {
                switch backdrop {
                case .checker: CheckerboardView(squareSize: 18)
                case .dark: Color(red: 0.06, green: 0.06, blue: 0.08)
                case .light: Color.white
                }
            } else { Color(red: 0.05, green: 0.05, blue: 0.07) }
        } pages: {
            TabView(selection: $currentID) {
                ForEach(Array(pages.enumerated()), id: \.element.id) { idx, item in
                    ZoomableMediaPage(
                        item: item, mediaURL: activeMediaURL(for: item), thumbURL: vault.thumbURL(for: item),
                        fallbackVideoURL: vault.galleryPreviewVideoURL(for: item), thumbRevision: vault.thumbRevision,
                        muted: isMuted, isPlaying: videoPlaying && !isClosing && item.id == currentID,
                        isCurrentPage: item.id == currentID, pageDistance: abs(idx - activeIdx), playbackSpeed: videoSpeed,
                        fillMode: fillMode, seekRequestSeconds: item.id == currentID ? $videoSeekRequest : .constant(nil),
                        isZoomed: $isCurrentPageZoomed,
                        onTimeUpdate: { cur, dur in
                            if item.id == currentID && !isScrubbingVideo { videoClock.record(current: cur, duration: dur) }
                        }
                    )
                    .ignoresSafeArea(.all).tag(item.id)
                }
            }
            .tabViewStyle(.page(indexDisplayMode: .never))
            .onChange(of: currentID) { newID in
                cancelInFlightWork(); isCurrentPageZoomed = false
                let nextItem = pages.first(where: { $0.id == newID })
                videoClock.reset(duration: nextItem?.durationSeconds ?? 0)
                videoPlaying = true; selectedTrackIdx = 0; selectedVariantIdx = 0
                if !isMuted && nextItem?.mediaType == .video && musicPlayer.isPlaying { musicPlayer.pausePlayback() }
                onCurrentIDChanged?(newID)
            }
        } topBar: {
            if let item = currentItem {
                LightboxTopBar(title: item.title, chromeForeground: chromeFG, chromePillFill: chromeFill, fillMode: $fillMode, accentColor: vault.accentColor, onClose: onClose) {
                    EmptyView()
                } subtitle: {
                    HStack(spacing: 6) {
                        if let res = item.resolutionText { Text(res) }
                        Text(formatFileSize(item.fileSize))
                        if item.allMediaFileNames.count > 1 { Text("\(item.allMediaFileNames.count) 张差分") }
                        if item.supportsLayerStudio { Text("✦ 可拆图层") }
                    }
                } trailingControls: {
                    if item.isTransparentCutout && hSizeClass == .regular {
                        WallPullSegmentedPill(options: StudioBackdrop.allCases, selection: $backdrop, label: \.rawValue, height: 36, lightOnDarkBackdrop: !usesLight)
                    } else if item.isTransparentCutout {
                        Menu {
                            ForEach(StudioBackdrop.allCases) { opt in
                                Button { backdrop = opt } label: { Label(opt.rawValue, systemImage: backdrop == opt ? "checkmark" : "square") }
                            }
                        } label: {
                            Image(systemName: "square.grid.2x2").font(.system(size: 14, weight: .semibold)).foregroundStyle(chromeFG)
                                .frame(width: 38, height: 38).background(chromeFill, in: Circle())
                        }
                        .accessibilityLabel("切换透明背景底色")
                    }
                    PulseHeartButton(isFavorite: item.isFavorite) { vault.toggleFavorite(item) }.scaleEffect(1.22).frame(width: 38, height: 38)
                    UIKitSharePopoverButton(buildSources: {
                        let suffix = item.allMediaFileNames.count > 1 ? "_\(selectedVariantIdx + 1)" : ""
                        return [(url: activeMediaURL(for: item), suggestedName: "\(item.title)\(suffix)")]
                    }) {
                        Image(systemName: "square.and.arrow.up").font(.system(size: 15, weight: .semibold)).foregroundStyle(chromeFG)
                            .frame(width: 38, height: 38).background(chromeFill, in: Circle())
                    }
                    .accessibilityLabel("分享或导出")
                }
            }
        } bottomHUD: {
            if let item = currentItem {
                VStack(spacing: 10) {
                    if item.mediaType == .video {
                        LightboxVideoBar(
                            clock: videoClock, fallbackDuration: item.durationSeconds ?? 1,
                            isPlaying: $videoPlaying, speed: $videoSpeed, isMuted: $isMuted, isScrubbing: $isScrubbingVideo,
                            accentColor: vault.accentColor, chromeForeground: chromeFG, chromePillFill: chromeFill,
                            onSeek: { videoSeekRequest = $0 }, onUnmutePauseRadio: { if musicPlayer.isPlaying { musicPlayer.pausePlayback() } }
                        ) {
                            if item.hasEmbeddedAudio == true {
                                WallPullPillButton(title: "提取 BGM", systemImage: "music.note", fontSize: 11.5, foreground: chromeFG, fill: chromeFill, hPad: 10, height: 28, isBusy: isExtractingBGM) {
                                    bgmExtractTask?.cancel(); bgmExtractTask = Task { await extractAndShareVideoBGM(for: item) }
                                }.disabled(isExtractingBGM)
                            }
                            WallPullPillButton(title: "截帧", systemImage: "camera.fill", fontSize: 11.5, foreground: chromeFG, fill: chromeFill, hPad: 10, height: 28, isBusy: isCapturingFrame) {
                                frameCaptureTask?.cancel(); frameCaptureTask = Task { await captureCurrentVideoFrame(for: item) }
                            }.disabled(isCapturingFrame)
                        }
                    }
                    if !(item.audioTracks ?? []).isEmpty { musicStripBar(item: item, pages: pages, chromeFG: chromeFG, chromeFill: chromeFill) }
                    if item.allMediaFileNames.count > 1 {
                        LightboxVariantBar(count: item.allMediaFileNames.count, selectedIndex: $selectedVariantIdx, accentColor: vault.accentColor, chromeForeground: chromeFG, chromePillFill: chromeFill)
                    }
                    bottomDock(item: item, chromeFG: chromeFG, chromeFill: chromeFill)
                }
            }
        }
        .background(
            PeerSendDialogHost(
                localSend: localSend, vault: vault, isPresented: $showPeerPicker,
                targets: currentItem.map { [$0] } ?? [],
                overrideMediaURLs: currentItem.map { [$0.id: activeMediaURL(for: $0)] } ?? [:]
            )
        )
        .onAppear {
            if sessionItemIDs.isEmpty { sessionItemIDs = allItems.map(\.id) }
            if videoClock.durationSeconds <= 0 { videoClock.durationSeconds = currentItem?.durationSeconds ?? 0 }
            if !isMuted && currentItem?.mediaType == .video && musicPlayer.isPlaying { musicPlayer.pausePlayback() }
        }
        .onDisappear { cancelInFlightWork() }
        .sheet(item: $activeSheet, onDismiss: {
            if let nextCrop = pendingCropPayload { pendingCropPayload = nil; DispatchQueue.main.async { activeSheet = .crop(nextCrop) } }
        }) { sheet in
            switch sheet {
            case .info(let item): DetailInfoSheet(item: item).preferredColorScheme(vault.appearanceMode.colorScheme)
            case .capturedFrame(let p):
                VideoFramePreviewSheetView(
                    image: p.image, titleText: p.item.title, timestampSeconds: p.timestampSeconds, contentRating: p.item.contentRating,
                    vault: vault, localSend: localSend,
                    onOpenCrop: {
                        pendingCropPayload = DetailCropPayload(image: $0, titleText: "\(p.item.title) · 截帧", isTransparent: false, contentRating: p.item.contentRating, nativePixelSizeOverride: nil, fullResImageProvider: nil)
                        activeSheet = nil
                    }, onClose: { activeSheet = nil }
                )
            case .crop(let p):
                ImageCropSheetView(
                    sourceImage: p.image, titleText: p.titleText, isTransparent: p.isTransparent, contentRating: p.contentRating,
                    nativePixelSizeOverride: p.nativePixelSizeOverride, fullResImageProvider: p.fullResImageProvider,
                    vault: vault, localSend: localSend, onClose: { activeSheet = nil }
                )
            }
        }
        .alert("确认删除此壁纸？", isPresented: $showSingleDeleteConfirm) {
            Button("取消", role: .cancel) {}
            Button("确认删除", role: .destructive) {
                guard let item = currentItem else { return }
                let curIdx = pages.firstIndex(where: { $0.id == item.id })
                let remaining = pages.filter { $0.id != item.id }
                let nextID = curIdx.flatMap { remaining.isEmpty ? nil : remaining[min($0, remaining.count - 1)].id } ?? remaining.first?.id
                sessionItemIDs.removeAll { $0 == item.id }; vault.deleteItems(ids: [item.id])
                if let nextID { currentID = nextID } else { onClose() }
            }
        } message: {
            Text("将从 iPad 本地离线库中移除「\(currentItem?.title ?? "")」，该操作无法撤销。")
        }
    }

    @ViewBuilder
    private func musicStripBar(item: VaultItem, pages: [VaultItem], chromeFG: Color, chromeFill: Color) -> some View {
        let tracks = item.audioTracks ?? []
        let safeIdx = max(0, min(selectedTrackIdx, max(0, tracks.count - 1)))
        if let currentTrack = tracks.indices.contains(safeIdx) ? tracks[safeIdx] : tracks.first {
            let isThis = musicPlayer.activeItem?.id == item.id && musicPlayer.activeTrack?.id == currentTrack.id
            let isThisPlaying = isThis && musicPlayer.isPlaying
            HStack(spacing: 10) {
                WallPullCircleButton(systemName: isThisPlaying ? "pause.fill" : "play.fill", size: 30, iconSize: 13, foreground: .white, fill: vault.accentColor) {
                    if item.mediaType == .video && (!isThis || !isThisPlaying) { isMuted = true }
                    if isThis { musicPlayer.togglePlayPause() } else { musicPlayer.play(item: item, trackIndex: safeIdx, pool: pages, vault: vault) }
                }
                Image(systemName: "music.note").font(.system(size: 13, weight: .bold)).foregroundStyle(vault.accentColor)
                Text(currentTrack.title).font(.system(size: 13, weight: .semibold, design: .rounded)).foregroundStyle(chromeFG).lineLimit(1).frame(maxWidth: 180, alignment: .leading)
                if tracks.count > 1 {
                    Button {
                        selectedTrackIdx = (safeIdx + 1) % tracks.count
                        if item.mediaType == .video { isMuted = true }
                        musicPlayer.play(item: item, trackIndex: selectedTrackIdx, pool: pages, vault: vault)
                    } label: {
                        Text("曲目 \(safeIdx + 1)/\(tracks.count)").font(.system(size: 11, weight: .semibold)).wallPullPill(foreground: chromeFG, fill: chromeFill, hPad: 8, vPad: 4)
                    }.buttonStyle(.plain)
                }
                if isThis { MusicClockText(clock: musicPlayer.clock).font(.system(size: 11, design: .monospaced)).foregroundStyle(chromeFG.opacity(0.75)) }
                WallPullCircleButton(systemName: musicPlayer.isLoopingSingle ? "repeat.1" : "repeat", size: 28, iconSize: 12, foreground: musicPlayer.isLoopingSingle ? vault.accentColor : chromeFG, fill: chromeFill) {
                    musicPlayer.toggleLoopMode()
                }
                UIKitSharePopoverButton(buildSources: {
                    let pairs = tracks.map { (url: vault.audioURL(for: $0), suggestedName: "\(item.title) - \($0.title)") }
                    return pairs.count > 1 ? pairs : [pairs[safeIdx]]
                }) {
                    Label(tracks.count > 1 ? "导出全部 BGM" : "导出 BGM", systemImage: "square.and.arrow.down")
                        .font(.system(size: 11.5, weight: .semibold)).wallPullPill(foreground: chromeFG, fill: chromeFill, hPad: 9, vPad: 5)
                }
            }
            .wallPullCenteredDock(border: chromeFG.opacity(0.12), hPad: 12, vPad: 7)
        }
    }

    private func bottomDock(item: VaultItem, chromeFG: Color, chromeFill: Color) -> some View {
        HStack(spacing: 10) {
            if item.mediaType == .image {
                WallPullPillButton(title: "复制原图（贴微信）", systemImage: "doc.on.doc.fill", foreground: .white, fill: vault.accentColor, hPad: 16, vPad: 10) {
                    vault.copyLosslessToClipboard(item: item, variantIndex: selectedVariantIdx)
                }
                WallPullPillButton(title: "存入相册", systemImage: "square.and.arrow.down.fill", foreground: chromeFG, fill: chromeFill, vPad: 10) {
                    let url = activeMediaURL(for: item); Task { await vault.saveMediaURLToPhotos(url, isVideo: false) }
                }
                WallPullPillButton(title: isPreparingCrop ? "载入中…" : "比例裁切", systemImage: "crop", foreground: chromeFG, fill: chromeFill, vPad: 10, isBusy: isPreparingCrop) {
                    guard !isPreparingCrop else { return }
                    cropPrepTask?.cancel(); cropPrepTask = Task { await prepareCropSheet(for: item) }
                }.disabled(isPreparingCrop)
            } else {
                WallPullPillButton(title: "存入相册", systemImage: "square.and.arrow.down.fill", foreground: .white, fill: vault.accentColor, hPad: 16, vPad: 10) {
                    Task { await vault.saveToPhotos(items: [item]) }
                }
            }
            if item.supportsLayerStudio {
                WallPullPillButton(title: "透视拆图", systemImage: "square.3.layers.3d", foreground: chromeFG, fill: chromeFill, vPad: 10) { onOpenStudio(item) }
            }
            WallPullPillButton(title: "发到设备", systemImage: "paperplane.fill", foreground: chromeFG, fill: chromeFill, vPad: 10) {
                if localSend.peers.isEmpty { Task { await localSend.scanNetwork() } }; showPeerPicker = true
            }
            WallPullCircleButton(systemName: "info.circle", size: 38, iconSize: 15, weight: .semibold, foreground: chromeFG, fill: chromeFill) { activeSheet = .info(item) }
            WallPullCircleButton(systemName: "trash", size: 38, iconSize: 14, weight: .semibold, foreground: .red, fill: chromeFill) { showSingleDeleteConfirm = true }
        }
        .wallPullCenteredDock(border: chromeFG.opacity(0.14), hPad: 8, vPad: 8, outerHPad: 16)
    }

    private func prepareCropSheet(for item: VaultItem) async {
        isPreparingCrop = true; defer { isPreparingCrop = false }
        let targetURL = activeMediaURL(for: item)
        let loaded = await Task.detached(priority: .userInitiated) { () -> (UIImage, CGSize)? in
            ImagePipeline.loadPreviewAndPixelSize(from: targetURL, maxPixelSize: 2048)
                ?? UIImage(contentsOfFile: targetURL.path).flatMap { img in img.cgImage.map { (img, CGSize(width: $0.width, height: $0.height)) } }
        }.value
        guard !Task.isCancelled else { return }
        guard let (previewImg, fullPixelSize) = loaded else { vault.showToast("未能读取图片原文件", isError: true); return }
        activeSheet = .crop(DetailCropPayload(
            image: previewImg, titleText: item.title, isTransparent: item.isTransparentCutout,
            contentRating: item.contentRating, nativePixelSizeOverride: fullPixelSize,
            fullResImageProvider: { await Task.detached(priority: .userInitiated) { ImagePipeline.loadFullResUpOriented(from: targetURL) }.value }
        ))
    }

    private func captureCurrentVideoFrame(for item: VaultItem) async {
        guard !isCapturingFrame else { return }
        isCapturingFrame = true; defer { isCapturingFrame = false }
        let targetURL = activeMediaURL(for: item), sec = videoClock.currentSeconds
        do {
            let img = try await VideoFrameCaptureHelper.captureFrame(from: targetURL, atSeconds: sec)
            guard !Task.isCancelled else { return }
            activeSheet = .capturedFrame(CapturedFramePayload(image: img, timestampSeconds: sec, item: item))
        } catch { if !Task.isCancelled { vault.showToast(error.localizedDescription, isError: true) } }
    }

    private func extractAndShareVideoBGM(for item: VaultItem) async {
        guard !isExtractingBGM else { return }
        let srcURL = activeMediaURL(for: item)
        guard FileManager.default.fileExists(atPath: srcURL.path) else { vault.showToast("视频原文件不存在", isError: true); return }
        isExtractingBGM = true; defer { isExtractingBGM = false }

        let safeTitle = (item.title.nilIfBlank ?? "WallPull").replacingOccurrences(of: "/", with: "-").replacingOccurrences(of: ":", with: "-")
        let shareDir = FileManager.default.temporaryDirectory.appendingPathComponent("WallPullShare/\(UUID().uuidString)", isDirectory: true)
        try? FileManager.default.createDirectory(at: shareDir, withIntermediateDirectories: true)
        let outURL = shareDir.appendingPathComponent("\(safeTitle) - BGM.m4a")

        let prep = await Task.detached(priority: .userInitiated) { () -> (AVAssetExportSession?, String?) in
            let asset = AVURLAsset(url: srcURL)
            guard let srcTrack = asset.tracks(withMediaType: .audio).first else { return (nil, "该视频未检测到可提取的音轨") }
            let comp = AVMutableComposition()
            guard let track = comp.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid) else { return (nil, "无法初始化音频导出轨道") }
            let validDur = srcTrack.timeRange.duration.isValid && srcTrack.timeRange.duration.seconds > 0
            do { try track.insertTimeRange(validDur ? srcTrack.timeRange : CMTimeRange(start: .zero, duration: asset.duration), of: srcTrack, at: .zero) }
            catch { return (nil, "读取视频音轨失败：\(error.localizedDescription)") }
            guard let session = AVAssetExportSession(asset: comp, presetName: AVAssetExportPresetAppleM4A) else { return (nil, "当前设备不支持 M4A 音频导出") }
            session.outputURL = outURL; session.outputFileType = .m4a; session.shouldOptimizeForNetworkUse = true
            return (session, nil)
        }.value

        if Task.isCancelled { try? FileManager.default.removeItem(at: shareDir); return }
        guard let exporter = prep.0 else { try? FileManager.default.removeItem(at: shareDir); vault.showToast(prep.1 ?? "提取 BGM 失败", isError: true); return }
        await withTaskCancellationHandler {
            await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in exporter.exportAsynchronously { c.resume() } }
        } onCancel: { exporter.cancelExport() }

        guard !Task.isCancelled else { try? FileManager.default.removeItem(at: shareDir); return }
        if exporter.status == .completed && FileManager.default.fileExists(atPath: outURL.path) {
            Haptics.notify(.success); WallPullShareHelper.presentShareSheet(items: [outURL])
        } else { try? FileManager.default.removeItem(at: shareDir); vault.showToast("提取 BGM 失败：\(exporter.error?.localizedDescription ?? "导出被取消")", isError: true) }
    }
}

private struct DetailInfoSheet: View {
    let item: VaultItem
    @Environment(\.dismiss) private var dismiss
    private func row(_ k: String, _ v: String) -> some View { HStack(spacing: 12) { Text(k).foregroundStyle(.secondary); Spacer(); Text(v).multilineTextAlignment(.trailing) } }
    var body: some View {
        let trackCount = item.audioTracks?.count ?? 0
        NavigationView {
            List {
                Section("壁纸规格") {
                    row("名称", item.title)
                    row("媒体类型", item.mediaType == .video ? "动态视频壁纸" : (item.isTransparentCutout ? "透明立绘" : "高清原画"))
                    row("内容分级", item.contentRatingLabel)
                    if let res = item.resolutionText { row("分辨率", res) }
                    if let dur = item.durationText { row("时长", dur) }
                    if item.allMediaFileNames.count > 1 { row("多张原画差分", "共 \(item.allMediaFileNames.count) 张") }
                    row("原文件体积", formatFileSize(item.fileSize))
                    row("存储格式", item.fileName.lowerPathExt.uppercased())
                }
                Section("扩展能力与来源") {
                    row("来源设备", item.sourceDevice)
                    row("入库时间", item.addedAt.formatted(date: .abbreviated, time: .shortened))
                    row("2D 透视拆图", item.supportsLayerStudio ? "已支持（可离线拆图）" : "未检测到")
                    row("背景配乐", item.hasMusic ? (trackCount > 0 ? "\(trackCount) 首独立音轨" : "视频内嵌原声") : "无")
                }
            }
            .navigationTitle("壁纸详情").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("完成") { dismiss() } } }
        }.navigationViewStyle(.stack)
    }
}

private struct ZoomableMediaPage: View {
    let item: VaultItem; let mediaURL: URL; let thumbURL: URL?; let fallbackVideoURL: URL
    let thumbRevision: Int; let muted, isPlaying, isCurrentPage: Bool; let pageDistance: Int
    let playbackSpeed: Float; let fillMode: Bool
    @Binding var seekRequestSeconds: Double?; @Binding var isZoomed: Bool
    let onTimeUpdate: (Double, Double) -> Void

    @State private var fullImage: UIImage?; @State private var fullImageResolution = 0; @State private var loadedMediaPath = ""; @State private var posterImage: UIImage?
    @State private var loadFailed = false; @State private var retryNonce = 0

    var body: some View {
        GeometryReader { geo in
            ZStack {
                if item.mediaType == .video {
                    if let posterImage {
                        Image(uiImage: posterImage).resizable().aspectRatio(contentMode: fillMode ? .fill : .fit)
                            .frame(width: geo.size.width, height: geo.size.height).clipped()
                    }
                    InlineLoopVideoView(
                        url: mediaURL, fallbackURL: fallbackVideoURL == mediaURL ? nil : fallbackVideoURL,
                        muted: muted, isPlaying: isPlaying, isCurrentPage: isCurrentPage, playbackSpeed: playbackSpeed,
                        fillMode: fillMode, seekRequestSeconds: $seekRequestSeconds, onTimeUpdate: onTimeUpdate
                    ).frame(width: geo.size.width, height: geo.size.height)
                } else if let fullImage {
                    ZoomableScrollImageView(image: fullImage, isZoomed: $isZoomed, fillMode: fillMode, isCurrentPage: isCurrentPage)
                        .frame(width: geo.size.width, height: geo.size.height)
                } else if loadFailed {
                    VStack(spacing: 10) {
                        Image(systemName: "exclamationmark.triangle.fill").font(.system(size: 28, weight: .semibold)).foregroundStyle(.orange)
                        Text("原图读取失败，文件可能已损坏或缺失").font(.system(size: 13.5, weight: .semibold)).foregroundStyle(.white)
                        Button { loadFailed = false; retryNonce += 1 } label: {
                            Label("重试加载", systemImage: "arrow.clockwise").font(.system(size: 12.5, weight: .semibold))
                                .wallPullPill(foreground: .white, fill: Color.white.opacity(0.18), hPad: 14, height: 32)
                        }.buttonStyle(.plain)
                    }
                    .padding(.horizontal, 20).padding(.vertical, 16)
                    .background(Color.black.opacity(0.65), in: RoundedRectangle(cornerRadius: 16, style: .continuous))
                } else { ProgressView().tint(.white) }
            }
        }
        .ignoresSafeArea(.all)
        .task(id: "\(mediaURL.path)#\(thumbRevision)#\(min(pageDistance, 2))#\(retryNonce)") {
            if item.mediaType == .video {
                guard pageDistance <= 1, let posterURL = thumbURL else { if pageDistance > 1 { posterImage = nil }; return }
                let hdKey = RetinaThumbnailCache.cacheKey(url: posterURL, revision: thumbRevision, maxPixelSize: 2048)
                if let cached = RetinaThumbnailCache.shared.image(forKey: hdKey) { posterImage = cached; return }
                if posterImage == nil, let quick = RetinaThumbnailCache.shared.image(forKey: RetinaThumbnailCache.cacheKey(url: posterURL, revision: thumbRevision, maxPixelSize: 720)) { posterImage = quick }
                guard isCurrentPage, let loaded = await Task.detached(priority: .userInitiated, operation: { ImagePipeline.downsample(url: posterURL, maxPixelSize: 2048, prepareForDisplay: true) }).value, !Task.isCancelled else { return }
                RetinaThumbnailCache.shared.setImage(loaded, forKey: hdKey); posterImage = loaded
            } else {
                if pageDistance > 1 { fullImage = nil; fullImageResolution = 0; loadedMediaPath = ""; loadFailed = false; return }
                let targetPx = pageDistance == 0 ? 4096 : 1024
                if loadedMediaPath == mediaURL.path && fullImage != nil && fullImageResolution >= targetPx { return }
                loadFailed = false
                if loadedMediaPath != mediaURL.path { fullImage = nil; fullImageResolution = 0 }
                if fullImage == nil, let tURL = thumbURL, mediaURL.lastPathComponent == item.fileName,
                   let quick = RetinaThumbnailCache.shared.image(forKey: RetinaThumbnailCache.cacheKey(url: tURL, revision: thumbRevision, maxPixelSize: 720)) {
                    fullImage = quick; fullImageResolution = 720
                }
                let loaded = await Task.detached(priority: .userInitiated) { ImagePipeline.downsample(url: mediaURL, maxPixelSize: targetPx, prepareForDisplay: true) }.value
                guard !Task.isCancelled else { return }
                if let loaded { fullImage = loaded; fullImageResolution = targetPx; loadedMediaPath = mediaURL.path; loadFailed = false }
                else if fullImage == nil { fullImageResolution = 0; loadedMediaPath = ""; loadFailed = true }
            }
        }
    }
}
