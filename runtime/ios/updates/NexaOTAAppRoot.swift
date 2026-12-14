#if NEXA_ENABLE_OTA_STORE
import Foundation
import SwiftUI
import UIKit

private let nexaOTAHasTufRepository = false

/// Generated OTA app entry view. Trust keys and host capabilities are inserted
/// by the project generator from host-owned configuration.
@MainActor
struct NexaOTAAppRoot: View {
    @State private var updateStore: NexaUpdateStoreClient?
    @State private var resourceInstaller: NexaOTAResourceInstaller?
    @State private var mountedResources: NexaOTAInstalledResourceSet?
    @State private var session: NexaPortableRuntimeSession?
    @State private var mountContinuation: CheckedContinuation<Bool, Never>?
    @State private var failure: String?

    var body: some View {
        Group {
            if let session {
                NexaPortableRuntimeHost(session: session, onMounted: {
                    let continuation = mountContinuation
                    mountContinuation = nil
                    continuation?.resume(returning: true)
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
            appID: "__NEXA_OTA_APP_ID__",
            channel: "__NEXA_OTA_CHANNEL__",
            hostID: "__NEXA_OTA_HOST_ID__",
            vmABI: 6,
            renderContract: 1,
            bytecodeMajor: 1,
            bytecodeMinor: 0,
            trustedKeys: [
                // __NEXA_OTA_TRUSTED_KEYS__
            ],
            allowedCapabilities: [
                NexaAllowedCapability(stableID: "nexa.core.time.sleep", abiVersion: 1),
            ]
        )

        do {
            let store = try NexaUpdateStoreClient(configuration: config)
            let installer = NexaOTAResourceInstaller(privateDirectory: support)
            updateStore = store
            resourceInstaller = installer
            let result = await NexaOTAHostBootstrap.mountStartup(using: store) { nextSession, selection, resources in
                let installedResources: NexaOTAInstalledResourceSet
                do {
                    installedResources = try await installer.install(resources, for: selection)
                } catch {
                    #if DEBUG
                    print("Nexa OTA resources could not be installed: \(error)")
                    #endif
                    return false
                }
                return await withCheckedContinuation { continuation in
                    mountContinuation = continuation
                    mountedResources = installedResources
                    session = nextSession
                }
            }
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
                if nexaOTAHasTufRepository,
                   let trustedRoot = NSDataAsset(name: "NexaTufRoot")?.data,
                   let metadataURL = URL(string: "__NEXA_OTA_METADATA_URL__"),
                   let targetsURL = URL(string: "__NEXA_OTA_TARGETS_URL__") {
                    let targetName = "__NEXA_OTA_TARGET_NAME__"
                    Task {
                        do {
                            _ = try await store.stageTufTarget(
                                trustedRoot: trustedRoot,
                                metadataURL: metadataURL,
                                targetsURL: targetsURL,
                                targetName: targetName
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
}
#endif
