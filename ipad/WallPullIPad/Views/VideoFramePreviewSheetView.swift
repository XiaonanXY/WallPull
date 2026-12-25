import SwiftUI
import UIKit

struct VideoFramePreviewSheetView: View {
    let image: UIImage; let titleText: String; let timestampSeconds: Double; let contentRating: String?
    @ObservedObject var vault: LocalVaultStore
    let localSend: LocalSendService
    let onOpenCrop: (UIImage) -> Void; let onClose: () -> Void

    @Environment(\.colorScheme) private var colorScheme
    private var effectiveScheme: ColorScheme { vault.appearanceMode.colorScheme ?? colorScheme }

    private var timestampText: String {
        let safe = max(0, timestampSeconds.isFinite ? timestampSeconds : 0)
        let whole = Int(floor(safe)), tenths = Int(floor((safe - Double(whole)) * 10))
        return String(format: "%d:%02d.%d", whole / 60, whole % 60, tenths)
    }

    var body: some View {
        let pxW = Int((image.size.width * image.scale).rounded()), pxH = Int((image.size.height * image.scale).rounded())
        let track = WallPullPalette.track(effectiveScheme)
        NavigationView {
            VStack(spacing: 16) {
                HStack(spacing: 10) {
                    Image(systemName: "camera.fill").font(.system(size: 15, weight: .semibold)).foregroundStyle(vault.accentColor)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(titleText).font(.system(size: 14.5, weight: .semibold, design: .rounded)).lineLimit(1)
                        Text("原生高清帧 \(pxW) × \(pxH) · 时间点 \(timestampText)").font(.system(size: 12, weight: .medium, design: .monospaced)).foregroundStyle(.secondary)
                    }
                    Spacer()
                }
                .padding(.horizontal, 16).padding(.top, 10)

                ZStack {
                    Color.black.opacity(effectiveScheme == .dark ? 0.45 : 0.08)
                    Image(uiImage: image).resizable().aspectRatio(contentMode: .fit).padding(12)
                }
                .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous)).padding(.horizontal, 16)

                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 10) {
                        WallPullPillButton(title: "复制原图（贴微信）", systemImage: "doc.on.doc.fill", foreground: .white, fill: vault.accentColor, hPad: 16, vPad: 10) {
                            vault.copyUIImageLosslessToClipboard(image, toastMessage: "已无损复制高清截帧到剪贴板，切去微信直接粘贴")
                        }
                        WallPullPillButton(title: "进入比例裁切", systemImage: "crop", fill: track, vPad: 10) { onOpenCrop(image) }
                        WallPullPillButton(title: "存入相册", systemImage: "square.and.arrow.down.fill", fill: track, vPad: 10) { Task { await vault.saveUIImageToPhotos(image) } }
                        WallPullPillButton(title: "保存到壁纸库", systemImage: "tray.and.arrow.down.fill", fill: track, vPad: 10) {
                            Task { _ = await vault.importCutoutImage(image, title: "\(titleText) · 截帧", isTransparent: false, contentRating: contentRating, sourceDevice: "视频高清截帧", toastMessage: "已将视频截帧收入离线壁纸库") }
                        }
                    }
                    .padding(.horizontal, 16)
                }
                .padding(.bottom, 14)
            }
            .background(WallPullPalette.canvas(effectiveScheme).ignoresSafeArea())
            .navigationTitle("视频高清截帧").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("关闭", action: onClose) } }
        }
        .navigationViewStyle(.stack)
        .preferredColorScheme(vault.appearanceMode.colorScheme)
        .wallPullFeedbackOverlay(vault: vault, localSend: localSend, bottomPadding: 76)
    }
}
