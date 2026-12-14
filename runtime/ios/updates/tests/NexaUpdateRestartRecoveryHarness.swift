#if NEXA_ENABLE_OTA_STORE
import Foundation

/// Phase 6 restart-recovery harness (Track 3).
///
/// Drives the existing bootstrap/store/installer APIs through a simulated
/// process death: select a candidate WITHOUT confirming health, drop the
/// store client (modeling process exit), then create a fresh client on the
/// same private directory ("relaunch") and assert the persisted recovery
/// order presents last-known-good (when a healthy candidate was promoted
/// earlier) or the embedded baseline (when none exists), and that the
/// rejected candidate's artifact-scoped resources are not resolved by the
/// fallback set and are pruned only after the fallback mounts.
///
/// Arguments: baseline.nxb seq2-candidate.nxota seq3-candidate.nxota
///            candidate.pub scratch-root
@main
struct NexaUpdateRestartRecoveryHarness {
    @MainActor
    static func main() async throws {
        let args = CommandLine.arguments
        guard args.count == 6 else { throw HarnessFailure.arguments }
        let baseline = try Data(contentsOf: URL(fileURLWithPath: args[1]))
        let candidate2 = try Data(contentsOf: URL(fileURLWithPath: args[2]))
        let candidate3 = try Data(contentsOf: URL(fileURLWithPath: args[3]))
        let publicKey = try Data(contentsOf: URL(fileURLWithPath: args[4]))
        let root = URL(fileURLWithPath: args[5], isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)

        try await unresolvedCandidateFallsBackToLastKnownGood(
            baseline: baseline, candidate2: candidate2, candidate3: candidate3,
            publicKey: publicKey,
            directory: root.appendingPathComponent("lkg-fallback", isDirectory: true)
        )
        try await unresolvedCandidateFallsBackToBaseline(
            baseline: baseline, candidate2: candidate2, publicKey: publicKey,
            directory: root.appendingPathComponent("baseline-fallback", isDirectory: true)
        )

        print("Nexa iOS OTA restart recovery: unresolved candidate -> last-known-good with candidate resources pruned and not resolved, unresolved candidate -> baseline with empty resources, repeated relaunch stable")
    }

    // MARK: - Candidate -> last-known-good

    @MainActor
    private static func unresolvedCandidateFallsBackToLastKnownGood(
        baseline: Data, candidate2: Data, candidate3: Data, publicKey: Data, directory: URL
    ) async throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)

        // First process lifetime: promote seq 2 to last-known-good through a
        // healthy bootstrap mount, then stage + select seq 3 and install its
        // resources WITHOUT confirming health (the simulated crash).
        let rejected: (ids: [String], urls: [URL], artifactDigest: Data)
        do {
            let store = try NexaUpdateStoreClient(configuration: configuration(
                directory: directory, baseline: baseline, publicKey: publicKey
            ))
            let installer = NexaOTAResourceInstaller(privateDirectory: directory)
            try await store.stageBundle(candidate2)
            switch await NexaOTAHostBootstrap.mountStartup(using: store, mount: { session, selection, resources in
                guard selection.slot == .candidate, selection.releaseSequence == 2,
                      session.state.mountedProgram != nil else { return false }
                guard let installed = try? await installer.install(resources, for: selection) else {
                    return false
                }
                return installed.url(for: "resource-7") != nil
            }) {
            case .ready(_, let slot, let sequence, _):
                try require(slot == .candidate && sequence == 2, "seq2 candidate health-confirmed into last-known-good")
            case .runtimeFailure(let status): throw HarnessFailure.loader(status.rawValue)
            case .runtimeUnavailable: throw HarnessFailure.runtimeUnavailable
            case .invalidProgram: throw HarnessFailure.invalidProgram
            case .mountFailed: throw HarnessFailure.assertion("seq2 healthy mount failed")
            case .storeFailure(let error), .recoveryFailed(let error):
                throw HarnessFailure.assertion("seq2 promotion: \(error)")
            }

            let stagedSequence = try await store.stageBundle(candidate3)
            try require(stagedSequence == 3, "seq3 candidate staged over last-known-good")
            let selection = try await store.selectStartup()
            try require(selection.slot == .candidate && selection.releaseSequence == 3,
                        "unresolved seq3 candidate selected on first launch")
            try require(selection.healthConfirmation != nil, "seq3 selection carries a health token")
            let artifact = try await store.copySelected(for: selection)
            try require(!artifact.resources.isEmpty, "seq3 candidate carries resources")
            let installed = try await installer.install(artifact.resources, for: selection)
            switch NexaPortableRuntimeBootstrap.open(program: artifact.program, generation: selection.releaseSequence) {
            case .ready(let session):
                try require(session.state.mountedProgram != nil, "unresolved seq3 candidate mounts before crash")
            case .runtimeFailure(let status): throw HarnessFailure.loader(status.rawValue)
            case .runtimeUnavailable: throw HarnessFailure.runtimeUnavailable
            case .invalidProgram: throw HarnessFailure.invalidProgram
            }
            rejected = (
                ids: installed.resourceIDs,
                urls: installed.resourceIDs.compactMap { installed.url(for: $0) },
                artifactDigest: selection.artifactDigest
            )
            // No confirmHealthy: dropping `store` here models process death
            // with an unresolved health attempt persisted.
        }

        // Relaunch: a fresh client on the same directory must auto-fall-back
        // to last-known-good (seq 2), never re-present seq 3.
        let fallbackDigest: Data
        do {
            let relaunched = try NexaUpdateStoreClient(configuration: configuration(
                directory: directory, baseline: baseline, publicKey: publicKey
            ))
            let installer = NexaOTAResourceInstaller(privateDirectory: directory)
            let fallback = try await relaunched.selectStartup()
            try require(fallback.slot == .lastKnownGood && fallback.releaseSequence == 2,
                        "unresolved seq3 falls back to last-known-good on relaunch")
            try require(fallback.artifactDigest != rejected.artifactDigest,
                        "fallback is not the rejected candidate artifact")
            try require(fallback.healthConfirmation == nil, "fallback needs no health confirmation")
            let artifact = try await relaunched.copySelected(for: fallback)
            let installed = try await installer.install(artifact.resources, for: fallback)
            try require(installed.slot == .lastKnownGood && installed.releaseSequence == 2,
                        "fallback installs the last-known-good resource set")
            try require(installed.resourceIDs == ["resource-7"],
                        "fallback resource set is exactly the last-known-good set")
            for id in rejected.ids where id != "resource-7" {
                try require(installed.url(for: id) == nil,
                            "candidate-only resource \(id) is not resolved by the fallback set")
            }
            guard let lkgURL = installed.url(for: "resource-7"),
                  let lkgBytes = try? Data(contentsOf: lkgURL) else {
                throw HarnessFailure.assertion("last-known-good resource-7 resolves after fallback")
            }
            try require(lkgBytes.starts(with: [0x89, 0x50, 0x4e, 0x47]),
                        "last-known-good image bytes intact after candidate rejection")
            switch NexaPortableRuntimeBootstrap.open(program: artifact.program, generation: fallback.releaseSequence) {
            case .ready(let session):
                try require(session.state.mountedProgram != nil, "last-known-good fallback mounts")
            case .runtimeFailure(let status): throw HarnessFailure.loader(status.rawValue)
            case .runtimeUnavailable: throw HarnessFailure.runtimeUnavailable
            case .invalidProgram: throw HarnessFailure.invalidProgram
            }
            fallbackDigest = installed.artifactDigest

            // Candidate resources stay immutable until the fallback has
            // mounted; prune only now, keeping exactly the fallback set.
            for url in rejected.urls {
                try require(FileManager.default.fileExists(atPath: url.path),
                            "rejected candidate resources remain until prune after fallback mount")
            }
            try await installer.prune(keeping: installed.artifactDigest)
            for url in rejected.urls {
                try require(!FileManager.default.fileExists(atPath: url.path),
                            "rejected candidate resources pruned after fallback mount")
            }
            try require(FileManager.default.fileExists(atPath: lkgURL.path),
                        "last-known-good resources survive candidate prune")
        }

        // Repeated relaunch is stable: still last-known-good, same artifact.
        do {
            let relaunched = try NexaUpdateStoreClient(configuration: configuration(
                directory: directory, baseline: baseline, publicKey: publicKey
            ))
            let again = try await relaunched.selectStartup()
            try require(again.slot == .lastKnownGood && again.releaseSequence == 2,
                        "repeated relaunch stays on last-known-good (no oscillation)")
            try require(again.artifactDigest == fallbackDigest,
                        "repeated relaunch presents the same last-known-good artifact")
            try require(again.artifactDigest != rejected.artifactDigest,
                        "rejected candidate never becomes selectable again")
        }
    }

    // MARK: - Candidate -> baseline (no last-known-good)

    @MainActor
    private static func unresolvedCandidateFallsBackToBaseline(
        baseline: Data, candidate2: Data, publicKey: Data, directory: URL
    ) async throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)

        let rejectedURL: URL
        do {
            let store = try NexaUpdateStoreClient(configuration: configuration(
                directory: directory, baseline: baseline, publicKey: publicKey
            ))
            let installer = NexaOTAResourceInstaller(privateDirectory: directory)
            try await store.stageBundle(candidate2)
            let selection = try await store.selectStartup()
            try require(selection.slot == .candidate && selection.releaseSequence == 2,
                        "unresolved seq2 candidate selected on first launch")
            let artifact = try await store.copySelected(for: selection)
            let installed = try await installer.install(artifact.resources, for: selection)
            guard let url = installed.url(for: "resource-7") else {
                throw HarnessFailure.assertion("candidate resource-7 installed before crash")
            }
            rejectedURL = url
            switch NexaPortableRuntimeBootstrap.open(program: artifact.program, generation: selection.releaseSequence) {
            case .ready(let session):
                try require(session.state.mountedProgram != nil, "unresolved seq2 candidate mounts before crash")
            case .runtimeFailure(let status): throw HarnessFailure.loader(status.rawValue)
            case .runtimeUnavailable: throw HarnessFailure.runtimeUnavailable
            case .invalidProgram: throw HarnessFailure.invalidProgram
            }
            // Process death without confirmHealthy and without any LKG.
        }

        do {
            let relaunched = try NexaUpdateStoreClient(configuration: configuration(
                directory: directory, baseline: baseline, publicKey: publicKey
            ))
            let installer = NexaOTAResourceInstaller(privateDirectory: directory)
            let fallback = try await relaunched.selectStartup()
            try require(fallback.slot == .baseline && fallback.releaseSequence == 1,
                        "unresolved candidate with no last-known-good falls back to baseline")
            let artifact = try await relaunched.copySelected(for: fallback)
            try require(artifact.resources.isEmpty, "baseline artifact carries no resources")
            let installed = try await installer.install(artifact.resources, for: fallback)
            try require(installed.resourceIDs.isEmpty && installed.url(for: "resource-7") == nil,
                        "candidate resources are not resolved by the baseline set")
            switch NexaPortableRuntimeBootstrap.open(program: artifact.program, generation: fallback.releaseSequence) {
            case .ready(let session):
                try require(session.state.mountedProgram != nil, "baseline fallback mounts")
            case .runtimeFailure(let status): throw HarnessFailure.loader(status.rawValue)
            case .runtimeUnavailable: throw HarnessFailure.runtimeUnavailable
            case .invalidProgram: throw HarnessFailure.invalidProgram
            }
            try await installer.prune(keeping: installed.artifactDigest)
            try require(!FileManager.default.fileExists(atPath: rejectedURL.path),
                        "rejected candidate resources pruned after baseline fallback")
        }

        do {
            let relaunched = try NexaUpdateStoreClient(configuration: configuration(
                directory: directory, baseline: baseline, publicKey: publicKey
            ))
            let again = try await relaunched.selectStartup()
            try require(again.slot == .baseline && again.releaseSequence == 1,
                        "repeated relaunch stays on baseline (no oscillation)")
        }
    }

    private static func configuration(directory: URL, baseline: Data, publicKey: Data) -> NexaUpdateStoreConfiguration {
        NexaUpdateStoreConfiguration(
            privateDirectory: directory,
            embeddedBaseline: baseline,
            baselineReleaseSequence: 1,
            activationPolicy: .nextLaunch,
            appID: "PortableCounter",
            channel: "test",
            hostID: "ios.test",
            vmABI: 6,
            renderContract: 1,
            bytecodeMajor: 1,
            bytecodeMinor: 0,
            trustedKeys: [NexaTrustedBundleKey(id: "ios-fixture-key", publicKey: publicKey, validFromSequence: 1)],
            allowedCapabilities: [NexaAllowedCapability(stableID: "nexa.core.time.sleep", abiVersion: 1)]
        )
    }

    private static func require(_ condition: @autoclosure () -> Bool, _ label: String) throws {
        guard condition() else { throw HarnessFailure.assertion(label) }
    }

    private enum HarnessFailure: Error, CustomStringConvertible {
        case arguments, runtimeUnavailable, invalidProgram
        case loader(UInt32), assertion(String)
        var description: String {
            switch self {
            case .arguments: "expected baseline, seq2 candidate, seq3 candidate, public key, and scratch directory"
            case .runtimeUnavailable: "portable runtime could not be created"
            case .invalidProgram: "selected artifact was rejected by the host"
            case .loader(let status): "native program loader failed with status \(status)"
            case .assertion(let label): "fixture assertion failed: \(label)"
            }
        }
    }
}
#endif
