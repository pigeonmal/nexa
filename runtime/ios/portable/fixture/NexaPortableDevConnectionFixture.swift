import Foundation
import SwiftUI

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
            try await verifyImmediateReappearReconnects(baselineProgram: baselineProgram)
            try await verifyPortableFallbackWhenNotNegotiated()
            try await verifyRebuildRequiredFallsBack()
            try await verifyUnsupportedBaselineFallsBack()
            return "PASS · hello, NXPF/NXPD mounts, ACKs, rollback, mount-failure rollback, explicit portable fallback diagnostic"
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
              let baselineSession = connection.receiver.session,
              let baselineMount = baselineSession.state.mountedProgram,
              connection.receiver.committedRevision == baselineRevision else {
            throw FixtureFailure("NXPF mount did not commit its session generation and revision")
        }
        let baselineState = Dictionary(
            uniqueKeysWithValues: baselineMount.stateValues.map { ($0.identity, $0.value) }
        )
        let baselineBoxes = Dictionary(
            uniqueKeysWithValues: baselineMount.stateValues.compactMap { value -> (NexaPortableStateIdentity, NexaPortableStateBox)? in
                guard let box = baselineMount.bindings.stateBox(forIdentity: value.identity) else { return nil }
                return (value.identity, box)
            }
        )
        let baselineNodes = nodeIDs(baselineMount.app)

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
        guard connection.receiver.session === baselineSession,
              let liveMount = baselineSession.state.mountedProgram,
              liveMount.generation == baselineGeneration + 1 else {
            throw FixtureFailure("NXPD replaced the mounted session instead of advancing it in place")
        }
        let liveState = Dictionary(
            uniqueKeysWithValues: liveMount.stateValues.map { ($0.identity, $0.value) }
        )
        guard liveState == baselineState else {
            throw FixtureFailure("NXPD lost per-instance or collection-item state values it did not change")
        }
        for (identity, box) in baselineBoxes {
            guard let liveBox = liveMount.bindings.stateBox(forIdentity: identity),
                  liveBox !== box, liveBox.value == box.value else {
                throw FixtureFailure("NXPD did not isolate unchanged mutable boxes across runtime owners")
            }
        }
        guard baselineNodes.isSubset(of: nodeIDs(liveMount.app)) else {
            throw FixtureFailure("NXPD dropped stable node identities, which would reset focus and scroll")
        }
        connection.stop()
    }

    private static func verifyPortableFallbackWhenNotNegotiated() async throws {
        let socket = FixtureSocket()
        let connection = makeConnection(socket: socket)
        connection.start()
        try await socket.waitForSentCount(1)
        try expectHello(socket.sentMessages[0])

        socket.receive(.string(try welcome(revision: 7, updateFormat: "dev_ir")))
        try await waitUntil { connection.fallbackReason == .notNegotiated }
        guard connection.receiver.presentedSession == nil,
              connection.fallbackReason?.message.contains("program_delta_v1") == true,
              connection.statusMessage == connection.fallbackReason?.message,
              socket.sentMessages.count == 1 else {
            throw FixtureFailure("a non-portable Welcome mounted or acknowledged a portable program")
        }
        connection.stop()
    }

    private static func verifyRebuildRequiredFallsBack() async throws {
        let socket = FixtureSocket()
        let connection = makeConnection(socket: socket)
        connection.start()
        try await socket.waitForSentCount(1)
        try expectHello(socket.sentMessages[0])

        socket.receive(.string(#"{"type":"rebuild_required","payload":{"reason":"No portable baseline is installed for Ios; rebuild the dev host."}}"#))
        try await waitUntil {
            if case .serverRequestedRebuild = connection.fallbackReason { return true }
            return false
        }
        connection.stop()
    }

    private static func verifyUnsupportedBaselineFallsBack() async throws {
        let socket = FixtureSocket()
        let connection = makeConnection(socket: socket)
        connection.start()
        try await socket.waitForSentCount(1)
        try expectHello(socket.sentMessages[0])

        socket.receive(.string(try welcome(revision: 40)))
        socket.receive(.data(baselineFrame(Data([0x01]), revision: 40)))
        try await waitUntil {
            if case .programUnsupported = connection.fallbackReason { return true }
            return false
        }
        guard connection.receiver.presentedSession == nil,
              socket.sentMessages.count == 1 else {
            throw FixtureFailure("an unsupported baseline was mounted or acknowledged")
        }
        connection.stop()
    }

    /// Stable node identities are the native focus/scroll identity inputs.
    private static func nodeIDs(_ program: NexaPortableAppProgram) -> Set<UInt64> {
        var ids = Set<UInt64>()
        func visit(_ node: NexaPortableNode) {
            ids.insert(node.id)
            switch node {
            case let .navigateLabel(_, label, _):
                visit(label)
            case .text, .button, .navigate:
                break
            case let .image(_, _, _, _, _, _, _, placeholder):
                if let placeholder { visit(placeholder) }
            case let .column(_, _, children), let .row(_, _, children), let .stack(_, children):
                children.forEach(visit)
            case let .branch(_, _, child), let .styled(_, _, child), let .componentRef(_, _, child):
                visit(child)
            case let .virtualizedCount(_, _, rowTemplate, _):
                visit(rowTemplate)
            case let .virtualizedSections(_, _, _, headerTemplates, rowTemplate):
                headerTemplates.forEach(visit)
                visit(rowTemplate)
            }
        }
        program.screens.forEach { visit($0.content) }
        return ids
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

    private static func verifyImmediateReappearReconnects(baselineProgram: Data) async throws {
        let first = FixtureSocket()
        let second = FixtureSocket()
        var created = 0
        let connection = NexaPortableDevConnection(
            serverURL: "ws://portable-fixture.invalid:8080",
            sessionToken: "fixture-session-token",
            protocolVersion: 1,
            socketFactory: { _ in
                created += 1
                return created == 1 ? first : second
            }
        )
        defer { connection.stop() }
        connection.start()
        try await first.waitForSentCount(1)
        first.receive(.string(try welcome(revision: 40)))
        first.receive(.data(baselineFrame(baselineProgram, revision: 40)))
        try await waitUntil { connection.receiver.hasPendingLiveActivation }
        connection.stop()
        connection.start() // Same actor turn, old task is still unwinding.
        connection.start() // Coalesces without creating a third socket.
        try await second.waitForSentCount(1)
        try expectHello(second.sentMessages[0])
        guard created == 2, !connection.receiver.hasPendingLiveActivation,
              connection.receiver.committedRevision == nil, first.sentMessages.count == 1 else {
            throw FixtureFailure("canceled socket did not finish rollback before the replacement started")
        }
        second.receive(.string(try welcome(revision: 41)))
        second.receive(.data(baselineFrame(baselineProgram, revision: 41)))
        try await waitUntil {
            connection.receiver.hasPendingLiveActivation && connection.receiver.revision == 41
        }
        guard await connection.confirmMountedCandidate() else {
            throw FixtureFailure("replacement candidate did not mount")
        }
        try await second.waitForSentCount(2)
        try expectAcknowledgement(second.sentMessages[1], revision: 41)
    }

    private static func makeConnection(socket: FixtureSocket) -> NexaPortableDevConnection {
        NexaPortableDevConnection(
            serverURL: "ws://portable-fixture.invalid:8080",
            sessionToken: "fixture-session-token",
            protocolVersion: 1,
            socketFactory: { _ in socket }
        )
    }

    private static func welcome(
        revision: UInt64,
        updateFormat: String = "program_delta_v1"
    ) throws -> String {
        let payload: [String: Any] = [
            "type": "welcome",
            "payload": [
                "protocol_version": 1,
                "update_format": updateFormat,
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
              payload["dev_ir_format_version"] == nil,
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
