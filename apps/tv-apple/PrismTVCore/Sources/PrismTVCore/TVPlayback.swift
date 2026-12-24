import AVFoundation
import Combine
import PrismNativeCore

/// One presentation of the TV player. AVPlayer uses time within its playlist,
/// while Prism stores progress and skip markers relative to the original file.
@MainActor
public final class TVPlayback: ObservableObject {
    public let player = AVPlayer()
    @Published public private(set) var ready = false
    @Published public private(set) var activeSkip: TVMarker?
    @Published public private(set) var errorMessage: String?

    private let client: PrismTVClient
    private let loopback: LoopbackDecryptServer
    private let itemId: String
    private(set) var session: TVPlaybackSession?
    private var loopbackURL: URL?
    private var status: NSKeyValueObservation?
    private var observers: [NSObjectProtocol] = []
    private var transport: NSKeyValueObservation?
    private var pausedSince: Date?
    private var lastPositionMs: Int64 = 0
    private var resuming = false
    private var clock: Any?
    private var lastSavedMs: Int64?
    private var closed = false
    private var skipping = false

    public init(client: PrismTVClient, loopback: LoopbackDecryptServer, itemId: String) {
        self.client = client.playbackClient()
        self.loopback = loopback
        self.itemId = itemId
    }

    private var offsetMs: Int64 { max(0, session?.streamStartMs ?? 0) }

    private func playerTime(_ positionMs: Int64) -> CMTime {
        CMTime(value: max(0, positionMs - offsetMs), timescale: 1000)
    }

    var positionMs: Int64? {
        let time = player.currentTime()
        guard time.isNumeric, time.seconds >= 0 else { return nil }
        return offsetMs + time.convertScale(1000, method: .roundHalfAwayFromZero).value
    }

    private var durationMs: Int64 {
        if let duration = session?.durationMs, duration > 0 { return duration }
        guard let time = player.currentItem?.duration, time.isNumeric, time.seconds > 0 else { return 0 }
        return offsetMs + time.convertScale(1000, method: .roundHalfAwayFromZero).value
    }

    public func start(at startMs: Int64) async {
        await open(at: startMs, mediaFileId: nil, autoplay: true)
    }

    private func open(at startMs: Int64, mediaFileId: String?, autoplay: Bool) async {
        guard !closed, !Task.isCancelled else { return }
        do {
            // Keep the reply even when SwiftUI cancels the view task. We need its
            // session ID to release a conversion that finished opening after exit.
            let opened = try await Task { [client, itemId] in
                try await client.createPlaybackSession(
                    itemId: itemId, mediaFileId: mediaFileId, startPositionMs: startMs > 0 ? startMs : nil
                )
            }.value
            session = opened
            guard !closed, !Task.isCancelled else {
                await stop().value
                return
            }
            let url = try await PrismTVPlaybackResolver.resolvePlayableURL(
                session: opened, baseURL: client.baseURL, accessToken: client.accessToken, loopback: loopback
            )
            if opened.delivery == "s3_direct", opened.decryption != nil { loopbackURL = url }
            guard !closed, !Task.isCancelled else {
                await stop().value
                return
            }
            let item = AVPlayerItem(url: url)
            if opened.delivery == "worker_hls", let duration = opened.durationMs, duration > offsetMs {
                // A conversion is an EVENT playlist until FFmpeg finishes. Keep the
                // initial live position at the start even if AVPlayer buffers first.
                item.configuredTimeOffsetFromLive = CMTime(value: duration - offsetMs, timescale: 1000)
            }
            status = item.observe(\.status, options: [.new]) { [weak self] item, _ in
                Task { @MainActor in
                    guard let self, self.player.currentItem === item else { return }
                    if item.status == .failed {
                        self.fail()
                    } else if item.status == .readyToPlay {
                        await self.position(item, at: startMs, autoplay: autoplay)
                    }
                }
            }
            observers = [
                NotificationCenter.default.addObserver(
                    forName: .AVPlayerItemFailedToPlayToEndTime, object: item, queue: .main
                ) { [weak self] _ in
                    MainActor.assumeIsolated { self?.fail() }
                },
                // A missing segment only stalls the player. It never reports an error.
                NotificationCenter.default.addObserver(
                    forName: .AVPlayerItemPlaybackStalled, object: item, queue: .main
                ) { [weak self] _ in
                    MainActor.assumeIsolated { _ = Task { await self?.resumeIfCleared() } }
                },
            ]
            // After a long pause AVPlayer plays what it has buffered before it misses the rest.
            transport = player.observe(\.timeControlStatus, options: [.new]) { [weak self] _, _ in
                Task { @MainActor in self?.transportChanged() }
            }
            player.replaceCurrentItem(with: item)
        } catch {
            guard !closed else { return }
            errorMessage = error.localizedDescription
            stop()
        }
    }

    private func position(_ item: AVPlayerItem, at startMs: Int64, autoplay: Bool) async {
        // Anchor even a zero offset: a growing HLS playlist can otherwise start near its live edge.
        let finished = await player.seek(to: playerTime(startMs), toleranceBefore: .zero, toleranceAfter: .zero)
        guard player.currentItem === item else { return }
        guard finished else { fail(); return }
        ready = true
        clock = player.addPeriodicTimeObserver(forInterval: CMTime(value: 1, timescale: 2), queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.tick() }
        }
        tick()
        if autoplay { player.play() }
    }

    public func skip() async {
        guard let marker = activeSkip, let session, !skipping else { return }
        skipping = true
        activeSkip = nil
        let playing = player.rate != 0
        let target = playerTime(marker.endMs)
        let finished = await player.seek(to: target, toleranceBefore: .zero, toleranceAfter: .zero)
        skipping = false
        guard !closed else { return }
        // A growing playlist can reject a seek or clamp it to its current end.
        // Release the old slot before requesting the missing time from the same cut.
        let inRange = player.currentItem?.seekableTimeRanges.contains { $0.timeRangeValue.containsTime(target) } == true
        if session.delivery == "worker_hls", finished || !inRange,
           let positionMs, abs(positionMs - marker.endMs) > 250 {
            await release(saveProgress: false).value
            await open(at: marker.endMs, mediaFileId: session.mediaFileId, autoplay: playing)
        } else {
            tick()
        }
    }

    private func tick() {
        guard ready, !skipping, let session, let positionMs else { return }
        let marker = PrismTVPlaybackResolver.activeSkipMarker(markers: session.markers, positionMs: positionMs)
        if marker != activeSkip { activeSkip = marker }
        lastPositionMs = positionMs
        if let lastSavedMs, abs(lastSavedMs - positionMs) < 5_000 { return }
        lastSavedMs = positionMs
        let now = Date()
        Task { [client, itemId, durationMs] in
            try? await client.updateProgress(itemId: itemId, positionMs: positionMs, durationMs: durationMs, at: now)
        }
    }

    private func fail() {
        Task {
            if await resumeIfCleared() { return }
            guard !closed, !resuming else { return }
            errorMessage = "The video couldn't be played. Close the player and try again."
            stop()
        }
    }

    private func transportChanged() {
        if player.timeControlStatus == .paused {
            pausedSince = pausedSince ?? Date()
        } else if let since = pausedSince {
            pausedSince = nil
            // The worker keeps an unread conversion for at least a minute.
            if Date().timeIntervalSince(since) > 50 { Task { await resumeIfCleared() } }
        }
    }

    /// Continues in a new conversion if the worker cleared this one during a long pause (410) or
    /// no longer knows it after a restart (401). One that somebody stopped (404) stays stopped.
    @discardableResult
    private func resumeIfCleared() async -> Bool {
        guard !closed, !resuming, let current = session, current.delivery == "worker_hls",
              let path = current.nativeHlsUrl else { return false }
        resuming = true
        defer { resuming = false }
        let status = await client.conversionStatus(path)
        guard status == 410 || status == 401, !closed, session?.sessionId == current.sessionId else { return false }
        let position = lastPositionMs
        await release(saveProgress: false).value
        await open(at: position, mediaFileId: current.mediaFileId, autoplay: true)
        return true
    }

    @discardableResult
    public func stop() -> Task<Void, Never> {
        closed = true
        return release(saveProgress: true)
    }

    private func release(saveProgress: Bool) -> Task<Void, Never> {
        status = nil
        observers.forEach(NotificationCenter.default.removeObserver)
        observers = []
        transport = nil
        pausedSince = nil
        if let clock { player.removeTimeObserver(clock) }
        clock = nil
        player.pause()
        let finalPosition = saveProgress && ready && !skipping ? positionMs : nil
        lastSavedMs = nil
        let duration = durationMs
        let now = Date()
        ready = false
        activeSkip = nil
        player.replaceCurrentItem(with: nil)
        if let loopbackURL { loopback.unregister(loopbackURL) }
        loopbackURL = nil
        let opened = session
        session = nil
        return Task { [client, itemId] in
            if let opened, opened.delivery == "worker_hls" {
                try? await client.stopConversion(opened.sessionId)
            }
            if let finalPosition {
                try? await client.updateProgress(itemId: itemId, positionMs: finalPosition, durationMs: duration, at: now)
            }
        }
    }
}
