#if NEXA_ENABLE_OTA_STORE
import CryptoKit
import Foundation
import NexaRuntimeFFI

/// Phase 7 full-.nx OTA "pony-effect" proof (Track 2), macOS-host binary.
///
/// One installed host binary, no rebuild: mount the baseline `PonyEffect`
/// program (Home screen, counter state), stage the signed Live candidate
/// bundle (adds the Details screen/component tree, `greetingFor`, a
/// NavigationLink route, strings/theme catalogs, and the pony image),
/// export baseline state through the canonical NXAH encoder
/// (`NexaAotStateHandoffEncoder`) from a fake AOT provider with fixed
/// entries, import it into the verified candidate through
/// `nexa_update_store_import_aot_handoff_v1`, copy the staged reconciled
/// NXVS snapshot, Live-commit the candidate, seed the candidate session's
/// bindings from that snapshot, and assert the new screen/route/catalog/
/// image all resolve while the counter survives at 42.
///
/// argv: <baseline.nxb> <candidate.nxota> <public-key> <store-dir>
/// The candidate bundle must be built as app `PonyEffect`, channel `test`,
/// host `ios.pony-effect`, vm-abi 6, activation live, release sequence 2,
/// key id `pony-effect-key`, with the pony image + strings + theme
/// resources at their compiled descriptor ids (see the Track 2 report for
/// the exact `nexa ota build` commands; `--source` alone packages only the
/// image, catalogs require the `--program` + `--resource` form).
///
/// The import goes through Track 1's `NexaUpdateStoreClient`
/// `importAotHandoff` / `copyAotHandoffSnapshot` wrappers (FFI
/// `nexa_update_store_import_aot_handoff_v1` +
/// `nexa_update_store_copy_aot_handoff_snapshot_v1`).
@main
struct NexaOTALiveHandoffHarness {
    private static let appID = "PonyEffect"
    private static let channel = "test"
    private static let hostID = "ios.pony-effect"
    private static let keyID = "pony-effect-key"
    private static let expectedCounter: Int32 = 42
    private static let expectedModeReset: Int32 = 7

    @MainActor
    static func main() async throws {
        let args = CommandLine.arguments
        guard args.count == 5 else { throw HarnessFailure.arguments }
        let baseline = try Data(contentsOf: URL(fileURLWithPath: args[1]))
        let bundle = try Data(contentsOf: URL(fileURLWithPath: args[2]))
        let publicKey = try Data(contentsOf: URL(fileURLWithPath: args[3]))
        let root = URL(fileURLWithPath: args[4], isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let directory = root.appendingPathComponent("store", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)

        // -- Mount the baseline in the same host binary ---------------------
        var baselineSession: NexaPortableRuntimeSession?
        let store = try NexaUpdateStoreClient(configuration: configuration(
            directory: directory, baseline: baseline, publicKey: publicKey
        ))
        switch await NexaOTAHostBootstrap.mountStartup(using: store, mount: { session, selection, resources in
            guard selection.slot == .baseline, selection.releaseSequence == 1, resources.isEmpty,
                  session.state.mountedProgram != nil else { return false }
            baselineSession = session
            return true
        }) {
        case .ready(_, let slot, let sequence, _):
            try require(slot == .baseline && sequence == 1, "baseline mounts first")
        case .runtimeFailure(let status): throw HarnessFailure.loader(status.rawValue)
        case .runtimeUnavailable: throw HarnessFailure.runtimeUnavailable
        case .invalidProgram: throw HarnessFailure.invalidProgram
        case .mountFailed: throw HarnessFailure.assertion("baseline mount failed")
        case .storeFailure(let error), .recoveryFailed(let error):
            throw HarnessFailure.assertion("update store: \(error)")
        }
        guard let baselineSession, let baselineMount = baselineSession.state.mountedProgram else {
            throw HarnessFailure.assertion("baseline session captured")
        }
        let baseProgram = baselineMount.app
        try require(baseProgram.screens.count == 1, "baseline has only the Home screen")
        try require(Self.navigateNodes(in: baseProgram.screens[0].content).isEmpty,
                    "baseline has no navigation route")
        let baselineValues = baselineMount.stateValues
        let counterBaseline = try unwrap(
            baselineValues.first { if case .i32 = $0.value { return true }; return false },
            "baseline counter state value present")
        let counterIdentity = counterBaseline.identity
        try require(counterBaseline.value == .i32(0), "baseline counter starts at its initializer")

        // -- Stage the Live candidate ---------------------------------------
        let stagedSequence = try await store.stageBundle(bundle)
        try require(stagedSequence == 2, "staged Live release sequence")
        let candidateArtifact = try await store.copyCandidate()
        let candidateProgram = candidateArtifact.program

        // -- Fake AOT provider: fixed entries derived from the baseline ----
        // snapshot, counter overridden to the non-default live value. This
        // is the closure seam a generated AOT exporter fills from its own
        // typed state; identities/fingerprints are the baseline VM's exact
        // full five-level identities.
        let providerInput: NexaAotStateHandoffInput = {
            let entries: [NexaAotStateEntry] = baselineValues.map { entry in
                let value: NexaAotStateValue
                switch entry.value {
                case let .i32(number):
                    // The counter is the only Int32 baseline slot.
                    value = .i32(number == 0 ? expectedCounter : number)
                case let .utf8(text): value = .string(text)
                case .null: value = .null
                case let .bool(flag): value = .bool(flag)
                case let .i64(number): value = .i64(number)
                case let .f64(number): value = .f64(number)
                case let .f32(number): value = .f64(Double(number))
                case let .bytes(data): value = .bytes(data)
                case .composite(_): value = .null // unreachable for this scalar fixture
                }
                let collectionKey: NexaAotStateIdentity.CollectionItemKey?
                switch entry.identity.collectionItemKey {
                case nil: collectionKey = nil
                case let .i64(number): collectionKey = .i64(number)
                case let .u64(number): collectionKey = .u64(number)
                case let .string(text): collectionKey = .string(text)
                }
                return NexaAotStateEntry(
                    identity: NexaAotStateIdentity(
                        appIdentity: entry.identity.app.isEmpty ? appID : entry.identity.app,
                        declarationOwner: entry.identity.declarationOwner,
                        mountedInstance: entry.identity.mountedInstance,
                        collectionItemKey: collectionKey,
                        stateDeclaration: entry.identity.stateID),
                    typeFingerprint: entry.typeFingerprint,
                    value: value)
            }
            return NexaAotStateHandoffInput(
                context: NexaAotStateHandoffContext(
                    appIdentity: appID,
                    hostID: hostID,
                    sourceReleaseSequence: 1,
                    sourceGeneration: 1,
                    snapshotRevision: 7,
                    sourceSchemaDigest: Data(SHA256.hash(data: baseline)),
                    candidateArtifactDigest: Data(SHA256.hash(data: candidateProgram))),
                navigationPath: [UInt32(baseProgram.screens[0].id)],
                entries: entries)
        }()
        try require(providerInput.entries.count == 2, "fake AOT provider exports counter + mode")
        let nxah = try NexaAotStateHandoffEncoder.encode(providerInput)
        try require(nxah.starts(with: [0x4E, 0x58, 0x41, 0x48]), "NXAH magic from the native encoder")

        // -- Import NXAH into the verified candidate -------------------------
        // Corrupted variant first: one flipped body byte must be rejected
        // and stage nothing (the good import below still succeeds, and the
        // baseline session further down remains mounted/resolvable).
        let schemaDigest = Data(SHA256.hash(data: baseline))
        var corrupted = nxah
        corrupted[20] ^= 0x01
        do {
            _ = try await store.importAotHandoff(
                corrupted,
                sourceReleaseSequence: 1,
                sourceGeneration: 1,
                snapshotRevision: 7,
                sourceSchemaDigest: schemaDigest)
            throw HarnessFailure.assertion("corrupted NXAH was accepted by the candidate import")
        } catch is HarnessFailure {
            throw HarnessFailure.assertion("corrupted NXAH was accepted by the candidate import")
        } catch {
            // Expected: the Rust receiver rejects the tampered envelope and
            // stages nothing; the candidate ledger is untouched.
        }
        let preparedToken = try await store.importAotHandoff(
            nxah,
            sourceReleaseSequence: 1,
            sourceGeneration: 1,
            snapshotRevision: 7,
            sourceSchemaDigest: schemaDigest)
        let stagedSnapshot = try await store.copyAotHandoffSnapshot(preparedToken)
        guard let staged = NexaPortableStateSnapshot.decode(stagedSnapshot, appIdentity: Self.appID) else {
            throw HarnessFailure.assertion("staged reconciled snapshot decodes")
        }
        try require(staged.generation == 2 && staged.stateRevision == 7,
                    "staged snapshot is bound to candidate release 2 / handoff revision 7")
        func stagedValue(stateID: UInt32) -> NexaPortableBindingValue? {
            staged.values.first { $0.identity.stateID == stateID }?.value
        }
        try require(stagedValue(stateID: counterIdentity.stateID) == .i32(expectedCounter),
                    "counter value 42 is preserved in the reconciled snapshot")
        // Mode changed type String -> Int32 (fingerprint differs in the
        // candidate), so the staged snapshot carries its reset value 7:
        // find the Int32 slot that is not the counter.
        let resetValues = staged.values.filter { $0.identity.stateID != counterIdentity.stateID }
        try require(resetValues.contains { $0.value == .i32(expectedModeReset) },
                    "fingerprint-changed mode slot resets to the candidate initializer")
        try require(resetValues.contains { $0.value == .utf8("pony") },
                    "new greeting slot initializes from the candidate")

        // Baseline session is untouched by the failed/successful import.
        try require(baselineSession.state.mountedProgram != nil, "baseline session still mounted")
        try require(baselineMount.bindings.value(forIdentity: counterIdentity)?.value == .i32(0),
                    "baseline bindings still resolve their own counter")

        // -- Live commit, then mount the candidate session -------------------
        guard case .ready(let ticket) = try await store.prepareLive() else {
            throw HarnessFailure.assertion("safe Live prepare")
        }
        let liveHealth = try await store.commitLive(ticket)
        try await store.confirmHealthy(liveHealth)

        let selection = try await store.selectStartup()
        try require(selection.releaseSequence == 2, "candidate selected after Live promotion")
        let artifact = try await store.copySelected(for: selection)

        let candidateSession: NexaPortableRuntimeSession
        switch NexaPortableRuntimeBootstrap.open(program: artifact.program, generation: 2) {
        case .ready(let session): candidateSession = session
        case .runtimeFailure(let status): throw HarnessFailure.loader(status.rawValue)
        case .runtimeUnavailable: throw HarnessFailure.runtimeUnavailable
        case .invalidProgram: throw HarnessFailure.invalidProgram
        }
        guard let candidateMount = candidateSession.state.mountedProgram else {
            throw HarnessFailure.assertion("candidate session mounted")
        }
        let candidateProgramModel = candidateMount.app
        try require(candidateProgramModel.screens.count == 2, "candidate adds the Details screen")
        let homeScreenID = baseProgram.screens[0].id
        let detailsScreens = candidateProgramModel.screens.filter { $0.id != homeScreenID }
        try require(detailsScreens.count == 1, "exactly one new screen template")
        let details = detailsScreens[0]
        let routes = candidateProgramModel.screens.flatMap { Self.navigateNodes(in: $0.content) }
        try require(routes.count == 1 && routes[0] == details.id,
                    "NavigationLink route targets the new Details screen")

        // Catalogs + image resolve for exactly this candidate artifact.
        let descriptors = candidateMount.resourceDescriptors.mapValues { descriptor in
            NexaOTAContentCatalogDescriptor(
                mediaType: descriptor.mediaType,
                byteLength: descriptor.byteLength,
                sha256: descriptor.sha256)
        }
        guard let catalogSet = NexaOTAHostBootstrap.validatedCatalogSet(
            artifactDigest: selection.artifactDigest,
            descriptors: descriptors,
            resources: artifact.resources
        ) else {
            throw HarnessFailure.assertion("candidate catalog set validates against descriptors")
        }
        candidateSession.contentCatalogResolver = catalogSet.portableResolver
        try require(catalogSet.portableResolver.localizedText("greeting", fallback: "compiled fallback")
                        == "Welcome to the pony show",
                    "candidate strings catalog resolves the new greeting")
        try require(catalogSet.portableResolver.themeToken("color.primary") == "#ff2d95",
                    "candidate theme token resolves")

        let installer = NexaOTAResourceInstaller(privateDirectory: directory)
        let installed = try await installer.install(artifact.resources, for: selection)
        guard let imageNode = Self.imageNode(in: details.content) else {
            throw HarnessFailure.assertion("Details screen carries the pony image node")
        }
        guard let imageURL = installed.url(for: imageNode.resourceKey),
              let imageBytes = try? Data(contentsOf: imageURL) else {
            throw HarnessFailure.assertion("candidate image installed")
        }
        try require(imageBytes.starts(with: [0x89, 0x50, 0x4e, 0x47]), "candidate image is the PNG payload")
        let resolver = NexaPortableResourceResolver(
            artifactDigest: installed.artifactDigest,
            files: installed.portableResolverFiles.mapValues { resource in
                NexaPortableResolvedResource(
                    url: resource.url,
                    byteLength: resource.byteLength,
                    sha256: resource.sha256)
            })
        try require(resolver.url(
            for: imageNode.resourceKey,
            byteLength: imageNode.byteLength,
            sha256: imageNode.sha256) == imageURL,
                    "image descriptor resolves to the staged candidate bytes")
        try require(resolver.url(
            for: imageNode.resourceKey,
            byteLength: imageNode.byteLength + 1,
            sha256: imageNode.sha256) == nil,
                    "image resolver rejects a descriptor mismatch")

        // Seed the candidate session bindings from the staged reconciled
        // snapshot: the preserved counter is observable by full identity.
        candidateMount.bindings.replaceStateSnapshot(staged.values)
        try require(candidateMount.bindings.value(forIdentity: counterIdentity)?.value
                        == .i32(expectedCounter),
                    "candidate session snapshot preserves the counter by identity + fingerprint")

        print("Nexa iOS OTA live handoff pony-effect: baseline mount, Live stage/prepare/commit, NXAH encode/import (corrupted rejected, good staged), reconciled counter preserved, mode reset, new Details screen + route, catalog greeting/theme, and image resolution passed")
    }

    private static func configuration(
        directory: URL, baseline: Data, publicKey: Data
    ) -> NexaUpdateStoreConfiguration {
        NexaUpdateStoreConfiguration(
            privateDirectory: directory,
            embeddedBaseline: baseline,
            baselineReleaseSequence: 1,
            activationPolicy: .live,
            appID: appID,
            channel: channel,
            hostID: hostID,
            vmABI: 6,
            renderContract: 1,
            bytecodeMajor: 1,
            bytecodeMinor: 0,
            trustedKeys: [NexaTrustedBundleKey(id: keyID, publicKey: publicKey, validFromSequence: 1)],
            allowedCapabilities: []
        )
    }

    private static func navigateNodes(in node: NexaPortableNode) -> [UInt64] {
        switch node {
        case let .navigate(_, _, destination):
            return [destination]
        case let .column(_, _, children), let .row(_, _, children), let .stack(_, children):
            return children.flatMap(navigateNodes(in:))
        case let .branch(_, _, child):
            return navigateNodes(in: child)
        case let .virtualizedCount(_, _, rowTemplate):
            return navigateNodes(in: rowTemplate)
        case .text, .button, .image:
            return []
        }
    }

    private static func imageNode(in node: NexaPortableNode) -> (
        resourceKey: String, byteLength: UInt64, sha256: Data
    )? {
        switch node {
        case let .image(_, resourceKey, byteLength, sha256, _, _):
            return (resourceKey, byteLength, sha256)
        case let .column(_, _, children), let .row(_, _, children), let .stack(_, children):
            return children.lazy.compactMap(imageNode(in:)).first
        case let .branch(_, _, child):
            return imageNode(in: child)
        case let .virtualizedCount(_, _, rowTemplate):
            return imageNode(in: rowTemplate)
        case .text, .button, .navigate:
            return nil
        }
    }

    private static func require(_ condition: @autoclosure () -> Bool, _ label: String) throws {
        guard condition() else { throw HarnessFailure.assertion(label) }
    }

    private static func unwrap<T>(_ value: T?, _ label: String) throws -> T {
        guard let value else { throw HarnessFailure.assertion(label) }
        return value
    }

    private enum HarnessFailure: Error, CustomStringConvertible {
        case arguments, runtimeUnavailable, invalidProgram
        case loader(UInt32), assertion(String)
        var description: String {
            switch self {
            case .arguments: "expected baseline .nxb, candidate .nxota, public key, and store directory"
            case .runtimeUnavailable: "portable runtime could not be created"
            case .invalidProgram: "selected artifact was rejected by the host"
            case .loader(let status): "native program loader failed with status \(status)"
            case .assertion(let label): "fixture assertion failed: \(label)"
            }
        }
    }
}
#endif
