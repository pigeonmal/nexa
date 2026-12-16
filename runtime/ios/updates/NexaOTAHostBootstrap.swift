#if NEXA_ENABLE_OTA_STORE
import CryptoKit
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

/// Why an NXAH navigation path cannot be applied to a candidate program.
enum NexaLiveNavigationIncompatibility: Equatable, Sendable {
    /// A route's DeclarationId is absent from the candidate registry
    /// (screen removed or renamed).
    case missingDeclaration(UInt32)
    /// The registry maps a route to a template the candidate no longer
    /// declares as a screen.
    case missingScreen(UInt64)
    /// The first route is not the candidate's root screen.
    case rootMismatch(expected: UInt64, actual: UInt64)
    /// Consecutive routes are not connected by a NavigationLink edge in
    /// the candidate's parent screen (parent chain structurally changed).
    case brokenParentChain(from: UInt64, to: UInt64)
}

enum NexaLiveNavigationMappingResult: Equatable, Sendable {
    /// Compatible: the stack to push above the root screen (empty path or
    /// root-only path both yield `[]`).
    case applied([UInt64])
    case incompatible(NexaLiveNavigationIncompatibility)
}

/// Maps an NXAH `navigationPath` (DeclarationIds, root first) onto a
/// candidate program's screen template ids and validates the restored
/// stack structurally:
/// - every DeclarationId must resolve through the candidate program's
///   declaration registry (`DeclarationId -> TemplateId`, Template
///   entries only; supplied by the caller, which owns the registry —
///   compact `.nxb` programs do not embed it),
/// - every mapped template must be a declared candidate screen,
/// - the first route must be the candidate's initial (root) screen,
/// - each consecutive pair must be connected by a `NavigationLink`/
///   navigate edge in the parent screen's content.
///
/// Any violation is `incompatible` and must defer the Live activation
/// (`IncompatibleContinuation`); an empty path is compatible and yields
/// the root-only stack, unchanged from pre-handoff behavior.
enum NexaLiveNavigationMapping {
    static func map(
        navigationPath: [UInt32],
        declarationRegistry: [UInt32: UInt32],
        initialScreen: UInt64,
        screens: [UInt64: [UInt64]]
    ) -> NexaLiveNavigationMappingResult {
        if navigationPath.isEmpty { return .applied([]) }
        var mapped: [UInt64] = []
        mapped.reserveCapacity(navigationPath.count)
        for declaration in navigationPath {
            guard let template = declarationRegistry[declaration] else {
                return .incompatible(.missingDeclaration(declaration))
            }
            let screenID = UInt64(template)
            guard screens[screenID] != nil else {
                return .incompatible(.missingScreen(screenID))
            }
            mapped.append(screenID)
        }
        guard let root = mapped.first, root == initialScreen else {
            return .incompatible(.rootMismatch(
                expected: initialScreen, actual: mapped.first ?? 0))
        }
        for (parent, child) in zip(mapped, mapped.dropFirst()) {
            guard screens[parent]?.contains(child) == true else {
                return .incompatible(.brokenParentChain(from: parent, to: child))
            }
        }
        return .applied(Array(mapped.dropFirst()))
    }

    /// Convenience over a decoded candidate app: extracts each screen's
    /// navigate destinations as its outgoing edges.
    @MainActor
    static func map(
        navigationPath: [UInt32],
        declarationRegistry: [UInt32: UInt32],
        app: NexaPortableAppProgram
    ) -> NexaLiveNavigationMappingResult {
        var screens: [UInt64: [UInt64]] = [:]
        for screen in app.screens {
            screens[screen.id] = navigateDestinations(in: screen.content)
        }
        return map(
            navigationPath: navigationPath,
            declarationRegistry: declarationRegistry,
            initialScreen: app.initialScreen,
            screens: screens
        )
    }

    @MainActor
    static func navigateDestinations(in node: NexaPortableNode) -> [UInt64] {
        switch node {
        case let .navigate(_, _, destination):
            return [destination]
        case let .column(_, _, children), let .row(_, _, children), let .stack(_, children):
            return children.flatMap(navigateDestinations(in:))
        case let .branch(_, _, child), let .styled(_, _, child), let .componentRef(_, _, child):
            return navigateDestinations(in: child)
        case let .virtualizedCount(_, _, rowTemplate, _):
            return navigateDestinations(in: rowTemplate)
        case let .virtualizedSections(_, _, _, headerTemplates, rowTemplate):
            return headerTemplates.flatMap(navigateDestinations(in:))
                + navigateDestinations(in: rowTemplate)
        case let .image(_, _, _, _, _, _, _, placeholder):
            return placeholder.map(navigateDestinations(in:)) ?? []
        case .text, .button:
            return []
        }
    }
}

/// Result of mounting a seeded Live candidate (see
/// `NexaOTAHostBootstrap.mountLiveCandidate`).
@MainActor
enum NexaLiveCandidateMountResult {
    case ready(NexaPortableRuntimeSession, initialNavigationPath: [UInt64])
    case deferred(NexaLiveDeferReason)
    case storeFailure(NexaUpdateStoreError)
    case runtimeFailure(NexaFfiStatus)
    case runtimeUnavailable
    case invalidProgram
    case mountFailed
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

    /// Prepares a Live activation for the staged candidate, arbitrating
    /// the session's tracked signals (focused text input, critical flow,
    /// suspended async work, a pending native transition) plus any
    /// structural incompatibility the caller detected during handoff
    /// preparation. A deferred result leaves the candidate staged for the
    /// next launch and the current root untouched.
    static func prepareLive(
        using store: NexaUpdateStoreClient,
        session: NexaPortableRuntimeSession,
        navigationIncompatible: Bool = false,
        stateSchemaIncompatible: Bool = false
    ) async throws -> NexaLivePreparation {
        let reason = session.liveDeferReason(
            navigationIncompatible: navigationIncompatible,
            stateSchemaIncompatible: stateSchemaIncompatible
        )
        return try await store.prepareLive(deferReason: reason)
    }

    /// Full seeded Live flow for the staged candidate: decodes the
    /// candidate program structure and validates the NXAH navigation
    /// path before any ledger transition — an incompatible route (or any
    /// other deferral signal on `currentSession`) returns `.deferred`
    /// with the candidate still staged and the current root untouched.
    /// On the safe path it prepares/commits the Live ticket, confirms
    /// catalogs against the committed selection, opens the candidate
    /// runtime seeded from `seedSnapshot` (the NXVS bytes staged by
    /// `copyAotHandoffSnapshot`, expected generation =
    /// `candidateGeneration`, expected state revision =
    /// `expectedStateRevision`) before first render, records the mapped
    /// initial navigation path on the session, mounts it through the
    /// host callback, and confirms health only after a successful mount.
    ///
    /// NextLaunch/baseline startup (`mountStartup`) is unchanged and
    /// never seeds.
    static func mountLiveCandidate(
        using store: NexaUpdateStoreClient,
        currentSession: NexaPortableRuntimeSession,
        seedSnapshot: Data,
        candidateGeneration: UInt64,
        expectedStateRevision: UInt64,
        navigationPath: [UInt32],
        candidateDeclarationRegistry: [UInt32: UInt32],
        mount: Mount
    ) async -> NexaLiveCandidateMountResult {
        let candidateArtifact: NexaUpdateArtifact
        do {
            candidateArtifact = try await store.copyCandidate()
        } catch let error as NexaUpdateStoreError {
            return .storeFailure(error)
        } catch {
            return .storeFailure(.invalidConfiguration("unexpected update-store error: \(error)"))
        }

        // Decode the candidate structure on a throwaway runtime so the
        // navigation/catalog validation runs before commit; the real
        // candidate session is the seeded one opened below.
        guard let preview = decodeCandidateProgram(
            candidateArtifact.program, generation: candidateGeneration)
        else {
            return .invalidProgram
        }
        let mapping = NexaLiveNavigationMapping.map(
            navigationPath: navigationPath,
            declarationRegistry: candidateDeclarationRegistry,
            app: preview.app
        )
        let initialPath: [UInt64]
        let navigationIncompatible: Bool
        switch mapping {
        case let .applied(path):
            initialPath = path
            navigationIncompatible = false
        case .incompatible:
            initialPath = []
            navigationIncompatible = true
        }

        // Catalogs must validate for exactly this candidate artifact
        // before commit (digest = SHA-256 of the candidate `.nxb`, the
        // same digest the store derives for the handoff candidate).
        let descriptors = preview.resourceDescriptors.mapValues { descriptor in
            NexaOTAContentCatalogDescriptor(
                mediaType: descriptor.mediaType,
                byteLength: descriptor.byteLength,
                sha256: descriptor.sha256)
        }
        let candidateDigest = Data(SHA256.hash(data: candidateArtifact.program))
        let resources = candidateArtifact.resources
        let catalogSet = await Task.detached(priority: .utility) {
            Self.validatedCatalogSet(
                artifactDigest: candidateDigest, descriptors: descriptors, resources: resources)
        }.value
        guard catalogSet != nil else {
            return .invalidProgram
        }

        let preparation: NexaLivePreparation
        do {
            preparation = try await prepareLive(
                using: store,
                session: currentSession,
                navigationIncompatible: navigationIncompatible
            )
        } catch let error as NexaUpdateStoreError {
            return .storeFailure(error)
        } catch {
            return .storeFailure(.invalidConfiguration("unexpected update-store error: \(error)"))
        }
        let ticket: NexaLiveActivationTicket
        switch preparation {
        case let .deferred(reason):
            return .deferred(reason)
        case let .ready(readyTicket):
            ticket = readyTicket
        }

        let healthToken: NexaUpdateHealthToken
        let selection: NexaUpdateSelection
        let artifact: NexaUpdateArtifact
        do {
            healthToken = try await store.commitLive(ticket)
            selection = try await store.selectStartup()
            guard selection.releaseSequence == candidateGeneration else {
                return .invalidProgram
            }
            artifact = try await store.copySelected(for: selection)
        } catch let error as NexaUpdateStoreError {
            return .storeFailure(error)
        } catch {
            return .storeFailure(.invalidConfiguration("unexpected update-store error: \(error)"))
        }

        let session: NexaPortableRuntimeSession
        switch NexaPortableRuntimeBootstrap.openSeeded(
            program: artifact.program,
            generation: candidateGeneration,
            seedSnapshot: seedSnapshot,
            expectedStateRevision: expectedStateRevision,
            initialNavigationPath: initialPath
        ) {
        case let .ready(seededSession):
            session = seededSession
        case let .runtimeFailure(status):
            return .runtimeFailure(status)
        case .runtimeUnavailable:
            return .runtimeUnavailable
        case .invalidProgram:
            return .invalidProgram
        }
        if let catalogSet {
            session.contentCatalogResolver = catalogSet.portableResolver
        }
        guard await mount(session, selection, artifact.resources) else {
            return .mountFailed
        }
        do {
            // selectStartup mints the selection's own health-confirmation
            // token for the pending-health candidate; the commit token is
            // superseded by it, so confirm the selection's token when present.
            try await store.confirmHealthy(selection.healthConfirmation ?? healthToken)
        } catch let error as NexaUpdateStoreError {
            return .storeFailure(error)
        } catch {
            return .storeFailure(.invalidConfiguration("unexpected health confirmation error: \(error)"))
        }
        return .ready(session, initialNavigationPath: initialPath)
    }

    /// Loads a program on a throwaway runtime and decodes its native
    /// projection for structural validation. Returns nil when the
    /// program cannot load/decode; the throwaway handle is released
    /// without touching any live session.
    private static func decodeCandidateProgram(
        _ program: Data,
        generation: UInt64
    ) -> NexaPortableDecodedProgram? {
        guard let runtime = NexaPortableRuntime() else { return nil }
        switch runtime.loadProgramWithTimeSleepCapability(program, generation: generation) {
        case let .loadResult(status) where status == NEXA_FFI_OK:
            break
        default:
            return nil
        }
        switch runtime.decodedProgramSnapshot() {
        case let .decoded(decoded):
            return decoded
        case .runtimeFailure, .invalidProgram:
            return nil
        }
    }

    nonisolated static func validatedCatalogSet(
        artifactDigest: Data,
        descriptors: [String: NexaOTAContentCatalogDescriptor],
        resources: [NexaUpdateResource]
    ) -> NexaOTAContentCatalogSet? {
        var byID: [String: NexaUpdateResource] = [:]
        for resource in resources {
            guard byID[resource.id] == nil else { return nil }
            byID[resource.id] = resource
        }
        guard Set(byID.keys) == Set(descriptors.keys) else { return nil }
        for (identifier, descriptor) in descriptors {
            guard let resource = byID[identifier],
                  UInt64(resource.data.count) == descriptor.byteLength,
                  Data(SHA256.hash(data: resource.data)) == descriptor.sha256 else {
                return nil
            }
        }
        return try? NexaOTAContentCatalogValidator.validatedCatalogs(
            artifactDigest: artifactDigest, descriptors: descriptors, resources: resources,
            hostLocale: Locale.current.identifier)
    }

    nonisolated static func resourcesMatchDescriptorsAndCatalogs(
        artifactDigest: Data,
        descriptors: [String: NexaOTAContentCatalogDescriptor],
        resources: [NexaUpdateResource]
    ) -> Bool {
        validatedCatalogSet(
            artifactDigest: artifactDigest, descriptors: descriptors, resources: resources) != nil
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
            // Fail closed before the host mount/health window: the NXRS
            // frame must match the program's section-7 descriptors exactly
            // (ids, lengths, SHA-256), and every content catalog must parse
            // under the bounded grammar. Runs detached so catalog parsing
            // never blocks the main actor; a failure rejects this candidate
            // and the recovery loop selects the previous artifact untouched.
            let descriptors = (session.state.mountedProgram?.resourceDescriptors ?? [:])
                .mapValues { descriptor in
                    NexaOTAContentCatalogDescriptor(
                        mediaType: descriptor.mediaType,
                        byteLength: descriptor.byteLength,
                        sha256: descriptor.sha256)
                }
            let resources = artifact.resources
            let artifactDigest = selection.artifactDigest
            let catalogSet = await Task.detached(priority: .utility) {
                Self.validatedCatalogSet(
                    artifactDigest: artifactDigest, descriptors: descriptors, resources: resources)
            }.value
            guard let catalogSet else {
                return .failed(.invalidProgram)
            }
            // Attach this artifact's parsed catalogs to its session only;
            // a rejected candidate drops its session (and resolver) here,
            // leaving the last-known-good session's catalogs untouched.
            session.contentCatalogResolver = catalogSet.portableResolver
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
