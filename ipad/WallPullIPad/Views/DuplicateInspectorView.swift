import SwiftUI
import UIKit

struct DuplicateInspectorView: View {
    @ObservedObject var vault: LocalVaultStore
    let onClose: () -> Void

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.horizontalSizeClass) private var hSizeClass
    @State private var isScanning = true
    @State private var report: DuplicateScanReport?
    @State private var selectedDeleteIDs: Set<String> = []
    @State private var expandedCompareGroupID: String?
    @State private var compareCandidateIndex = 0
    @State private var comparePairImages: (keep: UIImage, candidate: UIImage)?
    @State private var scanTask: Task<Void, Never>?
    @State private var compareLoadTask: Task<Void, Never>?

    private var isCompact: Bool { hSizeClass == .compact }
    private var selectedDeleteBytes: Int64 {
        report?.groups.flatMap(\.items).filter { selectedDeleteIDs.contains($0.id) }.reduce(0) { $0 + max(0, $1.item.fileSize) } ?? 0
    }
    private var headerSubtitle: String {
        guard let report else { return "自动识别重复或低清近似壁纸" }
        return report.groups.isEmpty ? "已扫描 \(report.scannedCount) 项 · 未检测到重复副本"
            : "已扫描 \(report.scannedCount) 项 · 发现 \(report.groups.count) 组共 \(report.totalRedundantCount) 项冗余副本"
    }

    var body: some View {
        let hPad: CGFloat = isCompact ? 14 : 24
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "sparkles.rectangle.stack").font(.system(size: 18, weight: .bold)).foregroundStyle(vault.accentColor)
                    .frame(width: 38, height: 38).background(vault.accentColor.opacity(0.14), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                VStack(alignment: .leading, spacing: 2) {
                    Text("相似与重复壁纸智能体检").font(.system(size: isCompact ? 17 : 20, weight: .bold, design: .rounded)).lineLimit(1).minimumScaleFactor(0.82)
                    Text(headerSubtitle).font(.system(size: 12)).foregroundStyle(.secondary).lineLimit(1)
                }.layoutPriority(-1)
                Spacer(minLength: 4)
                WallPullPillButton(
                    title: isCompact ? "" : "重新体检", systemImage: "arrow.clockwise", fontSize: 13,
                    fill: WallPullPalette.track(colorScheme), border: WallPullPalette.hairline(colorScheme), hPad: isCompact ? 10 : 12, height: 34, isBusy: isScanning
                ) { triggerScan() }.disabled(isScanning).accessibilityLabel("重新体检")
                WallPullCircleButton(systemName: "xmark", fill: WallPullPalette.track(colorScheme), action: onClose)
            }
            .padding(.horizontal, hPad).padding(.top, 18).padding(.bottom, 12)
            Divider()

            if isScanning {
                Spacer()
                VStack(spacing: 14) { ProgressView().scaleEffect(1.2).tint(vault.accentColor); Text("正在扫描相似壁纸…").font(.system(size: 14, weight: .medium)).foregroundStyle(.secondary) }
                Spacer()
            } else if let report, report.groups.isEmpty {
                Spacer()
                VStack(spacing: 14) {
                    Image(systemName: "checkmark.shield.fill").font(.system(size: 46)).foregroundStyle(.green)
                    Text("离线壁纸库非常干净").font(.title3.weight(.bold))
                    Text("已体检 \(report.scannedCount) 项壁纸，未发现完全重复或低清近似版本。").font(.subheadline).foregroundStyle(.secondary).multilineTextAlignment(.center)
                }.padding(.horizontal, 20)
                Spacer()
            } else if let report {
                actionSummaryBar(report: report, hPad: hPad)
                ScrollView {
                    LazyVStack(spacing: 16) {
                        ForEach(Array(report.groups.enumerated()), id: \.element.id) { groupCard(gIdx: $0.offset, group: $0.element) }
                    }.padding(isCompact ? 14 : 20)
                }
            }
        }
        .onAppear { triggerScan() }
        .onDisappear { scanTask?.cancel(); scanTask = nil; compareLoadTask?.cancel(); compareLoadTask = nil }
    }

    private func actionSummaryBar(report: DuplicateScanReport, hPad: CGFloat) -> some View {
        let summaryText = Text("已自动勾选 \(selectedDeleteIDs.count) 项低规格 / 重复副本 · 预计释放 \(formatFileSize(selectedDeleteBytes))")
            .font(.system(size: 13, weight: .semibold)).foregroundStyle(.secondary).lineLimit(1)
        let buttons = HStack(spacing: 8) {
            WallPullPillButton(title: "全选冗余副本", fontSize: 12.5, fill: WallPullPalette.track(colorScheme), hPad: 12, height: 32) {
                selectedDeleteIDs = Set(report.groups.flatMap(\.items).filter { !$0.isRecommendedKeep }.map(\.id))
            }
            WallPullPillButton(title: "清空勾选", fontSize: 12.5, fill: WallPullPalette.track(colorScheme), hPad: 12, height: 32) { selectedDeleteIDs.removeAll() }
            HoldToConfirmCapsule(title: "按住清理 (\(selectedDeleteIDs.count))", icon: "trash.fill", duration: 0.85, tint: .red, isDisabled: selectedDeleteIDs.isEmpty) {
                let targetIDs = selectedDeleteIDs, freed = selectedDeleteBytes
                compareLoadTask?.cancel(); compareLoadTask = nil
                vault.deleteItems(ids: targetIDs); selectedDeleteIDs.removeAll(); expandedCompareGroupID = nil; comparePairImages = nil
                vault.showToast("已清理 \(targetIDs.count) 项重复壁纸，释放 \(formatFileSize(freed))"); triggerScan()
            }
        }
        return Group {
            if isCompact { VStack(alignment: .leading, spacing: 8) { summaryText; ScrollView(.horizontal, showsIndicators: false) { buttons } } }
            else { HStack(spacing: 12) { summaryText; Spacer(); buttons } }
        }
        .padding(.horizontal, hPad).padding(.vertical, 12).background(WallPullPalette.cardSurface(colorScheme))
    }

    private func groupCard(gIdx: Int, group: DuplicateGroup) -> some View {
        let imgCands = group.items.filter { $0.item.mediaType == .image }
        let keepCand = imgCands.first(where: \.isRecommendedKeep) ?? imgCands.first
        let otherCands = imgCands.filter { $0.id != keepCand?.id }
        let canCompare = keepCand != nil && !otherCands.isEmpty, isComparing = expandedCompareGroupID == group.id && canCompare
        let safeIdx = otherCands.isEmpty ? 0 : min(compareCandidateIndex, otherCands.count - 1)

        return WallPullSectionCard(title: "相似组 #\(gIdx + 1) · 共 \(group.items.count) 项", icon: "square.on.square", badge: "可释放 \(formatFileSize(group.reclaimableBytes))") {
            if canCompare, let keepCand {
                HStack(spacing: 8) {
                    WallPullPillButton(
                        title: isComparing ? "收起对比" : "左右像素对比", systemImage: "square.split.2x1", fontSize: 12,
                        foreground: isComparing ? .white : vault.accentColor, fill: isComparing ? vault.accentColor : vault.accentColor.opacity(0.12), hPad: 11, vPad: 5
                    ) {
                        withAnimation(.spring(response: 0.28, dampingFraction: 0.84)) {
                            if isComparing { compareLoadTask?.cancel(); compareLoadTask = nil; expandedCompareGroupID = nil; comparePairImages = nil }
                            else { expandedCompareGroupID = group.id; compareCandidateIndex = 0; loadCompareImages(keep: keepCand.item, candidate: otherCands[0].item) }
                        }
                    }
                    if isComparing && otherCands.count > 1 {
                        ScrollView(.horizontal, showsIndicators: false) {
                            HStack(spacing: 6) {
                                ForEach(Array(otherCands.enumerated()), id: \.element.id) { idx, c in
                                    Button { compareCandidateIndex = idx; loadCompareImages(keep: keepCand.item, candidate: c.item) } label: {
                                        Text(c.item.title).font(.system(size: 11, weight: .medium)).lineLimit(1).frame(maxWidth: 120)
                                            .padding(.horizontal, 9).padding(.vertical, 4)
                                            .background(idx == safeIdx ? vault.accentColor.opacity(0.16) : WallPullPalette.elevatedPill(colorScheme), in: Capsule())
                                    }.buttonStyle(.plain)
                                }
                            }
                        }
                    }
                    Spacer()
                }
                if isComparing, let pair = comparePairImages {
                    TouchCompareSliderView(
                        beforeImage: pair.keep, afterImage: pair.candidate,
                        beforeLabel: "保留 · \(keepCand.item.resolutionText ?? "")", afterLabel: "候选 · \(otherCands[safeIdx].item.resolutionText ?? "")",
                        accentColor: vault.accentColor
                    ).frame(height: 250).transition(.opacity.combined(with: .scale(scale: 0.98)))
                }
            }

            LazyVGrid(columns: [GridItem(.adaptive(minimum: 155, maximum: 230), spacing: 14)], spacing: 14) {
                ForEach(group.items) { cand in
                    let isChecked = selectedDeleteIDs.contains(cand.id)
                    let thumb = vault.thumbURL(for: cand.item) ?? vault.mediaURL(for: cand.item)
                    VStack(alignment: .leading, spacing: 7) {
                        ZStack(alignment: .topLeading) {
                            Color.clear.aspectRatio(16.0 / 10.0, contentMode: .fit)
                                .overlay(AsyncThumbView.local(url: thumb, isCutout: cand.item.isTransparentCutout, revision: vault.thumbRevision))
                                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                            HStack {
                                if cand.isRecommendedKeep {
                                    Text("最高规格 · 推荐保留").font(.system(size: 10.5, weight: .bold))
                                        .wallPullPill(foreground: .white, fill: Color.green.opacity(0.9), hPad: 8, vPad: 3.5)
                                } else { SpringCheckBadge(checked: isChecked, accentColor: .red, size: 22) }
                                Spacer()
                            }.padding(7)
                        }
                        Text(cand.item.title).font(.system(size: 13, weight: .semibold)).lineLimit(1)
                        Text("\(cand.item.resolutionText ?? "") · \(formatFileSize(cand.item.fileSize))").font(.system(size: 11)).foregroundStyle(.secondary).lineLimit(1)
                        Text(cand.reason).font(.system(size: 10.5, weight: .semibold)).foregroundStyle(cand.isRecommendedKeep ? Color.green : Color.orange).lineLimit(1)
                    }
                    .padding(9)
                    .wallPullCard(colorScheme, radius: 14, border: cand.isRecommendedKeep ? Color.green.opacity(0.65) : (isChecked ? .red : nil), lineWidth: cand.isRecommendedKeep || isChecked ? 2 : 1, elevated: true)
                    .contentShape(Rectangle())
                    .onTapGesture {
                        guard !cand.isRecommendedKeep else { return }
                        if isChecked { selectedDeleteIDs.remove(cand.id) } else { selectedDeleteIDs.insert(cand.id) }
                        Haptics.impact(.light)
                    }
                    .accessibilityAddTraits(cand.isRecommendedKeep ? [] : (isChecked ? [.isButton, .isSelected] : .isButton))
                }
            }
        }
    }

    private func triggerScan() {
        scanTask?.cancel()
        scanTask = Task {
            isScanning = true
            let res = await vault.scanDuplicates()
            guard !Task.isCancelled else { return }
            report = res
            selectedDeleteIDs = Set(res.groups.flatMap(\.items).filter { !$0.isRecommendedKeep && $0.isExactMatch && !$0.item.hasMusic }.map(\.id))
            isScanning = false
        }
    }

    private func loadCompareImages(keep: VaultItem, candidate: VaultItem) {
        compareLoadTask?.cancel()
        let keepURL = vault.mediaURL(for: keep), candURL = vault.mediaURL(for: candidate)
        let keepThumb = vault.thumbURL(for: keep), candThumb = vault.thumbURL(for: candidate)
        compareLoadTask = Task {
            let loaded = await Task.detached(priority: .userInitiated) { () -> (UIImage, UIImage)? in
                guard let kImg = ImagePipeline.downsample(url: keepURL, maxPixelSize: 1600, prepareForDisplay: true) ?? keepThumb.flatMap({ ImagePipeline.downsample(url: $0, maxPixelSize: 1600, prepareForDisplay: true) }),
                      let cImg = ImagePipeline.downsample(url: candURL, maxPixelSize: 1600, prepareForDisplay: true) ?? candThumb.flatMap({ ImagePipeline.downsample(url: $0, maxPixelSize: 1600, prepareForDisplay: true) }) else { return nil }
                return (kImg, cImg)
            }.value
            guard !Task.isCancelled, let loaded else { return }
            comparePairImages = loaded
        }
    }
}
