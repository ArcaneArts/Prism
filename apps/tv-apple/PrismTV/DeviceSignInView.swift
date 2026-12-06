import CoreImage.CIFilterBuiltins
import PrismTVCore
import SwiftUI
import UIKit

struct DeviceSignInView: View {
    @ObservedObject var store: PrismTVStore
    @State private var editingServer = false
    @State private var draftServer = ""

    var body: some View {
        HStack(spacing: 80) {
            VStack(alignment: .leading, spacing: 28) {
                Text("Sign in to \(store.serverName)")
                    .font(.largeTitle.bold())

                Text(store.statusMessage)
                    .font(.headline)
                    .foregroundStyle(.secondary)

                if let code = store.deviceCode {
                    Text(code.userCode)
                        .font(.system(size: 64, weight: .bold, design: .monospaced))
                        .accessibilityIdentifier("tv-user-code")
                        .padding(.horizontal, 32)
                        .padding(.vertical, 20)
                        .background(Color.white.opacity(0.08))
                        .clipShape(RoundedRectangle(cornerRadius: 20))

                    Text("Open \(code.verificationUrl) on a signed-in phone or computer.")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                } else {
                    ProgressView()
                }

                if let err = store.errorMessage {
                    Text(err)
                        .font(.callout)
                        .foregroundStyle(.red)
                }

                HStack(spacing: 24) {
                    Button("New Code") {
                        store.startDeviceSignIn()
                    }
                    Button("Change Server") {
                        draftServer = store.serverURLString
                        editingServer = true
                    }
                }
            }
            .frame(maxWidth: 920, alignment: .leading)

            if let qrString = store.deviceCode?.verificationUrlComplete,
               let qrImage = Self.makeQRImage(from: qrString)
            {
                VStack(spacing: 16) {
                    Image(uiImage: qrImage)
                        .interpolation(.none)
                        .resizable()
                        .frame(width: 320, height: 320)
                        .padding(24)
                        .background(Color.white)
                        .clipShape(RoundedRectangle(cornerRadius: 28))
                    Text("Scan with Camera")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .padding(80)
        .onAppear {
            if store.deviceCode == nil {
                store.startDeviceSignIn()
            }
        }
        .sheet(isPresented: $editingServer) {
            VStack(spacing: 28) {
                Text("Prism Server Address")
                    .font(.title2.bold())
                TextField("http://192.168.1.20:8420", text: $draftServer)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                HStack(spacing: 24) {
                    Button("Cancel") { editingServer = false }
                    Button("Connect") {
                        store.updateServerURL(draftServer)
                        editingServer = false
                    }
                }
            }
            .padding(60)
        }
    }

    private static func makeQRImage(from string: String) -> UIImage? {
        let context = CIContext()
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(string.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage else { return nil }
        let scaled = output.transformed(by: CGAffineTransform(scaleX: 10, y: 10))
        guard let cg = context.createCGImage(scaled, from: scaled.extent) else { return nil }
        return UIImage(cgImage: cg)
    }
}
