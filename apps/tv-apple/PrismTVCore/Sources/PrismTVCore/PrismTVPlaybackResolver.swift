import Foundation
import PrismNativeCore

/// Resolves a worker `TVPlaybackSession` into an `AVPlayer`-playable URL (including direct
/// encrypted S3 through `LoopbackDecryptServer` with 0 worker media bytes) and evaluates skip
/// markers during playback.
public enum PrismTVPlaybackResolver {
    private static let priority = ["recap", "intro", "credits", "preview"]
    private static let endGuardMs: Int64 = 750

    public static func resolvePlayableURL(
        session: TVPlaybackSession,
        baseURL: URL,
        accessToken: String?,
        loopback: LoopbackDecryptServer,
        contentType: String = "video/mp4"
    ) async throws -> URL {
        if session.delivery == "s3_direct" {
            guard let s3URL = URL(string: session.streamUrl) else {
                throw PrismTVError.missingStreamURL
            }
            if let dec = session.decryption {
                try await loopback.start()
                return try loopback.register(
                    presignedUrl: s3URL,
                    params: dec.nativeParams(),
                    contentType: contentType
                )
            }
            return s3URL
        }

        if session.delivery == "worker_hls" {
            guard let path = session.nativeHlsUrl, !path.isEmpty else {
                throw PrismTVError.missingStreamURL
            }
            return baseURL.appendingPathComponent(path)
        }

        // AVPlayer keeps one URL for the whole film, longer than an access token lasts.
        if let path = session.nativeStreamUrl, !path.isEmpty {
            return baseURL.appendingPathComponent(path)
        }

        let raw: String
        if session.streamUrl.hasPrefix("http://") || session.streamUrl.hasPrefix("https://") {
            raw = session.streamUrl
        } else {
            var root = baseURL.absoluteString
            while root.hasSuffix("/") { root.removeLast() }
            raw = "\(root)\(session.streamUrl)"
        }
        if let token = accessToken, !token.isEmpty {
            let sep = raw.contains("?") ? "&" : "?"
            let encoded = token.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? token
            if let url = URL(string: "\(raw)\(sep)token=\(encoded)") {
                return url
            }
        }
        guard let url = URL(string: raw) else {
            throw PrismTVError.missingStreamURL
        }
        return url
    }

    public static func activeSkipMarker(markers: [TVMarker], positionMs: Int64) -> TVMarker? {
        for kind in priority {
            if let m = markers.first(where: { $0.markerType == kind }),
               positionMs >= m.startMs,
               positionMs < m.endMs - endGuardMs
            {
                return m
            }
        }
        return nil
    }
}
