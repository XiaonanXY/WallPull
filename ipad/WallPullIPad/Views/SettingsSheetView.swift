import SwiftUI
import UIKit

struct SettingsSheetView: View {
    @ObservedObject var vault: LocalVaultStore
    let onClose: () -> Void

    @Environment(\.openURL) private var openURL
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.horizontalSizeClass) private var hSizeClass
    @EnvironmentObject private var i18n: WallPullI18n

    private final class AnchorBox { weak var view: UIView? }

    @State private var isCheckingUpdate = false
    @State private var updatePrompt: (tag: String, url: URL)?
    @State private var appearanceAnchor = AnchorBox()
    @State private var accentAnchor = AnchorBox()

    private var isCompact: Bool { hSizeClass == .compact }

    var body: some View {
        let hPad: CGFloat = isCompact ? 16 : 24
        VStack(spacing: 0) {
            HStack {
                Text(i18n.t.settingsTitle).font(.system(size: 22, weight: .bold, design: .rounded))
                Spacer()
                WallPullCircleButton(systemName: "xmark", fill: WallPullPalette.track(colorScheme), action: onClose)
            }
            .padding(.horizontal, hPad).padding(.top, 14).padding(.bottom, 8)
            ScrollView(.vertical, showsIndicators: false) { sectionsBody.padding(.horizontal, hPad).padding(.bottom, 18) }
        }
        .alert("发现新版本 \(updatePrompt?.tag ?? "")", isPresented: Binding(get: { updatePrompt != nil }, set: { if !$0 { updatePrompt = nil } })) {
            Button("前往 GitHub 下载") { if let url = updatePrompt?.url { openURL(url) }; updatePrompt = nil }
            Button("暂不更新", role: .cancel) { updatePrompt = nil }
        } message: { Text("当前版本 v\(AppInfoConstants.version)，最新版本 \(updatePrompt?.tag ?? "")。") }
    }

    @ViewBuilder
    private func adaptiveRow<Control: View>(_ label: String, @ViewBuilder control: () -> Control) -> some View {
        if isCompact {
            VStack(alignment: .leading, spacing: 6) { Text(label).font(.system(size: 14, weight: .semibold)); control() }
        } else {
            HStack(spacing: 12) { Text(label).font(.system(size: 14.5, weight: .semibold)); Spacer(); control() }
        }
    }

    @ViewBuilder
    private func adaptiveBar<Left: View, Right: View>(@ViewBuilder left: () -> Left, @ViewBuilder right: () -> Right) -> some View {
        if isCompact {
            VStack(alignment: .leading, spacing: 8) { left(); ScrollView(.horizontal, showsIndicators: false) { right() } }
        } else {
            HStack(spacing: 10) { left(); Spacer(); right() }
        }
    }

    private var sectionsBody: some View {
        let pillFill = WallPullPalette.elevatedPill(colorScheme), hairline = WallPullPalette.hairline(colorScheme)
        let appearanceBinding = Binding(get: { vault.appearanceMode }, set: { ThemeRippleController.shared.switchAppearance(vault: vault, to: $0, from: appearanceAnchor.view) })
        let accentBinding = Binding(get: { vault.accentHex }, set: { ThemeRippleController.shared.switchAccentHex(vault: vault, to: $0, from: accentAnchor.view) })

        return VStack(spacing: 8) {
            WallPullSectionCard(title: i18n.t.appearanceGroup, contentPadding: 12, contentSpacing: 8) {
                VStack(alignment: .leading, spacing: 8) {
                    adaptiveRow(i18n.t.appearanceMode) {
                        let pill = WallPullSegmentedPill(options: AppearanceMode.allCases, selection: appearanceBinding, label: { i18n.t.appearanceLabels($0) }, height: 32)
                            .background(UIViewAnchor { appearanceAnchor.view = $0 })
                        if isCompact { ScrollView(.horizontal, showsIndicators: false) { pill } } else { pill }
                    }
                    adaptiveRow(i18n.t.cardAspect) {
                        let pill = WallPullSegmentedPill(options: CardAspectMode.allCases, selection: Binding(get: { vault.cardAspectMode }, set: { vault.cardAspectMode = $0 }), label: { i18n.t.aspectLabels($0) }, height: 32)
                        if isCompact { ScrollView(.horizontal, showsIndicators: false) { pill } } else { pill }
                    }
                    adaptiveRow(i18n.t.accentColor) {
                        WallPullColorSwatchRow(selectedHex: accentBinding, palette: AppInfoConstants.themePalette)
                            .background(UIViewAnchor { accentAnchor.view = $0 })
                    }
                    Divider()
                    WallPullSwitchRow(title: i18n.t.autoPlayVideos, isOn: $vault.autoPlayGalleryVideos, accentColor: vault.accentColor)
                    Divider()
                    WallPullSwitchRow(title: i18n.t.showCaptions, isOn: $vault.showCardCaptions, accentColor: vault.accentColor)
                }
            }

            WallPullSectionCard(title: i18n.t.lanGroup, icon: "dot.radiowaves.left.and.right", contentPadding: 12, contentSpacing: 8) {
                VStack(alignment: .leading, spacing: 8) {
                    adaptiveRow(i18n.t.deviceAlias) {
                        TextField("WallPull iPad", text: $vault.deviceAlias).submitLabel(.done)
                            .frame(maxWidth: isCompact ? .infinity : 240).padding(.horizontal, 12).padding(.vertical, 7)
                            .wallPullCard(colorScheme, radius: 10, elevated: true)
                    }
                    Divider()
                    disconnectedBadgeRow(pillFill: pillFill, hairline: hairline)
                    Divider()
                    WallPullSwitchRow(title: i18n.t.clipHaptic, isOn: $vault.clipboardHapticEnabled, accentColor: vault.accentColor)
                }
            }

            WallPullSectionCard(title: i18n.t.aboutGroup, icon: "info.circle", badge: "WallPull iPad v\(AppInfoConstants.version) · \(AppInfoConstants.license)", contentPadding: 12, contentSpacing: 8) {
                adaptiveBar {
                    Text(i18n.t.author(AppInfoConstants.author)).font(.system(size: 13.5, weight: .semibold))
                } right: {
                    HStack(spacing: 8) {
                        WallPullPillButton(title: i18n.t.githubLink, systemImage: "chevron.left.forwardslash.chevron.right", fontSize: 13, fill: pillFill, border: hairline, hPad: 13, vPad: 7) { openURL(AppInfoConstants.repoURL) }
                        WallPullPillButton(title: i18n.t.feedback, systemImage: "bubble.left.and.bubble.right.fill", fontSize: 13, foreground: .white, fill: vault.accentColor, hPad: 15, vPad: 7) {
                            UIPasteboard.general.string = AppInfoConstants.feedbackGroupNumber; Haptics.notify(.success)
                            vault.showToast("已复制交流群号：\(AppInfoConstants.feedbackGroupNumber)"); openURL(AppInfoConstants.feedbackURL)
                        }
                        WallPullPillButton(title: isCheckingUpdate ? i18n.t.checkingUpdate : i18n.t.checkUpdate, systemImage: "arrow.triangle.2.circlepath", fontSize: 13, fill: pillFill, border: hairline, hPad: 13, vPad: 7, isBusy: isCheckingUpdate) {
                            guard !isCheckingUpdate else { return }
                            isCheckingUpdate = true
                            Task {
                                let res = await vault.checkForAppUpdate(); isCheckingUpdate = false
                                if let err = res.errorMessage { vault.showToast(err, isError: true) }
                                else if res.hasUpdate { updatePrompt = (res.latestTag, res.releaseURL) }
                                else { vault.showToast("当前已是最新版本 (v\(AppInfoConstants.version))") }
                            }
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func disconnectedBadgeRow(pillFill: Color, hairline: Color) -> some View {
        let preview = HStack(spacing: 5) {
            Circle().fill(Color.orange).frame(width: 6.5, height: 6.5)
            Text(vault.effectiveDisconnectedLabel).font(.system(size: 11.5, weight: .semibold)).lineLimit(1)
        }.wallPullPill(fill: pillFill, border: hairline, hPad: 9, vPad: 3.5)

        let field = StableTextField(
            placeholder: "电脑互联", text: $vault.customDisconnectedLabel,
            fontSize: 15, weight: .medium, returnKeyType: .done, clearButtonMode: .whileEditing,
            transform: LocalVaultStore.clampDisconnectedBadgeText
        )

        if isCompact {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 8) {
                    Text("未连接时顶栏按钮署名").font(.system(size: 14, weight: .semibold)).lineLimit(1)
                    preview
                    Spacer(minLength: 4)
                }
                HStack(spacing: 8) {
                    field.frame(maxWidth: .infinity).frame(height: 22)
                        .padding(.horizontal, 11).padding(.vertical, 6).wallPullCard(colorScheme, radius: 10, elevated: true)
                    if !vault.customDisconnectedLabel.isEmpty {
                        WallPullPillButton(title: "恢复默认", fontSize: 12, foreground: vault.accentColor, fill: pillFill, border: hairline, hPad: 10, height: 32) {
                            vault.customDisconnectedLabel = ""
                        }
                    }
                }
            }
        } else {
            HStack(spacing: 8) {
                Text("未连接时顶栏按钮署名").font(.system(size: 14.5, weight: .semibold)).lineLimit(1).fixedSize(horizontal: true, vertical: false)
                preview
                Spacer(minLength: 6)
                field.frame(width: 176, height: 22)
                    .padding(.horizontal, 11).padding(.vertical, 6).wallPullCard(colorScheme, radius: 10, elevated: true)
                if !vault.customDisconnectedLabel.isEmpty {
                    WallPullPillButton(title: "恢复默认", fontSize: 12, foreground: vault.accentColor, fill: pillFill, border: hairline, hPad: 10, height: 32) {
                        vault.customDisconnectedLabel = ""
                    }
                }
            }
        }
    }
}
