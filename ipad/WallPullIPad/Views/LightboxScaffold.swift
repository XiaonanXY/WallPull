import SwiftUI
import UIKit

/// Isolated 8.3Hz video playback clock shared by WallpaperDetailView and PCCatalogPreviewView.
@MainActor
final class LightboxVideoClock: ObservableObject {
    @Published var currentSeconds: Double = 0
    @Published var durationSeconds: Double = 0
    func record(current: Double, duration: Double) { currentSeconds = current; if duration > 0 { durationSeconds = duration } }
    func reset(duration: Double = 0) { currentSeconds = 0; durationSeconds = duration }
}

private struct LightboxVideoScrubberRow: View {
    @ObservedObject var clock: LightboxVideoClock
    let fallbackDuration: Double; let accentColor, chromeForeground: Color
    let onSeek: (Double) -> Void; let onEditingChanged: (Bool) -> Void

    var body: some View {
        let total = max(clock.durationSeconds, fallbackDuration, 1)
        HStack(spacing: 10) {
            Text(formatClock(clock.currentSeconds)).font(.system(size: 11.5, weight: .medium, design: .monospaced))
                .foregroundStyle(chromeForeground.opacity(0.85)).frame(width: 38, alignment: .trailing)
            ElasticVideoSlider(
                value: Binding(get: { min(clock.currentSeconds, total) }, set: { clock.currentSeconds = $0; onSeek($0) }),
                total: total, accentColor: accentColor, onEditingChanged: onEditingChanged
            )
            .frame(minWidth: 88, idealWidth: 210, maxWidth: 260)
            Text(formatClock(total)).font(.system(size: 11.5, weight: .medium, design: .monospaced))
                .foregroundStyle(chromeForeground.opacity(0.65)).frame(width: 38, alignment: .leading)
        }
    }
}

/// Shared full-screen lightbox container with swipe-down dismiss, tap-to-immersive HUD, and safe-area layout.
struct LightboxScaffold<Backdrop: View, Pages: View, TopBar: View, BottomHUD: View>: View {
    @Binding var isCleanImmersive: Bool
    let fillMode, isZoomed, usesLightChrome: Bool
    let onClose: () -> Void
    @ViewBuilder let backdrop: () -> Backdrop
    @ViewBuilder let pages: () -> Pages
    @ViewBuilder let topBar: () -> TopBar
    @ViewBuilder let bottomHUD: () -> BottomHUD

    @State private var dragDismissOffset: CGFloat = 0
    private var dismissProgress: Double { min(1, max(0, Double(dragDismissOffset) / 240)) }

    var body: some View {
        ZStack {
            backdrop().opacity(1 - dismissProgress * 0.55).ignoresSafeArea(.all)
            pages()
                .ignoresSafeArea(.all)
                .scaleEffect(1 - dismissProgress * 0.14).offset(y: dragDismissOffset)
                .clipShape(RoundedRectangle(cornerRadius: dragDismissOffset > 4 ? 24 : 0, style: .continuous))
                .contentShape(Rectangle())
                .onTapGesture { withAnimation(.easeInOut(duration: 0.2)) { isCleanImmersive.toggle() } }
                .simultaneousGesture(
                    DragGesture(minimumDistance: 24)
                        .onChanged { v in
                            guard !isZoomed && !fillMode else { return }
                            let dy = v.translation.height
                            if dy > 0 && abs(dy) > abs(v.translation.width) * 1.35 { dragDismissOffset = dy }
                        }
                        .onEnded { v in
                            guard !isZoomed && !fillMode else { if dragDismissOffset != 0 { dragDismissOffset = 0 }; return }
                            if dragDismissOffset > 125 || v.predictedEndTranslation.height > 260 { onClose() }
                            else { withAnimation(.spring(response: 0.28, dampingFraction: 0.82)) { dragDismissOffset = 0 } }
                        }
                )

            if !isCleanImmersive {
                let insets = keyWindowSafeAreaInsets(fallbackTop: 24, fallbackBottom: 20)
                VStack {
                    topBar().padding(.horizontal, 16).padding(.top, max(insets.top, 26) + 8)
                        .environment(\.colorScheme, usesLightChrome ? .light : .dark)
                        .transition(.move(edge: .top).combined(with: .opacity))
                    Spacer()
                    bottomHUD().padding(.bottom, max(insets.bottom, 16) + 6)
                        .environment(\.colorScheme, usesLightChrome ? .light : .dark)
                        .transition(.move(edge: .bottom).combined(with: .opacity))
                }
                .opacity(1 - dismissProgress * 1.4)
            }
        }
        .statusBar(hidden: fillMode || isCleanImmersive)
    }
}

/// Adaptive lightbox top bar that never overflows horizontally in 320pt Slide Over or Split View.
struct LightboxTopBar<TitleBadges: View, Subtitle: View, TrailingControls: View>: View {
    let title: String; let chromeForeground, chromePillFill: Color
    @Binding var fillMode: Bool; let accentColor: Color; let onClose: () -> Void
    @ViewBuilder let titleBadges: () -> TitleBadges
    @ViewBuilder let subtitle: () -> Subtitle
    @ViewBuilder let trailingControls: () -> TrailingControls
    @Environment(\.horizontalSizeClass) private var hSizeClass

    var body: some View {
        let icon = fillMode ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right"
        HStack(spacing: 8) {
            WallPullCircleButton(systemName: "xmark", size: 38, iconSize: 15, foreground: chromeForeground, fill: chromePillFill, action: onClose)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 5) {
                    Text(title).font(.system(size: 14.5, weight: .semibold, design: .rounded)).foregroundStyle(chromeForeground).lineLimit(1)
                    titleBadges()
                }
                subtitle().font(.system(size: 11.5, weight: .medium, design: .rounded)).foregroundStyle(chromeForeground.opacity(0.68)).lineLimit(1)
            }
            .padding(.horizontal, 12).padding(.vertical, 6).background(chromePillFill, in: Capsule()).layoutPriority(-1)

            Spacer(minLength: 4)

            HStack(spacing: 8) {
                trailingControls()
                if hSizeClass == .compact {
                    WallPullCircleButton(
                        systemName: icon, size: 38, iconSize: 13.5, weight: .semibold,
                        foreground: fillMode ? .white : chromeForeground, fill: fillMode ? accentColor : chromePillFill,
                        accessibilityLabelText: fillMode ? "适应屏幕" : "铺满全屏"
                    ) {
                        withAnimation(.easeInOut(duration: 0.22)) { fillMode.toggle() }
                    }
                } else {
                    WallPullPillButton(title: fillMode ? "适应屏幕" : "铺满全屏", systemImage: icon, fontSize: 13, foreground: fillMode ? .white : chromeForeground, fill: fillMode ? accentColor : chromePillFill, hPad: 12, height: 38) {
                        withAnimation(.easeInOut(duration: 0.22)) { fillMode.toggle() }
                    }
                }
            }
        }
    }
}

struct LightboxVideoBar<ExtraControls: View>: View {
    let clock: LightboxVideoClock; let fallbackDuration: Double
    @Binding var isPlaying: Bool; @Binding var speed: Float; @Binding var isMuted: Bool; @Binding var isScrubbing: Bool
    let accentColor, chromeForeground, chromePillFill: Color
    let onSeek: (Double) -> Void; let onUnmutePauseRadio: () -> Void
    @ViewBuilder let extraControls: () -> ExtraControls

    var body: some View {
        HStack(spacing: 10) {
            WallPullCircleButton(systemName: isPlaying ? "pause.fill" : "play.fill", size: 32, iconSize: 13.5, foreground: chromeForeground, fill: chromePillFill) { isPlaying.toggle() }
            LightboxVideoScrubberRow(clock: clock, fallbackDuration: fallbackDuration, accentColor: accentColor, chromeForeground: chromeForeground, onSeek: onSeek, onEditingChanged: { isScrubbing = $0 })
            Button { speed = (speed == 1) ? 1.5 : (speed == 1.5 ? 0.5 : 1) } label: {
                Text(speed == 1 ? "1.0x" : (speed == 1.5 ? "1.5x" : "0.5x")).font(.system(size: 11.5, weight: .bold, design: .monospaced))
                    .wallPullPill(foreground: chromeForeground, fill: chromePillFill, hPad: 9, height: 28)
                    .wallPullMinimumHitArea(28, horizontal: false)
            }.buttonStyle(StickerPressButtonStyle())
            .accessibilityLabel("播放倍速 \(speed == 1 ? "1.0" : (speed == 1.5 ? "1.5" : "0.5")) 倍")
            WallPullCircleButton(systemName: isMuted ? "speaker.slash.fill" : "speaker.wave.2.fill", size: 32, iconSize: 13.5, weight: .semibold, foreground: chromeForeground, fill: chromePillFill) {
                isMuted.toggle(); if !isMuted { onUnmutePauseRadio() }
            }
            extraControls()
        }
        .wallPullCenteredDock(border: chromeForeground.opacity(0.12), hPad: 14, vPad: 6)
    }
}

struct LightboxVariantBar: View {
    let count: Int; @Binding var selectedIndex: Int
    let accentColor, chromeForeground, chromePillFill: Color

    var body: some View {
        HStack(spacing: 8) {
            Text("原画差分 \(selectedIndex + 1)/\(count)").font(.system(size: 11.5, weight: .semibold)).foregroundStyle(chromeForeground.opacity(0.85)).padding(.leading, 4)
            HStack(spacing: 6) {
                ForEach(0..<count, id: \.self) { idx in
                    let active = selectedIndex == idx
                    Button { selectedIndex = idx; Haptics.impact(.light) } label: {
                        Text("第 \(idx + 1) 张").font(.system(size: 11.5, weight: .semibold, design: .rounded))
                            .wallPullPill(foreground: active ? .white : chromeForeground, fill: active ? accentColor : chromePillFill, hPad: 10, vPad: 5)
                    }.buttonStyle(.plain)
                }
            }
        }
        .wallPullCenteredDock(border: chromeForeground.opacity(0.12), hPad: 12, vPad: 6)
    }
}
