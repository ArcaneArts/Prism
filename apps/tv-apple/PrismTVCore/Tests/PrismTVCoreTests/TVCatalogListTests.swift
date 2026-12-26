import Foundation
@testable import PrismTVCore
import XCTest

@MainActor
final class TVCatalogListTests: XCTestCase {
    private actor Library {
        private(set) var asked: [Int] = []
        private var failing: Bool
        private let count: Int
        init(count: Int, failing: Bool = false) {
            self.count = count
            self.failing = failing
        }

        func page(_ offset: Int, _ limit: Int) throws -> [TVMediaItemSummary] {
            asked.append(offset)
            if failing {
                failing = false
                throw URLError(.timedOut)
            }
            return (offset..<max(offset, min(offset + limit, count))).map(TVCatalogListTests.movie)
        }
    }

    private nonisolated static func movie(_ number: Int) -> TVMediaItemSummary {
        TVMediaItemSummary(
            id: "\(number)", libraryId: "library", itemKind: "movie", title: "Movie \(number)", subtitle: nil, year: nil,
            durationMs: nil, overview: nil, posterArtifactId: nil, backdropArtifactId: nil, seasonNumber: nil,
            episodeNumber: nil, progress: nil
        )
    }

    func testScrollingReachesTheLastTitleOnce() async throws {
        let library = Library(count: 95)
        let list = TVCatalogList(limit: 40) { try await library.page($0, $1) }
        await list.load()
        XCTAssertEqual(list.items.count, 40)
        // Coming back to the tab, and titles far from the end, ask for nothing.
        await list.load()
        await list.load(near: list.items[3])
        for _ in 0..<5 {
            let last = try XCTUnwrap(list.items.last)
            // Several of the last tiles appear at once.
            async let first: Void = list.load(near: last)
            async let second: Void = list.load(near: last)
            _ = await (first, second)
        }
        XCTAssertEqual(list.items.map(\.id), (0..<95).map(String.init))
        let asked = await library.asked
        XCTAssertEqual(asked, [0, 40, 80])
    }

    func testAFailedPageIsAskedForAgainAndClearStartsOver() async throws {
        let library = Library(count: 10, failing: true)
        let list = TVCatalogList(limit: 40) { try await library.page($0, $1) }
        await list.load()
        XCTAssertTrue(list.items.isEmpty)
        await list.load()
        XCTAssertEqual(list.items.count, 10)
        list.clear()
        XCTAssertTrue(list.items.isEmpty)
        await list.load()
        XCTAssertEqual(list.items.count, 10)
        let asked = await library.asked
        XCTAssertEqual(asked, [0, 0, 0])
    }
}
