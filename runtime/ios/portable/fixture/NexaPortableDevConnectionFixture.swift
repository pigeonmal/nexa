import Foundation

@MainActor
enum NexaPortableDevConnectionFixture {
    static func run(
        baselineProgram: Data,
        confirmedDelta: Data,
        rollbackDelta: Data
    ) async -> String {
        do {
            try await verifyConfirmedBaselineAndDelta(
                baselineProgram: baselineProgram,
                delta: confirmedDelta,
                baselineRevision: 40
            )
            try await verifyRollbackDoesNotAcknowledge(
                baselineProgram: baselineProgram,
                delta: rollbackDelta,
                baselineRevision: 60
            )
            try await verifyInjectedMountFailurePreservesLastKnownGood(
                baselineProgram: baselineProgram,
                delta: confirmedDelta,
                baselineRevision: 40
            )
            return "PASS · hello, NXPF/NXPD mounts, ACKs, rollback, mount-failure rollback"
        } catch {
            return "FAIL · \(error.localizedDescription)"
        }
    }

    private static func verifyConfirmedBaselineAndDelta(
        baselineProgram: Data,
        delta: Data,
        baselineRevision: UInt64
    ) async throws {
        let socket = FixtureSocket()
        let connection = makeConnection(socket: socket)
        connection.start()
        try await socket.waitForSentCount(1)
        try expectHello(socket.sentMessages[0])

        socket.receive(.string(try welcome(revision: baselineRevision)))
        socket.receive(.data(baselineFrame(baselineProgram, revision: baselineRevision)))
        try await waitUntil {
            connection.receiver.hasPendingLiveActivation
                && connection.receiver.revision == baselineRevision
                && connection.receiver.presentedSession?.state.mountedProgram != nil
        }
        guard connection.receiver.session == nil,
              connection.receiver.committedRevision == nil,
              socket.sentMessages.count == 1 else {
            throw FixtureFailure("NXPF candidate was exposed as active or acknowledged before mount confirmation")
        }
        guard await connection.confirmMountedCandidate() else {
            throw FixtureFailure("NXPF candidate did not commit after the host mount boundary")
        }
        try await socket.waitForSentCount(2)
        try expectAcknowledgement(socket.sentMessages[1], revision: baselineRevision)

        guard let baselineGeneration = connection.receiver.session?.state.mountedProgram?.generation,
              connection.receiver.committedRevision == baselineRevision else {
            throw FixtureFailure("NXPF mount did not commit its session generation and revision")
        }

        socket.receive(.data(delta))
        try await waitUntil {
            connection.receiver.hasPendingLiveActivation
                && connection.receiver.revision == baselineRevision + 1
                && connection.receiver.presentedSession?.state.mountedProgram?.generation == baselineGeneration + 1
        }
        guard connection.receiver.committedRevision == baselineRevision,
              socket.sentMessages.count == 2 else {
            throw FixtureFailure("NXPD candidate was acknowledged before native mount confirmation")
        }
        guard await connection.confirmMountedCandidate() else {
            throw FixtureFailure("NXPD candidate did not commit after the host mount boundary")
        }
        try await socket.waitForSentCount(3)
        try expectAcknowledgement(socket.sentMessages[2], revision: baselineRevision + 1)
        connection.stop()
    }

    private static func verifyRollbackDoesNotAcknowledge(
        baselineProgram: Data,
        delta: Data,
        baselineRevision: UInt64
    ) async throws {
        let socket = FixtureSocket()
        let connection = makeConnection(socket: socket)
        connection.start()
        try await socket.waitForSentCount(1)
        try expectHello(socket.sentMessages[0])

        socket.receive(.string(try welcome(revision: baselineRevision)))
        socket.receive(.data(baselineFrame(baselineProgram, revision: baselineRevision)))
        try await waitUntil {
            connection.receiver.hasPendingLiveActivation
                && connection.receiver.revision == baselineRevision
                && connection.receiver.presentedSession?.state.mountedProgram != nil
        }
        guard await connection.confirmMountedCandidate() else {
            throw FixtureFailure("rollback scenario baseline did not mount")
        }
        try await socket.waitForSentCount(2)
        try expectAcknowledgement(socket.sentMessages[1], revision: baselineRevision)
        guard let lastKnownGoodGeneration = connection.receiver.session?.state.mountedProgram?.generation else {
            throw FixtureFailure("rollback scenario baseline session is missing")
        }

        socket.receive(.data(delta))
        try await waitUntil {
            connection.receiver.hasPendingLiveActivation
                && connection.receiver.revision == baselineRevision + 1
                && connection.receiver.presentedSession?.state.mountedProgram?.generation == lastKnownGoodGeneration + 1
        }
        guard connection.receiver.committedRevision == baselineRevision,
              socket.sentMessages.count == 2 else {
            throw FixtureFailure("rollback candidate was acknowledged before confirmation")
        }

        connection.stop()
        try await waitUntil {
            !connection.receiver.hasPendingLiveActivation
                && connection.receiver.revision == baselineRevision
                && connection.receiver.session?.state.mountedProgram?.generation == lastKnownGoodGeneration
        }
        guard socket.sentMessages.count == 2,
              connection.receiver.committedRevision == baselineRevision else {
            throw FixtureFailure("rolled-back NXPD candidate was acknowledged or replaced last-known-good")
        }
    }

    private static func verifyInjectedMountFailurePreservesLastKnownGood(
        baselineProgram: Data,
        delta: Data,
        baselineRevision: UInt64
    ) async throws {
        let socket = FixtureSocket()
        let connection = makeConnection(socket: socket)
        connection.start()
        try await socket.waitForSentCount(1)
        try expectHello(socket.sentMessages[0])

        socket.receive(.string(try welcome(revision: baselineRevision)))
        socket.receive(.data(baselineFrame(baselineProgram, revision: baselineRevision)))
        try await waitUntil {
            connection.receiver.hasPendingLiveActivation
                && connection.receiver.presentedSession?.state.mountedProgram != nil
        }
        guard await connection.confirmMountedCandidate(),
              let session = connection.receiver.session,
              let mounted = session.state.mountedProgram else {
            throw FixtureFailure("mount-failure scenario baseline did not mount")
        }
        let generation = mounted.generation
        let stateValues = mounted.stateValues
        let observedBoxes = Dictionary(
            uniqueKeysWithValues: stateValues.compactMap { value -> (NexaPortableStateIdentity, NexaPortableStateBox)? in
                guard let box = session.state.mountedProgram?.bindings
                    .stateBox(forIdentity: value.identity) else { return nil }
                return (value.identity, box)
            }
        )

        session.mountPreparation = { _ in throw FixtureFailure("injected native mount failure") }
        socket.receive(.data(delta))
        try await waitUntil {
            connection.receiver.failureMessage != nil
        }
        session.mountPreparation = nil

        guard let retained = connection.receiver.session?.state.mountedProgram,
              !connection.receiver.hasPendingLiveActivation,
              connection.receiver.committedRevision == baselineRevision,
              retained.generation == generation,
              retained.stateValues == stateValues else {
            throw FixtureFailure("failed mount did not retain the last known good generation, tree, and state")
        }
        for value in stateValues {
            guard retained.bindings.stateBox(forIdentity: value.identity)
                === observedBoxes[value.identity] else {
                throw FixtureFailure("failed mount replaced an unchanged per-identity box")
            }
        }
        connection.stop()
    }

    private static func makeConnection(socket: FixtureSocket) -> NexaPortableDevConnection {
        NexaPortableDevConnection(
            serverURL: "ws://portable-fixture.invalid:8080",
            sessionToken: "fixture-session-token",
            protocolVersion: 1,
            devIRFormatVersion: 1,
            socketFactory: { _ in socket }
        )
    }

    private static func welcome(revision: UInt64) throws -> String {
        let payload: [String: Any] = [
            "type": "welcome",
            "payload": [
                "protocol_version": 1,
                "dev_ir_format_version": 1,
                "update_format": "program_delta_v1",
                "revision": String(revision),
            ],
        ]
        let data = try JSONSerialization.data(withJSONObject: payload)
        return String(decoding: data, as: UTF8.self)
    }

    private static func baselineFrame(_ program: Data, revision: UInt64) -> Data {
        var frame = Data("NXPF".utf8)
        appendLittleEndian(revision, to: &frame)
        appendLittleEndian(UInt32(program.count), to: &frame)
        frame.append(program)
        return frame
    }

    private static func appendLittleEndian(_ value: UInt64, to data: inout Data) {
        for index in 0..<8 { data.append(UInt8(truncatingIfNeeded: value >> (index * 8))) }
    }

    private static func appendLittleEndian(_ value: UInt32, to data: inout Data) {
        for index in 0..<4 { data.append(UInt8(truncatingIfNeeded: value >> (index * 8))) }
    }

    private static func expectHello(_ message: NexaPortableDevSocketMessage) throws {
        guard case let .string(text) = message,
              let data = text.data(using: .utf8),
              let envelope = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              envelope["type"] as? String == "hello",
              let payload = envelope["payload"] as? [String: Any],
              payload["protocol_version"] as? Int == 1,
              payload["dev_ir_format_version"] as? Int == 1,
              payload["session_token"] as? String == "fixture-session-token",
              payload["target"] as? String == "ios",
              payload["update_formats"] as? [String] == ["program_delta_v1"] else {
            throw FixtureFailure("client hello did not match the frozen ProgramDeltaV1 handshake")
        }
    }

    private static func expectAcknowledgement(
        _ message: NexaPortableDevSocketMessage,
        revision: UInt64
    ) throws {
        guard case let .string(text) = message,
              let data = text.data(using: .utf8),
              let envelope = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              envelope["type"] as? String == "acknowledge",
              let payload = envelope["payload"] as? [String: Any],
              payload["revision"] as? String == String(revision) else {
            throw FixtureFailure("connection sent an unexpected acknowledgement")
        }
    }

    private static func waitUntil(
        _ condition: @MainActor () -> Bool
    ) async throws {
        for _ in 0..<10_000 {
            if condition() { return }
            await Task.yield()
        }
        throw FixtureFailure("portable connection did not reach the expected candidate state")
    }

}

@MainActor
private final class FixtureSocket: NexaPortableDevSocket {
    var maximumMessageSize = 0
    private(set) var sentMessages: [NexaPortableDevSocketMessage] = []
    private var incomingMessages: [NexaPortableDevSocketMessage] = []
    private var receiveContinuation: CheckedContinuation<NexaPortableDevSocketMessage, Error>?
    private var isCancelled = false

    func resume() {}

    func receive() async throws -> NexaPortableDevSocketMessage {
        if isCancelled { throw CancellationError() }
        if !incomingMessages.isEmpty { return incomingMessages.removeFirst() }
        return try await withCheckedThrowingContinuation { continuation in
            receiveContinuation = continuation
        }
    }

    func send(_ message: NexaPortableDevSocketMessage) async throws {
        sentMessages.append(message)
    }

    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {
        isCancelled = true
        let pending = receiveContinuation
        receiveContinuation = nil
        pending?.resume(throwing: CancellationError())
    }

    func receive(_ message: NexaPortableDevSocketMessage) {
        if let continuation = receiveContinuation {
            receiveContinuation = nil
            continuation.resume(returning: message)
        } else {
            incomingMessages.append(message)
        }
    }

    func waitForSentCount(_ count: Int) async throws {
        for _ in 0..<10_000 {
            if sentMessages.count >= count { return }
            await Task.yield()
        }
        throw FixtureFailure("portable connection did not send the expected control message")
    }
}

private struct FixtureFailure: LocalizedError {
    let message: String

    init(_ message: String) {
        self.message = message
    }

    var errorDescription: String? { message }
}
