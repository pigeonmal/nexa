#if NEXA_ENABLE_OTA_STORE
import CryptoKit
import Foundation
import SwiftUI
import UIKit

private let nexaOTAHasTufRepository = false

/// Generated OTA app entry view. Trust keys and host capabilities are inserted
/// by the project generator from host-owned configuration.
@MainActor
struct NexaOTAAppRoot: View {
    @State private var updateStore: NexaUpdateStoreClient?
    @State private var mountedResources: NexaOTAInstalledResourceSet?
    @State private var session: NexaPortableRuntimeSession?
    private struct PendingMount {
        let boundary: NexaOTAMountBoundary<NexaPortableRuntimeSession>
        let continuation: CheckedContinuation<Bool, Never>
    }

    @State private var pendingMount: PendingMount?
    @State private var failure: String?

    var body: some View {
        Group {
            if let session {
                NexaPortableRuntimeHost(session: session, onMounted: {
                    finishMounted(session)
                })
                .environment(\.nexaOTAResources, mountedResources)
                .environment(\.nexaPortableResourceResolver, mountedResources.map {
                    NexaPortableResourceResolver(
                        artifactDigest: $0.artifactDigest,
                        files: $0.portableResolverFiles.mapValues { resource in
                            NexaPortableResolvedResource(
                                url: resource.url,
                                byteLength: resource.byteLength,
                                sha256: resource.sha256
                            )
                        }
                    )
                })
            } else if let failure {
                NexaPortableNativePrimitives.text(failure)
            } else {
                ProgressView("Starting Nexa app…")
            }
        }
        .task { await start() }
    }

    private func finishMounted(_ rendered: NexaPortableRuntimeSession) {
        guard let pending = pendingMount,
              pending.boundary.matches(
                  renderedOwner: rendered,
                  visibleOwner: session,
                  generation: rendered.state.mountedProgram?.generation
              ) else { return }
        pendingMount = nil
        pending.continuation.resume(returning: true)
    }

    private func start() async {
        guard updateStore == nil, session == nil, failure == nil else { return }
        guard let baseline = NSDataAsset(name: "NexaBaseline")?.data else {
            failure = "The embedded Nexa OTA baseline is missing."
            return
        }

        guard let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first else {
            failure = "The app-private support directory is unavailable."
            return
        }
        let config = NexaUpdateStoreConfiguration(
            privateDirectory: support.appendingPathComponent("Nexa/Updates", isDirectory: true),
            embeddedBaseline: baseline,
            baselineReleaseSequence: 1,
            // Host permits Live activation. The store only prepares a Live
            // candidate when the signed bundle's manifest activation is
            // also Live (see `prepare_live` in nexa-updates); NextLaunch
            // bundles stay staged for the next launch, unchanged.
            activationPolicy: .live,
            appID: "__NEXA_OTA_APP_ID__",
            channel: "__NEXA_OTA_CHANNEL__",
            hostID: "__NEXA_OTA_HOST_ID__",
            vmABI: 15,
            renderContract: 1,
            bytecodeMajor: 1,
            bytecodeMinor: 0,
            trustedKeys: [
                // __NEXA_OTA_TRUSTED_KEYS__
            ],
            allowedCapabilities: [
                NexaAllowedCapability(stableID: "nexa.core.time.sleep", abiVersion: 1),
                NexaAllowedCapability(stableID: "component-ref.nexa-fast-list-ref.scroll-to-index", abiVersion: 1),
                NexaAllowedCapability(stableID: "component-ref.nexa-fast-list-ref.scroll-to-top", abiVersion: 1),
                NexaAllowedCapability(stableID: "component-ref.nexa-fast-list-ref.scroll-to-end", abiVersion: 1),
            ]
        )

        do {
            let store = try NexaUpdateStoreClient(configuration: config, cohortSupportDirectory: support)
            let installer = NexaOTAResourceInstaller(privateDirectory: support)
            updateStore = store
            // One mount publication used by NextLaunch startup and by the
            // seeded Live candidate mount below.
            let mountCandidate: NexaOTAHostBootstrap.Mount = { nextSession, selection, resources in
                let installedResources: NexaOTAInstalledResourceSet
                do {
                    installedResources = try await installer.install(resources, for: selection)
                } catch {
                    #if DEBUG
                    print("Nexa OTA resources could not be installed: \(error)")
                    #endif
                    return false
                }
                guard !Task.isCancelled, case nil = pendingMount,
                      let generation = nextSession.state.mountedProgram?.generation else { return false }
                return await withCheckedContinuation { continuation in
                    pendingMount = PendingMount(
                        boundary: NexaOTAMountBoundary(owner: nextSession, generation: generation),
                        continuation: continuation
                    )
                    mountedResources = installedResources
                    session = nextSession
                }
            }
            let result = await NexaOTAHostBootstrap.mountStartup(using: store, mount: mountCandidate)
            if case let .ready(_, slot, sequence, _) = result {
                failure = nil
                #if DEBUG
                print("Nexa OTA host mounted slot \(slot.rawValue) at release \(sequence)")
                #endif
                if let mountedResources {
                    do {
                        try await installer.prune(keeping: mountedResources.artifactDigest)
                    } catch {
                        #if DEBUG
                        print("Nexa OTA resource cache cleanup failed: \(error)")
                        #endif
                    }
                }
                if !Task.isCancelled, nexaOTAHasTufRepository,
                   let trustedRoot = NSDataAsset(name: "NexaTufRoot")?.data,
                   let metadataURL = URL(string: "__NEXA_OTA_METADATA_URL__"),
                   let targetsURL = URL(string: "__NEXA_OTA_TARGETS_URL__") {
                    let targetName = "__NEXA_OTA_TARGET_NAME__"
                    let mountedSlot = slot
                    let mountedSequence = sequence
                    Task {
                        do {
                            let stagedSequence = try await store.stageTufTarget(
                                trustedRoot: trustedRoot,
                                metadataURL: metadataURL,
                                targetsURL: targetsURL,
                                targetName: targetName
                            )
                            // Live activation: only when the store can
                            // prepare this candidate Live (signed bundle
                            // activation == Live and host policy permits,
                            // checked inside `prepareLive` during the
                            // mount) and the deferral arbitration is safe.
                            // Any failure or deferral leaves the mounted
                            // root untouched and the candidate staged.
                            await attemptLiveCandidate(
                                store: store,
                                mount: mountCandidate,
                                baseline: baseline,
                                mountedSlot: mountedSlot,
                                mountedSequence: mountedSequence,
                                candidateGeneration: stagedSequence
                            )
                        } catch {
                            #if DEBUG
                            print("Nexa OTA background check did not stage a candidate: \(error)")
                            #endif
                        }
                    }
                }
            } else {
                session = nil
                failure = "Nexa could not verify or mount an available app version."
            }
        } catch {
            failure = "Nexa could not open its update store: \(error)"
        }
    }

    /// Attempts the seeded Live flow for the just-staged candidate:
    /// export the mounted session's live portable state as NXAH
    /// (full identities + fingerprints from its decoded snapshot),
    /// import it into the verified candidate, then
    /// `mountLiveCandidate` (prepare → commit → seeded open → mount →
    /// confirm healthy). Deferral or any failure leaves the current
    /// root mounted and the candidate staged for the next launch.
    ///
    /// The source schema digest is the embedded baseline's SHA-256, so
    /// this attempt runs only when the mounted program is that baseline
    /// (slot `.baseline`); after a prior OTA the host does not retain
    /// the mounted program bytes to digest. The NXAH navigation path
    /// is empty (root only): the portable session does not expose its
    /// live navigation stack, so no route restoration is claimed.
    private func attemptLiveCandidate(
        store: NexaUpdateStoreClient,
        mount: @escaping NexaOTAHostBootstrap.Mount,
        baseline: Data,
        mountedSlot: NexaUpdateSlot,
        mountedSequence: UInt64,
        candidateGeneration: UInt64,
        driftRetriesRemaining: Int = 2
    ) async {
        guard mountedSlot == .baseline, !baseline.isEmpty,
              let currentSession = session,
              let mounted = currentSession.state.mountedProgram else {
            #if DEBUG
            print("Nexa OTA Live attempt skipped: mounted program is not the embedded baseline")
            #endif
            return
        }
        let schemaDigest = Data(SHA256.hash(data: baseline))
        do {
            let candidateArtifact = try await store.copyCandidate()
            let input = NexaAotStateHandoffInput(
                context: NexaAotStateHandoffContext(
                    appIdentity: "__NEXA_OTA_APP_ID__",
                    hostID: "__NEXA_OTA_HOST_ID__",
                    sourceReleaseSequence: mountedSequence,
                    sourceGeneration: mounted.generation,
                    snapshotRevision: mounted.stateRevision,
                    sourceSchemaDigest: schemaDigest,
                    candidateArtifactDigest: Data(SHA256.hash(data: candidateArtifact.program))
                ),
                navigationPath: [],
                entries: try mounted.stateValues.map { entry in
                    NexaAotStateEntry(
                        identity: NexaAotStateIdentity(
                            appIdentity: entry.identity.app.isEmpty
                                ? "__NEXA_OTA_APP_ID__" : entry.identity.app,
                            declarationOwner: entry.identity.declarationOwner,
                            mountedInstance: entry.identity.mountedInstance,
                            collectionItemKey: entry.identity.collectionItemKey.map { key in
                                switch key {
                                case let .i64(number): NexaAotStateIdentity.CollectionItemKey.i64(number)
                                case let .u64(number): NexaAotStateIdentity.CollectionItemKey.u64(number)
                                case let .string(text): NexaAotStateIdentity.CollectionItemKey.string(text)
                                }
                            },
                            stateDeclaration: entry.identity.stateID
                        ),
                        typeFingerprint: entry.typeFingerprint,
                        value: try Self.aotValue(entry.value)
                    )
                }
            )
            let handoff = try NexaAotStateHandoffEncoder.encode(input)
            let preparedToken = try await store.importAotHandoff(
                handoff,
                sourceReleaseSequence: mountedSequence,
                sourceGeneration: mounted.generation,
                snapshotRevision: mounted.stateRevision,
                sourceSchemaDigest: schemaDigest
            )
            let seedSnapshot = try await store.copyAotHandoffSnapshot(preparedToken)
            // State may have advanced while the handoff was imported;
            // seeding a stale snapshot would lose those edits. Re-export
            // and retry (bounded) instead of committing stale state.
            if let latest = currentSession.state.mountedProgram,
               latest.generation != mounted.generation
                   || latest.stateRevision != mounted.stateRevision {
                if driftRetriesRemaining > 0 {
                    await attemptLiveCandidate(
                        store: store, mount: mount, baseline: baseline,
                        mountedSlot: mountedSlot, mountedSequence: mountedSequence,
                        candidateGeneration: candidateGeneration,
                        driftRetriesRemaining: driftRetriesRemaining - 1)
                } else {
                    #if DEBUG
                    print("Nexa OTA Live activation deferred: live state kept advancing during handoff")
                    #endif
                }
                return
            }
            let liveResult = await NexaOTAHostBootstrap.mountLiveCandidate(
                using: store,
                currentSession: currentSession,
                seedSnapshot: seedSnapshot,
                candidateGeneration: candidateGeneration,
                expectedStateRevision: mounted.stateRevision,
                navigationPath: [],
                candidateDeclarationRegistry: [:],
                mount: mount
            )
            switch liveResult {
            case .ready:
                #if DEBUG
                print("Nexa OTA Live candidate mounted at release \(candidateGeneration)")
                #endif
            case let .deferred(reason):
                #if DEBUG
                print("Nexa OTA Live activation deferred (\(reason)); candidate remains staged")
                #endif
            case .storeFailure, .runtimeFailure, .runtimeUnavailable, .invalidProgram, .mountFailed:
                #if DEBUG
                print("Nexa OTA Live activation did not complete")
                #endif
            }
        } catch {
            #if DEBUG
            print("Nexa OTA Live activation failed before commit: \(error)")
            #endif
        }
    }

    /// Typed portable value → NXAH value. Composites map record fields by
    /// declaration index and enum variants by case index, matching the
    /// portable snapshot TLV the receiver reconstructs from.
    private static func aotValue(_ value: NexaPortableBindingValue) throws -> NexaAotStateValue {
        switch value {
        case .null: .null
        case let .bool(flag): .bool(flag)
        case let .i32(number): .i32(number)
        case let .i64(number): .i64(number)
        case let .f32(number): .f64(Double(number))
        case let .f64(number): .f64(number)
        case let .utf8(text): .string(text)
        case let .bytes(data): .bytes(data)
        case let .composite(composite): try aotCompositeValue(composite)
        }
    }

    private static func aotCompositeValue(_ value: NexaPortableCompositeValue) throws -> NexaAotStateValue {
        switch value {
        case let .bool(flag): .bool(flag)
        case let .i32(number): .i32(number)
        case let .i64(number): .i64(number)
        case let .f64(number): .f64(number)
        case let .utf8(text): .string(text)
        case let .bytes(data): .bytes(data)
        case let .record(_, fields):
            .record(try fields.enumerated().map { index, field in
                NexaAotStateField(fieldID: UInt32(index), value: try aotCompositeValue(field))
            })
        case let .enumValue(_, variant, payload):
            .enumeration(variantID: variant, payload: try payload.map(aotCompositeValue))
        case let .list(items):
            .list(try items.map(aotCompositeValue))
        case .optional, .object, .closure:
            throw CocoaError(.coderInvalidValue)
        }
    }
}
#endif
