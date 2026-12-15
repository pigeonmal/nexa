import Combine
import Foundation

private let nexaPortableDevProgramDeltaFormat = "program_delta_v1"

/// Why the portable transport stopped and the host should select the Dev IR
/// runtime instead. The portable root is the default; this is the explicit,
/// diagnostic-carrying fallback path, never a silent downgrade.
enum NexaPortableDevFallbackReason: Equatable {
    /// The server answered Hello without selecting `program_delta_v1`.
    case notNegotiated
    /// The server asked for a rebuild before a portable baseline mounted.
    case serverRequestedRebuild(String)
    /// The NXPF baseline was rejected and no portable program was mounted.
    case programUnsupported(String)

    var message: String {
        switch self {
        case .notNegotiated:
            "The Nexa development server did not negotiate program_delta_v1. Using the Dev IR runtime."
        case let .serverRequestedRebuild(reason):
            "The portable runtime could not attach: \(reason) Using the Dev IR runtime."
        case let .programUnsupported(reason):
            "This program is not supported by the portable runtime: \(reason) Using the Dev IR runtime."
        }
    }
}

enum NexaPortableDevSocketMessage: Sendable {
    case string(String)
    case data(Data)
}

@MainActor
protocol NexaPortableDevSocket: AnyObject {
    var maximumMessageSize: Int { get set }

    func resume()
    func receive() async throws -> NexaPortableDevSocketMessage
    func send(_ message: NexaPortableDevSocketMessage) async throws
    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?)
}

@MainActor
private final class NexaURLSessionPortableDevSocket: NexaPortableDevSocket {
    private let task: URLSessionWebSocketTask

    init(task: URLSessionWebSocketTask) {
        self.task = task
    }

    var maximumMessageSize: Int {
        get { task.maximumMessageSize }
        set { task.maximumMessageSize = newValue }
    }

    func resume() {
        task.resume()
    }

    func receive() async throws -> NexaPortableDevSocketMessage {
        switch try await task.receive() {
        case let .string(text): .string(text)
        case let .data(data): .data(data)
        @unknown default: throw NexaPortableDevConnectionError.unsupportedFrame
        }
    }

    func send(_ message: NexaPortableDevSocketMessage) async throws {
        switch message {
        case let .string(text): try await task.send(.string(text))
        case let .data(data): try await task.send(.data(data))
        }
    }

    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {
        task.cancel(with: closeCode, reason: reason)
    }
}

/// Authenticated typed-program development transport. A host should use this
/// connection only after its portable runtime and native renderer are present.
/// Observation is Combine, matching the OTA portable session, so the
/// development host keeps the iOS 16 floor shared with OTA hosts.
@MainActor
final class NexaPortableDevConnection: ObservableObject {
    let receiver = NexaPortableDevProgramReceiver()
    @Published private(set) var statusMessage = "Connecting to Nexa…"
    /// Set when the host should render the Dev IR runtime instead. Once set,
    /// the portable socket loop stops and does not reconnect.
    @Published private(set) var fallbackReason: NexaPortableDevFallbackReason?

    private let serverURL: String
    private let sessionToken: String
    private let protocolVersion: Int
    private let devIRFormatVersion: Int
    private var socket: NexaPortableDevSocket?
    /// Latency-fence state (mirrors the Android portable connection): when
    /// the server arms frame fences, a confirmed mount also reports
    /// `frame_presented` so save→frame timings cover the portable path.
    private var frameFenceEnabled = false
    private var nextFrameId: UInt64 = 1
    private var connectionTask: Task<Void, Never>?
    private var mountConfirmationContinuation: CheckedContinuation<Bool, Never>?
    private let socketFactory: (URL) -> NexaPortableDevSocket

    init(
        serverURL: String,
        sessionToken: String,
        protocolVersion: Int,
        devIRFormatVersion: Int,
        socketFactory: ((URL) -> NexaPortableDevSocket)? = nil
    ) {
        self.serverURL = serverURL
        self.sessionToken = sessionToken
        self.protocolVersion = protocolVersion
        self.devIRFormatVersion = devIRFormatVersion
        self.socketFactory = socketFactory ?? { url in
            NexaURLSessionPortableDevSocket(task: URLSession.shared.webSocketTask(with: url))
        }
    }

    func start() {
        guard connectionTask == nil, fallbackReason == nil else { return }
        connectionTask = Task { [weak self] in
            await self?.runConnectionLoop()
            self?.connectionTask = nil
        }
    }

    func stop() {
        connectionTask?.cancel()
        socket?.cancel(with: .goingAway, reason: nil)
        socket = nil
        finishMountConfirmation(false)
        statusMessage = "Disconnected"
    }

    /// Commits the mounted candidate first, then acknowledges only its
    /// committed sequence token. Failed or rolled-back candidates are never
    /// acknowledged to the server.
    @discardableResult
    func confirmMountedCandidate() async -> Bool {
        guard receiver.confirmMountedCandidate(),
              let revision = receiver.committedRevision else { return false }
        if let socket {
            do {
                try await sendAcknowledge(revision, on: socket)
            } catch {
                statusMessage = "Portable program mounted; acknowledgement will retry after reconnect."
            }
            // Release the socket loop as soon as the acknowledge is on the
            // wire: the frame-presented fence is diagnostic and must not
            // delay receiving the next delta. Both messages are token-keyed
            // by revision, so a later frame send cannot alias the next ack.
            finishMountConfirmation(true)
            if frameFenceEnabled {
                do {
                    try await sendFramePresented(revision, on: socket)
                } catch {
                    statusMessage = "Portable program mounted; acknowledgement will retry after reconnect."
                }
            }
            return true
        }
        finishMountConfirmation(true)
        return true
    }

    private func runConnectionLoop() async {
        guard let url = URL(string: serverURL) else {
            statusMessage = "The Nexa development server URL is invalid."
            return
        }
        var retryDelayNanoseconds: UInt64 = 50_000_000
        while !Task.isCancelled, fallbackReason == nil {
            frameFenceEnabled = false
            let connection = socketFactory(url)
            connection.maximumMessageSize = NexaPortableDevProgramFrameDecoder.maximumFrameBytes
            socket = connection
            connection.resume()
            do {
                try await sendHello(on: connection)
                var negotiatedRevision: UInt64?
                receiveLoop: while !Task.isCancelled {
                    // The socket is used only from this MainActor loop and
                    // its cancellation task; the alias keeps Swift 6 region
                    // isolation from rejecting the `sending` closures.
                    nonisolated(unsafe) let cancellableConnection = connection
                    let message = try await withTaskCancellationHandler {
                        try await cancellableConnection.receive()
                    } onCancel: {
                        Task { @MainActor in
                            cancellableConnection.cancel(with: .goingAway, reason: nil)
                        }
                    }
                    switch message {
                    case let .string(text):
                        switch try receiveControl(text) {
                        case let .welcome(revision):
                            negotiatedRevision = revision
                        case .ignored:
                            break
                        case .fallback:
                            break receiveLoop
                        }
                    case let .data(data):
                        guard let negotiatedRevision else {
                            throw NexaPortableDevConnectionError.binaryBeforeWelcome
                        }
                        guard receiver.receive(data) else {
                            if receiver.hasPendingLiveActivation {
                                _ = receiver.rollbackMountedCandidate()
                            }
                            // A rejected baseline with no mounted portable
                            // program means this program is outside the
                            // portable subset: stop and let the host render
                            // the Dev IR fallback with the reason overlay.
                            if receiver.session == nil,
                               let rejection = receiver.baselineRejectionMessage {
                                enterFallback(.programUnsupported(rejection))
                                break receiveLoop
                            }
                            try await requestFullBaseline(on: connection)
                            statusMessage = receiver.failureMessage ?? "Portable update was rejected."
                            continue
                        }
                        if let candidateRevision = receiver.revision,
                           candidateRevision < negotiatedRevision {
                            throw NexaPortableDevConnectionError.revisionRegressed
                        }
                        statusMessage = "Mounting Nexa portable update…"
                        guard await waitForMountConfirmation() else {
                            _ = receiver.rollbackMountedCandidate()
                            if Task.isCancelled { throw CancellationError() }
                            try await requestFullBaseline(on: connection)
                            continue
                        }
                        statusMessage = "Connected to Nexa portable development runtime."
                    @unknown default:
                        throw NexaPortableDevConnectionError.unsupportedFrame
                    }
                }
            } catch is CancellationError {
                break
            } catch {
                if receiver.hasPendingLiveActivation {
                    _ = receiver.rollbackMountedCandidate()
                }
                statusMessage = "Nexa portable development connection ended: \(error)"
            }
            connection.cancel(with: Task.isCancelled ? .goingAway : .normalClosure, reason: nil)
            if socket === connection { socket = nil }
            if fallbackReason != nil { return }
            if !Task.isCancelled {
                try? await Task.sleep(nanoseconds: retryDelayNanoseconds)
                retryDelayNanoseconds = min(retryDelayNanoseconds * 2, 1_000_000_000)
            }
        }
    }

    private func enterFallback(_ reason: NexaPortableDevFallbackReason) {
        guard fallbackReason == nil else { return }
        fallbackReason = reason
        statusMessage = reason.message
        finishMountConfirmation(false)
    }

    private func sendHello(on connection: NexaPortableDevSocket) async throws {
        let payload: [String: Any] = [
            "type": "hello",
            "payload": [
                "protocol_version": protocolVersion,
                "dev_ir_format_version": devIRFormatVersion,
                "session_token": sessionToken,
                "target": "ios",
                "update_formats": [nexaPortableDevProgramDeltaFormat],
            ],
        ]
        try await connection.send(.string(try encode(payload)))
    }

    private enum ControlOutcome {
        case welcome(UInt64)
        case ignored
        case fallback
    }

    /// Returns the negotiated baseline token for Welcome. Other control
    /// messages retain the current negotiated token. A Welcome that does not
    /// select the portable format is a selection outcome, not an error: the
    /// root switches to the explicit Dev IR fallback.
    private func receiveControl(_ text: String) throws -> ControlOutcome {
        guard let data = text.data(using: .utf8),
              let envelope = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let type = envelope["type"] as? String,
              let payload = envelope["payload"] as? [String: Any] else {
            throw NexaPortableDevConnectionError.invalidControlMessage
        }
        switch type {
        case "welcome":
            guard payload["protocol_version"] as? Int == protocolVersion,
                  payload["dev_ir_format_version"] as? Int == devIRFormatVersion,
                  let revisionText = payload["revision"] as? String,
                  let revision = UInt64(revisionText) else {
                throw NexaPortableDevConnectionError.incompatibleWelcome
            }
            guard payload["update_format"] as? String == nexaPortableDevProgramDeltaFormat else {
                enterFallback(.notNegotiated)
                return .fallback
            }
            return .welcome(revision)
        case "rebuild_required":
            let reason = payload["reason"] as? String ?? "The dev host must be rebuilt."
            enterFallback(.serverRequestedRebuild(reason))
            return .fallback
        case "frame_fence":
            frameFenceEnabled = payload["enabled"] as? Bool ?? false
            return .ignored
        default:
            return .ignored
        }
    }

    private func requestFullBaseline(on connection: NexaPortableDevSocket) async throws {
        try await connection.send(.string(try encode(["type": "request_full_module"])))
    }

    private func waitForMountConfirmation() async -> Bool {
        await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                if Task.isCancelled {
                    continuation.resume(returning: false)
                } else {
                    mountConfirmationContinuation = continuation
                }
            }
        } onCancel: {
            Task { @MainActor [weak self] in
                self?.finishMountConfirmation(false)
            }
        }
    }

    private func finishMountConfirmation(_ confirmed: Bool) {
        guard let continuation = mountConfirmationContinuation else { return }
        mountConfirmationContinuation = nil
        continuation.resume(returning: confirmed)
    }

    private func sendFramePresented(_ revision: UInt64, on connection: NexaPortableDevSocket) async throws {
        let frameId = nextFrameId
        nextFrameId &+= 1
        // Static wire shape (revision/frame id are numeric): avoids
        // JSONSerialization + dictionary boxing on the hot ack path.
        let message = "{\"type\":\"frame_presented\",\"payload\":{\"revision\":\"\(revision)\",\"frame_id\":\(frameId)}}"
        try await connection.send(.string(message))
    }

    private func sendAcknowledge(_ revision: UInt64, on connection: NexaPortableDevSocket) async throws {
        let message = "{\"type\":\"acknowledge\",\"payload\":{\"revision\":\"\(revision)\"}}"
        try await connection.send(.string(message))
    }

    private func encode(_ message: [String: Any]) throws -> String {
        let data = try JSONSerialization.data(withJSONObject: message)
        guard let text = String(data: data, encoding: .utf8) else {
            throw NexaPortableDevConnectionError.invalidControlMessage
        }
        return text
    }
}

private enum NexaPortableDevConnectionError: Error {
    case binaryBeforeWelcome
    case revisionRegressed
    case unsupportedFrame
    case invalidControlMessage
    case incompatibleWelcome
    case rebuildRequired(String)
}
