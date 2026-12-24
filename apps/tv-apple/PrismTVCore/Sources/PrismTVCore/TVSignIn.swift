import Foundation

/// One login on this TV. Every client made for it shares its tokens, so a refresh during a film
/// also reaches the Home screen. An access token lasts 15 minutes and a refresh token works once:
/// the worker signs the device out if one is replayed. Refreshes therefore never overlap, and the
/// new pair is saved before anything uses it.
final class TVSignIn: @unchecked Sendable {
    typealias Refresh = @Sendable (_ refreshToken: String) async throws -> TVAuthResponse

    private let lock = NSLock()
    private var access: String?
    private var refreshToken: String?
    private var pending: Task<String?, Error>?
    private let onRefresh: @Sendable (TVAuthResponse) -> Void
    private let onEnded: @Sendable () -> Void

    init(
        access: String?, refreshToken: String? = nil,
        onRefresh: @escaping @Sendable (TVAuthResponse) -> Void = { _ in },
        onEnded: @escaping @Sendable () -> Void = {}
    ) {
        self.access = access
        self.refreshToken = refreshToken.flatMap { $0.isEmpty ? nil : $0 }
        self.onRefresh = onRefresh
        self.onEnded = onEnded
    }

    var accessToken: String? { lock.withLock { access } }

    /// A token to repeat a refused request with, or nil when this login can't get one.
    func renewed(after refused: String, using refresh: @escaping Refresh) async throws -> String? {
        let task: Task<String?, Error>? = lock.withLock {
            // Another request already replaced the refused token.
            if let access, access != refused { return Task { access } }
            if let pending { return pending }
            guard let refreshToken else { return nil }
            // Not a child of the caller: leaving a screen must not drop a rotated token.
            let started = Task { try await self.rotate(refreshToken, using: refresh) }
            pending = started
            return started
        }
        return try await task?.value
    }

    private func rotate(_ current: String, using refresh: Refresh) async throws -> String? {
        do {
            let next = try await refresh(current)
            onRefresh(next)
            lock.withLock {
                access = next.accessToken
                refreshToken = next.refreshToken
                pending = nil
            }
            return next.accessToken
        } catch PrismTVError.httpError(let status, _) where status == 401 || status == 403 {
            lock.withLock {
                access = nil
                refreshToken = nil
                pending = nil
            }
            onEnded()
            return nil
        } catch {
            // The worker may be restarting. Keep the login and let a later request try again.
            lock.withLock { pending = nil }
            throw error
        }
    }
}
