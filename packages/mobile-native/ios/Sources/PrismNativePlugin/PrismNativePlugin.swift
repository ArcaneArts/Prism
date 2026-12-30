import Capacitor
import Foundation
import WebKit

#if canImport(PrismNativeCore)
import PrismNativeCore
#endif

/// Capacitor bridge for Prism Mobile (iOS). JS name: `PrismNative`.
@objc(PrismNativePlugin)
public class PrismNativePlugin: CAPPlugin, CAPBridgedPlugin {
    public let identifier = "PrismNativePlugin"
    public let jsName = "PrismNative"
    public let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "startLoopback", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "registerEncryptedStream", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "unregisterEncryptedStream", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "downloadOfflineDecrypted", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "hasOfflineCopy", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "removeOfflineCopy", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "wipeOfflineVault", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "offlineVaultUsage", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "configureOfflineSync", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "getOfflineSyncStatus", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "runOfflineSync", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "secureGet", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "secureSet", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "secureDelete", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "secureClear", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "profilePinStatus", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "saveProfilePin", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "readProfilePin", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "forgetProfilePin", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "clearProfilePins", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "updateNowPlaying", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "clearNowPlaying", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "setCarSession", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "clearCarSession", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "getCarLink", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "setCarCredentials", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "prepareUpload", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "listUploads", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "retryUpload", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "removeUpload", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "clearUploads", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "showRoutePicker", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "getAudioRoute", returnType: CAPPluginReturnPromise),
    ]

    private var vault: OfflineVault!
    private var loopback: LoopbackDecryptServer!
    private let keychain = KeychainStore()
    private var audio: BackgroundAudioManager!
    private var routes: AudioRouteManager!
    private var pageColorObservation: NSKeyValueObservation?

    override public func load() {
        // Capacitor loads plugins in loadView() after disabling bounce. WebKit remembers
        // that shared setting when it reapplies the page's overscroll behavior.
        MainActor.assumeIsolated {
            guard let webView else { return }
            let scrollView = webView.scrollView
            scrollView.bounces = true
            scrollView.alwaysBounceVertical = false
            if #available(iOS 17.4, *) {
                scrollView.bouncesHorizontally = false
            }
            // Prism's blurred header already covers the status area, including during bounce.
            if #available(iOS 26.0, *) {
                scrollView.topEdgeEffect.isHidden = true
            }
            // Release Capacitor's fixed scroll color so WebKit paints both ends with the
            // page background. The page theme can differ from the device appearance.
            scrollView.backgroundColor = nil
            if #available(iOS 15.0, *) {
                pageColorObservation = webView.observe(\.underPageBackgroundColor, options: [.initial, .new]) { [weak self] view, _ in
                    var brightness: CGFloat = 0
                    guard let bridge = self?.bridge, let color = view.underPageBackgroundColor,
                          color.getHue(nil, saturation: nil, brightness: &brightness, alpha: nil) else { return }
                    let style: UIStatusBarStyle = brightness > 0.5 ? .darkContent : .lightContent
                    if bridge.statusBarStyle != style { bridge.statusBarStyle = style }
                }
            }
        }

        let vaultDir = (try? OfflineVault.defaultDirectory())
            ?? FileManager.default.temporaryDirectory.appendingPathComponent("PrismOfflineVault")
        let vault = OfflineVault(directory: vaultDir)
        self.vault = vault
        loopback = LoopbackDecryptServer(vaultLookup: { vault.existingCopy(for: $0) })
        audio = BackgroundAudioManager { [weak self] action, interval, position in
            var data: [String: Any] = ["action": action]
            if let interval { data["intervalSeconds"] = interval }
            if let position { data["positionMs"] = position }
            self?.notifyListeners("remoteCommand", data: data)
        }
        PrismUploads.observe { [weak self] upload, waiting in
            self?.notifyListeners("uploadChanged", data: Self.json(upload, waiting: waiting))
        }
        routes = AudioRouteManager { [weak self] summary in
            self?.notifyListeners("audioRouteChanged", data: summary.json)
        }
        #if canImport(CarPlay)
        // CarPlay picked a queue: the web player plays it.
        PrismCarPlayBridge.play = { [weak self] data in
            self?.notifyListeners("remoteCommand", data: data)
        }
        #endif
    }

    // MARK: - Loopback decryptor

    @objc func startLoopback(_ call: CAPPluginCall) {
        Task {
            do {
                let port = try await loopback.start()
                call.resolve(["port": Int(port)])
            } catch {
                call.reject("Failed to start loopback decryptor: \(error)", "LOOPBACK_START", error)
            }
        }
    }

    @objc func registerEncryptedStream(_ call: CAPPluginCall) {
        guard let urlString = call.getString("presignedUrl"), let url = URL(string: urlString) else {
            return call.reject("presignedUrl is required", "INVALID_ARGUMENT")
        }
        guard let params = decryptionParams(call) else { return }
        let contentType = call.getString("contentType") ?? "application/octet-stream"
        Task {
            do {
                try await loopback.start()
                let local = try loopback.register(presignedUrl: url, params: params, contentType: contentType)
                call.resolve(["url": local.absoluteString])
            } catch {
                call.reject("Failed to register encrypted stream: \(error)", "LOOPBACK_REGISTER", error)
            }
        }
    }

    @objc func unregisterEncryptedStream(_ call: CAPPluginCall) {
        guard let value = call.getString("url"), let url = URL(string: value), url.path.hasPrefix("/stream/") else {
            return call.reject("A stream URL is required", "INVALID_ARGUMENT")
        }
        loopback.unregister(url)
        call.resolve()
    }

    // MARK: - Offline vault

    @objc func downloadOfflineDecrypted(_ call: CAPPluginCall) {
        guard let urlString = call.getString("presignedUrl"), let url = URL(string: urlString) else {
            return call.reject("presignedUrl is required", "INVALID_ARGUMENT")
        }
        guard let params = decryptionParams(call) else { return }
        Task {
            do {
                let path = try await vault.download(presignedUrl: url, params: params)
                call.resolve(["path": path.path, "sizeBytes": params.plaintextSize])
            } catch {
                call.reject("Offline download failed: \(error)", "OFFLINE_DOWNLOAD", error)
            }
        }
    }

    @objc func hasOfflineCopy(_ call: CAPPluginCall) {
        guard let id = call.getString("sourceObjectId") else {
            return call.reject("sourceObjectId is required", "INVALID_ARGUMENT")
        }
        let url = vault.fileURL(forSourceObjectId: id)
        let exists = FileManager.default.fileExists(atPath: url.path)
        call.resolve(["available": exists, "path": exists ? url.path : NSNull()])
    }

    @objc func removeOfflineCopy(_ call: CAPPluginCall) {
        guard let id = call.getString("sourceObjectId") else {
            return call.reject("sourceObjectId is required", "INVALID_ARGUMENT")
        }
        do {
            try vault.remove(sourceObjectId: id)
            call.resolve()
        } catch {
            call.reject("Failed to remove offline copy: \(error)", "OFFLINE_REMOVE", error)
        }
    }

    @objc func wipeOfflineVault(_ call: CAPPluginCall) {
        Task {
            do {
                let removed = try await PrismOfflineSync.forget()
                call.resolve(["removedFiles": removed])
            } catch {
                call.reject("Failed to wipe offline vault: \(error)", "OFFLINE_WIPE", error)
            }
        }
    }

    // MARK: - Background offline sync (BGTaskScheduler)

    /// Saves this device's background sync settings and asks for the next run. `manifest` hands over
    /// what the web layer's vault manifest already records, so those files aren't fetched again.
    @objc func configureOfflineSync(_ call: CAPPluginCall) {
        guard let deviceId = call.getString("deviceId"), !deviceId.isEmpty else {
            return call.reject("deviceId is required", "INVALID_ARGUMENT")
        }
        let settings = OfflineSyncSettings(
            enabled: call.getBool("enabled") ?? false, deviceId: deviceId,
            wifiOnly: call.getBool("wifiOnly") ?? true, chargingOnly: call.getBool("chargingOnly") ?? false)
        let handed: [OfflineManifestEntry] = (call.getArray("manifest") ?? []).compactMap { raw in
            guard let o = raw as? [String: Any], let m = o["mediaFileId"] as? String, let src = o["sourceObjectId"] as? String,
                  !m.isEmpty, !src.isEmpty else { return nil }
            return OfflineManifestEntry(mediaFileId: m, sourceObjectId: src, bytes: (o["bytes"] as? NSNumber)?.int64Value ?? 0)
        }
        Task {
            do {
                try await PrismOfflineSync.configure(settings, handed: handed)
                call.resolve(PrismOfflineSync.status())
            } catch {
                call.reject("Couldn't save the offline manifest: \(error)", "OFFLINE_SYNC_CONFIG", error)
            }
        }
    }

    @objc func getOfflineSyncStatus(_ call: CAPPluginCall) {
        call.resolve(PrismOfflineSync.status())
    }

    /// Syncs now, in the foreground, reporting each file as `offlineSyncProgress`.
    @objc func runOfflineSync(_ call: CAPPluginCall) {
        Task {
            do {
                let report = try await PrismOfflineSync.run(onProgress: { [weak self] title, index, total in
                    self?.notifyListeners("offlineSyncProgress", data: ["title": title, "index": index, "total": total])
                })
                guard let report else {
                    return call.reject("Background sync isn't set up on this device yet", "OFFLINE_SYNC_UNCONFIGURED")
                }
                let json = (try? JSONSerialization.jsonObject(with: JSONEncoder().encode(report))) as? [String: Any] ?? [:]
                call.resolve(json)
            } catch {
                call.reject((error as? LocalizedError)?.errorDescription ?? "\(error)", "OFFLINE_SYNC", error)
            }
        }
    }

    @objc func offlineVaultUsage(_ call: CAPPluginCall) {
        do {
            let usage = try vault.usage()
            call.resolve(["files": usage.files, "bytes": usage.bytes])
        } catch {
            call.reject("Failed to read offline vault usage: \(error)", "OFFLINE_USAGE", error)
        }
    }

    // MARK: - Keychain

    @objc func secureGet(_ call: CAPPluginCall) {
        guard let key = call.getString("key") else { return call.reject("key is required", "INVALID_ARGUMENT") }
        do {
            call.resolve(["value": try keychain.get(key) ?? NSNull()])
        } catch {
            call.reject("\(error)", "KEYCHAIN", error)
        }
    }

    @objc func secureSet(_ call: CAPPluginCall) {
        guard let key = call.getString("key"), let value = call.getString("value") else {
            return call.reject("key and value are required", "INVALID_ARGUMENT")
        }
        do {
            try keychain.set(key, value: value)
            call.resolve()
        } catch {
            call.reject("\(error)", "KEYCHAIN", error)
        }
    }

    @objc func secureDelete(_ call: CAPPluginCall) {
        guard let key = call.getString("key") else { return call.reject("key is required", "INVALID_ARGUMENT") }
        do {
            try keychain.delete(key)
            call.resolve()
        } catch {
            call.reject("\(error)", "KEYCHAIN", error)
        }
    }

    @objc func secureClear(_ call: CAPPluginCall) {
        do {
            try keychain.clear()
            call.resolve()
        } catch {
            call.reject("\(error)", "KEYCHAIN", error)
        }
    }

    // MARK: - Background audio / Now Playing

    @objc func updateNowPlaying(_ call: CAPPluginCall) {
        guard let title = call.getString("title") else { return call.reject("title is required", "INVALID_ARGUMENT") }
        let info = BackgroundAudioManager.NowPlaying(
            title: title,
            artist: call.getString("artist"),
            album: call.getString("album"),
            artworkUrl: call.getString("artworkUrl").flatMap(URL.init(string:)),
            durationMs: call.getDouble("durationMs"),
            positionMs: call.getDouble("positionMs"),
            playbackRate: call.getDouble("playbackRate"),
            playing: call.getBool("playing") ?? false,
            spokenWord: call.getBool("spokenWord") ?? false,
            video: call.getBool("video") ?? false)
        DispatchQueue.main.async {
            do {
                #if canImport(CarPlay)
                // The web player owns playback again; native car playback hands over.
                if info.playing { PrismCarPlayBridge.stopNative?(true) }
                #endif
                try self.audio.update(info)
                call.resolve()
            } catch {
                call.reject("Failed to update Now Playing: \(error)", "NOW_PLAYING", error)
            }
        }
    }

    @objc func clearNowPlaying(_ call: CAPPluginCall) {
        DispatchQueue.main.async {
            self.audio.clear()
            call.resolve()
        }
    }

    // MARK: - AirPlay / audio route

    /// Opens the system AirPlay and audio output picker.
    @objc func showRoutePicker(_ call: CAPPluginCall) {
        DispatchQueue.main.async {
            guard let host = self.bridge?.viewController?.view else {
                return call.reject("No view to present the AirPlay picker from", "NO_VIEW")
            }
            do {
                try self.routes.showPicker(in: host)
                call.resolve()
            } catch {
                call.reject(error.localizedDescription, "ROUTE_PICKER", error)
            }
        }
    }

    @objc func getAudioRoute(_ call: CAPPluginCall) {
        call.resolve(routes.current().json)
    }

    // MARK: - CarPlay

    /// The worker, token and offline device CarPlay browses as; the web layer keeps it fresh.
    @objc func setCarSession(_ call: CAPPluginCall) {
        guard let base = call.getString("baseUrl").flatMap(URL.init(string:)), let token = call.getString("accessToken") else {
            return call.reject("baseUrl and accessToken are required", "INVALID_ARGUMENT")
        }
        #if canImport(CarPlay)
        PrismCarPlayBridge.session = CarSession(baseURL: base, accessToken: token, deviceId: call.getString("deviceId"))
        #endif
        call.resolve()
    }

    /// Signs out of the car's own session too.
    @objc func clearCarSession(_ call: CAPPluginCall) {
        #if canImport(CarPlay)
        PrismCarPlayBridge.session = nil
        #endif
        Task {
            #if canImport(CarPlay)
            await MainActor.run { PrismCarPlayBridge.stopNative?(false) }
            #endif
            await CarAccount.auth.signOut()
            call.resolve()
        }
    }

    /// Which account and profile the car's own session belongs to (`null` when none).
    @objc func getCarLink(_ call: CAPPluginCall) {
        Task {
            let key = await CarAccount.auth.linkKey()
            call.resolve(["linkKey": key ?? NSNull()])
        }
    }

    /// Takes the session the web layer minted for the car (`POST /api/v1/auth/companion`), so
    /// CarPlay browses and plays with the app closed. Replaces (and signs out) any earlier one.
    @objc func setCarCredentials(_ call: CAPPluginCall) {
        guard let base = call.getString("baseUrl"), let refresh = call.getString("refreshToken"),
              let access = call.getString("accessToken"), let linkKey = call.getString("linkKey")
        else { return call.reject("baseUrl, refreshToken, accessToken and linkKey are required", "INVALID_ARGUMENT") }
        let creds = CarCredentials(baseURL: base, refreshToken: refresh, deviceId: call.getString("deviceId"), linkKey: linkKey)
        let expires = call.getDouble("expiresInSecs") ?? 900
        Task {
            #if canImport(CarPlay)
            await MainActor.run { PrismCarPlayBridge.stopNative?(false) }
            #endif
            await CarAccount.auth.link(creds, accessToken: access, expiresInSecs: expires)
            call.resolve()
        }
    }

    // MARK: - Background uploads

    /// Returns the address the page sends the file to. Once it is here, the app uploads it.
    @objc func prepareUpload(_ call: CAPPluginCall) {
        guard let id = call.getString("uploadId"), let base = call.getString("baseUrl").flatMap(URL.init(string:)),
              let linkKey = call.getString("linkKey"), let name = call.getString("name"),
              let size = call.getDouble("sizeBytes"), let part = call.getDouble("partBytes"), size >= 0, part >= 1
        else { return call.reject("The upload is incomplete", "INVALID_ARGUMENT") }
        Task {
            do {
                let sealing = call.getObject("sealing").flatMap { raw -> OutgoingUpload.Sealing? in
                    guard let key = raw["key"] as? String, let salt = raw["salt"] as? String,
                          let chunk = (raw["chunkSize"] as? NSNumber)?.uint32Value else { return nil }
                    return .init(key: key, salt: salt, chunkSize: chunk)
                }
                let upload = try OutgoingUpload(
                    uploadId: id, baseURL: base, linkKey: linkKey, name: name, size: UInt64(size), partBytes: UInt64(part),
                    directS3: call.getBool("directS3") ?? false, sealing: sealing)
                try await loopback.start()
                let url = try loopback.receive(into: PrismUploads.outbox.incoming(upload), size: upload.size) {
                    try PrismUploads.outbox.add(upload)
                    PrismUploads.start(upload)
                }
                call.resolve(["url": url.absoluteString])
            } catch {
                call.reject("Couldn't take the file: \(error)", "UPLOAD_PREPARE", error)
            }
        }
    }

    @objc func listUploads(_ call: CAPPluginCall) {
        call.resolve(["uploads": PrismUploads.outbox.list().map { Self.json($0, waiting: false) }])
    }

    @objc func retryUpload(_ call: CAPPluginCall) {
        guard let id = call.getString("uploadId") else { return call.reject("uploadId is required", "INVALID_ARGUMENT") }
        do {
            try PrismUploads.outbox.retry(id)
            PrismUploads.wake()
            call.resolve()
        } catch {
            call.reject("Couldn't retry the upload: \(error)", "UPLOAD_RETRY", error)
        }
    }

    /// Forgets an upload and its file. The page cancels it with the worker.
    @objc func removeUpload(_ call: CAPPluginCall) {
        guard let id = call.getString("uploadId") else { return call.reject("uploadId is required", "INVALID_ARGUMENT") }
        PrismUploads.outbox.remove(id)
        call.resolve()
    }

    @objc func clearUploads(_ call: CAPPluginCall) {
        PrismUploads.outbox.wipe()
        call.resolve()
    }

    private static func json(_ upload: OutgoingUpload, waiting: Bool) -> [String: Any] {
        [
            "uploadId": upload.uploadId, "linkKey": upload.linkKey, "name": upload.name, "sizeBytes": upload.size,
            "sentBytes": upload.sent, "totalBytes": upload.total, "finished": upload.finished,
            "refusal": upload.refusal ?? NSNull(), "waiting": waiting,
        ]
    }

    // MARK: - Helpers

    private func decryptionParams(_ call: CAPPluginCall) -> PrismDecryptionParams? {
        guard let obj = call.getObject("decryption") else {
            call.reject("decryption params are required", "INVALID_ARGUMENT")
            return nil
        }
        var json: [String: Any] = [:]
        for (k, v) in obj { json[k] = v }
        do {
            return try PrismDecryptionParams(json: json)
        } catch {
            call.reject("Invalid decryption params: \(error)", "INVALID_ARGUMENT", error)
            return nil
        }
    }
}
