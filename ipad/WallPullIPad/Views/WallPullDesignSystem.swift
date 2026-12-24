import SwiftUI
import UIKit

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

private final class ModalDismissBox {
    var dismiss: (() -> Void)?
    func call() { dismiss?() }
}

private final class WallPullModalHostController<Inner: View>: UIViewController {
    private let maxWidth: CGFloat
    private let maxHeight: CGFloat
    private var reduceMotion: Bool
    private var isDark: Bool
    private var onDismiss: () -> Void
    private var hasStartedEnter = false
    private var isExiting = false
    private var animationToken = 0
    private var lastCardSize: CGSize = .zero

    private let backdropView = UIView()
    private let shadowContainer = UIView()
    private let cardView = UIView()
    private let hostingController: UIHostingController<Inner>

    init(
        rootView: Inner,
        maxWidth: CGFloat,
        maxHeight: CGFloat,
        isDark: Bool,
        reduceMotion: Bool,
        onDismiss: @escaping () -> Void
    ) {
        self.maxWidth = maxWidth
        self.maxHeight = maxHeight
        self.isDark = isDark
        self.reduceMotion = reduceMotion
        self.onDismiss = onDismiss
        self.hostingController = UIHostingController(rootView: rootView)
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .clear
        // Flatten this modal's private 3D space inside SwiftUI's ZStack layer so tilted
        // corners never sink behind the underlying toolbar, and keep backdrop strictly behind card.
        view.clipsToBounds = true

        backdropView.frame = view.bounds
        backdropView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        backdropView.layer.zPosition = -500
        backdropView.layer.opacity = 0
        let tap = UITapGestureRecognizer(target: self, action: #selector(handleBackdropTap))
        backdropView.addGestureRecognizer(tap)
        view.addSubview(backdropView)

        shadowContainer.backgroundColor = .clear
        shadowContainer.clipsToBounds = false
        shadowContainer.layer.anchorPoint = CGPoint(x: 0.5, y: 0.6)
        shadowContainer.layer.zPosition = 500
        shadowContainer.layer.shadowColor = UIColor.black.cgColor
        shadowContainer.layer.shadowOpacity = 0.24
        shadowContainer.layer.shadowRadius = 22
        shadowContainer.layer.shadowOffset = CGSize(width: 0, height: 12)
        shadowContainer.layer.opacity = 0
        view.addSubview(shadowContainer)

        cardView.layer.cornerRadius = 24
        cardView.layer.cornerCurve = .continuous
        cardView.clipsToBounds = true
        cardView.layer.borderWidth = 1
        shadowContainer.addSubview(cardView)

        addChild(hostingController)
        hostingController.view.backgroundColor = .clear
        hostingController.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        cardView.addSubview(hostingController.view)
        hostingController.didMove(toParent: self)

        applyPalette(isDark: isDark)
        layoutModalCard(forceTransformUpdate: true)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        backdropView.frame = view.bounds
        layoutModalCard(forceTransformUpdate: !hasStartedEnter)
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard !hasStartedEnter else { return }
        hasStartedEnter = true
        layoutModalCard(forceTransformUpdate: true)
        playEnterAnimation()
    }

    func update(rootView: Inner, isDark: Bool, reduceMotion: Bool, onDismiss: @escaping () -> Void) {
        self.reduceMotion = reduceMotion
        self.onDismiss = onDismiss
        hostingController.rootView = rootView
        if self.isDark != isDark {
            self.isDark = isDark
            applyPalette(isDark: isDark)
        }
    }

    private func applyPalette(isDark: Bool) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        backdropView.backgroundColor = UIColor.black.withAlphaComponent(isDark ? 0.56 : 0.34)
        cardView.backgroundColor = isDark ? UIColor(red: 17.0 / 255.0, green: 17.0 / 255.0, blue: 20.0 / 255.0, alpha: 1.0) : .white
        cardView.layer.borderColor = (isDark ? UIColor.white : UIColor.black).withAlphaComponent(isDark ? 0.12 : 0.085).cgColor
        CATransaction.commit()
    }

    private static func make3DTransform(size: CGSize, scale: CGFloat, degreesX: CGFloat, offsetY: CGFloat) -> CATransform3D {
        var t = CATransform3DIdentity
        let maxDim = max(240, max(size.width, size.height))
        t.m34 = -0.42 / maxDim
        t = CATransform3DTranslate(t, 0, offsetY, 0)
        t = CATransform3DRotate(t, degreesX * .pi / 180.0, 1, 0, 0)
        t = CATransform3DScale(t, scale, scale, 1)
        return t
    }

    private func layoutModalCard(forceTransformUpdate: Bool) {
        let safe = view.safeAreaInsets
        let clampedBottom = min(safe.bottom, 34)
        let usable = view.bounds.inset(by: UIEdgeInsets(top: safe.top, left: safe.left, bottom: clampedBottom, right: safe.right))
        let w = min(maxWidth, max(280, usable.width - (usable.width < 420 ? 16 : 44)))
        let h = min(maxHeight, max(220, usable.height - (usable.height < 500 ? 16 : 28)))
        let size = CGSize(width: w, height: h)

        CATransaction.begin()
        CATransaction.setDisableActions(true)
        shadowContainer.bounds = CGRect(origin: .zero, size: size)
        shadowContainer.layer.position = CGPoint(x: usable.midX, y: usable.midY + h * 0.1)
        cardView.frame = shadowContainer.bounds
        hostingController.view.frame = cardView.bounds
        if size != lastCardSize {
            lastCardSize = size
            shadowContainer.layer.shadowPath = UIBezierPath(roundedRect: shadowContainer.bounds, cornerRadius: 24).cgPath
        }
        if forceTransformUpdate && !isExiting {
            let startTransform = reduceMotion
                ? CATransform3DIdentity
                : Self.make3DTransform(size: size, scale: 0.92, degreesX: 13, offsetY: 20)
            shadowContainer.layer.transform = startTransform
        }
        CATransaction.commit()
    }

    private func currentRasterScale() -> CGFloat {
        view.window?.screen.scale ?? traitCollection.displayScale
    }

    private func playEnterAnimation() {
        animationToken += 1
        let token = animationToken
        let size = lastCardSize
        let settledTransform = reduceMotion
            ? CATransform3DIdentity
            : Self.make3DTransform(size: size, scale: 1.0, degreesX: 0, offsetY: 0)
        let startTransform = reduceMotion
            ? CATransform3DIdentity
            : Self.make3DTransform(size: size, scale: 0.92, degreesX: 13, offsetY: 20)

        shadowContainer.layer.removeAllAnimations()
        backdropView.layer.removeAllAnimations()

        if !reduceMotion {
            shadowContainer.layer.shouldRasterize = true
            shadowContainer.layer.rasterizationScale = currentRasterScale()
        }

        CATransaction.begin()
        CATransaction.setCompletionBlock { [weak self] in
            guard let self, self.animationToken == token, !self.isExiting else { return }
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            self.shadowContainer.layer.transform = CATransform3DIdentity
            self.shadowContainer.layer.shouldRasterize = false
            CATransaction.commit()
        }

        let backdropAnim = CABasicAnimation(keyPath: "opacity")
        backdropAnim.fromValue = Float(0)
        backdropAnim.toValue = Float(1)
        backdropAnim.duration = reduceMotion ? 0.14 : 0.28
        backdropAnim.timingFunction = CAMediaTimingFunction(name: .easeOut)
        backdropView.layer.opacity = 1
        backdropView.layer.add(backdropAnim, forKey: "wp_backdrop_enter")

        if reduceMotion {
            let fadeAnim = CABasicAnimation(keyPath: "opacity")
            fadeAnim.fromValue = Float(0)
            fadeAnim.toValue = Float(1)
            fadeAnim.duration = 0.14
            fadeAnim.timingFunction = CAMediaTimingFunction(name: .easeOut)
            shadowContainer.layer.transform = CATransform3DIdentity
            shadowContainer.layer.opacity = 1
            shadowContainer.layer.add(fadeAnim, forKey: "wp_modal_enter_fade")
        } else {
            let spring = CASpringAnimation(keyPath: "transform")
            spring.mass = 1.08
            spring.stiffness = 140
            spring.damping = 23
            spring.initialVelocity = 0
            spring.fromValue = NSValue(caTransform3D: startTransform)
            spring.toValue = NSValue(caTransform3D: settledTransform)
            spring.duration = spring.settlingDuration

            let opacitySpring = CABasicAnimation(keyPath: "opacity")
            opacitySpring.fromValue = Float(0)
            opacitySpring.toValue = Float(1)
            opacitySpring.duration = 0.24
            opacitySpring.timingFunction = CAMediaTimingFunction(name: .easeOut)

            shadowContainer.layer.transform = settledTransform
            shadowContainer.layer.opacity = 1
            shadowContainer.layer.add(spring, forKey: "wp_modal_enter_transform")
            shadowContainer.layer.add(opacitySpring, forKey: "wp_modal_enter_opacity")
        }

        CATransaction.commit()
    }

    @objc private func handleBackdropTap() {
        beginDismiss()
    }

    func beginDismiss() {
        guard !isExiting else { return }
        isExiting = true
        view.isUserInteractionEnabled = false
        animationToken += 1
        let token = animationToken
        let dur: CFTimeInterval = reduceMotion ? 0.10 : 0.25
        let curve = reduceMotion
            ? CAMediaTimingFunction(name: .easeOut)
            : CAMediaTimingFunction(controlPoints: 0.32, 0.72, 0, 1)

        let fromTransform = shadowContainer.layer.presentation()?.transform ?? shadowContainer.layer.transform
        let fromOpacity = shadowContainer.layer.presentation()?.opacity ?? shadowContainer.layer.opacity
        let fromBackdropOpacity = backdropView.layer.presentation()?.opacity ?? backdropView.layer.opacity
        let exitTransform = reduceMotion
            ? CATransform3DIdentity
            : Self.make3DTransform(size: lastCardSize, scale: 0.95, degreesX: 8, offsetY: 14)

        shadowContainer.layer.removeAllAnimations()
        backdropView.layer.removeAllAnimations()

        if !reduceMotion {
            shadowContainer.layer.shouldRasterize = true
            shadowContainer.layer.rasterizationScale = currentRasterScale()
        }

        CATransaction.begin()
        CATransaction.setCompletionBlock { [weak self] in
            guard let self, self.animationToken == token else { return }
            self.shadowContainer.layer.shouldRasterize = false
            withoutAnimation(self.onDismiss)
        }

        let backdropAnim = CABasicAnimation(keyPath: "opacity")
        backdropAnim.fromValue = fromBackdropOpacity
        backdropAnim.toValue = Float(0)
        backdropAnim.duration = dur
        backdropAnim.timingFunction = curve
        backdropView.layer.opacity = 0
        backdropView.layer.add(backdropAnim, forKey: "wp_backdrop_exit")

        let opacityAnim = CABasicAnimation(keyPath: "opacity")
        opacityAnim.fromValue = fromOpacity
        opacityAnim.toValue = Float(0)
        opacityAnim.duration = dur
        opacityAnim.timingFunction = curve
        shadowContainer.layer.opacity = 0
        shadowContainer.layer.add(opacityAnim, forKey: "wp_modal_exit_opacity")

        if !reduceMotion {
            let transformAnim = CABasicAnimation(keyPath: "transform")
            transformAnim.fromValue = NSValue(caTransform3D: fromTransform)
            transformAnim.toValue = NSValue(caTransform3D: exitTransform)
            transformAnim.duration = dur
            transformAnim.timingFunction = curve
            shadowContainer.layer.transform = exitTransform
            shadowContainer.layer.add(transformAnim, forKey: "wp_modal_exit_transform")
        }

        CATransaction.commit()
    }
}

private struct WallPullModalHostRepresentable<Inner: View>: UIViewControllerRepresentable {
    let rootView: Inner
    let maxWidth: CGFloat
    let maxHeight: CGFloat
    let isDark: Bool
    let reduceMotion: Bool
    let dismissBox: ModalDismissBox
    let onDismiss: () -> Void

    func makeUIViewController(context: Context) -> WallPullModalHostController<Inner> {
        let vc = WallPullModalHostController(
            rootView: rootView,
            maxWidth: maxWidth,
            maxHeight: maxHeight,
            isDark: isDark,
            reduceMotion: reduceMotion,
            onDismiss: onDismiss
        )
        dismissBox.dismiss = { [weak vc] in vc?.beginDismiss() }
        return vc
    }

    func updateUIViewController(_ uiViewController: WallPullModalHostController<Inner>, context: Context) {
        dismissBox.dismiss = { [weak uiViewController] in uiViewController?.beginDismiss() }
        uiViewController.update(rootView: rootView, isDark: isDark, reduceMotion: reduceMotion, onDismiss: onDismiss)
    }
}

struct WallPullCenteredModal<Content: View>: View {
    var maxWidth: CGFloat = 960, maxHeight: CGFloat = 720
    let onDismiss: () -> Void
    @ViewBuilder let content: (@escaping () -> Void) -> Content
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.horizontalSizeClass) private var hSizeClass
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @EnvironmentObject private var i18n: WallPullI18n
    @State private var dismissBox = ModalDismissBox()

    var body: some View {
        let wrapped = content { dismissBox.call() }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .environmentObject(i18n)
            .environment(\.colorScheme, colorScheme)
            .environment(\.horizontalSizeClass, hSizeClass)
        WallPullModalHostRepresentable(
            rootView: wrapped,
            maxWidth: maxWidth,
            maxHeight: maxHeight,
            isDark: colorScheme == .dark,
            reduceMotion: reduceMotion,
            dismissBox: dismissBox,
            onDismiss: onDismiss
        )
        .ignoresSafeArea()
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
