#if canImport(CarPlay)
import CarPlay
import UIKit

#if canImport(PrismNativeCore)
import PrismNativeCore
#endif

/// Between the plugin and the CarPlay scene: the web layer pushes the session in, and picking
/// something in the car sends the queue back to the web player as a `playItems` remote command.
/// `play` is set only while the plugin (and so the web app) is loaded.
public enum PrismCarPlayBridge {
    nonisolated(unsafe) static var session: CarSession?
    nonisolated(unsafe) static var play: (([String: Any]) -> Void)?
    @MainActor static var stopNative: ((_ reportProgress: Bool) -> Void)?
}

/// CarPlay audio app: a tab per branch of the worker's car tree (Recent, Playlists, Albums,
/// Audiobooks, Podcasts, Downloads), list templates for folders, and the system Now Playing
/// template with an Up Next list.
///
/// With the app running, a pick plays in its web player (Now Playing reads what
/// `BackgroundAudioManager` publishes). With the app closed, the car's own session (linked by the
/// web layer, see `CarAccount`) browses, and `CarNativePlayer` plays the queue in AVPlayer.
///
/// Runs only with Apple's `com.apple.developer.carplay-audio` entitlement on the app ID; the
/// scene role is declared in the app's Info.plist under `CPTemplateApplicationSceneSessionRoleApplication`.
@objc(PrismCarPlaySceneDelegate)
public final class PrismCarPlaySceneDelegate: UIResponder, CPTemplateApplicationSceneDelegate, CPNowPlayingTemplateObserver {
    static let tabs: [(node: String, title: String, symbol: String)] = [
        ("recent", "Recent", "clock"),
        ("playlists", "Playlists", "music.note.list"),
        ("albums", "Albums", "square.stack"),
        ("audiobooks", "Audiobooks", "book"),
        ("podcasts", "Podcasts", "antenna.radiowaves.left.and.right"),
        ("downloads", "Downloads", "arrow.down.circle"),
    ]

    private var interfaceController: CPInterfaceController?
    /// The car's own session when one is linked; else whatever the running app pushed in.
    nonisolated private static let carSession: @Sendable () async throws -> CarSession? = {
        try await CarAccount.auth.session() ?? PrismCarPlayBridge.session
    }
    private let library = CarLibrary(client: CarBrowseClient(session: carSession))
    private lazy var native: CarNativePlayer = {
        let vaultDir = (try? OfflineVault.defaultDirectory())
            ?? FileManager.default.temporaryDirectory.appendingPathComponent("PrismOfflineVault")
        let vault = OfflineVault(directory: vaultDir)
        let loopback = LoopbackDecryptServer(vaultLookup: { vault.existingCopy(for: $0) })
        // Progress made with no signal is kept on the phone and sent once the worker answers again.
        let client = CarPlaybackClient(
            session: Self.carSession,
            loopback: loopback,
            owner: { await CarAccount.auth.linkKey() },
            progressQueue: ProgressQueue(store: FilePendingProgressStore.standard())
        )
        let player = CarNativePlayer(client: client)
        player.onError = { [weak self] message in self?.showError(message) }
        player.onChange = { [weak self] in self?.refreshUpNext() }
        return player
    }()
    private weak var upNext: CPListTemplate?

    public func templateApplicationScene(
        _ templateApplicationScene: CPTemplateApplicationScene,
        didConnect interfaceController: CPInterfaceController
    ) {
        self.interfaceController = interfaceController
        let lists = Self.tabs.map { tab -> CPListTemplate in
            let list = CPListTemplate(title: tab.title, sections: [])
            list.tabTitle = tab.title
            list.tabImage = UIImage(systemName: tab.symbol)
            list.emptyViewTitleVariants = ["Loading…"]
            load(list, node: tab.node)
            return list
        }
        interfaceController.setRootTemplate(CPTabBarTemplate(templates: lists), animated: false, completion: nil)
        native.replayProgress()
        let nowPlaying = CPNowPlayingTemplate.shared
        nowPlaying.add(self)
        nowPlaying.upNextTitle = "Up Next"
        PrismCarPlayBridge.stopNative = { [weak self] report in self?.native.stop(reportProgress: report) }
    }

    public func templateApplicationScene(
        _ templateApplicationScene: CPTemplateApplicationScene,
        didDisconnectInterfaceController interfaceController: CPInterfaceController
    ) {
        native.stop()
        PrismCarPlayBridge.stopNative = nil
        self.interfaceController = nil
        CPNowPlayingTemplate.shared.remove(self)
    }

    private func load(_ list: CPListTemplate, node: String) {
        Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                let children = try await library.children(of: node)
                list.updateSections([CPListSection(items: children.map(self.listItem))])
                list.emptyViewTitleVariants = ["Nothing here yet"]
            } catch {
                list.updateSections([])
                list.emptyViewTitleVariants = [error.localizedDescription]
            }
        }
    }

    @MainActor
    private func listItem(_ node: CarNode) -> CPListItem {
        let item = CPListItem(text: node.title, detailText: node.subtitle)
        item.accessoryType = node.browsable ? .disclosureIndicator : .none
        if node.playable, node.spokenWord, let p = node.progressMs, let d = node.durationMs, d > 0 {
            item.playbackProgress = CGFloat(min(1, Double(p) / Double(d)))
        }
        item.handler = { [weak self] _, completion in
            self?.select(node)
            completion()
        }
        loadArtwork(node, into: item)
        return item
    }

    private func select(_ node: CarNode) {
        if node.browsable {
            let list = CPListTemplate(title: node.title, sections: [])
            list.emptyViewTitleVariants = ["Loading…"]
            interfaceController?.pushTemplate(list, animated: true, completion: nil)
            load(list, node: node.id)
        } else if node.playable {
            Task { @MainActor [weak self] in
                guard let self else { return }
                let (found, start) = await library.queue(for: node.id)
                guard interfaceController != nil else { return }
                let queue = found.isEmpty ? [node] : found
                if let play = PrismCarPlayBridge.play {
                    native.stop()
                    play(CarPlayItems.payload(queue, start: start))
                } else {
                    native.play(queue, start: start, startPositionMs: nil)
                }
                CPNowPlayingTemplate.shared.isUpNextButtonEnabled = native.isActive && native.queue.count > 1
                interfaceController?.pushTemplate(CPNowPlayingTemplate.shared, animated: true, completion: nil)
            }
        }
    }

    // MARK: - Now Playing

    public func nowPlayingTemplateUpNextButtonTapped(_ nowPlayingTemplate: CPNowPlayingTemplate) {
        let list = CPListTemplate(title: "Up Next", sections: [])
        upNext = list
        refreshUpNext()
        interfaceController?.pushTemplate(list, animated: true, completion: nil)
    }

    public func nowPlayingTemplateAlbumArtistButtonTapped(_ nowPlayingTemplate: CPNowPlayingTemplate) {}

    /// The native queue, with the playing item marked; picking one plays it.
    private func refreshUpNext() {
        CPNowPlayingTemplate.shared.isUpNextButtonEnabled = native.isActive && native.queue.count > 1
        guard let list = upNext else { return }
        let items = native.queue.enumerated().map { i, node -> CPListItem in
            let item = CPListItem(text: node.title, detailText: node.subtitle)
            item.isPlaying = i == native.index
            item.handler = { [weak self] _, completion in
                self?.native.jump(to: i)
                completion()
            }
            return item
        }
        list.updateSections([CPListSection(items: items)])
    }

    private func showError(_ message: String) {
        let alert = CPAlertTemplate(titleVariants: [message], actions: [
            CPAlertAction(title: "OK", style: .cancel) { [weak self] _ in
                self?.interfaceController?.dismissTemplate(animated: true, completion: nil)
            },
        ])
        interfaceController?.presentTemplate(alert, animated: true, completion: nil)
    }

    private func loadArtwork(_ node: CarNode, into item: CPListItem) {
        Task {
            guard let session = try? await Self.carSession(),
                  let url = CarBrowseClient.artworkURL(node.artworkPath, session: session) else { return }
            URLSession.shared.dataTask(with: url) { data, _, _ in
                guard let data, let image = UIImage(data: data) else { return }
                DispatchQueue.main.async { item.setImage(image) }
            }.resume()
        }
    }
}
#endif
