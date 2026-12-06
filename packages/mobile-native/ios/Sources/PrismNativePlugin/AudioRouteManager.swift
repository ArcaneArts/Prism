import AVFoundation
import AVKit
import UIKit

#if canImport(PrismNativeCore)
import PrismNativeCore
#endif

/// The system AirPlay / audio route picker (`AVRoutePickerView`) and the current audio output,
/// reported to the web player whenever it changes.
final class AudioRouteManager {
    enum PickerError: LocalizedError {
        case noButton
        var errorDescription: String? { "AVRoutePickerView has no button to press on this iOS version" }
    }

    private let onChange: (AudioRouteSummary) -> Void
    private var picker: AVRoutePickerView?

    init(onChange: @escaping (AudioRouteSummary) -> Void) {
        self.onChange = onChange
        NotificationCenter.default.addObserver(
            self, selector: #selector(routeChanged(_:)),
            name: AVAudioSession.routeChangeNotification, object: AVAudioSession.sharedInstance())
    }

    deinit {
        NotificationCenter.default.removeObserver(self)
    }

    func current() -> AudioRouteSummary {
        AudioRouteSummary(outputs: AVAudioSession.sharedInstance().currentRoute.outputs.map {
            AudioRouteOutput(portType: $0.portType.rawValue, name: $0.portName)
        })
    }

    /// Opens the picker as if its button were tapped. The picker view stays in the hierarchy (one
    /// point, nearly transparent) so the sheet it presents has a source view.
    func showPicker(in host: UIView) throws {
        let view: AVRoutePickerView
        if let existing = picker, existing.superview === host {
            view = existing
        } else {
            view = AVRoutePickerView(frame: CGRect(x: 0, y: 0, width: 1, height: 1))
            view.alpha = 0.011
            view.isUserInteractionEnabled = false
            view.prioritizesVideoDevices = false
            host.addSubview(view)
            picker = view
        }
        guard let button = view.subviews.compactMap({ $0 as? UIButton }).first else { throw PickerError.noButton }
        button.sendActions(for: .touchUpInside)
    }

    @objc private func routeChanged(_ note: Notification) {
        let summary = current()
        DispatchQueue.main.async { self.onChange(summary) }
    }
}
