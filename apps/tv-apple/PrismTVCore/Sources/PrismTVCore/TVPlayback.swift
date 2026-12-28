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
    private var streamURL: URL?
    private var loopbackURL: URL?
    private var status: NSKeyValueObservation?
    private var observers: [NSObjectProtocol] = []
    private var transport: NSKeyValueObservation?
    /// Since when the viewer has the film paused.
    private var pausedSince: Date?
    private var lastPositionMs: Int64 = 0
    /// The current item ended with an error, so only reopening continues it.
    private var failed = false
    private var recovery: Task<Void, Never>?
    /// Where a broken stream was last reopened.
    private var reopenedMs: Int64?
    /// How long to ask a worker that doesn't answer.
    var patience: Duration = .seconds(60)
    /// How long a file may wait without loading anything from a worker that does answer.
    var silence: Duration = .seconds(10)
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
            lastPositionMs = startMs
            pausedSince = autoplay ? nil : Date()
            guard !closed, !Task.isCancelled else {
                await stop().value
                return
            }
            let url = try await PrismTVPlaybackResolver.resolvePlayableURL(
                session: opened, baseURL: client.baseURL, accessToken: client.accessToken, loopback: loopback
            )
            streamURL = url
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
                // After a seek into a growing remux, AVPlayer can wait for the entire
                // film. Ask for six seconds ahead and let it judge when to play.
                if startMs > 0 { item.preferredForwardBufferDuration = 6 }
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
                    MainActor.assumeIsolated { self?.recover() }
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
        failed = true
        recover()
    }

    private func transportChanged() {
        guard let item = player.currentItem else { return }
        switch player.timeControlStatus {
        case .paused:
            // A failure pauses the player too, right after reporting it, but the viewer didn't.
            if !failed, item.status != .failed { pausedSince = pausedSince ?? Date() }
        case .waitingToPlayAtSpecifiedRate where !isConversion:
            pausedSince = nil
            recover()
        default:
            let since = pausedSince
            pausedSince = nil
            // The worker keeps an unread conversion for at least a minute.
            if isConversion, let since, Date().timeIntervalSince(since) > 50 { recover() }
        }
    }

    private var isConversion: Bool { session?.delivery == "worker_hls" }

    /// Finds out why the stream stopped, then continues it or says that it can't be played. One
    /// check runs at a time: a failure that arrives during it is settled by its answer.
    private func recover() {
        guard !closed, recovery == nil else { return }
        recovery = Task {
            repeat {
                if let session {
                    if isConversion { await checkConversion(session) } else { await checkFile(session) }
                } else {
                    failed = false
                }
            } while failed && !closed
            recovery = nil
        }
    }

    private func isCurrent(_ checked: TVPlaybackSession) -> Bool {
        !closed && session?.sessionId == checked.sessionId
    }

    /// Continues in a new conversion if the worker cleared this one during a long pause (410) or
    /// no longer knows it after a restart (401). One that somebody stopped (404) stays stopped.
    private func checkConversion(_ current: TVPlaybackSession) async {
        let began = ContinuousClock.now
        while true {
            let status = await client.conversionStatus(current.nativeHlsUrl ?? "")
            guard isCurrent(current) else { return }
            if status == 410 || status == 401 { return await reopen(current) }
            // AVPlayer keeps asking for a playlist by itself, and reports when it gives up.
            guard failed else { return }
            if status == 404 { return giveUp() }
            if let status, status < 500 { return await reopenOnce(current) }
            if ContinuousClock.now - began > patience { return giveUp() }
            try? await Task.sleep(for: .seconds(1))
        }
    }

    /// AVPlayer asks for the rest of a lost file once more, then waits forever without an error.
    /// Reopen it when its server is back or refuses the old link.
    private func checkFile(_ current: TVPlaybackSession) async {
        guard let url = streamURL else { return giveUp() }
        let clock = ContinuousClock()
        let began = clock.now
        var loaded = loadedSeconds, loadedAt = began, lost = false
        while true {
            // Most waits are only buffering and end by themselves.
            if !failed || lost { try? await Task.sleep(for: .seconds(1)) }
            guard isCurrent(current), failed || waiting else { return }
            let status = await client.fileStatus(url)
            guard isCurrent(current), failed || waiting else { return }
            guard let status, status < 500 else {
                if clock.now - began > patience { return giveUp() }
                lost = true
                continue
            }
            if loadedSeconds != loaded { (loaded, loadedAt) = (loadedSeconds, clock.now) }
            guard failed || lost || status >= 400 || clock.now - loadedAt > silence else { continue }
            return await reopenOnce(current)
        }
    }

    private var waiting: Bool { player.timeControlStatus == .waitingToPlayAtSpecifiedRate }

    private var loadedSeconds: Double {
        player.currentItem?.loadedTimeRanges.reduce(0) { $0 + $1.timeRangeValue.duration.seconds } ?? 0
    }

    /// Reopening where that has already failed would only repeat it.
    private func reopenOnce(_ current: TVPlaybackSession) async {
        if let reopenedMs, abs(lastPositionMs - reopenedMs) < 1_000 { return giveUp() }
        reopenedMs = lastPositionMs
        await reopen(current)
    }

    private func reopen(_ current: TVPlaybackSession) async {
        let position = lastPositionMs
        let paused = pausedSince != nil
        await release(saveProgress: false).value
        await open(at: position, mediaFileId: current.mediaFileId, autoplay: !paused)
    }

    private func giveUp() {
        errorMessage = "The video couldn't be played. Close the player and try again."
        stop()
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
        failed = false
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
        streamURL = nil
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
