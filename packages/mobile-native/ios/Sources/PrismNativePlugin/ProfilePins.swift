import Capacitor
import Foundation
import LocalAuthentication
import Security

// Separate from background credentials. Each read gets a new authentication context.
// Serialize Keychain operations so logout also removes any pending enrollment.
private let pinQueue = DispatchQueue(label: "art.arcane.prism.profile-pins")
private let pinService = "art.arcane.prism.profile-pins"

extension PrismNativePlugin {
    private func withPin(_ call: CAPPluginCall, action: @escaping ([String: Any]) throws -> JSObject) {
        guard let key = call.getString("key"), !key.isEmpty else {
            call.reject("Missing profile.")
            return
        }
        pinQueue.async {
            do {
                let result = try action([
                    kSecClass as String: kSecClassGenericPassword,
                    kSecAttrService as String: pinService,
                    kSecAttrAccount as String: key,
                ])
                call.resolve(result)
            } catch {
                call.reject("Can't use the saved PIN. Enter the profile PIN or account password.")
            }
        }
    }

    @objc func profilePinStatus(_ call: CAPPluginCall) {
        withPin(call) { query in
            let context = LAContext()
            let available = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
            context.interactionNotAllowed = true
            var lookup = query
            lookup[kSecUseAuthenticationContext as String] = context
            // Ask only whether the entry exists. Opening the dialog must not prompt.
            let status = SecItemCopyMatching(lookup as CFDictionary, nil)
            return ["available": available, "saved": status == errSecSuccess || status == errSecInteractionNotAllowed]
        }
    }

    @objc func saveProfilePin(_ call: CAPPluginCall) {
        guard let pin = call.getString("pin"), !pin.isEmpty else {
            call.reject("Missing PIN.")
            return
        }
        withPin(call) { query in
            guard let access = SecAccessControlCreateWithFlags(
                nil, kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly, .biometryCurrentSet, nil
            ) else { throw KeychainStore.KeychainError.status(errSecAuthFailed) }
            var entry = query
            entry[kSecAttrAccessControl as String] = access
            entry[kSecValueData as String] = Data(pin.utf8)
            let status = SecItemAdd(entry as CFDictionary, nil)
            guard status == errSecSuccess else { throw KeychainStore.KeychainError.status(status) }
            return [:]
        }
    }

    @objc func readProfilePin(_ call: CAPPluginCall) {
        withPin(call) { query in
            let context = LAContext()
            context.localizedReason = "Use the saved Prism profile PIN"
            context.localizedFallbackTitle = ""
            defer { context.invalidate() }
            var lookup = query
            lookup[kSecUseAuthenticationContext as String] = context
            lookup[kSecReturnData as String] = true
            var result: CFTypeRef?
            let status = SecItemCopyMatching(lookup as CFDictionary, &result)
            guard status == errSecSuccess, let data = result as? Data,
                  let pin = String(data: data, encoding: .utf8) else {
                throw KeychainStore.KeychainError.status(status)
            }
            return ["pin": pin]
        }
    }

    @objc func forgetProfilePin(_ call: CAPPluginCall) {
        withPin(call) { query in
            let status = SecItemDelete(query as CFDictionary)
            guard status == errSecSuccess || status == errSecItemNotFound else {
                throw KeychainStore.KeychainError.status(status)
            }
            return [:]
        }
    }

    @objc func clearProfilePins(_ call: CAPPluginCall) {
        pinQueue.async {
            do {
                try KeychainStore(service: pinService).clear()
                call.resolve()
            } catch {
                call.reject("Couldn't remove saved PINs.")
            }
        }
    }
}
