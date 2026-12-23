import AVKit
import PrismTVCore
import SwiftUI

struct PlayerScreen: View {
    let target: PlayTarget
    let onStopped: () async -> Void
    @Environment(\.dismiss) private var dismiss
    @StateObject private var playback: TVPlayback

    init(target: PlayTarget, store: PrismTVStore, onStopped: @escaping () async -> Void) {
        self.target = target
        self.onStopped = onStopped
        _playback = StateObject(wrappedValue: TVPlayback(client: store.client, loopback: store.loopback, itemId: target.id))
    }

    var body: some View {
        ZStack(alignment: .bottomTrailing) {
            if playback.ready {
                AVPlayerControllerRepresentable(player: playback.player)
                    .ignoresSafeArea()
            } else if let errorMessage = playback.errorMessage {
                VStack(spacing: 24) {
                    Text("Playback Error")
                        .font(.title2.bold())
                    Text(errorMessage)
                        .foregroundStyle(.secondary)
                    Button("Close") { dismiss() }
                }
            } else {
                ProgressView("Starting \(target.title)…")
            }

            if let marker = playback.activeSkip {
                Button(marker.buttonLabel) { Task { await playback.skip() } }
                    .padding(.trailing, 80)
                    .padding(.bottom, 90)
            }
        }
        .task { await playback.start(at: target.startMs) }
        .onDisappear {
            let closing = playback.stop()
            Task {
                await closing.value
                await onStopped()
            }
        }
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
