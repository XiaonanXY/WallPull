import SwiftUI
import UIKit

// MARK: - 1. BorderGlow Multi-Select Conic Gradient Border (CoreAnimation GPU Layer)
final class HardwareGlowBorderView: UIView {
    private let baseRingLayer = CAShapeLayer(), ringContainerLayer = CALayer()
    private let snakeGradientLayer = CAGradientLayer(), snakeMaskLayer = CAShapeLayer()
    private var cornerRadius: CGFloat = 16, borderLineWidth: CGFloat = 3.2
    private var currentAccentColor: UIColor = .systemPurple, lastBoundsSize: CGSize = .zero

    override var intrinsicContentSize: CGSize { CGSize(width: UIView.noIntrinsicMetric, height: UIView.noIntrinsicMetric) }

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false; backgroundColor = .clear; clipsToBounds = true
        baseRingLayer.fillColor = nil; layer.addSublayer(baseRingLayer)
        ringContainerLayer.masksToBounds = false; layer.addSublayer(ringContainerLayer)

        snakeGradientLayer.type = .conic
        snakeGradientLayer.startPoint = CGPoint(x: 0.5, y: 0.5); snakeGradientLayer.endPoint = CGPoint(x: 0.5, y: 0)
        snakeGradientLayer.colors = [
            UIColor.clear.cgColor, UIColor.clear.cgColor,
            UIColor(red: 0.145, green: 0.388, blue: 0.922, alpha: 0.95).cgColor,
            UIColor(red: 0.0, green: 0.749, blue: 0.910, alpha: 0.98).cgColor,
            UIColor(red: 0.0, green: 0.851, blue: 0.494, alpha: 0.98).cgColor,
            UIColor(red: 1.0, green: 0.835, blue: 0.0, alpha: 0.98).cgColor,
            UIColor(red: 1.0, green: 0.090, blue: 0.267, alpha: 0.95).cgColor,
            UIColor.clear.cgColor,
        ]
        snakeGradientLayer.locations = [0, 0.62, 0.70, 0.77, 0.84, 0.90, 0.96, 1]
        ringContainerLayer.addSublayer(snakeGradientLayer)
        snakeMaskLayer.fillColor = nil; snakeMaskLayer.strokeColor = UIColor.white.cgColor
        ringContainerLayer.mask = snakeMaskLayer
        startSpinIfNeeded()
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    func update(accentColor: UIColor, cornerRadius: CGFloat, lineWidth: CGFloat) {
        let changed = abs(self.cornerRadius - cornerRadius) > 0.01 || abs(self.borderLineWidth - lineWidth) > 0.01
        self.cornerRadius = cornerRadius; self.borderLineWidth = lineWidth; self.currentAccentColor = accentColor
        snakeMaskLayer.lineWidth = lineWidth
        if changed { lastBoundsSize = .zero; setNeedsLayout() }
        startSpinIfNeeded()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil { startSpinIfNeeded() } else { snakeGradientLayer.removeAnimation(forKey: "wp_glow_spin") }
    }

    private func startSpinIfNeeded() {
        let reduce = UIAccessibility.isReduceMotionEnabled
        ringContainerLayer.isHidden = reduce
        baseRingLayer.strokeColor = currentAccentColor.withAlphaComponent(reduce ? 1 : 0.42).cgColor
        baseRingLayer.lineWidth = reduce ? borderLineWidth : max(1.6, borderLineWidth * 0.6)
        if reduce { snakeGradientLayer.removeAnimation(forKey: "wp_glow_spin"); return }
        if snakeGradientLayer.animation(forKey: "wp_glow_spin") == nil {
            let a = CABasicAnimation(keyPath: "transform.rotation.z")
            a.fromValue = 0; a.toValue = Double.pi * 2; a.duration = 2.8; a.repeatCount = .infinity; a.isRemovedOnCompletion = false
            snakeGradientLayer.add(a, forKey: "wp_glow_spin")
        }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard bounds.width > 1, bounds.height > 1, bounds.size != lastBoundsSize else { return }
        lastBoundsSize = bounds.size
        CATransaction.begin(); CATransaction.setDisableActions(true)
        let inset = borderLineWidth * 0.5
        let path = UIBezierPath(roundedRect: bounds.insetBy(dx: inset, dy: inset), cornerRadius: max(0, cornerRadius - inset)).cgPath
        baseRingLayer.frame = bounds; baseRingLayer.path = path
        ringContainerLayer.frame = bounds; snakeMaskLayer.frame = bounds; snakeMaskLayer.path = path
        let diag = ceil(hypot(bounds.width, bounds.height)) + 16
        snakeGradientLayer.bounds = CGRect(x: 0, y: 0, width: diag, height: diag)
        snakeGradientLayer.position = CGPoint(x: bounds.midX, y: bounds.midY)
        CATransaction.commit()
    }
}

struct BorderGlowOverlay: UIViewRepresentable {
    let accentColor: Color; var cornerRadius: CGFloat = 16, lineWidth: CGFloat = 3.2
    func makeUIView(context: Context) -> HardwareGlowBorderView { let v = HardwareGlowBorderView(); updateUIView(v, context: context); return v }
    func updateUIView(_ uiView: HardwareGlowBorderView, context: Context) { uiView.update(accentColor: UIColor(accentColor), cornerRadius: cornerRadius, lineWidth: lineWidth) }
}

// MARK: - 2. SpringCheck & PulseHeart
private struct SpringCheckmarkShape: Shape {
    func path(in r: CGRect) -> Path {
        var p = Path()
        p.move(to: CGPoint(x: r.width * 0.25, y: r.height * 0.52))
        p.addLine(to: CGPoint(x: r.width * 0.44, y: r.height * 0.71))
        p.addLine(to: CGPoint(x: r.width * 0.76, y: r.height * 0.31))
        return p
    }
}

struct SpringCheckBadge: View {
    let checked: Bool; let accentColor: Color; var size: CGFloat = 25
    var body: some View {
        ZStack {
            Circle().fill(checked ? accentColor : Color.black.opacity(0.42)).frame(width: size, height: size).scaleEffect(checked ? 1.06 : 0.94)
            Circle().strokeBorder(Color.white.opacity(checked ? 1 : 0.88), lineWidth: 1.6).frame(width: size, height: size)
            SpringCheckmarkShape().trim(from: 0, to: checked ? 1 : 0)
                .stroke(Color.white, style: StrokeStyle(lineWidth: 2.3, lineCap: .round, lineJoin: .round)).frame(width: size, height: size)
        }.animation(.spring(response: 0.24, dampingFraction: 0.55), value: checked)
    }
}

struct PulseHeartButton: View {
    let isFavorite: Bool; let onToggle: () -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var heartScale: CGFloat = 1
    @State private var burstProgress: CGFloat = 0
    @State private var showBurst = false
    private let heartPink = Color(hex: "#FF4D6D")

    var body: some View {
        Button {
            let willFav = !isFavorite; onToggle()
            guard !reduceMotion else { return }
            if willFav {
                showBurst = true; burstProgress = 0; heartScale = 1.48
                withAnimation(.spring(response: 0.34, dampingFraction: 0.44)) { heartScale = 1 }
                withAnimation(.easeOut(duration: 0.54)) { burstProgress = 1 }
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.56) { showBurst = false; burstProgress = 0 }
            } else {
                withAnimation(.spring(response: 0.22, dampingFraction: 0.72)) { heartScale = 0.85 }
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { withAnimation(.spring(response: 0.26, dampingFraction: 0.72)) { heartScale = 1 } }
            }
        } label: {
            ZStack {
                if showBurst && !reduceMotion {
                    Circle().stroke(heartPink.opacity(max(0, 1 - burstProgress)), lineWidth: 2.2)
                        .frame(width: 28, height: 28).scaleEffect(1 + burstProgress * 0.95).allowsHitTesting(false)
                    ForEach(0..<6, id: \.self) { idx in
                        let rad = Double(idx) * .pi / 3, dist = 14 + Double(burstProgress) * 12
                        Circle().fill(heartPink.opacity(max(0, 1 - burstProgress))).frame(width: 3.5, height: 3.5)
                            .offset(x: cos(rad) * dist, y: sin(rad) * dist).allowsHitTesting(false)
                    }
                }
                Image(systemName: isFavorite ? "heart.fill" : "heart").font(.system(size: 12.5, weight: .bold))
                    .foregroundStyle(isFavorite ? heartPink : Color.white.opacity(0.92)).scaleEffect(heartScale)
                    .frame(width: 28, height: 28).background(.black.opacity(0.42), in: Circle())
            }
            .wallPullMinimumHitArea(28)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(isFavorite ? "取消喜欢" : "设为喜欢")
    }
}

// MARK: - 3. ShinyText, NewlyLanded Flip Bounce, RollingCounter & ElasticVideoSlider
struct ShinyTextTitle: View {
    let text: String; var font: Font = .system(size: 23, weight: .bold, design: .rounded)
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var sweepProgress: CGFloat = -0.5; @State private var didSweep = false

    var body: some View {
        let base = colorScheme == .dark ? Color.white : Color(hex: "#18181B")
        let shine = colorScheme == .dark ? Color(hex: "#E0E7FF") : Color(hex: "#7C3AED")
        Text(text).font(font).foregroundStyle(base)
            .overlay(Group {
                if !didSweep && !reduceMotion {
                    GeometryReader { geo in
                        let w = max(1, geo.size.width)
                        LinearGradient(stops: [.init(color: .clear, location: 0), .init(color: shine.opacity(0.75), location: 0.5), .init(color: .clear, location: 1)], startPoint: .topLeading, endPoint: .bottomTrailing)
                            .frame(width: w * 0.55).offset(x: sweepProgress * w * 1.6)
                    }.mask(Text(text).font(font)).allowsHitTesting(false)
                }
            })
            .onAppear {
                guard !didSweep && !reduceMotion else { didSweep = true; return }
                sweepProgress = -0.6
                withAnimation(.easeInOut(duration: 2).delay(0.4)) { sweepProgress = 1.2 }
                DispatchQueue.main.asyncAfter(deadline: .now() + 2.5) { didSweep = true }
            }
    }
}

struct NewlyLandedFlipBounceModifier: ViewModifier {
    let isNewlyLanded: Bool; let accentColor: Color; let onSettled: () -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var flipDegrees: Double = 0
    @State private var bounceScale: CGFloat = 1
    @State private var bounceY: CGFloat = 0
    @State private var fadeOpacity: Double = 1
    @State private var didAnimate = false

    func body(content: Content) -> some View {
        let showBack = !reduceMotion && abs(flipDegrees) > 90
        content.opacity(showBack ? 0 : fadeOpacity)
            .overlay(Group {
                if showBack {
                    RoundedRectangle(cornerRadius: 16, style: .continuous)
                        .fill(LinearGradient(colors: [accentColor.opacity(0.9), accentColor.opacity(0.55)], startPoint: .topLeading, endPoint: .bottomTrailing))
                        .overlay(Image(systemName: "sparkles").font(.system(size: 28, weight: .bold)).foregroundStyle(Color.white.opacity(0.92)))
                }
            })
            .scaleEffect(bounceScale).offset(y: bounceY)
            .rotation3DEffect(.degrees(reduceMotion ? 0 : flipDegrees), axis: (x: 0, y: 1, z: 0), perspective: 0.55)
            .onAppear {
                guard isNewlyLanded && !didAnimate else { return }
                didAnimate = true
                if reduceMotion {
                    fadeOpacity = 0.2
                    withAnimation(.easeOut(duration: 0.16)) { fadeOpacity = 1 }
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.18) { onSettled() }
                    return
                }
                flipDegrees = -180; bounceScale = 0.52; bounceY = 18; fadeOpacity = 0.25
                withAnimation(.spring(response: 0.48, dampingFraction: 0.62, blendDuration: 0.1)) { flipDegrees = 0; bounceScale = 1.07; bounceY = -5; fadeOpacity = 1 }
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.36) { withAnimation(.spring(response: 0.32, dampingFraction: 0.58)) { bounceScale = 1; bounceY = 0 } }
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.85) { onSettled() }
            }
    }
}

struct RollingCounterText: View {
    let value: Int; var prefix = "", suffix = ""
    var body: some View {
        let label = Text("\(prefix)\(value)\(suffix)").monospacedDigit()
        if #available(iOS 16.0, *) { label.contentTransition(.numericText()).animation(.spring(response: 0.34, dampingFraction: 0.82), value: value) }
        else { label }
    }
}

struct ElasticVideoSlider: View {
    @Binding var value: Double; let total: Double; let accentColor: Color
    var onEditingChanged: (Bool) -> Void = { _ in }
    @State private var isDragging = false; @State private var edgeStretch: CGFloat = 0

    var body: some View {
        let safeTotal = max(0.5, total), progress = min(1, max(0, value / safeTotal))
        GeometryReader { geo in
            let w = max(1, geo.size.width), stretchX = 1 + abs(edgeStretch) / max(120, w) * 0.45
            ZStack(alignment: .leading) {
                Capsule().fill(Color.white.opacity(isDragging ? 0.28 : 0.20)).frame(height: isDragging ? 9 : 5)
                Capsule().fill(accentColor).frame(width: max(isDragging ? 10 : 6, w * progress), height: isDragging ? 9 : 5)
                if isDragging {
                    Circle().fill(Color.white).frame(width: 15, height: 15).shadow(color: accentColor.opacity(0.65), radius: 5)
                        .offset(x: min(max(0, w * progress - 7.5), w - 15))
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .scaleEffect(x: stretchX, y: isDragging ? 1.06 : 1, anchor: edgeStretch >= 0 ? .leading : .trailing)
            .offset(x: edgeStretch * 0.45).contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { g in
                        if !isDragging { isDragging = true; onEditingChanged(true); Haptics.impact(.light) }
                        let x = g.location.x
                        edgeStretch = x < 0 ? max(-14, (x / w) * 32) : (x > w ? min(14, ((x - w) / w) * 32) : 0)
                        value = min(1, max(0, Double(x / w))) * safeTotal
                    }
                    .onEnded { _ in withAnimation(.spring(response: 0.32, dampingFraction: 0.58)) { edgeStretch = 0; isDragging = false }; onEditingChanged(false) }
            )
            .animation(.interactiveSpring(response: 0.22, dampingFraction: 0.78), value: isDragging)
        }
        .frame(height: 28)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("视频播放进度")
        .accessibilityValue("\(formatClock(value)) / \(formatClock(safeTotal))")
        .accessibilityAdjustableAction { direction in
            let step = max(1, safeTotal * 0.05)
            onEditingChanged(true)
            switch direction {
            case .increment: value = min(safeTotal, value + step)
            case .decrement: value = max(0, value - step)
            @unknown default: break
            }
            onEditingChanged(false)
        }
    }
}

// MARK: - 4. Zero-Overhead Card Frame Tracker & GPU-Driven 3D Flip Lightbox Modal
@MainActor
final class CardFrameTracker {
    private final class WeakBox { weak var view: UIView?; init(_ v: UIView) { view = v } }
    private var boxes: [String: WeakBox] = [:]
    func register(id: String, view: UIView) { boxes[id] = WeakBox(view) }
    func unregister(id: String, view: UIView) { if boxes[id]?.view === view { boxes.removeValue(forKey: id) } }
    func rect(for id: String) -> CGRect? { guard let v = boxes[id]?.view, v.window != nil else { return nil }; return v.convert(v.bounds, to: nil) }
}

struct CardAnchorView: UIViewRepresentable {
    let id: String; let tracker: CardFrameTracker
    final class Coordinator { var lastID = ""; weak var lastView: UIView?; weak var tracker: CardFrameTracker? }
    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeUIView(context: Context) -> UIView {
        let v = UIView(); v.backgroundColor = .clear; v.isUserInteractionEnabled = false; bind(v, context.coordinator); return v
    }
    func updateUIView(_ uiView: UIView, context: Context) {
        if context.coordinator.lastID != id || context.coordinator.lastView !== uiView {
            if let prev = context.coordinator.lastView, !context.coordinator.lastID.isEmpty { context.coordinator.tracker?.unregister(id: context.coordinator.lastID, view: prev) }
            bind(uiView, context.coordinator)
        }
    }
    static func dismantleUIView(_ uiView: UIView, coordinator: Coordinator) {
        if !coordinator.lastID.isEmpty { coordinator.tracker?.unregister(id: coordinator.lastID, view: uiView) }
    }
    private func bind(_ v: UIView, _ c: Coordinator) { c.lastID = id; c.lastView = v; c.tracker = tracker; tracker.register(id: id, view: v) }
}

/// Pure render-server 2-half 3D flip container (zero per-frame SwiftUI body re-diff).
struct DetailFlipModalContainer<DetailContent: View>: View {
    let originRect: CGRect?; let coverImage: UIImage?; let isClosing: Bool; let onDismissAnimationComplete: () -> Void
    @ViewBuilder let detailContent: () -> DetailContent

    private enum FlipPhase { case atOrigin, coverMid, detailMid, expanded }
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var stage: FlipPhase = .atOrigin
    @State private var animTask: Task<Void, Never>?

    private var showingDetail: Bool { stage == .detailMid || stage == .expanded }
    private var backdropAlpha: Double { stage == .atOrigin ? 0 : (stage == .expanded ? 0.96 : 0.55) }

    var body: some View {
        GeometryReader { geo in
            let full = CGRect(origin: .zero, size: geo.size)
            let start = (originRect.flatMap { $0.width > 10 && $0.height > 10 ? $0 : nil }) ?? CGRect(x: full.midX - 140, y: full.midY - 90, width: 280, height: 180)
            let midW = (start.width + full.width) * 0.5, midH = (start.height + full.height) * 0.5
            ZStack {
                Color.black.opacity(backdropAlpha).ignoresSafeArea(.all)
                if !reduceMotion && !showingDetail {
                    Group { if let coverImage { Image(uiImage: coverImage).resizable().aspectRatio(contentMode: .fill) } else { Color(hex: "#14141B") } }
                        .frame(width: stage == .atOrigin ? start.width : midW, height: stage == .atOrigin ? start.height : midH)
                        .clipShape(RoundedRectangle(cornerRadius: stage == .atOrigin ? 16 : 8, style: .continuous))
                        .rotation3DEffect(.degrees(stage == .atOrigin ? 0 : 90), axis: (x: 0, y: 1, z: 0), perspective: 0.42)
                        .position(x: stage == .atOrigin ? start.midX : (start.midX + full.midX) * 0.5, y: stage == .atOrigin ? start.midY : (start.midY + full.midY) * 0.5)
                }
                if showingDetail {
                    detailContent()
                        .frame(width: full.width, height: full.height)
                        .clipShape(RoundedRectangle(cornerRadius: reduceMotion || stage == .expanded ? 0 : 8, style: .continuous))
                        .opacity(stage == .expanded ? 1 : (reduceMotion ? 0 : 0.45))
                        .scaleEffect(x: reduceMotion || stage == .expanded ? 1 : max(0.1, midW / max(1, full.width)), y: reduceMotion || stage == .expanded ? 1 : max(0.1, midH / max(1, full.height)))
                        .offset(x: reduceMotion || stage == .expanded ? 0 : (start.midX - full.midX) * 0.5, y: reduceMotion || stage == .expanded ? 0 : (start.midY - full.midY) * 0.5)
                        .rotation3DEffect(.degrees(reduceMotion || stage == .expanded ? 0 : -90), axis: (x: 0, y: 1, z: 0), perspective: 0.42)
                        .allowsHitTesting(stage == .expanded)
                }
            }
        }
        .ignoresSafeArea(.all).statusBar(hidden: showingDetail)
        .onAppear { runOpenAnimation() }
        .onChange(of: isClosing) { if $0 { runCloseAnimation() } }
        .onDisappear { animTask?.cancel(); animTask = nil }
    }

    private func runOpenAnimation() {
        animTask?.cancel()
        if reduceMotion {
            withoutAnimation { stage = .detailMid }
            animTask = Task { @MainActor in
                try? await Task.sleep(nanoseconds: 16_000_000)
                guard !Task.isCancelled, !isClosing else { return }
                withAnimation(.easeOut(duration: 0.14)) { stage = .expanded }
            }
            return
        }
        withoutAnimation { stage = .atOrigin }
        withAnimation(.timingCurve(0.42, 0, 1, 1, duration: 0.24)) { stage = .coverMid }
        animTask = Task { @MainActor in
            try? await Task.sleep(nanoseconds: 235_000_000)
            guard !Task.isCancelled, !isClosing else { return }
            withoutAnimation { stage = .detailMid }
            try? await Task.sleep(nanoseconds: 16_000_000)
            guard !Task.isCancelled, !isClosing else { return }
            withAnimation(.timingCurve(0, 0, 0.22, 1, duration: 0.30)) { stage = .expanded }
        }
    }

    private func runCloseAnimation() {
        animTask?.cancel()
        if reduceMotion {
            withAnimation(.easeOut(duration: 0.12)) { stage = .atOrigin }
            animTask = Task { @MainActor in
                try? await Task.sleep(nanoseconds: 130_000_000)
                guard !Task.isCancelled else { return }
                onDismissAnimationComplete()
            }
            return
        }
        withAnimation(.timingCurve(0.4, 0, 1, 1, duration: 0.19)) { stage = .detailMid }
        animTask = Task { @MainActor in
            try? await Task.sleep(nanoseconds: 185_000_000)
            guard !Task.isCancelled else { return }
            withoutAnimation { stage = .coverMid }
            try? await Task.sleep(nanoseconds: 16_000_000)
            guard !Task.isCancelled else { return }
            withAnimation(.timingCurve(0, 0, 0.2, 1, duration: 0.21)) { stage = .atOrigin }
            try? await Task.sleep(nanoseconds: 220_000_000)
            guard !Task.isCancelled else { return }
            onDismissAnimationComplete()
        }
    }
}
