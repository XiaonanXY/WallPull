import AVFoundation
import QuartzCore
import SwiftUI
import UIKit

/// GPU-driven circular lake-ripple theme transition (native-scale bitmap + CABasicAnimation mask).
/// Punches clean rounded cutouts over live playing AVPlayerLayer cards and cancels on background or window resize.
@MainActor
final class ThemeRippleController: NSObject {
    static let shared = ThemeRippleController()

    private final class RippleWave {
        let snapshotView: UIImageView; let targetAppearanceMode: AppearanceMode?; weak var vault: LocalVaultStore?
        var statusBarApplied = false; var statusBarWork, finishWork: DispatchWorkItem?
        init(snapshotView: UIImageView, targetAppearanceMode: AppearanceMode?, vault: LocalVaultStore?) {
            self.snapshotView = snapshotView; self.targetAppearanceMode = targetAppearanceMode; self.vault = vault
        }
        func cancelWorks() { statusBarWork?.cancel(); statusBarWork = nil; finishWork?.cancel(); finishWork = nil }
    }

    private weak var overlayWindow: UIWindow?
    private var overlayContainer: UIView?
    private var boundsObservation: NSKeyValueObservation?
    private var activeWaves: [RippleWave] = []
    private override init() { super.init() }

    func applyWindowStyle(_ mode: AppearanceMode, vault: LocalVaultStore? = nil) {
        let style = mode.uiUserInterfaceStyle
        vault?.statusBarAppearanceMode = mode
        for scene in UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }) {
            for win in scene.windows {
                if win.overrideUserInterfaceStyle != style { win.overrideUserInterfaceStyle = style }
                if let rv = win.rootViewController?.view, rv.overrideUserInterfaceStyle != style { rv.overrideUserInterfaceStyle = style }
            }
        }
    }

    func cancelAllImmediately() { clearAllWaves() }

    func toggleAppearance(vault: LocalVaultStore, from triggerView: UIView? = nil) {
        let win = activeKeyWindow(from: triggerView)
        switchAppearance(vault: vault, to: effectiveStyle(for: win, mode: vault.appearanceMode) == .dark ? .light : .dark, from: triggerView)
    }

    func switchAppearance(vault: LocalVaultStore, to nextMode: AppearanceMode, from triggerView: UIView? = nil) {
        guard vault.appearanceMode != nextMode else { return }
        let targetWin = activeKeyWindow(from: triggerView)
        let changes = effectiveStyle(for: targetWin, mode: vault.appearanceMode) != effectiveStyle(for: targetWin, mode: nextMode)
        guard changes, !UIAccessibility.isReduceMotionEnabled, let win = targetWin else {
            withoutAnimation { vault.appearanceMode = nextMode }; applyWindowStyle(nextMode, vault: vault); return
        }
        enqueueCircularRipple(in: win, from: triggerView, duration: 0.86, targetAppearanceMode: nextMode, vault: vault) {
            withoutAnimation { vault.appearanceMode = nextMode }
            let style = nextMode.uiUserInterfaceStyle
            if let rv = win.rootViewController?.view, rv.overrideUserInterfaceStyle != style { rv.overrideUserInterfaceStyle = style }
        }
    }

    func switchAccentHex(vault: LocalVaultStore, to nextHex: String, from triggerView: UIView? = nil) {
        let normalized = normalizeHexColor(nextHex) ?? nextHex
        guard vault.accentHex.caseInsensitiveCompare(normalized) != .orderedSame else { return }
        let commit: () -> Void = { withoutAnimation { vault.accentHex = normalized } }
        guard !UIAccessibility.isReduceMotionEnabled, let win = activeKeyWindow(from: triggerView) else { commit(); return }
        enqueueCircularRipple(in: win, from: triggerView, duration: 0.76, targetAppearanceMode: nil, vault: vault, commit: commit)
    }

    private func applyStatusBarAndWindowStyle(_ mode: AppearanceMode, vault: LocalVaultStore?) {
        withoutAnimation { vault?.statusBarAppearanceMode = mode }
        let style = mode.uiUserInterfaceStyle
        for scene in UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }) {
            for win in scene.windows where win.overrideUserInterfaceStyle != style { win.overrideUserInterfaceStyle = style }
        }
    }

    private func effectiveStyle(for window: UIWindow?, mode: AppearanceMode) -> UIUserInterfaceStyle {
        if mode != .system { return mode.uiUserInterfaceStyle }
        let base = window?.windowScene?.screen.traitCollection.userInterfaceStyle ?? .unspecified
        return base != .unspecified ? base : (window?.traitCollection.userInterfaceStyle ?? .light)
    }

    private func ensureOverlayContainer(in window: UIWindow) -> UIView {
        if let existing = overlayContainer, overlayWindow === window, existing.superview === window {
            existing.frame = window.bounds; window.bringSubviewToFront(existing); return existing
        }
        clearAllWaves()
        let c = UIView(frame: window.bounds); c.backgroundColor = .clear; c.isUserInteractionEnabled = false; c.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        window.addSubview(c); overlayWindow = window; overlayContainer = c
        let initialSize = window.bounds.size
        boundsObservation = window.observe(\.bounds, options: [.new]) { [weak self] win, _ in
            Task { @MainActor [weak self] in if win.bounds.size != initialSize { self?.clearAllWaves() } }
        }
        return c
    }

    private func updateContainerVideoCutoutMask(for container: UIView, in window: UIWindow) {
        var rects: [CGRect] = []; let winBounds = window.bounds
        func walk(_ v: UIView) {
            guard v !== container, !v.isHidden, v.alpha > 0.08 else { return }
            if let pl = v.layer as? AVPlayerLayer, let p = pl.player, p.rate > 0.01, v.bounds.width > 24, v.bounds.height > 24 {
                if let sv = v.enclosingScrollView {
                    let r = v.convert(v.bounds, to: window).intersection(winBounds).intersection(sv.convert(sv.bounds, to: window))
                    if !r.isNull, r.width > 24, r.height > 24, let hit = window.hitTest(CGPoint(x: r.midX, y: r.midY), with: nil),
                       hit.isDescendant(of: sv) || sv.isDescendant(of: hit) { rects.append(r) }
                }
                return
            }
            v.subviews.forEach(walk)
        }
        walk(window)
        guard !rects.isEmpty else { container.layer.mask = nil; return }
        let path = CGMutablePath(); path.addRect(winBounds)
        for r in rects { let inset = r.insetBy(dx: 0.5, dy: 0.5); if inset.width > 8 && inset.height > 8 { path.addPath(UIBezierPath(roundedRect: inset, cornerRadius: 15.5).cgPath) } }
        let mask = CAShapeLayer(); mask.frame = winBounds; mask.fillRule = .evenOdd; mask.path = path
        container.layer.mask = mask
    }

    private func evenOddCirclePath(bounds: CGRect, center: CGPoint, radius: CGFloat) -> CGPath {
        let p = CGMutablePath(); p.addRect(bounds); let r = max(0.5, radius)
        p.addEllipse(in: CGRect(x: center.x - r, y: center.y - r, width: r * 2, height: r * 2)); return p
    }

    /// Inverts cubic-bezier(0.65, 0, 0.35, 1) to find the exact time fraction when progress reaches `targetY`.
    private func easeInOutTimeForProgress(_ targetY: Double) -> Double {
        let y = min(1, max(0, targetY))
        var lo = 0.0, hi = 1.0
        for _ in 0..<14 {
            let u = (lo + hi) * 0.5
            if u * u * (3 - 2 * u) < y { lo = u } else { hi = u }
        }
        let u = (lo + hi) * 0.5, omt = 1 - u
        return 3 * omt * omt * u * 0.65 + 3 * omt * u * u * 0.35 + u * u * u
    }

    private func enqueueCircularRipple(in window: UIWindow, from triggerView: UIView?, duration: CFTimeInterval, targetAppearanceMode: AppearanceMode?, vault: LocalVaultStore?, commit: () -> Void) {
        let container = ensureOverlayContainer(in: window), hadWaves = !activeWaves.isEmpty
        container.isHidden = true
        let fmt = UIGraphicsImageRendererFormat.default(); fmt.scale = window.screen.scale; fmt.opaque = true
        let bitmap = UIGraphicsImageRenderer(bounds: window.bounds, format: fmt).image { _ in window.drawHierarchy(in: window.bounds, afterScreenUpdates: hadWaves) }
        container.isHidden = false

        let bounds = window.bounds
        let snap = UIImageView(image: bitmap); snap.frame = bounds; snap.contentMode = .scaleToFill; snap.isUserInteractionEnabled = false
        let origin: CGPoint = (triggerView?.window === window && ((triggerView?.bounds.width ?? 0) > 0 || (triggerView?.bounds.height ?? 0) > 0))
            ? (triggerView?.convert(CGPoint(x: triggerView?.bounds.midX ?? 0, y: triggerView?.bounds.midY ?? 0), to: window) ?? CGPoint(x: bounds.midX, y: bounds.midY))
            : CGPoint(x: bounds.midX, y: bounds.midY)

        let maxR = hypot(max(origin.x, bounds.width - origin.x), max(origin.y, bounds.height - origin.y)) + 12
        let startPath = evenOddCirclePath(bounds: bounds, center: origin, radius: 0.5)
        let endPath = evenOddCirclePath(bounds: bounds, center: origin, radius: maxR)
        let maskLayer = CAShapeLayer(); maskLayer.frame = bounds; maskLayer.fillRule = .evenOdd; maskLayer.path = endPath
        snap.layer.mask = maskLayer

        updateContainerVideoCutoutMask(for: container, in: window)
        container.insertSubview(snap, at: 0); window.bringSubviewToFront(container)
        UIView.performWithoutAnimation { commit() }

        let anim = CABasicAnimation(keyPath: "path")
        anim.fromValue = startPath; anim.toValue = endPath; anim.duration = duration
        anim.timingFunction = CAMediaTimingFunction(controlPoints: 0.65, 0, 0.35, 1); anim.fillMode = .both
        maskLayer.add(anim, forKey: "wp_ripple_expand")

        let wave = RippleWave(snapshotView: snap, targetAppearanceMode: targetAppearanceMode, vault: vault)
        activeWaves.append(wave)
        if let targetMode = targetAppearanceMode {
            let ratio = min(0.92, max(0.08, Double(max(48, hypot(origin.x - min(max(72, bounds.width * 0.42), bounds.width - 72), origin.y - 12)) / max(1, maxR))))
            let timeFrac = easeInOutTimeForProgress(ratio)
            let work = DispatchWorkItem { [weak self, weak wave] in
                guard let self, let wave, !wave.statusBarApplied else { return }
                wave.statusBarApplied = true; self.applyStatusBarAndWindowStyle(targetMode, vault: wave.vault)
            }
            wave.statusBarWork = work; DispatchQueue.main.asyncAfter(deadline: .now() + duration * timeFrac, execute: work)
        }
        let finishWork = DispatchWorkItem { [weak self, weak wave] in
            guard let self, let wave else { return }
            if !wave.statusBarApplied, let targetMode = wave.targetAppearanceMode {
                wave.statusBarApplied = true; self.applyStatusBarAndWindowStyle(targetMode, vault: wave.vault)
            }
            wave.snapshotView.removeFromSuperview(); self.activeWaves.removeAll { $0 === wave }
            if self.activeWaves.isEmpty { self.clearAllWaves() }
        }
        wave.finishWork = finishWork; DispatchQueue.main.asyncAfter(deadline: .now() + duration + 0.03, execute: finishWork)
    }

    private func clearAllWaves() {
        boundsObservation?.invalidate(); boundsObservation = nil
        for wave in activeWaves {
            wave.cancelWorks()
            if !wave.statusBarApplied, let targetMode = wave.targetAppearanceMode { applyStatusBarAndWindowStyle(targetMode, vault: wave.vault) }
            wave.snapshotView.layer.mask?.removeAllAnimations(); wave.snapshotView.removeFromSuperview()
        }
        activeWaves.removeAll(); overlayContainer?.layer.mask = nil; overlayContainer?.removeFromSuperview()
        overlayContainer = nil; overlayWindow = nil
    }
}
