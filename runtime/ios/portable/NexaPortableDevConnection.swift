import Combine
import Foundation

private let nexaPortableDevProgramDeltaFormat = "program_delta_v1"

/// Why the portable transport stopped. The portable root is the only dev
/// root; on fallback it renders this diagnostic instead of any other runtime.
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
            "The Nexa development server did not negotiate program_delta_v1."
        case let .serverRequestedRebuild(reason):
            "The portable runtime could not attach: \(reason)"
        case let .programUnsupported(reason):
            "This program is not supported by the portable runtime: \(reason)"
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
    /// Set when the portable transport cannot proceed. Once set, the socket
    /// loop stops and the root renders only this diagnostic.
    @Published private(set) var fallbackReason: NexaPortableDevFallbackReason?

    private let serverURL: String
    private let sessionToken: String
    private let protocolVersion: Int
    private var socket: NexaPortableDevSocket?
    /// Latency-fence state (mirrors the Android portable connection): when
    /// the server arms frame fences, a confirmed mount also reports
    /// `frame_presented` so save→frame timings cover the portable path.
    private var frameFenceEnabled = false
    private var nextFrameId: UInt64 = 1
    private var wantsConnection = false
    private var connectionTask: Task<Void, Never>?
    private var mountConfirmationContinuation: CheckedContinuation<Bool, Never>?
    private let socketFactory: (URL) -> NexaPortableDevSocket

    init(
        serverURL: String,
        sessionToken: String,
        protocolVersion: Int,
        socketFactory: ((URL) -> NexaPortableDevSocket)? = nil
    ) {
        self.serverURL = serverURL
        self.sessionToken = sessionToken
        self.protocolVersion = protocolVersion
        self.socketFactory = socketFactory ?? { url in
            NexaURLSessionPortableDevSocket(task: URLSession.shared.webSocketTask(with: url))
        }
    }

    func start() {
        wantsConnection = true
        launchConnectionIfNeeded()
    }

    private func launchConnectionIfNeeded() {
        guard wantsConnection, connectionTask == nil, fallbackReason == nil else { return }
        connectionTask = Task { [weak self] in
            await self?.runConnectionLoop()
            self?.connectionTask = nil
            // A new appearance may have called start while stop was still
            // draining the old task. Only then can another loop own the socket.
            if Task.isCancelled {
                self?.launchConnectionIfNeeded()
            }
        }
    }

    func stop() {
        wantsConnection = false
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
        guard let confirmingSocket = socket,
              receiver.confirmMountedCandidate(),
              let revision = receiver.committedRevision else { return false }
        do {
            try await sendAcknowledge(revision, on: confirmingSocket)
        } catch {
            if socket === confirmingSocket {
                statusMessage = "Portable program mounted; acknowledgement will retry after reconnect."
            }
        }
        // A canceled send may finish after a replacement socket is installed.
        // Never release its waiter or send its frame fence for the old mount.
        guard socket === confirmingSocket else { return true }
        finishMountConfirmation(true)
        if frameFenceEnabled {
            do {
                try await sendFramePresented(revision, on: confirmingSocket)
            } catch {
                if socket === confirmingSocket {
                    statusMessage = "Portable program mounted; frame diagnostic could not be sent."
                }
            }
        }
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
                            // only the fallback diagnostic.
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
                        guard await waitForMountConfirmation(on: connection) else {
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
    /// root renders the explicit fallback diagnostic.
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

    private func waitForMountConfirmation(on connection: NexaPortableDevSocket) async -> Bool {
        nonisolated(unsafe) let waitingSocket = connection
        return await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                if Task.isCancelled {
                    continuation.resume(returning: false)
                } else {
                    mountConfirmationContinuation = continuation
                }
            }
        } onCancel: {
            Task { @MainActor [weak self] in
                guard let self, self.socket === waitingSocket else { return }
                self.finishMountConfirmation(false)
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
