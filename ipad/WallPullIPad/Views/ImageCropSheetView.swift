import SwiftUI
import UIKit

private enum CropAspectPreset: String, CaseIterable, Identifiable {
    case free = "自由", square = "1:1 头像", ipad = "4:3 iPad", desktop = "16:9 桌面", phone = "9:19.5 手机"
    var id: String { rawValue }
    var baseRatio: CGFloat? {
        switch self {
        case .free: return nil
        case .square: return 1
        case .ipad: return 4.0 / 3.0
        case .desktop: return 16.0 / 9.0
        case .phone: return 9.0 / 19.5
        }
    }
}

private enum CropDragCorner {
    case topLeft, topRight, bottomLeft, bottomRight
    var accessibilityLabel: String {
        switch self {
        case .topLeft: return "裁切框左上角"
        case .topRight: return "裁切框右上角"
        case .bottomLeft: return "裁切框左下角"
        case .bottomRight: return "裁切框右下角"
        }
    }
}

struct ImageCropSheetView: View {
    let sourceImage: UIImage; let titleText: String; let isTransparent: Bool; let contentRating: String?
    let nativePixelSizeOverride: CGSize?; let fullResImageProvider: (() async -> UIImage?)?
    @ObservedObject var vault: LocalVaultStore
    let localSend: LocalSendService
    let onClose: () -> Void

    @Environment(\.colorScheme) private var colorScheme
    @State private var normalizedImage: UIImage
    @State private var preset: CropAspectPreset = .free
    @State private var swapped = false
    @State private var normRect = CGRect(x: 0, y: 0, width: 1, height: 1)
    @State private var dragStartRect: CGRect?
    @State private var isExportingFullRes = false

    init(
        sourceImage: UIImage, titleText: String, isTransparent: Bool = false, contentRating: String? = nil,
        nativePixelSizeOverride: CGSize? = nil, fullResImageProvider: (() async -> UIImage?)? = nil,
        vault: LocalVaultStore, localSend: LocalSendService, onClose: @escaping () -> Void
    ) {
        self.sourceImage = sourceImage; self.titleText = titleText; self.isTransparent = isTransparent
        self.contentRating = contentRating; self.nativePixelSizeOverride = nativePixelSizeOverride
        self.fullResImageProvider = fullResImageProvider; self.vault = vault; self.localSend = localSend
        self.onClose = onClose; _normalizedImage = State(initialValue: sourceImage)
    }

    private var effectiveScheme: ColorScheme { vault.appearanceMode.colorScheme ?? colorScheme }
    private var activeRatio: CGFloat? { preset.baseRatio.map { swapped ? (1 / $0) : $0 } }

    private var imagePixelSize: CGSize {
        if let o = nativePixelSizeOverride, o.width > 0, o.height > 0 { return o }
        if normalizedImage.imageOrientation == .up, let cg = normalizedImage.cgImage { return CGSize(width: cg.width, height: cg.height) }
        return CGSize(width: max(1, normalizedImage.size.width * normalizedImage.scale), height: max(1, normalizedImage.size.height * normalizedImage.scale))
    }

    nonisolated private static func pixelRect(for n: CGRect, in px: CGSize) -> CGRect {
        let maxW = max(1, Int(px.width.rounded())), maxH = max(1, Int(px.height.rounded()))
        let x = max(0, min(maxW - 1, Int((n.minX * CGFloat(maxW)).rounded())))
        let y = max(0, min(maxH - 1, Int((n.minY * CGFloat(maxH)).rounded())))
        return CGRect(x: x, y: y, width: max(1, min(maxW - x, Int((n.width * CGFloat(maxW)).rounded()))), height: max(1, min(maxH - y, Int((n.height * CGFloat(maxH)).rounded()))))
    }

    var body: some View {
        let out = Self.pixelRect(for: normRect, in: imagePixelSize), track = WallPullPalette.track(effectiveScheme)
        NavigationView {
            VStack(spacing: 12) {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(CropAspectPreset.allCases) { opt in
                            let sel = preset == opt
                            WallPullPillButton(title: opt.rawValue, fontSize: 12.5, foreground: sel ? .white : .primary, fill: sel ? vault.accentColor : track, hPad: 12, height: 30) {
                                preset = opt; resetRectForCurrentPreset()
                            }
                        }
                        WallPullPillButton(title: "横竖互换", systemImage: "arrow.triangle.2.circlepath", fontSize: 12.5, fill: track, hPad: 11, height: 30) {
                            swapped.toggle(); resetRectForCurrentPreset()
                        }
                        .disabled(activeRatio == nil).opacity(activeRatio == nil ? 0.45 : 1)
                    }.padding(.horizontal, 16)
                }.padding(.top, 6)

                HStack {
                    Text("原图 \(Int(imagePixelSize.width)) × \(Int(imagePixelSize.height))  →  裁切输出 \(Int(out.width)) × \(Int(out.height)) px")
                        .font(.system(size: 12, weight: .medium, design: .monospaced)).foregroundStyle(.secondary).lineLimit(1).minimumScaleFactor(0.8)
                    Spacer()
                    if isExportingFullRes {
                        HStack(spacing: 6) { ProgressView().controlSize(.small); Text("正在渲染原画…").font(.system(size: 12, weight: .medium)).foregroundStyle(vault.accentColor) }
                    }
                }.padding(.horizontal, 16)

                GeometryReader { outerGeo in
                    let fit = aspectFitSize(for: imagePixelSize, inside: outerGeo.size)
                    ZStack(alignment: .topLeading) {
                        ZStack(alignment: .topLeading) {
                            if isTransparent { CheckerboardView(squareSize: 12).frame(width: fit.width, height: fit.height) }
                            Image(uiImage: normalizedImage).resizable().frame(width: fit.width, height: fit.height)
                            Path { p in
                                p.addRect(CGRect(origin: .zero, size: fit))
                                p.addRect(CGRect(x: normRect.minX * fit.width, y: normRect.minY * fit.height, width: normRect.width * fit.width, height: normRect.height * fit.height))
                            }
                            .fill(Color.black.opacity(0.55), style: FillStyle(eoFill: true)).allowsHitTesting(false)
                        }.frame(width: fit.width, height: fit.height).clipped()
                        cropHandlesOverlay(canvasSize: fit)
                    }
                    .frame(width: fit.width, height: fit.height)
                    .offset(x: (outerGeo.size.width - fit.width) / 2, y: (outerGeo.size.height - fit.height) / 2)
                }.padding(18)

                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 10) {
                        WallPullPillButton(title: "复制裁切图（贴微信）", systemImage: "doc.on.doc.fill", foreground: .white, fill: vault.accentColor, hPad: 16, vPad: 10) {
                            Task {
                                guard let cropped = await renderFullResolutionCroppedImage() else { return }
                                vault.copyUIImageLosslessToClipboard(cropped, toastMessage: isTransparent ? "已无损复制透明裁切图到剪贴板，切去微信直接粘贴" : "已无损复制裁切图片到剪贴板，切去微信直接粘贴")
                            }
                        }.disabled(isExportingFullRes)
                        WallPullPillButton(title: "存入相册", systemImage: "square.and.arrow.down.fill", fill: track, vPad: 10) {
                            Task { guard let cropped = await renderFullResolutionCroppedImage() else { return }; await vault.saveUIImageToPhotos(cropped) }
                        }.disabled(isExportingFullRes)
                        WallPullPillButton(title: "保存到壁纸库", systemImage: "tray.and.arrow.down.fill", fill: track, vPad: 10) {
                            Task {
                                guard let cropped = await renderFullResolutionCroppedImage() else { return }
                                _ = await vault.importCutoutImage(cropped, title: "\(titleText) · 裁切", isTransparent: isTransparent, contentRating: contentRating, sourceDevice: isTransparent ? "透视拆解台 · 裁切" : "智能比例裁切台", toastMessage: "已将裁切成品收入离线壁纸库")
                            }
                        }.disabled(isExportingFullRes)
                    }.padding(.horizontal, 16)
                }.padding(.bottom, 12)
            }
            .background(WallPullPalette.canvas(effectiveScheme).ignoresSafeArea())
            .navigationTitle("智能比例裁切台").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("关闭", action: onClose) } }
        }
        .navigationViewStyle(.stack)
        .preferredColorScheme(vault.appearanceMode.colorScheme)
        .wallPullFeedbackOverlay(vault: vault, localSend: localSend, bottomPadding: 76)
        .task {
            guard sourceImage.imageOrientation != .up || abs(sourceImage.scale - 1) >= 0.001 else { return }
            let src = sourceImage
            let norm = await Task.detached(priority: .userInitiated) { ImagePipeline.normalizeUpOrientation(src) }.value
            if !Task.isCancelled { normalizedImage = norm }
        }
    }

    private func cropHandlesOverlay(canvasSize: CGSize) -> some View {
        let rx = normRect.minX * canvasSize.width, ry = normRect.minY * canvasSize.height
        let rw = normRect.width * canvasSize.width, rh = normRect.height * canvasSize.height
        return ZStack(alignment: .topLeading) {
            ZStack {
                Rectangle().strokeBorder(Color.white, lineWidth: 2)
                VStack { Spacer(); Rectangle().fill(Color.white.opacity(0.32)).frame(height: 0.75); Spacer(); Rectangle().fill(Color.white.opacity(0.32)).frame(height: 0.75); Spacer() }
                HStack { Spacer(); Rectangle().fill(Color.white.opacity(0.32)).frame(width: 0.75); Spacer(); Rectangle().fill(Color.white.opacity(0.32)).frame(width: 0.75); Spacer() }
            }
            .frame(width: max(12, rw), height: max(12, rh)).contentShape(Rectangle()).offset(x: rx, y: ry)
            .gesture(
                DragGesture(minimumDistance: 1)
                    .onChanged { v in
                        let base = dragStartRect ?? normRect; if dragStartRect == nil { dragStartRect = base }
                        normRect = CGRect(
                            x: min(max(0, base.minX + v.translation.width / max(1, canvasSize.width)), 1 - base.width),
                            y: min(max(0, base.minY + v.translation.height / max(1, canvasSize.height)), 1 - base.height),
                            width: base.width, height: base.height
                        )
                    }.onEnded { _ in dragStartRect = nil }
            )
            cornerHandle(.topLeft, x: rx, y: ry, canvasSize: canvasSize)
            cornerHandle(.topRight, x: rx + rw, y: ry, canvasSize: canvasSize)
            cornerHandle(.bottomLeft, x: rx, y: ry + rh, canvasSize: canvasSize)
            cornerHandle(.bottomRight, x: rx + rw, y: ry + rh, canvasSize: canvasSize)
        }
    }

    private func cornerHandle(_ corner: CropDragCorner, x: CGFloat, y: CGFloat, canvasSize: CGSize) -> some View {
        Circle().fill(Color.white).frame(width: 18, height: 18)
            .overlay(Circle().strokeBorder(vault.accentColor, lineWidth: 2.5)).shadow(color: .black.opacity(0.35), radius: 3, y: 1)
            .frame(width: 44, height: 44).contentShape(Rectangle()).position(x: x, y: y)
            .accessibilityLabel(corner.accessibilityLabel)
            .gesture(
                DragGesture(minimumDistance: 1)
                    .onChanged { v in
                        let base = dragStartRect ?? normRect; if dragStartRect == nil { dragStartRect = base }
                        normRect = resizeRect(base: base, corner: corner, dx: v.translation.width / max(1, canvasSize.width), dy: v.translation.height / max(1, canvasSize.height))
                    }.onEnded { _ in dragStartRect = nil }
            )
    }

    /// Anchor-relative resize with exact locked-aspect edge clamping inside `[0, 1] x [0, 1]`.
    private func resizeRect(base: CGRect, corner: CropDragCorner, dx: CGFloat, dy: CGFloat) -> CGRect {
        let minF: CGFloat = 0.08, movesL = (corner == .topLeft || corner == .bottomLeft), movesT = (corner == .topLeft || corner == .topRight)
        let anchorX = movesL ? base.maxX : base.minX, anchorY = movesT ? base.maxY : base.minY
        let maxW = movesL ? anchorX : (1 - anchorX), maxH = movesT ? anchorY : (1 - anchorY)
        var w = min(maxW, max(minF, movesL ? base.width - dx : base.width + dx))
        var h = min(maxH, max(minF, movesT ? base.height - dy : base.height + dy))
        if let targetRatio = activeRatio {
            let normRatio = targetRatio / max(0.01, imagePixelSize.width / max(1, imagePixelSize.height))
            let maxFitW = min(maxW, maxH * normRatio), minFitW = max(minF, minF * normRatio)
            guard maxFitW >= minFitW else { return base }
            w = min(maxFitW, max(minFitW, abs(dx) >= abs(dy) ? w : h * normRatio))
            h = w / normRatio
        }
        let x = max(0, movesL ? anchorX - w : anchorX), y = max(0, movesT ? anchorY - h : anchorY)
        return CGRect(x: x, y: y, width: min(1 - x, w), height: min(1 - y, h))
    }

    private func resetRectForCurrentPreset() {
        guard let targetRatio = activeRatio else { normRect = CGRect(x: 0, y: 0, width: 1, height: 1); return }
        let imgRatio = imagePixelSize.width / max(1, imagePixelSize.height)
        if imgRatio > targetRatio {
            let w = min(1, max(0.08, targetRatio / imgRatio)); normRect = CGRect(x: (1 - w) / 2, y: 0, width: w, height: 1)
        } else {
            let h = min(1, max(0.08, imgRatio / targetRatio)); normRect = CGRect(x: 0, y: (1 - h) / 2, width: 1, height: h)
        }
    }

    private func aspectFitSize(for imgSize: CGSize, inside box: CGSize) -> CGSize {
        guard imgSize.width > 0, imgSize.height > 0, box.width > 0, box.height > 0 else { return CGSize(width: 240, height: 180) }
        let s = min(box.width / imgSize.width, box.height / imgSize.height)
        return CGSize(width: max(40, imgSize.width * s), height: max(40, imgSize.height * s))
    }

    private func renderFullResolutionCroppedImage() async -> UIImage? {
        guard !isExportingFullRes else { return nil }
        isExportingFullRes = true; defer { isExportingFullRes = false }
        var fetched: UIImage?
        if let provider = fullResImageProvider {
            fetched = await provider()
            if fetched == nil { vault.showToast("未能获取原图，已按本地预览分辨率裁切") }
        }
        let rect = normRect, fallback = normalizedImage
        return await Task.detached(priority: .userInitiated) {
            let base = ImagePipeline.normalizeUpOrientation(fetched ?? fallback)
            guard let cg = base.cgImage, let cropped = cg.cropping(to: Self.pixelRect(for: rect, in: CGSize(width: cg.width, height: cg.height))) else { return nil }
            return UIImage(cgImage: cropped, scale: 1, orientation: .up)
        }.value
    }
}
