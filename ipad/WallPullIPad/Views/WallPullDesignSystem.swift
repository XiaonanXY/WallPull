import SwiftUI

enum WallPullPalette {
    static func canvas(_ scheme: ColorScheme) -> Color { scheme == .dark ? Color(hex: "#111114") : .white }
    static func cardSurface(_ scheme: ColorScheme) -> Color { scheme == .dark ? Color(hex: "#1B1B1F") : Color(hex: "#F6F6F7") }
    static func elevatedPill(_ scheme: ColorScheme) -> Color { scheme == .dark ? Color(hex: "#26262C") : .white }
    static func track(_ scheme: ColorScheme) -> Color { Color.primary.opacity(scheme == .dark ? 0.08 : 0.05) }
    static func hairline(_ scheme: ColorScheme) -> Color { Color.primary.opacity(scheme == .dark ? 0.12 : 0.085) }
}

private struct WallPullGlassDockModifier: ViewModifier {
    let border: Color; let hPad: CGFloat; let vPad: CGFloat
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

    func body(content: Content) -> some View {
        let padded = content.padding(.horizontal, hPad).padding(.vertical, vPad)
        Group {
            if reduceTransparency { padded.background(WallPullPalette.elevatedPill(colorScheme), in: Capsule()) }
            else { padded.background(.ultraThinMaterial, in: Capsule()) }
        }
        .overlay(Capsule().strokeBorder(border, lineWidth: 1))
    }
}

// MARK: - Shared Pill, Card & Circle Button Styling Helpers
extension View {
    func wallPullPill(foreground: Color = .primary, fill: Color, border: Color? = nil, hPad: CGFloat = 13, vPad: CGFloat = 7, height: CGFloat? = nil) -> some View {
        foregroundStyle(foreground).fixedSize(horizontal: true, vertical: false)
            .padding(.horizontal, hPad).padding(.vertical, height == nil ? vPad : 0).frame(height: height)
            .background(fill, in: Capsule())
            .overlay(Capsule().strokeBorder(border ?? .clear, lineWidth: border == nil ? 0 : 1))
    }
    func wallPullCard(_ scheme: ColorScheme, radius: CGFloat = 14, border: Color? = nil, lineWidth: CGFloat = 1, elevated: Bool = false) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        return background(shape.fill(elevated ? WallPullPalette.elevatedPill(scheme) : WallPullPalette.cardSurface(scheme)))
            .overlay(shape.strokeBorder(border ?? WallPullPalette.hairline(scheme), lineWidth: lineWidth))
    }
    func wallPullGlassDock(border: Color, hPad: CGFloat = 12, vPad: CGFloat = 7) -> some View {
        modifier(WallPullGlassDockModifier(border: border, hPad: hPad, vPad: vPad))
    }
    func wallPullCenteredDock(border: Color, hPad: CGFloat = 12, vPad: CGFloat = 7, outerHPad: CGFloat = 12) -> some View {
        CenteredAdaptiveDock { wallPullGlassDock(border: border, hPad: hPad, vPad: vPad) }.padding(.horizontal, outerHPad)
    }
}

struct WallPullPillButton: View {
    let title: String
    var systemImage: String? = nil; var fontSize: CGFloat = 13.5; var foreground: Color = .primary
    var fill: Color; var border: Color? = nil; var hPad: CGFloat = 14; var vPad: CGFloat = 9
    var height: CGFloat? = nil; var isBusy = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                if isBusy { ProgressView().controlSize(.small).tint(foreground) }
                else if let systemImage { Image(systemName: systemImage) }
                if !title.isEmpty { Text(title) }
            }
            .font(.system(size: fontSize, weight: .semibold, design: .rounded))
            .wallPullPill(foreground: foreground, fill: fill, border: border, hPad: hPad, vPad: vPad, height: height)
        }.buttonStyle(StickerPressButtonStyle())
    }
}

struct WallPullCircleButton: View {
    private static let defaultAccessibilityLabels: [String: String] = [
        "xmark": "关闭",
        "arrow.clockwise": "刷新",
        "gearshape.fill": "设置",
        "trash": "删除",
        "info.circle": "详细信息",
        "play.fill": "播放",
        "pause.fill": "暂停",
        "speaker.slash.fill": "取消静音",
        "speaker.wave.2.fill": "静音",
        "repeat": "切换循环模式",
        "repeat.1": "单曲循环",
        "sparkles.rectangle.stack": "相似壁纸体检",
        "sidebar.right": "图层面板",
        "sun.max.fill": "切换到浅色模式",
        "moon.fill": "切换到暗色模式",
        "arrow.down.right.and.arrow.up.left": "适应画面",
        "arrow.up.left.and.arrow.down.right": "铺满画面",
    ]

    let systemName: String
    var size: CGFloat = 34; var iconSize: CGFloat = 13.5; var weight: Font.Weight = .bold
    var foreground: Color = .primary; var fill: Color
    var accessibilityLabelText: String? = nil
    var expandHorizontalHitArea = true
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: systemName).font(.system(size: iconSize, weight: weight))
                .foregroundStyle(foreground).frame(width: size, height: size).background(fill, in: Circle())
                .wallPullMinimumHitArea(size, horizontal: expandHorizontalHitArea)
        }
        .buttonStyle(StickerPressButtonStyle())
        .accessibilityLabel(accessibilityLabelText ?? Self.defaultAccessibilityLabels[systemName] ?? systemName)
    }
}

struct WallPullSegmentedPill<Option: Identifiable & Hashable>: View {
    let options: [Option]; @Binding var selection: Option; let label: (Option) -> String
    var height: CGFloat = 34; var lightOnDarkBackdrop = false
    @Environment(\.colorScheme) private var colorScheme
    @Namespace private var pillNS

    var body: some View {
        let track = lightOnDarkBackdrop ? Color.white.opacity(0.14) : WallPullPalette.track(colorScheme)
        let border = lightOnDarkBackdrop ? Color.white.opacity(0.18) : WallPullPalette.hairline(colorScheme)
        HStack(spacing: 2) {
            ForEach(options) { opt in
                let isSelected = opt == selection
                Button { withAnimation(.spring(response: 0.28, dampingFraction: 0.85)) { selection = opt }; Haptics.impact(.light) } label: {
                    Text(label(opt)).font(.system(size: 13.5, weight: .semibold, design: .rounded))
                        .foregroundStyle(lightOnDarkBackdrop ? (isSelected ? Color(hex: "#18181B") : Color.white.opacity(0.78)) : (isSelected ? Color.primary : Color.secondary))
                        .lineLimit(1).fixedSize(horizontal: true, vertical: false).padding(.horizontal, 13).frame(height: height - 6)
                        .background {
                            if isSelected {
                                Capsule().fill(lightOnDarkBackdrop ? Color.white : WallPullPalette.elevatedPill(colorScheme))
                                    .shadow(color: .black.opacity(colorScheme == .dark ? 0.35 : 0.08), radius: 2, y: 1)
                                    .matchedGeometryEffect(id: "wp_seg_pill", in: pillNS)
                            }
                        }
                }.buttonStyle(.plain)
            }
        }
        .padding(3).frame(height: height).background(track, in: Capsule()).overlay(Capsule().strokeBorder(border, lineWidth: 1))
    }
}

struct WallPullUtilityIsland<Content: View>: View {
    @ViewBuilder let content: () -> Content
    @Environment(\.colorScheme) private var colorScheme
    var body: some View {
        HStack(spacing: 2) { content() }.padding(3).frame(height: 36)
            .background(WallPullPalette.track(colorScheme), in: Capsule())
            .overlay(Capsule().strokeBorder(WallPullPalette.hairline(colorScheme), lineWidth: 1))
    }
}

struct WallPullIslandDivider: View {
    var body: some View { Rectangle().fill(Color.primary.opacity(0.12)).frame(width: 1, height: 14).padding(.horizontal, 2) }
}

struct WallPullSectionCard<Content: View>: View {
    let title: String; var icon: String? = nil, badge: String? = nil
    var contentPadding: CGFloat = 20, contentSpacing: CGFloat = 14
    @ViewBuilder let content: () -> Content
    @Environment(\.colorScheme) private var colorScheme
    var body: some View {
        VStack(alignment: .leading, spacing: contentSpacing) {
            HStack(spacing: 6) {
                if let icon { Image(systemName: icon).font(.system(size: 12, weight: .bold)).foregroundStyle(.secondary) }
                Text(title).font(.system(size: 12, weight: .semibold)).foregroundStyle(.secondary)
                Spacer()
                if let badge {
                    Text(badge).font(.system(size: 11.5, weight: .medium, design: .monospaced)).foregroundStyle(.secondary).lineLimit(1)
                        .wallPullPill(foreground: .secondary, fill: WallPullPalette.elevatedPill(colorScheme), border: WallPullPalette.hairline(colorScheme), hPad: 9, vPad: 3)
                }
            }
            content()
        }.padding(contentPadding).frame(maxWidth: .infinity, alignment: .leading).wallPullCard(colorScheme, radius: 18)
    }
}

struct WallPullSwitchRow: View {
    let title: String; @Binding var isOn: Bool; let accentColor: Color
    var body: some View {
        HStack(alignment: .center, spacing: 14) {
            Text(title).font(.system(size: 15, weight: .semibold))
            Spacer(minLength: 10); Toggle(title, isOn: $isOn).labelsHidden().tint(accentColor)
        }
    }
}

struct WallPullColorSwatchRow: View {
    @Binding var selectedHex: String; let palette: [String]
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.horizontalSizeClass) private var hSizeClass
    @State private var hexInput: String

    init(selectedHex: Binding<String>, palette: [String]) {
        self._selectedHex = selectedHex
        self.palette = palette
        self._hexInput = State(initialValue: selectedHex.wrappedValue)
    }

    var body: some View {
        let swatches = HStack(spacing: 12) {
            ForEach(palette, id: \.self) { hex in
                let active = selectedHex.caseInsensitiveCompare(hex) == .orderedSame
                Button { selectedHex = hex; hexInput = hex; Haptics.impact(.light) } label: {
                    Circle().fill(Color(hex: hex)).frame(width: 28, height: 28)
                        .overlay(Circle().strokeBorder(WallPullPalette.canvas(colorScheme), lineWidth: 2.5))
                        .overlay(Circle().strokeBorder(active ? Color(hex: hex) : WallPullPalette.hairline(colorScheme), lineWidth: active ? 2.5 : 1).scaleEffect(active ? 1.24 : 1.04))
                }.buttonStyle(.plain)
            }
            Divider().frame(height: 22).padding(.horizontal, 2)
            HStack(spacing: 7) {
                Circle().fill(Color(hex: selectedHex)).frame(width: 16, height: 16).overlay(Circle().strokeBorder(WallPullPalette.hairline(colorScheme), lineWidth: 1))
                TextField("#7C3AED", text: $hexInput).font(.system(size: 12.5, weight: .semibold, design: .monospaced))
                    .textInputAutocapitalization(.characters).autocorrectionDisabled().frame(width: 78)
                    .onChange(of: hexInput) { if let valid = normalizeHexColor($0) { selectedHex = valid } }
            }.wallPullPill(fill: WallPullPalette.elevatedPill(colorScheme), border: WallPullPalette.hairline(colorScheme), hPad: 10, height: 32)
        }.padding(.horizontal, 5).padding(.vertical, 5)

        Group {
            if hSizeClass == .compact {
                ScrollView(.horizontal, showsIndicators: false) { swatches }
            } else {
                swatches
            }
        }
        .onChange(of: selectedHex) { if normalizeHexColor(hexInput) != $0 { hexInput = $0 } }
    }
}

enum WallPullModalPhase { case entering, open, exiting }

struct WallPullCenteredModal<Content: View>: View {
    var maxWidth: CGFloat = 960, maxHeight: CGFloat = 720
    let onDismiss: () -> Void
    @ViewBuilder let content: (@escaping () -> Void) -> Content
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var phase: WallPullModalPhase = .entering

    private func triggerAnimatedDismiss() {
        guard phase != .exiting else { return }
        let dur: Double = reduceMotion ? 0.10 : 0.25
        withAnimation(reduceMotion ? .easeOut(duration: dur) : .timingCurve(0.32, 0.72, 0, 1, duration: dur)) { phase = .exiting }
        DispatchQueue.main.asyncAfter(deadline: .now() + dur) { withoutAnimation(onDismiss) }
    }

    var body: some View {
        GeometryReader { geo in
            let w = min(maxWidth, max(280, geo.size.width - (geo.size.width < 420 ? 16 : 44)))
            let h = min(maxHeight, max(220, geo.size.height - (geo.size.height < 500 ? 16 : 28)))
            let scale: CGFloat = reduceMotion ? 1 : (phase == .open ? 1 : (phase == .entering ? 0.92 : 0.95))
            let deg: Double = reduceMotion ? 0 : (phase == .open ? 0 : (phase == .entering ? 13 : 8))
            let yOff: CGFloat = reduceMotion ? 0 : (phase == .open ? 0 : (phase == .entering ? 20 : 14))
            let modalShape = RoundedRectangle(cornerRadius: 24, style: .continuous)
            ZStack {
                Color.black.opacity(colorScheme == .dark ? 0.56 : 0.34).ignoresSafeArea()
                    .opacity(phase == .open ? 1 : 0).onTapGesture { triggerAnimatedDismiss() }
                // Preserve exact 1.0.5 3D tilt + 22pt shadow feel; attach shadow to the backing shape
                // so CoreAnimation avoids re-masking the entire modal subtree offscreen every frame.
                content(triggerAnimatedDismiss).frame(width: w, height: h)
                    .background(WallPullPalette.canvas(colorScheme))
                    .clipShape(modalShape)
                    .overlay(modalShape.strokeBorder(WallPullPalette.hairline(colorScheme), lineWidth: 1))
                    .background(modalShape.fill(WallPullPalette.canvas(colorScheme)).shadow(color: .black.opacity(0.24), radius: 22, y: 12))
                    .opacity(phase == .open ? 1 : 0).scaleEffect(scale)
                    .rotation3DEffect(.degrees(deg), axis: (x: 1, y: 0, z: 0), anchor: UnitPoint(x: 0.5, y: 0.6), perspective: 0.42)
                    .offset(y: yOff)
            }
            .frame(width: geo.size.width, height: geo.size.height).allowsHitTesting(phase != .exiting)
            .onAppear {
                withAnimation(reduceMotion ? .easeOut(duration: 0.14) : .interpolatingSpring(mass: 1.08, stiffness: 140, damping: 23)) { phase = .open }
            }
        }
    }
}

struct WallPullToastCapsule: View {
    let toast: ToastBannerState
    @Environment(\.colorScheme) private var colorScheme
    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: toast.isError ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                .font(.system(size: 14, weight: .bold)).foregroundStyle(toast.isError ? Color.orange : Color.green)
            Text(toast.message).font(.system(size: 13.5, weight: .semibold, design: .rounded)).lineLimit(2)
        }
        .wallPullGlassDock(border: WallPullPalette.hairline(colorScheme), hPad: 16, vPad: 10)
        .shadow(color: .black.opacity(0.16), radius: 14, y: 6)
    }
}

struct MusicClockText: View {
    @ObservedObject var clock: MusicPlaybackClock
    var body: some View { Text("\(formatClock(clock.currentTime)) / \(formatClock(clock.duration))").monospacedDigit() }
}

struct PeerSendDialogHost: View {
    @ObservedObject var localSend: LocalSendService
    let vault: LocalVaultStore
    @Binding var isPresented: Bool
    let targets: [VaultItem]
    var overrideMediaURLs: [String: URL] = [:]

    var body: some View {
        Color.clear.frame(width: 0, height: 0)
            .confirmationDialog(localSend.peers.isEmpty ? "暂未检测到接收设备" : "发送到局域网设备", isPresented: $isPresented, titleVisibility: .visible) {
                ForEach(localSend.peers) { peer in
                    if targets.count == 1, let single = targets.first, peer.isWallPullPC {
                        Button("设为「\(peer.alias)」电脑桌面") {
                            Task {
                                if let rid = single.remoteID?.nilIfBlank, overrideMediaURLs[single.id] == nil {
                                    await localSend.remoteApplyOnPC(itemID: rid, to: peer)
                                } else {
                                    await localSend.sendVaultItems(targets, to: peer, targetMode: "desktop", overrideMediaURLs: overrideMediaURLs)
                                }
                            }
                        }
                    }
                    Button("发送原文件到「\(peer.alias)」(\(peer.ip))") {
                        Task { await localSend.sendVaultItems(targets, to: peer, targetMode: "vault", overrideMediaURLs: overrideMediaURLs) }
                    }
                    if targets.count == 1 && targets.first?.mediaType == .image {
                        Button("推至「\(peer.alias)」剪贴板") {
                            Task { await localSend.sendVaultItems(targets, to: peer, targetMode: "clipboard", overrideMediaURLs: overrideMediaURLs) }
                        }
                    }
                }
                if localSend.peers.isEmpty {
                    Button("立即扫描局域网设备") {
                        vault.showToast("正在扫描同 Wi-Fi 下的 WallPull 设备…")
                        Task { await localSend.scanNetwork() }
                    }
                }
                Button("取消", role: .cancel) {}
            } message: {
                if localSend.peers.isEmpty { Text("请确认电脑端 WallPull 已打开，且和 iPad 连接在同一个 Wi-Fi 下。") }
            }
    }
}

private struct ObservedFeedbackFloatingLayer: View {
    @ObservedObject var toastStore: VaultToastStore
    let accentColor: Color; let localSend: LocalSendService
    @ObservedObject var transferState: LocalSendTransferState
    @ObservedObject var musicPlayer: MusicPlayerManager
    var bottomPadding: CGFloat; var hideFloatingOverlap: Bool

    var body: some View {
        let showCapsule = transferState.transferProgress != nil || (musicPlayer.activeTrack != nil && !hideFloatingOverlap)
        VStack(spacing: 8) {
            if showCapsule {
                UnifiedFloatingActivityCapsule(localSend: localSend, musicPlayer: musicPlayer, accentColor: accentColor, hideMusicWhenObscured: hideFloatingOverlap)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
            if let toast = toastStore.toast {
                WallPullToastCapsule(toast: toast).allowsHitTesting(false).transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
        .padding(.horizontal, 16).padding(.bottom, bottomPadding).zIndex(999)
        .animation(.spring(response: 0.24, dampingFraction: 0.88), value: toastStore.toast)
        .animation(.spring(response: 0.24, dampingFraction: 0.88), value: transferState.transferProgress != nil)
        .animation(.spring(response: 0.22, dampingFraction: 0.9), value: showCapsule)
    }
}

extension View {
    func wallPullFeedbackOverlay(vault: LocalVaultStore, localSend: LocalSendService, musicPlayer: MusicPlayerManager? = nil, bottomPadding: CGFloat = 22, hideFloatingOverlap: Bool = false) -> some View {
        ZStack(alignment: .bottom) {
            self
            ObservedFeedbackFloatingLayer(
                toastStore: vault.toastStore, accentColor: vault.accentColor, localSend: localSend,
                transferState: localSend.transferState, musicPlayer: musicPlayer ?? .idlePlaceholder,
                bottomPadding: bottomPadding, hideFloatingOverlap: hideFloatingOverlap
            )
        }
    }
}

private struct DockAvailWidthKey: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { let n = nextValue(); if n > 0 { value = n } }
}

private struct DockContentWidthKey: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { let n = nextValue(); if n > 0 { value = n } }
}

/// Adaptive dock: mounts a plain centered container when content fits (preserving drag gestures & shadows)
/// and falls back to horizontal ScrollView only when content overflows available width.
struct CenteredAdaptiveDock<Content: View>: View {
    @ViewBuilder let content: () -> Content
    @State private var availWidth: CGFloat = 0
    @State private var contentWidth: CGFloat = 0

    private var needsScroll: Bool { availWidth > 0 && contentWidth > availWidth + 4 }

    var body: some View {
        let measured = content()
            .fixedSize(horizontal: true, vertical: false)
            .background(GeometryReader { Color.clear.preference(key: DockContentWidthKey.self, value: $0.size.width) })
        Group {
            if needsScroll {
                ScrollView(.horizontal, showsIndicators: false) { measured.frame(minWidth: availWidth) }
            } else {
                measured.frame(maxWidth: .infinity, alignment: .center)
            }
        }
        .frame(maxWidth: .infinity)
        .background(GeometryReader { Color.clear.preference(key: DockAvailWidthKey.self, value: $0.size.width) })
        .onPreferenceChange(DockAvailWidthKey.self) { if abs($0 - availWidth) > 1 { availWidth = $0 } }
        .onPreferenceChange(DockContentWidthKey.self) { if abs($0 - contentWidth) > 1 { contentWidth = $0 } }
    }
}
