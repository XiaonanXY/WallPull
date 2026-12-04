import SwiftUI
import UIKit

// MARK: - 1. Touch Hit-Area, Numeric Transition & Floating Material Surface
extension View {
    func wallPullMinimumHitArea(_ side: CGFloat = 28, horizontal: Bool = true) -> some View {
        let inset = max(0, (44 - side) / 2), hInset: CGFloat = horizontal ? inset : 0
        return padding(.vertical, inset).padding(.horizontal, hInset)
            .contentShape(Rectangle())
            .padding(.vertical, -inset).padding(.horizontal, -hInset)
    }
    @ViewBuilder func wallPullNumericContentTransition() -> some View {
        if #available(iOS 16.0, *) { contentTransition(.numericText()) } else { self }
    }
    func wallPullFloatingSurface<S: InsettableShape>(in shape: S) -> some View { modifier(WallPullFloatingSurfaceModifier(shape: shape)) }
}

struct WallPullFloatingSurfaceModifier<S: InsettableShape>: ViewModifier {
    let shape: S
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    func body(content: Content) -> some View {
        Group {
            if reduceTransparency { content.background(WallPullPalette.elevatedPill(colorScheme), in: shape) }
            else { content.background(.ultraThinMaterial, in: shape) }
        }
        .overlay(shape.strokeBorder(WallPullPalette.hairline(colorScheme), lineWidth: 1))
    }
}

// MARK: - 2. 4-Digit Segmented PIN Input + Sliding Focus Ring + Error Shake
private struct HorizontalShakeEffect: GeometryEffect {
    var animatableData: CGFloat
    func effectValue(size: CGSize) -> ProjectionTransform { ProjectionTransform(CGAffineTransform(translationX: sin(animatableData * .pi * 4) * 7, y: 0)) }
}

struct SegmentedPinInputView: View {
    @Binding var pin: String
    var length = 4, isDisabled = false, shakeTrigger = 0, hasError = false
    var accentColor: Color
    var onComplete: ((String) -> Void)? = nil

    @Environment(\.colorScheme) private var colorScheme
    @FocusState private var isFocused: Bool
    @Namespace private var slotNS

    var body: some View {
        let activeIdx = min(length - 1, pin.count)
        ZStack {
            TextField("", text: Binding(
                get: { pin },
                set: { raw in
                    let digits = String(raw.filter(\.isNumber).prefix(length))
                    if digits != pin { pin = digits; if digits.count == length { onComplete?(digits) } }
                }
            ))
            .keyboardType(.numberPad).textContentType(.oneTimeCode).focused($isFocused).disabled(isDisabled)
            .frame(width: 1, height: 1).opacity(0.015)

            HStack(spacing: 10) {
                ForEach(0..<length, id: \.self) { idx in
                    let ch = idx < pin.count ? String(pin[pin.index(pin.startIndex, offsetBy: idx)]) : ""
                    let isSlotActive = isFocused && activeIdx == idx && pin.count < length, isFilled = !ch.isEmpty
                    ZStack {
                        RoundedRectangle(cornerRadius: 14, style: .continuous).fill(hasError ? Color.red.opacity(0.09) : WallPullPalette.elevatedPill(colorScheme))
                        if isSlotActive {
                            RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(accentColor, lineWidth: 2.2)
                                .matchedGeometryEffect(id: "wp_pin_focus", in: slotNS)
                        } else {
                            RoundedRectangle(cornerRadius: 14, style: .continuous)
                                .strokeBorder(hasError ? Color.red.opacity(0.75) : (isFilled ? accentColor.opacity(0.5) : WallPullPalette.hairline(colorScheme)), lineWidth: isFilled || hasError ? 1.5 : 1)
                        }
                        if isFilled {
                            Text(ch).font(.system(size: 25, weight: .bold, design: .monospaced)).foregroundStyle(.primary)
                                .wallPullNumericContentTransition().transition(.scale(scale: 0.78).combined(with: .opacity))
                        } else { Circle().fill(Color.secondary.opacity(0.28)).frame(width: 6, height: 6) }
                    }
                    .frame(width: 54, height: 60)
                    .animation(.spring(response: 0.24, dampingFraction: 0.8), value: pin)
                    .animation(.spring(response: 0.24, dampingFraction: 0.8), value: isSlotActive)
                }
            }
            .contentShape(Rectangle()).onTapGesture { if !isDisabled { isFocused = true } }
        }
        .modifier(HorizontalShakeEffect(animatableData: CGFloat(shakeTrigger)))
        .animation(.easeOut(duration: 0.34), value: shakeTrigger)
        .onAppear { if !isDisabled { DispatchQueue.main.asyncAfter(deadline: .now() + 0.12) { isFocused = true } } }
    }
}

// MARK: - 3. Touch Before/After Pixel Compare Slider
struct TouchCompareSliderView: View {
    let beforeImage, afterImage: UIImage
    var beforeLabel = "保留最优", afterLabel = "候选副本", accentColor: Color, showsDarkBackdrop = true
    @State private var fraction: CGFloat = 0.5
    @State private var knobYFraction: CGFloat = 0.5
    @State private var isDragging = false
    @State private var crossedHalfOnce = false

    private func rubber(_ raw: CGFloat, limit: CGFloat = 0.03) -> CGFloat {
        raw < 0 ? -limit * (1 - 1 / (-raw * 20 + 1)) : (raw > 1 ? 1 + limit * (1 - 1 / ((raw - 1) * 20 + 1)) : raw)
    }

    private var compareKnob: some View {
        HStack(spacing: isDragging ? 7 : 3) {
            Image(systemName: "chevron.left")
            Image(systemName: "chevron.right")
        }
        .font(.system(size: 11, weight: .bold))
        .foregroundStyle(.white)
        .frame(width: isDragging ? 48 : 36, height: isDragging ? 32 : 36)
        .background(Color.black.opacity(0.74), in: Capsule())
        .overlay(Capsule().strokeBorder(Color.white.opacity(0.42), lineWidth: 1))
        .shadow(color: .black.opacity(0.35), radius: 8, y: 2)
    }

    private func compareLabels(fitW: CGFloat, splitX: CGFloat) -> some View {
        let leftOpacity = Double(max(CGFloat(0), min(CGFloat(1), (splitX - 90) / 28)))
        let rightOpacity = Double(max(CGFloat(0), min(CGFloat(1), (fitW - 90 - splitX) / 28)))
        return VStack {
            HStack {
                Text(beforeLabel)
                    .font(.system(size: 11, weight: .bold, design: .rounded))
                    .wallPullPill(foreground: .white, fill: Color.green.opacity(0.88), hPad: 9, vPad: 4)
                    .opacity(leftOpacity)
                Spacer()
                Text(afterLabel)
                    .font(.system(size: 11, weight: .bold, design: .rounded))
                    .wallPullPill(foreground: .white, fill: Color.black.opacity(0.68), hPad: 9, vPad: 4)
                    .opacity(rightOpacity)
            }
            .padding(10)
            Spacer()
        }
        .allowsHitTesting(false)
    }

    private func compareCanvas(fitW: CGFloat, fitH: CGFloat, splitX: CGFloat, knobY: CGFloat) -> some View {
        ZStack {
            if showsDarkBackdrop { Color.black.opacity(0.88) } else { Color.clear }
            Image(uiImage: afterImage).resizable().scaledToFit().frame(width: fitW, height: fitH)
            Image(uiImage: beforeImage).resizable().scaledToFit().frame(width: fitW, height: fitH)
                .mask(HStack(spacing: 0) { Rectangle().frame(width: splitX); Spacer(minLength: 0) })
            compareLabels(fitW: fitW, splitX: splitX)
            Rectangle().fill(Color.white.opacity(0.92)).frame(width: 2, height: fitH)
                .shadow(color: .black.opacity(0.55), radius: 4)
                .position(x: splitX, y: fitH / 2)
                .allowsHitTesting(false)
            compareKnob
                .position(x: splitX, y: knobY)
                .allowsHitTesting(false)
        }
        .frame(width: fitW, height: fitH)
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(Color.white.opacity(0.14), lineWidth: 1))
        .contentShape(Rectangle())
    }

    var body: some View {
        GeometryReader { geo in
            let maxW = max(1, geo.size.width), maxH = max(1, geo.size.height)
            let imgRatio = max(0.05, beforeImage.size.width / max(1, beforeImage.size.height))
            let fitW = (maxW / maxH) > imgRatio ? maxH * imgRatio : maxW
            let fitH = (maxW / maxH) > imgRatio ? maxH : maxW / imgRatio
            let splitX = fitW * max(0, min(1, fraction))
            let minKnobY = min(fitH * 0.5, max(28, fitH * 0.08))
            let maxKnobY = max(fitH * 0.5, min(fitH - 28, fitH * 0.92))
            let knobY = max(minKnobY, min(maxKnobY, fitH * knobYFraction))

            compareCanvas(fitW: fitW, fitH: fitH, splitX: splitX, knobY: knobY)
                .gesture(
                    DragGesture(minimumDistance: 0)
                        .onChanged { g in
                            isDragging = true
                            let next = max(0, min(1, rubber(g.location.x / max(1, fitW))))
                            if !crossedHalfOnce && abs(next - 0.5) < 0.014 { crossedHalfOnce = true; Haptics.impact(.light) }
                            else if abs(next - 0.5) > 0.05 { crossedHalfOnce = false }
                            fraction = next
                            knobYFraction = max(minKnobY, min(maxKnobY, g.location.y)) / max(1, fitH)
                        }
                        .onEnded { _ in withAnimation(.spring(response: 0.25, dampingFraction: 0.82)) { isDragging = false } }
                )
                .onTapGesture(count: 2) {
                    Haptics.impact(.medium)
                    withAnimation(.spring(response: 0.3, dampingFraction: 0.8)) { fraction = 0.5; knobYFraction = 0.5 }
                }
                .position(x: maxW / 2, y: maxH / 2)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("画面对比滑块")
                .accessibilityValue("\(Int((fraction * 100).rounded()))%")
                .accessibilityAdjustableAction { direction in
                    switch direction {
                    case .increment: fraction = min(1, fraction + 0.1)
                    case .decrement: fraction = max(0, fraction - 0.1)
                    @unknown default: break
                    }
                }
        }
    }
}

// MARK: - 4. Tactile Ruler Slider & Hold-To-Confirm Capsule
struct TactileRulerSliderView: View {
    @Binding var value: Double
    let range: ClosedRange<Double>; let step: Double
    var majorEvery = 5; var spacing: CGFloat = 10; var title = ""; var accentColor: Color
    var formatValue: (Double) -> String = { String(format: "%.0f", $0) }
    @State private var dragStartValue: Double?

    private func snapped(_ raw: Double) -> Double {
        let clamped = min(range.upperBound, max(range.lowerBound, raw))
        return min(range.upperBound, max(range.lowerBound, range.lowerBound + ((clamped - range.lowerBound) / step).rounded() * step))
    }

    var body: some View {
        let totalSteps = max(1, Int(((range.upperBound - range.lowerBound) / step).rounded()))
        let currentIndex = (value - range.lowerBound) / step
        HStack(spacing: 10) {
            if !title.isEmpty { Text(title).font(.system(size: 11.5, weight: .semibold)).foregroundStyle(.secondary) }
            GeometryReader { geo in
                ZStack {
                    HStack(spacing: spacing - 1.5) {
                        ForEach(0...totalSteps, id: \.self) { idx in
                            let major = idx % majorEvery == 0
                            RoundedRectangle(cornerRadius: 1).fill(major ? Color.primary.opacity(0.62) : Color.secondary.opacity(0.32))
                                .frame(width: 1.5, height: major ? 14 : 8)
                        }
                    }
                    .offset(x: geo.size.width / 2 - CGFloat(currentIndex) * spacing - 0.75).frame(width: geo.size.width, alignment: .leading)
                    RoundedRectangle(cornerRadius: 1.5).fill(accentColor).frame(width: 2.5, height: 22).shadow(color: accentColor.opacity(0.5), radius: 4)
                }
                .mask(LinearGradient(stops: [.init(color: .clear, location: 0), .init(color: .black, location: 0.16), .init(color: .black, location: 0.84), .init(color: .clear, location: 1)], startPoint: .leading, endPoint: .trailing))
                .contentShape(Rectangle())
                .gesture(
                    DragGesture(minimumDistance: 0)
                        .onChanged { g in
                            if dragStartValue == nil { dragStartValue = value }
                            guard let start = dragStartValue else { return }
                            let next = snapped(start - Double(g.translation.width / spacing) * step)
                            if abs(next - value) > step * 0.25 { value = next; Haptics.selection() }
                        }
                        .onEnded { _ in dragStartValue = nil }
                )
            }
            .frame(width: 146, height: 26)
            Text(formatValue(value)).font(.system(size: 12.5, weight: .bold, design: .monospaced))
                .foregroundStyle(accentColor).frame(minWidth: 44, alignment: .trailing).wallPullNumericContentTransition()
        }
        .padding(.horizontal, 12).padding(.vertical, 6).wallPullFloatingSurface(in: Capsule())
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(title.isEmpty ? "数值调节" : title)
        .accessibilityValue(formatValue(value))
        .accessibilityAdjustableAction { direction in
            switch direction {
            case .increment: value = snapped(value + step)
            case .decrement: value = snapped(value - step)
            @unknown default: break
            }
        }
    }
}

struct HoldToConfirmCapsule: View {
    let title: String; var icon = "trash.fill"; var duration: Double = 0.85; var tint: Color = .red; var isDisabled = false
    let onConfirm: () -> Void
    @State private var isPressing = false
    @State private var fillProgress: CGFloat = 0
    @State private var holdTask: Task<Void, Never>?

    var body: some View {
        let labelView = HStack(spacing: 5) {
            Image(systemName: icon).font(.system(size: 12, weight: .bold))
            Text(title).font(.system(size: 13, weight: .semibold, design: .rounded)).fixedSize(horizontal: true, vertical: false)
        }.padding(.horizontal, 14).frame(height: 34)

        ZStack {
            labelView.foregroundStyle(isDisabled ? Color.secondary : tint).background((isDisabled ? Color.gray : tint).opacity(0.14), in: Capsule())
            labelView.foregroundStyle(.white).background(tint, in: Capsule())
                .mask(GeometryReader { geo in HStack(spacing: 0) { Rectangle().frame(width: geo.size.width * min(1, max(0, fillProgress))); Spacer(minLength: 0) } })
        }
        .overlay(Capsule().strokeBorder((isDisabled ? Color.gray : tint).opacity(0.45), lineWidth: 1))
        .scaleEffect(isPressing ? 0.96 : 1).animation(.spring(response: 0.22, dampingFraction: 0.78), value: isPressing)
        .contentShape(Capsule())
        .gesture(
            DragGesture(minimumDistance: 0)
                .onChanged { g in
                    guard !isDisabled else { return }
                    if abs(g.translation.width) > 36 || abs(g.translation.height) > 36 { cancelHold(); return }
                    if !isPressing { startHold() }
                }
                .onEnded { _ in cancelHold() }
        )
        .opacity(isDisabled ? 0.5 : 1).onDisappear { cancelHold() }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(title)
        .accessibilityHint("长按确认，或轻点两下执行")
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { if !isDisabled { Haptics.impact(.rigid); onConfirm() } }
    }

    private func startHold() {
        holdTask?.cancel(); isPressing = true; Haptics.impact(.light)
        let holdDur = max(0.2, duration)
        withAnimation(.linear(duration: holdDur)) { fillProgress = 1 }
        holdTask = Task { @MainActor in
            try? await Task.sleep(nanoseconds: UInt64((holdDur * 1_000_000_000).rounded()))
            guard !Task.isCancelled else { return }
            Haptics.impact(.rigid); isPressing = false; fillProgress = 0; onConfirm()
        }
    }

    private func cancelHold() {
        guard isPressing || fillProgress > 0 else { return }
        holdTask?.cancel(); holdTask = nil; isPressing = false
        withAnimation(.spring(response: 0.28, dampingFraction: 0.82)) { fillProgress = 0 }
    }
}

// MARK: - 5. CoreAnimation Audio Level Meter + Unified Floating Activity Capsule
struct AnimatedLevelMeterView: UIViewRepresentable {
    let isPlaying: Bool; let accentColor: Color; var barCount = 5

    final class MeterView: UIView {
        private var barLayers: [CALayer] = []; private var currentCount = 0; private var playing = false
        override var intrinsicContentSize: CGSize { CGSize(width: CGFloat(max(1, currentCount)) * 2.5 + CGFloat(max(0, max(1, currentCount) - 1)) * 2, height: 14) }

        func configure(barCount: Int, color: UIColor, isPlaying: Bool) {
            let safe = max(1, barCount), rebuild = safe != currentCount
            if rebuild {
                barLayers.forEach { $0.removeFromSuperlayer() }
                barLayers = (0..<safe).map { _ in let l = CALayer(); l.cornerRadius = 1.25; l.backgroundColor = color.cgColor; layer.addSublayer(l); return l }
                currentCount = safe; invalidateIntrinsicContentSize(); setNeedsLayout()
            } else {
                CATransaction.begin(); CATransaction.setDisableActions(true)
                barLayers.forEach { $0.backgroundColor = color.cgColor }
                CATransaction.commit()
            }
            if playing != isPlaying || rebuild { playing = isPlaying; applyAnimationState() }
        }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            if window != nil { applyAnimationState() } else { barLayers.forEach { $0.removeAnimation(forKey: "wp_meter_pulse") } }
        }

        override func layoutSubviews() {
            super.layoutSubviews()
            guard !barLayers.isEmpty else { return }
            let barW: CGFloat = 2.5, gap: CGFloat = 2
            let startX = (bounds.width - (CGFloat(barLayers.count) * barW + CGFloat(max(0, barLayers.count - 1)) * gap)) * 0.5
            let barH = min(14, max(4, bounds.height)), midY = bounds.height * 0.5
            CATransaction.begin(); CATransaction.setDisableActions(true)
            for (idx, bar) in barLayers.enumerated() {
                bar.bounds = CGRect(x: 0, y: 0, width: barW, height: barH)
                bar.position = CGPoint(x: startX + CGFloat(idx) * (barW + gap) + barW * 0.5, y: midY)
            }
            CATransaction.commit()
        }

        private func applyAnimationState() {
            let animate = playing && window != nil && !UIAccessibility.isReduceMotionEnabled
            for (idx, bar) in barLayers.enumerated() {
                if animate {
                    guard bar.animation(forKey: "wp_meter_pulse") == nil else { continue }
                    let a = CABasicAnimation(keyPath: "transform.scale.y")
                    a.fromValue = 0.28; a.toValue = 0.96; a.duration = 0.42 + Double(idx % 3) * 0.13
                    a.beginTime = CACurrentMediaTime() - Double(idx) * 0.14; a.autoreverses = true; a.repeatCount = .infinity
                    a.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut); a.isRemovedOnCompletion = false
                    bar.add(a, forKey: "wp_meter_pulse")
                } else {
                    bar.removeAnimation(forKey: "wp_meter_pulse"); bar.transform = CATransform3DMakeScale(1, 0.26, 1)
                }
            }
        }
    }

    func makeUIView(context: Context) -> MeterView {
        let v = MeterView(); v.backgroundColor = .clear; v.isUserInteractionEnabled = false
        v.configure(barCount: barCount, color: UIColor(accentColor), isPlaying: isPlaying); return v
    }
    func updateUIView(_ uiView: MeterView, context: Context) { uiView.configure(barCount: barCount, color: UIColor(accentColor), isPlaying: isPlaying) }
}

struct UnifiedFloatingActivityCapsule: View {
    let localSend: LocalSendService
    @ObservedObject var transferState: LocalSendTransferState
    @ObservedObject var musicPlayer: MusicPlayerManager
    let accentColor: Color
    var hideMusicWhenObscured = false
    @State private var expanded = false
    @State private var preferMusicFocus = false

    init(localSend: LocalSendService, musicPlayer: MusicPlayerManager?, accentColor: Color, hideMusicWhenObscured: Bool = false) {
        self.localSend = localSend; _transferState = ObservedObject(wrappedValue: localSend.transferState)
        self.musicPlayer = musicPlayer ?? .idlePlaceholder; self.accentColor = accentColor; self.hideMusicWhenObscured = hideMusicWhenObscured
    }

    private var hasTransfer: Bool { transferState.transferProgress != nil }
    private var hasMusic: Bool { musicPlayer.activeTrack != nil && (!hideMusicWhenObscured || hasTransfer) }
    private var showTransferPrimary: Bool { (hasTransfer && hasMusic) ? !preferMusicFocus : hasTransfer }

    var body: some View {
        if hasTransfer || hasMusic {
            HStack(alignment: .bottom, spacing: 10) {
                if showTransferPrimary, let progress = transferState.transferProgress { transferPill(progress: progress) }
                else if let track = musicPlayer.activeTrack { musicPill(mp: musicPlayer, track: track) }

                if hasTransfer && hasMusic {
                    Button {
                        withAnimation(.spring(response: 0.34, dampingFraction: 0.84)) { preferMusicFocus.toggle(); expanded = false }
                        Haptics.impact(.light)
                    } label: {
                        ZStack {
                            if showTransferPrimary { AnimatedLevelMeterView(isPlaying: musicPlayer.isPlaying, accentColor: accentColor, barCount: 4) }
                            else if let progress = transferState.transferProgress {
                                Circle().stroke(accentColor.opacity(0.22), lineWidth: 2.5).frame(width: 22, height: 22)
                                Circle().trim(from: 0, to: CGFloat(min(1, max(0.05, progress.fraction))))
                                    .stroke(accentColor, style: StrokeStyle(lineWidth: 2.5, lineCap: .round))
                                    .rotationEffect(.degrees(-90)).frame(width: 22, height: 22)
                            }
                        }
                        .frame(width: 44, height: 44).wallPullFloatingSurface(in: Circle()).shadow(color: .black.opacity(0.16), radius: 12, y: 5)
                    }
                    .buttonStyle(StickerPressButtonStyle())
                    .accessibilityLabel(showTransferPrimary ? "切换到配乐控制" : "切换到传输进度")
                }
            }
            .animation(.spring(response: 0.34, dampingFraction: 0.84), value: showTransferPrimary)
            .animation(.spring(response: 0.34, dampingFraction: 0.84), value: expanded)
        }
    }

    private func transferPill(progress: TransferProgressState) -> some View {
        let subtitle: String? = {
            if let hint = progress.stageHint?.nilIfBlank { return progress.totalFiles > 0 ? "\(progress.currentFileIndex)/\(progress.totalFiles) · \(hint)" : hint }
            guard progress.totalFiles > 0 else { return nil }
            if progress.totalBytes > 0 {
                let spd = progress.bytesPerSecond >= 102_400 ? String(format: " · %.1f MB/s", progress.bytesPerSecond / 1_048_576) : ""
                return "\(progress.currentFileIndex)/\(progress.totalFiles) · \(formatFileSize(progress.bytesTransferred))/\(formatFileSize(progress.totalBytes))\(spd)"
            }
            return "\(progress.currentFileIndex)/\(progress.totalFiles) · \(Int((progress.fraction * 100).rounded()))%"
        }()

        return HStack(spacing: 12) {
            ZStack {
                Circle().stroke(accentColor.opacity(0.2), lineWidth: 3)
                Circle().trim(from: 0, to: CGFloat(min(1, max(0.04, progress.fraction))))
                    .stroke(accentColor, style: StrokeStyle(lineWidth: 3, lineCap: .round)).rotationEffect(.degrees(-90))
                Image(systemName: "arrow.down").font(.system(size: 10, weight: .bold)).foregroundStyle(accentColor)
            }.frame(width: 30, height: 30)
            VStack(alignment: .leading, spacing: 2) {
                Text(progress.title).font(.system(size: 12.5, weight: .semibold, design: .rounded)).lineLimit(1)
                if let subtitle {
                    Text(subtitle).font(.system(size: 11, weight: .medium, design: .monospaced)).foregroundStyle(.secondary).lineLimit(1).wallPullNumericContentTransition()
                }
            }
            if transferState.canCancelTransfer {
                WallPullPillButton(title: "停止", fontSize: 12, foreground: .red, fill: Color.red.opacity(0.13), hPad: 11, vPad: 6) {
                    localSend.cancelActiveTransfer()
                }
            }
        }
        .padding(.horizontal, 14).padding(.vertical, 9).wallPullFloatingSurface(in: Capsule()).shadow(color: .black.opacity(0.18), radius: 14, y: 6)
    }

    private func musicPill(mp: MusicPlayerManager, track: VaultAudioTrack) -> some View {
        VStack(spacing: expanded ? 10 : 0) {
            HStack(spacing: 11) {
                AnimatedLevelMeterView(isPlaying: mp.isPlaying, accentColor: .white, barCount: 4)
                    .frame(width: 32, height: 32).background(accentColor, in: Circle())
                VStack(alignment: .leading, spacing: 2) {
                    Text(track.title).font(.system(size: 13, weight: .semibold, design: .rounded)).lineLimit(1)
                    HStack(spacing: 6) {
                        if let itemTitle = mp.activeItem?.title { Text(itemTitle).lineLimit(1) }
                        Text("·"); MusicClockText(clock: mp.clock)
                    }.font(.system(size: 11)).foregroundStyle(.secondary)
                }.frame(maxWidth: 205, alignment: .leading)
                HStack(spacing: 4) {
                    Button { mp.toggleLoopMode() } label: { Image(systemName: mp.isLoopingSingle ? "repeat.1" : "repeat").font(.system(size: 12, weight: .bold)).foregroundStyle(mp.isLoopingSingle ? accentColor : Color.secondary).frame(width: 28, height: 28).wallPullMinimumHitArea(28, horizontal: false) }.accessibilityLabel(mp.isLoopingSingle ? "单曲循环" : "列表循环")
                    Button { mp.prevTrack() } label: { Image(systemName: "backward.fill").font(.system(size: 12, weight: .bold)).frame(width: 28, height: 28).wallPullMinimumHitArea(28, horizontal: false) }.accessibilityLabel("上一首")
                    Button { mp.togglePlayPause() } label: { Image(systemName: mp.isPlaying ? "pause.fill" : "play.fill").font(.system(size: 14, weight: .bold)).foregroundStyle(.white).frame(width: 32, height: 32).background(accentColor, in: Circle()).wallPullMinimumHitArea(32, horizontal: false) }.accessibilityLabel(mp.isPlaying ? "暂停" : "播放")
                    Button { mp.nextTrack() } label: { Image(systemName: "forward.fill").font(.system(size: 12, weight: .bold)).frame(width: 28, height: 28).wallPullMinimumHitArea(28, horizontal: false) }.accessibilityLabel("下一首")
                    Button { expanded = false; mp.stop() } label: { Image(systemName: "xmark").font(.system(size: 11, weight: .bold)).foregroundStyle(.secondary).frame(width: 28, height: 28).wallPullMinimumHitArea(28, horizontal: false) }.accessibilityLabel("关闭配乐浮窗")
                }.buttonStyle(.plain)
            }
            .contentShape(Rectangle()).onTapGesture { withAnimation(.spring(response: 0.3, dampingFraction: 0.84)) { expanded.toggle() } }
            if expanded {
                CapsuleMusicScrubber(clock: mp.clock, accentColor: accentColor) { mp.seek(to: $0) }.transition(.opacity.combined(with: .move(edge: .bottom)))
            }
        }
        .padding(.horizontal, 13).padding(.vertical, expanded ? 11 : 8)
        .wallPullFloatingSurface(in: RoundedRectangle(cornerRadius: expanded ? 22 : 28, style: .continuous))
        .shadow(color: .black.opacity(0.16), radius: 14, y: 6)
    }
}

private struct CapsuleMusicScrubber: View {
    @ObservedObject var clock: MusicPlaybackClock; let accentColor: Color; let onSeek: (Double) -> Void
    var body: some View {
        let dur = max(1, clock.duration)
        GeometryReader { geo in
            ProgressView(value: min(1, max(0, clock.currentTime / dur))).progressViewStyle(.linear).tint(accentColor)
                .frame(maxWidth: .infinity, maxHeight: .infinity).contentShape(Rectangle())
                .gesture(DragGesture(minimumDistance: 0).onEnded { onSeek(Double(max(0, min(1, $0.location.x / max(1, geo.size.width)))) * dur) })
        }
        .frame(minWidth: 160, idealWidth: 280, maxWidth: 340, minHeight: 28, maxHeight: 28)
    }
}
