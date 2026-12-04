import SwiftUI
import UIKit

enum StudioLayerBackdrop: String, CaseIterable, Identifiable {
    case checker = "透明棋盘", dark = "纯黑底", light = "纯白底"
    var id: String { rawValue }
}

struct SceneLayerStudioView: View {
    let item: VaultItem
    @ObservedObject var vault: LocalVaultStore
    @ObservedObject var localSend: LocalSendService
    let onClose: () -> Void

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.horizontalSizeClass) private var hSizeClass

    @State private var onlineManifest: StudioManifestDTO?
    @State private var offlineBundle: OfflineStudioBundle?
    @State private var visibleLayerIndices: Set<Int> = []
    @State private var visibleOfflineKeys: Set<String> = []
    @State private var expandedGroups: Set<String> = []
    @State private var compositedImage: UIImage?
    @State private var originalImage: UIImage?
    @State private var compareMode = false
    @State private var zoomScale: CGFloat = 1
    @State private var isRendering = true
    @State private var statusMessage: String?
    @State private var backdrop: StudioLayerBackdrop = .checker
    @State private var trimBounds = true
    @State private var isZoomed = false
    @State private var showSidebarInspector = true
    @State private var showCompactInspectorSheet = false
    @State private var isCompositedTrimmed = false
    @State private var isBatchExportingCharacters = false
    @State private var renderTask: Task<Void, Never>?
    @State private var offlineCacheTask: Task<Void, Never>?
    @State private var batchExportTask: Task<Void, Never>?
    @State private var showCropSheet = false

    private var effectiveScheme: ColorScheme { vault.appearanceMode.colorScheme ?? colorScheme }
    private var chromePillFill: Color { WallPullPalette.track(effectiveScheme) }
    private var isOnlineMode: Bool { onlineManifest != nil && localSend.primaryPCPeer != nil && item.remoteID != nil }

    private var isAllLayersHidden: Bool {
        if isOnlineMode, let m = onlineManifest, !m.layers.isEmpty { return visibleLayerIndices.isEmpty }
        if let b = offlineBundle, !b.groups.isEmpty { return visibleOfflineKeys.isEmpty }
        return false
    }

    private var includeBackground: Bool {
        if isOnlineMode, let m = onlineManifest { return m.groups.filter { $0.role == "background" }.flatMap(\.layerIndices).contains { visibleLayerIndices.contains($0) } }
        if let b = offlineBundle { return b.groups.filter { $0.role == "background" }.contains { visibleOfflineKeys.contains($0.key) } }
        return true
    }

    private func isCharacterRole(_ role: String) -> Bool { role == "character" || role == "subject" }
    private var characterGroupsCount: Int {
        if isOnlineMode, let m = onlineManifest { return m.groups.filter { isCharacterRole($0.role) }.count }
        return offlineBundle?.groups.filter { isCharacterRole($0.role) }.count ?? 0
    }

    var body: some View {
        ZStack {
            WallPullPalette.canvas(effectiveScheme).ignoresSafeArea()
            VStack(spacing: 0) {
                topBar.background(WallPullPalette.canvas(effectiveScheme))
                Divider()
                HStack(spacing: 0) {
                    stageCanvas.frame(maxWidth: .infinity, maxHeight: .infinity).clipped()
                    if showSidebarInspector && hSizeClass == .regular {
                        HStack(spacing: 0) {
                            Rectangle().fill(WallPullPalette.hairline(effectiveScheme)).frame(width: 1)
                            inspectorPanel.frame(width: 320)
                        }
                        .transition(.move(edge: .trailing).combined(with: .opacity))
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .preferredColorScheme(vault.appearanceMode.colorScheme)
        .wallPullFeedbackOverlay(vault: vault, localSend: localSend, bottomPadding: 84)
        .sheet(isPresented: $showCompactInspectorSheet) {
            NavigationView {
                inspectorPanel.navigationTitle("图层拆解清单").navigationBarTitleDisplayMode(.inline)
                    .toolbar { ToolbarItem(placement: .confirmationAction) { Button("完成") { showCompactInspectorSheet = false } } }
            }
            .navigationViewStyle(.stack).preferredColorScheme(vault.appearanceMode.colorScheme)
        }
        .sheet(isPresented: $showCropSheet) {
            if let img = compositedImage {
                let activeLayers = Array(visibleLayerIndices), keepBG = includeBackground, trimmed = isCompositedTrimmed
                let nativeOverride: CGSize? = {
                    guard isOnlineMode, let m = onlineManifest, m.canvasWidth > 0, m.canvasHeight > 0 else { return nil }
                    let maxCanvas = max(m.canvasWidth, m.canvasHeight)
                    if !trimmed { return CGSize(width: m.canvasWidth, height: m.canvasHeight) }
                    guard maxCanvas > 2048, let cg = img.cgImage else { return nil }
                    let scale = CGFloat(maxCanvas) / 2048
                    return CGSize(width: min(CGFloat(m.canvasWidth), (CGFloat(cg.width) * scale).rounded()), height: min(CGFloat(m.canvasHeight), (CGFloat(cg.height) * scale).rounded()))
                }()
                let fullResFetcher: (() async -> UIImage?)? = (isOnlineMode && localSend.primaryPCPeer != nil && item.remoteID != nil) ? {
                    guard let peer = localSend.primaryPCPeer, let rid = item.remoteID else { return nil }
                    return await localSend.renderStudioFrame(remoteID: rid, visibleLayers: activeLayers, maxDimension: 0, preserveTransparency: !keepBG, trimBounds: trimmed, peer: peer)
                } : nil
                ImageCropSheetView(
                    sourceImage: img, titleText: "\(item.title) · 拆图", isTransparent: !includeBackground,
                    contentRating: item.contentRating, nativePixelSizeOverride: nativeOverride,
                    fullResImageProvider: fullResFetcher, vault: vault, localSend: localSend, onClose: { showCropSheet = false }
                )
            }
        }
        .task(id: item.id) { await loadStudioSession() }
        .onChange(of: hSizeClass) { if $0 == .regular && showCompactInspectorSheet { showCompactInspectorSheet = false } }
        .onChange(of: compareMode) { _ in if !includeBackground && trimBounds { triggerRecomposite() } }
        .onDisappear { renderTask?.cancel(); offlineCacheTask?.cancel(); batchExportTask?.cancel() }
    }

    private var stageCanvas: some View {
        let insets = keyWindowSafeAreaInsets(fallbackTop: 20, fallbackBottom: 16)
        return ZStack {
            switch backdrop {
            case .checker: CheckerboardView(squareSize: 18)
            case .dark: Color(hex: "#101016")
            case .light: Color.white
            }

            if compareMode && !isCompositedTrimmed, let orig = originalImage, let comp = compositedImage {
                TouchCompareSliderView(beforeImage: orig, afterImage: comp, beforeLabel: "原图", afterLabel: "当前拆解", accentColor: vault.accentColor, showsDarkBackdrop: false)
                    .padding(.horizontal, 20).padding(.top, 14).padding(.bottom, 82)
            } else if let compositedImage {
                ZoomableScrollImageView(image: compositedImage, isZoomed: $isZoomed, fillMode: false, externalZoomScale: $zoomScale).padding(.bottom, 72)
            } else if isAllLayersHidden {
                statusCard {
                    Image(systemName: "eye.slash").font(.system(size: 32, weight: .semibold)).foregroundStyle(.secondary)
                    Text("所有图层均已关闭，请在右侧点击图层或「恢复默认」").font(.system(size: 14, weight: .semibold, design: .rounded)).multilineTextAlignment(.center)
                    WallPullPillButton(title: "恢复默认图层", fontSize: 13, foreground: .white, fill: vault.accentColor, vPad: 7) { restoreDefaults() }
                }
            } else if isRendering {
                statusCard { ProgressView(); Text("正在解析 2D 角色与背景图层…").font(.system(size: 14, weight: .medium, design: .rounded)) }
            } else if let statusMessage {
                statusCard {
                    Image(systemName: "square.3.layers.3d").font(.system(size: 36)).foregroundStyle(Color.secondary.opacity(0.65))
                    Text(statusMessage).font(.system(size: 14, weight: .medium)).multilineTextAlignment(.center)
                    WallPullPillButton(title: "重新加载图层", systemImage: "arrow.clockwise", fontSize: 13, foreground: .white, fill: vault.accentColor, hPad: 14, vPad: 7) {
                        Task { await loadStudioSession() }
                    }
                }
            }

            VStack {
                HStack {
                    if isRendering && compositedImage != nil {
                        studioSurface(in: Capsule()) {
                            HStack(spacing: 7) { ProgressView().controlSize(.small); Text("正在重绘图层…").font(.system(size: 12, weight: .semibold, design: .rounded)) }
                                .padding(.horizontal, 12).padding(.vertical, 6)
                        }.shadow(color: .black.opacity(0.12), radius: 8, y: 2)
                    }
                    Spacer()
                }
                .padding(.top, 12).padding(.leading, 16).allowsHitTesting(false)
                Spacer()
                VStack(spacing: 8) {
                    if !compareMode && compositedImage != nil {
                        HStack(spacing: 8) {
                            TactileRulerSliderView(
                                value: Binding(get: { Double(zoomScale * 100) }, set: { zoomScale = CGFloat(max(1, min(4, $0 / 100))); isZoomed = zoomScale > 1.04 }),
                                range: 100...400, step: 10, majorEvery: 5, spacing: 8, title: "缩放", accentColor: vault.accentColor,
                                formatValue: { "\(Int($0.rounded()))%" }
                            )
                            if zoomScale > 1.05 {
                                WallPullPillButton(title: "1:1", fontSize: 12, fill: WallPullPalette.canvas(effectiveScheme).opacity(0.92), border: WallPullPalette.hairline(effectiveScheme), hPad: 10, height: 34) {
                                    zoomScale = 1; isZoomed = false
                                }
                            }
                        }
                        .transition(.opacity.combined(with: .move(edge: .bottom)))
                    }
                    bottomDock
                }
                .padding(.bottom, max(insets.bottom, 10))
            }
        }
    }

    private func studioSurface<S: InsettableShape, C: View>(in shape: S, @ViewBuilder _ content: () -> C) -> some View {
        content().background(WallPullPalette.canvas(effectiveScheme).opacity(0.92), in: shape)
            .overlay(shape.strokeBorder(WallPullPalette.hairline(effectiveScheme), lineWidth: 1))
    }

    private func statusCard<C: View>(@ViewBuilder _ content: () -> C) -> some View {
        studioSurface(in: RoundedRectangle(cornerRadius: 18, style: .continuous)) {
            VStack(spacing: 12) { content() }.padding(.horizontal, 22).padding(.vertical, 16)
        }.shadow(color: .black.opacity(0.12), radius: 12, y: 4)
    }

    private var topBar: some View {
        let insets = keyWindowSafeAreaInsets(fallbackTop: 20, fallbackBottom: 16), isCompact = hSizeClass == .compact
        let controls = HStack(spacing: 8) {
            if originalImage != nil && compositedImage != nil {
                WallPullPillButton(title: compareMode ? "退出对比" : "原图对比", systemImage: "square.split.2x1", fontSize: 12.5, foreground: compareMode ? .white : .primary, fill: compareMode ? vault.accentColor : chromePillFill, hPad: 11, height: 34) {
                    withAnimation(.spring(response: 0.28, dampingFraction: 0.85)) { compareMode.toggle() }
                }
            }
            WallPullSegmentedPill(options: StudioLayerBackdrop.allCases, selection: $backdrop, label: \.rawValue, height: 34)
            WallPullPillButton(title: "自动裁边", systemImage: trimBounds ? "crop" : "square.dashed", fontSize: 12.5, foreground: trimBounds ? .white : .primary, fill: trimBounds ? vault.accentColor : chromePillFill, hPad: 11, height: 34) {
                trimBounds.toggle(); triggerRecomposite()
            }
            .disabled((onlineManifest == nil && offlineBundle == nil) || isRendering)
            WallPullPillButton(title: "一键抠立绘", systemImage: "wand.and.stars", fontSize: 12.5, foreground: .white, fill: vault.accentColor, hPad: 12, height: 34) {
                stripBackgroundAndEffects()
            }
            .disabled((onlineManifest == nil && offlineBundle == nil) || isRendering)
        }

        let titleCapsule = VStack(alignment: .leading, spacing: 1.5) {
            HStack(spacing: 6) {
                Text(item.title).font(.system(size: 14.5, weight: .semibold, design: .rounded)).lineLimit(1)
                Text(isOnlineMode ? "实时直连" : "离线图层").font(.system(size: 10, weight: .bold))
                    .wallPullPill(foreground: .white, fill: isOnlineMode ? Color.green.opacity(0.85) : vault.accentColor, hPad: 7, vPad: 2)
            }
            if let w = onlineManifest?.canvasWidth ?? offlineBundle?.canvasWidth, let h = onlineManifest?.canvasHeight ?? offlineBundle?.canvasHeight {
                Text("2D 透视拆解台 · 画布 \(w) × \(h)").font(.system(size: 11.5, design: .rounded)).foregroundStyle(.secondary).lineLimit(1)
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 6).background(chromePillFill, in: Capsule()).layoutPriority(-1)

        let inspectorToggle = WallPullCircleButton(
            systemName: (hSizeClass == .regular ? showSidebarInspector : showCompactInspectorSheet) ? "sidebar.right" : "list.bullet.rectangle",
            size: 34, iconSize: 14, weight: .semibold, fill: chromePillFill,
            accessibilityLabelText: (hSizeClass == .regular ? showSidebarInspector : showCompactInspectorSheet) ? "收起图层面板" : "展开图层面板"
        ) {
            withAnimation(.spring(response: 0.25, dampingFraction: 0.85)) {
                if hSizeClass == .regular { showSidebarInspector.toggle() } else { showCompactInspectorSheet.toggle() }
            }
        }

        return VStack(spacing: 8) {
            HStack(spacing: 8) {
                WallPullCircleButton(systemName: "xmark", size: 36, iconSize: 14.5, fill: chromePillFill, action: onClose)
                titleCapsule
                Spacer(minLength: 4)
                if !isCompact { ScrollView(.horizontal, showsIndicators: false) { controls }.frame(maxWidth: 640) }
                inspectorToggle
            }
            if isCompact { ScrollView(.horizontal, showsIndicators: false) { controls } }
        }
        .padding(.horizontal, isCompact ? 12 : 18).padding(.top, max(insets.top, 20) + 6).padding(.bottom, 10)
    }

    private func mutateLayers(_ body: () -> Void) { body(); Haptics.impact(.light); triggerRecomposite() }

    private var inspectorPanel: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Text("图层分组").font(.system(size: 14.5, weight: .bold, design: .rounded))
                Spacer()
                Button("恢复默认") { restoreDefaults() }.font(.system(size: 12.5, weight: .semibold)).foregroundStyle(vault.accentColor).disabled(onlineManifest == nil && offlineBundle == nil)
                Button("全关") { mutateLayers { visibleLayerIndices.removeAll(); visibleOfflineKeys.removeAll() } }
                    .font(.system(size: 12.5, weight: .semibold)).foregroundStyle(.secondary).disabled(onlineManifest == nil && offlineBundle == nil)
            }
            .padding(.horizontal, 14).padding(.vertical, 12)
            Divider()
            ScrollView(.vertical, showsIndicators: true) {
                VStack(spacing: 10) {
                    if isOnlineMode, let manifest = onlineManifest {
                        ForEach(manifest.groups) { group in
                            let onCount = group.layerIndices.filter { visibleLayerIndices.contains($0) }.count
                            let anyOn = onCount > 0, isSoloed = anyOn && visibleLayerIndices.isSubset(of: Set(group.layerIndices))
                            studioGroupRow(
                                key: group.key, title: group.title, role: group.role, countText: "\(onCount)/\(group.layerIndices.count)",
                                isOn: anyOn, isSoloed: isSoloed, subLayers: manifest.layers.filter { group.layerIndices.contains($0.index) },
                                onToggle: { mutateLayers { if anyOn { visibleLayerIndices.subtract(group.layerIndices) } else { visibleLayerIndices.formUnion(defaultLayerIndices(for: group, in: manifest)) } } },
                                onSolo: { if isSoloed { restoreDefaults() } else { mutateLayers { visibleLayerIndices = Set(defaultLayerIndices(for: group, in: manifest)) } } }
                            )
                        }
                    } else if let bundle = offlineBundle {
                        ForEach(bundle.groups) { group in
                            let isOn = visibleOfflineKeys.contains(group.key), isSoloed = isOn && visibleOfflineKeys == [group.key]
                            studioGroupRow(
                                key: group.key, title: group.title, role: group.role, countText: nil, isOn: isOn, isSoloed: isSoloed, subLayers: [],
                                onToggle: { mutateLayers { if isOn { visibleOfflineKeys.remove(group.key) } else { visibleOfflineKeys.insert(group.key) } } },
                                onSolo: { if isSoloed { restoreDefaults() } else { mutateLayers { visibleOfflineKeys = [group.key] } } }
                            )
                        }
                    }
                }
                .id(isOnlineMode ? "online_groups" : "offline_groups").padding(12)
            }
        }
        .background(WallPullPalette.canvas(effectiveScheme))
    }

    private func roleBadge(_ role: String) -> (String, Color) {
        switch role {
        case "background": return ("背景", .blue)
        case "character": return ("角色立绘", vault.accentColor)
        case "effect": return ("光效氛围", .orange)
        default: return ("主体图层", .green)
        }
    }

    private func defaultLayerIndices(for group: StudioGroupDTO, in manifest: StudioManifestDTO) -> [Int] {
        let defSet = Set(manifest.layers.filter(\.defaultVisible).map(\.index))
        let defs = group.layerIndices.filter { defSet.contains($0) }
        return defs.isEmpty ? group.layerIndices : defs
    }

    private func studioGroupRow(
        key: String, title: String, role: String, countText: String?, isOn: Bool, isSoloed: Bool,
        subLayers: [StudioLayerDTO], onToggle: @escaping () -> Void, onSolo: @escaping () -> Void
    ) -> some View {
        let badge = roleBadge(role), isExpanded = expandedGroups.contains(key)
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Button(action: onToggle) {
                    HStack(spacing: 9) {
                        Image(systemName: isOn ? "eye.fill" : "eye.slash").font(.system(size: 13.5, weight: .semibold))
                            .foregroundStyle(isOn ? vault.accentColor : Color.secondary).frame(width: 28, height: 28).background(chromePillFill, in: Circle())
                        VStack(alignment: .leading, spacing: 2) {
                            Text(title).font(.system(size: 13.5, weight: .semibold)).foregroundStyle(.primary).lineLimit(1)
                            HStack(spacing: 5) {
                                Text(badge.0).font(.system(size: 10, weight: .semibold)).wallPullPill(foreground: badge.1, fill: badge.1.opacity(0.14), hPad: 6, vPad: 1.5)
                                if let countText { Text(countText).font(.system(size: 10.5, design: .monospaced)).foregroundStyle(.secondary) }
                            }
                        }
                        Spacer(minLength: 4)
                    }
                    .frame(minHeight: 34).contentShape(Rectangle())
                }.buttonStyle(.plain)

                Button(action: onSolo) {
                    Text(isSoloed ? "还原" : "独显").font(.system(size: 11.5, weight: .semibold))
                        .wallPullPill(foreground: isSoloed ? .white : .primary, fill: isSoloed ? vault.accentColor : chromePillFill, hPad: 10, height: 28)
                        .wallPullMinimumHitArea(32, horizontal: false)
                }.buttonStyle(.plain)

                if subLayers.count > 1 {
                    Button { if isExpanded { expandedGroups.remove(key) } else { expandedGroups.insert(key) } } label: {
                        Image(systemName: isExpanded ? "chevron.up" : "chevron.down").font(.system(size: 11.5, weight: .bold)).foregroundStyle(.secondary).frame(width: 28, height: 28).wallPullMinimumHitArea(32, horizontal: false)
                    }.buttonStyle(.plain)
                    .accessibilityLabel(isExpanded ? "收起子图层" : "展开子图层")
                }
            }
            if isExpanded && subLayers.count > 1 {
                VStack(spacing: 4) {
                    ForEach(subLayers) { layer in
                        let on = visibleLayerIndices.contains(layer.index)
                        Button { if on { visibleLayerIndices.remove(layer.index) } else { visibleLayerIndices.insert(layer.index) }; triggerRecomposite() } label: {
                            HStack(spacing: 8) {
                                Image(systemName: on ? "checkmark.circle.fill" : "circle").font(.system(size: 13)).foregroundStyle(on ? vault.accentColor : Color.secondary)
                                Text(layer.name).font(.system(size: 12)).foregroundStyle(on ? Color.primary : Color.secondary).lineLimit(1)
                                Spacer()
                            }
                            .padding(.horizontal, 8).padding(.vertical, 7).frame(minHeight: 32).contentShape(Rectangle())
                        }.buttonStyle(.plain)
                    }
                }.padding(.leading, 18)
            }
        }
        .padding(10).wallPullCard(effectiveScheme, radius: 13).opacity(isOn ? 1 : 0.65)
    }

    private var bottomDock: some View {
        CenteredAdaptiveDock {
            studioSurface(in: Capsule()) {
                HStack(spacing: 10) {
                    WallPullPillButton(title: "复制透明图（贴微信）", systemImage: "doc.on.doc.fill", foreground: .white, fill: vault.accentColor, hPad: 15) {
                        if let img = compositedImage { vault.copyUIImageLosslessToClipboard(img) }
                    }.disabled(compositedImage == nil)
                    WallPullPillButton(title: "保存拆图入库", systemImage: "tray.and.arrow.down.fill", fill: chromePillFill) {
                        guard let img = compositedImage else { return }
                        Task { _ = await vault.importCutoutImage(img, title: "\(item.title) · 拆图", isTransparent: !includeBackground, contentRating: item.contentRating) }
                    }.disabled(compositedImage == nil)
                    WallPullPillButton(title: "存入相册", systemImage: "square.and.arrow.down", fill: chromePillFill) {
                        guard let img = compositedImage else { return }; Task { await vault.saveUIImageToPhotos(img) }
                    }.disabled(compositedImage == nil)
                    WallPullPillButton(title: "比例裁切", systemImage: "crop", fill: chromePillFill) { showCropSheet = true }
                        .disabled(compositedImage == nil || isRendering)
                    if characterGroupsCount > 0 {
                        WallPullPillButton(
                            title: isBatchExportingCharacters ? "正在导出…" : "导出全部角色立绘 (\(characterGroupsCount))",
                            systemImage: "person.2.crop.square.stack", fill: chromePillFill, isBusy: isBatchExportingCharacters
                        ) { batchExportTask?.cancel(); batchExportTask = Task { await exportAllCharacterCutouts() } }
                        .disabled(isBatchExportingCharacters)
                    }
                }.padding(.horizontal, 12).padding(.vertical, 8)
            }.shadow(color: .black.opacity(0.18), radius: 14, y: 5)
        }.padding(.horizontal, 16).padding(.bottom, 6)
    }

    // MARK: - Rendering & Session Logic
    private func resolveOfflineBundle() async -> OfflineStudioBundle? {
        if let existing = offlineBundle { return existing }
        let dir = vault.studioItemDir(for: item.id)
        return await Task.detached(priority: .userInitiated) { LocalVaultStore.loadOfflineStudioBundle(from: dir) }.value
    }
    private func compositeOffline(_ bundle: OfflineStudioBundle, keys: Set<String>, trim: Bool) async -> UIImage? {
        let dir = vault.studioItemDir(for: item.id)
        return await Task.detached(priority: .userInitiated) { LocalVaultStore.compositeOfflineStudioLayers(studioItemDir: dir, bundle: bundle, visibleGroupKeys: keys, trimBounds: trim) }.value
    }
    private func defaultOfflineKeys(for bundle: OfflineStudioBundle) -> Set<String> { Set(bundle.groups.filter(\.defaultVisible).map(\.key)) }

    private func exportAllCharacterCutouts() async {
        guard !isBatchExportingCharacters else { return }
        isBatchExportingCharacters = true; defer { isBatchExportingCharacters = false }
        var exported = 0
        if isOnlineMode, let m = onlineManifest, let peer = localSend.primaryPCPeer, let rid = item.remoteID {
            for g in m.groups where isCharacterRole(g.role) {
                let active = g.layerIndices.filter { visibleLayerIndices.contains($0) }
                let layers = active.isEmpty ? defaultLayerIndices(for: g, in: m) : active
                if let img = await localSend.renderStudioFrame(remoteID: rid, visibleLayers: layers, maxDimension: 2048, preserveTransparency: true, trimBounds: true, peer: peer),
                   await vault.importCutoutImage(img, title: "\(item.title) · \(g.title)", isTransparent: true, contentRating: item.contentRating) != nil { exported += 1 }
            }
        } else if let b = offlineBundle {
            for g in b.groups where isCharacterRole(g.role) {
                if let img = await compositeOffline(b, keys: [g.key], trim: true),
                   await vault.importCutoutImage(img, title: "\(item.title) · \(g.title)", isTransparent: true, contentRating: item.contentRating) != nil { exported += 1 }
            }
        }
        if exported > 0 { Haptics.notify(.success); vault.showToast("已批量导出 \(exported) 组透明角色立绘至离线壁纸库") }
        else { vault.showToast("未能导出有效角色立绘", isError: true) }
    }

    private func loadStudioSession() async {
        isRendering = true; statusMessage = nil
        if originalImage == nil {
            let src = vault.mediaURL(for: item), thumb = vault.thumbURL(for: item)
            originalImage = await Task.detached(priority: .userInitiated) {
                ImagePipeline.downsample(url: src, maxPixelSize: 2048, prepareForDisplay: true) ?? thumb.flatMap { ImagePipeline.downsample(url: $0, maxPixelSize: 2048, prepareForDisplay: true) }
            }.value
        }
        let existingOffline = await resolveOfflineBundle()
        if let peer = localSend.primaryPCPeer, let rid = item.remoteID, let manifest = await localSend.fetchStudioManifest(remoteID: rid, peer: peer) {
            onlineManifest = manifest; visibleLayerIndices = Set(manifest.layers.filter(\.defaultVisible).map(\.index))
            if let existingOffline { offlineBundle = existingOffline; visibleOfflineKeys = defaultOfflineKeys(for: existingOffline) }
            if manifest.groups.count <= 3 { expandedGroups = Set(manifest.groups.map(\.key)) }
            triggerRecomposite()
            if existingOffline == nil {
                offlineCacheTask?.cancel()
                offlineCacheTask = Task {
                    if let cached = await localSend.fetchAndCacheOfflineBundle(remoteID: rid, localItemID: item.id, peer: peer), !Task.isCancelled {
                        offlineBundle = cached; visibleOfflineKeys = defaultOfflineKeys(for: cached)
                    }
                }
            }
            return
        }
        if let bundle = existingOffline { offlineBundle = bundle; visibleOfflineKeys = defaultOfflineKeys(for: bundle); triggerRecomposite(); return }
        isRendering = false
        statusMessage = "请连接同一 Wi-Fi 下的电脑端 WallPull 以首次加载 2D 透视图层（加载后将自动缓存在平板本地支持离线拆图）"
    }

    private func restoreDefaults() {
        if let m = onlineManifest { visibleLayerIndices = Set(m.layers.filter(\.defaultVisible).map(\.index)) }
        if let b = offlineBundle { visibleOfflineKeys = defaultOfflineKeys(for: b) }
        triggerRecomposite()
    }

    private func stripBackgroundAndEffects() {
        trimBounds = true
        if let m = onlineManifest { visibleLayerIndices = Set(m.groups.filter { $0.role != "background" && $0.role != "effect" }.flatMap { defaultLayerIndices(for: $0, in: m) }) }
        if let b = offlineBundle { visibleOfflineKeys = Set(b.groups.filter { $0.role != "background" && $0.role != "effect" && ($0.defaultVisible || $0.role == "character") }.map(\.key)) }
        triggerRecomposite()
    }

    private func triggerRecomposite() {
        renderTask?.cancel()
        if isAllLayersHidden { compositedImage = nil; isRendering = false; compareMode = false; return }
        isRendering = true
        let activeLayers = Array(visibleLayerIndices), keepBG = includeBackground, shouldTrim = !compareMode && !keepBG && trimBounds

        renderTask = Task {
            try? await Task.sleep(nanoseconds: 55_000_000)
            guard !Task.isCancelled else { return }
            if let manifest = onlineManifest, let peer = localSend.primaryPCPeer, let rid = item.remoteID {
                if let img = await localSend.renderStudioFrame(remoteID: rid, visibleLayers: activeLayers, maxDimension: 2048, preserveTransparency: !keepBG, trimBounds: shouldTrim, peer: peer) {
                    guard !Task.isCancelled else { return }
                    compositedImage = img; isCompositedTrimmed = shouldTrim; isRendering = false; return
                }
                if let fallback = await resolveOfflineBundle() {
                    let activeGroups = Set(manifest.groups.filter { $0.layerIndices.contains(where: visibleLayerIndices.contains) }.map(\.key))
                    let img = await compositeOffline(fallback, keys: activeGroups, trim: shouldTrim)
                    guard !Task.isCancelled else { return }
                    onlineManifest = nil; offlineBundle = fallback; visibleOfflineKeys = activeGroups
                    if let img { compositedImage = img; isCompositedTrimmed = shouldTrim }
                    isRendering = false; vault.showToast("电脑连接已断开，已平滑切换为本地离线图层模式"); return
                }
                isRendering = false
                if compositedImage == nil { statusMessage = "与电脑端渲染连接中断，请刷新连接后重试" }
                else { vault.showToast("与电脑端实时渲染连接中断，已保留当前画面", isError: true) }
                return
            }
            guard let bundle = await resolveOfflineBundle() else {
                onlineManifest = nil; isRendering = false
                if compositedImage == nil { statusMessage = "与电脑端连接已断开，且本地暂无离线图层缓存" }
                return
            }
            let keys = offlineBundle != nil ? visibleOfflineKeys : Set(bundle.groups.filter { $0.defaultVisible || $0.role == "character" }.map(\.key))
            let img = await compositeOffline(bundle, keys: keys, trim: shouldTrim)
            guard !Task.isCancelled else { return }
            onlineManifest = nil
            if offlineBundle == nil { offlineBundle = bundle; visibleOfflineKeys = keys }
            compositedImage = img; isCompositedTrimmed = shouldTrim; isRendering = false
        }
    }
}
