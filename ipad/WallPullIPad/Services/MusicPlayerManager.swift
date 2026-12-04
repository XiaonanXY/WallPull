import AVFoundation
import Combine
import Foundation
import MediaPlayer
import SwiftUI
import UIKit

/// Serializes AVAudioSession transitions off-main without blocking UI taps on CoreAudio XPC.
final class WallPullAudioSessionCoordinator: @unchecked Sendable {
    static let shared = WallPullAudioSessionCoordinator()
    private let queue = DispatchQueue(label: "com.wallpull.ipad.audiosession", qos: .userInitiated)
    private var radioActive = false, videoUnmutedCount = 0

    private init() {}
    func setRadioActive(_ active: Bool) { queue.async { self.radioActive = active; self.applyLocked() } }
    func pushVideoUnmuted() { queue.async { self.videoUnmutedCount += 1; self.applyLocked() } }
    func popVideoUnmuted() { queue.async { self.videoUnmutedCount = max(0, self.videoUnmutedCount - 1); self.applyLocked() } }

    private func applyLocked() {
        let session = AVAudioSession.sharedInstance()
        if radioActive || videoUnmutedCount > 0 {
            try? session.setCategory(.playback, mode: .default, options: [])
            try? session.setActive(true)
        } else {
            try? session.setActive(false, options: .notifyOthersOnDeactivation)
            try? session.setCategory(.ambient, mode: .default, options: [.mixWithOthers])
        }
    }
}

@MainActor
final class MusicPlaybackClock: ObservableObject {
    @Published var currentTime: Double = 0
    @Published var duration: Double = 0
}

@MainActor
final class MusicPlayerManager: ObservableObject {
    static let idlePlaceholder = MusicPlayerManager()

    @Published var activeItem: VaultItem?
    @Published var activeTrack: VaultAudioTrack?
    @Published var activeTrackIndex = 0
    @Published var isPlaying = false
    @Published var isLoopingSingle = UserDefaults.standard.bool(forKey: "wp_music_loop_single") {
        didSet { UserDefaults.standard.set(isLoopingSingle, forKey: "wp_music_loop_single") }
    }

    let clock = MusicPlaybackClock()
    var currentTime: Double { get { clock.currentTime } set { clock.currentTime = newValue } }
    var duration: Double { get { clock.duration } set { clock.duration = newValue } }

    private var player: AVPlayer?
    private var timeObserver: Any?
    private var timeControlObs, itemStatusObs: NSKeyValueObservation?
    private var endObserver, interruptionObserver, routeChangeObserver: NSObjectProtocol?
    private var remoteTargets: [(MPRemoteCommand, Any)] = []
    private var artworkTask: Task<Void, Never>?
    private var cachedArtworkItemID: String?
    private var cachedArtwork: MPMediaItemArtwork?
    private var remoteCommandsConfigured = false
    private var queueItems: [VaultItem] = []
    private weak var vaultRef: LocalVaultStore?

    deinit {
        artworkTask?.cancel(); itemStatusObs?.invalidate(); timeControlObs?.invalidate()
        if let obs = timeObserver, let p = player { p.removeTimeObserver(obs) }
        [endObserver, interruptionObserver, routeChangeObserver].compactMap { $0 }.forEach(NotificationCenter.default.removeObserver)
        for (cmd, token) in remoteTargets { cmd.removeTarget(token) }
    }

    func resolvedPlayableTracks(for item: VaultItem, vault: LocalVaultStore) -> [(track: VaultAudioTrack, url: URL)] {
        let fm = FileManager.default
        if let tracks = item.audioTracks, !tracks.isEmpty {
            let valid = tracks.compactMap { t -> (VaultAudioTrack, URL)? in
                let u = vault.audioURL(for: t); return fm.fileExists(atPath: u.path) ? (t, u) : nil
            }
            if !valid.isEmpty { return valid }
        }
        if item.mediaType == .video && item.hasMusic {
            let videoURL = vault.mediaURL(for: item)
            if fm.fileExists(atPath: videoURL.path) {
                return [(VaultAudioTrack(id: "vbgm-\(item.id)", title: item.title, fileName: item.fileName, durationSeconds: item.durationSeconds), videoURL)]
            }
        }
        return []
    }

    func play(item: VaultItem, trackIndex: Int = 0, pool: [VaultItem], vault: LocalVaultStore, forceRestart: Bool = false) {
        let playable = resolvedPlayableTracks(for: item, vault: vault)
        guard !playable.isEmpty else { vault.showToast("此壁纸暂未包含可播放的背景音乐", isError: true); return }
        let safeIdx = max(0, min(trackIndex, playable.count - 1)), chosen = playable[safeIdx]
        vaultRef = vault; queueItems = pool.filter(\.hasMusic); if queueItems.isEmpty { queueItems = [item] }
        if activeItem?.id == item.id && activeTrack?.id == chosen.track.id, player != nil {
            if forceRestart { restartCurrentAtZero() } else { togglePlayPause() }; return
        }
        startPlayingURL(chosen.url, item: item, track: chosen.track, index: safeIdx)
    }

    func playAllAvailable(from items: [VaultItem], vault: LocalVaultStore) {
        let withMusic = items.filter(\.hasMusic)
        guard let first = withMusic.first(where: { !resolvedPlayableTracks(for: $0, vault: vault).isEmpty }) else {
            vault.showToast("当前列表暂无带配乐的壁纸", isError: true); return
        }
        play(item: first, trackIndex: 0, pool: withMusic, vault: vault)
    }

    private func restartCurrentAtZero() {
        guard let p = player else { return }
        currentTime = 0
        p.seek(to: .zero, toleranceBefore: .zero, toleranceAfter: .zero) { [weak self, weak p] finished in
            Task { @MainActor [weak self, weak p] in
                guard let self, finished, let p, self.player === p else { return }
                self.applyPlayState(true)
            }
        }
    }

    private func applyPlayState(_ playing: Bool) {
        guard let p = player else { return }
        if playing { isPlaying = true; WallPullAudioSessionCoordinator.shared.setRadioActive(true); p.play() }
        else { p.pause(); isPlaying = false; WallPullAudioSessionCoordinator.shared.setRadioActive(false) }
        publishNowPlayingInfo()
    }

    private func startPlayingURL(_ url: URL, item: VaultItem, track: VaultAudioTrack, index: Int) {
        cleanupPlayerObservers(); ensureRemoteCommandsConfigured()
        activeItem = item; activeTrack = track; activeTrackIndex = index
        currentTime = 0; duration = track.durationSeconds ?? 0; isPlaying = true
        WallPullAudioSessionCoordinator.shared.setRadioActive(true)

        let playerItem = AVPlayerItem(url: url), p = AVPlayer(playerItem: playerItem)
        itemStatusObs = playerItem.observe(\.status, options: [.new, .initial]) { observed, _ in
            guard observed.status == .readyToPlay else { return }
            Task { @MainActor [weak observed] in observed?.tracks.filter { $0.assetTrack?.mediaType == .video }.forEach { $0.isEnabled = false } }
        }
        player = p
        timeObserver = p.addPeriodicTimeObserver(forInterval: CMTime(seconds: 0.25, preferredTimescale: 600), queue: .main) { [weak self] cmTime in
            MainActor.assumeIsolated {
                guard let self else { return }
                let sec = CMTimeGetSeconds(cmTime); if sec.isFinite { self.currentTime = max(0, sec) }
                if let durCM = self.player?.currentItem?.duration {
                    let durSec = CMTimeGetSeconds(durCM)
                    if durSec.isFinite && durSec > 0 && abs(self.duration - durSec) > 0.2 { self.duration = durSec; self.publishNowPlayingInfo() }
                }
            }
        }
        endObserver = NotificationCenter.default.addObserver(forName: .AVPlayerItemDidPlayToEndTime, object: playerItem, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.handleTrackFinished() }
        }
        p.play()
        timeControlObs = p.observe(\.timeControlStatus, options: [.new]) { [weak self] observed, _ in
            let active = observed.timeControlStatus == .playing || observed.timeControlStatus == .waitingToPlayAtSpecifiedRate
            Task { @MainActor [weak self] in
                guard let self, self.player === observed, self.isPlaying != active else { return }
                self.isPlaying = active; self.publishNowPlayingInfo()
            }
        }
        publishNowPlayingInfo()
    }

    func toggleLoopMode() {
        isLoopingSingle.toggle(); Haptics.impact(.light)
        vaultRef?.showToast(isLoopingSingle ? "配乐电台：单曲循环" : "配乐电台：列表循环")
    }
    func pausePlayback() { if isPlaying { applyPlayState(false) } }
    func togglePlayPause() { applyPlayState(!isPlaying) }

    func seek(to seconds: Double) {
        guard let player else { return }
        let clamped = max(0, min(seconds, duration > 0 ? duration : seconds))
        currentTime = clamped; player.seek(to: CMTime(seconds: clamped, preferredTimescale: 600)); publishNowPlayingInfo()
    }

    func nextTrack() { stepQueue(forward: true) }
    func prevTrack() { if currentTime > 4 { seek(to: 0) } else { stepQueue(forward: false) } }

    private func stepQueue(forward: Bool) {
        guard let vault = vaultRef, let curItem = activeItem else { return }
        let playable = resolvedPlayableTracks(for: curItem, vault: vault), candidate = forward ? activeTrackIndex + 1 : activeTrackIndex - 1
        if playable.indices.contains(candidate) { play(item: curItem, trackIndex: candidate, pool: queueItems, vault: vault, forceRestart: true); return }
        guard !queueItems.isEmpty else { return }
        let startIdx = queueItems.firstIndex(where: { $0.id == curItem.id }) ?? (forward ? -1 : 0)
        for offset in 1...queueItems.count {
            let nextItem = queueItems[(startIdx + (forward ? offset : queueItems.count * 2 - offset)) % queueItems.count]
            let nextPlayable = resolvedPlayableTracks(for: nextItem, vault: vault)
            if !nextPlayable.isEmpty {
                play(item: nextItem, trackIndex: forward ? 0 : max(0, nextPlayable.count - 1), pool: queueItems, vault: vault, forceRestart: true); return
            }
        }
    }

    func stop() {
        let oldPlayer = player; cleanupPlayerObservers()
        artworkTask?.cancel(); artworkTask = nil; cachedArtwork = nil; cachedArtworkItemID = nil
        player = nil; isPlaying = false; currentTime = 0; duration = 0; activeTrack = nil; activeItem = nil
        oldPlayer?.pause(); MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
        WallPullAudioSessionCoordinator.shared.setRadioActive(false)
    }

    func handleDeletedItems(_ deletedIDs: Set<String>) {
        guard !deletedIDs.isEmpty else { return }
        queueItems.removeAll { deletedIDs.contains($0.id) }
        if let cur = activeItem, deletedIDs.contains(cur.id) { stop() }
    }

    private func handleTrackFinished() { if isLoopingSingle && player != nil { restartCurrentAtZero() } else { nextTrack() } }

    private func ensureRemoteCommandsConfigured() {
        guard !remoteCommandsConfigured else { return }
        remoteCommandsConfigured = true
        let center = MPRemoteCommandCenter.shared()
        func bind(_ cmd: MPRemoteCommand, _ action: @escaping @MainActor (MusicPlayerManager, MPRemoteCommandEvent) -> Void) {
            cmd.isEnabled = true
            remoteTargets.append((cmd, cmd.addTarget { [weak self] event in
                Task { @MainActor [weak self] in guard let self else { return }; action(self, event) }; return .success
            }))
        }
        bind(center.changePlaybackPositionCommand) { mgr, e in if let pos = e as? MPChangePlaybackPositionCommandEvent { mgr.seek(to: pos.positionTime) } }
        bind(center.playCommand) { mgr, _ in if !mgr.isPlaying { mgr.togglePlayPause() } }
        bind(center.pauseCommand) { mgr, _ in if mgr.isPlaying { mgr.togglePlayPause() } }
        bind(center.togglePlayPauseCommand) { mgr, _ in mgr.togglePlayPause() }
        bind(center.nextTrackCommand) { mgr, _ in mgr.nextTrack() }
        bind(center.previousTrackCommand) { mgr, _ in mgr.prevTrack() }

        let nc = NotificationCenter.default
        interruptionObserver = nc.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: .main) { [weak self] note in
            let typeRaw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt
            let optRaw = note.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0
            Task { @MainActor [weak self] in
                guard let self else { return }
                if typeRaw == AVAudioSession.InterruptionType.began.rawValue {
                    self.isPlaying = false; WallPullAudioSessionCoordinator.shared.setRadioActive(false); self.publishNowPlayingInfo()
                } else if typeRaw == AVAudioSession.InterruptionType.ended.rawValue, AVAudioSession.InterruptionOptions(rawValue: optRaw).contains(.shouldResume) {
                    self.applyPlayState(true)
                }
            }
        }
        routeChangeObserver = nc.addObserver(forName: AVAudioSession.routeChangeNotification, object: nil, queue: .main) { [weak self] note in
            let reasonRaw = note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt
            Task { @MainActor [weak self] in
                if let self, reasonRaw == AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue, self.isPlaying { self.applyPlayState(false) }
            }
        }
    }

    private func publishNowPlayingInfo() {
        guard let track = activeTrack, let item = activeItem else { MPNowPlayingInfoCenter.default().nowPlayingInfo = nil; return }
        var info: [String: Any] = [
            MPMediaItemPropertyTitle: track.title, MPMediaItemPropertyArtist: item.title, MPMediaItemPropertyAlbumTitle: "WallPull 配乐电台",
            MPNowPlayingInfoPropertyElapsedPlaybackTime: currentTime, MPNowPlayingInfoPropertyPlaybackRate: isPlaying ? 1.0 : 0.0,
        ]
        if duration > 0 { info[MPMediaItemPropertyPlaybackDuration] = duration }
        if cachedArtworkItemID == item.id, let art = cachedArtwork {
            info[MPMediaItemPropertyArtwork] = art
        } else if let vault = vaultRef, let thumbURL = vault.thumbURL(for: item) {
            if let img = RetinaThumbnailCache.shared.image(forKey: RetinaThumbnailCache.cacheKey(url: thumbURL, revision: vault.thumbRevision, maxPixelSize: 720)) {
                let art = MPMediaItemArtwork(boundsSize: img.size) { _ in img }
                cachedArtworkItemID = item.id; cachedArtwork = art; info[MPMediaItemPropertyArtwork] = art
            } else if cachedArtworkItemID != item.id {
                cachedArtworkItemID = item.id; cachedArtwork = nil; artworkTask?.cancel(); let itemID = item.id
                artworkTask = Task.detached(priority: .utility) { [weak self] in
                    guard let img = ImagePipeline.downsample(url: thumbURL, maxPixelSize: 512), !Task.isCancelled else { return }
                    let art = MPMediaItemArtwork(boundsSize: img.size) { _ in img }
                    await MainActor.run { [weak self] in
                        guard let self, self.activeItem?.id == itemID else { return }
                        self.cachedArtwork = art; self.publishNowPlayingInfo()
                    }
                }
            }
        }
        MPNowPlayingInfoCenter.default().nowPlayingInfo = info
    }

    private func cleanupPlayerObservers() {
        itemStatusObs?.invalidate(); itemStatusObs = nil; timeControlObs?.invalidate(); timeControlObs = nil
        if let obs = timeObserver, let p = player { p.removeTimeObserver(obs) }; timeObserver = nil
        if let obs = endObserver { NotificationCenter.default.removeObserver(obs) }; endObserver = nil
    }
}
