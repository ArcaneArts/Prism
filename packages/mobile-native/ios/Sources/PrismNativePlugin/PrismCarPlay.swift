#if canImport(CarPlay)
import CarPlay
import UIKit

#if canImport(PrismNativeCore)
import PrismNativeCore
#endif

/// Between the plugin and the CarPlay scene: the web layer pushes the session in, and picking
/// something in the car sends the queue back to the web player as a `playItems` remote command.
public enum PrismCarPlayBridge {
    nonisolated(unsafe) static var session: CarSession?
    nonisolated(unsafe) static var play: (([String: Any]) -> Void)?
}

/// CarPlay audio app: a tab per branch of the worker's car tree (Recent, Playlists, Albums,
/// Audiobooks, Podcasts, Downloads), list templates for folders, and the system Now Playing
/// template, which reads the `MPNowPlayingInfoCenter` state `BackgroundAudioManager` keeps.
///
/// Runs only with Apple's `com.apple.developer.carplay-audio` entitlement on the app ID; the
/// scene role is declared in the app's Info.plist under `CPTemplateApplicationSceneSessionRoleApplication`.
@objc(PrismCarPlaySceneDelegate)
public final class PrismCarPlaySceneDelegate: UIResponder, CPTemplateApplicationSceneDelegate {
    static let tabs: [(node: String, title: String, symbol: String)] = [
        ("recent", "Recent", "clock"),
        ("playlists", "Playlists", "music.note.list"),
        ("albums", "Albums", "square.stack"),
        ("audiobooks", "Audiobooks", "book"),
        ("podcasts", "Podcasts", "antenna.radiowaves.left.and.right"),
        ("downloads", "Downloads", "arrow.down.circle"),
    ]

    private var interfaceController: CPInterfaceController?
    private let library = CarLibrary(client: CarBrowseClient(session: { PrismCarPlayBridge.session }))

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
    }

    public func templateApplicationScene(
        _ templateApplicationScene: CPTemplateApplicationScene,
        didDisconnectInterfaceController interfaceController: CPInterfaceController
    ) {
        self.interfaceController = nil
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
        if node.playable, let p = node.progressMs, let d = node.durationMs, d > 0 {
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
                let (queue, start) = await library.queue(for: node.id)
                PrismCarPlayBridge.play?(CarPlayItems.payload(queue.isEmpty ? [node] : queue, start: start))
                interfaceController?.pushTemplate(CPNowPlayingTemplate.shared, animated: true, completion: nil)
            }
        }
    }

    private func loadArtwork(_ node: CarNode, into item: CPListItem) {
        guard let session = PrismCarPlayBridge.session,
              let url = CarBrowseClient.artworkURL(node.artworkPath, session: session) else { return }
        URLSession.shared.dataTask(with: url) { data, _, _ in
            guard let data, let image = UIImage(data: data) else { return }
            DispatchQueue.main.async { item.setImage(image) }
        }.resume()
    }
}
#endif
