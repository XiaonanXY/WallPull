import SwiftUI

/// Pure language switcher popover with custom panoramic landmark banners and animated props,
/// matching the Windows `LanguageMenu` aesthetic. Unmounted when closed (zero idle CPU).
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
                    .frame(maxWidth: .infinity, alignment: .bottom)
                    .brightness(isDark ? -0.06 : 0)
                    .contrast(isDark ? 1.06 : 1.0)
                    .id(i18n.language.skylineAssetName)
                    .transition(.opacity.combined(with: .scale(scale: 1.03)))

                if !reduceMotion {
                    LanguageSkylineProps(language: i18n.language, isDark: isDark)
                }
            }
            .frame(width: 268, height: 118)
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
        .frame(width: 268)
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

private struct LanguageSkylineProps: View {
    let language: AppLanguage
    let isDark: Bool

    var body: some View {
        TimelineView(.animation) { timeline in
            let t = timeline.date.timeIntervalSinceReferenceDate
            Canvas { ctx, size in
                switch language {
                case .zh: drawChinaProps(&ctx, size: size, t: t)
                case .en: drawEnglishProps(&ctx, size: size, t: t)
                case .ja: drawJapanProps(&ctx, size: size, t: t)
                }
            }
        }
        .allowsHitTesting(false)
    }

    private func drawChinaProps(_ ctx: inout GraphicsContext, size: CGSize, t: TimeInterval) {
        // Fuxing bullet train gliding left -> right along the horizon
        let w = size.width
        let trainW: CGFloat = 58
        let p = CGFloat(t.truncatingRemainder(dividingBy: 5.2) / 5.2)
        let x = -trainW + (w + trainW * 2) * p
        let y = size.height - 8
        let body = Path(roundedRect: CGRect(x: x, y: y, width: trainW, height: 6), cornerRadius: 3)
        ctx.fill(body, with: .color(isDark ? Color(hex: "#EAEAEA") : Color(hex: "#F5F5F7")))
        ctx.stroke(body, with: .color(Color.black.opacity(0.18)), lineWidth: 0.7)
        ctx.fill(Path(CGRect(x: x + 4, y: y + 3.2, width: trainW - 8, height: 1.4)), with: .color(Color(hex: "#D6362C")))

        // 2 rising lanterns
        for idx in 0..<2 {
            let phase = CGFloat((t * 0.22 + Double(idx) * 0.48).truncatingRemainder(dividingBy: 1.0))
            let lx = (idx == 0 ? 0.22 : 0.78) * w + sin(phase * .pi * 2) * 5
            let ly = size.height - 16 - phase * 78
            let alpha = Double(sin(phase * .pi)) * 0.9
            let rect = CGRect(x: lx - 4, y: ly - 5, width: 8, height: 10)
            ctx.fill(Path(roundedRect: rect, cornerRadius: 3.5), with: .color(Color(hex: "#E5483B").opacity(alpha)))
            ctx.fill(Path(ellipseIn: CGRect(x: lx - 1.5, y: ly + 2.5, width: 3, height: 2)), with: .color(Color(hex: "#FFD166").opacity(alpha)))
        }

        // 8 drifting plum petals
        for i in 0..<8 {
            let sp = 0.16 + Double(i % 3) * 0.045
            let pr = CGFloat((t * sp + Double(i) * 0.17).truncatingRemainder(dividingBy: 1.0))
            let px = (CGFloat(i) / 7.5) * w + sin(pr * .pi * 3 + CGFloat(i)) * 10
            let py = -6 + pr * (size.height + 12)
            let alpha = Double(sin(pr * .pi)) * 0.75
            ctx.fill(Path(ellipseIn: CGRect(x: px, y: py, width: 4.5, height: 2.8)), with: .color(Color(hex: "#F4A4B5").opacity(alpha)))
        }
    }

    private func drawEnglishProps(_ ctx: inout GraphicsContext, size: CGSize, t: TimeInterval) {
        let w = size.width
        // Dashed road band at the bottom
        let roadY = size.height - 4
        var road = Path()
        road.move(to: CGPoint(x: 0, y: roadY))
        road.addLine(to: CGPoint(x: w, y: roadY))
        ctx.stroke(road, with: .color(Color.white.opacity(0.45)), style: StrokeStyle(lineWidth: 1, dash: [6, 5]))

        // 2 staggered NYC yellow cabs
        for idx in 0..<2 {
            let dir: CGFloat = idx == 0 ? 1 : -1
            let dur = idx == 0 ? 5.6 : 6.8
            let pr = CGFloat((t + Double(idx) * 2.4).truncatingRemainder(dividingBy: dur) / dur)
            let tx = dir > 0 ? (-24 + (w + 48) * pr) : (w + 24 - (w + 48) * pr)
            let ty = size.height - (idx == 0 ? 10 : 8)
            ctx.fill(Path(roundedRect: CGRect(x: tx, y: ty, width: 17, height: 6.5), cornerRadius: 2.5), with: .color(Color(hex: "#F6BE18")))
            ctx.fill(Path(roundedRect: CGRect(x: tx + 3.5, y: ty - 2.5, width: 9.5, height: 3.5), cornerRadius: 1.5), with: .color(Color(hex: "#F6BE18")))
            ctx.fill(Path(CGRect(x: tx + 5, y: ty - 1.5, width: 6.5, height: 1.8)), with: .color(Color.black.opacity(0.45)))
        }

        // 4 flapping birds across upper sky
        for i in 0..<4 {
            let pr = CGFloat((t * 0.14 + Double(i) * 0.23).truncatingRemainder(dividingBy: 1.0))
            let bx = -12 + (w + 24) * pr
            let by = 22 + CGFloat(i % 2) * 14 + sin(pr * .pi * 4 + CGFloat(i)) * 4
            let flap = CGFloat(sin(t * 9.0 + Double(i) * 1.4)) * 2.8
            var bird = Path()
            bird.move(to: CGPoint(x: bx - 5, y: by - flap))
            bird.addQuadCurve(to: CGPoint(x: bx, y: by + 1), control: CGPoint(x: bx - 2, y: by - 3 - flap * 0.5))
            bird.addQuadCurve(to: CGPoint(x: bx + 5, y: by - flap), control: CGPoint(x: bx + 2, y: by - 3 - flap * 0.5))
            ctx.stroke(bird, with: .color((isDark ? Color.white : Color(hex: "#2D333B")).opacity(0.55)), style: StrokeStyle(lineWidth: 1.1, lineCap: .round))
        }
    }

    private func drawJapanProps(_ ctx: inout GraphicsContext, size: CGSize, t: TimeInterval) {
        let w = size.width
        // Shinkansen bullet train gliding right -> left
        let trainW: CGFloat = 62
        let p = CGFloat(t.truncatingRemainder(dividingBy: 4.8) / 4.8)
        let x = w + 10 - (w + trainW + 20) * p
        let y = size.height - 8
        let body = Path(roundedRect: CGRect(x: x, y: y, width: trainW, height: 6), cornerRadius: 3)
        ctx.fill(body, with: .color(.white))
        ctx.stroke(body, with: .color(Color.black.opacity(0.16)), lineWidth: 0.7)
        ctx.fill(Path(CGRect(x: x + 4, y: y + 3.2, width: trainW - 8, height: 1.5)), with: .color(Color(hex: "#1E66D0")))

        // 11 drifting sakura petals
        for i in 0..<11 {
            let sp = 0.14 + Double(i % 4) * 0.032
            let pr = CGFloat((t * sp + Double(i) * 0.11).truncatingRemainder(dividingBy: 1.0))
            let px = (CGFloat(i) / 10.5) * w + cos(pr * .pi * 2.5 + CGFloat(i)) * 12
            let py = -6 + pr * (size.height + 12)
            let alpha = Double(sin(pr * .pi)) * 0.85
            ctx.fill(Path(ellipseIn: CGRect(x: px, y: py, width: 5, height: 3)), with: .color(Color(hex: "#F8BBD0").opacity(alpha)))
        }
    }
}
