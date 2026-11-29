import AVFoundation
import QuartzCore
import SwiftUI
import UIKit

extension AppearanceMode {
    var uiUserInterfaceStyle: UIUserInterfaceStyle {
        switch self {
        case .system: return .unspecified
        case .light: return .light
        case .dark: return .dark
        }
    }
}

/// Lightweight UIView anchor used to read the exact window-space center of a theme toggle button
/// (works accurately in Split View, Slide Over, and Stage Manager).
struct ThemeTriggerAnchorView: UIViewRepresentable {
    let onAttach: (UIView) -> Void

    final class Coordinator {
        weak var lastView: UIView?
    }

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    func makeUIView(context: Context) -> UIView {
        let v = UIView()
        v.backgroundColor = .clear
        v.isUserInteractionEnabled = false
        context.coordinator.lastView = v
        DispatchQueue.main.async { onAttach(v) }
        return v
    }

    func updateUIView(_ uiView: UIView, context: Context) {
        if context.coordinator.lastView !== uiView {
            context.coordinator.lastView = uiView
            DispatchQueue.main.async { onAttach(uiView) }
        }
    }
}

/// Multi-wave 120Hz concentric lake-ripple theme transition for iPadOS 15.4+:
/// 1. Captures immutable GPU pixel bitmaps (zero premature font/material color flip before the wave passes).
/// 2. Punches clean 16pt rounded windows over visible playing AVPlayerLayer cards so live videos never pause/stutter.
/// 3. Synchronizes the iPadOS System Status Bar (time/Wi-Fi/battery) so it flips when the wave sweeps across the top bar.
@MainActor
final class ThemeRippleController: NSObject {
    static let shared = ThemeRippleController()

    private final class RippleWave {
        let snapshotView: UIImageView
        let maskLayer: CAShapeLayer
        let bounds: CGRect
        let origin: CGPoint
        let maxRadius: CGFloat
        let duration: CFTimeInterval
        let targetAppearanceMode: AppearanceMode?
        let statusBarTriggerRadius: CGFloat
        weak var vault: LocalVaultStore?
        var statusBarApplied: Bool = false
        var startTime: CFTimeInterval = 0

        init(
            snapshotView: UIImageView,
            maskLayer: CAShapeLayer,
            bounds: CGRect,
            origin: CGPoint,
            maxRadius: CGFloat,
            duration: CFTimeInterval,
            targetAppearanceMode: AppearanceMode?,
            statusBarTriggerRadius: CGFloat,
            vault: LocalVaultStore?
        ) {
            self.snapshotView = snapshotView
            self.maskLayer = maskLayer
            self.bounds = bounds
            self.origin = origin
            self.maxRadius = maxRadius
            self.duration = duration
            self.targetAppearanceMode = targetAppearanceMode
            self.statusBarTriggerRadius = statusBarTriggerRadius
            self.vault = vault
        }
    }

    private weak var overlayWindow: UIWindow?
    private var overlayContainer: UIView?
    private var activeWaves: [RippleWave] = []
    private var displayLink: CADisplayLink?

    private override init() {
        super.init()
    }

    func applyWindowStyle(_ mode: AppearanceMode, vault: LocalVaultStore? = nil) {
        let style = mode.uiUserInterfaceStyle
        vault?.statusBarAppearanceMode = mode
        for scene in UIApplication.shared.connectedScenes {
            guard let windowScene = scene as? UIWindowScene else { continue }
            for window in windowScene.windows {
                if window.overrideUserInterfaceStyle != style {
                    window.overrideUserInterfaceStyle = style
                }
                if let rootView = window.rootViewController?.view, rootView.overrideUserInterfaceStyle != style {
                    rootView.overrideUserInterfaceStyle = style
                }
            }
        }
    }

    private func applyContentOnlyStyle(_ mode: AppearanceMode, in window: UIWindow) {
        let style = mode.uiUserInterfaceStyle
        if let rootView = window.rootViewController?.view, rootView.overrideUserInterfaceStyle != style {
            rootView.overrideUserInterfaceStyle = style
        }
    }

    private func applyStatusBarAndWindowStyle(_ mode: AppearanceMode, vault: LocalVaultStore?) {
        var tx = Transaction()
        tx.disablesAnimations = true
        withTransaction(tx) {
            vault?.statusBarAppearanceMode = mode
        }
        let style = mode.uiUserInterfaceStyle
        for scene in UIApplication.shared.connectedScenes {
            guard let windowScene = scene as? UIWindowScene else { continue }
            for window in windowScene.windows where window.overrideUserInterfaceStyle != style {
                window.overrideUserInterfaceStyle = style
            }
        }
    }

    func toggleAppearance(
        vault: LocalVaultStore,
        from triggerView: UIView? = nil
    ) {
        let targetWindow = resolveWindow(from: triggerView)
        let currentStyle = effectiveStyle(for: targetWindow, mode: vault.appearanceMode)
        let nextMode: AppearanceMode = (currentStyle == .dark) ? .light : .dark
        switchAppearance(vault: vault, to: nextMode, from: triggerView)
    }

    func switchAppearance(
        vault: LocalVaultStore,
        to nextMode: AppearanceMode,
        from triggerView: UIView? = nil
    ) {
        guard vault.appearanceMode != nextMode else { return }

        let targetWindow = resolveWindow(from: triggerView)
        let currentStyle = effectiveStyle(for: targetWindow, mode: vault.appearanceMode)
        let nextStyle = effectiveStyle(for: targetWindow, mode: nextMode)
        let visuallyChanges = (currentStyle != nextStyle)

        guard visuallyChanges,
              !UIAccessibility.isReduceMotionEnabled,
              let window = targetWindow else {
            var tx = Transaction()
            tx.disablesAnimations = true
            withTransaction(tx) {
                vault.appearanceMode = nextMode
            }
            applyWindowStyle(nextMode, vault: vault)
            return
        }

        let commitContent: () -> Void = {
            var tx = Transaction()
            tx.disablesAnimations = true
            withTransaction(tx) {
                vault.appearanceMode = nextMode
            }
            self.applyContentOnlyStyle(nextMode, in: window)
        }

        enqueueCircularRipple(
            in: window,
            from: triggerView,
            duration: 0.78,
            targetAppearanceMode: nextMode,
            vault: vault,
            commit: commitContent
        )
    }

    func switchAccentHex(
        vault: LocalVaultStore,
        to nextHex: String,
        from triggerView: UIView? = nil
    ) {
        let normalized = normalizeHexColor(nextHex) ?? nextHex
        guard vault.accentHex.caseInsensitiveCompare(normalized) != .orderedSame else { return }

        let commit: () -> Void = {
            var tx = Transaction()
            tx.disablesAnimations = true
            withTransaction(tx) {
                vault.accentHex = normalized
            }
        }

        guard !UIAccessibility.isReduceMotionEnabled,
              let window = resolveWindow(from: triggerView) else {
            commit()
            return
        }

        enqueueCircularRipple(
            in: window,
            from: triggerView,
            duration: 0.68,
            targetAppearanceMode: nil,
            vault: vault,
            commit: commit
        )
    }

    private func resolveWindow(from triggerView: UIView?) -> UIWindow? {
        if let win = triggerView?.window {
            return win
        }
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        return scenes.flatMap(\.windows).first(where: \.isKeyWindow) ?? scenes.first?.windows.first
    }

    private func effectiveStyle(for window: UIWindow?, mode: AppearanceMode) -> UIUserInterfaceStyle {
        switch mode {
        case .light: return .light
        case .dark: return .dark
        case .system:
            let base = UIScreen.main.traitCollection.userInterfaceStyle
            if base != .unspecified { return base }
            return window?.traitCollection.userInterfaceStyle ?? .light
        }
    }

    private func ensureOverlayContainer(in window: UIWindow) -> UIView {
        if let existing = overlayContainer, overlayWindow === window, existing.superview === window {
            existing.frame = window.bounds
            window.bringSubviewToFront(existing)
            return existing
        }
        clearAllWaves()
        let container = UIView(frame: window.bounds)
        container.backgroundColor = .clear
        container.isUserInteractionEnabled = false
        container.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        window.addSubview(container)
        overlayWindow = window
        overlayContainer = container
        return container
    }

    private func enclosingScrollView(for view: UIView) -> UIScrollView? {
        var cur = view.superview
        while let v = cur {
            if let sv = v as? UIScrollView { return sv }
            cur = v.superview
        }
        return nil
    }

    /// Find visible unoccluded playing AVPlayerLayer card rects so live videos shine straight through
    /// the ripple overlay without freezing or stuttering for even 1 frame.
    private func collectActiveVideoCutoutRects(in window: UIWindow, excluding ignoreContainer: UIView) -> [CGRect] {
        var rects: [CGRect] = []
        let winBounds = window.bounds

        func walk(_ view: UIView) {
            guard view !== ignoreContainer, !view.isHidden, view.alpha > 0.08 else { return }
            if let pl = view.layer as? AVPlayerLayer,
               let player = pl.player,
               player.rate > 0.01,
               view.bounds.width > 24,
               view.bounds.height > 24 {
                var r = view.convert(view.bounds, to: window)
                if let sv = enclosingScrollView(for: view) {
                    let svRect = sv.convert(sv.bounds, to: window)
                    r = r.intersection(svRect)
                }
                r = r.intersection(winBounds)
                if !r.isNull, r.width > 24, r.height > 24 {
                    let probe = CGPoint(x: r.midX, y: r.midY)
                    if let hit = window.hitTest(probe, with: nil),
                       let sv = enclosingScrollView(for: view),
                       hit.isDescendant(of: sv) || sv.isDescendant(of: hit) {
                        rects.append(r)
                    }
                }
                return
            }
            for sub in view.subviews {
                walk(sub)
            }
        }

        walk(window)
        return rects
    }

    private func updateContainerVideoCutoutMask(for container: UIView, in window: UIWindow) {
        let videoRects = collectActiveVideoCutoutRects(in: window, excluding: container)
        guard !videoRects.isEmpty else {
            container.layer.mask = nil
            return
        }
        let path = CGMutablePath()
        path.addRect(window.bounds)
        for rect in videoRects {
            let inset = rect.insetBy(dx: 0.5, dy: 0.5)
            guard inset.width > 8, inset.height > 8 else { continue }
            let rounded = UIBezierPath(roundedRect: inset, cornerRadius: 15.5)
            path.addPath(rounded.cgPath)
        }
        let mask = CAShapeLayer()
        mask.frame = window.bounds
        mask.fillRule = .evenOdd
        mask.path = path
        container.layer.mask = mask
    }

    private func renderImmutableWindowBitmap(in window: UIWindow, afterUpdates: Bool) -> UIImage {
        let fmt = UIGraphicsImageRendererFormat.default()
        fmt.scale = window.screen.scale
        fmt.opaque = true
        let renderer = UIGraphicsImageRenderer(bounds: window.bounds, format: fmt)
        return renderer.image { _ in
            window.drawHierarchy(in: window.bounds, afterScreenUpdates: afterUpdates)
        }
    }

    private func makeEvenOddCutoutPath(bounds: CGRect, center: CGPoint, radius: CGFloat) -> CGPath {
        let path = CGMutablePath()
        path.addRect(bounds)
        let r = max(0.5, radius)
        path.addEllipse(in: CGRect(x: center.x - r, y: center.y - r, width: r * 2.0, height: r * 2.0))
        return path
    }

    private func enqueueCircularRipple(
        in window: UIWindow,
        from triggerView: UIView?,
        duration: CFTimeInterval,
        targetAppearanceMode: AppearanceMode?,
        vault: LocalVaultStore?,
        commit: () -> Void
    ) {
        let container = ensureOverlayContainer(in: window)
        let hadExistingWaves = !activeWaves.isEmpty

        // Capture a pure immutable pixel bitmap of the underlying UI (excluding outer ripple waves)
        // so NO font, icon, or material can change color before the wave physically sweeps over it!
        container.isHidden = true
        let bitmap = renderImmutableWindowBitmap(in: window, afterUpdates: hadExistingWaves)
        container.isHidden = false

        let bounds = window.bounds
        let snapshotView = UIImageView(image: bitmap)
        snapshotView.frame = bounds
        snapshotView.contentMode = .scaleToFill
        snapshotView.isUserInteractionEnabled = false
        snapshotView.autoresizingMask = [.flexibleWidth, .flexibleHeight]

        let origin: CGPoint
        if let tv = triggerView, tv.window === window, tv.bounds.width > 0 || tv.bounds.height > 0 {
            origin = tv.convert(CGPoint(x: tv.bounds.midX, y: tv.bounds.midY), to: window)
        } else {
            origin = CGPoint(x: bounds.midX, y: bounds.midY)
        }

        let maxX = max(origin.x, bounds.width - origin.x)
        let maxY = max(origin.y, bounds.height - origin.y)
        let maxRadius = hypot(maxX, maxY) + 12.0

        // Trigger the iPadOS System Status Bar flip right as the wave sweeps across the top status bar
        // (halfway toward the top-left clock so neither clock nor Wi-Fi flips prematurely at t=0).
        let statusBarAnchorX = min(max(72.0, bounds.width * 0.42), bounds.width - 72.0)
        let statusBarTriggerRadius = max(48.0, hypot(origin.x - statusBarAnchorX, origin.y - 12.0))

        let maskLayer = CAShapeLayer()
        maskLayer.frame = bounds
        maskLayer.fillRule = .evenOdd
        maskLayer.path = makeEvenOddCutoutPath(bounds: bounds, center: origin, radius: 0.5)
        snapshotView.layer.mask = maskLayer

        updateContainerVideoCutoutMask(for: container, in: window)
        container.insertSubview(snapshotView, at: 0)
        window.bringSubviewToFront(container)

        UIView.performWithoutAnimation {
            commit()
        }

        let wave = RippleWave(
            snapshotView: snapshotView,
            maskLayer: maskLayer,
            bounds: bounds,
            origin: origin,
            maxRadius: maxRadius,
            duration: duration,
            targetAppearanceMode: targetAppearanceMode,
            statusBarTriggerRadius: statusBarTriggerRadius,
            vault: vault
        )
        activeWaves.append(wave)
        ensureDisplayLinkRunning()
    }

    private func ensureDisplayLinkRunning() {
        guard displayLink == nil else { return }
        let link = CADisplayLink(target: self, selector: #selector(handleRippleTick(_:)))
        if #available(iOS 15.0, *) {
            link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
        }
        link.add(to: .main, forMode: .common)
        displayLink = link
    }

    @objc private func handleRippleTick(_ link: CADisplayLink) {
        guard !activeWaves.isEmpty else {
            clearAllWaves()
            return
        }

        let now = link.timestamp
        var remaining: [RippleWave] = []
        remaining.reserveCapacity(activeWaves.count)

        CATransaction.begin()
        CATransaction.setDisableActions(true)

        for wave in activeWaves {
            if wave.startTime == 0 {
                wave.startTime = now
            }
            let rawT = min(1.0, max(0.0, (now - wave.startTime) / wave.duration))
            let eased: Double
            if rawT < 0.5 {
                eased = 4.0 * rawT * rawT * rawT
            } else {
                let f = -2.0 * rawT + 2.0
                eased = 1.0 - (f * f * f) / 2.0
            }
            let radius = CGFloat(eased) * wave.maxRadius
            wave.maskLayer.path = makeEvenOddCutoutPath(
                bounds: wave.bounds,
                center: wave.origin,
                radius: radius
            )
            if !wave.statusBarApplied, radius >= wave.statusBarTriggerRadius {
                wave.statusBarApplied = true
                if let targetMode = wave.targetAppearanceMode {
                    applyStatusBarAndWindowStyle(targetMode, vault: wave.vault)
                }
            }
            if rawT >= 1.0 {
                wave.snapshotView.removeFromSuperview()
            } else {
                remaining.append(wave)
            }
        }

        CATransaction.commit()
        activeWaves = remaining

        if activeWaves.isEmpty {
            clearAllWaves()
        }
    }

    private func clearAllWaves() {
        displayLink?.invalidate()
        displayLink = nil
        for wave in activeWaves {
            if !wave.statusBarApplied, let targetMode = wave.targetAppearanceMode {
                applyStatusBarAndWindowStyle(targetMode, vault: wave.vault)
            }
            wave.snapshotView.removeFromSuperview()
        }
        activeWaves.removeAll()
        overlayContainer?.layer.mask = nil
        overlayContainer?.removeFromSuperview()
        overlayContainer = nil
        overlayWindow = nil
    }
}
