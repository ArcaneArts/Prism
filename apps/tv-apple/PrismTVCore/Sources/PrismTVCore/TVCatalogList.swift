import Combine
import Foundation

/// Every movie or show for a grid, fetched a page at a time as it scrolls. Home's shelves hold
/// only the newest.
@MainActor
public final class TVCatalogList: ObservableObject {
    public typealias Page = @Sendable (_ offset: Int, _ limit: Int) async throws -> [TVMediaItemSummary]

    @Published public private(set) var items: [TVMediaItemSummary] = []
    private let limit: Int
    private let fetch: Page
    private var offset = 0
    private var ended = false
    private var loading: Task<[TVMediaItemSummary], Error>?

    public init(limit: Int = 120, fetch: @escaping Page) {
        self.limit = limit
        self.fetch = fetch
    }

    /// Fetches the next page when `item` is among the last ones shown, or the first page for `nil`.
    /// A failed page is asked for again the next time one of them appears.
    public func load(near item: TVMediaItemSummary? = nil) async {
        if let item {
            guard items.suffix(limit / 4).contains(where: { $0.id == item.id }) else { return }
        } else if !items.isEmpty {
            return
        }
        guard !ended, loading == nil else { return }
        let task = Task { [fetch, offset, limit] in try await fetch(offset, limit) }
        loading = task
        let page = try? await task.value
        // Cleared meanwhile, for another login or a refresh.
        guard loading == task else { return }
        loading = nil
        guard let page else { return }
        offset += page.count
        ended = page.count < limit
        // A title added meanwhile moves the rest along by one.
        let shown = Set(items.map(\.id))
        items += page.filter { !shown.contains($0.id) }
    }

    /// Starts over from the first page.
    public func clear() {
        loading?.cancel()
        loading = nil
        items = []
        offset = 0
        ended = false
    }
}
