import SwiftUI

enum LocalSendSheetTab: String, CaseIterable, Identifiable {
    case devices = "跨端连接", catalog = "从电脑挑图"
    var id: String { rawValue }
}

struct LocalSendSheetView: View {
    @ObservedObject var vault: LocalVaultStore
    @ObservedObject var localSend: LocalSendService
    let catalogFrameTracker: CardFrameTracker
    let onOpenCatalogPreview: (PCCatalogItem, [PCCatalogItem], LocalSendPeer, CGRect?, UIImage?) -> Void
    let onClose: () -> Void

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.horizontalSizeClass) private var hSizeClass
    @EnvironmentObject private var i18n: WallPullI18n

    @State private var tab: LocalSendSheetTab = .devices
    @State private var showQRScanner = false
    @State private var manualIP = ""
    @State private var catalogQuery = ""
    @State private var selectedCatalogIDs: Set<String> = []
    @State private var showPullAllConfirm = false
    @State private var pairingPinInput = ""
    @State private var isSubmittingPair = false
    @State private var pairingErrorText = ""
    @State private var pairingShakeCount = 0
    @State private var pairingTask: Task<Void, Never>?
    @State private var catalogTypeOpt: CatalogTypeOpt = .all
    @State private var catalogRatingOpt: CatalogRatingOpt = .all
    @State private var cachedFilteredCatalog: [PCCatalogItem] = []
    @State private var hasComputedFilter = false
    @State private var photoSendReq: PhotoSendRequest?

    private struct PhotoSendRequest: Identifiable {
        let id = UUID()
        let peer: LocalSendPeer
        let targetMode: String
    }

    private enum CatalogTypeOpt: String, CaseIterable, Identifiable {
        case all = "全部", image = "图片", video = "视频"
        var id: String { rawValue }
        var key: String { self == .all ? "all" : (self == .image ? "image" : "video") }
    }

    private enum CatalogRatingOpt: String, CaseIterable, Identifiable {
        case all = "全部分级", everyone = "全年龄", mature = "擦边/18+"
        var id: String { rawValue }
        func matches(_ raw: String?) -> Bool {
            let n = (raw ?? "Everyone").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            switch self {
            case .all: return true
            case .everyone: return n.isEmpty || n == "everyone"
            case .mature: return n == "questionable" || n == "mature"
            }
        }
    }

    private func computeFilteredCatalog() -> [PCCatalogItem] {
        let q = catalogQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return localSend.pcCatalog.filter {
            (catalogTypeOpt == .all || $0.mediaType == catalogTypeOpt.key)
                && catalogRatingOpt.matches($0.contentRating)
                && (q.isEmpty || $0.title.lowercased().contains(q))
        }
    }

    private func refreshFilteredCatalog(pruneSelection: Bool = false) {
        let next = computeFilteredCatalog()
        cachedFilteredCatalog = next
        hasComputedFilter = true
        if pruneSelection { selectedCatalogIDs.formIntersection(Set(next.map(\.id))) }
    }

    var body: some View {
        let filtered = hasComputedFilter ? cachedFilteredCatalog : computeFilteredCatalog()
        let unimported = filtered.filter { !vault.hasImportedCatalogItem($0) }
        let unimportedBytes = unimported.reduce(Int64(0)) { $0 + max(0, $1.fileSize) }

        ZStack {
            VStack(spacing: 0) {
                sheetHeader
                WallPullSegmentedPill(options: LocalSendSheetTab.allCases, selection: $tab, label: { $0 == .devices ? i18n.t.tabDevices : i18n.t.tabCatalog }, height: 36).padding(.bottom, 12)
                if tab == .devices { devicesTab } else { pcCatalogTab(filtered: filtered, unimported: unimported, unimportedBytes: unimportedBytes) }
            }
            if let targetPeer = localSend.pairingRequiredPeer {
                pairingPromptOverlay(for: targetPeer).transition(.opacity.combined(with: .scale(scale: 0.96)))
            }
        }
        .animation(.spring(response: 0.34, dampingFraction: 0.85), value: localSend.pairingRequiredPeer?.fingerprint)
        .onAppear {
            refreshFilteredCatalog()
            if let pc = localSend.primaryPCPeer, pc.isWallPullPC {
                if tab == .devices && !localSend.pcCatalog.isEmpty { tab = .catalog }
                else if localSend.pcCatalog.isEmpty { Task { await localSend.fetchPCCatalog(from: pc) } }
            }
        }
        .onDisappear { pairingTask?.cancel(); pairingTask = nil }
        .onChange(of: tab) { if $0 == .catalog, let pc = localSend.primaryPCPeer, pc.isWallPullPC { Task { await localSend.fetchPCCatalog(from: pc) } } }
        .onChange(of: localSend.pairingRequiredPeer?.fingerprint) { _ in
            pairingTask?.cancel(); pairingTask = nil; pairingPinInput = ""; pairingErrorText = ""; isSubmittingPair = false
        }
        .onChange(of: localSend.pcCatalog) { _ in refreshFilteredCatalog(pruneSelection: true) }
        .onChange(of: catalogQuery) { _ in refreshFilteredCatalog(pruneSelection: true) }
        .onChange(of: catalogTypeOpt) { _ in refreshFilteredCatalog(pruneSelection: true) }
        .onChange(of: catalogRatingOpt) { _ in refreshFilteredCatalog(pruneSelection: true) }
        .alert("确认一键全部收入", isPresented: $showPullAllConfirm) {
            Button("立即全部收入 (\(unimported.count) 项)") { if let pc = localSend.primaryPCPeer { startPullAndReturnToGallery(unimported, from: pc) } }
            Button("取消", role: .cancel) {}
        } message: { Text("共 \(unimported.count) 项未入库，约 \(formatFileSize(unimportedBytes))。") }
        .sheet(item: $photoSendReq) { req in
            PhotoLibraryPicker { urls, names in
                Task { await localSend.sendPickedFilesToPC(urls: urls, names: names, to: req.peer, targetMode: req.targetMode) }
            }
        }
        .fullScreenCover(isPresented: $showQRScanner) {
            WallPullQRScannerSheetView(
                localSend: localSend,
                accentColor: vault.accentColor,
                onPairedSuccess: { peer in
                    localSend.selectPeer(peer)
                    tab = .catalog
                    Task { await localSend.fetchPCCatalog(from: peer) }
                },
                onClose: { showQRScanner = false }
            )
            .environmentObject(i18n)
        }
    }

    private func pairingPromptOverlay(for peer: LocalSendPeer) -> some View {
        ZStack {
            Color.black.opacity(0.45).ignoresSafeArea().onTapGesture { if !isSubmittingPair { localSend.pairingRequiredPeer = nil } }
            VStack(alignment: .leading, spacing: 14) {
                HStack {
                    Text("配对「\(peer.alias)」").font(.system(size: 17, weight: .bold, design: .rounded)).lineLimit(1)
                    Spacer()
                    WallPullCircleButton(systemName: "xmark", size: 28, iconSize: 12.5, foreground: .secondary, fill: WallPullPalette.track(colorScheme)) {
                        localSend.pairingRequiredPeer = nil
                    }.disabled(isSubmittingPair)
                }
                Text("输入电脑「跨端互联」中显示的 4 位配对码").font(.system(size: 13)).foregroundStyle(.secondary)
                SegmentedPinInputView(pin: $pairingPinInput, isDisabled: isSubmittingPair, shakeTrigger: pairingShakeCount, hasError: !pairingErrorText.isEmpty, accentColor: vault.accentColor) { _ in submitPairing(with: peer) }
                    .frame(maxWidth: .infinity).padding(.vertical, 4)
                if !pairingErrorText.isEmpty { Text(pairingErrorText).font(.system(size: 12.5, weight: .medium)).foregroundStyle(.red) }
                HStack(spacing: 10) {
                    Spacer()
                    WallPullPillButton(title: "取消", fill: WallPullPalette.track(colorScheme), vPad: 8) { localSend.pairingRequiredPeer = nil }.disabled(isSubmittingPair)
                    WallPullPillButton(title: "确认配对", foreground: .white, fill: pairingPinInput.count == 4 ? vault.accentColor : .gray, hPad: 16, vPad: 8, isBusy: isSubmittingPair) {
                        submitPairing(with: peer)
                    }.disabled(isSubmittingPair || pairingPinInput.count != 4)
                }
            }
            .padding(20).frame(maxWidth: 340).wallPullCard(colorScheme, radius: 20)
            .shadow(color: .black.opacity(0.25), radius: 22, y: 10).padding(.horizontal, 12)
        }
    }

    private func submitPairing(with peer: LocalSendPeer) {
        guard !isSubmittingPair, pairingPinInput.count == 4 else { return }
        isSubmittingPair = true; pairingErrorText = ""; let pin = pairingPinInput
        pairingTask?.cancel()
        pairingTask = Task {
            let (ok, msg) = await localSend.pair(with: peer, pin: pin)
            guard !Task.isCancelled else { return }
            isSubmittingPair = false
            if ok { if tab == .catalog { Task { await localSend.fetchPCCatalog(from: peer) } } }
            else { pairingErrorText = msg; pairingShakeCount += 1; Haptics.notify(.error) }
        }
    }

    private func startPullAndReturnToGallery(_ list: [PCCatalogItem], from pc: LocalSendPeer) {
        onClose(); Task { await localSend.pullCatalogItemsToVault(list, from: pc) }
    }

    private var sheetHeader: some View {
        HStack {
            Text(i18n.t.lanTitle).font(.system(size: 22, weight: .bold, design: .rounded))
            Spacer()
            HStack(spacing: 8) {
                WallPullPillButton(
                    title: i18n.t.scanQRPair, systemImage: "qrcode.viewfinder", fontSize: 13,
                    foreground: .white, fill: vault.accentColor, hPad: 13, height: 34
                ) { showQRScanner = true }
                WallPullPillButton(
                    title: i18n.t.refreshScan, systemImage: "arrow.clockwise", fontSize: 13,
                    fill: WallPullPalette.track(colorScheme), border: WallPullPalette.hairline(colorScheme), hPad: 12, height: 34, isBusy: localSend.isScanning
                ) { Task { await localSend.scanNetwork() } }
                WallPullCircleButton(systemName: "xmark", fill: WallPullPalette.track(colorScheme), action: onClose)
            }
        }
        .padding(.horizontal, hSizeClass == .compact ? 16 : 24).padding(.top, 18).padding(.bottom, 12)
    }

    private var devicesTab: some View {
        ScrollView {
            VStack(spacing: 16) {
                WallPullSectionCard(title: i18n.t.localReceiver, icon: "dot.radiowaves.left.and.right", badge: "\(localSend.localIP):\(String(localSend.listeningPort))") {
                    VStack(alignment: .leading, spacing: 10) {
                        HStack {
                            Text(vault.deviceAlias).font(.system(size: 16, weight: .semibold)).lineLimit(1)
                            Spacer()
                            HStack(spacing: 6) { Circle().fill(Color.green).frame(width: 8, height: 8); Text(i18n.t.standby).font(.system(size: 12.5, weight: .semibold)) }
                                .wallPullPill(foreground: .green, fill: Color.green.opacity(0.12), hPad: 10, vPad: 5)
                        }
                        Divider()
                        HStack(spacing: 10) {
                            Text(i18n.t.pairPin).font(.system(size: 13, weight: .medium)).foregroundStyle(.secondary)
                            Text(localSend.pairPin).font(.system(size: 14, weight: .bold, design: .monospaced))
                                .wallPullPill(foreground: vault.accentColor, fill: vault.accentColor.opacity(0.12), hPad: 10, vPad: 4)
                            WallPullPillButton(title: i18n.t.rotatePin, fontSize: 12.5, fill: WallPullPalette.track(colorScheme), hPad: 10, vPad: 4) { localSend.rotatePairPin() }
                            Spacer(minLength: 4)
                            if !localSend.trustedPeers.isEmpty {
                                WallPullPillButton(title: i18n.t.unpairAll(localSend.trustedPeers.count), fontSize: 12, foreground: .red, fill: Color.red.opacity(0.10), hPad: 10, vPad: 4) { localSend.clearTrustedPeers() }
                            }
                        }
                    }
                }

                WallPullSectionCard(title: i18n.t.onlineDevices(localSend.peers.count), icon: "desktopcomputer") {
                    if localSend.peers.isEmpty {
                        Text(i18n.t.noPeers).font(.system(size: 13)).foregroundStyle(.secondary)
                    } else {
                        VStack(spacing: 10) {
                            ForEach(localSend.peers) { peer in
                                HStack(spacing: 10) {
                                    Image(systemName: peer.isWallPullPC ? "desktopcomputer" : "arrow.triangle.2.circlepath.circle")
                                        .font(.system(size: 19, weight: .semibold)).foregroundStyle(peer.isWallPullPC ? vault.accentColor : Color.secondary)
                                        .frame(width: 36, height: 36).background(WallPullPalette.elevatedPill(colorScheme), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                                    VStack(alignment: .leading, spacing: 2) {
                                        HStack(spacing: 6) {
                                            Text(peer.alias).font(.system(size: 15, weight: .semibold)).lineLimit(1)
                                            Text(peer.isWallPullPC ? "WallPull 电脑" : (peer.deviceModel ?? "WallPull")).font(.system(size: 10.5, weight: .semibold))
                                                .wallPullPill(fill: (peer.isWallPullPC ? vault.accentColor : .secondary).opacity(0.14), hPad: 7, vPad: 2)
                                        }
                                        Text("\(peer.scheme.uppercased()) · \(peer.ip):\(String(peer.port))").font(.system(size: 12, design: .monospaced)).foregroundStyle(.secondary).lineLimit(1)
                                    }.layoutPriority(-1)
                                    Spacer(minLength: 4)
                                    if peer.isWallPullPC {
                                        Menu {
                                            Button { photoSendReq = PhotoSendRequest(peer: peer, targetMode: "vault") } label: {
                                                Label("推入电脑壁纸库", systemImage: "photo.on.rectangle.angled")
                                            }
                                            Button { photoSendReq = PhotoSendRequest(peer: peer, targetMode: "desktop") } label: {
                                                Label("直接设为电脑桌面", systemImage: "desktopcomputer")
                                            }
                                            Button { photoSendReq = PhotoSendRequest(peer: peer, targetMode: "clipboard") } label: {
                                                Label("发送到电脑剪贴板", systemImage: "doc.on.clipboard")
                                            }
                                        } label: {
                                            Label("传给电脑", systemImage: "arrow.up.circle.fill")
                                                .font(.system(size: 13, weight: .semibold))
                                                .wallPullPill(foreground: vault.accentColor, fill: vault.accentColor.opacity(0.13), hPad: 11, vPad: 7)
                                        }
                                        WallPullPillButton(title: "挑图入库", fontSize: 13, foreground: .white, fill: vault.accentColor, hPad: 13, vPad: 7) { localSend.selectPeer(peer); tab = .catalog }
                                    }
                                }
                                .padding(12).wallPullCard(colorScheme, radius: 14, elevated: true)
                            }
                        }
                    }
                }

                WallPullSectionCard(title: i18n.t.manualIPTitle, icon: "link") {
                    HStack(spacing: 10) {
                        TextField("如 192.168.1.8", text: $manualIP).keyboardType(.numbersAndPunctuation).autocorrectionDisabled()
                            .padding(.horizontal, 12).padding(.vertical, 9).wallPullCard(colorScheme, radius: 11, elevated: true)
                        WallPullPillButton(title: i18n.t.connectBtn, fill: WallPullPalette.track(colorScheme), border: WallPullPalette.hairline(colorScheme), hPad: 16) {
                            Task { if await localSend.connectManualIP(manualIP) { manualIP = "" } }
                        }
                        WallPullPillButton(title: i18n.t.scanBtn, systemImage: "qrcode.viewfinder", foreground: .white, fill: vault.accentColor, hPad: 14) {
                            showQRScanner = true
                        }
                    }
                }
            }
            .padding(.horizontal, hSizeClass == .compact ? 14 : 24).padding(.bottom, 32)
        }
    }

    private func catalogToolbar(for pc: LocalSendPeer, pendingList: [PCCatalogItem], unimportedBytes: Int64) -> some View {
        let hPad: CGFloat = hSizeClass == .compact ? 14 : 24
        let pendingIDs = Set(pendingList.map(\.id)), allSelected = !pendingIDs.isEmpty && pendingIDs.isSubset(of: selectedCatalogIDs)
        let isBusy = !localSend.activePullIDs.isEmpty
        return VStack(spacing: 8) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    HStack(spacing: 6) {
                        Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                        StableTextField(placeholder: "搜索壁纸名称…", text: $catalogQuery, fontSize: 14).frame(minWidth: 110, maxWidth: 170).frame(height: 24)
                        if !catalogQuery.isEmpty { Button { catalogQuery = "" } label: { Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary) }.accessibilityLabel("清空搜索词") }
                    }
                    .padding(.horizontal, 11).frame(height: 34)
                    .background(WallPullPalette.cardSurface(colorScheme), in: Capsule())
                    .overlay(Capsule().strokeBorder(WallPullPalette.hairline(colorScheme), lineWidth: 1))

                    WallPullSegmentedPill(options: CatalogTypeOpt.allCases, selection: $catalogTypeOpt, label: \.rawValue, height: 34).fixedSize(horizontal: true, vertical: false)
                    WallPullSegmentedPill(options: CatalogRatingOpt.allCases, selection: $catalogRatingOpt, label: \.rawValue, height: 34).fixedSize(horizontal: true, vertical: false)
                    WallPullCircleButton(systemName: "arrow.clockwise", fill: WallPullPalette.track(colorScheme)) { Task { await localSend.fetchPCCatalog(from: pc) } }
                }
                .padding(.horizontal, hPad)
            }
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    WallPullPillButton(title: allSelected ? "取消全选" : "全选未入库", fontSize: 12.5, fill: WallPullPalette.track(colorScheme), border: WallPullPalette.hairline(colorScheme), hPad: 12, height: 34) {
                        if allSelected { selectedCatalogIDs.subtract(pendingIDs) } else { selectedCatalogIDs.formUnion(pendingIDs) }
                    }
                    WallPullPillButton(
                        title: isBusy ? "传输中…" : (pendingList.isEmpty ? "已全部入库" : "一键全部收入 (\(pendingList.count) · \(formatFileSize(unimportedBytes)))"),
                        systemImage: "tray.and.arrow.down.fill", fontSize: 12.5,
                        foreground: (pendingList.isEmpty || isBusy) ? .secondary : .white,
                        fill: (pendingList.isEmpty || isBusy) ? WallPullPalette.track(colorScheme) : vault.accentColor, hPad: 13, height: 34
                    ) { if pendingList.count > 30 { showPullAllConfirm = true } else { startPullAndReturnToGallery(pendingList, from: pc) } }
                    .disabled(pendingList.isEmpty || isBusy)
                }
                .padding(.horizontal, hPad)
            }
        }
    }

    private func pcCatalogTab(filtered: [PCCatalogItem], unimported: [PCCatalogItem], unimportedBytes: Int64) -> some View {
        let hPad: CGFloat = hSizeClass == .compact ? 14 : 24
        return Group {
            if let pc = localSend.primaryPCPeer, pc.isWallPullPC {
                VStack(spacing: 12) {
                    catalogToolbar(for: pc, pendingList: unimported, unimportedBytes: unimportedBytes)
                    if localSend.isLoadingCatalog && localSend.pcCatalog.isEmpty {
                        Spacer(); ProgressView("正在读取电脑端壁纸目录…"); Spacer()
                    } else if let errMsg = localSend.catalogErrorMessage, localSend.pcCatalog.isEmpty {
                        catalogEmptyState(icon: "wifi.exclamationmark", title: errMsg, buttonTitle: "重试") { Task { await localSend.fetchPCCatalog(from: pc) } }
                    } else if localSend.pcCatalog.isEmpty && !localSend.isPeerTrusted(pc) {
                        catalogEmptyState(icon: "lock.shield", tint: vault.accentColor, title: "需要输入配对码连接「\(pc.alias)」", buttonTitle: "输入配对码") { localSend.pairingRequiredPeer = pc }
                    } else if filtered.isEmpty && !localSend.pcCatalog.isEmpty {
                        catalogEmptyState(icon: "line.3.horizontal.decrease.circle", title: "当前筛选条件下没有匹配的电脑壁纸", buttonTitle: "重置筛选条件") {
                            catalogQuery = ""; catalogTypeOpt = .all; catalogRatingOpt = .all
                        }
                    } else {
                        ScrollView {
                            let filterSig = "\(catalogTypeOpt.rawValue)|\(catalogRatingOpt.rawValue)|\(catalogQuery)|\(filtered.count)".hashValue
                            LazyVGrid(columns: [GridItem(.adaptive(minimum: 150, maximum: 260), spacing: 14)], spacing: 16) {
                                ForEach(filtered) { item in
                                    let isSel = selectedCatalogIDs.contains(item.id)
                                    PCCatalogCardCell(
                                        item: item, thumbCacheKey: "\(pc.ip):\(item.id)", thumbRequest: localSend.makePCThumbRequest(for: item, peer: pc),
                                        thumbSession: localSend.lanURLSession, filterSignature: filterSig, isSelected: isSel,
                                        owned: vault.hasImportedCatalogItem(item), isPullingThis: localSend.activePullIDs.contains(item.id),
                                        anyPullActive: !localSend.activePullIDs.isEmpty, accentColor: vault.accentColor, colorScheme: colorScheme,
                                        catalogFrameTracker: catalogFrameTracker,
                                        onToggleSelect: { if isSel { selectedCatalogIDs.remove(item.id) } else { selectedCatalogIDs.insert(item.id) }; Haptics.impact(.light) },
                                        onPreview: { onOpenCatalogPreview(item, filtered, pc, catalogFrameTracker.rect(for: "cat_\(item.id)"), localSend.cachedThumbImage(for: item, peer: pc)) },
                                        onPullSingle: { Task { await localSend.pullCatalogItemsToVault([item], from: pc) } },
                                        onUnauthorized: { if localSend.pairingRequiredPeer == nil { localSend.pairingRequiredPeer = pc } }
                                    ).equatable()
                                }
                            }
                            .padding(.horizontal, hPad).padding(.top, 6).padding(.bottom, selectedCatalogIDs.isEmpty ? 20 : 88)
                        }
                        if !selectedCatalogIDs.isEmpty {
                            HStack(spacing: 10) {
                                Text("已选 \(selectedCatalogIDs.count) 项").font(.system(size: 14, weight: .bold)).foregroundStyle(vault.accentColor)
                                WallPullPillButton(title: "清空", fill: WallPullPalette.track(colorScheme), vPad: 7) { selectedCatalogIDs.removeAll() }
                                WallPullPillButton(title: "批量收入平板 (\(selectedCatalogIDs.count))", foreground: .white, fill: vault.accentColor, hPad: 16, vPad: 7) {
                                    let chosen = filtered.filter { selectedCatalogIDs.contains($0.id) && !vault.hasImportedCatalogItem($0) }
                                    selectedCatalogIDs.removeAll(); startPullAndReturnToGallery(chosen, from: pc)
                                }.disabled(!localSend.activePullIDs.isEmpty)
                            }
                            .wallPullCenteredDock(border: WallPullPalette.hairline(colorScheme), hPad: 18, vPad: 10, outerHPad: hPad)
                            .padding(.bottom, 14)
                        }
                    }
                }
            } else {
                Spacer()
                VStack(spacing: 12) {
                    ZStack(alignment: .bottomTrailing) {
                        Image(systemName: "desktopcomputer").font(.system(size: 42)).foregroundStyle(.secondary)
                        Image(systemName: "exclamationmark.triangle.fill").font(.system(size: 18, weight: .bold)).foregroundStyle(.orange).offset(x: 6, y: 4)
                    }
                    Text("尚未连接电脑端 WallPull").font(.headline)
                    Text("请先在「跨端连接」里确认检测到你的 Windows 电脑端，即可直接从电脑挑图或一键全量收入本机离线库。")
                        .font(.subheadline).foregroundStyle(.secondary).multilineTextAlignment(.center).frame(maxWidth: 420)
                    WallPullPillButton(title: "前往设备连接", fontSize: 14, foreground: .white, fill: vault.accentColor, hPad: 18) { tab = .devices }
                }.padding(32)
                Spacer()
            }
        }
    }

    private func catalogEmptyState(icon: String, tint: Color = .secondary, title: String, buttonTitle: String, action: @escaping () -> Void) -> some View {
        VStack(spacing: 12) {
            Spacer()
            Image(systemName: icon).font(.system(size: 38)).foregroundStyle(tint)
            Text(title).font(.headline).multilineTextAlignment(.center)
            WallPullPillButton(title: buttonTitle, foreground: .white, fill: vault.accentColor, hPad: 18, vPad: 8, action: action)
            Spacer()
        }.padding(24)
    }
}

private struct PCCatalogCardCell: View, Equatable {
    let item: PCCatalogItem; let thumbCacheKey: String; let thumbRequest: URLRequest?; let thumbSession: URLSession
    let filterSignature: Int; let isSelected, owned, isPullingThis, anyPullActive: Bool
    let accentColor: Color; let colorScheme: ColorScheme; let catalogFrameTracker: CardFrameTracker
    let onToggleSelect, onPreview, onPullSingle, onUnauthorized: () -> Void

    static func == (l: PCCatalogCardCell, r: PCCatalogCardCell) -> Bool {
        l.item == r.item && l.thumbCacheKey == r.thumbCacheKey && l.thumbRequest == r.thumbRequest
            && l.filterSignature == r.filterSignature && l.isSelected == r.isSelected && l.owned == r.owned
            && l.isPullingThis == r.isPullingThis && l.anyPullActive == r.anyPullActive
            && l.accentColor == r.accentColor && l.colorScheme == r.colorScheme
    }

    private func tagBadge(_ text: String, bg: Color) -> some View {
        Text(text).font(.system(size: 9.5, weight: .bold)).wallPullPill(foreground: .white, fill: bg, hPad: 6, vPad: 2.5)
    }

    var body: some View {
        let crLower = (item.contentRating ?? "everyone").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        VStack(alignment: .leading, spacing: 8) {
            ZStack(alignment: .topTrailing) {
                Color.clear.aspectRatio(16.0 / 10.0, contentMode: .fit)
                    .overlay(AsyncThumbView.remote(cacheKey: thumbCacheKey, request: thumbRequest, session: thumbSession, isVideo: item.isVideo, onUnauthorized: onUnauthorized))
                    .background(CardAnchorView(id: "cat_\(item.id)", tracker: catalogFrameTracker))
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                VStack {
                    HStack(alignment: .top) {
                        Button(action: onToggleSelect) { SpringCheckBadge(checked: isSelected, accentColor: accentColor, size: 22).wallPullMinimumHitArea(22).padding(2) }.buttonStyle(.plain)
                            .accessibilityLabel(isSelected ? "取消选择 \(item.title)" : "选择 \(item.title)")
                        Spacer()
                        HStack(spacing: 4) {
                            if item.isPCFavorite { Image(systemName: "heart.fill").font(.system(size: 10, weight: .bold)).foregroundStyle(.white).padding(5).background(Color(hex: "#FF4D6D").opacity(0.92), in: Circle()) }
                            if owned { Text("✓ 已入库").font(.caption2.weight(.semibold)).wallPullPill(foreground: .white, fill: Color.green.opacity(0.88), hPad: 7, vPad: 3) }
                        }
                    }
                    Spacer()
                    HStack {
                        HStack(spacing: 4) {
                            if (item.assetCount ?? 1) > 1 { tagBadge("\(item.assetCount ?? 1) 张", bg: .black.opacity(0.6)) }
                            if item.supportsStudio { tagBadge("✦ 可拆", bg: accentColor.opacity(0.9)) }
                            if crLower == "mature" { tagBadge("18+", bg: Color(hex: "#EF4444").opacity(0.92)) }
                            else if crLower == "questionable" { tagBadge("擦边", bg: .orange.opacity(0.92)) }
                            if item.hasMusic { Image(systemName: "music.note").font(.system(size: 9.5, weight: .bold)).foregroundStyle(.white).padding(5).background(Color.black.opacity(0.55), in: Circle()) }
                        }
                        Spacer()
                        if item.isVideo { tagBadge(item.duration ?? "视频", bg: .black.opacity(0.6)) }
                    }
                }.padding(6)
            }
            .contentShape(Rectangle()).onTapGesture(perform: onPreview)

            Text(item.title).font(.system(size: 13.5, weight: .semibold)).lineLimit(1).frame(height: 17, alignment: .leading)
            HStack {
                Text("\(item.resolution ?? "") · \(formatFileSize(item.fileSize))").font(.system(size: 11)).foregroundStyle(.secondary).lineLimit(1)
                Spacer(minLength: 4)
                WallPullPillButton(
                    title: owned ? "已存在" : (isPullingThis ? "传输中" : "收入平板"), fontSize: 11.5,
                    foreground: (owned || isPullingThis) ? .secondary : .white,
                    fill: (owned || isPullingThis) ? WallPullPalette.track(colorScheme) : accentColor, hPad: 10, vPad: 4, action: onPullSingle
                ).disabled(owned || isPullingThis || anyPullActive)
            }.frame(height: 24)
        }
        .padding(10).wallPullCard(colorScheme, radius: 16, border: isSelected ? accentColor : nil, lineWidth: isSelected ? 2.5 : 1)
    }
}
