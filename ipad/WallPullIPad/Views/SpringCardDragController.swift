import AVFoundation
import QuartzCore
import SwiftUI
import UIKit

private extension CGPoint {
    static func + (l: CGPoint, r: CGPoint) -> CGPoint { CGPoint(x: l.x + r.x, y: l.y + r.y) }
    static func - (l: CGPoint, r: CGPoint) -> CGPoint { CGPoint(x: l.x - r.x, y: l.y - r.y) }
    static func * (l: CGPoint, s: CGFloat) -> CGPoint { CGPoint(x: l.x * s, y: l.y * s) }
    static func += (l: inout CGPoint, r: CGPoint) { l = l + r }
    var length: CGFloat { hypot(x, y) }
    func softLimited(maxRadius: CGFloat) -> CGPoint {
        let len = length
        guard maxRadius > 1e-4, len > 1e-5 else { return .zero }
        return self * ((maxRadius * tanh(len / maxRadius)) / len)
    }
}

private struct ArcSample { let pt: CGPoint; let s: CGFloat }
private func springClamp(_ v: CGFloat, _ lo: CGFloat, _ hi: CGFloat) -> CGFloat { v < lo ? lo : (v > hi ? hi : v) }

private func evalCentripetalCR(_ p0: CGPoint, _ p1: CGPoint, _ p2: CGPoint, _ p3: CGPoint, _ u: CGFloat) -> CGPoint {
    let d01 = max(pow((p1 - p0).length, 0.5), 1e-4), d12 = max(pow((p2 - p1).length, 0.5), 1e-4), d23 = max(pow((p3 - p2).length, 0.5), 1e-4)
    let t1 = d01, t2 = t1 + d12, t3 = t2 + d23, t = t1 + u * d12
    let a1 = p0 * ((t1 - t) / t1) + p1 * (t / t1), a2 = p1 * ((t2 - t) / d12) + p2 * ((t - t1) / d12), a3 = p2 * ((t3 - t) / d23) + p3 * ((t - t2) / d23)
    return (a1 * ((t2 - t) / t2) + a2 * (t / t2)) * ((t2 - t) / d12) + (a2 * ((t3 - t) / (t3 - t1)) + a3 * ((t - t1) / (t3 - t1))) * ((t - t1) / d12)
}

private func buildCentripetalArcLUT(_ points: [CGPoint]) -> [ArcSample]? {
    guard points.count >= 2 else { return nil }
    var clean = [points[0]]; clean.reserveCapacity(points.count)
    for i in 1..<points.count where (points[i] - clean[clean.count - 1]).length >= 0.8 { clean.append(points[i]) }
    if let tail = points.last, let last = clean.last, (tail - last).length > 1e-3 { clean.append(tail) }
    guard clean.count >= 2 else { return nil }
    let n = clean.count, pS = clean[0] * 2 - clean[1], pE = clean[n - 1] * 2 - clean[n - 2]
    var lut = [ArcSample(pt: clean[0], s: 0)], cum: CGFloat = 0
    for i in 0..<(n - 1) {
        let q0 = i == 0 ? pS : clean[i - 1], q1 = clean[i], q2 = clean[i + 1], q3 = i + 2 < n ? clean[i + 2] : pE
        let steps = Int(springClamp(ceil((q2 - q1).length / 2.5), 6, 32))
        for k in 1...steps {
            let pt = evalCentripetalCR(q0, q1, q2, q3, CGFloat(k) / CGFloat(steps))
            cum += (pt - lut[lut.count - 1].pt).length
            lut.append(ArcSample(pt: pt, s: cum))
        }
    }
    return cum >= 16 ? lut : nil
}

private func sampleArcLUT(_ lut: [ArcSample], _ targetS: CGFloat) -> (pt: CGPoint, tan: CGPoint) {
    let li = lut.count - 1
    if targetS <= 0 { let d = lut[1].pt - lut[0].pt; return (lut[0].pt, d * (1 / max(d.length, 1e-4))) }
    if targetS >= lut[li].s { let d = lut[li].pt - lut[li - 1].pt; return (lut[li].pt, d * (1 / max(d.length, 1e-4))) }
    var lo = 0, hi = li
    while lo + 1 < hi { let mid = (lo + hi) >> 1; if lut[mid].s <= targetS { lo = mid } else { hi = mid } }
    let a = lut[lo], b = lut[hi], d = b.pt - a.pt
    return (a.pt + d * (b.s - a.s > 1e-6 ? (targetS - a.s) / (b.s - a.s) : 0), d * (1 / max(d.length, 1e-4)))
}

struct SpringCardVisualDescriptor {
    let itemID: String; let imageURL, fallbackURL: URL
    let videoURL, videoFallbackURL: URL?; let autoPlayVideo: Bool
    let thumbRevision: Int; let isTransparentCutout: Bool
    let accentColor, surfaceColor: UIColor; let badgeTexts: [(text: String, accent: Bool)]; let durationBadge: String?
}

private final class SpringDragOverlayHostView: UIView {
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        for sub in subviews.reversed() where !sub.isHidden && sub.alpha > 0.01 && sub.isUserInteractionEnabled {
            if let hit = sub.hitTest(convert(point, to: sub), with: event) { return hit }
        }
        return nil
    }
}

private final class SpringFloatingCardView: UIView {
    let cardID: String; let shadowView = UIView(), surfaceView = UIView(), artworkView = UIImageView(), badgesContainer = UIView()
    private var videoLayerView: AVPlayerLayerView?
    private var ownedPlayer: AVPlayer?
    private var borrowedPlayer = false, isPinned = false, isVideoDetached = false
    private var currentVideoURL, fallbackVideoURL: URL?
    private var readyObs, statusObs: NSKeyValueObservation?
    private var notificationObservers: [NSObjectProtocol] = []

    init(cardID: String, frame: CGRect, cornerRadius: CGFloat, image: UIImage?, descriptor: SpringCardVisualDescriptor) {
        self.cardID = cardID
        super.init(frame: frame)
        backgroundColor = .clear; clipsToBounds = false; isUserInteractionEnabled = true

        shadowView.frame = bounds; shadowView.backgroundColor = .clear; shadowView.isUserInteractionEnabled = false; shadowView.alpha = 0
        shadowView.layer.shadowColor = UIColor(red: 0.06, green: 0.09, blue: 0.16, alpha: 1).cgColor
        shadowView.layer.shadowOpacity = 0.36; shadowView.layer.shadowRadius = 22; shadowView.layer.shadowOffset = .zero
        shadowView.layer.shadowPath = UIBezierPath(roundedRect: bounds.insetBy(dx: 4, dy: 4), cornerRadius: cornerRadius).cgPath
        addSubview(shadowView)

        surfaceView.frame = bounds; surfaceView.backgroundColor = descriptor.isTransparentCutout ? UIColor(white: 0.88, alpha: 1) : descriptor.surfaceColor
        surfaceView.layer.cornerRadius = cornerRadius; surfaceView.layer.cornerCurve = .continuous; surfaceView.clipsToBounds = true; surfaceView.isUserInteractionEnabled = false
        addSubview(surfaceView)

        artworkView.frame = surfaceView.bounds; artworkView.image = image; artworkView.clipsToBounds = true
        artworkView.contentMode = descriptor.isTransparentCutout ? .scaleAspectFit : .scaleAspectFill
        artworkView.autoresizingMask = [.flexibleWidth, .flexibleHeight]; surfaceView.addSubview(artworkView)

        if descriptor.autoPlayVideo, let primaryVideoURL = descriptor.videoURL {
            let vlv = AVPlayerLayerView(frame: surfaceView.bounds)
            vlv.backgroundColor = .clear; vlv.isUserInteractionEnabled = false; vlv.alpha = 0
            vlv.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            vlv.playerLayer?.videoGravity = .resizeAspectFill
            surfaceView.addSubview(vlv)
            videoLayerView = vlv
            attachVideo(primaryURL: primaryVideoURL, fallbackURL: descriptor.videoFallbackURL)
        }

        badgesContainer.frame = surfaceView.bounds; badgesContainer.backgroundColor = .clear; badgesContainer.isUserInteractionEnabled = false
        surfaceView.addSubview(badgesContainer); buildBadges(in: badgesContainer, descriptor: descriptor)
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    private func attachVideo(primaryURL: URL, fallbackURL: URL?) {
        guard let vlv = videoLayerView else { return }
        isVideoDetached = false
        GalleryVideoPreviewCoordinator.shared.pinCardID(cardID)
        isPinned = true

        if let livePlayer = GalleryVideoPreviewCoordinator.shared.activePlayer(forCardID: cardID) {
            borrowedPlayer = true
            livePlayer.isMuted = true
            vlv.playerLayer?.videoGravity = .resizeAspectFill
            vlv.playerLayer?.player = livePlayer
            if vlv.playerLayer?.isReadyForDisplay == true {
                vlv.alpha = 1
            } else {
                readyObs = vlv.playerLayer?.observe(\.isReadyForDisplay, options: [.new, .initial]) { [weak self, weak vlv] layer, _ in
                    guard layer.isReadyForDisplay else { return }
                    Task { @MainActor [weak self, weak vlv] in
                        guard let self, !self.isVideoDetached, let vlv, vlv.playerLayer?.player != nil else { return }
                        vlv.alpha = 1
                    }
                }
            }
            if livePlayer.currentItem?.status == .readyToPlay && livePlayer.rate == 0 { livePlayer.play() }
            return
        }

        let primaryFailed = GalleryVideoPreviewCoordinator.shared.hasFailed(primaryURL)
        if primaryFailed, let fb = fallbackURL, fb != primaryURL, !GalleryVideoPreviewCoordinator.shared.hasFailed(fb) {
            startOwnedPlayer(url: fb, fallback: nil, in: vlv)
        } else if !primaryFailed {
            startOwnedPlayer(url: primaryURL, fallback: fallbackURL == primaryURL ? nil : fallbackURL, in: vlv)
        }
    }

    private func cleanupOwnedPlayer() {
        readyObs?.invalidate(); readyObs = nil
        statusObs?.invalidate(); statusObs = nil
        notificationObservers.forEach(NotificationCenter.default.removeObserver)
        notificationObservers.removeAll()
        ownedPlayer?.pause(); ownedPlayer = nil
    }

    private func startOwnedPlayer(url playURL: URL, fallback: URL?, in vlv: AVPlayerLayerView) {
        cleanupOwnedPlayer()
        guard !isVideoDetached else { return }
        currentVideoURL = playURL; fallbackVideoURL = fallback
        let item = AVPlayerItem(asset: AVURLAsset(url: playURL, options: [AVURLAssetPreferPreciseDurationAndTimingKey: false]))
        item.preferredForwardBufferDuration = 1.2
        let player = AVPlayer(playerItem: item)
        player.isMuted = true; player.actionAtItemEnd = .none
        player.preventsDisplaySleepDuringVideoPlayback = false; player.automaticallyWaitsToMinimizeStalling = false
        ownedPlayer = player

        vlv.alpha = 0; vlv.playerLayer?.videoGravity = .resizeAspectFill; vlv.playerLayer?.player = player
        readyObs = vlv.playerLayer?.observe(\.isReadyForDisplay, options: [.new, .initial]) { [weak self, weak vlv] layer, _ in
            guard layer.isReadyForDisplay else { return }
            Task { @MainActor [weak self, weak vlv] in
                guard let self, !self.isVideoDetached, let vlv, vlv.playerLayer?.player != nil else { return }
                UIView.animate(withDuration: 0.14) { vlv.alpha = 1 }
            }
        }
        statusObs = item.observe(\.status, options: [.new, .initial]) { [weak self, weak player, weak vlv] obs, _ in
            let status = obs.status
            Task { @MainActor [weak self, weak player, weak vlv] in
                guard let self, !self.isVideoDetached, let player, self.ownedPlayer === player else { return }
                if status == .readyToPlay {
                    player.isMuted = true; player.play()
                    if vlv?.playerLayer?.isReadyForDisplay == true { UIView.animate(withDuration: 0.14) { vlv?.alpha = 1 } }
                } else if status == .failed { self.handleOwnedFailure(in: vlv) }
            }
        }
        notificationObservers.append(NotificationCenter.default.addObserver(forName: .AVPlayerItemDidPlayToEndTime, object: item, queue: .main) { [weak self, weak player] _ in
            Task { @MainActor [weak self, weak player] in
                guard let self, !self.isVideoDetached, let player, self.ownedPlayer === player else { return }
                player.seek(to: .zero, toleranceBefore: .zero, toleranceAfter: .zero) { [weak self, weak player] done in
                    Task { @MainActor [weak self, weak player] in
                        guard done, let self, !self.isVideoDetached, let player, self.ownedPlayer === player else { return }
                        player.play()
                    }
                }
            }
        })
        notificationObservers.append(NotificationCenter.default.addObserver(forName: .AVPlayerItemPlaybackStalled, object: item, queue: .main) { [weak self, weak player] _ in
            Task { @MainActor [weak self, weak player] in
                guard let self, !self.isVideoDetached, let player, self.ownedPlayer === player else { return }
                player.play()
            }
        })
        notificationObservers.append(NotificationCenter.default.addObserver(forName: .AVPlayerItemFailedToPlayToEndTime, object: item, queue: .main) { [weak self, weak vlv] _ in
            Task { @MainActor [weak self, weak vlv] in self?.handleOwnedFailure(in: vlv) }
        })
        player.play()
    }

    private func handleOwnedFailure(in vlv: AVPlayerLayerView?) {
        guard !isVideoDetached else { return }
        if let cur = currentVideoURL { GalleryVideoPreviewCoordinator.shared.markFailed(cur) }
        guard let vlv, let fb = fallbackVideoURL, currentVideoURL != fb, !GalleryVideoPreviewCoordinator.shared.hasFailed(fb) else {
            cleanupOwnedPlayer(); vlv?.playerLayer?.player = nil; vlv?.alpha = 0; return
        }
        startOwnedPlayer(url: fb, fallback: nil, in: vlv)
    }

    func detachVideo() {
        guard !isVideoDetached else { return }
        isVideoDetached = true
        readyObs?.invalidate(); readyObs = nil
        statusObs?.invalidate(); statusObs = nil
        notificationObservers.forEach(NotificationCenter.default.removeObserver)
        notificationObservers.removeAll()
        if borrowedPlayer {
            borrowedPlayer = false
            videoLayerView?.playerLayer?.player = nil
        } else {
            ownedPlayer?.pause(); ownedPlayer = nil
            videoLayerView?.playerLayer?.player = nil
        }
        videoLayerView?.alpha = 0
        if isPinned { isPinned = false; GalleryVideoPreviewCoordinator.shared.unpinCardID(cardID) }
    }

    private func buildBadges(in container: UIView, descriptor: SpringCardVisualDescriptor) {
        let pad: CGFloat = 9, pillH: CGFloat = 20, yPos = container.bounds.height - pad - pillH
        var xCursor = pad
        func makePill(_ text: String, bg: UIColor, x: CGFloat, mono: Bool = false) -> CGFloat {
            let label = UILabel(); label.text = text; label.textColor = .white
            label.font = mono ? .monospacedDigitSystemFont(ofSize: 10, weight: .semibold) : .systemFont(ofSize: 10, weight: .semibold); label.sizeToFit()
            let w = label.bounds.width + 14, pill = UIView(frame: CGRect(x: x, y: yPos, width: w, height: pillH))
            pill.backgroundColor = bg; pill.layer.cornerRadius = pillH * 0.5
            label.center = CGPoint(x: w * 0.5, y: pillH * 0.5); pill.addSubview(label); container.addSubview(pill); return w
        }
        for b in descriptor.badgeTexts {
            let estW = (b.text as NSString).size(withAttributes: [.font: UIFont.systemFont(ofSize: 10, weight: .semibold)]).width + 14
            guard xCursor + estW < container.bounds.width - pad else { break }
            xCursor += makePill(b.text, bg: b.accent ? descriptor.accentColor.withAlphaComponent(0.88) : UIColor.black.withAlphaComponent(0.55), x: xCursor) + 5
        }
        if let dur = descriptor.durationBadge, !dur.isEmpty {
            let label = UILabel(); label.text = dur; label.textColor = UIColor.white.withAlphaComponent(0.96)
            label.font = .monospacedDigitSystemFont(ofSize: 10.5, weight: .semibold); label.sizeToFit()
            let dotSize: CGFloat = 5.5, dotGap: CGFloat = 4, hPad: CGFloat = 8
            let w = hPad + dotSize + dotGap + label.bounds.width + hPad
            let pill = UIView(frame: CGRect(x: container.bounds.width - pad - w, y: yPos, width: w, height: pillH))
            pill.backgroundColor = UIColor.black.withAlphaComponent(0.52); pill.layer.cornerRadius = pillH * 0.5
            let dot = UIView(frame: CGRect(x: hPad, y: (pillH - dotSize) * 0.5, width: dotSize, height: dotSize))
            dot.backgroundColor = (descriptor.autoPlayVideo && descriptor.videoURL != nil) ? .systemGreen : UIColor.white.withAlphaComponent(0.75)
            dot.layer.cornerRadius = dotSize * 0.5; pill.addSubview(dot)
            label.frame.origin = CGPoint(x: hPad + dotSize + dotGap, y: (pillH - label.bounds.height) * 0.5)
            pill.addSubview(label); container.addSubview(pill)
        }
    }
}

@MainActor
final class SpringCardDragController: NSObject {
    static let shared = SpringCardDragController()
    private enum Mode { case dragging, rewinding, settling, idle }

    private final class ActiveCard {
        let id: String; var mode: Mode = .dragging; let floatingView: SpringFloatingCardView
        weak var tracker: CardFrameTracker?; var setOriginalHidden: (Bool) -> Void
        var anchorCenter, grabOffset: CGPoint
        var pos: CGPoint = .zero, vel: CGPoint = .zero, target: CGPoint = .zero, innerPos: CGPoint = .zero, innerVel: CGPoint = .zero
        var lift: CGFloat = 0, liftVel: CGFloat = 0, liftTgt: CGFloat = 1
        var rawPath: [CGPoint] = [.zero]; var arcLUT: [ArcSample]?
        var totalArc: CGFloat = 0, curS: CGFloat = 0, rwElapsed: CGFloat = 0, rwDur: CGFloat = 0.55

        init(id: String, floatingView: SpringFloatingCardView, tracker: CardFrameTracker?, setOriginalHidden: @escaping (Bool) -> Void, anchorCenter: CGPoint, grabOffset: CGPoint) {
            self.id = id; self.floatingView = floatingView; self.tracker = tracker
            self.setOriginalHidden = setOriginalHidden; self.anchorCenter = anchorCenter; self.grabOffset = grabOffset
        }
    }

    private let stiffness: CGFloat = 480, dampingRatio: CGFloat = 0.64, innerParallax: CGFloat = 0.85, sampleDist: CGFloat = 8
    private weak var hostWindow: UIWindow?; private var hostOverlay: SpringDragOverlayHostView?
    private var activeCards: [String: ActiveCard] = [:]; private var displayLink: CADisplayLink?; private var lastTimestamp: CFTimeInterval = 0
    private override init() { super.init() }

    func beginDrag(descriptor: SpringCardVisualDescriptor, sourceCoverView: UIView, tracker: CardFrameTracker, touchInWindow: CGPoint, setOriginalHidden: @escaping (Bool) -> Void) -> Bool {
        guard !UIAccessibility.isReduceMotionEnabled, let window = sourceCoverView.window else { return false }
        let overlay = ensureOverlay(in: window), touch = overlay.convert(touchInWindow, from: window)
        if let existing = activeCards[descriptor.itemID] {
            existing.setOriginalHidden = setOriginalHidden; regrab(card: existing, touchInOverlay: touch); return true
        }
        let coverRect = sourceCoverView.convert(sourceCoverView.bounds, to: overlay)
        guard coverRect.width > 12, coverRect.height > 12 else { return false }

        let key720 = RetinaThumbnailCache.cacheKey(url: descriptor.imageURL, revision: descriptor.thumbRevision, maxPixelSize: 720)
        let cachedArtwork = RetinaThumbnailCache.shared.image(forKey: key720)
        let floating = SpringFloatingCardView(cardID: descriptor.itemID, frame: coverRect, cornerRadius: 16, image: cachedArtwork, descriptor: descriptor)
        if cachedArtwork == nil {
            let primary = descriptor.imageURL, fallback = descriptor.fallbackURL
            Task.detached(priority: .userInitiated) { [weak floating] in
                guard let img = ImagePipeline.downsample(url: primary, maxPixelSize: 720, prepareForDisplay: true)
                    ?? ImagePipeline.downsample(url: fallback, maxPixelSize: 720, prepareForDisplay: true) else { return }
                RetinaThumbnailCache.shared.setImage(img, forKey: key720)
                let target = floating
                await MainActor.run { target?.artworkView.image = img }
            }
        }

        let regrabPan = UIPanGestureRecognizer(target: self, action: #selector(handleFloatingRegrabPan(_:)))
        regrabPan.maximumNumberOfTouches = 1; floating.addGestureRecognizer(regrabPan)
        overlay.addSubview(floating); overlay.bringSubviewToFront(floating)
        setOriginalHidden(true)
        let anchor = CGPoint(x: coverRect.midX, y: coverRect.midY)
        activeCards[descriptor.itemID] = ActiveCard(id: descriptor.itemID, floatingView: floating, tracker: tracker, setOriginalHidden: setOriginalHidden, anchorCenter: anchor, grabOffset: touch - anchor)
        Haptics.impact(.medium); ensureDisplayLink(); return true
    }

    func updateDrag(cardID: String, touchInWindow: CGPoint) {
        guard let card = activeCards[cardID], card.mode == .dragging, let overlay = hostOverlay, let win = hostWindow else { return }
        card.target = overlay.convert(touchInWindow, from: win) - card.anchorCenter - card.grabOffset
    }

    func endDrag(cardID: String) {
        guard let card = activeCards[cardID], card.mode == .dragging else { return }
        if let tracker = card.tracker, let liveRect = tracker.rect(for: cardID), let overlay = hostOverlay {
            let live = overlay.convert(liveRect, from: nil), newAnchor = CGPoint(x: live.midX, y: live.midY), delta = card.anchorCenter - newAnchor
            if abs(delta.x) > 0.5 || abs(delta.y) > 0.5 {
                CATransaction.begin(); CATransaction.setDisableActions(true); card.floatingView.center = newAnchor; CATransaction.commit()
                card.anchorCenter = newAnchor; card.pos += delta; card.rawPath = card.rawPath.map { $0 + delta }
                if !card.rawPath.isEmpty { card.rawPath[0] = .zero }
            }
        }
        card.rawPath.append(card.pos)
        if let lut = buildCentripetalArcLUT(card.rawPath) {
            card.arcLUT = lut; card.totalArc = lut[lut.count - 1].s; card.curS = card.totalArc; card.rwElapsed = 0
            card.rwDur = springClamp(0.26 + pow(card.totalArc, 0.72) * 0.0105, 0.26, 1.85); card.mode = .rewinding; card.liftTgt = 0.45
        } else { card.arcLUT = nil; card.mode = .settling; card.liftTgt = 0 }
        ensureDisplayLink()
    }

    private func cleanupOverlay() {
        displayLink?.invalidate(); displayLink = nil; hostOverlay?.removeFromSuperview(); hostOverlay = nil; hostWindow = nil
    }

    func cancelAllImmediately() {
        for card in activeCards.values {
            card.floatingView.detachVideo()
            card.setOriginalHidden(false)
            card.floatingView.removeFromSuperview()
        }
        activeCards.removeAll(); cleanupOverlay()
    }

    private func regrab(card: ActiveCard, touchInOverlay: CGPoint) {
        card.grabOffset = touchInOverlay - (card.anchorCenter + card.pos)
        card.target = touchInOverlay - card.anchorCenter - card.grabOffset
        if card.mode == .rewinding, let lut = card.arcLUT, card.curS > 2 {
            var kept: [CGPoint] = [.zero], d = sampleDist
            while d < card.curS - 2 { kept.append(sampleArcLUT(lut, d).pt); d += sampleDist }
            kept.append(card.pos); card.rawPath = kept
        } else { card.rawPath = [.zero, card.pos] }
        card.arcLUT = nil; card.mode = .dragging; card.liftTgt = 1
        hostOverlay?.bringSubviewToFront(card.floatingView); Haptics.impact(.light); ensureDisplayLink()
    }

    @objc private func handleFloatingRegrabPan(_ pan: UIPanGestureRecognizer) {
        guard let floating = pan.view as? SpringFloatingCardView, let card = activeCards[floating.cardID], let overlay = hostOverlay else { return }
        let loc = pan.location(in: overlay)
        switch pan.state {
        case .began: if card.mode == .rewinding || card.mode == .settling { regrab(card: card, touchInOverlay: loc) }
        case .changed: if card.mode == .dragging { card.target = loc - card.anchorCenter - card.grabOffset }
        case .ended, .cancelled, .failed: if card.mode == .dragging { endDrag(cardID: card.id) }
        default: break
        }
    }

    private func ensureOverlay(in window: UIWindow) -> SpringDragOverlayHostView {
        if let existing = hostOverlay, hostWindow === window, existing.superview === window {
            existing.frame = window.bounds; window.bringSubviewToFront(existing); return existing
        }
        cancelAllImmediately()
        let v = SpringDragOverlayHostView(frame: window.bounds); v.backgroundColor = .clear; v.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        window.addSubview(v); hostWindow = window; hostOverlay = v; return v
    }

    private func ensureDisplayLink() {
        guard displayLink == nil else { return }
        let link = CADisplayLink(target: self, selector: #selector(handleTick(_:)))
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
        lastTimestamp = CACurrentMediaTime(); link.add(to: .main, forMode: .common); displayLink = link
    }

    @objc private func handleTick(_ link: CADisplayLink) {
        guard !activeCards.isEmpty else { displayLink?.invalidate(); displayLink = nil; return }
        let now = link.timestamp, dt = min(max(0, CGFloat(now - lastTimestamp)), 0.05); lastTimestamp = now
        let steps = dt > 0 ? max(1, Int(ceil(dt / (1 / 480)))) : 0, sub = steps > 0 ? dt / CGFloat(steps) : 0
        var finishedIDs: [String] = []
        for (id, card) in activeCards {
            for _ in 0..<steps { stepSubstep(card, dt: sub); if card.mode == .idle { break } }
            if card.mode == .idle { finishedIDs.append(id) } else { render(card) }
        }
        for id in finishedIDs {
            if let card = activeCards.removeValue(forKey: id) {
                card.floatingView.detachVideo()
                card.setOriginalHidden(false)
                card.floatingView.removeFromSuperview()
                Haptics.impact(.soft)
            }
        }
        if activeCards.isEmpty { cleanupOverlay() }
    }

    private func stepSubstep(_ card: ActiveCard, dt: CGFloat) {
        let lk: CGFloat = 320, lc = 2 * 0.9 * sqrt(lk)
        card.liftVel += (-lk * (card.lift - card.liftTgt) - lc * card.liftVel) * dt
        card.lift = springClamp(card.lift + card.liftVel * dt, 0, 1.15)
        switch card.mode {
        case .dragging:
            card.vel += ((card.pos - card.target) * -stiffness - card.vel * (2 * dampingRatio * sqrt(stiffness))) * dt
            card.pos += card.vel * dt
            if let last = card.rawPath.last, (card.pos - last).length >= sampleDist { card.rawPath.append(card.pos) }
        case .rewinding:
            guard let lut = card.arcLUT else { card.mode = .settling; card.liftTgt = 0; return }
            card.rwElapsed += dt
            let tau = springClamp(card.rwElapsed / card.rwDur, 0, 1), nextS = card.totalArc * (1 - tau * tau * (3 - 2 * tau))
            let sample = sampleArcLUT(lut, nextS)
            card.pos = sample.pt; card.vel = sample.tan * -(card.totalArc * (6 * tau * (1 - tau)) / card.rwDur); card.curS = nextS
            if nextS <= min(18, card.totalArc * 0.15) || tau >= 0.995 { card.mode = .settling; card.liftTgt = 0 }
        case .settling:
            let sk: CGFloat = 540
            card.vel += (card.pos * -sk - card.vel * (2 * 0.60 * sqrt(sk))) * dt; card.pos += card.vel * dt
            if card.pos.length < 0.12 && card.vel.length < 1.4 && card.lift < 0.02 {
                card.pos = .zero; card.vel = .zero; card.lift = 0; card.liftVel = 0; card.innerPos = .zero; card.innerVel = .zero; card.mode = .idle; return
            }
        case .idle: return
        }
        let tgt = (card.vel * (-0.008 * innerParallax)).softLimited(maxRadius: 5.5 * innerParallax), ik: CGFloat = 420
        card.innerVel += ((card.innerPos - tgt) * -ik - card.innerVel * (2 * 0.55 * sqrt(ik))) * dt
        card.innerPos += card.innerVel * dt
    }

    private func render(_ card: ActiveCard) {
        CATransaction.begin(); CATransaction.setDisableActions(true)
        card.floatingView.layer.transform = CATransform3DMakeTranslation(card.pos.x, card.pos.y, 0)
        let l = springClamp(card.lift, 0, 1)
        card.floatingView.shadowView.alpha = l
        card.floatingView.shadowView.layer.transform = CATransform3DMakeTranslation(0, l * 14, 0)
        card.floatingView.badgesContainer.layer.transform = CATransform3DMakeTranslation(card.innerPos.x, card.innerPos.y, 0)
        CATransaction.commit()
    }
}

struct SpringCardDragSurface: UIViewRepresentable {
    let isEnabled: Bool; let descriptor: SpringCardVisualDescriptor; let tracker: CardFrameTracker
    let onTap: () -> Void; let onOriginalHiddenChange: (Bool) -> Void

    final class SurfaceView: UIView, UIGestureRecognizerDelegate {
        var descriptor: SpringCardVisualDescriptor?; weak var tracker: CardFrameTracker?
        var onTap: (() -> Void)?; var onOriginalHiddenChange: ((Bool) -> Void)?
        private var isDragging = false; private weak var lockedScrollView: UIScrollView?
        private lazy var tapGesture: UITapGestureRecognizer = { let g = UITapGestureRecognizer(target: self, action: #selector(handleTap(_:))); g.delegate = self; return g }()
        private lazy var longPressGesture: UILongPressGestureRecognizer = {
            let g = UILongPressGestureRecognizer(target: self, action: #selector(handleLongPress(_:)))
            g.minimumPressDuration = 0.14; g.allowableMovement = 14; g.cancelsTouchesInView = true; g.delegate = self; return g
        }()

        override init(frame: CGRect) {
            super.init(frame: frame); backgroundColor = .clear; isUserInteractionEnabled = true
            tapGesture.require(toFail: longPressGesture); addGestureRecognizer(longPressGesture); addGestureRecognizer(tapGesture)
        }
        required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

        override func gestureRecognizerShouldBegin(_ gr: UIGestureRecognizer) -> Bool { !(gr === longPressGesture && gr.numberOfTouches > 1) }
        func gestureRecognizer(_ gr: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool { gr === longPressGesture && !isDragging && other.view is UIScrollView }
        @objc private func handleTap(_ gr: UITapGestureRecognizer) { if gr.state == .ended { onTap?() } }

        @objc private func handleLongPress(_ gr: UILongPressGestureRecognizer) {
            guard let win = window, let desc = descriptor, let tracker else { return }
            let loc = gr.location(in: win)
            switch gr.state {
            case .began:
                lockEnclosingScrollView()
                if SpringCardDragController.shared.beginDrag(descriptor: desc, sourceCoverView: self, tracker: tracker, touchInWindow: loc, setOriginalHidden: { [weak self] in self?.onOriginalHiddenChange?($0) }) { isDragging = true }
                else { unlockEnclosingScrollView() }
            case .changed: if isDragging { SpringCardDragController.shared.updateDrag(cardID: desc.itemID, touchInWindow: loc) }
            case .ended, .cancelled, .failed: if isDragging { isDragging = false; SpringCardDragController.shared.endDrag(cardID: desc.itemID) }; unlockEnclosingScrollView()
            default: break
            }
        }

        private func lockEnclosingScrollView() {
            guard let sv = enclosingScrollView else { return }
            lockedScrollView = sv; sv.panGestureRecognizer.isEnabled = false; sv.panGestureRecognizer.isEnabled = true; sv.isScrollEnabled = false
        }
        func unlockEnclosingScrollView() { lockedScrollView?.isScrollEnabled = true; lockedScrollView = nil }
        func cancelActiveDragIfNeeded() {
            if isDragging, let id = descriptor?.itemID {
                isDragging = false
                SpringCardDragController.shared.endDrag(cardID: id)
            }
            unlockEnclosingScrollView()
        }
    }

    func makeUIView(context: Context) -> SurfaceView { let v = SurfaceView(); updateUIView(v, context: context); return v }
    func updateUIView(_ uiView: SurfaceView, context: Context) {
        uiView.isUserInteractionEnabled = isEnabled; uiView.descriptor = descriptor; uiView.tracker = tracker; uiView.onTap = onTap; uiView.onOriginalHiddenChange = onOriginalHiddenChange
    }
    static func dismantleUIView(_ uiView: SurfaceView, coordinator: ()) { uiView.cancelActiveDragIfNeeded() }
}

struct SpringDragHandIcon: View {
    var active: Bool; @State private var waveAngle: Double = 0
    var body: some View {
        Image(systemName: active ? "hand.raised.fill" : "hand.raised").font(.system(size: 13.5, weight: .semibold))
            .rotationEffect(.degrees(waveAngle), anchor: UnitPoint(x: 0.5, y: 0.85))
            .onChange(of: active) { isOn in
                guard isOn else { withAnimation(.easeOut(duration: 0.16)) { waveAngle = 0 }; return }
                withAnimation(.easeInOut(duration: 0.12)) { waveAngle = -14 }
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.12) { withAnimation(.easeInOut(duration: 0.14)) { waveAngle = 9 } }
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.26) { withAnimation(.spring(response: 0.26, dampingFraction: 0.65)) { waveAngle = 0 } }
            }
    }
}
