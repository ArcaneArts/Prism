import AVFoundation
import Foundation
import MediaPlayer
import UIKit

#if canImport(PrismNativeCore)
import PrismNativeCore
#endif

/// The car's own session in the Keychain, under its own service so a web logout's `secureClear`
/// doesn't drop it before the plugin signs it out.
final class KeychainCarStore: CarCredentialStore, @unchecked Sendable {
    private let keychain = KeychainStore(service: "art.arcane.prism.car")

    func load() -> CarCredentials? {
        guard let json = (try? keychain.get("credentials")) ?? nil else { return nil }
        return try? JSONDecoder().decode(CarCredentials.self, from: Data(json.utf8))
    }

    func save(_ credentials: CarCredentials?) {
        if let credentials, let data = try? JSONEncoder().encode(credentials) {
            try? keychain.set("credentials", value: String(decoding: data, as: UTF8.self))
        } else {
            try? keychain.delete("credentials")
        }
    }
}

/// One `CarAuth` per process, shared by the plugin (which links it) and the CarPlay scene.
enum CarAccount {
    static let auth = CarAuth(store: KeychainCarStore())
}

/// AVPlayer for CarPlay when the app isn't running. Each queue item gets a playback session from
/// the worker when it starts, using the loopback reader or a scoped native HLS link.
/// It owns Now Playing and reports position every 10 s and on every pause, skip and seek.
@MainActor
final class CarNativePlayer {
    private let client: CarPlaybackClient
    private let audio: CarAudioPlayer
    private var player: AVPlayer { audio.player }
    private(set) var queue: [CarNode] = []
    private(set) var index = 0
    private var clock = CarProgressClock()
    private var timeObserver: Any?
    private var commandTargets: [(MPRemoteCommand, Any)] = []
    private var artwork: (nodeId: String, art: MPMediaItemArtwork)?
    /// The worker's error for an item that wouldn't start, for the scene to show.
    var onError: ((String) -> Void)?
    /// The queue or the current item changed (for the Up Next list).
    var onChange: (() -> Void)?

    var isActive: Bool { !queue.isEmpty }
    var current: CarNode? { queue.indices.contains(index) ? queue[index] : nil }

    init(client: CarPlaybackClient) {
        self.client = client
        audio = CarAudioPlayer(client: client)
        audio.onPositioned = { [weak self] in
            self?.report(force: true)
            self?.publish()
        }
        audio.onEnd = { [weak self] in self?.finished() }
        audio.onError = { [weak self] error in
            self?.clearQueue()
            self?.onError?(error.localizedDescription)
        }
    }

    func play(_ items: [CarNode], start: Int, startPositionMs: Int64?) {
        let playable = items.filter(\.playable)
        guard !playable.isEmpty else { return }
        report(force: true)
        queue = playable
        index = min(max(0, start), queue.count - 1)
        installCommands()
        observeTime()
        load(startPositionMs: startPositionMs ?? current?.progressMs)
        onChange?()
    }

    func jump(to i: Int) {
        guard queue.indices.contains(i) else { return }
        report(force: true)
        index = i
        load(startPositionMs: queue[i].queuedStartMs)
        onChange?()
    }

    func stop(reportProgress: Bool = true) {
        guard isActive else { return }
        if reportProgress { report(force: true) }
        audio.stop()
        clearQueue()
    }

    private func clearQueue() {
        if let timeObserver { player.removeTimeObserver(timeObserver) }
        timeObserver = nil
        artwork = nil
        MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
        for (command, target) in commandTargets { command.removeTarget(target) }
        commandTargets.removeAll()
        queue = []
        index = 0
        onChange?()
    }

    private func load(startPositionMs: Int64?) {
        guard let node = current else { return }
        do {
            try activateSession(spokenWord: node.spokenWord)
            audio.load(itemId: node.itemId ?? node.id, startPositionMs: startPositionMs)
        } catch {
            audio.stop()
            clearQueue()
            onError?(error.localizedDescription)
        }
    }

    private func finished() {
        if let node = current, let d = audio.durationMs ?? node.durationMs {
            reportNow(node, positionMs: d, completed: true)
        }
        if index + 1 < queue.count {
            index += 1
            load(startPositionMs: queue[index].queuedStartMs)
            onChange?()
        } else {
            clearQueue()
        }
    }

    private func activateSession(spokenWord: Bool) throws {
        let session = AVAudioSession.sharedInstance()
        try session.setCategory(.playback, mode: spokenWord ? .spokenAudio : .default, policy: .longFormAudio)
        try session.setActive(true)
    }

    // MARK: - Progress

    private func report(force: Bool) {
        guard audio.hasSource, let node = current,
              clock.shouldReport(now: Date(), playing: player.rate > 0, force: force) else { return }
        reportNow(node, positionMs: audio.positionMs, completed: false)
    }

    private func reportNow(_ node: CarNode, positionMs: Int64, completed: Bool) {
        let client = client
        let itemId = node.itemId ?? node.id
        let duration = audio.durationMs ?? node.durationMs
        let rate = Double(player.rate > 0 ? player.rate : 1)
        let recordedAt = Date()
        let owner = audio.sourceOwner
        Task.detached {
            try? await client.reportProgress(itemId: itemId, positionMs: positionMs, durationMs: duration,
                                             playbackRate: rate, completed: completed, sourceOwner: owner, at: recordedAt)
        }
    }

    /// Sends progress the car kept while it had no signal.
    func replayProgress() {
        let client = client
        Task.detached { await client.replayProgress() }
    }

    private func observeTime() {
        guard timeObserver == nil else { return }
        timeObserver = player.addPeriodicTimeObserver(forInterval: CMTime(value: 1, timescale: 1), queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.report(force: false)
                self?.publishElapsed()
            }
        }
    }

    // MARK: - Now Playing and remote commands

    private func publish() {
        guard let node = current else { return }
        var np: [String: Any] = [
            MPMediaItemPropertyTitle: node.title,
            MPNowPlayingInfoPropertyPlaybackRate: Double(player.rate),
            MPNowPlayingInfoPropertyDefaultPlaybackRate: 1.0,
            MPNowPlayingInfoPropertyElapsedPlaybackTime: Double(audio.positionMs) / 1000,
            MPNowPlayingInfoPropertyMediaType: MPNowPlayingInfoMediaType.audio.rawValue,
            MPNowPlayingInfoPropertyPlaybackQueueIndex: index,
            MPNowPlayingInfoPropertyPlaybackQueueCount: queue.count,
        ]
        if let artist = node.subtitle { np[MPMediaItemPropertyArtist] = artist }
        if let d = audio.durationMs ?? node.durationMs { np[MPMediaItemPropertyPlaybackDuration] = Double(d) / 1000 }
        if let artwork, artwork.nodeId == node.id { np[MPMediaItemPropertyArtwork] = artwork.art }
        let center = MPNowPlayingInfoCenter.default()
        center.nowPlayingInfo = np
        center.playbackState = player.rate > 0 ? .playing : .paused
        configureCommands(spokenWord: node.spokenWord)
        if artwork?.nodeId != node.id { loadArtwork(node) }
    }

    private func publishElapsed() {
        guard audio.hasSource, var np = MPNowPlayingInfoCenter.default().nowPlayingInfo else { return }
        np[MPNowPlayingInfoPropertyElapsedPlaybackTime] = Double(audio.positionMs) / 1000
        np[MPNowPlayingInfoPropertyPlaybackRate] = Double(player.rate)
        if let d = audio.durationMs { np[MPMediaItemPropertyPlaybackDuration] = Double(d) / 1000 }
        MPNowPlayingInfoCenter.default().nowPlayingInfo = np
        MPNowPlayingInfoCenter.default().playbackState = player.rate > 0 ? .playing : .paused
    }

    private func loadArtwork(_ node: CarNode) {
        Task { [weak self] in
            guard let session = try? await CarAccount.auth.session(),
                  let url = CarBrowseClient.artworkURL(node.artworkPath, session: session)
            else { return }
            URLSession.shared.dataTask(with: url) { data, _, _ in
                guard let data, let image = UIImage(data: data) else { return }
                DispatchQueue.main.async {
                    MainActor.assumeIsolated {
                        guard let self, self.current?.id == node.id else { return }
                        let art = MPMediaItemArtwork(boundsSize: image.size) { _ in image }
                        self.artwork = (node.id, art)
                        var np = MPNowPlayingInfoCenter.default().nowPlayingInfo ?? [:]
                        np[MPMediaItemPropertyArtwork] = art
                        MPNowPlayingInfoCenter.default().nowPlayingInfo = np
                    }
                }
            }.resume()
        }
    }

    private func installCommands() {
        guard commandTargets.isEmpty else { return }
        let c = MPRemoteCommandCenter.shared()
        func bind(_ command: MPRemoteCommand, _ handler: @escaping @MainActor (MPRemoteCommandEvent) -> Void) {
            commandTargets.append((command, command.addTarget { [weak self] event in
                Task { @MainActor in
                    guard self?.isActive == true else { return }
                    handler(event)
                }
                return .success
            }))
        }
        bind(c.playCommand) { [weak self] _ in self?.setPlaying(true) }
        bind(c.pauseCommand) { [weak self] _ in self?.setPlaying(false) }
        bind(c.togglePlayPauseCommand) { [weak self] _ in self?.setPlaying(self?.audio.wantsPlayback != true) }
        bind(c.stopCommand) { [weak self] _ in self?.stop() }
        bind(c.nextTrackCommand) { [weak self] _ in
            guard let self, index + 1 < queue.count else { return }
            jump(to: index + 1)
        }
        bind(c.previousTrackCommand) { [weak self] _ in
            guard let self else { return }
            if audio.positionMs > 3_000 || index == 0 { audio.seek(to: 0) } else { jump(to: index - 1) }
        }
        bind(c.skipForwardCommand) { [weak self] e in
            guard let self else { return }
            audio.seek(to: audio.positionMs + Int64(((e as? MPSkipIntervalCommandEvent)?.interval ?? 30) * 1000))
        }
        bind(c.skipBackwardCommand) { [weak self] e in
            guard let self else { return }
            audio.seek(to: audio.positionMs - Int64(((e as? MPSkipIntervalCommandEvent)?.interval ?? 15) * 1000))
        }
        bind(c.changePlaybackPositionCommand) { [weak self] e in
            guard let e = e as? MPChangePlaybackPositionCommandEvent else { return }
            self?.audio.seek(to: Int64(e.positionTime * 1000))
        }
    }

    private func configureCommands(spokenWord: Bool) {
        let c = MPRemoteCommandCenter.shared()
        c.skipForwardCommand.preferredIntervals = [30]
        c.skipBackwardCommand.preferredIntervals = [15]
        c.skipForwardCommand.isEnabled = spokenWord
        c.skipBackwardCommand.isEnabled = spokenWord
        c.nextTrackCommand.isEnabled = !spokenWord
        c.previousTrackCommand.isEnabled = !spokenWord
        c.changePlaybackPositionCommand.isEnabled = true
    }

    private func setPlaying(_ playing: Bool) {
        audio.setPlaying(playing)
        report(force: true)
        publish()
    }
}
