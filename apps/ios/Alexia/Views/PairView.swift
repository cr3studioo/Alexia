import AVFoundation
import SwiftUI

/// Scan the QR on your PC, or paste its code (it starts with `alexia-pair:1`).
struct PairView: View {
    @State private var pasted = ""
    @State private var failure: String?
    @State private var busy = false

    var body: some View {
        VStack(spacing: 16) {
            Text("Pair with your PC").font(.title2.bold())
            QRScanner { pair($0) }
                .frame(height: 280)
                .clipShape(RoundedRectangle(cornerRadius: 12))
            TextField("Or paste the code", text: $pasted)
                .textFieldStyle(.roundedBorder)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            Button("Pair") { pair(pasted) }.disabled(busy || pasted.isEmpty)
            if let failure { Text(failure).font(.footnote).foregroundStyle(.red) }
        }
        .padding()
    }

    private func pair(_ uri: String) {
        guard !busy else { return }
        busy = true
        failure = nil
        Task {
            do {
                try await Core.shared.pair(uri: uri.trimmingCharacters(in: .whitespacesAndNewlines))
            } catch {
                failure = error.localizedDescription
            }
            busy = false
        }
    }
}

private struct QRScanner: UIViewControllerRepresentable {
    let onCode: (String) -> Void

    func makeUIViewController(context: Context) -> ScannerController {
        let c = ScannerController()
        c.onCode = onCode
        return c
    }

    func updateUIViewController(_ c: ScannerController, context: Context) { c.onCode = onCode }
}

private final class ScannerController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
    var onCode: ((String) -> Void)?
    private let session = AVCaptureSession()
    private var preview: AVCaptureVideoPreviewLayer?

    override func viewDidLoad() {
        super.viewDidLoad()
        guard let device = AVCaptureDevice.default(for: .video),
              let input = try? AVCaptureDeviceInput(device: device),
              session.canAddInput(input)
        else { return }
        session.addInput(input)
        let output = AVCaptureMetadataOutput()
        guard session.canAddOutput(output) else { return }
        session.addOutput(output)
        output.setMetadataObjectsDelegate(self, queue: .main)
        output.metadataObjectTypes = [.qr]
        let layer = AVCaptureVideoPreviewLayer(session: session)
        layer.videoGravity = .resizeAspectFill
        view.layer.addSublayer(layer)
        preview = layer
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        preview?.frame = view.bounds
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        DispatchQueue.global().async { [session] in if !session.isRunning { session.startRunning() } }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        DispatchQueue.global().async { [session] in if session.isRunning { session.stopRunning() } }
    }

    func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput objects: [AVMetadataObject],
                        from connection: AVCaptureConnection) {
        guard let text = (objects.first as? AVMetadataMachineReadableCodeObject)?.stringValue,
              text.hasPrefix("alexia-pair:1")
        else { return }
        onCode?(text)
    }
}
