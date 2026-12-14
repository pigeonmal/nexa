import Foundation
import Observation

private let nexaPortableDevProgramDeltaFormat = "program_delta_v1"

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
@MainActor
@Observable
final class NexaPortableDevConnection {
    let receiver = NexaPortableDevProgramReceiver()
    private(set) var statusMessage = "Connecting to Nexa…"

    private let serverURL: String
    private let sessionToken: String
    private let protocolVersion: Int
    private let devIRFormatVersion: Int
    private var socket: NexaPortableDevSocket?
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
        guard connectionTask == nil else { return }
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
        while !Task.isCancelled {
            let connection = socketFactory(url)
            connection.maximumMessageSize = NexaPortableDevProgramFrameDecoder.maximumFrameBytes
            socket = connection
            connection.resume()
            do {
                try await sendHello(on: connection)
                var negotiatedRevision: UInt64?
                while !Task.isCancelled {
                    let message = try await withTaskCancellationHandler {
                        try await connection.receive()
                    } onCancel: {
                        Task { @MainActor in
                            connection.cancel(with: .goingAway, reason: nil)
                        }
                    }
                    switch message {
                    case let .string(text):
                        if let revision = try receiveControl(text) {
                            negotiatedRevision = revision
                        }
                    case let .data(data):
                        guard let negotiatedRevision else {
                            throw NexaPortableDevConnectionError.binaryBeforeWelcome
                        }
                        guard receiver.receive(data) else {
                            if receiver.hasPendingLiveActivation {
                                _ = receiver.rollbackMountedCandidate()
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
            if !Task.isCancelled {
                try? await Task.sleep(nanoseconds: retryDelayNanoseconds)
                retryDelayNanoseconds = min(retryDelayNanoseconds * 2, 1_000_000_000)
            }
        }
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

    /// Returns the negotiated baseline token for Welcome. Other control
    /// messages retain the current negotiated token.
    private func receiveControl(_ text: String) throws -> UInt64? {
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
                  payload["update_format"] as? String == nexaPortableDevProgramDeltaFormat,
                  let revisionText = payload["revision"] as? String,
                  let revision = UInt64(revisionText) else {
                throw NexaPortableDevConnectionError.incompatibleWelcome
            }
            return revision
        case "rebuild_required":
            let reason = payload["reason"] as? String ?? "The dev host must be rebuilt."
            statusMessage = reason
            throw NexaPortableDevConnectionError.rebuildRequired(reason)
        default:
            return nil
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

    private func sendAcknowledge(_ revision: UInt64, on connection: NexaPortableDevSocket) async throws {
        let message: [String: Any] = [
            "type": "acknowledge",
            "payload": ["revision": String(revision)],
        ]
        try await connection.send(.string(try encode(message)))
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
