#if NEXA_ENABLE_OTA_STORE
import Foundation
import NexaRuntimeFFI

/// Result of selecting, verifying, and mounting one durable OTA startup slot.
@MainActor
enum NexaOTAHostBootstrapResult {
    case ready(
        session: NexaPortableRuntimeSession,
        slot: NexaUpdateSlot,
        releaseSequence: UInt64,
        resources: [NexaUpdateResource]
    )
    case storeFailure(NexaUpdateStoreError)
    case runtimeFailure(NexaFfiStatus)
    case runtimeUnavailable
    case invalidProgram
    case mountFailed
    case recoveryFailed(NexaUpdateStoreError)
}

/// Owns the startup transaction between the durable update ledger and the
/// portable native renderer. A generated host supplies `mount` to publish the
/// session and wait until the first native mount succeeds. The update store
/// confirms candidate health only after that callback returns `true`.
///
/// `NexaUpdateStoreClient` must be configured with the signed-bundle trust
/// policy and the exact host capability allowlist. Bundled baseline bytes are
/// trusted by the containing app signature; selected updates are already
/// authenticated by the store before they reach the Rust `.nxb` verifier.
@MainActor
enum NexaOTAHostBootstrap {
    typealias Mount = @MainActor (
        NexaPortableRuntimeSession,
        NexaUpdateSelection,
        [NexaUpdateResource]
    ) async -> Bool

    private static let maximumRecoveryAttempts = 3

    private enum MountAttempt {
        case mounted(NexaPortableRuntimeSession)
        case failed(NexaOTAHostBootstrapResult)
    }

    /// Selects the store's default NextLaunch slot, verifies its program with
    /// the Rust loader, mounts it through the generated host, and confirms
    /// candidate health only after a successful native mount.
    ///
    /// When a selected candidate or last-known-good program cannot load or
    /// mount, its runtime handles fall out of scope before the store advances
    /// to the next recovery tier. The store's persisted order is candidate →
    /// last-known-good → embedded baseline. A broken embedded baseline is a
    /// terminal host error.
    static func mountStartup(
        using store: NexaUpdateStoreClient,
        mount: Mount
    ) async -> NexaOTAHostBootstrapResult {
        for _ in 0..<maximumRecoveryAttempts {
            let selection: NexaUpdateSelection
            let artifact: NexaUpdateArtifact
            do {
                selection = try await store.selectStartup()
                artifact = try await store.copySelected(for: selection)
            } catch let error as NexaUpdateStoreError {
                return .storeFailure(error)
            } catch {
                return .storeFailure(.invalidConfiguration("unexpected update-store error: \(error)"))
            }

            switch await mountSelected(selection, artifact: artifact, mount: mount) {
            case let .mounted(session):
                if selection.slot == .candidate, selection.healthConfirmation == nil {
                    return .storeFailure(.invalidSelection)
                }
                if let healthToken = selection.healthConfirmation {
                    do {
                        try await store.confirmHealthy(healthToken)
                    } catch let error as NexaUpdateStoreError {
                        return .recoveryFailed(error)
                    } catch {
                        return .recoveryFailed(.invalidConfiguration("unexpected health confirmation error: \(error)"))
                    }
                }
                return .ready(
                    session: session,
                    slot: selection.slot,
                    releaseSequence: selection.releaseSequence,
                    resources: artifact.resources
                )

            case .failed(.runtimeUnavailable):
                return .runtimeUnavailable

            case let .failed(failure):
                return await failAndRecover(
                    selection,
                    store: store,
                    mount: mount,
                    failure: failure
                )
            }
        }
        return .recoveryFailed(.invalidSelection)
    }

    private static func mountSelected(
        _ selection: NexaUpdateSelection,
        artifact: NexaUpdateArtifact,
        mount: Mount
    ) async -> MountAttempt {
        switch NexaPortableRuntimeBootstrap.open(
            program: artifact.program,
            generation: selection.releaseSequence
        ) {
        case let .ready(session):
            guard await mount(session, selection, artifact.resources) else {
                // The failed session is released when this helper returns,
                // before the durable recovery ledger is advanced.
                return .failed(.mountFailed)
            }
            return .mounted(session)
        case let .runtimeFailure(status):
            return .failed(.runtimeFailure(status))
        case .runtimeUnavailable:
            return .failed(.runtimeUnavailable)
        case .invalidProgram:
            return .failed(.invalidProgram)
        }
    }

    private static func failAndRecover(
        _ selection: NexaUpdateSelection,
        store: NexaUpdateStoreClient,
        mount: Mount,
        failure: NexaOTAHostBootstrapResult
    ) async -> NexaOTAHostBootstrapResult {
        guard selection.slot != .baseline else { return failure }
        do {
            try await store.reportActiveFailure()
            return await mountStartup(using: store, mount: mount)
        } catch let error as NexaUpdateStoreError {
            return .recoveryFailed(error)
        } catch {
            return .recoveryFailed(.invalidConfiguration("unexpected recovery error: \(error)"))
        }
    }
}
#endif
