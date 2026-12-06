import AVKit
import PrismTVCore
import SwiftUI

struct PlayerScreen: View {
    let target: PlayTarget
    @ObservedObject var store: PrismTVStore
    let onDismiss: () -> Void

    @State private var player: AVPlayer?
    @State private var markers: [TVMarker] = []
    @State private var activeSkip: TVMarker?
    @State private var durationMs: Int64 = 0
    @State private var errorMessage: String?
    @State private var timeObserver: Any?

    var body: some View {
        ZStack(alignment: .bottomTrailing) {
            if let player {
                AVPlayerControllerRepresentable(player: player)
                    .ignoresSafeArea()
            } else if let errorMessage {
                VStack(spacing: 24) {
                    Text("Playback Error")
                        .font(.title2.bold())
                    Text(errorMessage)
                        .foregroundStyle(.secondary)
                    Button("Close", action: onDismiss)
                }
            } else {
                ProgressView("Starting \(target.title)…")
            }

            if let marker = activeSkip, let player {
                Button(marker.buttonLabel) {
                    let targetTime = CMTime(value: marker.endMs, timescale: 1000)
                    player.seek(to: targetTime, toleranceBefore: .zero, toleranceAfter: .zero)
                    activeSkip = nil
                }
                .padding(.trailing, 80)
                .padding(.bottom, 90)
            }
        }
        .task {
            await bootPlayback()
        }
        .onDisappear {
            cleanup()
        }
    }

    private func bootPlayback() async {
        do {
            let session = try await store.client.createPlaybackSession(
                itemId: target.id,
                startPositionMs: target.startMs > 0 ? target.startMs : nil
            )
            markers = session.markers
            durationMs = session.durationMs ?? 0

            let streamURL = try await PrismTVPlaybackResolver.resolvePlayableURL(
                session: session,
                baseURL: store.client.baseURL,
                accessToken: store.client.accessToken,
                loopback: store.loopback
            )
            let avPlayer = AVPlayer(url: streamURL)
            if target.startMs > 0 {
                let start = CMTime(value: target.startMs, timescale: 1000)
                await avPlayer.seek(to: start, toleranceBefore: .zero, toleranceAfter: .zero)
            }

            var lastSentSec: Double = -10
            let itemId = target.id
            let client = store.client
            let loadedMarkers = session.markers
            let fallbackDuration = session.durationMs ?? 0

            let observer = avPlayer.addPeriodicTimeObserver(
                forInterval: CMTime(value: 500, timescale: 1000),
                queue: .main
            ) { time in
                let sec = CMTimeGetSeconds(time)
                guard sec.isFinite, sec >= 0 else { return }
                let posMs = Int64(sec * 1000)
                activeSkip = PrismTVPlaybackResolver.activeSkipMarker(markers: loadedMarkers, positionMs: posMs)

                if abs(sec - lastSentSec) >= 5.0 {
                    lastSentSec = sec
                    let itemDurSec = CMTimeGetSeconds(avPlayer.currentItem?.duration ?? .indefinite)
                    let durMs = itemDurSec.isFinite && itemDurSec > 0 ? Int64(itemDurSec * 1000) : fallbackDuration
                    Task {
                        try? await client.updateProgress(itemId: itemId, positionMs: posMs, durationMs: durMs)
                    }
                }
            }
            self.timeObserver = observer
            self.player = avPlayer
            avPlayer.play()
        } catch {
            self.errorMessage = error.localizedDescription
        }
    }

    private func cleanup() {
        if let player, let timeObserver {
            player.removeTimeObserver(timeObserver)
        }
        timeObserver = nil
        player?.pause()
        player = nil
    }
}

struct AVPlayerControllerRepresentable: UIViewControllerRepresentable {
    let player: AVPlayer

    func makeUIViewController(context: Context) -> AVPlayerViewController {
        let controller = AVPlayerViewController()
        controller.player = player
        return controller
    }

    func updateUIViewController(_ uiViewController: AVPlayerViewController, context: Context) {
        if uiViewController.player !== player {
            uiViewController.player = player
        }
    }
}
