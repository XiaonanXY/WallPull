import ImageIO
import QuartzCore
import SwiftUI
import UIKit

// MARK: - 120Hz GPU Spring-Tethered Card Drag & Catmull-Rom Arc-Length Rewind (iPadOS 15.4+)
//
// Enforces all 4 hard rules:
// 1. No bright border/outline on lift — soft borderless shadow opacity only.
// 2. Original card slot (cover + shadow + caption) becomes completely invisible while lifted.
// 3. 120Hz zero-jank: CADisplayLink updates only GPU CALayer transforms & opacity (zero SwiftUI diff).
// 4. Zero flash & concurrent non-hijacking: multiple cards rewind independently; tapping/dragging a
//    rewinding floating card re-grabs ONLY that card without hijacking other cards.

private struct SpringPt {
    var x: CGFloat
    var y: CGFloat
}

private struct ArcSample {
    var x: CGFloat
    var y: CGFloat
    var s: CGFloat
}

private func springClamp(_ v: CGFloat, _ lo: CGFloat, _ hi: CGFloat) -> CGFloat {
    v < lo ? lo : (v > hi ? hi : v)
}

private func springSoftLimit(_ vx: CGFloat, _ vy: CGFloat, _ maxR: CGFloat) -> SpringPt {
    guard maxR > 1e-4 else { return SpringPt(x: 0, y: 0) }
    let len = hypot(vx, vy)
    guard len > 1e-5 else { return SpringPt(x: 0, y: 0) }
    let k = (maxR * tanh(len / maxR)) / len
    return SpringPt(x: vx * k, y: vy * k)
}

private func evalCentripetalCR(
    _ p0: SpringPt, _ p1: SpringPt, _ p2: SpringPt, _ p3: SpringPt, _ u: CGFloat
) -> SpringPt {
    let d01 = max(pow(hypot(p1.x - p0.x, p1.y - p0.y), 0.5), 1e-4)
    let d12 = max(pow(hypot(p2.x - p1.x, p2.y - p1.y), 0.5), 1e-4)
    let d23 = max(pow(hypot(p3.x - p2.x, p3.y - p2.y), 0.5), 1e-4)
    let t1 = d01
    let t2 = t1 + d12
    let t3 = t2 + d23
    let t = t1 + u * (t2 - t1)

    let a1x = ((t1 - t) / t1) * p0.x + (t / t1) * p1.x
    let a1y = ((t1 - t) / t1) * p0.y + (t / t1) * p1.y
    let a2x = ((t2 - t) / d12) * p1.x + ((t - t1) / d12) * p2.x
    let a2y = ((t2 - t) / d12) * p1.y + ((t - t1) / d12) * p2.y
    let a3x = ((t3 - t) / d23) * p2.x + ((t - t2) / d23) * p3.x
    let a3y = ((t3 - t) / d23) * p2.y + ((t - t2) / d23) * p3.y

    let b1x = ((t2 - t) / t2) * a1x + (t / t2) * a2x
    let b1y = ((t2 - t) / t2) * a1y + (t / t2) * a2y
    let b2x = ((t3 - t) / (t3 - t1)) * a2x + ((t - t1) / (t3 - t1)) * a3x
    let b2y = ((t3 - t) / (t3 - t1)) * a2y + ((t - t1) / (t3 - t1)) * a3y

    return SpringPt(
        x: ((t2 - t) / d12) * b1x + ((t - t1) / d12) * b2x,
        y: ((t2 - t) / d12) * b1y + ((t - t1) / d12) * b2y
    )
}

private func buildCentripetalArcLUT(_ points: [SpringPt]) -> [ArcSample]? {
    guard points.count >= 2 else { return nil }
    var clean: [SpringPt] = [points[0]]
    clean.reserveCapacity(points.count)
    for i in 1..<points.count {
        let prev = clean[clean.count - 1]
        if hypot(points[i].x - prev.x, points[i].y - prev.y) >= 0.8 {
            clean.append(points[i])
        }
    }
    let tail = points[points.count - 1]
    let last = clean[clean.count - 1]
    if hypot(tail.x - last.x, tail.y - last.y) > 1e-3 {
        clean.append(tail)
    }
    guard clean.count >= 2 else { return nil }

    let n = clean.count
    let pS = SpringPt(x: 2 * clean[0].x - clean[1].x, y: 2 * clean[0].y - clean[1].y)
    let pE = SpringPt(x: 2 * clean[n - 1].x - clean[n - 2].x, y: 2 * clean[n - 1].y - clean[n - 2].y)

    var lut: [ArcSample] = [ArcSample(x: clean[0].x, y: clean[0].y, s: 0)]
    var cum: CGFloat = 0
    for i in 0..<(n - 1) {
        let q0 = i == 0 ? pS : clean[i - 1]
        let q1 = clean[i]
        let q2 = clean[i + 1]
        let q3 = (i + 2 < n) ? clean[i + 2] : pE
        let dist = hypot(q2.x - q1.x, q2.y - q1.y)
        let steps = Int(springClamp(ceil(dist / 2.5), 6, 32))
        for k in 1...steps {
            let pt = evalCentripetalCR(q0, q1, q2, q3, CGFloat(k) / CGFloat(steps))
            let p = lut[lut.count - 1]
            cum += hypot(pt.x - p.x, pt.y - p.y)
            lut.append(ArcSample(x: pt.x, y: pt.y, s: cum))
        }
    }
    return cum >= 16 ? lut : nil
}

private func sampleArcLUT(_ lut: [ArcSample], _ targetS: CGFloat) -> (x: CGFloat, y: CGFloat, tx: CGFloat, ty: CGFloat) {
    let li = lut.count - 1
    if targetS <= 0 {
        let dx = lut[1].x - lut[0].x
        let dy = lut[1].y - lut[0].y
        let len = max(hypot(dx, dy), 1e-4)
        return (lut[0].x, lut[0].y, dx / len, dy / len)
    }
    if targetS >= lut[li].s {
        let dx = lut[li].x - lut[li - 1].x
        let dy = lut[li].y - lut[li - 1].y
        let len = max(hypot(dx, dy), 1e-4)
        return (lut[li].x, lut[li].y, dx / len, dy / len)
    }
    var lo = 0
    var hi = li
    while lo + 1 < hi {
        let mid = (lo + hi) >> 1
        if lut[mid].s <= targetS { lo = mid } else { hi = mid }
    }
    let a = lut[lo]
    let b = lut[hi]
    let frac = (b.s - a.s > 1e-6) ? ((targetS - a.s) / (b.s - a.s)) : 0
    let dx = b.x - a.x
    let dy = b.y - a.y
    let len = max(hypot(dx, dy), 1e-4)
    return (a.x + dx * frac, a.y + dy * frac, dx / len, dy / len)
}

struct SpringCardVisualDescriptor {
    let itemID: String
    let imageURL: URL
    let fallbackURL: URL
    let thumbRevision: Int
    let isTransparentCutout: Bool
    let accentColor: UIColor
    let surfaceColor: UIColor
    let badgeTexts: [(text: String, accent: Bool)]
    let durationBadge: String?
}

/// Transparent window-level overlay that passes through all touches EXCEPT direct hits on
/// a rewinding/settling floating card (allowing mid-rewind re-grab without hijacking other cards).
private final class SpringDragOverlayHostView: UIView {
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        for sub in subviews.reversed() {
            guard !sub.isHidden, sub.alpha > 0.01, sub.isUserInteractionEnabled else { continue }
            let local = convert(point, to: sub)
            if let hit = sub.hitTest(local, with: event) {
                return hit
            }
        }
        return nil
    }
}

private final class SpringFloatingCardView: UIView {
    let cardID: String
    let shadowView = UIView()
    let surfaceView = UIView()
    let badgesContainer = UIView()

    init(cardID: String, frame: CGRect, cornerRadius: CGFloat, image: UIImage?, descriptor: SpringCardVisualDescriptor) {
        self.cardID = cardID
        super.init(frame: frame)
        backgroundColor = .clear
        clipsToBounds = false
        isUserInteractionEnabled = true

        // Pre-rendered soft borderless elevation shadow — only opacity + translateY updated per frame.
        shadowView.frame = bounds
        shadowView.backgroundColor = .clear
        shadowView.isUserInteractionEnabled = false
        shadowView.layer.shadowColor = UIColor(red: 0.06, green: 0.09, blue: 0.16, alpha: 1.0).cgColor
        shadowView.layer.shadowOpacity = 0.36
        shadowView.layer.shadowRadius = 22
        shadowView.layer.shadowOffset = .zero
        shadowView.layer.shadowPath = UIBezierPath(
            roundedRect: bounds.insetBy(dx: 4, dy: 4),
            cornerRadius: cornerRadius
        ).cgPath
        shadowView.alpha = 0
        addSubview(shadowView)

        // Card artwork surface — strictly zero bright border/outline.
        surfaceView.frame = bounds
        surfaceView.backgroundColor = descriptor.isTransparentCutout
            ? UIColor(white: 0.88, alpha: 1.0)
            : descriptor.surfaceColor
        surfaceView.layer.cornerRadius = cornerRadius
        surfaceView.layer.cornerCurve = .continuous
        surfaceView.clipsToBounds = true
        surfaceView.isUserInteractionEnabled = false
        addSubview(surfaceView)

        let iv = UIImageView(frame: surfaceView.bounds)
        iv.image = image
        iv.contentMode = descriptor.isTransparentCutout ? .scaleAspectFit : .scaleAspectFill
        iv.clipsToBounds = true
        iv.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        surfaceView.addSubview(iv)

        // Inner badge layer (driven by secondary parallax spring for subtle jelly depth).
        badgesContainer.frame = surfaceView.bounds
        badgesContainer.backgroundColor = .clear
        badgesContainer.isUserInteractionEnabled = false
        surfaceView.addSubview(badgesContainer)
        buildBadges(in: badgesContainer, descriptor: descriptor)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    private func buildBadges(in container: UIView, descriptor: SpringCardVisualDescriptor) {
        let pad: CGFloat = 9
        var xCursor: CGFloat = pad
        let pillH: CGFloat = 20
        let yPos = container.bounds.height - pad - pillH

        for badge in descriptor.badgeTexts {
            let label = UILabel()
            label.text = badge.text
            label.font = UIFont.systemFont(ofSize: 10, weight: .semibold)
            label.textColor = .white
            label.sizeToFit()
            let pillW = label.bounds.width + 14
            guard xCursor + pillW < container.bounds.width - pad else { break }

            let pill = UIView(frame: CGRect(x: xCursor, y: yPos, width: pillW, height: pillH))
            pill.backgroundColor = badge.accent
                ? descriptor.accentColor.withAlphaComponent(0.88)
                : UIColor.black.withAlphaComponent(0.55)
            pill.layer.cornerRadius = pillH * 0.5
            label.center = CGPoint(x: pillW * 0.5, y: pillH * 0.5)
            pill.addSubview(label)
            container.addSubview(pill)
            xCursor += pillW + 5
        }

        if let dur = descriptor.durationBadge, !dur.isEmpty {
            let label = UILabel()
            label.text = dur
            label.font = UIFont.monospacedDigitSystemFont(ofSize: 10, weight: .semibold)
            label.textColor = .white
            label.sizeToFit()
            let pillW = label.bounds.width + 14
            let pill = UIView(frame: CGRect(x: container.bounds.width - pad - pillW, y: yPos, width: pillW, height: pillH))
            pill.backgroundColor = UIColor.black.withAlphaComponent(0.56)
            pill.layer.cornerRadius = pillH * 0.5
            label.center = CGPoint(x: pillW * 0.5, y: pillH * 0.5)
            pill.addSubview(label)
            container.addSubview(pill)
        }
    }
}

@MainActor
final class SpringCardDragController: NSObject {
    static let shared = SpringCardDragController()

    private enum Mode {
        case dragging
        case rewinding
        case settling
        case idle
    }

    private final class ActiveCard {
        let id: String
        var mode: Mode = .dragging
        let floatingView: SpringFloatingCardView
        weak var tracker: CardFrameTracker?
        var setOriginalHidden: (Bool) -> Void
        var anchorCenter: CGPoint
        var grabOffset: CGPoint
        var x: CGFloat = 0
        var y: CGFloat = 0
        var vx: CGFloat = 0
        var vy: CGFloat = 0
        var tx: CGFloat = 0
        var ty: CGFloat = 0
        var lift: CGFloat = 0
        var liftVel: CGFloat = 0
        var liftTgt: CGFloat = 1
        var ix: CGFloat = 0
        var iy: CGFloat = 0
        var ivx: CGFloat = 0
        var ivy: CGFloat = 0
        var rawPath: [SpringPt] = [SpringPt(x: 0, y: 0)]
        var arcLUT: [ArcSample]? = nil
        var totalArc: CGFloat = 0
        var curS: CGFloat = 0
        var rwElapsed: CGFloat = 0
        var rwDur: CGFloat = 0.55

        init(
            id: String,
            floatingView: SpringFloatingCardView,
            tracker: CardFrameTracker?,
            setOriginalHidden: @escaping (Bool) -> Void,
            anchorCenter: CGPoint,
            grabOffset: CGPoint
        ) {
            self.id = id
            self.floatingView = floatingView
            self.tracker = tracker
            self.setOriginalHidden = setOriginalHidden
            self.anchorCenter = anchorCenter
            self.grabOffset = grabOffset
        }
    }

    private let stiffness: CGFloat = 480
    private let dampingRatio: CGFloat = 0.64
    private let innerParallax: CGFloat = 0.85
    private let sampleDist: CGFloat = 8

    private weak var hostWindow: UIWindow?
    private var hostOverlay: SpringDragOverlayHostView?
    private var activeCards: [String: ActiveCard] = [:]
    private var displayLink: CADisplayLink?
    private var lastTimestamp: CFTimeInterval = 0

    private override init() {
        super.init()
    }

    private static func resolveCardImage(descriptor: SpringCardVisualDescriptor) -> UIImage? {
        let key720 = RetinaThumbnailCache.cacheKey(url: descriptor.imageURL, revision: descriptor.thumbRevision, maxPixelSize: 720)
        if let cached = RetinaThumbnailCache.shared.image(forKey: key720) {
            return cached
        }
        let opts: [CFString: Any] = [
            kCGImageSourceThumbnailMaxPixelSize: 720,
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
        ]
        for url in [descriptor.imageURL, descriptor.fallbackURL] {
            if let src = CGImageSourceCreateWithURL(url as CFURL, nil),
               let cg = CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary) {
                let img = UIImage(cgImage: cg)
                RetinaThumbnailCache.shared.setImage(img, forKey: key720)
                return img
            }
        }
        return nil
    }

    func beginDrag(
        descriptor: SpringCardVisualDescriptor,
        sourceCoverView: UIView,
        tracker: CardFrameTracker,
        touchInWindow: CGPoint,
        setOriginalHidden: @escaping (Bool) -> Void
    ) -> Bool {
        guard !UIAccessibility.isReduceMotionEnabled else { return false }
        guard let window = sourceCoverView.window else { return false }

        let overlay = ensureOverlay(in: window)
        let touchInOverlay = overlay.convert(touchInWindow, from: window)

        if let existing = activeCards[descriptor.itemID] {
            existing.setOriginalHidden = setOriginalHidden
            regrab(card: existing, touchInOverlay: touchInOverlay)
            return true
        }

        let coverRect = sourceCoverView.convert(sourceCoverView.bounds, to: overlay)
        guard coverRect.width > 12, coverRect.height > 12 else { return false }

        let artwork = Self.resolveCardImage(descriptor: descriptor)
        let floating = SpringFloatingCardView(
            cardID: descriptor.itemID,
            frame: coverRect,
            cornerRadius: 16,
            image: artwork,
            descriptor: descriptor
        )
        let regrabPan = UIPanGestureRecognizer(target: self, action: #selector(handleFloatingRegrabPan(_:)))
        regrabPan.maximumNumberOfTouches = 1
        floating.addGestureRecognizer(regrabPan)
        overlay.addSubview(floating)
        overlay.bringSubviewToFront(floating)

        // Hide original card slot (cover + shadow + caption) immediately without animation.
        setOriginalHidden(true)

        let anchorCenter = CGPoint(x: coverRect.midX, y: coverRect.midY)
        let grabOffset = CGPoint(x: touchInOverlay.x - anchorCenter.x, y: touchInOverlay.y - anchorCenter.y)
        let card = ActiveCard(
            id: descriptor.itemID,
            floatingView: floating,
            tracker: tracker,
            setOriginalHidden: setOriginalHidden,
            anchorCenter: anchorCenter,
            grabOffset: grabOffset
        )
        card.tx = 0
        card.ty = 0

        activeCards[descriptor.itemID] = card
        UIImpactFeedbackGenerator(style: .medium).impactOccurred()
        ensureDisplayLink()
        return true
    }

    func updateDrag(cardID: String, touchInWindow: CGPoint) {
        guard let card = activeCards[cardID], card.mode == .dragging,
              let overlay = hostOverlay, let win = hostWindow else { return }
        let loc = overlay.convert(touchInWindow, from: win)
        card.tx = loc.x - card.anchorCenter.x - card.grabOffset.x
        card.ty = loc.y - card.anchorCenter.y - card.grabOffset.y
    }

    func endDrag(cardID: String) {
        guard let card = activeCards[cardID], card.mode == .dragging else { return }

        // Sync live slot origin in case user scrolled while another card was returning.
        if let tracker = card.tracker, let liveRect = tracker.rect(for: cardID), let overlay = hostOverlay {
            let liveInOverlay = overlay.convert(liveRect, from: nil)
            let newAnchor = CGPoint(x: liveInOverlay.midX, y: liveInOverlay.midY)
            let dx = card.anchorCenter.x - newAnchor.x
            let dy = card.anchorCenter.y - newAnchor.y
            if abs(dx) > 0.5 || abs(dy) > 0.5 {
                CATransaction.begin()
                CATransaction.setDisableActions(true)
                card.floatingView.center = newAnchor
                CATransaction.commit()
                card.anchorCenter = newAnchor
                card.x += dx
                card.y += dy
                card.rawPath = card.rawPath.map { SpringPt(x: $0.x + dx, y: $0.y + dy) }
                if !card.rawPath.isEmpty {
                    card.rawPath[0] = SpringPt(x: 0, y: 0)
                }
            }
        }

        card.rawPath.append(SpringPt(x: card.x, y: card.y))
        if let lut = buildCentripetalArcLUT(card.rawPath) {
            card.arcLUT = lut
            card.totalArc = lut[lut.count - 1].s
            card.curS = card.totalArc
            card.rwElapsed = 0
            let baseDur = 0.26 + pow(card.totalArc, 0.72) * 0.0105
            card.rwDur = springClamp(baseDur, 0.26, 1.85)
            card.mode = .rewinding
            card.liftTgt = 0.45
        } else {
            card.arcLUT = nil
            card.mode = .settling
            card.liftTgt = 0
        }
        ensureDisplayLink()
    }

    func cancelAllImmediately() {
        stopDisplayLink()
        for card in activeCards.values {
            card.setOriginalHidden(false)
            card.floatingView.removeFromSuperview()
        }
        activeCards.removeAll()
        hostOverlay?.removeFromSuperview()
        hostOverlay = nil
        hostWindow = nil
    }

    private func regrab(card: ActiveCard, touchInOverlay: CGPoint) {
        let curCenter = CGPoint(x: card.anchorCenter.x + card.x, y: card.anchorCenter.y + card.y)
        card.grabOffset = CGPoint(x: touchInOverlay.x - curCenter.x, y: touchInOverlay.y - curCenter.y)
        card.tx = touchInOverlay.x - card.anchorCenter.x - card.grabOffset.x
        card.ty = touchInOverlay.y - card.anchorCenter.y - card.grabOffset.y

        if card.mode == .rewinding, let lut = card.arcLUT, card.curS > 2 {
            var kept: [SpringPt] = [SpringPt(x: 0, y: 0)]
            var d = sampleDist
            while d < card.curS - 2 {
                let p = sampleArcLUT(lut, d)
                kept.append(SpringPt(x: p.x, y: p.y))
                d += sampleDist
            }
            kept.append(SpringPt(x: card.x, y: card.y))
            card.rawPath = kept
        } else {
            card.rawPath = [SpringPt(x: 0, y: 0), SpringPt(x: card.x, y: card.y)]
        }

        card.arcLUT = nil
        card.mode = .dragging
        card.liftTgt = 1
        hostOverlay?.bringSubviewToFront(card.floatingView)
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        ensureDisplayLink()
    }

    @objc private func handleFloatingRegrabPan(_ pan: UIPanGestureRecognizer) {
        guard let floating = pan.view as? SpringFloatingCardView,
              let card = activeCards[floating.cardID],
              let overlay = hostOverlay else { return }
        let loc = pan.location(in: overlay)
        switch pan.state {
        case .began:
            if card.mode == .rewinding || card.mode == .settling {
                regrab(card: card, touchInOverlay: loc)
            }
        case .changed:
            if card.mode == .dragging {
                card.tx = loc.x - card.anchorCenter.x - card.grabOffset.x
                card.ty = loc.y - card.anchorCenter.y - card.grabOffset.y
            }
        case .ended, .cancelled, .failed:
            if card.mode == .dragging {
                endDrag(cardID: card.id)
            }
        default:
            break
        }
    }

    private func ensureOverlay(in window: UIWindow) -> SpringDragOverlayHostView {
        if let existing = hostOverlay, hostWindow === window, existing.superview === window {
            existing.frame = window.bounds
            window.bringSubviewToFront(existing)
            return existing
        }
        hostOverlay?.removeFromSuperview()
        let v = SpringDragOverlayHostView(frame: window.bounds)
        v.backgroundColor = .clear
        v.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        window.addSubview(v)
        hostWindow = window
        hostOverlay = v
        return v
    }

    private func ensureDisplayLink() {
        guard displayLink == nil else { return }
        let link = CADisplayLink(target: self, selector: #selector(handleTick(_:)))
        if #available(iOS 15.0, *) {
            link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
        }
        lastTimestamp = CACurrentMediaTime()
        link.add(to: .main, forMode: .common)
        displayLink = link
    }

    private func stopDisplayLink() {
        displayLink?.invalidate()
        displayLink = nil
    }

    @objc private func handleTick(_ link: CADisplayLink) {
        guard !activeCards.isEmpty else {
            stopDisplayLink()
            return
        }
        let now = link.timestamp
        let dt = min(max(0, CGFloat(now - lastTimestamp)), 0.05)
        lastTimestamp = now

        let maxSub: CGFloat = 1.0 / 480.0
        let steps = dt > 0 ? max(1, Int(ceil(dt / maxSub))) : 0
        let sub = steps > 0 ? (dt / CGFloat(steps)) : 0
        var finishedIDs: [String] = []

        for (id, card) in activeCards {
            for _ in 0..<steps {
                stepSubstep(card, dt: sub)
                if card.mode == .idle { break }
            }
            if card.mode == .idle {
                finishedIDs.append(id)
            } else {
                render(card)
            }
        }

        for id in finishedIDs {
            if let card = activeCards.removeValue(forKey: id) {
                card.setOriginalHidden(false)
                card.floatingView.removeFromSuperview()
                UIImpactFeedbackGenerator(style: .soft).impactOccurred()
            }
        }

        if activeCards.isEmpty {
            stopDisplayLink()
            hostOverlay?.removeFromSuperview()
            hostOverlay = nil
            hostWindow = nil
        }
    }

    private func stepSubstep(_ card: ActiveCard, dt: CGFloat) {
        let lk: CGFloat = 320
        let lc: CGFloat = 2 * 0.9 * sqrt(lk)
        card.liftVel += (-lk * (card.lift - card.liftTgt) - lc * card.liftVel) * dt
        card.lift = springClamp(card.lift + card.liftVel * dt, 0, 1.15)

        switch card.mode {
        case .dragging:
            let k = stiffness
            let c = 2 * dampingRatio * sqrt(k)
            card.vx += (-k * (card.x - card.tx) - c * card.vx) * dt
            card.vy += (-k * (card.y - card.ty) - c * card.vy) * dt
            card.x += card.vx * dt
            card.y += card.vy * dt
            if let last = card.rawPath.last, hypot(card.x - last.x, card.y - last.y) >= sampleDist {
                card.rawPath.append(SpringPt(x: card.x, y: card.y))
            }
        case .rewinding:
            guard let lut = card.arcLUT else {
                card.mode = .settling
                card.liftTgt = 0
                return
            }
            card.rwElapsed += dt
            let tau = springClamp(card.rwElapsed / card.rwDur, 0, 1)
            let eased = tau * tau * (3 - 2 * tau)
            let dE = (6 * tau * (1 - tau)) / card.rwDur
            let nextS = card.totalArc * (1 - eased)
            let spd = card.totalArc * dE
            let p = sampleArcLUT(lut, nextS)
            card.x = p.x
            card.y = p.y
            card.vx = -p.tx * spd
            card.vy = -p.ty * spd
            card.curS = nextS
            if nextS <= min(18, card.totalArc * 0.15) || tau >= 0.995 {
                card.mode = .settling
                card.liftTgt = 0
            }
        case .settling:
            let sk: CGFloat = 540
            let sc: CGFloat = 2 * 0.60 * sqrt(sk)
            card.vx += (-sk * card.x - sc * card.vx) * dt
            card.vy += (-sk * card.y - sc * card.vy) * dt
            card.x += card.vx * dt
            card.y += card.vy * dt
            if hypot(card.x, card.y) < 0.12 && hypot(card.vx, card.vy) < 1.4 && card.lift < 0.02 {
                card.x = 0; card.y = 0; card.vx = 0; card.vy = 0
                card.lift = 0; card.liftVel = 0
                card.ix = 0; card.iy = 0; card.ivx = 0; card.ivy = 0
                card.mode = .idle
                return
            }
        case .idle:
            return
        }

        // Secondary inner parallax spring for badge pills (3~5.5pt jelly inertia).
        let tgt = springSoftLimit(
            -0.008 * innerParallax * card.vx,
            -0.008 * innerParallax * card.vy,
            5.5 * innerParallax
        )
        let ik: CGFloat = 420
        let ic: CGFloat = 2 * 0.55 * sqrt(ik)
        card.ivx += (-ik * (card.ix - tgt.x) - ic * card.ivx) * dt
        card.ivy += (-ik * (card.iy - tgt.y) - ic * card.ivy) * dt
        card.ix += card.ivx * dt
        card.iy += card.ivy * dt
    }

    private func render(_ card: ActiveCard) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        card.floatingView.layer.transform = CATransform3DMakeTranslation(card.x, card.y, 0)
        let clampedLift = springClamp(card.lift, 0, 1)
        card.floatingView.shadowView.alpha = clampedLift
        card.floatingView.shadowView.layer.transform = CATransform3DMakeTranslation(0, clampedLift * 14, 0)
        card.floatingView.badgesContainer.layer.transform = CATransform3DMakeTranslation(card.ix, card.iy, 0)
        CATransaction.commit()
    }
}

/// Topmost transparent hit-surface mounted ONLY when Spring Drag Mode is enabled.
/// - Quick swipe (<0.14s): yields to ScrollView seamlessly.
/// - Quick tap (<0.14s release): opens detail view via onTap.
/// - Hold >=0.14s: lifts card immediately into 120Hz GPU spring physics (no context menu conflict).
struct SpringCardDragSurface: UIViewRepresentable {
    let isEnabled: Bool
    let descriptor: SpringCardVisualDescriptor
    let tracker: CardFrameTracker
    let onTap: () -> Void
    let onOriginalHiddenChange: (Bool) -> Void

    final class SurfaceView: UIView, UIGestureRecognizerDelegate {
        var descriptor: SpringCardVisualDescriptor?
        weak var tracker: CardFrameTracker?
        var onTap: (() -> Void)?
        var onOriginalHiddenChange: ((Bool) -> Void)?

        private var isDragging = false
        private weak var lockedScrollView: UIScrollView?

        private lazy var tapGesture: UITapGestureRecognizer = {
            let g = UITapGestureRecognizer(target: self, action: #selector(handleTap(_:)))
            g.delegate = self
            return g
        }()

        private lazy var longPressGesture: UILongPressGestureRecognizer = {
            let g = UILongPressGestureRecognizer(target: self, action: #selector(handleLongPress(_:)))
            g.minimumPressDuration = 0.14
            g.allowableMovement = 14
            g.cancelsTouchesInView = true
            g.delegate = self
            return g
        }()

        override init(frame: CGRect) {
            super.init(frame: frame)
            backgroundColor = .clear
            isUserInteractionEnabled = true
            tapGesture.require(toFail: longPressGesture)
            addGestureRecognizer(longPressGesture)
            addGestureRecognizer(tapGesture)
        }

        required init?(coder: NSCoder) {
            fatalError("init(coder:) has not been implemented")
        }

        override func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
            if gestureRecognizer === longPressGesture && gestureRecognizer.numberOfTouches > 1 {
                return false
            }
            return true
        }

        func gestureRecognizer(
            _ gestureRecognizer: UIGestureRecognizer,
            shouldRecognizeSimultaneouslyWith otherGestureRecognizer: UIGestureRecognizer
        ) -> Bool {
            if gestureRecognizer === longPressGesture && !isDragging {
                return otherGestureRecognizer.view is UIScrollView
            }
            return false
        }

        @objc private func handleTap(_ gr: UITapGestureRecognizer) {
            if gr.state == .ended {
                onTap?()
            }
        }

        @objc private func handleLongPress(_ gr: UILongPressGestureRecognizer) {
            guard let win = window, let desc = descriptor, let tracker else { return }
            let loc = gr.location(in: win)

            switch gr.state {
            case .began:
                lockEnclosingScrollView()
                let hiddenCallback: (Bool) -> Void = { [weak self] hidden in
                    self?.onOriginalHiddenChange?(hidden)
                }
                if SpringCardDragController.shared.beginDrag(
                    descriptor: desc,
                    sourceCoverView: self,
                    tracker: tracker,
                    touchInWindow: loc,
                    setOriginalHidden: hiddenCallback
                ) {
                    isDragging = true
                } else {
                    unlockEnclosingScrollView()
                }
            case .changed:
                if isDragging {
                    SpringCardDragController.shared.updateDrag(cardID: desc.itemID, touchInWindow: loc)
                }
            case .ended, .cancelled, .failed:
                if isDragging {
                    isDragging = false
                    SpringCardDragController.shared.endDrag(cardID: desc.itemID)
                }
                unlockEnclosingScrollView()
            default:
                break
            }
        }

        private func lockEnclosingScrollView() {
            var cur: UIView? = superview
            while let v = cur {
                if let sv = v as? UIScrollView {
                    lockedScrollView = sv
                    sv.panGestureRecognizer.isEnabled = false
                    sv.panGestureRecognizer.isEnabled = true
                    sv.isScrollEnabled = false
                    break
                }
                cur = v.superview
            }
        }

        func unlockEnclosingScrollView() {
            lockedScrollView?.isScrollEnabled = true
            lockedScrollView = nil
        }
    }

    func makeUIView(context: Context) -> SurfaceView {
        let v = SurfaceView()
        v.isUserInteractionEnabled = isEnabled
        v.descriptor = descriptor
        v.tracker = tracker
        v.onTap = onTap
        v.onOriginalHiddenChange = onOriginalHiddenChange
        return v
    }

    func updateUIView(_ uiView: SurfaceView, context: Context) {
        uiView.isUserInteractionEnabled = isEnabled
        uiView.descriptor = descriptor
        uiView.tracker = tracker
        uiView.onTap = onTap
        uiView.onOriginalHiddenChange = onOriginalHiddenChange
    }

    static func dismantleUIView(_ uiView: SurfaceView, coordinator: ()) {
        uiView.unlockEnclosingScrollView()
    }
}

/// Clean open-palm icon button glyph with gentle wave feedback on toggle (no clunky fist).
struct SpringDragHandIcon: View {
    var active: Bool
    @State private var waveAngle: Double = 0

    var body: some View {
        Image(systemName: active ? "hand.raised.fill" : "hand.raised")
            .font(.system(size: 13.5, weight: .semibold))
            .rotationEffect(.degrees(waveAngle), anchor: UnitPoint(x: 0.5, y: 0.85))
            .onChange(of: active) { isOn in
                guard isOn else {
                    withAnimation(.easeOut(duration: 0.16)) { waveAngle = 0 }
                    return
                }
                withAnimation(.easeInOut(duration: 0.12)) { waveAngle = -14 }
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.12) {
                    withAnimation(.easeInOut(duration: 0.14)) { waveAngle = 9 }
                }
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.26) {
                    withAnimation(.spring(response: 0.26, dampingFraction: 0.65)) { waveAngle = 0 }
                }
            }
    }
}
