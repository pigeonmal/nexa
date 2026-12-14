import Foundation
import NexaRuntimeFFI

enum NexaPortableBootstrapResult {
    case ready(NexaPortableRuntimeSession)
    case runtimeFailure(NexaFfiStatus)
    case runtimeUnavailable
    case invalidProgram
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
}
