import Foundation

/// Exercises the receiver's transactional NXPF/NXPD path against the real
/// Rust FFI runtime (no simulator, no socket):
/// 1. baseline mounts, then a verified NXPD advances the same session while
///    preserving every untouched per-identity state value and stable node ID;
/// 2. a rejected (compile-error equivalent) delta keeps the previous tree,
///    state, generation, and reports the failure;
/// 3. a native mount failure discards the candidate and keeps the last known
///    good generation, tree, per-identity boxes, and state.
@main
enum NexaPortableDevReceiverHarness {
    private struct MountFailure: Error {}

    @MainActor
    static func main() async throws {
        guard CommandLine.arguments.count == 4,
              let baseline = try? Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1])),
              let confirmedDelta = try? Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[2])),
              let rollbackDelta = try? Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[3])) else {
            fatalError("usage: receiver-harness <baseline.nxb> <confirmed-base40.nxpd> <rollback-base60.nxpd>")
        }
        verifyImageRequestOwnership()
        try await verifyRemoteImageBounds()
        verifyDeltaPreservesMountedState(baseline: baseline, delta: confirmedDelta, revision: 40)
        verifyRejectedAndFailedMountKeepLastKnownGood(
            baseline: baseline,
            rejectedDelta: rollbackDelta,
            mountFailureDelta: rollbackDelta,
            revision: 60
        )
        print("NexaPortableDevReceiverHarness: transactional NXPD apply, preservation, rollback passed")
    }

    private static func verifyRemoteImageBounds() async throws {
        func stream(_ bytes: [UInt8]) -> AsyncStream<UInt8> {
            AsyncStream { output in
                for byte in bytes { _ = output.yield(byte) }
                output.finish()
            }
        }
        let exact = try await NexaPortableRemoteImageLimits.read(stream([1, 2, 3]), limit: 3)
        let tooLong = try await NexaPortableRemoteImageLimits.read(stream([1, 2, 3, 4]), limit: 3)
        let empty = try await NexaPortableRemoteImageLimits.read(stream([]), limit: 3)
        precondition(exact == Data([1, 2, 3]) && tooLong == nil && empty == nil)
        precondition(NexaPortableRemoteImageLimits.accepts(width: 4096, height: 4096))
        precondition(!NexaPortableRemoteImageLimits.accepts(width: 4096, height: 4097))
        precondition(!NexaPortableRemoteImageLimits.accepts(width: 16_385, height: 1))
        precondition(!NexaPortableRemoteImageLimits.accepts(width: 0, height: 1))
        precondition(!NexaPortableRemoteImageLimits.accepts(width: Int.max, height: Int.max))
        let png = Data(base64Encoded: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z/AfAAQAAf8iCjrwAAAAAElFTkSuQmCC")!
        precondition(NexaPortableRemoteImageLimits.hasSafeDimensions(png))
        precondition(!NexaPortableRemoteImageLimits.hasSafeDimensions(Data([1, 2, 3])))
    }

    private static func verifyImageRequestOwnership() {
        let a = URL(string: "https://example.test/a.png")!
        let b = URL(string: "https://example.test/b.png")!
        var request = NexaPortableImageRequestState<String>()
        let first = request.begin(a)
        request.complete("first", attempt: first)
        precondition(request.value(for: a) == "first")
        precondition(request.value(for: b) == nil)

        let second = request.begin(b)
        let third = request.begin(a)
        request.complete("late B", attempt: second)
        request.complete("late first A", attempt: first)
        precondition(request.value(for: a) == nil)
        request.complete("current A", attempt: third)
        precondition(request.value(for: a) == "current A")
        _ = request.begin(nil)
        request.complete("later A", attempt: third)
        precondition(request.value(for: nil) == nil && request.value(for: a) == nil)
    }

    @MainActor
    private static func verifyDeltaPreservesMountedState(
        baseline: Data,
        delta: Data,
        revision: UInt64
    ) {
        let receiver = NexaPortableDevProgramReceiver()
        guard receiver.receive(baselineFrame(baseline, revision: revision)),
              receiver.hasPendingLiveActivation,
              receiver.confirmMountedCandidate(),
              let session = receiver.session,
              let mounted = session.state.mountedProgram else {
            fatalError("NXPF baseline did not mount")
        }
        let generation = mounted.generation
        let state = Dictionary(uniqueKeysWithValues: mounted.stateValues.map { ($0.identity, $0.value) })
        let boxes = Dictionary(
            uniqueKeysWithValues: mounted.stateValues.compactMap { value -> (NexaPortableStateIdentity, NexaPortableStateBox)? in
                guard let box = mounted.bindings.stateBox(forIdentity: value.identity) else { return nil }
                return (value.identity, box)
            }
        )
        let nodes = nodeIDs(mounted.app)

        guard receiver.receiveDeltaFrame(delta),
              receiver.hasPendingLiveActivation,
              receiver.confirmMountedCandidate() else {
            fatalError("verified NXPD delta did not activate")
        }
        guard receiver.session === session,
              let live = session.state.mountedProgram,
              live.generation == generation + 1,
              receiver.committedRevision == revision + 1 else {
            fatalError("NXPD did not advance the mounted session in place")
        }
        let liveState = Dictionary(uniqueKeysWithValues: live.stateValues.map { ($0.identity, $0.value) })
        guard liveState == state else {
            fatalError("NXPD changed per-instance/collection-item state values it did not touch")
        }
        for (identity, box) in boxes {
            guard let liveBox = live.bindings.stateBox(forIdentity: identity),
                  liveBox !== box,
                  live.bindings.value(forIdentity: identity)?.value == box.entry.value else {
                fatalError("NXPD did not isolate the candidate's mutable state boxes")
            }
        }
        guard nodes.isSubset(of: nodeIDs(live.app)) else {
            fatalError("NXPD dropped stable node identities, which would reset focus and scroll")
        }
    }

    @MainActor
    private static func verifyRejectedAndFailedMountKeepLastKnownGood(
        baseline: Data,
        rejectedDelta: Data,
        mountFailureDelta: Data,
        revision: UInt64
    ) {
        let receiver = NexaPortableDevProgramReceiver()
        guard receiver.receive(baselineFrame(baseline, revision: revision)),
              receiver.confirmMountedCandidate(),
              let session = receiver.session,
              let mounted = session.state.mountedProgram else {
            fatalError("NXPF rollback baseline did not mount")
        }
        let generation = mounted.generation
        let state = Dictionary(uniqueKeysWithValues: mounted.stateValues.map { ($0.identity, $0.value) })
        let boxes = Dictionary(
            uniqueKeysWithValues: mounted.stateValues.compactMap { value -> (NexaPortableStateIdentity, NexaPortableStateBox)? in
                guard let box = mounted.bindings.stateBox(forIdentity: value.identity) else { return nil }
                return (value.identity, box)
            }
        )

        // Rejected patch (the native equivalent of a compile error): the
        // active generation, tree, and state stay mounted with an overlay.
        guard !receiver.receiveDeltaFrame(shiftedBase(rejectedDelta)), receiver.failureMessage != nil else {
            fatalError("invalid NXPD delta was not rejected")
        }
        guard receiver.session === session,
              session.state.mountedProgram?.generation == generation,
              !receiver.hasPendingLiveActivation else {
            fatalError("rejected NXPD delta replaced the last known good program")
        }

        var mutatedCandidateProjection = false
        session.mountPreparation = { candidate in
            guard let entry = candidate.stateValues.first(where: { value in
                if case .i32 = value.value { return state[value.identity] == value.value }
                return false
            }), case let .i32(old) = entry.value else {
                fatalError("fixture must have one unchanged I32 state entry")
            }
            let changed = NexaPortableStateValue(identity: entry.identity,
                typeFingerprint: entry.typeFingerprint, value: .i32(old &+ 1))
            let entries = candidate.stateValues.map { $0.identity == entry.identity ? changed : $0 }
            guard candidate.bindings.updateState(entries, keys: [:]),
                  candidate.bindings.value(forIdentity: entry.identity)?.value == changed.value else {
                fatalError("fixture could not mutate the candidate projection")
            }
            mutatedCandidateProjection = true
            throw MountFailure()
        }
        guard !receiver.receiveDeltaFrame(mountFailureDelta), receiver.failureMessage != nil else {
            fatalError("NXPD delta with a failed native mount was not rejected")
        }
        session.mountPreparation = nil
        guard mutatedCandidateProjection,
              receiver.session === session,
              let retained = session.state.mountedProgram,
              retained.generation == generation,
              Dictionary(uniqueKeysWithValues: retained.stateValues.map { ($0.identity, $0.value) }) == state,
              !receiver.hasPendingLiveActivation else {
            fatalError("failed native mount did not retain the last known good generation, tree, and state")
        }
        for value in retained.stateValues {
            guard retained.bindings.stateBox(forIdentity: value.identity) === boxes[value.identity],
                  retained.bindings.value(forIdentity: value.identity)?.value == state[value.identity] else {
                fatalError("failed native mount changed the retained projection")
            }
        }
    }

    private static func baselineFrame(_ program: Data, revision: UInt64) -> Data {
        var frame = Data("NXPF".utf8)
        for index in 0..<8 { frame.append(UInt8(truncatingIfNeeded: revision >> (index * 8))) }
        for index in 0..<4 { frame.append(UInt8(truncatingIfNeeded: UInt32(program.count) >> (index * 8))) }
        frame.append(program)
        return frame
    }

    /// Rewrites the NXPD base/next revisions one step earlier so Rust rejects
    /// the patch without any native mount work.
    private static func shiftedBase(_ delta: Data) -> Data {
        var shifted = delta
        guard shifted.count >= 28 else { return shifted }
        func read(_ offset: Int) -> UInt64 {
            var value: UInt64 = 0
            for index in 0..<8 {
                value |= UInt64(shifted[offset + index]) << (index * 8)
            }
            return value
        }
        func write(_ value: UInt64, at offset: Int) {
            for index in 0..<8 {
                shifted[offset + index] = UInt8(truncatingIfNeeded: value >> (index * 8))
            }
        }
        write(read(12) &- 1, at: 12)
        write(read(20) &- 1, at: 20)
        return shifted
    }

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
}
