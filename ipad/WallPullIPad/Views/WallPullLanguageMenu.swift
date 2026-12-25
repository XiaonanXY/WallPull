import SwiftUI

/// Pure language switcher popover faithfully ported from Windows `LanguageMenu.jsx`:
/// - Unmounted when closed (0% CPU, 0 running animations).
/// - Uses the exact `banana 3` panoramic skylines (`SkylineZh`, `SkylineEn`, `SkylineJa`).
/// - Renders exact vector replicas of Fuxing bullet train, Shinkansen, staggered NYC yellow taxis
///   (roof sign, split windows, checkered beltline, hubcap wheels, headlights), swaying lanterns,
///   flapping soaring birds, and rotating drifting petals.
struct WallPullLanguagePopover: View {
    @ObservedObject var i18n: WallPullI18n
    let accentColor: Color
    var onDismiss: () -> Void

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Namespace private var langPillNS

    var body: some View {
        let isDark = colorScheme == .dark
        VStack(spacing: 0) {
            ZStack(alignment: .bottom) {
                LinearGradient(
                    colors: skyGradient(for: i18n.language, isDark: isDark),
                    startPoint: .top,
                    endPoint: .bottom
                )

                Image(i18n.language.skylineAssetName)
                    .resizable()
                    .scaledToFit()
                    .frame(maxWidth: 276, maxHeight: 136, alignment: .bottom)
                    .brightness(isDark ? -0.06 : 0)
                    .contrast(isDark ? 1.06 : 1.0)
                    .id(i18n.language.skylineAssetName)
                    .transition(.opacity.combined(with: .scale(scale: 1.02)))

                // Exact ground track / road strip aligned flush to the bottom edge
                LanguageGroundStrip(language: i18n.language)

                if !reduceMotion {
                    LanguageSceneDecorOverlay(language: i18n.language, isDark: isDark)
                }
            }
            .frame(width: 276, height: 138)
            .clipped()
            .overlay(alignment: .bottom) {
                Rectangle()
                    .fill(Color.primary.opacity(0.08))
                    .frame(height: 1)
            }

            VStack(spacing: 10) {
                HStack(spacing: 6) {
                    Image(systemName: "globe")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(accentColor)
                    Text(i18n.t.languageTitle)
                        .font(.system(size: 13.5, weight: .semibold, design: .rounded))
                    Spacer()
                }

                HStack(spacing: 3) {
                    ForEach(AppLanguage.allCases) { lang in
                        let selected = i18n.language == lang
                        Button {
                            guard i18n.language != lang else { return }
                            Haptics.impact(.light)
                            withAnimation(.spring(response: 0.34, dampingFraction: 0.84)) {
                                i18n.language = lang
                            }
                        } label: {
                            Text(lang.displayName)
                                .font(.system(size: 12.5, weight: .semibold, design: .rounded))
                                .foregroundStyle(selected ? .white : .primary)
                                .frame(maxWidth: .infinity)
                                .frame(height: 32)
                                .background {
                                    if selected {
                                        Capsule()
                                            .fill(accentColor)
                                            .matchedGeometryEffect(id: "wp_lang_sel", in: langPillNS)
                                    }
                                }
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(3)
                .background(WallPullPalette.track(colorScheme), in: Capsule())
                .overlay(Capsule().strokeBorder(WallPullPalette.hairline(colorScheme), lineWidth: 1))
            }
            .padding(14)
        }
        .frame(width: 276)
        .background(WallPullPalette.canvas(colorScheme))
    }

    private func skyGradient(for lang: AppLanguage, isDark: Bool) -> [Color] {
        switch (lang, isDark) {
        case (.zh, false): return [Color(hex: "#F6ECE6"), Color(hex: "#FFFFFF")]
        case (.zh, true):  return [Color(hex: "#21181C"), Color(hex: "#16161D")]
        case (.en, false): return [Color(hex: "#EAF1FB"), Color(hex: "#FFFFFF")]
        case (.en, true):  return [Color(hex: "#151D2B"), Color(hex: "#16161D")]
        case (.ja, false): return [Color(hex: "#FCEFF3"), Color(hex: "#FFFFFF")]
        case (.ja, true):  return [Color(hex: "#221822"), Color(hex: "#16161D")]
        }
    }
}

// MARK: - Ground Rail / Dashed Road Strip

private struct LanguageGroundStrip: View {
    let language: AppLanguage

    var body: some View {
        if language == .en {
            ZStack {
                LinearGradient(
                    stops: [
                        .init(color: Color(hex: "#6D6D6F"), location: 0.0),
                        .init(color: Color(hex: "#6D6D6F"), location: 0.33),
                        .init(color: Color(hex: "#474749"), location: 0.34),
                        .init(color: Color(hex: "#474749"), location: 1.0),
                    ],
                    startPoint: .top,
                    endPoint: .bottom
                )
                GeometryReader { geo in
                    Path { p in
                        p.move(to: CGPoint(x: 0, y: 2.5))
                        p.addLine(to: CGPoint(x: geo.size.width, y: 2.5))
                    }
                    .stroke(Color.white.opacity(0.45), style: StrokeStyle(lineWidth: 1, dash: [6, 8]))
                }
            }
            .frame(height: 4.5)
        } else {
            LinearGradient(
                stops: [
                    .init(color: Color(hex: "#B7BCC2"), location: 0.0),
                    .init(color: Color(hex: "#B7BCC2"), location: 0.37),
                    .init(color: Color(hex: "#7F868E"), location: 0.38),
                    .init(color: Color(hex: "#7F868E"), location: 0.75),
                    .init(color: Color(hex: "#CBD0D5"), location: 0.76),
                    .init(color: Color(hex: "#CBD0D5"), location: 1.0),
                ],
                startPoint: .top,
                endPoint: .bottom
            )
            .frame(height: 4.0)
        }
    }
}

// MARK: - Exact Vector Props matching LanguageMenu.jsx

private struct LanguageSceneDecorOverlay: View {
    let language: AppLanguage
    let isDark: Bool

    private static let zhPetals: [Color] = [Color(hex: "#F9C9CE"), Color(hex: "#F2A6AE"), Color(hex: "#FCE0DE")]
    private static let jaPetals: [Color] = [Color(hex: "#F9C6D0"), Color(hex: "#F4A5B5"), Color(hex: "#FCDCE3"), Color(hex: "#F5B2C0")]
    private static let enBirds: [(top: CGFloat, sc: CGFloat, dur: Double, delay: Double, y0: CGFloat)] = [
        (12, 0.72, 9.5, 1.5, 4),
        (22, 0.56, 11.2, 5.2, 10),
        (17, 0.64, 10.4, 7.6, 0),
        (30, 0.50, 12.5, 2.8, 6),
    ]

    var body: some View {
        TimelineView(.animation) { timeline in
            let t = timeline.date.timeIntervalSinceReferenceDate
            Canvas { ctx, size in
                let w = size.width
                let h = size.height
                switch language {
                case .en:
                    // Two staggered NYC yellow cabs driving left -> right (7.2s & 9.6s)
                    let xA = driveX(t: t, duration: 7.2, delay: 0.0, width: w)
                    drawTaxi(&ctx, origin: CGPoint(x: xA, y: h - 18.5), size: CGSize(width: 40, height: 16))
                    let xB = driveX(t: t, duration: 9.6, delay: 4.2, width: w)
                    drawTaxi(&ctx, origin: CGPoint(x: xB, y: h - 18.5), size: CGSize(width: 40, height: 16))

                    // Four flapping birds soaring right -> left
                    for (i, b) in Self.enBirds.enumerated() {
                        let p = CGFloat(((t + b.delay).truncatingRemainder(dividingBy: b.dur)) / b.dur)
                        let bx = 260 + (-36 - 260) * p
                        let by = b.top + b.y0 - 20 * p
                        let alpha = birdOpacity(p)
                        let wingScaleY = CGFloat(0.675 + 0.325 * cos((t / 0.55) * .pi + Double(i) * 0.4))
                        drawBird(&ctx, center: CGPoint(x: bx, y: by), scale: b.sc, wingScaleY: wingScaleY, alpha: alpha)
                    }

                case .ja:
                    // Shinkansen bullet train driving left -> right (5.4s, 110x16pt)
                    let sx = driveX(t: t, duration: 5.4, delay: 0.0, width: w)
                    drawTrain(&ctx, origin: CGPoint(x: sx, y: h - 18.5), size: CGSize(width: 110, height: 16), isShinkansen: true)

                    // 11 rotating sakura petals
                    for i in 0..<11 {
                        let dur = 6.0 + Double(i % 4) * 1.3
                        let delay = Double(i) * 0.92
                        let sway = CGFloat(10 + (i % 3) * 7)
                        let p = CGFloat(((t + delay).truncatingRemainder(dividingBy: dur)) / dur)
                        let sz = CGFloat(4.6 + Double(i % 3) * 1.2)
                        let baseX = w * CGFloat(8 + Double(i) * 8.4) / 100.0
                        drawPetal(&ctx, baseX: baseX, p: p, sway: sway, size: CGSize(width: sz, height: sz * 0.72), color: Self.jaPetals[i % Self.jaPetals.count])
                    }

                case .zh:
                    // Fuxing bullet train driving left -> right (5.8s, 114x16pt)
                    let fx = driveX(t: t, duration: 5.8, delay: 0.0, width: w)
                    drawTrain(&ctx, origin: CGPoint(x: fx, y: h - 18.5), size: CGSize(width: 114, height: 16), isShinkansen: false)

                    // 8 rotating plum blossom petals
                    for i in 0..<8 {
                        let dur = 6.6 + Double(i % 4) * 1.25
                        let delay = Double(i) * 1.08
                        let sway = CGFloat(9 + (i % 3) * 6)
                        let p = CGFloat(((t + delay).truncatingRemainder(dividingBy: dur)) / dur)
                        let sz = CGFloat(4.2 + Double(i % 3) * 1.15)
                        let baseX = w * CGFloat(12 + Double(i) * 10.6) / 100.0
                        drawPetal(&ctx, baseX: baseX, p: p, sway: sway, size: CGSize(width: sz, height: sz * 0.70), color: Self.zhPetals[i % Self.zhPetals.count])
                    }

                    // 2 swaying rising red lanterns
                    drawLantern(&ctx, t: t, rightInset: 20, baseTop: 34, width: 10, dur: 8.4, delay: 1.2, canvasW: w)
                    drawLantern(&ctx, t: t, rightInset: 196, baseTop: 44, width: 8.5, dur: 10.0, delay: 4.8, canvasW: w)
                }
            }
        }
        .allowsHitTesting(false)
    }

    private func driveX(t: TimeInterval, duration: Double, delay: Double, width: CGFloat) -> CGFloat {
        let p = CGFloat(((t + delay).truncatingRemainder(dividingBy: duration)) / duration)
        return -124 + (width + 140) * p
    }

    private func birdOpacity(_ p: CGFloat) -> Double {
        if p < 0.10 { return Double(p / 0.10) * 0.85 }
        if p > 0.90 { return Double((1 - p) / 0.10) * 0.85 }
        return 0.85
    }

    private func drawTaxi(_ ctx: inout GraphicsContext, origin: CGPoint, size: CGSize) {
        let sx = size.width / 68.0
        let sy = size.height / 28.0
        var c = ctx
        c.translateBy(x: origin.x, y: origin.y)
        c.scaleBy(x: sx, y: sy)

        // Roof sign
        let sign = Path(roundedRect: CGRect(x: 26, y: 1, width: 12, height: 5), cornerRadius: 1.5)
        c.fill(sign, with: .color(Color(hex: "#F9C632")))
        c.stroke(sign, with: .color(Color(hex: "#1E1E1E")), lineWidth: 1.2)

        // Exact yellow cab body silhouette
        var body = Path()
        body.move(to: CGPoint(x: 5, y: 19))
        body.addLine(to: CGPoint(x: 5, y: 13.8))
        body.addCurve(to: CGPoint(x: 6.9, y: 11.6), control1: CGPoint(x: 5, y: 12.7), control2: CGPoint(x: 5.8, y: 11.8))
        body.addLine(to: CGPoint(x: 16.1, y: 10.4))
        body.addLine(to: CGPoint(x: 22.9, y: 4.7))
        body.addCurve(to: CGPoint(x: 26, y: 3.8), control1: CGPoint(x: 23.8, y: 4.0), control2: CGPoint(x: 24.9, y: 3.8))
        body.addLine(to: CGPoint(x: 42.4, y: 3.8))
        body.addCurve(to: CGPoint(x: 45.7, y: 5.4), control1: CGPoint(x: 43.7, y: 3.8), control2: CGPoint(x: 44.9, y: 4.4))
        body.addLine(to: CGPoint(x: 51.3, y: 10.6))
        body.addLine(to: CGPoint(x: 60.7, y: 11.9))
        body.addCurve(to: CGPoint(x: 63.5, y: 15.1), control1: CGPoint(x: 62.3, y: 12.1), control2: CGPoint(x: 63.5, y: 13.5))
        body.addLine(to: CGPoint(x: 63.5, y: 19))
        body.addCurve(to: CGPoint(x: 61, y: 21.5), control1: CGPoint(x: 63.5, y: 20.4), control2: CGPoint(x: 62.4, y: 21.5))
        body.addLine(to: CGPoint(x: 7.5, y: 21.5))
        body.addCurve(to: CGPoint(x: 5, y: 19), control1: CGPoint(x: 6.1, y: 21.5), control2: CGPoint(x: 5, y: 20.4))
        body.closeSubpath()
        c.fill(body, with: .color(Color(hex: "#F9C22B")))
        c.stroke(body, with: .color(Color(hex: "#222222")), lineWidth: 1.4)

        // Split slate-blue windows
        var winL = Path()
        winL.move(to: CGPoint(x: 23.5, y: 6.8))
        winL.addLine(to: CGPoint(x: 32, y: 6.8))
        winL.addLine(to: CGPoint(x: 32, y: 11.4))
        winL.addLine(to: CGPoint(x: 18.2, y: 11.4))
        winL.closeSubpath()
        c.fill(winL, with: .color(Color(hex: "#7D98A8")))
        c.stroke(winL, with: .color(Color(hex: "#222222")), lineWidth: 1.1)

        var winR = Path()
        winR.move(to: CGPoint(x: 34.7, y: 6.8))
        winR.addLine(to: CGPoint(x: 42.5, y: 6.8))
        winR.addLine(to: CGPoint(x: 46.9, y: 11.4))
        winR.addLine(to: CGPoint(x: 34.7, y: 11.4))
        winR.closeSubpath()
        c.fill(winR, with: .color(Color(hex: "#7D98A8")))
        c.stroke(winR, with: .color(Color(hex: "#222222")), lineWidth: 1.1)

        // Beltline shadow & 4 classic checker squares
        c.fill(Path(CGRect(x: 5, y: 15.1, width: 58.5, height: 2.0)), with: .color(Color(hex: "#272727").opacity(0.22)))
        for cx in [17.0, 21.5, 26.0, 30.5] {
            c.fill(Path(CGRect(x: cx, y: 15.1, width: 2.4, height: 1.8)), with: .color(Color(hex: "#1E1E1E")))
        }

        // Headlight
        c.fill(Path(ellipseIn: CGRect(x: 60.6, y: 13.1, width: 2.8, height: 2.8)), with: .color(Color(hex: "#FFF7D1")))

        // Wheels & silver hubcaps
        for wx in [16.8, 51.2] {
            let tire = Path(ellipseIn: CGRect(x: wx - 4.6, y: 21.6 - 4.6, width: 9.2, height: 9.2))
            c.fill(tire, with: .color(Color(hex: "#2A2B2E")))
            c.stroke(tire, with: .color(Color(hex: "#161616")), lineWidth: 1.1)
            c.fill(Path(ellipseIn: CGRect(x: wx - 2.1, y: 21.6 - 2.1, width: 4.2, height: 4.2)), with: .color(Color(hex: "#D7D9DC")))
        }
    }

    private func drawTrain(_ ctx: inout GraphicsContext, origin: CGPoint, size: CGSize, isShinkansen: Bool) {
        let vbW: CGFloat = isShinkansen ? 220 : 228
        let sx = size.width / vbW
        let sy = size.height / 32.0
        var c = ctx
        c.translateBy(x: origin.x, y: origin.y)
        c.scaleBy(x: sx, y: sy)

        let bodyEnd: CGFloat = isShinkansen ? 170 : 178
        var body = Path()
        body.move(to: CGPoint(x: 2, y: 28))
        body.addLine(to: CGPoint(x: 2, y: 10))
        body.addLine(to: CGPoint(x: bodyEnd, y: 10))
        if isShinkansen {
            body.addCurve(to: CGPoint(x: 214, y: 22.5), control1: CGPoint(x: 186, y: 10), control2: CGPoint(x: 201, y: 15))
            body.addCurve(to: CGPoint(x: 217, y: 28), control1: CGPoint(x: 216.4, y: 23.9), control2: CGPoint(x: 217.4, y: 26))
        } else {
            body.addCurve(to: CGPoint(x: 222, y: 22.2), control1: CGPoint(x: 194.5, y: 10), control2: CGPoint(x: 210, y: 15))
            body.addCurve(to: CGPoint(x: 225.2, y: 28), control1: CGPoint(x: 224.4, y: 23.7), control2: CGPoint(x: 225.6, y: 26))
        }
        body.closeSubpath()

        c.fill(body, with: .color(Color(hex: isShinkansen ? "#F8FAFC" : "#FAF8F5")))
        c.stroke(body, with: .color(Color(hex: isShinkansen ? "#2D3748" : "#2D3138")), lineWidth: 1.3)

        // Signature livery stripes
        var stripe1 = Path()
        let s1y: CGFloat = isShinkansen ? 21.0 : 20.6
        stripe1.move(to: CGPoint(x: 2, y: s1y))
        stripe1.addLine(to: CGPoint(x: isShinkansen ? 214.5 : 220.5, y: s1y))
        c.stroke(stripe1, with: .color(Color(hex: isShinkansen ? "#1D4ED8" : "#B91C1C")), lineWidth: isShinkansen ? 2.4 : 2.5)

        var stripe2 = Path()
        let s2y: CGFloat = isShinkansen ? 24.4 : 24.3
        stripe2.move(to: CGPoint(x: 2, y: s2y))
        stripe2.addLine(to: CGPoint(x: isShinkansen ? 216 : 222, y: s2y))
        c.stroke(stripe2, with: .color(Color(hex: isShinkansen ? "#2563EB" : "#C89B3C")), lineWidth: isShinkansen ? 1.1 : 1.3)

        // Slanted driver cockpit window
        var cab = Path()
        if isShinkansen {
            cab.move(to: CGPoint(x: 168, y: 12.8))
            cab.addCurve(to: CGPoint(x: 189.5, y: 19.2), control1: CGPoint(x: 176.5, y: 13.2), control2: CGPoint(x: 184, y: 15.6))
            cab.addLine(to: CGPoint(x: 176, y: 20.3))
        } else {
            cab.move(to: CGPoint(x: 174, y: 12.6))
            cab.addCurve(to: CGPoint(x: 196, y: 19.1), control1: CGPoint(x: 183, y: 13.1), control2: CGPoint(x: 191, y: 15.6))
            cab.addLine(to: CGPoint(x: 182.5, y: 20.2))
        }
        cab.closeSubpath()
        c.fill(cab, with: .color(Color(hex: isShinkansen ? "#1F2937" : "#1E2430")))

        // 10 passenger windows + car coupler seam
        let winXs: [CGFloat] = isShinkansen
            ? [14, 28, 42, 56, 75, 89, 103, 117, 131, 145]
            : [14, 29, 44, 59, 80, 95, 110, 125, 140, 155]
        let winW: CGFloat = isShinkansen ? 9 : 10
        let winH: CGFloat = isShinkansen ? 4.4 : 4.3
        let winColor = Color(hex: isShinkansen ? "#334155" : "#2A313D")
        for wx in winXs {
            c.fill(Path(roundedRect: CGRect(x: wx, y: 14, width: winW, height: winH), cornerRadius: 1), with: .color(winColor))
        }
        c.fill(
            Path(CGRect(x: isShinkansen ? 69.5 : 74, y: 10.2, width: 1.2, height: 17.8)),
            with: .color(Color(hex: isShinkansen ? "#CBD5E1" : "#D1C7B7"))
        )

        // Glowing warm nose headlight
        let hx: CGFloat = isShinkansen ? 209 : 216
        c.fill(Path(ellipseIn: CGRect(x: hx - 1.4, y: 22.8 - 1.4, width: 2.8, height: 2.8)), with: .color(Color(hex: "#FEF3C7")))
    }

    private func drawBird(_ ctx: inout GraphicsContext, center: CGPoint, scale: CGFloat, wingScaleY: CGFloat, alpha: Double) {
        var c = ctx
        c.translateBy(x: center.x, y: center.y)
        c.scaleBy(x: scale * (15.0 / 18.0), y: scale * (15.0 / 18.0) * wingScaleY)
        c.translateBy(x: -9, y: -5)
        var p = Path()
        p.move(to: CGPoint(x: 1.5, y: 6.5))
        p.addQuadCurve(to: CGPoint(x: 9, y: 5.5), control: CGPoint(x: 5, y: 1.8))
        p.addQuadCurve(to: CGPoint(x: 16.5, y: 6.5), control: CGPoint(x: 13, y: 1.8))
        c.stroke(p, with: .color((isDark ? Color.white : Color(hex: "#5E646C")).opacity(alpha)), style: StrokeStyle(lineWidth: 1.5, lineCap: .round))
    }

    private func drawPetal(_ ctx: inout GraphicsContext, baseX: CGFloat, p: CGFloat, sway: CGFloat, size: CGSize, color: Color) {
        let tx = p < 0.5 ? (sway * p * 2) : (sway + sway * 0.9 * (p - 0.5) * 2)
        let ty: CGFloat = -10 + 144 * p
        let rot = Angle.degrees(Double(p) * 350.0)
        let alpha: Double = p < 0.12 ? Double(p / 0.12) * 0.92 : (p > 0.88 ? Double((1 - p) / 0.12) * 0.86 : 0.90)
        var c = ctx
        c.translateBy(x: baseX + tx, y: ty)
        c.rotate(by: rot)
        c.fill(Path(ellipseIn: CGRect(x: -size.width * 0.5, y: -size.height * 0.5, width: size.width, height: size.height)), with: .color(color.opacity(alpha)))
    }

    private func drawLantern(_ ctx: inout GraphicsContext, t: TimeInterval, rightInset: CGFloat, baseTop: CGFloat, width: CGFloat, dur: Double, delay: Double, canvasW: CGFloat) {
        let p = CGFloat(((t + delay).truncatingRemainder(dividingBy: dur)) / dur)
        let dy: CGFloat = p < 0.5 ? (24 - 38 * p * 2) : (-14 - 40 * (p - 0.5) * 2)
        let dx: CGFloat = p < 0.5 ? (7 * p * 2) : (7 - 11 * (p - 0.5) * 2)
        let rotDeg: Double = p < 0.5 ? (-4 + 8 * Double(p * 2)) : (4 - 7 * Double((p - 0.5) * 2))
        let alpha: Double = p < 0.18 ? Double(p / 0.18) * 0.92 : (p > 0.85 ? Double((1 - p) / 0.15) * 0.80 : 0.88)

        let scale = width / 18.0
        var c = ctx
        c.translateBy(x: canvasW - rightInset - width * 0.5 + dx, y: baseTop + dy)
        c.rotate(by: .degrees(rotDeg))
        c.scaleBy(x: scale, y: scale)
        c.translateBy(x: -9, y: -13)

        var topLine = Path()
        topLine.move(to: CGPoint(x: 9, y: 0)); topLine.addLine(to: CGPoint(x: 9, y: 4))
        c.stroke(topLine, with: .color(Color(hex: "#8C6D3F").opacity(alpha)), lineWidth: 0.9)
        c.fill(Path(roundedRect: CGRect(x: 6, y: 3.5, width: 6, height: 2), cornerRadius: 0.5), with: .color(Color(hex: "#C99738").opacity(alpha)))
        c.fill(Path(ellipseIn: CGRect(x: 9 - 6.2, y: 11.5 - 6.8, width: 12.4, height: 13.6)), with: .color(Color(hex: "#C9453B").opacity(alpha)))
        c.fill(Path(ellipseIn: CGRect(x: 9 - 3.0, y: 11.5 - 6.6, width: 6.0, height: 13.2)), with: .color(Color(hex: "#E05A47").opacity(alpha * 0.7)))
        c.fill(Path(roundedRect: CGRect(x: 6.5, y: 17.8, width: 5, height: 1.8), cornerRadius: 0.5), with: .color(Color(hex: "#C99738").opacity(alpha)))
        var tassel = Path()
        tassel.move(to: CGPoint(x: 9, y: 19.6)); tassel.addLine(to: CGPoint(x: 9, y: 24))
        c.stroke(tassel, with: .color(Color(hex: "#C9453B").opacity(alpha)), style: StrokeStyle(lineWidth: 1.2, lineCap: .round))
    }
}
