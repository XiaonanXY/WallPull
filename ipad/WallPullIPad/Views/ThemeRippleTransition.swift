import AVFoundation
import QuartzCore
import SwiftUI
import UIKit

/// Multi-wave 120Hz concentric lake-ripple theme transition (restored from verified v1.0.5 CADisplayLink engine).
/// 1. Uses `CADisplayLink` (60–120Hz) + `CATransaction.setDisableActions(true)` instead of `CABasicAnimation(keyPath: "path")`
///    so rapid consecutive light/dark clicks NEVER flash or tear.
/// 2. Captures immutable GPU pixel bitmaps (zero premature font/material color flip before the wave passes).
/// 3. Punches clean rounded cutouts over visible playing `AVPlayerLayer` cards so live videos never pause or stutter.
/// 4. Flips the iPadOS System Status Bar (time/Wi-Fi/battery) right as the wave sweeps across the top bar.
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
        var warmupTicksLeft: Int = 2
        var postCommitTicksLeft: Int = 2
        var pendingCommit: (() -> Void)?
        var maskInstalled: Bool = false

        init(
            snapshotView: UIImageView,
            maskLayer: CAShapeLayer,
            bounds: CGRect,
            origin: CGPoint,
            maxRadius: CGFloat,
            duration: CFTimeInterval,
            targetAppearanceMode: AppearanceMode?,
            statusBarTriggerRadius: CGFloat,
            vault: LocalVaultStore?,
            pendingCommit: (() -> Void)?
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
            self.pendingCommit = pendingCommit
        }
    }

    private weak var overlayWindow: UIWindow?
    private var overlayContainer: UIView?
    private var initialContainerSize: CGSize = .zero
    private var activeWaves: [RippleWave] = []
    private var displayLink: CADisplayLink?
    private var desiredAppearanceMode: AppearanceMode?

    private override init() {
        super.init()
    }

    func cancelAllImmediately() {
        clearAllWaves()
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

    func toggleAppearance(vault: LocalVaultStore, from triggerView: UIView? = nil) {
        let targetWindow = resolveWindow(from: triggerView)
        let currentMode = desiredAppearanceMode ?? vault.appearanceMode
        let currentStyle = effectiveStyle(for: targetWindow, mode: currentMode)
        let nextMode: AppearanceMode = (currentStyle == .dark) ? .light : .dark
        switchAppearance(vault: vault, to: nextMode, from: triggerView)
    }

    func switchAppearance(vault: LocalVaultStore, to nextMode: AppearanceMode, from triggerView: UIView? = nil) {
        let currentMode = desiredAppearanceMode ?? vault.appearanceMode
        guard currentMode != nextMode else { return }

        let targetWindow = resolveWindow(from: triggerView)
        let currentStyle = effectiveStyle(for: targetWindow, mode: currentMode)
        let nextStyle = effectiveStyle(for: targetWindow, mode: nextMode)
        guard currentStyle != nextStyle, !UIAccessibility.isReduceMotionEnabled, let window = targetWindow else {
            desiredAppearanceMode = nil
            var tx = Transaction()
            tx.disablesAnimations = true
            withTransaction(tx) { vault.appearanceMode = nextMode }
            applyWindowStyle(nextMode, vault: vault)
            return
        }

        // If an earlier tap has not committed yet and the user bounced back to the live style,
        // cancel the pending wave cleanly with zero flash.
        if let lastUncommitted = activeWaves.last(where: { $0.pendingCommit != nil }),
           lastUncommitted.targetAppearanceMode != nil,
           effectiveStyle(for: window, mode: vault.appearanceMode) == nextStyle {
            for w in activeWaves {
                w.pendingCommit = nil
                w.statusBarApplied = true
            }
            clearAllWaves()
            return
        }

        desiredAppearanceMode = nextMode
        enqueueCircularRipple(
            in: window,
            from: triggerView,
            duration: 0.78,
            targetAppearanceMode: nextMode,
            vault: vault
        ) {
            var tx = Transaction()
            tx.disablesAnimations = true
            withTransaction(tx) { vault.appearanceMode = nextMode }
            self.applyContentOnlyStyle(nextMode, in: window)
        }
    }

    func switchAccentHex(vault: LocalVaultStore, to nextHex: String, from triggerView: UIView? = nil) {
        let normalized = normalizeHexColor(nextHex) ?? nextHex
        guard vault.accentHex.caseInsensitiveCompare(normalized) != .orderedSame else { return }

        let commit: () -> Void = {
            var tx = Transaction()
            tx.disablesAnimations = true
            withTransaction(tx) { vault.accentHex = normalized }
        }

        guard !UIAccessibility.isReduceMotionEnabled, let window = resolveWindow(from: triggerView) else {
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
        if let win = triggerView?.window { return win }
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        return scenes.flatMap(\.windows).first(where: \.isKeyWindow) ?? scenes.first?.windows.first
    }

    private func effectiveStyle(for window: UIWindow?, mode: AppearanceMode) -> UIUserInterfaceStyle {
        switch mode {
        case .light: return .light
        case .dark: return .dark
        case .system:
            let base = window?.windowScene?.screen.traitCollection.userInterfaceStyle ?? .unspecified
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
        initialContainerSize = window.bounds.size
        return container
    }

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
                if let sv = view.enclosingScrollView {
                    r = r.intersection(sv.convert(sv.bounds, to: window))
                }
                r = r.intersection(winBounds)
                if !r.isNull, r.width > 24, r.height > 24,
                   let hit = window.hitTest(CGPoint(x: r.midX, y: r.midY), with: nil),
                   let sv = view.enclosingScrollView,
                   hit.isDescendant(of: sv) || sv.isDescendant(of: hit) {
                    rects.append(r)
                }
                return
            }
            for sub in view.subviews { walk(sub) }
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
            path.addPath(UIBezierPath(roundedRect: inset, cornerRadius: 15.5).cgPath)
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
        commit: @escaping () -> Void
    ) {
        let container = ensureOverlayContainer(in: window)

        // Never hide `container` or pass `afterScreenUpdates: true` during capture: on iPadOS 27
        // that flushes the uncovered window for 1–2 frames (white/black flash). Because each new
        // wave is inserted at index 0 behind prior rings, capturing the visible composite yields
        // identical inner-ring pixels with zero flashes.
        let bitmap = renderImmutableWindowBitmap(in: window, afterUpdates: false)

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

        let statusBarAnchorX = min(max(72.0, bounds.width * 0.42), bounds.width - 72.0)
        let statusBarTriggerRadius = max(48.0, hypot(origin.x - statusBarAnchorX, origin.y - 12.0))

        let maskLayer = CAShapeLayer()
        maskLayer.frame = bounds
        maskLayer.fillRule = .evenOdd
        maskLayer.path = makeEvenOddCutoutPath(bounds: bounds, center: origin, radius: 0.5)

        // Flush any earlier uncommitted wave immediately (hidden safely beneath active snapshots)
        // before queuing the latest commit so theme changes stay strictly ordered.
        for prev in activeWaves where prev.pendingCommit != nil {
            let fn = prev.pendingCommit
            prev.pendingCommit = nil
            prev.warmupTicksLeft = 0
            UIView.performWithoutAnimation { fn?() }
        }

        updateContainerVideoCutoutMask(for: container, in: window)
        container.insertSubview(snapshotView, at: 0)
        window.bringSubviewToFront(container)

        let wave = RippleWave(
            snapshotView: snapshotView,
            maskLayer: maskLayer,
            bounds: bounds,
            origin: origin,
            maxRadius: maxRadius,
            duration: duration,
            targetAppearanceMode: targetAppearanceMode,
            statusBarTriggerRadius: statusBarTriggerRadius,
            vault: vault,
            pendingCommit: commit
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
        if let win = overlayWindow, win.bounds.size != initialContainerSize {
            clearAllWaves()
            return
        }

        let now = link.timestamp
        var remaining: [RippleWave] = []
        remaining.reserveCapacity(activeWaves.count)

        CATransaction.begin()
        CATransaction.setDisableActions(true)

        for wave in activeWaves {
            // Wait until the solid snapshot is composited on RenderServer before flipping the
            // underlying theme, then hold 2 frames so SwiftUI renders behind it with zero flash.
            if wave.warmupTicksLeft > 0 {
                wave.warmupTicksLeft -= 1
                remaining.append(wave)
                continue
            }
            if let commit = wave.pendingCommit {
                wave.pendingCommit = nil
                UIView.performWithoutAnimation { commit() }
                remaining.append(wave)
                continue
            }
            if wave.postCommitTicksLeft > 0 {
                wave.postCommitTicksLeft -= 1
                remaining.append(wave)
                continue
            }
            if !wave.maskInstalled {
                wave.maskInstalled = true
                wave.snapshotView.layer.mask = wave.maskLayer
            }
            if wave.startTime == 0 { wave.startTime = now }
            let rawT = min(1.0, max(0.0, (now - wave.startTime) / wave.duration))
            let eased: Double
            if rawT < 0.5 {
                eased = 4.0 * rawT * rawT * rawT
            } else {
                let f = -2.0 * rawT + 2.0
                eased = 1.0 - (f * f * f) / 2.0
            }
            let radius = CGFloat(eased) * wave.maxRadius
            wave.maskLayer.path = makeEvenOddCutoutPath(bounds: wave.bounds, center: wave.origin, radius: radius)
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

        if activeWaves.isEmpty { clearAllWaves() }
    }

    private func clearAllWaves() {
        displayLink?.invalidate()
        displayLink = nil
        for wave in activeWaves {
            if let commit = wave.pendingCommit {
                wave.pendingCommit = nil
                UIView.performWithoutAnimation { commit() }
            }
            if !wave.statusBarApplied, let targetMode = wave.targetAppearanceMode {
                applyStatusBarAndWindowStyle(targetMode, vault: wave.vault)
            }
            wave.snapshotView.removeFromSuperview()
        }
        activeWaves.removeAll()
        desiredAppearanceMode = nil
        overlayContainer?.layer.mask = nil
        overlayContainer?.removeFromSuperview()
        overlayContainer = nil
        overlayWindow = nil
    }
}
