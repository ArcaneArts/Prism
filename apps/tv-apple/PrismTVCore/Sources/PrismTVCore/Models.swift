import Foundation
import PrismNativeCore

public struct TVServerInfo: Codable, Sendable, Equatable {
    public let workerId: String
    public let displayName: String
    public let version: String
    public let initialized: Bool

    enum CodingKeys: String, CodingKey {
        case workerId = "worker_id"
        case displayName = "display_name"
        case version
        case initialized
    }
}

public struct TVUser: Codable, Sendable, Equatable {
    public let id: String
    public let username: String
    public let displayName: String
    public let isAdmin: Bool
    public let isOwner: Bool

    public init(id: String, username: String, displayName: String, isAdmin: Bool, isOwner: Bool) {
        self.id = id
        self.username = username
        self.displayName = displayName
        self.isAdmin = isAdmin
        self.isOwner = isOwner
    }

    enum CodingKeys: String, CodingKey {
        case id
        case username
        case displayName = "display_name"
        case isAdmin = "is_admin"
        case isOwner = "is_owner"
    }
}

public struct TVAuthResponse: Codable, Sendable, Equatable {
    public let accessToken: String
    public let refreshToken: String
    public let expiresInSecs: UInt64
    public let user: TVUser

    public init(accessToken: String, refreshToken: String, expiresInSecs: UInt64, user: TVUser) {
        self.accessToken = accessToken
        self.refreshToken = refreshToken
        self.expiresInSecs = expiresInSecs
        self.user = user
    }

    enum CodingKeys: String, CodingKey {
        case accessToken = "access_token"
        case refreshToken = "refresh_token"
        case expiresInSecs = "expires_in_secs"
        case user
    }
}

public struct TVDeviceCodeStart: Codable, Sendable, Equatable {
    public let deviceCode: String
    public let userCode: String
    public let verificationUrl: String
    public let verificationUrlComplete: String
    public let expiresInSecs: UInt64
    public let intervalSecs: UInt64

    enum CodingKeys: String, CodingKey {
        case deviceCode = "device_code"
        case userCode = "user_code"
        case verificationUrl = "verification_url"
        case verificationUrlComplete = "verification_url_complete"
        case expiresInSecs = "expires_in_secs"
        case intervalSecs = "interval_secs"
    }
}

public enum TVDeviceCodeStatus: String, Codable, Sendable, Equatable {
    case pending
    case slowDown = "slow_down"
    case approved
    case denied
    case expired
}

public struct TVDeviceCodePoll: Codable, Sendable, Equatable {
    public let status: TVDeviceCodeStatus
    public let auth: TVAuthResponse?
}

public struct TVProgress: Codable, Sendable, Equatable {
    public let positionMs: Int64
    public let percentComplete: Double
    public let completed: Bool

    enum CodingKeys: String, CodingKey {
        case positionMs = "position_ms"
        case percentComplete = "percent_complete"
        case completed
    }
}

public struct TVMediaItemSummary: Codable, Identifiable, Sendable, Equatable {
    public let id: String
    public let libraryId: String
    public let itemKind: String
    public let title: String
    public let subtitle: String?
    public let year: Int?
    public let durationMs: Int64?
    public let overview: String?
    public let posterArtifactId: String?
    public let backdropArtifactId: String?
    public let seasonNumber: Int?
    public let episodeNumber: Int?
    public let progress: TVProgress?

    enum CodingKeys: String, CodingKey {
        case id
        case libraryId = "library_id"
        case itemKind = "item_kind"
        case title
        case subtitle
        case year
        case durationMs = "duration_ms"
        case overview
        case posterArtifactId = "poster_artifact_id"
        case backdropArtifactId = "backdrop_artifact_id"
        case seasonNumber = "season_number"
        case episodeNumber = "episode_number"
        case progress
    }
}

public struct TVCollectionSummary: Codable, Identifiable, Sendable, Equatable {
    public let id: String
    public let name: String
    public let description: String?
    public let itemCount: Int64
    public let cover: [String]

    enum CodingKeys: String, CodingKey {
        case id
        case name
        case description
        case itemCount = "item_count"
        case cover
    }
}

public struct TVCollectionDetail: Codable, Sendable, Equatable {
    public let collection: TVCollectionSummary
    public let items: [TVMediaItemSummary]
}

struct TVMoviePage: Decodable {
    let items: [TVMediaItemSummary]
}

public struct TVWatchHome: Codable, Sendable, Equatable {
    public let featured: TVMediaItemSummary?
    public let continueWatching: [TVMediaItemSummary]
    public let upNext: [TVMediaItemSummary]
    public let recentMovies: [TVMediaItemSummary]
    public let recentSeries: [TVMediaItemSummary]
    public let collections: [TVCollectionSummary]

    enum CodingKeys: String, CodingKey {
        case featured
        case continueWatching = "continue_watching"
        case upNext = "up_next"
        case recentMovies = "recent_movies"
        case recentSeries = "recent_series"
        case collections
    }
}

public struct TVMediaFile: Codable, Identifiable, Sendable, Equatable {
    public let id: String
    public let filename: String
    public let role: String
    public let versionLabel: String?
    public let sizeBytes: Int64
    public let isEncryptedS3: Bool
    public let container: String?
    public let videoCodec: String?
    public let audioCodec: String?
    public let height: Int?

    enum CodingKeys: String, CodingKey {
        case id
        case filename
        case role
        case versionLabel = "version_label"
        case sizeBytes = "size_bytes"
        case isEncryptedS3 = "is_encrypted_s3"
        case container
        case videoCodec = "video_codec"
        case audioCodec = "audio_codec"
        case height
    }
}

public struct TVMediaItemDetail: Codable, Sendable, Equatable {
    public let summary: TVMediaItemSummary
    public let contentRating: String?
    public let genres: [String]
    public let files: [TVMediaFile]

    enum CodingKeys: String, CodingKey {
        case summary
        case contentRating = "content_rating"
        case genres
        case files
    }
}

public struct TVMarker: Codable, Sendable, Equatable {
    public let markerType: String
    public let startMs: Int64
    public let endMs: Int64
    public let source: String

    enum CodingKeys: String, CodingKey {
        case markerType = "marker_type"
        case startMs = "start_ms"
        case endMs = "end_ms"
        case source
    }

    public var buttonLabel: String {
        switch markerType {
        case "recap": return "Skip Recap"
        case "intro": return "Skip Intro"
        case "credits": return "Skip Credits"
        case "preview": return "Skip Preview"
        default: return "Skip"
        }
    }
}

public struct TVS3Decryption: Codable, Sendable, Equatable {
    public let sourceObjectId: String
    public let cipherSuite: String
    public let chunkSizeBytes: UInt32
    public let plaintextSizeBytes: UInt64
    public let ciphertextSizeBytes: UInt64
    public let fileSaltB64: String
    public let fileKeyB64: String

    enum CodingKeys: String, CodingKey {
        case sourceObjectId = "source_object_id"
        case cipherSuite = "cipher_suite"
        case chunkSizeBytes = "chunk_size_bytes"
        case plaintextSizeBytes = "plaintext_size_bytes"
        case ciphertextSizeBytes = "ciphertext_size_bytes"
        case fileSaltB64 = "file_salt_b64"
        case fileKeyB64 = "file_key_b64"
    }

    public func nativeParams() -> PrismDecryptionParams {
        PrismDecryptionParams(
            sourceObjectId: sourceObjectId,
            fileKeyBase64: fileKeyB64,
            fileSaltBase64: fileSaltB64,
            chunkSize: chunkSizeBytes,
            ciphertextSize: ciphertextSizeBytes,
            plaintextSize: plaintextSizeBytes
        )
    }
}

public struct TVPlaybackSession: Codable, Sendable, Equatable {
    public let sessionId: String
    public let mediaFileId: String
    public let delivery: String
    public let streamUrl: String
    public let nativeStreamUrl: String?
    public let nativeHlsUrl: String?
    public let streamStartMs: Int64?
    public let decryption: TVS3Decryption?
    public let durationMs: Int64?
    public let markers: [TVMarker]

    enum CodingKeys: String, CodingKey {
        case sessionId = "session_id"
        case mediaFileId = "media_file_id"
        case delivery
        case streamUrl = "stream_url"
        case nativeStreamUrl = "native_stream_url"
        case nativeHlsUrl = "native_hls_url"
        case streamStartMs = "stream_start_ms"
        case decryption
        case durationMs = "duration_ms"
        case markers
    }
}
