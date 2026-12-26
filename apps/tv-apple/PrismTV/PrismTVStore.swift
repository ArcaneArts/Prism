import Foundation
import PrismNativeCore
import PrismTVCore
import SwiftUI

@MainActor
final class PrismTVStore: ObservableObject {
    @Published var serverURLString: String
    @Published var serverName: String = "Prism"
    @Published var auth: TVAuthResponse?
    @Published var deviceCode: TVDeviceCodeStart?
    @Published var statusMessage: String = "Connecting…"
    @Published var errorMessage: String?
    @Published var home: TVWatchHome?
    @Published var collections: [TVCollectionSummary] = []

    let client: PrismTVClient
    let movies: TVCatalogList
    let shows: TVCatalogList
    let loopback = LoopbackDecryptServer()
    private let defaults = UserDefaults.standard
    private var pollTask: Task<Void, Never>?

    private static let serverKey = "prism.tv.serverURL"
    private nonisolated static let authKey = "prism.tv.authJSON"
    private static let deviceIdKey = "prism.tv.deviceId"

    init() {
        let env = ProcessInfo.processInfo.environment
        let savedServer = env["PRISM_SERVER_URL"]
            ?? UserDefaults.standard.string(forKey: Self.serverKey)
            ?? "http://127.0.0.1:8420"
        self.serverURLString = savedServer
        let url = URL(string: savedServer) ?? URL(string: "http://127.0.0.1:8420")!
        let client = PrismTVClient(baseURL: url)
        self.client = client
        self.movies = TVCatalogList { try await client.movies(offset: $0, limit: $1) }
        self.shows = TVCatalogList { try await client.shows(offset: $0, limit: $1) }

        if let envToken = env["PRISM_ACCESS_TOKEN"], !envToken.isEmpty {
            let seededAuth = TVAuthResponse(
                accessToken: envToken,
                refreshToken: "",
                expiresInSecs: 900,
                user: TVUser(id: "env", username: "viewer", displayName: "Viewer", isAdmin: false, isOwner: false)
            )
            self.auth = seededAuth
            self.client.accessToken = envToken
        } else if let raw = defaults.data(forKey: Self.authKey),
                  let saved = try? JSONDecoder().decode(TVAuthResponse.self, from: raw)
        {
            use(saved)
        }
    }

    var deviceId: String {
        if let existing = defaults.string(forKey: Self.deviceIdKey), !existing.isEmpty {
            return existing
        }
        let fresh = "apple-tv-\(UUID().uuidString.lowercased())"
        defaults.set(fresh, forKey: Self.deviceIdKey)
        return fresh
    }

    func updateServerURL(_ next: String) {
        let trimmed = next.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let url = URL(string: trimmed) else {
            errorMessage = "Enter a valid http:// or https:// server address."
            return
        }
        serverURLString = trimmed
        defaults.set(trimmed, forKey: Self.serverKey)
        client.setBaseURL(url)
        errorMessage = nil
        startDeviceSignIn()
    }

    func startDeviceSignIn() {
        pollTask?.cancel()
        pollTask = Task { [weak self] in
            guard let self else { return }
            self.errorMessage = nil
            self.statusMessage = "Requesting sign-in code…"
            do {
                let info = try await client.serverInfo()
                self.serverName = info.displayName
                let started = try await client.startDeviceCode(deviceId: self.deviceId, deviceName: "Apple TV")
                self.deviceCode = started
                self.statusMessage = "Scan the QR code or enter this code in Settings → General → Link a TV."

                let intervalNs = UInt64(max(2, started.intervalSecs)) * 1_000_000_000
                while !Task.isCancelled {
                    try await Task.sleep(nanoseconds: intervalNs)
                    let poll = try await client.pollDeviceCode(started.deviceCode)
                    switch poll.status {
                    case .pending, .slowDown:
                        continue
                    case .approved:
                        if let bundle = poll.auth {
                            self.applyAuth(bundle)
                            await self.reloadHome()
                            return
                        }
                    case .denied:
                        self.statusMessage = "Sign-in declined. Requesting a new code…"
                        self.startDeviceSignIn()
                        return
                    case .expired:
                        self.statusMessage = "Code expired. Requesting a new code…"
                        self.startDeviceSignIn()
                        return
                    }
                }
            } catch {
                if !Task.isCancelled {
                    self.errorMessage = error.localizedDescription
                }
            }
        }
    }

    func applyAuth(_ bundle: TVAuthResponse) {
        Self.save(bundle)
        use(bundle)
    }

    private func use(_ bundle: TVAuthResponse) {
        auth = bundle
        client.use(bundle, onRefresh: Self.save, onEnded: { [weak self] in
            Task { @MainActor in self?.signInEnded(bundle.user.id) }
        })
    }

    // Called on the refreshing task, before the new token is used.
    private nonisolated static func save(_ bundle: TVAuthResponse) {
        if let raw = try? JSONEncoder().encode(bundle) {
            UserDefaults.standard.set(raw, forKey: authKey)
        }
    }

    /// The worker revoked this device or its refresh token ran out: ask for a new code.
    private func signInEnded(_ userId: String) {
        guard auth?.user.id == userId, client.accessToken == nil else { return }
        forgetSignIn()
        startDeviceSignIn()
    }

    private func forgetSignIn() {
        client.accessToken = nil
        auth = nil
        home = nil
        collections = []
        movies.clear()
        shows.clear()
        defaults.removeObject(forKey: Self.authKey)
    }

    func reloadHome() async {
        do {
            async let homeTask = client.watchHome()
            async let colsTask = client.collections()
            let (loadedHome, loadedCols) = try await (homeTask, colsTask)
            self.home = loadedHome
            self.collections = loadedCols.isEmpty ? loadedHome.collections : loadedCols
            self.errorMessage = nil
        } catch {
            self.errorMessage = error.localizedDescription
        }
    }

    func refreshLibrary() async {
        movies.clear()
        shows.clear()
        await reloadHome()
    }

    func signOut() async {
        pollTask?.cancel()
        try? await client.logout()
        loopback.stop()
        forgetSignIn()
        startDeviceSignIn()
    }
}
