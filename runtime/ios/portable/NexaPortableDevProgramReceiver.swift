import Combine
import Foundation

/// Applies the typed binary update stream to an isolated portable session.
/// The socket/host owns reconnect policy; this receiver owns NXPF/NXPD safety
/// and keeps the previous live runtime until SwiftUI confirms a candidate.
/// Observation is the same Combine pipeline the OTA portable session uses
/// (`NexaPortableRuntimeSession: ObservableObject`), so development and OTA
/// hosts share the iOS 16 floor; `sessions` publishes on every stage,
/// confirm, or rollback of the baseline slot.
@MainActor
final class NexaPortableDevProgramReceiver: ObservableObject {
    @Published private(set) var sessions = NexaPortableDevBaselineSlot<NexaPortableRuntimeSession>()
    @Published private(set) var failureMessage: String?
    /// Set when the most recent NXPF was rejected while no portable program
    /// was mounted. The connection uses this to select the explicit Dev IR
    /// fallback instead of retrying a program outside the portable subset.
    @Published private(set) var baselineRejectionMessage: String?
    private var pendingDeltaBaseRevision: UInt64?

    /// Currently confirmed program, retained while an NXPF candidate mounts.
    var session: NexaPortableRuntimeSession? { sessions.active }
    /// Session the host should render. An NXPF candidate is staged here while
    /// `session` continues to refer to the prior known-good program.
    var presentedSession: NexaPortableRuntimeSession? { sessions.displayed }
    var revision: UInt64? { sessions.displayedRevision }
    /// Revision whose native mount has been confirmed and may be acknowledged
    /// to the development server.
    var committedRevision: UInt64? { sessions.acknowledgementRevision }
    var hasPendingLiveActivation: Bool { sessions.hasPendingRevision }

    @discardableResult
    func receive(_ frame: Data) -> Bool {
        guard !hasPendingLiveActivation else {
            failureMessage = "The previous portable update has not been confirmed by the host."
            return false
        }

        let decoded: NexaPortableDevProgramFrame
        do {
            decoded = try NexaPortableDevProgramFrameDecoder.decode(frame)
        } catch {
            failureMessage = "Invalid portable development frame: \(error)"
            return false
        }

        switch decoded {
        case let .baseline(nextRevision, program):
            guard let nextGeneration = nextGeneration() else {
                failureMessage = "Portable runtime generation is exhausted."
                return false
            }
            switch NexaPortableRuntimeBootstrap.open(
                program: program,
                generation: nextGeneration,
                revision: nextRevision
            ) {
            case let .ready(nextSession):
                guard sessions.stage(nextSession, revision: nextRevision) else {
                    failureMessage = "A portable baseline candidate is already awaiting host confirmation."
                    return false
                }
                failureMessage = nil
                baselineRejectionMessage = nil
                return true
            case let .runtimeFailure(status):
                failureMessage = "Portable baseline verification failed (FFI status \(status.rawValue))."
            case .runtimeUnavailable:
                failureMessage = "The portable runtime could not be created."
            case .invalidProgram:
                failureMessage = "The portable baseline is not supported by this host."
            }
            if sessions.active == nil {
                baselineRejectionMessage = failureMessage
            }
            return false

        case let .delta(delta):
            return receiveDelta(delta)
        }
    }

    /// Network-free development entry: accepts exactly one bounded NXPD
    /// ProgramDelta frame and applies it transactionally to the mounted
    /// session. The socket owner can call this directly (tests, embedded
    /// tooling, or a local file replay) without any connection state.
    @discardableResult
    func receiveDeltaFrame(_ frame: Data) -> Bool {
        guard !hasPendingLiveActivation else {
            failureMessage = "The previous portable update has not been confirmed by the host."
            return false
        }
        guard case let .delta(delta) = try? NexaPortableDevProgramFrameDecoder.decode(frame) else {
            failureMessage = "Expected a bounded NXPD program delta frame."
            return false
        }
        return receiveDelta(delta)
    }

    private func receiveDelta(_ delta: Data) -> Bool {
        guard let session, let activeRevision = sessions.activeRevision else {
            failureMessage = "A portable baseline is required before a program delta."
            return false
        }
        guard activeRevision < UInt64.max else {
            failureMessage = "Portable patch revision is exhausted."
            return false
        }
        guard session.activateLive(delta: delta) else {
            failureMessage = "Portable program delta verification or native preparation failed."
            return false
        }
        guard sessions.stageRevision(activeRevision + 1) else {
            _ = session.rollbackLiveActivation()
            failureMessage = "A portable update is already awaiting host confirmation."
            return false
        }
        pendingDeltaBaseRevision = activeRevision
        failureMessage = nil
        return true
    }

    /// Call after the newly mounted generation has reached the host's render
    /// boundary. Until then the receiver retains a rollback runtime.
    @discardableResult
    func confirmMountedCandidate() -> Bool {
        if sessions.hasCandidate {
            guard sessions.confirmCandidate() else { return false }
            failureMessage = nil
            return true
        }
        guard pendingDeltaBaseRevision != nil, let session,
              session.confirmLiveActivationHealthy() else { return false }
        guard sessions.confirmCandidate() else { return false }
        pendingDeltaBaseRevision = nil
        failureMessage = nil
        return true
    }

    @discardableResult
    func rollbackMountedCandidate() -> Bool {
        if sessions.hasCandidate {
            guard sessions.rollbackCandidate() else { return false }
            failureMessage = "Portable baseline was rejected; the last known good runtime remains active."
            return true
        }
        guard pendingDeltaBaseRevision != nil, let session,
              session.rollbackLiveActivation() else { return false }
        _ = sessions.rollbackCandidate()
        pendingDeltaBaseRevision = nil
        failureMessage = "Portable update was rolled back to the last known good runtime."
        return true
    }

    private func nextGeneration() -> UInt64? {
        let current = sessions.active?.state.mountedProgram?.generation ?? 0
        let (next, overflow) = current.addingReportingOverflow(1)
        return overflow || next == 0 ? nil : next
    }
}
