import Foundation
@testable import PrismNativeCore
import XCTest

/// Answers `/api/v1/car/browse` from a table, recording each request's node, device and token.
final class StubCarProtocol: URLProtocol {
    nonisolated(unsafe) static var pages: [String: String] = [:]
    nonisolated(unsafe) static var requests: [(node: String, device: String?, auth: String?)] = []
    nonisolated(unsafe) static var status = 200

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let comps = URLComponents(url: request.url!, resolvingAgainstBaseURL: false)!
        let node = comps.queryItems?.first { $0.name == "node" }?.value ?? "root"
        let device = comps.queryItems?.first { $0.name == "device_id" }?.value
        let auth = request.value(forHTTPHeaderField: "Authorization")
        Self.requests.append((node, device, auth))
        let (code, body): (Int, String)
        if auth != "Bearer tok-1" {
            (code, body) = (401, #"{"code":"unauthorized","message":"no"}"#)
        } else if Self.status != 200 {
            (code, body) = (Self.status, #"{"code":"x","message":"Prism is restarting"}"#)
        } else if let page = Self.pages[node == "downloads" ? "downloads|\(device ?? "")" : node] {
            (code, body) = (200, page)
        } else {
            (code, body) = (404, #"{"code":"not_found","message":"no car node"}"#)
        }
        let resp = HTTPURLResponse(url: request.url!, statusCode: code, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: resp, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

final class CarBrowseTests: XCTestCase {
    let base = URL(string: "http://192.168.1.4:8420/")!

    override func setUp() {
        StubCarProtocol.requests = []
        StubCarProtocol.status = 200
        func leaf(_ id: String, _ title: String, kind: String = "track", progress: Int? = nil) -> String {
            #"{"id":"\#(id)","title":"\#(title)","subtitle":"Solar Winds","artwork_url":null,"browsable":false,"playable":true,"item_id":"\#(id)","item_kind":"\#(kind)","duration_ms":180000,"progress_ms":\#(progress.map(String.init) ?? "null")}"#
        }
        func folder(_ id: String, _ title: String, art: String? = nil) -> String {
            #"{"id":"\#(id)","title":"\#(title)","subtitle":null,"artwork_url":\#(art.map { "\"\($0)\"" } ?? "null"),"browsable":true,"playable":false,"item_id":null,"duration_ms":null,"progress_ms":null}"#
        }
        func page(_ node: String, _ title: String, _ children: [String]) -> String {
            #"{"node":"\#(node)","title":"\#(title)","children":[\#(children.joined(separator: ","))]}"#
        }
        StubCarProtocol.pages = [
            "root": page("root", "Prism", ["recent", "playlists", "albums", "audiobooks", "podcasts", "downloads"].map { folder($0, $0.capitalized) }),
            "albums": page("albums", "Albums", [folder("album:a1", "Apogee", art: "/api/v1/artifacts/art-1")]),
            "album:a1": page("album:a1", "Apogee", [leaf("t1", "Orbit A"), leaf("t2", "Orbit B", progress: 60000), leaf("t3", "Orbit C")]),
            "podcast:Daily Prism: Live+": page("podcast:Daily Prism: Live+", "Daily Prism: Live+", [leaf("e1", "Daily 2", kind: "podcast_episode")]),
            "downloads|car-phone": page("downloads", "Downloads", [leaf("t3", "Orbit C")]),
            "downloads|": page("downloads", "Downloads", []),
        ]
    }

    func client(token: String = "tok-1", device: String? = "car-phone") -> CarBrowseClient {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [StubCarProtocol.self]
        let s = CarSession(baseURL: base, accessToken: token, deviceId: device)
        return CarBrowseClient(session: { s }, urlSession: URLSession(configuration: config))
    }

    func testRootHasTheSixBranchesInOrder() async throws {
        let root = try await client().browse(CarBrowseClient.root)
        XCTAssertEqual(root.children.map(\.id), ["recent", "playlists", "albums", "audiobooks", "podcasts", "downloads"])
        XCTAssertTrue(root.children.allSatisfy { $0.browsable && !$0.playable })
        XCTAssertEqual(StubCarProtocol.requests.last?.auth, "Bearer tok-1")
    }

    func testAlbumTracksAndTokenScopedArtwork() async throws {
        let apogee = try await client().browse("albums").children[0]
        let session = CarSession(baseURL: base, accessToken: "tok-1", deviceId: nil)
        XCTAssertEqual(CarBrowseClient.artworkURL(apogee.artworkPath, session: session)?.absoluteString,
                       "http://192.168.1.4:8420/api/v1/artifacts/art-1?token=tok-1")
        let tracks = try await client().browse(apogee.id).children
        XCTAssertEqual(tracks.map(\.title), ["Orbit A", "Orbit B", "Orbit C"])
        XCTAssertEqual(tracks[1].progressMs, 60000)
        XCTAssertEqual(tracks[1].itemKind, "track")
        XCTAssertNil(tracks[0].progressMs)
    }

    func testShowNamesWithColonsAndPlusSurvive() async throws {
        let eps = try await client().browse("podcast:Daily Prism: Live+")
        XCTAssertEqual(eps.children.map(\.title), ["Daily 2"])
        XCTAssertEqual(StubCarProtocol.requests.last?.node, "podcast:Daily Prism: Live+")
    }

    func testDownloadsCarryTheDeviceIdAndOnlyThere() async throws {
        let dl = try await client().browse(CarBrowseClient.downloads)
        XCTAssertEqual(dl.children.map(\.title), ["Orbit C"])
        XCTAssertEqual(StubCarProtocol.requests.last?.device, "car-phone")
        _ = try await client().browse("albums")
        XCTAssertNil(StubCarProtocol.requests.last?.device)
        let none = try await client(device: nil).browse(CarBrowseClient.downloads)
        XCTAssertTrue(none.children.isEmpty)
    }

    func testSignedOutStaleTokenAndServerErrors() async {
        do {
            _ = try await CarBrowseClient(session: { nil }).browse("root")
            XCTFail("expected notSignedIn")
        } catch {
            XCTAssertEqual(error as? CarBrowseError, .notSignedIn)
        }
        XCTAssertTrue(StubCarProtocol.requests.isEmpty)
        do {
            _ = try await client(token: "stale").browse("root")
            XCTFail("expected notSignedIn on 401")
        } catch {
            XCTAssertEqual(error as? CarBrowseError, .notSignedIn)
        }
        StubCarProtocol.status = 503
        do {
            _ = try await client().browse("root")
            XCTFail("expected http error")
        } catch {
            XCTAssertEqual(error as? CarBrowseError, .http(status: 503, message: "Prism is restarting"))
        }
    }

    func testQueueStartsAtThePickedTrackAndPayloadResumes() async throws {
        let lib = CarLibrary(client: client())
        _ = try await lib.children(of: "albums")
        _ = try await lib.children(of: "album:a1")
        let (queue, start) = await lib.queue(for: "t2")
        XCTAssertEqual(queue.map(\.title), ["Orbit A", "Orbit B", "Orbit C"])
        XCTAssertEqual(start, 1)
        let folderQueue = await lib.queue(for: "album:a1")
        XCTAssertTrue(folderQueue.items.isEmpty)

        let payload = CarPlayItems.payload(queue, start: start)
        XCTAssertEqual(payload["action"] as? String, "playItems")
        XCTAssertEqual(payload["startIndex"] as? Int, 1)
        let items = payload["items"] as! [[String: Any]]
        XCTAssertEqual(items.map { $0["id"] as? String }, ["t1", "t2", "t3"])
        XCTAssertEqual(items[1]["startPositionMs"] as? Int64, 60000)
        XCTAssertNil(items[0]["startPositionMs"])
        XCTAssertEqual(items[1]["itemKind"] as? String, "track")
        let explicit = CarPlayItems.payload(queue, start: 9, startPositionMs: 5000)
        XCTAssertEqual(explicit["startIndex"] as? Int, 2)
        XCTAssertEqual((explicit["items"] as! [[String: Any]])[2]["startPositionMs"] as? Int64, 5000)
        XCTAssertNil((explicit["items"] as! [[String: Any]])[1]["startPositionMs"])
        XCTAssertNil(queue[1].queuedStartMs)
        for kind in ["audiobook", "podcast_episode"] {
            let book = CarNode(id: "book", title: "The Voyage", browsable: false, playable: true,
                               itemKind: kind, progressMs: 8_000)
            XCTAssertEqual(book.queuedStartMs, 8_000)
        }
    }
}
