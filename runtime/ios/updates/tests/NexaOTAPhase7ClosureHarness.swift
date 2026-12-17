#if NEXA_ENABLE_OTA_STORE
import CryptoKit
import Foundation
import NexaRuntimeFFI

/// Phase 7 closure proof (Track 3), macOS-host binary.
///
/// One installed host binary, no rebuild: mount the baseline `PonyEffect`
/// program, stage the signed Live candidate bundle, preview the candidate
/// program to learn its template ids and derive the candidate declaration
/// registry exactly as the compiler does
/// (`DeclarationId = stable_u32("<app>::declaration::template::<screen>")`),
/// export baseline state through the canonical NXAH encoder with
/// navigation path `[Home declaration, Details declaration]` (Details is
/// candidate-only), import it through
/// `nexa_update_store_import_aot_handoff_v1`, copy the staged reconciled
/// NXVS snapshot, then prove at the host layer through Track 1's landed
/// APIs:
///
/// 1. Removed-route deferral: `NexaOTAHostBootstrap.mountLiveCandidate`
///    with the good path plus an absent declaration id returns
///    `.deferred(.incompatibleContinuation)`; the baseline session stays
///    mounted with its bindings untouched and the candidate stays staged.
/// 2. Seed-then-render: the good-path `mountLiveCandidate` commits Live,
///    opens the candidate via `openSeeded`
///    (`nexa_runtime_seed_state_snapshot_v1` before first render), and
///    the first mounted snapshot already shows the preserved counter 42
///    by full identity (no post-mount binding overwrite, no invoke),
///    with the retyped mode slot at its reset value and the new greeting
///    slot initialized.
/// 3. Navigation applied: the mount result and the session both record
///    `initialNavigationPath == [Details template id]`, and the
///    candidate's NavigationLink node targets that same Details screen.
///    A corrupted NXAH import is rejected first and stages nothing.
///
/// argv: <baseline.nxb> <candidate.nxota> <public-key> <store-dir>
///
/// Fixture needs for the lead script wiring (identical to the pony-effect
/// harness in `scripts/check-ios-updates.sh`): emit fixtures with
/// `python3 scripts/cargo-safe.py run --locked -p nexa-updates --example
/// emit_pony_effect_fixtures -- <dir>`, then build the bundle with
/// `nexa ota build --program <dir>/pony-candidate.nxb --resource
/// <IMAGE_ID>=<dir>/pony.png --resource <STRINGS_ID>=<dir>/en.strings.json
/// --resource <THEME_ID>=<dir>/default.theme.json --signing-key
/// <dir>/pony-effect.seed --key-id pony-effect-key --release-sequence 2
/// --platform ios --channel test --host-id ios.pony-effect --vm-abi 6
/// --activation live --out <candidate.nxota>`; pass
/// `<dir>/pony-baseline.nxb`, the bundle, `<dir>/pony-effect.pub`, and a
/// fresh store directory. Compile with the pony harness source list
/// (updates types/frame/client/installer/bootstrap + portable sources +
/// `NexaAotStateHandoff.swift`) swapping in this file, `-D
/// NEXA_ENABLE_OTA_STORE`, linking `libnexa_runtime_ffi` built with
/// `--features ota-store`.
@main
struct NexaOTAPhase7ClosureHarness {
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
        let homeScreenID = baseProgram.screens[0].id
        let baselineValues = baselineMount.stateValues
        let counterBaseline = try unwrap(
            baselineValues.first { if case .i32 = $0.value { return true }; return false },
            "baseline counter state value present")
        let counterIdentity = counterBaseline.identity
        try require(counterBaseline.value == .i32(0), "baseline counter starts at its initializer")

        // -- Stage the Live candidate and preview its screens ---------------
        let stagedSequence = try await store.stageBundle(bundle)
        try require(stagedSequence == 2, "staged Live release sequence")
        let candidateArtifact = try await store.copyCandidate()
        let candidateProgram = candidateArtifact.program
        let detailsScreenID: UInt64
        switch NexaPortableRuntimeBootstrap.open(program: candidateProgram, generation: 2) {
        case .ready(let previewSession):
            guard let previewMount = previewSession.state.mountedProgram else {
                throw HarnessFailure.assertion("candidate preview mounts")
            }
            let newScreens = previewMount.app.screens.filter { $0.id != homeScreenID }
            try require(newScreens.count == 1, "candidate preview adds exactly one screen")
            detailsScreenID = newScreens[0].id
            try require(previewMount.app.initialScreen == homeScreenID,
                        "candidate root screen is Home")
        case .runtimeFailure(let status): throw HarnessFailure.loader(status.rawValue)
        case .runtimeUnavailable: throw HarnessFailure.runtimeUnavailable
        case .invalidProgram: throw HarnessFailure.invalidProgram
        }
        // Preview session is released here; nothing was activated.
        let homeDeclaration = Self.declarationID(app: appID, screen: "Home")
        let detailsDeclaration = Self.declarationID(app: appID, screen: "Details")
        let candidateRegistry: [UInt32: UInt32] = [
            homeDeclaration: UInt32(homeScreenID),
            detailsDeclaration: UInt32(detailsScreenID),
        ]
        let goodNavigationPath = [homeDeclaration, detailsDeclaration]

        // -- Fake AOT provider: fixed entries, navigation [Home, Details] ---
        let providerInput: NexaAotStateHandoffInput = {
            let entries: [NexaAotStateEntry] = baselineValues.map { entry in
                let value: NexaAotStateValue
                switch entry.value {
                case let .i32(number):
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
                navigationPath: goodNavigationPath,
                entries: entries)
        }()
        try require(providerInput.entries.count == 2, "fake AOT provider exports counter + mode")
        let nxah = try NexaAotStateHandoffEncoder.encode(providerInput)
        try require(nxah.starts(with: [0x4E, 0x58, 0x41, 0x48]), "NXAH magic from the native encoder")

        // -- Import NXAH into the verified candidate -------------------------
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
        let resetValues = staged.values.filter { $0.identity.stateID != counterIdentity.stateID }
        try require(resetValues.contains { $0.value == .i32(expectedModeReset) },
                    "fingerprint-changed mode slot resets to the candidate initializer")
        try require(baselineSession.state.mountedProgram != nil, "baseline session still mounted")

        // -- Removed-route Live attempt defers; candidate stays staged -----
        let removedRouteResult = await NexaOTAHostBootstrap.mountLiveCandidate(
            using: store,
            currentSession: baselineSession,
            seedSnapshot: stagedSnapshot,
            candidateGeneration: 2,
            expectedStateRevision: 7,
            navigationPath: goodNavigationPath + [UInt32(0xDEADBEEF)],
            candidateDeclarationRegistry: candidateRegistry,
            mount: { _, _, _ in true }
        )
        guard case let .deferred(deferReason) = removedRouteResult else {
            throw HarnessFailure.assertion("removed route must defer Live activation")
        }
        try require(deferReason == .incompatibleContinuation,
                    "removed route defers as incompatibleContinuation")
        try require(baselineSession.state.mountedProgram != nil,
                    "deferral leaves the baseline session mounted")
        try require(baselineMount.bindings.value(forIdentity: counterIdentity)?.value == .i32(0),
                    "deferral leaves baseline bindings untouched")
        _ = try await store.copyCandidate()
        try require(true, "candidate remains staged after deferral")

        // -- Seeded Live mount: seed before first render, path applied -----
        var liveSelection: NexaUpdateSelection?
        let liveResult = await NexaOTAHostBootstrap.mountLiveCandidate(
            using: store,
            currentSession: baselineSession,
            seedSnapshot: stagedSnapshot,
            candidateGeneration: 2,
            expectedStateRevision: 7,
            navigationPath: goodNavigationPath,
            candidateDeclarationRegistry: candidateRegistry,
            mount: { session, selection, _ in
                liveSelection = selection
                return session.state.mountedProgram != nil
            }
        )
        guard case let .ready(candidateSession, initialNavigationPath) = liveResult else {
            throw HarnessFailure.assertion("seeded Live candidate mounts")
        }
        guard let selection = liveSelection else {
            throw HarnessFailure.assertion("Live mount published its selection")
        }
        try require(selection.releaseSequence == 2, "candidate selected after Live promotion")
        try require(initialNavigationPath == [detailsScreenID],
                    "NXAH navigation path applied above the root screen")
        try require(candidateSession.initialNavigationPath == [detailsScreenID],
                    "session records the applied initial navigation path")
        guard let candidateMount = candidateSession.state.mountedProgram else {
            throw HarnessFailure.assertion("candidate session mounted")
        }
        let candidateProgramModel = candidateMount.app
        try require(candidateProgramModel.screens.count == 2, "candidate adds the Details screen")
        let routes = candidateProgramModel.screens.flatMap { Self.navigateNodes(in: $0.content) }
        try require(routes.count == 1 && routes[0] == detailsScreenID,
                    "NavigationLink route targets the new Details screen")

        // Seeded at the first snapshot: preserved counter (42), reset mode
        // (7), and the new greeting are observable before any dispatch.
        try require(candidateMount.bindings.value(forIdentity: counterIdentity)?.value
                        == .i32(expectedCounter),
                    "seeded candidate bindings preserve the counter before any invoke")
        try require(candidateMount.stateValues.contains { $0.value == .i32(expectedModeReset) },
                    "seeded candidate resets the fingerprint-changed mode slot")
        try require(candidateMount.stateValues.contains { $0.value == .utf8("pony") },
                    "seeded candidate initializes the new greeting slot")

        print("Nexa iOS Phase7 closure: NXAH corrupted rejected, removed-route deferred as incompatibleContinuation, seeded Live mount (counter 42 at first snapshot), navigation [Home, Details] applied as initial path, passed")
    }

    /// Compiler declaration identity for a screen template:
    /// `stable_u32("<app>::declaration::template::<screen>")` =
    /// FNV-1a-64 of the UTF-8 bytes, truncated to u32.
    private static func declarationID(app: String, screen: String) -> UInt32 {
        var value: UInt64 = 0xcbf2_9ce4_8422_2325
        for byte in "\(app)::declaration::template::\(screen)".utf8 {
            value ^= UInt64(byte)
            value = value &* 0x100_0000_01b3
        }
        return UInt32(truncatingIfNeeded: value)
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
        case let .navigateLabel(_, label, destination):
            return [destination] + navigateNodes(in: label)
        case let .column(_, _, children), let .row(_, _, children), let .stack(_, children):
            return children.flatMap(navigateNodes(in:))
        case let .branch(_, _, child), let .styled(_, _, child), let .componentRef(_, _, child):
            return navigateNodes(in: child)
        case let .virtualizedCount(_, _, rowTemplate, _):
            return navigateNodes(in: rowTemplate)
        case let .virtualizedSections(_, _, _, headerTemplates, rowTemplate):
            return headerTemplates.flatMap(navigateNodes(in:))
                + navigateNodes(in: rowTemplate)
        case let .image(_, _, _, _, _, _, _, placeholder):
            return placeholder.map(navigateNodes(in:)) ?? []
        case .text, .button:
            return []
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
