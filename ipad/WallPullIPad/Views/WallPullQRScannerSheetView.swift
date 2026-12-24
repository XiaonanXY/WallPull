import AVFoundation
import CoreImage
import PhotosUI
import SwiftUI
import UIKit
import Vision

// MARK: - Shapes (Zero 2016 neon laser bar; optical aperture + morphing quad + radial ripple)

private struct CutoutApertureShape: Shape {
    let apertureRect: CGRect
    let cornerRadius: CGFloat

    func path(in rect: CGRect) -> Path {
        var path = Path()
        path.addRect(rect)
        if apertureRect.width > 0 && apertureRect.height > 0 {
            let inner = UIBezierPath(roundedRect: apertureRect, cornerRadius: cornerRadius)
            path.addPath(Path(inner.cgPath))
        }
        return path
    }
}

private struct ApertureBracketsShape: Shape {
    let cornerRadius: CGFloat
    let armLength: CGFloat

    func path(in rect: CGRect) -> Path {
        let r = min(cornerRadius, min(rect.width, rect.height) * 0.25)
        let arm = min(armLength, min(rect.width, rect.height) * 0.35 - r)
        var p = Path()

        // Top-Left
        p.move(to: CGPoint(x: rect.minX, y: rect.minY + r + arm))
        p.addLine(to: CGPoint(x: rect.minX, y: rect.minY + r))
        p.addArc(center: CGPoint(x: rect.minX + r, y: rect.minY + r), radius: r, startAngle: .degrees(180), endAngle: .degrees(270), clockwise: false)
        p.addLine(to: CGPoint(x: rect.minX + r + arm, y: rect.minY))

        // Top-Right
        p.move(to: CGPoint(x: rect.maxX - r - arm, y: rect.minY))
        p.addLine(to: CGPoint(x: rect.maxX - r, y: rect.minY))
        p.addArc(center: CGPoint(x: rect.maxX - r, y: rect.minY + r), radius: r, startAngle: .degrees(270), endAngle: .degrees(0), clockwise: false)
        p.addLine(to: CGPoint(x: rect.maxX, y: rect.minY + r + arm))

        // Bottom-Right
        p.move(to: CGPoint(x: rect.maxX, y: rect.maxY - r - arm))
        p.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY - r))
        p.addArc(center: CGPoint(x: rect.maxX - r, y: rect.maxY - r), radius: r, startAngle: .degrees(0), endAngle: .degrees(90), clockwise: false)
        p.addLine(to: CGPoint(x: rect.maxX - r - arm, y: rect.maxY))

        // Bottom-Left
        p.move(to: CGPoint(x: rect.minX + r + arm, y: rect.maxY))
        p.addLine(to: CGPoint(x: rect.minX + r, y: rect.maxY))
        p.addArc(center: CGPoint(x: rect.minX + r, y: rect.maxY - r), radius: r, startAngle: .degrees(90), endAngle: .degrees(180), clockwise: false)
        p.addLine(to: CGPoint(x: rect.minX, y: rect.maxY - r - arm))

        return p
    }
}

private struct AnimatedQuadContour: Shape {
    var p0: CGPoint
    var p1: CGPoint
    var p2: CGPoint
    var p3: CGPoint

    typealias PtData = AnimatablePair<CGFloat, CGFloat>
    typealias AnimatableData = AnimatablePair<AnimatablePair<PtData, PtData>, AnimatablePair<PtData, PtData>>

    var animatableData: AnimatableData {
        get {
            AnimatablePair(
                AnimatablePair(AnimatablePair(p0.x, p0.y), AnimatablePair(p1.x, p1.y)),
                AnimatablePair(AnimatablePair(p2.x, p2.y), AnimatablePair(p3.x, p3.y))
            )
        }
        set {
            p0 = CGPoint(x: newValue.first.first.first, y: newValue.first.first.second)
            p1 = CGPoint(x: newValue.first.second.first, y: newValue.first.second.second)
            p2 = CGPoint(x: newValue.second.first.first, y: newValue.second.first.second)
            p3 = CGPoint(x: newValue.second.second.first, y: newValue.second.second.second)
        }
    }

    func path(in rect: CGRect) -> Path {
        var path = Path()
        let pts = [p0, p1, p2, p3]
        let radius: CGFloat = 10
        for i in 0..<4 {
            let prev = pts[(i + 3) % 4]
            let cur = pts[i]
            let next = pts[(i + 1) % 4]
            let v1 = CGPoint(x: prev.x - cur.x, y: prev.y - cur.y)
            let v2 = CGPoint(x: next.x - cur.x, y: next.y - cur.y)
            let l1 = hypot(v1.x, v1.y)
            let l2 = hypot(v2.x, v2.y)
            let r = min(radius, min(l1, l2) * 0.35)
            guard l1 > 0.01 && l2 > 0.01 else { continue }
            let start = CGPoint(x: cur.x + v1.x / l1 * r, y: cur.y + v1.y / l1 * r)
            let end = CGPoint(x: cur.x + v2.x / l2 * r, y: cur.y + v2.y / l2 * r)
            if i == 0 {
                path.move(to: start)
            } else {
                path.addLine(to: start)
            }
            path.addQuadCurve(to: end, control: cur)
        }
        path.closeSubpath()
        return path
    }
}

private struct OpticalCheckmarkShape: Shape {
    func path(in rect: CGRect) -> Path {
        var p = Path()
        p.move(to: CGPoint(x: rect.minX + rect.width * 0.16, y: rect.minY + rect.height * 0.54))
        p.addLine(to: CGPoint(x: rect.minX + rect.width * 0.41, y: rect.minY + rect.height * 0.78))
        p.addLine(to: CGPoint(x: rect.minX + rect.width * 0.85, y: rect.minY + rect.height * 0.25))
        return p
    }
}

// MARK: - Subtle Dot-Matrix Sweep (echoes Windows ShareQRCard visual language)

private struct DotMatrixPulseOverlay: View {
    let accentColor: Color
    let active: Bool

    var body: some View {
        TimelineView(.animation(paused: !active)) { timeline in
            let t = timeline.date.timeIntervalSinceReferenceDate
            Canvas { ctx, size in
                let cols = 13
                let rows = 13
                let pad: CGFloat = 22
                let stepX = (size.width - pad * 2) / CGFloat(max(1, cols - 1))
                let stepY = (size.height - pad * 2) / CGFloat(max(1, rows - 1))
                let center = CGPoint(x: size.width * 0.5, y: size.height * 0.5)
                let maxDist = hypot(size.width * 0.5, size.height * 0.5)
                let cycle = t.truncatingRemainder(dividingBy: 2.8) / 2.8
                let waveR = CGFloat(cycle) * maxDist * 1.18
                let band: CGFloat = 38

                for r in 0..<rows {
                    for c in 0..<cols {
                        let pt = CGPoint(x: pad + CGFloat(c) * stepX, y: pad + CGFloat(r) * stepY)
                        let dist = hypot(pt.x - center.x, pt.y - center.y)
                        let delta = abs(dist - waveR)
                        let crest = delta < band ? pow(1.0 - delta / band, 1.8) : 0
                        let edgeFade = max(0, 1.0 - dist / (maxDist * 1.05))
                        let baseAlpha = 0.08 * edgeFade
                        let alpha = baseAlpha + Double(crest) * 0.58 * Double(edgeFade)
                        guard alpha > 0.02 else { continue }
                        let dot: CGFloat = 2.0 + crest * 2.2
                        let rect = CGRect(x: pt.x - dot * 0.5, y: pt.y - dot * 0.5, width: dot, height: dot)
                        ctx.fill(
                            Path(ellipseIn: rect),
                            with: .color(crest > 0.25 ? accentColor.opacity(alpha) : Color.white.opacity(alpha))
                        )
                    }
                }
            }
        }
        .allowsHitTesting(false)
    }
}

// MARK: - Camera Hardware Capabilities & Controller

private struct ScannerHardwareState: Equatable {
    var hasCamera: Bool = false
    var hasTorch: Bool = false
    var maxZoom: CGFloat = 1.0
    var authStatus: AVAuthorizationStatus = .notDetermined
}

private final class QRCameraPreviewUIView: UIView, AVCaptureMetadataOutputObjectsDelegate {
    override class var layerClass: AnyClass { AVCaptureVideoPreviewLayer.self }

    var previewLayer: AVCaptureVideoPreviewLayer {
        // Guaranteed by `layerClass`.
        layer as! AVCaptureVideoPreviewLayer
    }

    private let session = AVCaptureSession()
    private let sessionQueue = DispatchQueue(label: "com.wallpull.qrscanner.session", qos: .userInitiated)
    private var captureDevice: AVCaptureDevice?
    private var isConfigured = false
    private var isScanningPaused = false
    private var rotationCoordinatorStorage: AnyObject?
    private var rotationObservation: NSKeyValueObservation?
    private var lastReportedZoom: CGFloat = 1.0

    var onHardwareChange: ((ScannerHardwareState) -> Void)?
    var onCodeDetected: ((String, [CGPoint]) -> Void)?
    var onPinchZoomChange: ((CGFloat) -> Void)?

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .black
        previewLayer.videoGravity = .resizeAspectFill
        previewLayer.session = session

        let pinch = UIPinchGestureRecognizer(target: self, action: #selector(handlePinch(_:)))
        addGestureRecognizer(pinch)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    deinit {
        rotationObservation?.invalidate()
        let capSession = session
        sessionQueue.async {
            if capSession.isRunning {
                capSession.stopRunning()
            }
        }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        applyLegacyOrientationIfNeeded()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        applyLegacyOrientationIfNeeded()
    }

    func startIfAuthorized() {
        let status = AVCaptureDevice.authorizationStatus(for: .video)
        switch status {
        case .authorized:
            configureAndStart(status: status)
        case .notDetermined:
            AVCaptureDevice.requestAccess(for: .video) { [weak self] granted in
                DispatchQueue.main.async {
                    guard let self else { return }
                    if granted {
                        self.configureAndStart(status: .authorized)
                    } else {
                        self.onHardwareChange?(ScannerHardwareState(hasCamera: false, hasTorch: false, maxZoom: 1.0, authStatus: .denied))
                    }
                }
            }
        case .denied, .restricted:
            DispatchQueue.main.async { [weak self] in
                self?.onHardwareChange?(ScannerHardwareState(hasCamera: false, hasTorch: false, maxZoom: 1.0, authStatus: status))
            }
        @unknown default:
            DispatchQueue.main.async { [weak self] in
                self?.onHardwareChange?(ScannerHardwareState(hasCamera: false, hasTorch: false, maxZoom: 1.0, authStatus: .denied))
            }
        }
    }

    func stop() {
        setTorch(on: false)
        sessionQueue.async { [weak self] in
            guard let self, self.session.isRunning else { return }
            self.session.stopRunning()
        }
    }

    func setScanningPaused(_ paused: Bool) {
        isScanningPaused = paused
    }

    func setZoom(_ factor: CGFloat) {
        sessionQueue.async { [weak self] in
            guard let device = self?.captureDevice else { return }
            let upper = min(device.activeFormat.videoMaxZoomFactor, 4.0)
            let clamped = max(1.0, min(factor, upper))
            do {
                try device.lockForConfiguration()
                device.ramp(toVideoZoomFactor: clamped, withRate: 10.0)
                device.unlockForConfiguration()
            } catch {
                // Ignore transient camera lock error.
            }
        }
    }

    func setTorch(on: Bool) {
        sessionQueue.async { [weak self] in
            guard let device = self?.captureDevice, device.hasTorch, device.isTorchAvailable else { return }
            do {
                try device.lockForConfiguration()
                device.torchMode = on ? .on : .off
                device.unlockForConfiguration()
            } catch {
                // Ignore transient torch lock error.
            }
        }
    }

    @objc private func handlePinch(_ gesture: UIPinchGestureRecognizer) {
        guard let device = captureDevice else { return }
        if gesture.state == .began {
            lastReportedZoom = device.videoZoomFactor
        } else if gesture.state == .changed {
            let upper = min(device.activeFormat.videoMaxZoomFactor, 4.0)
            let target = max(1.0, min(lastReportedZoom * gesture.scale, upper))
            do {
                try device.lockForConfiguration()
                device.videoZoomFactor = target
                device.unlockForConfiguration()
                onPinchZoomChange?(target)
            } catch {
                // Ignore lock failure during rapid gestures.
            }
        } else if gesture.state == .ended || gesture.state == .cancelled {
            lastReportedZoom = device.videoZoomFactor
        }
    }

    private func configureAndStart(status: AVAuthorizationStatus) {
        sessionQueue.async { [weak self] in
            guard let self else { return }
            if !self.isConfigured {
                let device = AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: .back)
                    ?? AVCaptureDevice.default(for: .video)
                guard let device, let input = try? AVCaptureDeviceInput(device: device) else {
                    DispatchQueue.main.async {
                        self.onHardwareChange?(ScannerHardwareState(hasCamera: false, hasTorch: false, maxZoom: 1.0, authStatus: status))
                    }
                    return
                }

                self.session.beginConfiguration()
                if self.session.canSetSessionPreset(.high) {
                    self.session.sessionPreset = .high
                }
                if self.session.canAddInput(input) {
                    self.session.addInput(input)
                }
                let metadataOutput = AVCaptureMetadataOutput()
                if self.session.canAddOutput(metadataOutput) {
                    self.session.addOutput(metadataOutput)
                    metadataOutput.setMetadataObjectsDelegate(self, queue: .main)
                    if metadataOutput.availableMetadataObjectTypes.contains(.qr) {
                        metadataOutput.metadataObjectTypes = [.qr]
                    }
                }
                self.session.commitConfiguration()

                if device.isFocusModeSupported(.continuousAutoFocus) {
                    do {
                        try device.lockForConfiguration()
                        device.focusMode = .continuousAutoFocus
                        if device.isAutoFocusRangeRestrictionSupported {
                            device.autoFocusRangeRestriction = .near
                        }
                        device.unlockForConfiguration()
                    } catch {
                        // Continue with default focus mode.
                    }
                }

                self.captureDevice = device
                self.isConfigured = true
                let hw = ScannerHardwareState(
                    hasCamera: true,
                    hasTorch: device.hasTorch,
                    maxZoom: min(device.activeFormat.videoMaxZoomFactor, 4.0),
                    authStatus: status
                )
                DispatchQueue.main.async {
                    self.setupRotationCoordinator(for: device)
                    self.applyLegacyOrientationIfNeeded()
                    self.onHardwareChange?(hw)
                }
            }
            if !self.session.isRunning {
                self.session.startRunning()
            }
        }
    }

    private func setupRotationCoordinator(for device: AVCaptureDevice) {
        if #available(iOS 17.0, *) {
            let coordinator = AVCaptureDevice.RotationCoordinator(device: device, previewLayer: previewLayer)
            rotationCoordinatorStorage = coordinator
            rotationObservation?.invalidate()
            rotationObservation = coordinator.observe(\.videoRotationAngleForHorizonLevelPreview, options: [.initial, .new]) { [weak self] _, change in
                guard let angle = change.newValue else { return }
                DispatchQueue.main.async {
                    guard let conn = self?.previewLayer.connection, conn.isVideoRotationAngleSupported(angle) else { return }
                    conn.videoRotationAngle = angle
                }
            }
        }
    }

    private func applyLegacyOrientationIfNeeded() {
        if #available(iOS 17.0, *) {
            return
        }
        guard let conn = previewLayer.connection, conn.isVideoOrientationSupported else { return }
        let uiOrient = window?.windowScene?.interfaceOrientation ?? .portrait
        switch uiOrient {
        case .landscapeLeft: conn.videoOrientation = .landscapeLeft
        case .landscapeRight: conn.videoOrientation = .landscapeRight
        case .portraitUpsideDown: conn.videoOrientation = .portraitUpsideDown
        default: conn.videoOrientation = .portrait
        }
    }

    func metadataOutput(
        _ output: AVCaptureMetadataOutput,
        didOutput metadataObjects: [AVMetadataObject],
        from connection: AVCaptureConnection
    ) {
        guard !isScanningPaused else { return }
        for obj in metadataObjects {
            guard let readable = obj as? AVMetadataMachineReadableCodeObject,
                  readable.type == .qr,
                  let payload = readable.stringValue,
                  !payload.isEmpty else { continue }
            let transformed = previewLayer.transformedMetadataObject(for: readable) as? AVMetadataMachineReadableCodeObject
            let pts = transformed?.corners ?? []
            onCodeDetected?(payload, pts)
            return
        }
    }
}

private struct QRCameraPreviewRepresentable: UIViewRepresentable {
    let isActive: Bool
    let isScanningPaused: Bool
    let requestedZoom: CGFloat
    let torchOn: Bool
    let onHardwareChange: (ScannerHardwareState) -> Void
    let onCodeDetected: (String, [CGPoint]) -> Void
    let onPinchZoomChange: (CGFloat) -> Void

    final class Coordinator {
        var lastZoom: CGFloat = 1.0
        var lastTorch: Bool = false
        var started: Bool = false
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIView(context: Context) -> QRCameraPreviewUIView {
        let view = QRCameraPreviewUIView()
        view.onHardwareChange = onHardwareChange
        view.onCodeDetected = onCodeDetected
        view.onPinchZoomChange = onPinchZoomChange
        return view
    }

    func updateUIView(_ uiView: QRCameraPreviewUIView, context: Context) {
        uiView.onHardwareChange = onHardwareChange
        uiView.onCodeDetected = onCodeDetected
        uiView.onPinchZoomChange = onPinchZoomChange
        uiView.setScanningPaused(isScanningPaused)

        if isActive && !context.coordinator.started {
            context.coordinator.started = true
            uiView.startIfAuthorized()
        } else if !isActive && context.coordinator.started {
            context.coordinator.started = false
            uiView.stop()
        }

        if abs(context.coordinator.lastZoom - requestedZoom) > 0.04 {
            context.coordinator.lastZoom = requestedZoom
            uiView.setZoom(requestedZoom)
        }
        if context.coordinator.lastTorch != torchOn {
            context.coordinator.lastTorch = torchOn
            uiView.setTorch(on: torchOn)
        }
    }

    static func dismantleUIView(_ uiView: QRCameraPreviewUIView, coordinator: Coordinator) {
        coordinator.started = false
        uiView.stop()
    }
}

// MARK: - Single-Image Photo Library QR Picker (PHPicker + Vision/CIDetector)

private struct QRPhotoPickerSheet: UIViewControllerRepresentable {
    let onDecoded: (String?) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(onDecoded: onDecoded) }

    func makeUIViewController(context: Context) -> PHPickerViewController {
        var config = PHPickerConfiguration(photoLibrary: .shared())
        config.selectionLimit = 1
        config.filter = .images
        let vc = PHPickerViewController(configuration: config)
        vc.delegate = context.coordinator
        return vc
    }

    func updateUIViewController(_ uiViewController: PHPickerViewController, context: Context) {}

    final class Coordinator: NSObject, PHPickerViewControllerDelegate {
        let onDecoded: (String?) -> Void

        init(onDecoded: @escaping (String?) -> Void) {
            self.onDecoded = onDecoded
        }

        func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
            picker.dismiss(animated: true)
            guard let provider = results.first?.itemProvider,
                  provider.canLoadObject(ofClass: UIImage.self) else { return }
            provider.loadObject(ofClass: UIImage.self) { [onDecoded] object, _ in
                guard let image = object as? UIImage else {
                    DispatchQueue.main.async { onDecoded(nil) }
                    return
                }
                Task.detached(priority: .userInitiated) {
                    let result = Self.detectQR(in: image)
                    await MainActor.run { onDecoded(result) }
                }
            }
        }

        nonisolated private static func detectQR(in image: UIImage) -> String? {
            guard let cgImage = image.cgImage else { return nil }
            let request = VNDetectBarcodesRequest()
            request.symbologies = [.qr]
            let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
            if (try? handler.perform([request])) != nil,
               let first = request.results?.first?.payloadStringValue,
               !first.isEmpty {
                return first
            }
            let ciImage = CIImage(cgImage: cgImage)
            let detector = CIDetector(ofType: CIDetectorTypeQRCode, context: nil, options: [CIDetectorAccuracy: CIDetectorAccuracyHigh])
            let features = detector?.features(in: ciImage) ?? []
            return features.compactMap { ($0 as? CIQRCodeFeature)?.messageString }.first { !$0.isEmpty }
        }
    }
}

// MARK: - Main Optical Aperture QR Scanner Sheet

struct WallPullQRScannerSheetView: View {
    @ObservedObject var localSend: LocalSendService
    let accentColor: Color
    let onPairedSuccess: (LocalSendPeer) -> Void
    let onClose: () -> Void
    @EnvironmentObject private var i18n: WallPullI18n

    private enum ScanPhase: Equatable {
        case scanning
        case connecting(String)
        case paired(String)
        case invalid(String)
    }

    @State private var hardware = ScannerHardwareState()
    @State private var phase: ScanPhase = .scanning
    @State private var torchOn = false
    @State private var zoomFactor: CGFloat = 1.0
    @State private var showPhotoPicker = false
    @State private var lockedQuad: [CGPoint]? = nil
    @State private var showLockedQuad = false
    @State private var rippleScale: CGFloat = 0.25
    @State private var rippleOpacity: Double = 0
    @State private var checkProgress: CGFloat = 0
    @State private var breathExpanded = false
    @State private var isCameraActive = true
    @State private var resumeTask: Task<Void, Never>? = nil

    private var isPaused: Bool {
        if case .scanning = phase { return false }
        return true
    }

    private var statusTitle: String {
        switch phase {
        case .scanning:
            return i18n.t.qrHintScanning
        case .connecting(let msg):
            return msg
        case .paired(let alias):
            return i18n.t.qrPaired(alias)
        case .invalid(let msg):
            return msg
        }
    }

    var body: some View {
        GeometryReader { geo in
            let side = min(min(geo.size.width, geo.size.height) * 0.56, 320)
            let apertureRect = CGRect(
                x: (geo.size.width - side) * 0.5,
                y: (geo.size.height - side) * 0.5 - 12,
                width: side,
                height: side
            )
            let cornerRadius: CGFloat = 34
            let defaultQuad = [
                CGPoint(x: apertureRect.minX, y: apertureRect.minY),
                CGPoint(x: apertureRect.maxX, y: apertureRect.minY),
                CGPoint(x: apertureRect.maxX, y: apertureRect.maxY),
                CGPoint(x: apertureRect.minX, y: apertureRect.maxY),
            ]
            let activeQuad = lockedQuad ?? defaultQuad
            let quadCenter = CGPoint(
                x: activeQuad.map(\.x).reduce(0, +) / 4,
                y: activeQuad.map(\.y).reduce(0, +) / 4
            )
            let quadSpan = max(
                hypot(activeQuad[1].x - activeQuad[0].x, activeQuad[1].y - activeQuad[0].y),
                hypot(activeQuad[2].x - activeQuad[1].x, activeQuad[2].y - activeQuad[1].y)
            )

            ZStack {
                Color.black.ignoresSafeArea()

                QRCameraPreviewRepresentable(
                    isActive: isCameraActive,
                    isScanningPaused: isPaused,
                    requestedZoom: zoomFactor,
                    torchOn: torchOn,
                    onHardwareChange: { hw in hardware = hw },
                    onCodeDetected: { payload, corners in
                        handleDetectedPayload(payload, corners: corners, fallbackRect: apertureRect)
                    },
                    onPinchZoomChange: { z in
                        zoomFactor = z
                    }
                )
                .ignoresSafeArea()

                // Soft frosted darkroom scrim with rounded-squircle aperture cutout
                Color.black.opacity(showLockedQuad ? 0.62 : 0.42)
                    .mask(
                        CutoutApertureShape(apertureRect: apertureRect, cornerRadius: cornerRadius)
                            .fill(style: FillStyle(eoFill: true))
                    )
                    .allowsHitTesting(false)
                    .animation(.easeOut(duration: 0.24), value: showLockedQuad)

                // Subtle living dot-matrix pulse inside the aperture (echoes Windows ShareQRCard)
                if phase == .scanning && (hardware.hasCamera || hardware.authStatus == .notDetermined) {
                    DotMatrixPulseOverlay(accentColor: accentColor, active: isCameraActive && phase == .scanning)
                        .frame(width: side, height: side)
                        .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
                        .position(x: apertureRect.midX, y: apertureRect.midY)
                }

                // Breathing rounded corner brackets (fade away smoothly once real quad locks on)
                ApertureBracketsShape(cornerRadius: cornerRadius, armLength: 28)
                    .stroke(
                        Color.white.opacity(showLockedQuad ? 0.0 : 0.92),
                        style: StrokeStyle(lineWidth: 4, lineCap: .round, lineJoin: .round)
                    )
                    .frame(width: side, height: side)
                    .scaleEffect(breathExpanded ? 1.028 : 0.992)
                    .position(x: apertureRect.midX, y: apertureRect.midY)
                    .allowsHitTesting(false)
                    .animation(.easeOut(duration: 0.18), value: showLockedQuad)

                // Elastic spring-snapping quad contour following real QR corners
                if showLockedQuad {
                    let ringColor: Color = {
                        if case .invalid = phase { return Color.orange }
                        return accentColor
                    }()
                    AnimatedQuadContour(
                        p0: activeQuad[0],
                        p1: activeQuad[1],
                        p2: activeQuad[2],
                        p3: activeQuad[3]
                    )
                    .stroke(ringColor, style: StrokeStyle(lineWidth: 4, lineCap: .round, lineJoin: .round))
                    .shadow(color: ringColor.opacity(0.65), radius: 14)
                    .allowsHitTesting(false)

                    // Single radial ripple wave radiating outward from locked QR center
                    Circle()
                        .stroke(ringColor.opacity(rippleOpacity), lineWidth: 3)
                        .frame(width: max(80, quadSpan), height: max(80, quadSpan))
                        .scaleEffect(rippleScale)
                        .position(quadCenter)
                        .allowsHitTesting(false)
                }

                // Center morphing success checkmark
                if case .paired = phase {
                    ZStack {
                        Circle()
                            .fill(accentColor)
                            .frame(width: 78, height: 78)
                            .shadow(color: accentColor.opacity(0.55), radius: 22, y: 6)
                        OpticalCheckmarkShape()
                            .trim(from: 0, to: checkProgress)
                            .stroke(Color.white, style: StrokeStyle(lineWidth: 6.5, lineCap: .round, lineJoin: .round))
                            .frame(width: 38, height: 38)
                    }
                    .position(x: apertureRect.midX, y: apertureRect.midY)
                    .transition(.scale(scale: 0.65).combined(with: .opacity))
                }

                // Permission denied or camera unavailable calm fallback card
                if hardware.authStatus == .denied || hardware.authStatus == .restricted || (hardware.authStatus == .authorized && !hardware.hasCamera) {
                    VStack(spacing: 14) {
                        Image(systemName: hardware.authStatus == .authorized ? "camera.metering.unknown" : "camera.fill")
                            .font(.system(size: 32, weight: .semibold))
                            .foregroundColor(.white.opacity(0.9))
                        Text(hardware.authStatus == .authorized ? i18n.t.qrNoCamera : i18n.t.qrNoPermission)
                            .font(.system(size: 16, weight: .bold, design: .rounded))
                            .foregroundColor(.white)
                        Text(i18n.t.qrFallbackHint)
                            .font(.system(size: 13))
                            .foregroundColor(.white.opacity(0.75))
                            .multilineTextAlignment(.center)
                        HStack(spacing: 10) {
                            if hardware.authStatus != .authorized {
                                Button {
                                    if let url = URL(string: UIApplication.openSettingsURLString) {
                                        UIApplication.shared.open(url)
                                    }
                                } label: {
                                    Text(i18n.t.qrOpenSettings)
                                        .font(.system(size: 13.5, weight: .semibold))
                                        .foregroundColor(.white)
                                        .padding(.horizontal, 16)
                                        .frame(height: 36)
                                        .background(accentColor, in: Capsule())
                                }
                                .buttonStyle(StickerPressButtonStyle())
                            }
                            Button {
                                showPhotoPicker = true
                            } label: {
                                Text(i18n.t.qrFromGallery)
                                    .font(.system(size: 13.5, weight: .semibold))
                                    .foregroundColor(.white)
                                    .padding(.horizontal, 16)
                                    .frame(height: 36)
                                    .background(Color.white.opacity(0.18), in: Capsule())
                            }
                            .buttonStyle(StickerPressButtonStyle())
                        }
                    }
                    .padding(24)
                    .frame(maxWidth: 320)
                    .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 24, style: .continuous).strokeBorder(Color.white.opacity(0.16), lineWidth: 1))
                    .position(x: apertureRect.midX, y: apertureRect.midY)
                }

                // Top status pill + floating bottom control dock
                VStack {
                    HStack {
                        Spacer()
                        statusPill
                        Spacer()
                    }
                    .padding(.top, 42)

                    Spacer()

                    bottomDock
                        .padding(.bottom, 40)
                }
                .padding(.horizontal, 24)
            }
        }
        .ignoresSafeArea()
        .preferredColorScheme(.dark)
        .sheet(isPresented: $showPhotoPicker) {
            QRPhotoPickerSheet { decoded in
                guard let decoded, !decoded.isEmpty else {
                    triggerInvalidFeedback(i18n.t.qrGalleryEmpty)
                    return
                }
                handleDetectedPayload(decoded, corners: [], fallbackRect: CGRect(x: 0, y: 0, width: 1, height: 1), fromGallery: true)
            }
        }
        .onAppear {
            isCameraActive = true
            withAnimation(.easeInOut(duration: 1.85).repeatForever(autoreverses: true)) {
                breathExpanded = true
            }
        }
        .onDisappear {
            resumeTask?.cancel()
            resumeTask = nil
            isCameraActive = false
            torchOn = false
        }
    }

    private var statusPill: some View {
        HStack(spacing: 8) {
            switch phase {
            case .scanning:
                Circle()
                    .fill(accentColor)
                    .frame(width: 7, height: 7)
            case .connecting:
                ProgressView()
                    .progressViewStyle(CircularProgressViewStyle(tint: .white))
                    .scaleEffect(0.75)
            case .paired:
                Image(systemName: "checkmark.circle.fill")
                    .font(.system(size: 14, weight: .bold))
                    .foregroundColor(.green)
            case .invalid:
                Image(systemName: "exclamationmark.triangle.fill")
                    .font(.system(size: 13, weight: .bold))
                    .foregroundColor(.orange)
            }
            Text(statusTitle)
                .font(.system(size: 13.5, weight: .semibold, design: .rounded))
                .foregroundColor(.white)
                .lineLimit(1)
        }
        .padding(.horizontal, 16)
        .frame(height: 38)
        .background(.ultraThinMaterial, in: Capsule())
        .overlay(Capsule().strokeBorder(Color.white.opacity(0.16), lineWidth: 1))
        .shadow(color: .black.opacity(0.35), radius: 14, y: 6)
        .animation(.spring(response: 0.3, dampingFraction: 0.85), value: phase)
    }

    private var bottomDock: some View {
        HStack(spacing: 8) {
            dockButton(icon: "photo.on.rectangle.angled", label: i18n.t.qrGalleryBtn) {
                showPhotoPicker = true
            }

            if hardware.hasCamera && hardware.maxZoom >= 1.8 {
                let zoomed = zoomFactor >= 1.6
                Button {
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    withAnimation(.spring(response: 0.25, dampingFraction: 0.82)) {
                        zoomFactor = zoomed ? 1.0 : 2.0
                    }
                } label: {
                    Text(zoomed ? "2×" : "1×")
                        .font(.system(size: 13, weight: .bold, design: .rounded))
                        .foregroundColor(zoomed ? .black : .white)
                        .frame(width: 44, height: 40)
                        .background(zoomed ? Color.white : Color.white.opacity(0.12), in: Capsule())
                }
                .buttonStyle(StickerPressButtonStyle())
            }

            if hardware.hasTorch {
                Button {
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    torchOn.toggle()
                } label: {
                    Image(systemName: torchOn ? "flashlight.on.fill" : "flashlight.off.fill")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundColor(torchOn ? .black : .white)
                        .frame(width: 44, height: 40)
                        .background(torchOn ? Color.white : Color.white.opacity(0.12), in: Circle())
                }
                .buttonStyle(StickerPressButtonStyle())
            }

            Rectangle()
                .fill(Color.white.opacity(0.18))
                .frame(width: 1, height: 20)
                .padding(.horizontal, 2)

            Button {
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                onClose()
            } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 14, weight: .bold))
                    .foregroundColor(.white)
                    .frame(width: 40, height: 40)
                    .background(Color.white.opacity(0.14), in: Circle())
            }
            .buttonStyle(StickerPressButtonStyle())
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .background(.ultraThinMaterial, in: Capsule())
        .overlay(Capsule().strokeBorder(Color.white.opacity(0.16), lineWidth: 1))
        .shadow(color: .black.opacity(0.45), radius: 22, y: 10)
    }

    private func dockButton(icon: String, label: String, action: @escaping () -> Void) -> some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            action()
        } label: {
            HStack(spacing: 6) {
                Image(systemName: icon)
                    .font(.system(size: 14, weight: .semibold))
                Text(label)
                    .font(.system(size: 13.5, weight: .semibold, design: .rounded))
            }
            .foregroundColor(.white)
            .padding(.horizontal, 14)
            .frame(height: 40)
            .background(Color.white.opacity(0.12), in: Capsule())
        }
        .buttonStyle(StickerPressButtonStyle())
    }

    private func fireRipple() {
        rippleScale = 0.72
        rippleOpacity = 0.92
        withAnimation(.easeOut(duration: 0.65)) {
            rippleScale = 1.95
            rippleOpacity = 0
        }
    }

    private func handleDetectedPayload(
        _ raw: String,
        corners: [CGPoint],
        fallbackRect: CGRect,
        fromGallery: Bool = false
    ) {
        guard !isPaused else { return }
        guard let parsed = LocalSendService.parseWallPullQRPayload(raw) else {
            triggerInvalidFeedback(i18n.t.qrInvalid)
            return
        }

        Haptics.impact(.medium)
        if !fromGallery && fallbackRect.width > 10 {
            let startPts = [
                CGPoint(x: fallbackRect.minX, y: fallbackRect.minY),
                CGPoint(x: fallbackRect.maxX, y: fallbackRect.minY),
                CGPoint(x: fallbackRect.maxX, y: fallbackRect.maxY),
                CGPoint(x: fallbackRect.minX, y: fallbackRect.maxY),
            ]
            let targetPts = corners.count == 4 ? corners : [
                CGPoint(x: fallbackRect.minX + 18, y: fallbackRect.minY + 18),
                CGPoint(x: fallbackRect.maxX - 18, y: fallbackRect.minY + 18),
                CGPoint(x: fallbackRect.maxX - 18, y: fallbackRect.maxY - 18),
                CGPoint(x: fallbackRect.minX + 18, y: fallbackRect.maxY - 18),
            ]
            lockedQuad = startPts
            showLockedQuad = true
            DispatchQueue.main.async {
                withAnimation(.spring(response: 0.28, dampingFraction: 0.76)) {
                    lockedQuad = targetPts
                }
            }
            fireRipple()
        }

        phase = .connecting(i18n.t.qrConnecting(parsed.host))
        Task {
            let outcome = await localSend.connectAndPairFromQR(
                raw,
                onConnecting: { host in phase = .connecting(i18n.t.qrConnecting(host)) },
                onVerifyingPin: { phase = .connecting(i18n.t.qrVerifyingPin) },
                needsPinToast: { alias in i18n.t.qrNeedsPinToast(alias) }
            )
            await MainActor.run {
                switch outcome {
                case .paired(let peer):
                    Haptics.notify(.success)
                    withAnimation(.spring(response: 0.34, dampingFraction: 0.76)) {
                        phase = .paired(peer.alias)
                    }
                    checkProgress = 0
                    withAnimation(.easeOut(duration: 0.32).delay(0.08)) {
                        checkProgress = 1
                    }
                    fireRipple()
                    resumeTask?.cancel()
                    resumeTask = Task {
                        try? await Task.sleep(nanoseconds: 850_000_000)
                        guard !Task.isCancelled else { return }
                        await MainActor.run {
                            onPairedSuccess(peer)
                            onClose()
                        }
                    }
                case .connectedNeedsPin(let peer):
                    Haptics.notify(.success)
                    localSend.pairingRequiredPeer = peer
                    onClose()
                case .pinRejected(let peer, let msg):
                    Haptics.notify(.warning)
                    localSend.pairingRequiredPeer = peer
                    triggerInvalidFeedback(msg)
                    resumeTask?.cancel()
                    resumeTask = Task {
                        try? await Task.sleep(nanoseconds: 950_000_000)
                        guard !Task.isCancelled else { return }
                        await MainActor.run { onClose() }
                    }
                case .invalidQR:
                    triggerInvalidFeedback(i18n.t.qrInvalid)
                case .unreachable(let host):
                    triggerInvalidFeedback(i18n.t.qrUnreachable(host))
                }
            }
        }
    }

    private func triggerInvalidFeedback(_ msg: String) {
        Haptics.notify(.warning)
        phase = .invalid(msg)
        resumeTask?.cancel()
        resumeTask = Task {
            try? await Task.sleep(nanoseconds: 1_350_000_000)
            guard !Task.isCancelled else { return }
            await MainActor.run {
                withAnimation(.easeOut(duration: 0.22)) {
                    showLockedQuad = false
                    lockedQuad = nil
                    phase = .scanning
                }
            }
        }
    }
}
