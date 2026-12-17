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
/// the worker when it starts, and plays the loopback URL (decrypting S3 on the phone, or proxying
/// the worker stream with a fresh token). It owns Now Playing and the remote commands while it
/// plays, and reports position every 10 s and on every pause, skip and seek.
@MainActor
final class CarNativePlayer {
    private let client: CarPlaybackClient
    private let player = AVPlayer()
    private(set) var queue: [CarNode] = []
    private(set) var index = 0
    private var clock = CarProgressClock()
    private var timeObserver: Any?
    private var endObserver: NSObjectProtocol?
    private var commandTargets: [(MPRemoteCommand, Any)] = []
    private var artwork: (nodeId: String, art: MPMediaItemArtwork)?
    private var loadTask: Task<Void, Never>?
    /// The worker's error for an item that wouldn't start, for the scene to show.
    var onError: ((String) -> Void)?
    /// The queue or the current item changed (for the Up Next list).
    var onChange: (() -> Void)?

    var isActive: Bool { !queue.isEmpty }
    var current: CarNode? { queue.indices.contains(index) ? queue[index] : nil }

    init(client: CarPlaybackClient) {
        self.client = client
    }

    func play(_ items: [CarNode], start: Int, startPositionMs: Int64?) {
        queue = items.filter(\.playable)
        guard !queue.isEmpty else { return }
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
        load(startPositionMs: queue[i].progressMs)
        onChange?()
    }

    /// The web player took over: stop here and hand Now Playing and the commands back.
    func stop() {
        guard isActive else { return }
        report(force: true)
        loadTask?.cancel()
        player.pause()
        player.replaceCurrentItem(with: nil)
        if let timeObserver { player.removeTimeObserver(timeObserver) }
        timeObserver = nil
        if let endObserver { NotificationCenter.default.removeObserver(endObserver) }
        endObserver = nil
        for (command, target) in commandTargets { command.removeTarget(target) }
        commandTargets.removeAll()
        queue = []
        index = 0
        onChange?()
    }

    private func load(startPositionMs: Int64?) {
        guard let node = current else { return }
        loadTask?.cancel()
        player.pause()
        let itemId = node.itemId ?? node.id
        loadTask = Task { [weak self] in
            guard let self else { return }
            do {
                let source = try await client.open(itemId: itemId, startPositionMs: startPositionMs)
                if Task.isCancelled { return }
                let item = AVPlayerItem(url: source.url)
                if let endObserver { NotificationCenter.default.removeObserver(endObserver) }
                endObserver = NotificationCenter.default.addObserver(
                    forName: .AVPlayerItemDidPlayToEndTime, object: item, queue: .main
                ) { [weak self] _ in
                    MainActor.assumeIsolated { self?.finished() }
                }
                try activateSession(spokenWord: Self.spokenWord(node))
                player.replaceCurrentItem(with: item)
                if let ms = startPositionMs, ms > 0 {
                    player.seek(to: CMTime(value: ms, timescale: 1000)) { _ in }
                }
                player.play()
                publish()
            } catch {
                if Task.isCancelled { return }
                onError?((error as? LocalizedError)?.errorDescription ?? error.localizedDescription)
            }
        }
    }

    private func finished() {
        if let node = current, let d = node.durationMs ?? durationMs() {
            reportNow(node, positionMs: d, completed: true)
        }
        if index + 1 < queue.count {
            index += 1
            load(startPositionMs: queue[index].progressMs)
            onChange?()
        } else {
            player.pause()
            publish()
        }
    }

    private func activateSession(spokenWord: Bool) throws {
        let session = AVAudioSession.sharedInstance()
        try session.setCategory(.playback, mode: spokenWord ? .spokenAudio : .default, policy: .longFormAudio)
        try session.setActive(true)
    }

    // MARK: - Progress

    private func positionMs() -> Int64 {
        let t = player.currentTime().seconds
        return t.isFinite ? Int64(t * 1000) : 0
    }

    private func durationMs() -> Int64? {
        guard let d = player.currentItem?.duration.seconds, d.isFinite, d > 0 else { return nil }
        return Int64(d * 1000)
    }

    private func report(force: Bool) {
        guard let node = current, clock.shouldReport(now: Date(), playing: player.rate > 0, force: force) else { return }
        reportNow(node, positionMs: positionMs(), completed: false)
    }

    private func reportNow(_ node: CarNode, positionMs: Int64, completed: Bool) {
        let client = client
        let itemId = node.itemId ?? node.id
        let duration = durationMs() ?? node.durationMs
        let rate = Double(player.rate > 0 ? player.rate : 1)
        Task.detached {
            try? await client.reportProgress(itemId: itemId, positionMs: positionMs, durationMs: duration, playbackRate: rate, completed: completed)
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
            MPNowPlayingInfoPropertyElapsedPlaybackTime: Double(positionMs()) / 1000,
            MPNowPlayingInfoPropertyMediaType: MPNowPlayingInfoMediaType.audio.rawValue,
            MPNowPlayingInfoPropertyPlaybackQueueIndex: index,
            MPNowPlayingInfoPropertyPlaybackQueueCount: queue.count,
        ]
        if let artist = node.subtitle { np[MPMediaItemPropertyArtist] = artist }
        if let d = durationMs() ?? node.durationMs { np[MPMediaItemPropertyPlaybackDuration] = Double(d) / 1000 }
        if let artwork, artwork.nodeId == node.id { np[MPMediaItemPropertyArtwork] = artwork.art }
        let center = MPNowPlayingInfoCenter.default()
        center.nowPlayingInfo = np
        center.playbackState = player.rate > 0 ? .playing : .paused
        configureCommands(spokenWord: Self.spokenWord(node))
        loadArtwork(node)
    }

    private func publishElapsed() {
        guard isActive, var np = MPNowPlayingInfoCenter.default().nowPlayingInfo else { return }
        np[MPNowPlayingInfoPropertyElapsedPlaybackTime] = Double(positionMs()) / 1000
        np[MPNowPlayingInfoPropertyPlaybackRate] = Double(player.rate)
        if let d = durationMs() { np[MPMediaItemPropertyPlaybackDuration] = Double(d) / 1000 }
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
            commandTargets.append((command, command.addTarget { event in
                MainActor.assumeIsolated { handler(event) }
                return .success
            }))
        }
        bind(c.playCommand) { [weak self] _ in self?.setPlaying(true) }
        bind(c.pauseCommand) { [weak self] _ in self?.setPlaying(false) }
        bind(c.togglePlayPauseCommand) { [weak self] _ in self?.setPlaying((self?.player.rate ?? 0) == 0) }
        bind(c.stopCommand) { [weak self] _ in self?.setPlaying(false) }
        bind(c.nextTrackCommand) { [weak self] _ in
            guard let self, index + 1 < queue.count else { return }
            jump(to: index + 1)
        }
        bind(c.previousTrackCommand) { [weak self] _ in
            guard let self else { return }
            if positionMs() > 3_000 || index == 0 { seek(to: 0) } else { jump(to: index - 1) }
        }
        bind(c.skipForwardCommand) { [weak self] e in
            guard let self else { return }
            seek(to: positionMs() + Int64(((e as? MPSkipIntervalCommandEvent)?.interval ?? 30) * 1000))
        }
        bind(c.skipBackwardCommand) { [weak self] e in
            guard let self else { return }
            seek(to: max(0, positionMs() - Int64(((e as? MPSkipIntervalCommandEvent)?.interval ?? 15) * 1000)))
        }
        bind(c.changePlaybackPositionCommand) { [weak self] e in
            guard let e = e as? MPChangePlaybackPositionCommandEvent else { return }
            self?.seek(to: Int64(e.positionTime * 1000))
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
        if playing { player.play() } else { player.pause() }
        report(force: true)
        publish()
    }

    private func seek(to ms: Int64) {
        player.seek(to: CMTime(value: ms, timescale: 1000)) { [weak self] _ in
            Task { @MainActor in
                self?.report(force: true)
                self?.publishElapsed()
            }
        }
    }

    static func spokenWord(_ node: CarNode) -> Bool {
        node.itemKind == "audiobook" || node.itemKind == "podcast_episode"
    }
}
