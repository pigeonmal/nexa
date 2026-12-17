#if NEXA_ENABLE_OTA_STORE
import Foundation

@main
struct NexaUpdateCandidateHarness {
    @MainActor
    static func main() async throws {
        let args = CommandLine.arguments
        guard args.count == 9 else { throw HarnessFailure.arguments }
        let baseline = try Data(contentsOf: URL(fileURLWithPath: args[1]))
        let bundle = try Data(contentsOf: URL(fileURLWithPath: args[2]))
        let liveBundle = try Data(contentsOf: URL(fileURLWithPath: args[3]))
        let publicKey = try Data(contentsOf: URL(fileURLWithPath: args[4]))
        let root = URL(fileURLWithPath: args[5], isDirectory: true)
        let trustedRoot = try Data(contentsOf: URL(fileURLWithPath: args[6]))
        let repository = URL(fileURLWithPath: args[7], isDirectory: true)
        let tamperedRepository = URL(fileURLWithPath: args[8], isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)

        let healthyDirectory = root.appendingPathComponent("healthy", isDirectory: true)
        try FileManager.default.createDirectory(at: healthyDirectory, withIntermediateDirectories: true)
        let healthyStore = try NexaUpdateStoreClient(configuration: configuration(
            directory: healthyDirectory, baseline: baseline, publicKey: publicKey
        ))
        let healthyInstaller = NexaOTAResourceInstaller(privateDirectory: healthyDirectory)
        var mountedImageKey: String?
        var mountedImageResource: NexaOTAInstalledResourceSet?
        var mountedSession: NexaPortableRuntimeSession?
        let stagedSequence = try await healthyStore.stageBundle(bundle)
        try require(stagedSequence == 2, "staged release sequence")
        switch await NexaOTAHostBootstrap.mountStartup(using: healthyStore, mount: { session, selection, artifactResources in
            guard session.state.mountedProgram != nil,
                  selection.slot == .candidate,
                  artifactResources.count == 1,
                  artifactResources[0].id == "resource-7" else { return false }
            guard let installed = try? await healthyInstaller.install(artifactResources, for: selection) else {
                return false
            }
            guard installed.artifactDigest == selection.artifactDigest,
                  installed.slot == selection.slot,
                  installed.releaseSequence == selection.releaseSequence else { return false }
            mountedImageResource = installed
            mountedSession = session
            mountedImageKey = session.state.mountedProgram.flatMap {
                Self.imageNode(in: $0.app.screens[0].content)?.resourceKey
            }
            return mountedImageKey == "resource-7"
        }) {
        case .ready(let session, let slot, let sequence, _):
            try require(session.state.mountedProgram != nil, "candidate mounted session")
            try require(slot == .candidate && sequence == 2, "candidate health-confirmed after mount")
        case .runtimeFailure(let status): throw HarnessFailure.loader(status.rawValue)
        case .runtimeUnavailable: throw HarnessFailure.runtimeUnavailable
        case .invalidProgram: throw HarnessFailure.invalidProgram
        case .mountFailed: throw HarnessFailure.assertion("candidate mount failure")
        case .storeFailure(let error), .recoveryFailed(let error):
            throw HarnessFailure.assertion("update store: \(error)")
        }
        guard let mountedImageResource,
              let mountedSession,
              mountedImageResource.slot == .candidate,
              mountedImageResource.releaseSequence == 2,
              let imageURL = mountedImageResource.url(for: "resource-7"),
              let imageBytes = try? Data(contentsOf: imageURL) else {
            throw HarnessFailure.assertion("verified candidate image is installed")
        }
        try require(imageBytes.starts(with: [0x89, 0x50, 0x4e, 0x47]), "candidate image bytes stay app-private")
        let resolver = NexaPortableResourceResolver(
            artifactDigest: mountedImageResource.artifactDigest,
            files: mountedImageResource.portableResolverFiles.mapValues { resource in
                NexaPortableResolvedResource(
                    url: resource.url,
                    byteLength: resource.byteLength,
                    sha256: resource.sha256
                )
            }
        )
        guard let imageNode = Self.imageNode(in: mountedSession.state.mountedProgram!.app.screens[0].content) else {
            throw HarnessFailure.assertion("portable image node is mounted")
        }
        try require(!imageNode.fill && imageNode.description == "Fixture packaged image",
                    "portable image Fit and accessibility arguments decode")
        try require(resolver.url(
            for: imageNode.resourceKey,
            byteLength: imageNode.byteLength,
            sha256: imageNode.sha256
        ) == imageURL,
                    "portable resolver stays bound to selected candidate resources")
        try require(resolver.url(
            for: imageNode.resourceKey,
            byteLength: imageNode.byteLength + 1,
            sha256: imageNode.sha256
        ) == nil, "portable resolver rejects a descriptor mismatch")

        let mountFailureStore = try NexaUpdateStoreClient(configuration: configuration(
            directory: root.appendingPathComponent("mount-failure", isDirectory: true),
            baseline: baseline,
            publicKey: publicKey
        ))
        try await mountFailureStore.stageBundle(bundle)
        let mountFailureInstaller = NexaOTAResourceInstaller(
            privateDirectory: root.appendingPathComponent("mount-failure", isDirectory: true)
        )
        var rejectedResourceURL: URL?
        var fallbackResourceSet: NexaOTAInstalledResourceSet?
        var rejectedCandidateMounts = 0
        switch await NexaOTAHostBootstrap.mountStartup(using: mountFailureStore, mount: { session, selection, resources in
            guard session.state.mountedProgram != nil else { return false }
            guard let installed = try? await mountFailureInstaller.install(resources, for: selection) else {
                return false
            }
            if selection.slot == .candidate {
                rejectedCandidateMounts += 1
                rejectedResourceURL = installed.url(for: "resource-7")
                return false
            }
            fallbackResourceSet = installed
            return true
        }) {
        case .ready(_, let slot, let sequence, _):
            try require(slot == .baseline && sequence == 1, "failed candidate falls back to baseline")
            try require(rejectedCandidateMounts == 1, "failed candidate mounted once")
        case .runtimeFailure(let status): throw HarnessFailure.loader(status.rawValue)
        case .runtimeUnavailable: throw HarnessFailure.runtimeUnavailable
        case .invalidProgram: throw HarnessFailure.invalidProgram
        case .mountFailed: throw HarnessFailure.assertion("fallback mount failure")
        case .storeFailure(let error), .recoveryFailed(let error):
            throw HarnessFailure.assertion("mount failure recovery: \(error)")
        }
        guard let rejectedResourceURL, let fallbackResourceSet else {
            throw HarnessFailure.assertion("candidate resources were staged before fallback")
        }
        try require(FileManager.default.fileExists(atPath: rejectedResourceURL.path),
                    "failed candidate resources remain immutable during fallback")
        try require(fallbackResourceSet.slot == .baseline && fallbackResourceSet.resourceIDs.isEmpty,
                    "baseline fallback selects its own empty resource set")
        try await mountFailureInstaller.prune(keeping: fallbackResourceSet.artifactDigest)
        try require(!FileManager.default.fileExists(atPath: rejectedResourceURL.path),
                    "rejected candidate resources are pruned only after baseline mounts")

        var terminalAttempts: [NexaUpdateSlot] = []
        let terminal = await NexaOTAHostBootstrap.mountStartup(using: mountFailureStore) { _, selection, _ in
            terminalAttempts.append(selection.slot)
            return false
        }
        guard case .mountFailed = terminal else {
            throw HarnessFailure.assertion("failed baseline is terminal")
        }
        try require(terminalAttempts == [.baseline], "failed baseline is not retried")

        let restartDirectory = root.appendingPathComponent("restart", isDirectory: true)
        do {
            let firstLaunch = try NexaUpdateStoreClient(configuration: configuration(
                directory: restartDirectory, baseline: baseline, publicKey: publicKey
            ))
            try await firstLaunch.stageBundle(bundle)
            let unresolved = try await firstLaunch.selectStartup()
            try require(unresolved.slot == .candidate, "unresolved candidate first launch")
            let interruptedArtifact = try await firstLaunch.copySelected(for: unresolved)
            switch NexaPortableRuntimeBootstrap.open(program: interruptedArtifact.program, generation: unresolved.releaseSequence) {
            case .ready(let session): try require(session.state.mountedProgram != nil, "interrupted candidate mount")
            case .runtimeFailure(let status): throw HarnessFailure.loader(status.rawValue)
            case .runtimeUnavailable: throw HarnessFailure.runtimeUnavailable
            case .invalidProgram: throw HarnessFailure.invalidProgram
            }
            // Dropping the store models a process exit before health confirmation.
        }
        let restarted = try NexaUpdateStoreClient(configuration: configuration(
            directory: restartDirectory, baseline: baseline, publicKey: publicKey
        ))
        let fallback = try await restarted.selectStartup()
        try require(fallback.slot == .baseline, "unresolved candidate restart fallback")
        let fallbackArtifact = try await restarted.copySelected(for: fallback)
        switch NexaPortableRuntimeBootstrap.open(program: fallbackArtifact.program, generation: fallback.releaseSequence) {
        case .ready(let session): try require(session.state.mountedProgram != nil, "fallback mount")
        case .runtimeFailure(let status): throw HarnessFailure.loader(status.rawValue)
        case .runtimeUnavailable: throw HarnessFailure.runtimeUnavailable
        case .invalidProgram: throw HarnessFailure.invalidProgram
        }

        let liveStore = try NexaUpdateStoreClient(configuration: configuration(
            directory: root.appendingPathComponent("live", isDirectory: true), baseline: baseline, publicKey: publicKey,
            policy: .live
        ))
        try await liveStore.stageBundle(liveBundle)
        guard case .ready(let ticket) = try await liveStore.prepareLive() else {
            throw HarnessFailure.assertion("safe Live prepare")
        }
        let liveCandidate = try await liveStore.copyCandidate()
        switch NexaPortableRuntimeBootstrap.open(program: liveCandidate.program, generation: 2) {
        case .ready(let session): try require(session.state.mountedProgram != nil, "Live candidate mount")
        case .runtimeFailure(let status): throw HarnessFailure.loader(status.rawValue)
        case .runtimeUnavailable: throw HarnessFailure.runtimeUnavailable
        case .invalidProgram: throw HarnessFailure.invalidProgram
        }
        let liveHealth = try await liveStore.commitLive(ticket)
        try await liveStore.confirmHealthy(liveHealth)

        let tufDirectory = root.appendingPathComponent("tuf-next-launch", isDirectory: true)
        let stagedTufSequence = try await stageGeneratedHostTufTarget(
            baseline: baseline,
            publicKey: publicKey,
            trustedRoot: trustedRoot,
            metadataURL: repository.appendingPathComponent("metadata", isDirectory: true),
            targetsURL: repository.appendingPathComponent("targets", isDirectory: true),
            directory: tufDirectory
        )
        try require(stagedTufSequence == 2, "generated host stages signed TUF candidate")
        let tufRestartedStore = try NexaUpdateStoreClient(configuration: configuration(
            directory: tufDirectory, baseline: baseline, publicKey: publicKey
        ))
        let tufSelection = try await tufRestartedStore.selectStartup()
        try require(tufSelection.slot == .candidate && tufSelection.releaseSequence == 2,
                    "signed TUF candidate is available for NextLaunch")
        let tufCandidate = try await tufRestartedStore.copySelected(for: tufSelection)
        try require(!tufCandidate.program.isEmpty, "signed TUF candidate contains a verified program")

        let tamperedDirectory = root.appendingPathComponent("tuf-tampered", isDirectory: true)
        let tamperedStore = try NexaUpdateStoreClient(configuration: configuration(
            directory: tamperedDirectory, baseline: baseline, publicKey: publicKey
        ))
        do {
            _ = try await tamperedStore.stageTufTarget(
                trustedRoot: trustedRoot,
                metadataURL: tamperedRepository.appendingPathComponent("metadata", isDirectory: true),
                targetsURL: tamperedRepository.appendingPathComponent("targets", isDirectory: true),
                targetName: "candidate.nxota"
            )
            throw HarnessFailure.assertion("tampered TUF target was accepted")
        } catch let error as HarnessFailure {
            throw error
        } catch {
            // A rejected TUF target must leave both the recovery selection and
            // candidate slot untouched.
        }
        let tamperedSelection = try await tamperedStore.selectStartup()
        try require(tamperedSelection.slot == .baseline && tamperedSelection.releaseSequence == 1,
                    "tampered TUF target leaves baseline selected")
        do {
            _ = try await tamperedStore.copyCandidate()
            throw HarnessFailure.assertion("tampered TUF target mutated candidate ledger")
        } catch let error as NexaUpdateStoreError {
            try require(error == .updateStoreStatus(.noCandidate),
                        "tampered TUF target leaves no candidate")
        }

        print("Nexa iOS OTA candidate: signed image resource install/resolve, NextLaunch mount/health, failed-mount fallback, unresolved restart fallback, safe Live activation, generated-host TUF NextLaunch staging, and tamper rejection passed")
    }

    private static func imageNode(in node: NexaPortableNode) -> (
        resourceKey: String,
        byteLength: UInt64,
        sha256: Data,
        fill: Bool,
        description: String
    )? {
        switch node {
        case let .image(_, resourceKey, byteLength, sha256, fill, description, _, _):
            return (resourceKey, byteLength, sha256, fill, description)
        case let .column(_, _, children), let .row(_, _, children), let .stack(_, children):
            return children.lazy.compactMap(imageNode(in:)).first
        case let .branch(_, _, child), let .styled(_, _, child), let .componentRef(_, _, child):
            return imageNode(in: child)
        case let .virtualizedCount(_, _, rowTemplate, _):
            return imageNode(in: rowTemplate)
        case let .virtualizedSections(_, _, _, headerTemplates, rowTemplate):
            return (headerTemplates + [rowTemplate]).lazy.compactMap(imageNode(in:)).first
        case let .navigateLabel(_, label, _):
            return imageNode(in: label)
        case .text, .button, .navigate:
            return nil
        }
    }

    private static func stageGeneratedHostTufTarget(
        baseline: Data,
        publicKey: Data,
        trustedRoot: Data,
        metadataURL: URL,
        targetsURL: URL,
        directory: URL
    ) async throws -> UInt64 {
        let store = try NexaUpdateStoreClient(configuration: configuration(
            directory: directory, baseline: baseline, publicKey: publicKey
        ))
        switch await NexaOTAHostBootstrap.mountStartup(using: store, mount: { session, selection, resources in
            selection.slot == .baseline && selection.releaseSequence == 1
                && session.state.mountedProgram != nil && resources.isEmpty
        }) {
        case .ready(_, let slot, let sequence, _):
            try require(slot == .baseline && sequence == 1,
                        "generated OTA root mounts and health-confirms embedded baseline before TUF fetch")
        case .runtimeFailure(let status): throw HarnessFailure.loader(status.rawValue)
        case .runtimeUnavailable: throw HarnessFailure.runtimeUnavailable
        case .invalidProgram: throw HarnessFailure.invalidProgram
        case .mountFailed: throw HarnessFailure.assertion("embedded baseline mount")
        case .storeFailure(let error), .recoveryFailed(let error):
            throw HarnessFailure.assertion("update store: \(error)")
        }
        return try await store.stageTufTarget(
            trustedRoot: trustedRoot,
            metadataURL: metadataURL,
            targetsURL: targetsURL,
            targetName: "candidate.nxota"
        )
    }

    private static func configuration(directory: URL, baseline: Data, publicKey: Data, policy: NexaUpdateActivationPolicy = .nextLaunch) -> NexaUpdateStoreConfiguration {
        NexaUpdateStoreConfiguration(
            privateDirectory: directory,
            embeddedBaseline: baseline,
            baselineReleaseSequence: 1,
            activationPolicy: policy,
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
        case arguments, missingHealthToken, runtimeUnavailable, invalidProgram
        case loader(UInt32), assertion(String)
        var description: String {
            switch self {
            case .arguments: "expected baseline, NextLaunch bundle, Live bundle, public key, and scratch directory"
            case .missingHealthToken: "candidate selection omitted its health token"
            case .runtimeUnavailable: "portable runtime could not be created"
            case .invalidProgram: "selected artifact was rejected by the host"
            case .loader(let status): "native program loader failed with status \(status)"
            case .assertion(let label): "fixture assertion failed: \(label)"
            }
        }
    }
}
#endif
