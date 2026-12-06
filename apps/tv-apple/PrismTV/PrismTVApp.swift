import SwiftUI

@main
struct PrismTVApp: App {
    @StateObject private var store = PrismTVStore()

    var body: some Scene {
        WindowGroup {
            Group {
                if store.auth != nil {
                    MainTabView(store: store)
                } else {
                    DeviceSignInView(store: store)
                }
            }
            .preferredColorScheme(.dark)
        }
    }
}
