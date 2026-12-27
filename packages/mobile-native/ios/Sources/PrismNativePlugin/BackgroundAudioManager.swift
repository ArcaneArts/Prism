import AVFoundation
import Foundation
import MediaPlayer
import UIKit

/// Keeps WebView `<audio>` playback alive in the background and publishes lock-screen / Control
/// Center / CarPlay Now Playing metadata with remote commands routed back to the JS player.
final class BackgroundAudioManager {
    struct NowPlaying {
        var title: String
        var artist: String?
        var album: String?
        var artworkUrl: URL?
        var durationMs: Double?
        var positionMs: Double?
        var playbackRate: Double?
        var playing: Bool
        var spokenWord: Bool
        var video: Bool
    }

    /// `(action, intervalSeconds, positionMs)`
    typealias CommandHandler = (String, Double?, Double?) -> Void

    private let onCommand: CommandHandler
    private var commandsInstalled = false
    private var targets: [(MPRemoteCommand, Any)] = []
    private var artworkTask: URLSessionDataTask?
    private var currentArtworkUrl: URL?
    private var currentArtwork: MPMediaItemArtwork?

    init(onCommand: @escaping CommandHandler) {
        self.onCommand = onCommand
        NotificationCenter.default.addObserver(
            self, selector: #selector(handleInterruption(_:)),
            name: AVAudioSession.interruptionNotification, object: AVAudioSession.sharedInstance())
    }

    deinit {
        NotificationCenter.default.removeObserver(self)
    }

    func update(_ info: NowPlaying) throws {
        let session = AVAudioSession.sharedInstance()
        if info.video {
            try session.setCategory(.playback, mode: .moviePlayback)
        } else {
            try session.setCategory(.playback, mode: info.spokenWord ? .spokenAudio : .default, policy: .longFormAudio)
        }
        if info.playing { try session.setActive(true) }
        installCommandsIfNeeded()
        configureCommands(skipByTime: info.spokenWord || info.video)

        var np: [String: Any] = [
            MPMediaItemPropertyTitle: info.title,
            MPNowPlayingInfoPropertyPlaybackRate: info.playing ? (info.playbackRate ?? 1.0) : 0.0,
            MPNowPlayingInfoPropertyDefaultPlaybackRate: info.playbackRate ?? 1.0,
            MPNowPlayingInfoPropertyMediaType: (info.video ? MPNowPlayingInfoMediaType.video : .audio).rawValue,
        ]
        if let artist = info.artist { np[MPMediaItemPropertyArtist] = artist }
        if let album = info.album { np[MPMediaItemPropertyAlbumTitle] = album }
        if let d = info.durationMs, d > 0 { np[MPMediaItemPropertyPlaybackDuration] = d / 1000.0 }
        if let p = info.positionMs, p >= 0 { np[MPNowPlayingInfoPropertyElapsedPlaybackTime] = p / 1000.0 }
        if let art = currentArtwork, info.artworkUrl == currentArtworkUrl { np[MPMediaItemPropertyArtwork] = art }

        let center = MPNowPlayingInfoCenter.default()
        center.nowPlayingInfo = np
        center.playbackState = info.playing ? .playing : .paused
        loadArtwork(info.artworkUrl)
    }

    func clear() {
        loadArtwork(nil)
        MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
        MPNowPlayingInfoCenter.default().playbackState = .stopped
        let center = MPRemoteCommandCenter.shared()
        for (command, target) in targets { command.removeTarget(target) }
        targets.removeAll()
        commandsInstalled = false
        _ = center
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    private func installCommandsIfNeeded() {
        guard !commandsInstalled else { return }
        commandsInstalled = true
        let c = MPRemoteCommandCenter.shared()
        func bind(_ command: MPRemoteCommand, _ handler: @escaping (MPRemoteCommandEvent) -> MPRemoteCommandHandlerStatus) {
            targets.append((command, command.addTarget(handler: handler)))
        }
        bind(c.playCommand) { [weak self] _ in self?.onCommand("play", nil, nil); return .success }
        bind(c.pauseCommand) { [weak self] _ in self?.onCommand("pause", nil, nil); return .success }
        bind(c.togglePlayPauseCommand) { [weak self] _ in self?.onCommand("toggle", nil, nil); return .success }
        bind(c.stopCommand) { [weak self] _ in self?.onCommand("stop", nil, nil); return .success }
        bind(c.nextTrackCommand) { [weak self] _ in self?.onCommand("next", nil, nil); return .success }
        bind(c.previousTrackCommand) { [weak self] _ in self?.onCommand("previous", nil, nil); return .success }
        c.skipForwardCommand.preferredIntervals = [30]
        c.skipBackwardCommand.preferredIntervals = [15]
        bind(c.skipForwardCommand) { [weak self] event in
            let interval = (event as? MPSkipIntervalCommandEvent)?.interval ?? 30
            self?.onCommand("skipForward", interval, nil)
            return .success
        }
        bind(c.skipBackwardCommand) { [weak self] event in
            let interval = (event as? MPSkipIntervalCommandEvent)?.interval ?? 15
            self?.onCommand("skipBackward", interval, nil)
            return .success
        }
        bind(c.changePlaybackPositionCommand) { [weak self] event in
            guard let e = event as? MPChangePlaybackPositionCommandEvent else { return .commandFailed }
            self?.onCommand("seek", nil, e.positionTime * 1000.0)
            return .success
        }
    }

    /// Video, audiobooks and podcasts get timed skips. Music gets next/previous track.
    private func configureCommands(skipByTime: Bool) {
        let c = MPRemoteCommandCenter.shared()
        c.skipForwardCommand.isEnabled = skipByTime
        c.skipBackwardCommand.isEnabled = skipByTime
        c.nextTrackCommand.isEnabled = !skipByTime
        c.previousTrackCommand.isEnabled = !skipByTime
        c.changePlaybackPositionCommand.isEnabled = true
        c.playCommand.isEnabled = true
        c.pauseCommand.isEnabled = true
        c.togglePlayPauseCommand.isEnabled = true
    }

    private func loadArtwork(_ url: URL?) {
        guard url != currentArtworkUrl else { return }
        currentArtworkUrl = url
        currentArtwork = nil
        artworkTask?.cancel()
        guard let url else { return }
        artworkTask = URLSession.shared.dataTask(with: url) { [weak self] data, _, _ in
            guard let self, let data, let image = UIImage(data: data) else { return }
            let artwork = MPMediaItemArtwork(boundsSize: image.size) { _ in image }
            DispatchQueue.main.async {
                guard self.currentArtworkUrl == url else { return }
                self.currentArtwork = artwork
                var np = MPNowPlayingInfoCenter.default().nowPlayingInfo ?? [:]
                np[MPMediaItemPropertyArtwork] = artwork
                MPNowPlayingInfoCenter.default().nowPlayingInfo = np
            }
        }
        artworkTask?.resume()
    }

    @objc private func handleInterruption(_ note: Notification) {
        guard let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
              let type = AVAudioSession.InterruptionType(rawValue: raw)
        else { return }
        switch type {
        case .began:
            onCommand("pause", nil, nil)
        case .ended:
            let opts = (note.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt).map(AVAudioSession.InterruptionOptions.init)
            if opts?.contains(.shouldResume) == true { onCommand("play", nil, nil) }
        @unknown default:
            break
        }
    }
}
