import XCTest
@testable import PrismNativeCore

final class AudioRouteTests: XCTestCase {
    func testBuiltInSpeakerIsThisDevice() {
        let s = AudioRouteSummary(outputs: [AudioRouteOutput(portType: "Speaker", name: "Speaker")])
        XCTAssertEqual(s, AudioRouteSummary(outputs: []))
        XCTAssertEqual(s.name, "This device")
        XCTAssertFalse(s.airplay)
        XCTAssertFalse(s.external)
    }

    func testAirPlayNamesTheReceiver() {
        let s = AudioRouteSummary(outputs: [AudioRouteOutput(portType: "AirPlay", name: "Living Room")])
        XCTAssertEqual(s.name, "Living Room")
        XCTAssertTrue(s.airplay)
        XCTAssertTrue(s.external)
        XCTAssertEqual(s.json["airplay"] as? Bool, true)
        XCTAssertEqual(s.json["name"] as? String, "Living Room")
    }

    func testMultiRoomAirPlayJoinsNamesOnce() {
        let s = AudioRouteSummary(outputs: [
            AudioRouteOutput(portType: "AirPlay", name: "Kitchen"),
            AudioRouteOutput(portType: "AirPlay", name: "Living Room"),
            AudioRouteOutput(portType: "AirPlay", name: "Kitchen"),
        ])
        XCTAssertEqual(s.name, "Kitchen + Living Room")
    }

    func testBluetoothIsExternalButNotAirPlay() {
        let s = AudioRouteSummary(outputs: [AudioRouteOutput(portType: "BluetoothA2DPOutput", name: "AirPods Pro")])
        XCTAssertEqual(s.name, "AirPods Pro")
        XCTAssertFalse(s.airplay)
        XCTAssertTrue(s.external)
    }

    func testUnnamedExternalOutput() {
        let s = AudioRouteSummary(outputs: [AudioRouteOutput(portType: "HDMI", name: "")])
        XCTAssertEqual(s.name, "External output")
    }
}
