import Foundation

/// One output of the current audio route, as `AVAudioSession.currentRoute.outputs` lists it
/// (`portType` is `AVAudioSession.Port.rawValue`, such as `AirPlay` or `Speaker`).
public struct AudioRouteOutput: Equatable, Sendable {
    public let portType: String
    public let name: String

    public init(portType: String, name: String) {
        self.portType = portType
        self.name = name
    }
}

/// What the web player shows about where audio is going: the device name(s), whether it's AirPlay,
/// and whether it has left the phone at all.
public struct AudioRouteSummary: Equatable, Sendable {
    /// `AVAudioSession.Port` raw values that mean "this phone".
    static let builtIn: Set<String> = ["Speaker", "Receiver"]
    static let airPlay = "AirPlay"

    public let name: String
    public let airplay: Bool
    public let external: Bool

    public init(outputs: [AudioRouteOutput]) {
        let away = outputs.filter { !Self.builtIn.contains($0.portType) }
        airplay = outputs.contains { $0.portType == Self.airPlay }
        external = !away.isEmpty
        if away.isEmpty {
            name = "This device"
        } else {
            // AirPlay 2 can play to several speakers at once; name them all, in route order.
            var seen = Set<String>()
            let names = away.map(\.name).filter { !$0.isEmpty && seen.insert($0).inserted }
            name = names.isEmpty ? "External output" : names.joined(separator: " + ")
        }
    }

    /// The `audioRouteChanged` event / `getAudioRoute` payload.
    public var json: [String: Any] {
        ["name": name, "airplay": airplay, "external": external]
    }
}
