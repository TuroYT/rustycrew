import AVFoundation
import CoreImage
import UIKit

/// Finds QR codes in a picture. Terminals with a dark theme show them in light on dark, which the
/// detector only reads in the negative.
final class QrReader {
    private let detector = CIDetector(
        ofType: CIDetectorTypeQRCode, context: nil, options: [CIDetectorAccuracy: CIDetectorAccuracyHigh]
    )

    func read(_ picture: CIImage) -> String? {
        for picture in [picture, picture.applyingFilter("CIColorInvert")] {
            for found in detector?.features(in: picture) ?? [] {
                if let text = (found as? CIQRCodeFeature)?.messageString, !text.isEmpty { return text }
            }
        }
        return nil
    }
}

/// Reads the code of `rustycrew pair` with the camera. No picture is kept or sent.
final class ScanController: UIViewController {
    private let found: (String) -> Void
    private let camera = Camera()
    private var preview: AVCaptureVideoPreviewLayer?
    private var rotation: AVCaptureDevice.RotationCoordinator?
    private var hasFound = false
    private let hint = Draw.text(t(
        "Point the camera at the code that rustycrew pair shows.",
        "Visez le code affiché par rustycrew pair."
    ))

    init(found: @escaping (String) -> Void) {
        self.found = found
        super.init(nibName: nil, bundle: nil)
        modalPresentationStyle = .fullScreen
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override var preferredStatusBarStyle: UIStatusBarStyle { .lightContent }

    override func viewDidLoad() {
        super.viewDidLoad()
        // What the camera sees has no theme, and is black at first.
        view.backgroundColor = .black
        hint.textAlignment = .center
        let card = UIView()
        Draw.frame(card)
        let inside = Draw.column([hint])
        inside.isLayoutMarginsRelativeArrangement = true
        inside.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 12, leading: 16, bottom: 12, trailing: 16)
        card.fill(inside)
        let cancel = Draw.button(t("Cancel", "Annuler"), .outline) { [weak self] in self?.dismiss(animated: true) }
        let low = Draw.column([card, cancel], spacing: 12)
        low.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(low)
        let safe = view.safeAreaLayoutGuide
        let wide = low.widthAnchor.constraint(equalTo: safe.widthAnchor, constant: -32)
        wide.priority = .defaultHigh
        NSLayoutConstraint.activate([
            low.bottomAnchor.constraint(equalTo: safe.bottomAnchor, constant: -16),
            low.centerXAnchor.constraint(equalTo: safe.centerXAnchor),
            low.widthAnchor.constraint(lessThanOrEqualToConstant: 560),
            wide,
        ])
        camera.seen = { [weak self] text in self?.take(text) }
        Task {
            if await AVCaptureDevice.requestAccess(for: .video), let device = camera.open() {
                watch(device)
            } else {
                say(t(
                    "The camera cannot be used. Go back and type the address and the code, or allow the camera for RustyCrew in Settings.",
                    "La caméra est inutilisable. Revenez en arrière et saisissez l’adresse et le code, ou autorisez la caméra pour RustyCrew dans Réglages."
                ))
            }
        }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        preview?.frame = view.bounds
        // An iPad turns.
        if let angle = rotation?.videoRotationAngleForHorizonLevelPreview, let connection = preview?.connection,
           connection.isVideoRotationAngleSupported(angle)
        {
            connection.videoRotationAngle = angle
        }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        camera.close()
    }

    private func watch(_ device: AVCaptureDevice) {
        let preview = AVCaptureVideoPreviewLayer(session: camera.session)
        preview.videoGravity = .resizeAspectFill
        view.layer.insertSublayer(preview, at: 0)
        self.preview = preview
        rotation = AVCaptureDevice.RotationCoordinator(device: device, previewLayer: preview)
        view.setNeedsLayout()
    }

    private func say(_ words: String) {
        guard hint.text != words else { return }
        hint.text = words
        UIAccessibility.post(notification: .announcement, argument: words)
    }

    private func take(_ text: String) {
        guard !hasFound else { return }
        guard (try? readPairingLink(text: text)) != nil else {
            return say(t("This is not a pairing code of RustyCrew.", "Ce n’est pas un code d’association de RustyCrew."))
        }
        hasFound = true
        dismiss(animated: true) { [found] in found(text) }
    }
}

/// Runs the camera and the reader on a queue of their own.
private final class Camera: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate, @unchecked Sendable {
    let session = AVCaptureSession()
    /// Called on the main thread.
    var seen: @MainActor (String) -> Void = { _ in }

    private let queue = DispatchQueue(label: "app.rustycrew.camera")
    private let reader = QrReader()

    /// The camera at the back, or `nil` when there is none that works.
    func open() -> AVCaptureDevice? {
        guard let device = AVCaptureDevice.default(for: .video),
              let input = try? AVCaptureDeviceInput(device: device), session.canAddInput(input)
        else { return nil }
        let output = AVCaptureVideoDataOutput()
        output.alwaysDiscardsLateVideoFrames = true
        output.setSampleBufferDelegate(self, queue: queue)
        guard session.canAddOutput(output) else { return nil }
        session.beginConfiguration()
        // Enough for a code that does not fill the picture, and not more to read each time.
        if session.canSetSessionPreset(.hd1280x720) { session.sessionPreset = .hd1280x720 }
        session.addInput(input)
        session.addOutput(output)
        session.commitConfiguration()
        queue.async { [session] in session.startRunning() }
        return device
    }

    func close() {
        queue.async { [session] in session.stopRunning() }
    }

    func captureOutput(_ output: AVCaptureOutput, didOutput buffer: CMSampleBuffer, from: AVCaptureConnection) {
        guard let picture = CMSampleBufferGetImageBuffer(buffer),
              let text = reader.read(CIImage(cvPixelBuffer: picture))
        else { return }
        DispatchQueue.main.async { self.seen(text) }
    }
}
