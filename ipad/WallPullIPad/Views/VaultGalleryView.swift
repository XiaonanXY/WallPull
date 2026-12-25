import SwiftUI
import UniformTypeIdentifiers

// MARK: - Isolated Sub-Observers (prevent LAN scans / music playback from re-rendering the gallery grid)
private struct HeaderMusicRadioButton: View {
    @ObservedObject var musicPlayer: MusicPlayerManager
    let vault: LocalVaultStore; let accentColor: Color; let colorScheme: ColorScheme
    let poolProvider: () -> [VaultItem]

    var body: some View {
        WallPullCircleButton(
            systemName: musicPlayer.isPlaying ? "waveform" : "music.note", size: 30, iconSize: 14, weight: .semibold,
            foreground: musicPlayer.activeTrack != nil ? .white : .primary,
            fill: musicPlayer.activeTrack != nil ? accentColor : WallPullPalette.elevatedPill(colorScheme),
            accessibilityLabelText: musicPlayer.activeTrack != nil ? (musicPlayer.isPlaying ? "暂停壁纸电台" : "继续壁纸电台") : "播放壁纸配乐电台",
            expandHorizontalHitArea: false
        ) {
            if musicPlayer.activeTrack != nil { musicPlayer.togglePlayPause() }
            else {
                let pool = poolProvider()
                musicPlayer.playAllAvailable(from: pool.contains(where: \.hasMusic) ? pool : (vault.categoryFilter == .all ? vault.items : pool), vault: vault)
            }
        }
    }
}

private struct HeaderPeerStatusPill: View {
    @ObservedObject var localSend: LocalSendService
    let disconnectedLabel: String; let colorScheme: ColorScheme; let onTap: () -> Void
    var body: some View {
        Button(action: onTap) {
            HStack(spacing: 6) {
                Circle().fill(localSend.primaryPCPeer == nil ? Color.orange : Color.green).frame(width: 7, height: 7)
                Text(localSend.primaryPCPeer?.alias ?? disconnectedLabel).font(.system(size: 12.5, weight: .semibold)).foregroundStyle(.primary).lineLimit(1)
            }
            .wallPullPill(fill: WallPullPalette.elevatedPill(colorScheme), hPad: 11, height: 30)
        }
        .buttonStyle(StickerPressButtonStyle())
    }
}

private struct EmptyStatePeerConnectButton: View {
    @ObservedObject var localSend: LocalSendService
    let accentColor: Color; let onTap: () -> Void
    var body: some View {
        Button(action: onTap) {
            Label(localSend.primaryPCPeer.map { "从「\($0.alias)」挑壁纸入库" } ?? "连接电脑 / 跨端传输", systemImage: "desktopcomputer").font(.system(size: 14, weight: .semibold))
        }
        .buttonStyle(.borderedProminent).tint(accentColor)
    }
}

private struct GalleryBottomSpacer: View {
    @ObservedObject var musicPlayer: MusicPlayerManager
    let isSelecting, hasSelection: Bool
    var body: some View {
        let hasMusic = musicPlayer.activeTrack != nil
        Color.clear.frame(height: (hasMusic && isSelecting && hasSelection) ? 162 : ((isSelecting || hasMusic) ? 102 : 34))
    }
}

private struct ThemeToggleSpinIcon: View {
    let isDark: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var shownDark: Bool

    init(isDark: Bool) {
        self.isDark = isDark
        _shownDark = State(initialValue: isDark)
    }

    var body: some View {
        ZStack {
            Image(systemName: "sun.max.fill")
                .font(.system(size: 13.5, weight: .semibold))
                .opacity(shownDark ? 1 : 0)
                .rotationEffect(.degrees(shownDark ? 0 : -90))
                .scaleEffect(shownDark ? 1 : 0.78)
            Image(systemName: "moon.stars.fill")
                .font(.system(size: 13.5, weight: .semibold))
                .opacity(shownDark ? 0 : 1)
                .rotationEffect(.degrees(shownDark ? 90 : 0))
                .scaleEffect(shownDark ? 0.78 : 1)
        }
        .onChange(of: isDark) { next in
            if reduceMotion { shownDark = next }
            else { withAnimation(.spring(response: 0.36, dampingFraction: 0.82)) { shownDark = next } }
        }
    }
}

private struct PairingPromptWatcher: View {
    @ObservedObject var localSend: LocalSendService
    let vault: LocalVaultStore; @Binding var showLocalSendSheet: Bool; let isFullscreenModalOpen: Bool
    var body: some View {
        Color.clear.frame(width: 0, height: 0).onChange(of: localSend.pairingRequiredPeer?.fingerprint) { fp in
            guard fp != nil && !showLocalSendSheet else { return }
            if !isFullscreenModalOpen { showLocalSendSheet = true }
            else { vault.showToast("电脑端连接需要重新配对，请关闭当前预览后在「跨端互联」完成配对", isError: true) }
        }
    }
}

// MARK: - Main Vault Gallery View (observes ONLY LocalVaultStore)
struct VaultGalleryView: View {
    @ObservedObject var vault: LocalVaultStore
    let localSend: LocalSendService
    let musicPlayer: MusicPlayerManager

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.horizontalSizeClass) private var hSizeClass
    @EnvironmentObject private var i18n: WallPullI18n

    @State private var showFilterPopover = false
    @State private var showLanguagePopover = false
    @State private var showLocalSendSheet = false
    @State private var showSettingsSheet = false
    @State private var showDuplicateModal = false
    @State private var showPhotoLibrarySheet = false
    @State private var showFilesImporter = false
    @State private var selectedItemForDetail: VaultItem?
    @State private var detailOriginRect: CGRect?
    @State private var detailCoverImage: UIImage?
    @State private var isClosingDetail = false
    @State private var frameTracker = CardFrameTracker()
    @State private var studioItem: VaultItem?
    @State private var isSelecting = false
    @State private var isSpringDragMode = false
    @State private var selectedIDs: Set<String> = []
    @State private var pendingSendItems: [VaultItem]?
    @State private var showPeerActionSheet = false
    @State private var pinchBaselineColumns: Int?
    @State private var pendingSingleDeleteItem: VaultItem?
    @State private var catalogFrameTracker = CardFrameTracker()
    @State private var catalogPreviewSession: PCCatalogPreviewSession?
    @State private var catalogPreviewOriginRect: CGRect?
    @State private var catalogPreviewCover: UIImage?
    @State private var isClosingCatalogPreview = false
    @State private var galleryViewportWidth: CGFloat = 0
    @State private var themeToggleAnchorView: UIView?

    private var effectiveScheme: ColorScheme { vault.appearanceMode.colorScheme ?? colorScheme }
    private var isFullscreenModalOpen: Bool { selectedItemForDetail != nil || studioItem != nil || catalogPreviewSession != nil }

    private func toggleSelection(_ id: String, enterMode: Bool = false) {
        if enterMode && !isSelecting { isSelecting = true }
        if selectedIDs.contains(id) { selectedIDs.remove(id) } else { selectedIDs.insert(id) }
        Haptics.impact(.light)
    }

    private func openSendDialog(for targets: [VaultItem]) {
        pendingSendItems = targets
        if localSend.peers.isEmpty { Task { await localSend.scanNetwork() } }
        showPeerActionSheet = true
    }

    private func thumbCover(for item: VaultItem) -> UIImage? {
        RetinaThumbnailCache.shared.image(forKey: RetinaThumbnailCache.cacheKey(url: vault.thumbURL(for: item) ?? vault.mediaURL(for: item), revision: vault.thumbRevision, maxPixelSize: 720))
    }

    private func importPickedFiles(_ entries: [(url: URL, name: String)], sourceDevice: String, securityScoped: Bool, removeAfter: Bool) {
        Task {
            var imported = 0
            for (idx, e) in entries.enumerated() {
                let accessed = securityScoped && e.url.startAccessingSecurityScopedResource()
                defer { if accessed { e.url.stopAccessingSecurityScopedResource() }; if removeAfter { try? FileManager.default.removeItem(at: e.url) } }
                if await vault.importFile(from: e.url, suggestedFileName: e.name, sourceDevice: sourceDevice, batchIndex: removeAfter ? idx : nil, batchTotal: removeAfter ? entries.count : 1) != nil { imported += 1 }
            }
            if imported > 0 { vault.showToast("已导入 \(imported) 项到离线壁纸库") }
        }
    }

    private func computeColumns(for filtered: [VaultItem]) -> [[VaultItem]] {
        if vault.cardAspectMode == .adaptive { return vault.cachedWaterfallColumns }
        guard !filtered.isEmpty else { return [] }
        let gap: CGFloat = 18
        let minTileW: CGFloat = [2: 240, 3: 185, 4: 160, 5: 140][vault.columnsCount] ?? 122
        let colCount = vault.cardAspectMode == .square
            ? max(2, Int(((galleryViewportWidth > 0 ? galleryViewportWidth : max(320, (activeKeyWindow()?.bounds.width ?? 1024) - 36)) + gap) / (minTileW + gap)))
            : max(2, min(6, vault.columnsCount))
        var cols = Array(repeating: [VaultItem](), count: colCount)
        for (idx, item) in filtered.enumerated() { cols[idx % colCount].append(item) }
        return cols
    }

    var body: some View {
        let filtered = vault.filteredItems
        let hasBatch = isSelecting && !selectedIDs.isEmpty
        let feedbackPad: CGFloat = (hasBatch && !showLocalSendSheet && !showSettingsSheet) ? 86 : 20

        ZStack(alignment: .bottom) {
            WallPullPalette.canvas(effectiveScheme).ignoresSafeArea()
            VStack(spacing: 0) {
                headerToolbar(filtered: filtered)
                if filtered.isEmpty { emptyStateView } else { galleryGrid(filtered: filtered) }
            }
            .ignoresSafeArea(.keyboard, edges: .bottom)

            if hasBatch {
                batchActionDock(filtered: filtered).padding(.bottom, 18).transition(.move(edge: .bottom).combined(with: .opacity))
            }
            if showLocalSendSheet {
                WallPullCenteredModal(maxWidth: 960, maxHeight: 748, onDismiss: { showLocalSendSheet = false }) { closeModal in
                    LocalSendSheetView(
                        vault: vault, localSend: localSend, catalogFrameTracker: catalogFrameTracker,
                        onOpenCatalogPreview: { item, list, peer, rect, cover in
                            if item.isVideo && musicPlayer.isPlaying { musicPlayer.pausePlayback() }
                            catalogPreviewOriginRect = rect; catalogPreviewCover = cover; isClosingCatalogPreview = false
                            catalogPreviewSession = PCCatalogPreviewSession(id: item.id, catalogList: list, peer: peer)
                        }, onClose: closeModal
                    )
                }.zIndex(40)
            }
            if showSettingsSheet {
                WallPullCenteredModal(maxWidth: 740, maxHeight: 632, onDismiss: { showSettingsSheet = false }) { closeModal in
                    SettingsSheetView(vault: vault, onClose: closeModal)
                }.zIndex(45)
            }
            if showDuplicateModal {
                WallPullCenteredModal(maxWidth: 920, maxHeight: 720, onDismiss: { showDuplicateModal = false }) { DuplicateInspectorView(vault: vault, onClose: $0) }.zIndex(48)
            }
            PairingPromptWatcher(localSend: localSend, vault: vault, showLocalSendSheet: $showLocalSendSheet, isFullscreenModalOpen: isFullscreenModalOpen)
            PeerSendDialogHost(localSend: localSend, vault: vault, isPresented: $showPeerActionSheet, targets: pendingSendItems ?? [])
        }
        .overlay(
            Group {
                if let detailItem = selectedItemForDetail {
                    DetailFlipModalContainer(originRect: detailOriginRect, coverImage: detailCoverImage, isClosing: isClosingDetail, onDismissAnimationComplete: {
                        selectedItemForDetail = nil; isClosingDetail = false; detailCoverImage = nil
                    }) {
                        WallpaperDetailView(
                            vault: vault, localSend: localSend, musicPlayer: musicPlayer, allItems: filtered, currentID: detailItem.id, isClosing: isClosingDetail,
                            onOpenStudio: { target in
                                selectedItemForDetail = nil; isClosingDetail = false
                                DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { studioItem = target }
                            },
                            onCurrentIDChanged: { newID in
                                if let m = filtered.first(where: { $0.id == newID }) {
                                    detailCoverImage = thumbCover(for: m); detailOriginRect = frameTracker.rect(for: newID)
                                }
                            }, onClose: { isClosingDetail = true }
                        )
                    }.ignoresSafeArea(.all).zIndex(80)
                }
                if let pcSession = catalogPreviewSession {
                    DetailFlipModalContainer(originRect: catalogPreviewOriginRect, coverImage: catalogPreviewCover, isClosing: isClosingCatalogPreview, onDismissAnimationComplete: {
                        catalogPreviewSession = nil; isClosingCatalogPreview = false; catalogPreviewCover = nil
                    }) {
                        PCCatalogPreviewView(
                            vault: vault, localSend: localSend, musicPlayer: musicPlayer, peer: pcSession.peer, catalogList: pcSession.catalogList, currentID: pcSession.id, isClosing: isClosingCatalogPreview,
                            onCurrentIDChanged: { newID in
                                catalogPreviewOriginRect = catalogFrameTracker.rect(for: "cat_\(newID)")
                                if let m = pcSession.catalogList.first(where: { $0.id == newID }) { catalogPreviewCover = localSend.cachedThumbImage(for: m, peer: pcSession.peer) }
                            }, onClose: { isClosingCatalogPreview = true }
                        )
                    }.ignoresSafeArea(.all).zIndex(90)
                }
            }
        )
        .onChange(of: isFullscreenModalOpen) { GalleryVideoPreviewCoordinator.shared.setPaused($0, reason: "fullscreenModal") }
        .wallPullFeedbackOverlay(vault: vault, localSend: localSend, musicPlayer: musicPlayer, bottomPadding: feedbackPad, hideFloatingOverlap: showSettingsSheet || isFullscreenModalOpen || showLocalSendSheet)
        .animation(.spring(response: 0.28, dampingFraction: 0.86), value: isSelecting)
        .preferredColorScheme(vault.statusBarAppearanceMode.colorScheme)
        .sheet(isPresented: $showPhotoLibrarySheet) {
            PhotoLibraryPicker { urls, names in
                importPickedFiles(urls.enumerated().map { ($1, $0 < names.count ? names[$0] : $1.lastPathComponent) }, sourceDevice: "系统相册", securityScoped: false, removeAfter: true)
            }
        }
        .fileImporter(isPresented: $showFilesImporter, allowedContentTypes: [.image, .movie], allowsMultipleSelection: true) { result in
            if case .success(let urls) = result {
                importPickedFiles(urls.map { ($0, $0.lastPathComponent) }, sourceDevice: "文件 App", securityScoped: true, removeAfter: false)
            }
        }
        .fullScreenCover(item: $studioItem) { SceneLayerStudioView(item: $0, vault: vault, localSend: localSend, onClose: { studioItem = nil }) }
        .alert("确认删除此壁纸？", isPresented: Binding(get: { pendingSingleDeleteItem != nil }, set: { if !$0 { pendingSingleDeleteItem = nil } }), presenting: pendingSingleDeleteItem) { target in
            Button("取消", role: .cancel) { pendingSingleDeleteItem = nil }
            Button("确认删除", role: .destructive) { selectedIDs.remove(target.id); vault.deleteItems(ids: [target.id]); pendingSingleDeleteItem = nil }
        } message: { Text("将从 iPad 本地离线库中移除「\($0.title)」，该操作无法撤销。") }
    }

    private func openItemWithFlip(_ item: VaultItem) {
        SpringCardDragController.shared.cancelAllImmediately()
        if item.mediaType == .video && musicPlayer.isPlaying { musicPlayer.pausePlayback() }
        detailCoverImage = thumbCover(for: item); detailOriginRect = frameTracker.rect(for: item.id)
        isClosingDetail = false; selectedItemForDetail = item
    }

    private func headerToolbar(filtered: [VaultItem]) -> some View {
        let isRegular = hSizeClass == .regular
        let pillFill = WallPullPalette.elevatedPill(colorScheme)
        let utilityIsland = WallPullUtilityIsland {
            Menu {
                Button { showPhotoLibrarySheet = true } label: { Label("从系统相册导入", systemImage: "photo.on.rectangle") }
                Button { showFilesImporter = true } label: { Label("从「文件」导入", systemImage: "folder") }
            } label: {
                Image(systemName: "plus").font(.system(size: 14, weight: .semibold)).foregroundStyle(.primary)
                    .frame(width: 30, height: 30).background(pillFill, in: Circle())
                    .wallPullMinimumHitArea(30, horizontal: false)
            }
            .accessibilityLabel("导入壁纸")
            if vault.hasAnyMusic {
                HeaderMusicRadioButton(musicPlayer: musicPlayer, vault: vault, accentColor: vault.accentColor, colorScheme: colorScheme) { filtered }
            }
            WallPullCircleButton(systemName: "sparkles.rectangle.stack", size: 30, iconSize: 13.5, weight: .semibold, fill: pillFill, expandHorizontalHitArea: false) {
                withAnimation(.spring(response: 0.28, dampingFraction: 0.86)) { showDuplicateModal = true }
            }
            Button { showFilterPopover.toggle() } label: {
                let active = showFilterPopover || vault.activeFilterCount > 0
                HStack(spacing: 4) {
                    Image(systemName: active ? "line.3.horizontal.decrease.circle.fill" : "line.3.horizontal.decrease.circle").font(.system(size: 14.5, weight: .semibold))
                    if vault.activeFilterCount > 0 { Text("\(vault.activeFilterCount)").font(.system(size: 10.5, weight: .bold, design: .rounded)) }
                }
                .foregroundStyle(active ? vault.accentColor : Color.primary)
                .padding(.horizontal, vault.activeFilterCount > 0 ? 8 : 0).frame(minWidth: 30, minHeight: 30, maxHeight: 30)
                .background(active ? vault.accentColor.opacity(0.14) : pillFill, in: Capsule())
                .wallPullMinimumHitArea(30, horizontal: false)
            }
            .buttonStyle(StickerPressButtonStyle())
            .accessibilityLabel(vault.activeFilterCount > 0 ? "筛选与排序（已启用 \(vault.activeFilterCount) 项）" : "筛选与排序")
            .popover(isPresented: $showFilterPopover, arrowEdge: .top) { FilterSortPopoverView(vault: vault) }

            WallPullPillButton(title: isSelecting ? i18n.t.done : i18n.t.select, fontSize: 13, foreground: isSelecting ? .white : .primary, fill: isSelecting ? vault.accentColor : pillFill, hPad: 12, height: 30) {
                isSelecting.toggle()
                if isSelecting { isSpringDragMode = false; SpringCardDragController.shared.cancelAllImmediately() } else { selectedIDs.removeAll() }
            }
            Button {
                withAnimation(.spring(response: 0.26, dampingFraction: 0.82)) {
                    isSpringDragMode.toggle()
                    if isSpringDragMode { isSelecting = false; selectedIDs.removeAll() } else { SpringCardDragController.shared.cancelAllImmediately() }
                }
                Haptics.impact(.light)
            } label: {
                SpringDragHandIcon(active: isSpringDragMode).foregroundStyle(isSpringDragMode ? Color.white : Color.primary)
                    .frame(width: 30, height: 30).background(isSpringDragMode ? vault.accentColor : pillFill, in: Circle())
                    .wallPullMinimumHitArea(30, horizontal: false)
            }
            .buttonStyle(StickerPressButtonStyle())
            .accessibilityLabel(isSpringDragMode ? "关闭卡片拖拽把玩模式" : "开启卡片拖拽把玩模式")

            WallPullIslandDivider()
            HeaderPeerStatusPill(localSend: localSend, disconnectedLabel: vault.customDisconnectedLabel.isEmpty ? i18n.t.connectPC : vault.effectiveDisconnectedLabel, colorScheme: colorScheme) { showLocalSendSheet = true }

            Button {
                Haptics.impact(.light)
                showLanguagePopover.toggle()
            } label: {
                Image(systemName: "globe")
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(showLanguagePopover ? vault.accentColor : .primary)
                    .frame(width: 30, height: 30)
                    .background(showLanguagePopover ? vault.accentColor.opacity(0.14) : pillFill, in: Circle())
                    .wallPullMinimumHitArea(30, horizontal: false)
            }
            .buttonStyle(StickerPressButtonStyle())
            .accessibilityLabel(i18n.t.languageA11y)
            .popover(isPresented: $showLanguagePopover, arrowEdge: .top) {
                WallPullLanguagePopover(i18n: i18n, accentColor: vault.accentColor) {
                    showLanguagePopover = false
                }
                .preferredColorScheme(vault.appearanceMode.colorScheme)
            }

            Button { Haptics.impact(.light); ThemeRippleController.shared.toggleAppearance(vault: vault, from: themeToggleAnchorView) } label: {
                ThemeToggleSpinIcon(isDark: effectiveScheme == .dark)
                    .foregroundStyle(.primary)
                    .frame(width: 30, height: 30).background(pillFill, in: Circle())
                    .wallPullMinimumHitArea(30, horizontal: false)
                    .background(UIViewAnchor { if themeToggleAnchorView !== $0 { themeToggleAnchorView = $0 } })
            }
            .buttonStyle(StickerPressButtonStyle())
            .accessibilityLabel(effectiveScheme == .dark ? "切换为浅色外观" : "切换为深色外观")
            .contextMenu {
                ForEach(AppearanceMode.allCases) { mode in
                    Button { ThemeRippleController.shared.switchAppearance(vault: vault, to: mode, from: themeToggleAnchorView) } label: {
                        Label(mode.rawValue, systemImage: vault.appearanceMode == mode ? "checkmark" : (mode == .dark ? "moon.stars" : (mode == .light ? "sun.max" : "circle.lefthalf.filled")))
                    }
                }
            }
            WallPullCircleButton(systemName: "gearshape.fill", size: 30, iconSize: 14, weight: .semibold, fill: pillFill, expandHorizontalHitArea: false) { showSettingsSheet = true }
        }

        let categoryPicker = WallPullSegmentedPill(options: VaultCategoryFilter.allCases, selection: $vault.categoryFilter, label: { i18n.t.categoryLabel($0) }, height: 36).fixedSize(horizontal: true, vertical: false)
        return VStack(spacing: 10) {
            HStack(spacing: 10) {
                HStack(spacing: 8) {
                    ShinyTextTitle(text: "WallPull")
                    RollingCounterText(value: (vault.activeFilterCount > 0 || vault.categoryFilter != .all) ? filtered.count : vault.items.count)
                        .font(.system(size: 12, weight: .bold, design: .rounded)).foregroundStyle(.secondary)
                        .padding(.horizontal, 8).padding(.vertical, 3)
                        .background(WallPullPalette.track(colorScheme), in: Capsule())
                        .overlay(Capsule().strokeBorder(WallPullPalette.hairline(colorScheme), lineWidth: 1))
                }
                if isRegular { categoryPicker; Spacer(minLength: 4); utilityIsland } else { Spacer(minLength: 4) }
            }
            if !isRegular { ScrollView(.horizontal, showsIndicators: false) { HStack(spacing: 8) { categoryPicker; utilityIsland } } }
        }
        .padding(.horizontal, isRegular ? 22 : 14).padding(.top, 12).padding(.bottom, 10)
    }

    private func galleryGrid(filtered: [VaultItem]) -> some View {
        let gap: CGFloat = 18, cols = computeColumns(for: filtered)
        return ZStack(alignment: .top) {
            ScrollView {
                VStack(spacing: 0) {
                    HStack(alignment: .top, spacing: gap) {
                        ForEach(Array(cols.enumerated()), id: \.offset) { _, colItems in
                            LazyVStack(spacing: gap) {
                                ForEach(colItems) { item in
                                    WallpaperCardView(
                                        item: item, thumbURL: vault.thumbURL(for: item), mediaURL: vault.mediaURL(for: item),
                                        previewVideoURL: vault.galleryPreviewVideoURL(for: item), accentColor: vault.accentColor,
                                        aspectMode: vault.cardAspectMode, showCaption: vault.showCardCaptions,
                                        showFileSizeInSubtitle: vault.sortMode == .size, autoPlayVideo: vault.autoPlayGalleryVideos,
                                        isGalleryPaused: isFullscreenModalOpen, thumbRevision: vault.thumbRevision,
                                        frameTracker: frameTracker, isSelecting: isSelecting, isSelected: selectedIDs.contains(item.id),
                                        isSpringDragMode: isSpringDragMode, isNewlyLanded: vault.newlyLandedIDs.contains(item.id),
                                        colorScheme: colorScheme, onSettledLanding: { vault.markLandedCompleted(item.id) },
                                        onTap: { if isSelecting { toggleSelection(item.id) } else { openItemWithFlip(item) } },
                                        onToggleSelectItem: { toggleSelection(item.id, enterMode: true) },
                                        onCopyClipboard: { vault.copyLosslessToClipboard(item: item) },
                                        onSavePhotos: { Task { await vault.saveToPhotos(items: [item]) } },
                                        onOpenStudio: { studioItem = item },
                                        onPlayMusic: { musicPlayer.play(item: item, trackIndex: 0, pool: filtered, vault: vault) },
                                        onSendLocalSend: { openSendDialog(for: [item]) },
                                        onToggleFavorite: { vault.toggleFavorite(item) }, onDelete: { pendingSingleDeleteItem = item }
                                    )
                                    .equatable()
                                }
                            }
                            .frame(maxWidth: .infinity, alignment: .top)
                        }
                    }
                    .animation(.spring(response: 0.30, dampingFraction: 0.84), value: vault.categoryFilter)
                    .animation(.spring(response: 0.30, dampingFraction: 0.82), value: vault.cardAspectMode)
                    .animation(.spring(response: 0.30, dampingFraction: 0.82), value: vault.columnsCount)
                    .padding(.horizontal, gap).padding(.top, 10)
                    GalleryBottomSpacer(musicPlayer: musicPlayer, isSelecting: isSelecting, hasSelection: !selectedIDs.isEmpty)
                }
                .background(GeometryReader { Color.clear.preference(key: GalleryViewportWidthKey.self, value: max(0, $0.size.width - gap * 2)) })
            }
            .onPreferenceChange(GalleryViewportWidthKey.self) { if $0 > 0 && abs($0 - galleryViewportWidth) > 2 { galleryViewportWidth = $0 } }
            .simultaneousGesture(
                MagnificationGesture(minimumScaleDelta: 0.08)
                    .onChanged { mag in
                        if pinchBaselineColumns == nil { pinchBaselineColumns = vault.columnsCount }
                        guard let base = pinchBaselineColumns else { return }
                        let next = mag > 1.24 ? max(2, base - 1) : (mag < 0.78 ? min(6, base + 1) : base)
                        if next != vault.columnsCount { withAnimation(.spring(response: 0.28, dampingFraction: 0.85)) { vault.columnsCount = next }; Haptics.impact(.light) }
                    }
                    .onEnded { _ in pinchBaselineColumns = nil }
            )
            LinearGradient(colors: [WallPullPalette.canvas(colorScheme), WallPullPalette.canvas(colorScheme).opacity(0)], startPoint: .top, endPoint: .bottom)
                .frame(height: 14).allowsHitTesting(false)
        }
    }

    private func batchActionDock(filtered: [VaultItem]) -> some View {
        let chosen = vault.items.filter { selectedIDs.contains($0.id) }
        let selectedBytes = chosen.reduce(Int64(0)) { $0 + max(0, $1.fileSize) }
        let allFav = !chosen.isEmpty && chosen.allSatisfy(\.isFavorite)
        let filteredIDs = Set(filtered.map(\.id))
        let allFilteredSelected = !filteredIDs.isEmpty && filteredIDs.isSubset(of: selectedIDs)

        return HStack(spacing: 12) {
            HStack(spacing: 5) {
                RollingCounterText(value: selectedIDs.count, prefix: i18n.t.selectedPrefix, suffix: i18n.t.selectedSuffix)
                Text("· \(formatFileSize(selectedBytes))")
            }
            .font(.system(size: 13.5, weight: .bold)).foregroundStyle(vault.accentColor)
            Divider().frame(height: 18)
            Button(allFilteredSelected ? i18n.t.deselectAll : i18n.t.selectAll) {
                if allFilteredSelected { selectedIDs.subtract(filteredIDs) } else { selectedIDs.formUnion(filteredIDs) }
            }.font(.system(size: 13.5, weight: .medium))
            Button { vault.setFavorite(ids: selectedIDs, favorite: !allFav) } label: {
                Label(allFav ? i18n.t.batchUnfav : i18n.t.batchFav, systemImage: allFav ? "heart.slash" : "heart.fill").font(.system(size: 13.5, weight: .semibold)).foregroundStyle(Color(hex: "#FF4D6D"))
            }
            Button { Task { await vault.saveToPhotos(items: chosen) } } label: { Label(i18n.t.saveToPhotos, systemImage: "square.and.arrow.down").font(.system(size: 13.5, weight: .semibold)) }
            Button { openSendDialog(for: chosen) } label: { Label(i18n.t.sendToDevice, systemImage: "paperplane").font(.system(size: 13.5, weight: .semibold)) }
            HoldToConfirmCapsule(title: i18n.t.holdDelete, icon: "trash.fill", duration: 0.85, tint: .red) {
                vault.deleteItems(ids: selectedIDs); selectedIDs.removeAll(); isSelecting = false
            }
        }
        .wallPullCenteredDock(border: WallPullPalette.hairline(colorScheme), hPad: 18, vPad: 12)
        .shadow(color: .black.opacity(0.14), radius: 16, y: 6)
    }

    private var emptyStateView: some View {
        VStack(spacing: 18) {
            Spacer()
            Image(systemName: vault.items.isEmpty ? "tray.and.arrow.down.fill" : "sparkle.magnifyingglass").font(.system(size: 46)).foregroundStyle(vault.accentColor)
            Text(vault.items.isEmpty ? i18n.t.emptyTitle : i18n.t.emptyFilteredTitle).font(.title3.weight(.bold))
            Text(vault.items.isEmpty ? i18n.t.emptyBody : i18n.t.emptyFilteredBody)
                .font(.subheadline).foregroundStyle(.secondary).multilineTextAlignment(.center).frame(maxWidth: 460)
            HStack(spacing: 12) {
                if vault.activeFilterCount > 0 {
                    Button { vault.resetAllFilters() } label: { Label(i18n.t.resetFilters, systemImage: "arrow.counterclockwise").font(.system(size: 14, weight: .semibold)) }
                        .buttonStyle(.borderedProminent).tint(vault.accentColor)
                } else {
                    EmptyStatePeerConnectButton(localSend: localSend, accentColor: vault.accentColor) { showLocalSendSheet = true }
                    Button { showPhotoLibrarySheet = true } label: { Label(i18n.t.importFromPhotos, systemImage: "photo.on.rectangle").font(.system(size: 14, weight: .semibold)) }.buttonStyle(.bordered)
                }
            }
            Spacer()
        }
        .padding(32)
    }
}

private struct GalleryViewportWidthKey: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { let n = nextValue(); if n > 0 { value = n } }
}

private struct FilterSortPopoverView: View {
    @ObservedObject var vault: LocalVaultStore
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.horizontalSizeClass) private var hSizeClass
    private var effectiveScheme: ColorScheme { vault.appearanceMode.colorScheme ?? colorScheme }

    var body: some View {
        let colorCounts = vault.colorBucketCounts(), scheme = effectiveScheme
        let primaryText = scheme == .dark ? Color.white : Color(hex: "#18181B")
        let secondaryText = scheme == .dark ? Color.white.opacity(0.62) : Color(hex: "#71717A")

        ScrollView(.vertical, showsIndicators: true) {
            VStack(alignment: .leading, spacing: 11) {
                HStack {
                    Text("筛选与排序").font(.system(size: 16, weight: .bold, design: .rounded)).foregroundStyle(primaryText)
                    Spacer()
                    if vault.activeFilterCount > 0 {
                        Button { vault.resetAllFilters(); Haptics.impact(.light) } label: {
                            Label("重置全部筛选", systemImage: "arrow.counterclockwise").font(.system(size: 12.5, weight: .semibold)).foregroundStyle(vault.accentColor)
                        }.buttonStyle(.plain)
                    }
                }
                HStack(spacing: 8) {
                    Image(systemName: "magnifyingglass").foregroundStyle(secondaryText)
                    StableTextField(placeholder: "搜索壁纸名称或文件名…", text: $vault.searchText, fontSize: 14.5).frame(maxWidth: .infinity).frame(height: 24)
                    if !vault.searchText.isEmpty { Button { vault.searchText = "" } label: { Image(systemName: "xmark.circle.fill").foregroundStyle(secondaryText) }.accessibilityLabel("清空搜索词") }
                }.padding(.horizontal, 12).frame(height: 36).wallPullCard(scheme, radius: 11)

                section("排序方式", secondaryText: secondaryText) {
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible()), count: 2), spacing: 7) {
                        ForEach(VaultSortMode.allCases) { m in filterChip(m.rawValue, active: vault.sortMode == m, scheme: scheme, primaryText: primaryText) { vault.sortMode = m } }
                    }
                }
                section("内容年龄分级", secondaryText: secondaryText) {
                    HStack(spacing: 7) {
                        ForEach(ContentRatingFilter.allCases) { o in filterChip(o.rawValue, active: vault.ratingFilter == o, scheme: scheme, primaryText: primaryText) { vault.ratingFilter = o } }
                    }
                }
                section("规格与特性筛选", secondaryText: secondaryText) {
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible()), count: 3), spacing: 7) {
                        ForEach(SpecFilter.allCases) { s in filterChip(s.rawValue, active: vault.specFilter == s, scheme: scheme, primaryText: primaryText) { vault.specFilter = s } }
                    }
                }
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text("主色调色板").font(.system(size: 11.5, weight: .semibold)).foregroundStyle(secondaryText)
                        Spacer()
                        if let c = vault.colorFilter { Text("\(c.label) · \(colorCounts[c] ?? 0) 项").font(.system(size: 11, weight: .semibold)).foregroundStyle(vault.accentColor) }
                    }
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible()), count: 2), spacing: 7) {
                        ForEach(ColorBucketKind.allCases) { b in
                            let active = vault.colorFilter == b
                            Button { vault.colorFilter = active ? nil : b; Haptics.impact(.light) } label: {
                                HStack(spacing: 8) {
                                    Circle().fill(b.swatchColor).frame(width: 13, height: 13).overlay(Circle().strokeBorder(primaryText.opacity(0.22), lineWidth: 0.8))
                                    Text(b.label).font(.system(size: 12, weight: .medium)).foregroundStyle(primaryText).lineLimit(1)
                                    Spacer()
                                    Text("\(colorCounts[b] ?? 0)").font(.system(size: 11, design: .monospaced)).foregroundStyle(secondaryText)
                                }
                                .padding(.horizontal, 10).frame(height: 31)
                                .wallPullCard(scheme, radius: 10, border: active ? vault.accentColor : nil, lineWidth: active ? 1.5 : 1)
                                .background(active ? vault.accentColor.opacity(0.16) : .clear, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                            }.buttonStyle(.plain)
                        }
                    }
                }
                section("卡片画幅与网格列数", secondaryText: secondaryText) {
                    WallPullSegmentedPill(options: CardAspectMode.allCases, selection: Binding(get: { vault.cardAspectMode }, set: { vault.cardAspectMode = $0 }), label: \.displayTitle, height: 32)
                    HStack(spacing: 8) {
                        Text(vault.cardAspectMode == .square ? "方块密度" : "每行显示列数").font(.system(size: 12, weight: .medium)).foregroundStyle(primaryText)
                        Spacer()
                        HStack(spacing: 5) {
                            ForEach(2...6, id: \.self) { cols in
                                let active = vault.columnsCount == cols
                                Button { withAnimation(.spring(response: 0.28, dampingFraction: 0.84)) { vault.columnsCount = cols }; Haptics.impact(.light) } label: {
                                    Text(vault.cardAspectMode == .square ? "\(cols - 1)档" : "\(cols)列").font(.system(size: 11.5, weight: .semibold, design: .rounded))
                                        .wallPullPill(foreground: active ? .white : primaryText, fill: active ? vault.accentColor : WallPullPalette.cardSurface(scheme), border: active ? vault.accentColor : WallPullPalette.hairline(scheme), hPad: 9, height: 28)
                                }.buttonStyle(.plain)
                            }
                        }
                    }
                }
            }.padding(16)
        }
        .frame(width: hSizeClass == .compact ? 304 : 420).frame(maxHeight: 620)
        .background(WallPullPalette.canvas(scheme)).preferredColorScheme(vault.appearanceMode.colorScheme)
    }

    private func section<C: View>(_ title: String, secondaryText: Color, @ViewBuilder content: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 6) { Text(title).font(.system(size: 11.5, weight: .semibold)).foregroundStyle(secondaryText); content() }
    }
    private func filterChip(_ title: String, active: Bool, scheme: ColorScheme, primaryText: Color, action: @escaping () -> Void) -> some View {
        Button { action(); Haptics.impact(.light) } label: {
            Text(title).font(.system(size: 12, weight: .semibold, design: .rounded)).foregroundStyle(active ? Color.white : primaryText).lineLimit(1)
                .frame(maxWidth: .infinity).frame(height: 30)
                .background(active ? vault.accentColor : WallPullPalette.cardSurface(scheme), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(active ? vault.accentColor : WallPullPalette.hairline(scheme), lineWidth: 1))
        }.buttonStyle(.plain)
    }
}
