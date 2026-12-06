import XCTest

/// On-screen smoke test in the tvOS Simulator against a live temp worker: the app shows a sign-in
/// code, the test approves it as the admin (what a phone does in Settings → Link a TV), and Home
/// loads the worker's movie. `scripts/build-tvos-simulator.sh` starts the worker and passes
/// `TEST_RUNNER_PRISM_TV_WORKER_URL`, `TEST_RUNNER_PRISM_TV_ADMIN_TOKEN` and
/// `TEST_RUNNER_PRISM_TV_SHOT_DIR` (xcodebuild strips the `TEST_RUNNER_` prefix).
final class PrismTVSmokeUITests: XCTestCase {
    func testSignInWithCodeThenHomeLoadsFromTheWorker() throws {
        let env = ProcessInfo.processInfo.environment
        guard let worker = env["PRISM_TV_WORKER_URL"], let admin = env["PRISM_TV_ADMIN_TOKEN"] else {
            throw XCTSkip("PRISM_TV_WORKER_URL and PRISM_TV_ADMIN_TOKEN are unset; run scripts/build-tvos-simulator.sh")
        }
        continueAfterFailure = false

        let app = XCUIApplication()
        app.launchEnvironment["PRISM_SERVER_URL"] = worker
        // Shadow any sign-in saved by an earlier run (argument domain beats the app's defaults),
        // so the app starts at the code screen for this worker.
        app.launchArguments += ["-prism.tv.authJSON", "none"]
        app.launch()

        let code = app.staticTexts["tv-user-code"]
        XCTAssertTrue(code.waitForExistence(timeout: 30), "the sign-in code never appeared")
        save(app, "signin")
        try approve(userCode: code.label, worker: worker, adminToken: admin)

        let movie = app.staticTexts.matching(NSPredicate(format: "label CONTAINS[c] %@", "Starlight")).firstMatch
        XCTAssertTrue(movie.waitForExistence(timeout: 30), "Home never showed the worker's movie")
        XCTAssertTrue(app.staticTexts["Movies"].exists, "Home has no Movies shelf")
        save(app, "home")
    }

    private func approve(userCode: String, worker: String, adminToken: String) throws {
        var req = URLRequest(url: URL(string: "\(worker)/api/v1/auth/device/approve")!)
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("Bearer \(adminToken)", forHTTPHeaderField: "Authorization")
        req.httpBody = try JSONSerialization.data(withJSONObject: ["user_code": userCode, "approve": true])
        let done = expectation(description: "approve")
        var status = 0
        var failure: Error?
        URLSession.shared.dataTask(with: req) { _, resp, err in
            status = (resp as? HTTPURLResponse)?.statusCode ?? 0
            failure = err
            done.fulfill()
        }.resume()
        wait(for: [done], timeout: 20)
        if let failure { throw failure }
        XCTAssertEqual(status, 204, "approving \(userCode) failed")
    }

    private func save(_ app: XCUIApplication, _ name: String) {
        let shot = app.screenshot()
        let attachment = XCTAttachment(screenshot: shot)
        attachment.name = "tvos-\(name)"
        attachment.lifetime = .keepAlways
        add(attachment)
        if let dir = ProcessInfo.processInfo.environment["PRISM_TV_SHOT_DIR"], !dir.isEmpty {
            try? shot.pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent("tvos-\(name).png"))
        }
    }
}
