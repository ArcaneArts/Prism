import AVFoundation
import Foundation

@MainActor
public final class CarAudioPlayer {
    public let player = AVPlayer()
    private(set) var source: CarSource?
    public var hasSource: Bool { source != nil }
    public var sourceOwner: String? { source?.ownerKey }
    public private(set) var wantsPlayback = false
    public var onPositioned: (() -> Void)?
    public var onEnd: (() -> Void)?
    public var onError: ((Error) -> Void)?

    private let client: CarPlaybackClient
    private var itemId: String?
    private var mediaFileId: String?
    private var generation = 0
    private var transition: Task<Void, Never>?
    private var statusObservation: NSKeyValueObservation?
    private var observers: [NSObjectProtocol] = []
    private var pendingPositionMs: Int64?

    public init(client: CarPlaybackClient) {
        self.client = client
    }

    public var positionMs: Int64 {
        if let pendingPositionMs { return pendingPositionMs }
        let seconds = player.currentTime().seconds
        let elapsed = seconds.isFinite ? max(0, Int64(seconds * 1000)) : 0
        return (source?.streamStartMs ?? 0) + elapsed
    }

    public var durationMs: Int64? {
        guard let source else { return nil }
        if source.isConverted { return source.durationMs }
        guard let seconds = player.currentItem?.duration.seconds, seconds.isFinite, seconds > 0 else {
            return source.durationMs
        }
        return Int64(seconds * 1000)
    }

    public func load(itemId: String, startPositionMs: Int64?) {
        self.itemId = itemId
        mediaFileId = nil
        wantsPlayback = true
        replace(at: startPositionMs)
    }

    public func setPlaying(_ playing: Bool) {
        wantsPlayback = playing
        if playing && pendingPositionMs == nil { player.play() } else { player.pause() }
    }

    public func seek(to positionMs: Int64) {
        guard itemId != nil else { return }
        let target = max(0, min(positionMs, durationMs ?? Int64.max))
        guard let source, let item = player.currentItem, item.status == .readyToPlay else {
            replace(at: target)
            return
        }
        let relative = CMTime(value: target - source.streamStartMs, timescale: 1000)
        if source.isConverted && !item.seekableTimeRanges.contains(where: { $0.timeRangeValue.containsTime(relative) }) {
            replace(at: target)
        } else {
            position(item, at: relative, absoluteMs: target)
        }
    }

    @discardableResult
    public func stop() -> Task<Void, Never> {
        itemId = nil
        mediaFileId = nil
        wantsPlayback = false
        return replace(at: nil)
    }

    @discardableResult
    private func replace(at start: Int64?) -> Task<Void, Never> {
        generation += 1
        statusObservation = nil
        observers.forEach(NotificationCenter.default.removeObserver)
        observers.removeAll()
        player.pause()
        player.replaceCurrentItem(with: nil)
        pendingPositionMs = start
        let old = source
        source = nil
        let task = Task { [weak self, generation, transition, client, mediaFileId] in
            await transition?.value
            if let old { await client.close(old) }
            guard self?.generation == generation, let itemId = self?.itemId else { return }
            do {
                let opened = try await client.open(itemId: itemId, startPositionMs: start, mediaFileId: mediaFileId)
                guard let self, generation == self.generation else {
                    await client.close(opened)
                    return
                }
                self.install(opened, start: start)
            } catch {
                guard let self, generation == self.generation else { return }
                self.fail(error)
            }
        }
        transition = task
        return task
    }

    private func install(_ opened: CarSource, start: Int64?) {
        source = opened
        mediaFileId = opened.mediaFileId
        let item = AVPlayerItem(url: opened.url)
        let offset = opened.streamStartMs
        let absolute = max(offset, min(start ?? 0, opened.durationMs ?? Int64.max))
        pendingPositionMs = absolute
        statusObservation = item.observe(\.status, options: [.new]) { [weak self, generation] item, _ in
            Task { @MainActor in
                guard let self, self.player.currentItem === item else { return }
                if item.status == .failed {
                    self.fail(CarPlaybackError.cannotPlay)
                } else if item.status == .readyToPlay, self.generation == generation {
                    let time = CMTime(value: absolute - offset, timescale: 1000)
                    self.position(item, at: time, absoluteMs: absolute)
                }
            }
        }
        for name in [Notification.Name.AVPlayerItemDidPlayToEndTime, .AVPlayerItemFailedToPlayToEndTime] {
            observers.append(NotificationCenter.default.addObserver(forName: name, object: item, queue: .main) { [weak self] event in
                MainActor.assumeIsolated {
                    guard let self, self.player.currentItem === item else { return }
                    if event.name == .AVPlayerItemFailedToPlayToEndTime {
                        self.fail(CarPlaybackError.cannotPlay)
                    } else {
                        self.onEnd?()
                        if self.player.currentItem === item { self.stop() }
                    }
                }
            })
        }
        player.replaceCurrentItem(with: item)
    }

    private func position(_ item: AVPlayerItem, at time: CMTime, absoluteMs: Int64) {
        generation += 1
        pendingPositionMs = absoluteMs
        player.seek(to: time, toleranceBefore: .zero, toleranceAfter: .zero) { [weak self, generation] finished in
            Task { @MainActor in
                guard let self, self.generation == generation, self.player.currentItem === item else { return }
                guard finished else { return self.fail(CarPlaybackError.cannotPlay) }
                self.pendingPositionMs = nil
                if self.wantsPlayback { self.player.play() }
                self.onPositioned?()
            }
        }
    }

    private func fail(_ error: Error) {
        stop()
        onError?(error)
    }
}
