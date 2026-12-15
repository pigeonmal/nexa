import Foundation
import NexaRuntimeFFI

enum NexaPortableBootstrapResult {
    case ready(NexaPortableRuntimeSession)
    case runtimeFailure(NexaFfiStatus)
    case runtimeUnavailable
    case invalidProgram
}

extension NexaPortableRuntime {
    /// Seeds this just-loaded program's VM state from one bounded NXVS
    /// snapshot (generation = `generation`, state revision =
    /// `expectedStateRevision`) before the first invoke or render. The
    /// Rust runtime decodes and reconciles atomically; any failure leaves
    /// the loaded initializer state untouched. See
    /// `nexa_runtime_seed_state_snapshot_v1` in the FFI header for the
    /// full contract (single-use, pre-invoke only).
    func seedStateSnapshot(
        _ snapshot: Data,
        expectedGeneration: UInt64,
        expectedStateRevision: UInt64
    ) -> NexaFfiStatus {
        guard let length = UInt32(exactly: snapshot.count), !snapshot.isEmpty else {
            return NEXA_FFI_INVALID_COUNT
        }
        return snapshot.withUnsafeBytes { buffer in
            nexa_runtime_seed_state_snapshot_v1(
                bindingHandle,
                buffer.baseAddress?.assumingMemoryBound(to: UInt8.self),
                length,
                expectedGeneration,
                expectedStateRevision
            )
        }
    }
}

/// Creates the first portable runtime from a bounded program image.
///
/// The Rust loader checks `.nxb` structure, digests, indexes, and bytecode
/// before activation. This does not verify an OTA signature or TUF metadata;
/// callers handling downloaded updates must pass bytes from the verified
/// `nexa-updates` path. A bundled baseline relies on the native app signature.
@MainActor
enum NexaPortableRuntimeBootstrap {
    private static let maximumProgramBytes = 64 * 1024 * 1024

    static func open(
        program: Data,
        generation: UInt64 = 1,
        revision: UInt64 = 0
    ) -> NexaPortableBootstrapResult {
        guard !program.isEmpty,
              program.count <= maximumProgramBytes,
              UInt32(exactly: program.count) != nil,
              generation > 0 else {
            return .invalidProgram
        }
        guard let runtime = NexaPortableRuntime() else {
            return .runtimeUnavailable
        }

        switch runtime.loadProgramWithTimeSleepCapability(
            program,
            generation: generation,
            revision: revision
        ) {
        case let .registrationFailed(status):
            return .runtimeFailure(status)
        case let .loadResult(status) where status != NEXA_FFI_OK:
            return .runtimeFailure(status)
        case .loadResult:
            let session = NexaPortableRuntimeSession(runtime: runtime)
            guard session.state.mountedProgram != nil else {
                switch session.state.failure {
                case let .runtime(status)?: return .runtimeFailure(status)
                case .invalidProgram?, .nativePreparationFailed?, .noPendingLiveActivation?, nil:
                    return .invalidProgram
                }
            }
            return .ready(session)
        }
    }

    /// Opens a Live candidate: loads and verifies the program, seeds its
    /// VM state from the staged NXVS snapshot, and only then creates the
    /// session — so the first render projection already carries the
    /// seeded values (no initializer flash, no post-mount binding
    /// overwrite). `initialNavigationPath` (already mapped/validated by
    /// the caller) is recorded on the session before it is returned.
    static func openSeeded(
        program: Data,
        generation: UInt64 = 1,
        revision: UInt64 = 0,
        seedSnapshot: Data,
        expectedStateRevision: UInt64,
        initialNavigationPath: [UInt64] = []
    ) -> NexaPortableBootstrapResult {
        guard !program.isEmpty,
              program.count <= maximumProgramBytes,
              UInt32(exactly: program.count) != nil,
              generation > 0 else {
            return .invalidProgram
        }
        guard let runtime = NexaPortableRuntime() else {
            return .runtimeUnavailable
        }
        switch runtime.loadProgramWithTimeSleepCapability(
            program,
            generation: generation,
            revision: revision
        ) {
        case let .registrationFailed(status):
            return .runtimeFailure(status)
        case let .loadResult(status) where status != NEXA_FFI_OK:
            return .runtimeFailure(status)
        case .loadResult:
            let seedStatus = runtime.seedStateSnapshot(
                seedSnapshot,
                expectedGeneration: generation,
                expectedStateRevision: expectedStateRevision
            )
            guard seedStatus == NEXA_FFI_OK else {
                return .runtimeFailure(seedStatus)
            }
            let session = NexaPortableRuntimeSession(runtime: runtime)
            session.initialNavigationPath = initialNavigationPath
            guard session.state.mountedProgram != nil else {
                switch session.state.failure {
                case let .runtime(status)?: return .runtimeFailure(status)
                case .invalidProgram?, .nativePreparationFailed?, .noPendingLiveActivation?, nil:
                    return .invalidProgram
                }
            }
            return .ready(session)
        }
    }
}
