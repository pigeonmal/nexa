#if NEXA_ENABLE_OTA_STORE
import Foundation
import NexaRuntimeFFI

public actor NexaUpdateStoreClient {
    private let identity = UUID()
    private let handle: NexaUpdateStoreHandle

    public init(configuration: NexaUpdateStoreConfiguration) throws {
        self.handle = try Self.openHandle(configuration: configuration, protectedCohort: nil)
    }

    init(configuration: NexaUpdateStoreConfiguration, cohortSupportDirectory support: URL) throws {
        self.handle = try Self.openHandle(
            configuration: configuration,
            protectedCohort: Self.prepareProtectedCohortDirectory(in: support)
        )
    }

    private static func openHandle(
        configuration: NexaUpdateStoreConfiguration,
        protectedCohort: URL?
    ) throws -> NexaUpdateStoreHandle {
        let prepared = try PreparedConfiguration(configuration)
        let cohortBytes = protectedCohort.map { Data($0.path.utf8) }
        var openedHandle: OpaquePointer?
        let status = prepared.withCConfiguration { cConfiguration in
            withUnsafePointer(to: cConfiguration) { configPointer in
                guard let cohortBytes, !cohortBytes.isEmpty, cohortBytes.count <= 1_048_576,
                      !cohortBytes.contains(where: { $0 < 0x20 || $0 == 0x7f }) else {
                    return nexa_update_store_open_v1(configPointer, &openedHandle)
                }
                return cohortBytes.withUnsafeBytes { bytes in
                    nexa_update_store_open_with_cohort_directory_v1(
                        configPointer,
                        NexaByteSlice(data: bytes.bindMemory(to: UInt8.self).baseAddress,
                                      length: UInt32(cohortBytes.count)),
                        &openedHandle
                    )
                }
            }
        }
        try Self.requireSuccess(status)
        guard let openedHandle else {
            throw NexaUpdateStoreError.updateStoreStatus(.panic)
        }
        return NexaUpdateStoreHandle(pointer: openedHandle)
    }

    /// Exclude only the installation seed, not the OTA ledger or app data.
    static func prepareProtectedCohortDirectory(in support: URL) -> URL? {
        guard support.isFileURL, support.path.hasPrefix("/") else { return nil }
        let manager = FileManager.default
        let parent = support.appendingPathComponent("Nexa", isDirectory: true)
        let sidecar = parent.appendingPathComponent("Cohort-v1", isDirectory: true)
        let keys: Set<URLResourceKey> = [.isDirectoryKey, .isSymbolicLinkKey]
        do {
            try manager.createDirectory(at: parent, withIntermediateDirectories: true)
            let parentValues = try parent.resourceValues(forKeys: keys)
            guard parentValues.isDirectory == true, parentValues.isSymbolicLink == false else { return nil }
            if !manager.fileExists(atPath: sidecar.path) {
                try manager.createDirectory(at: sidecar, withIntermediateDirectories: false)
            }
            let existing = try sidecar.resourceValues(forKeys: keys)
            guard existing.isDirectory == true, existing.isSymbolicLink == false else { return nil }
            var marked = URL(fileURLWithPath: sidecar.path, isDirectory: true)
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try marked.setResourceValues(values)
            let checked = URL(fileURLWithPath: sidecar.path, isDirectory: true)
            let actual = try checked.resourceValues(forKeys: keys.union([.isExcludedFromBackupKey]))
            guard actual.isDirectory == true, actual.isSymbolicLink == false,
                  actual.isExcludedFromBackup == true else { return nil }
            return checked
        } catch { return nil }
    }

    @discardableResult
    public func stageBundle(_ bundle: Data) throws -> UInt64 {
        guard !bundle.isEmpty, bundle.count <= Int(UInt32.max) else {
            throw NexaUpdateStoreError.invalidConfiguration("bundle size is empty or exceeds the C ABI limit")
        }
        let store = try liveHandle()
        var releaseSequence: UInt64 = 0
        let status = bundle.withUnsafeBytes { bytes in
            nexa_update_store_stage_bundle_v1(
                store,
                bytes.bindMemory(to: UInt8.self).baseAddress,
                UInt32(bundle.count),
                &releaseSequence
            )
        }
        try Self.requireSuccess(status)
        return releaseSequence
    }

    /// Fetches and verifies one bounded TUF target, then stages its signed
    /// bundle. This performs blocking repository I/O; call this actor method
    /// from a non-main update task, never from a UI rendering path.
    @discardableResult
    public func stageTufTarget(
        trustedRoot: Data,
        metadataURL: URL,
        targetsURL: URL,
        targetName: String
    ) throws -> UInt64 {
        let metadata = Data(metadataURL.absoluteString.utf8)
        let targets = Data(targetsURL.absoluteString.utf8)
        let target = Data(targetName.utf8)
        guard !trustedRoot.isEmpty, trustedRoot.count <= 1_048_576,
              metadata.count <= 4096, targets.count <= 4096,
              !target.isEmpty, target.count <= 1024 else {
            throw NexaUpdateStoreError.invalidConfiguration("TUF input is empty or exceeds the ABI limit")
        }
        let store = try liveHandle()
        var releaseSequence: UInt64 = 0
        let status = trustedRoot.withUnsafeBytes { rootBytes in
            metadata.withUnsafeBytes { metadataBytes in
                targets.withUnsafeBytes { targetsBytes in
                    target.withUnsafeBytes { targetBytes in
                        nexa_update_store_stage_tuf_target_v1(
                            store,
                            NexaByteSlice(data: rootBytes.bindMemory(to: UInt8.self).baseAddress, length: UInt32(rootBytes.count)),
                            NexaByteSlice(data: metadataBytes.bindMemory(to: UInt8.self).baseAddress, length: UInt32(metadataBytes.count)),
                            NexaByteSlice(data: targetsBytes.bindMemory(to: UInt8.self).baseAddress, length: UInt32(targetsBytes.count)),
                            NexaByteSlice(data: targetBytes.bindMemory(to: UInt8.self).baseAddress, length: UInt32(targetBytes.count)),
                            &releaseSequence
                        )
                    }
                }
            }
        }
        try Self.requireSuccess(status)
        return releaseSequence
    }

    public func selectStartup() throws -> NexaUpdateSelection {
        let store = try liveHandle()
        var rawSelection = NexaUpdateSelectionV1()
        try Self.requireSuccess(nexa_update_store_select_startup_v1(store, &rawSelection))

        guard let slot = NexaUpdateSlot(rawValue: rawSelection.slot),
              rawSelection.selection_token != 0,
              rawSelection.program_size > 0,
              rawSelection.resource_frame_size >= 16 else {
            throw NexaUpdateStoreError.invalidSelection
        }
        let healthToken = rawSelection.health_token == 0
            ? nil
            : NexaUpdateHealthToken(storeIdentity: identity, value: rawSelection.health_token)
        let artifactDigest = withUnsafeBytes(of: rawSelection.artifact_digest) { Data($0) }
        let manifestDigest = withUnsafeBytes(of: rawSelection.manifest_digest) { Data($0) }
        return NexaUpdateSelection(
            slot: slot,
            releaseSequence: rawSelection.release_sequence,
            programSize: rawSelection.program_size,
            resourceFrameSize: rawSelection.resource_frame_size,
            artifactDigest: artifactDigest,
            manifestDigest: manifestDigest,
            healthConfirmation: healthToken,
            storeIdentity: identity,
            selectionToken: rawSelection.selection_token
        )
    }

    public func copySelected(for selection: NexaUpdateSelection) throws -> NexaUpdateArtifact {
        guard selection.storeIdentity == identity else {
            throw NexaUpdateStoreError.foreignToken
        }
        let store = try liveHandle()
        let artifact = try copyBuffers { program, programCapacity, requiredProgram, resources, resourceCapacity, requiredResources in
            nexa_update_store_copy_selected_v1(
                store,
                selection.selectionToken,
                program,
                programCapacity,
                requiredProgram,
                resources,
                resourceCapacity,
                requiredResources
            )
        }
        guard UInt64(artifact.value.program.count) == selection.programSize,
              artifact.encodedResourceSize == selection.resourceFrameSize else {
            throw NexaUpdateStoreError.invalidSelection
        }
        return artifact.value
    }

    public func copyCandidate() throws -> NexaUpdateArtifact {
        let store = try liveHandle()
        return try copyBuffers { program, programCapacity, requiredProgram, resources, resourceCapacity, requiredResources in
            nexa_update_store_copy_candidate_v1(
                store,
                program,
                programCapacity,
                requiredProgram,
                resources,
                resourceCapacity,
                requiredResources
            )
        }.value
    }

    public func confirmHealthy(_ token: NexaUpdateHealthToken) throws {
        guard token.storeIdentity == identity else { throw NexaUpdateStoreError.foreignToken }
        let store = try liveHandle()
        try Self.requireSuccess(nexa_update_store_confirm_healthy_v1(store, token.value))
    }

    public func reportActiveFailure() throws {
        let store = try liveHandle()
        try Self.requireSuccess(nexa_update_store_report_active_failure_v1(store))
    }

    public func rollback() throws {
        let store = try liveHandle()
        try Self.requireSuccess(nexa_update_store_rollback_v1(store))
    }

    public func prepareLive(deferReason: NexaLiveDeferReason = .safe) throws -> NexaLivePreparation {
        let store = try liveHandle()
        var ticket: UInt64 = 0
        let status = nexa_update_store_prepare_live_v1(store, deferReason.rawValue, &ticket)
        if status.rawValue == NEXA_UPDATE_DEFERRED.rawValue {
            return .deferred(deferReason)
        }
        try Self.requireSuccess(status)
        guard ticket != 0 else { throw NexaUpdateStoreError.invalidSelection }
        return .ready(NexaLiveActivationTicket(storeIdentity: identity, value: ticket))
    }

    public func commitLive(_ ticket: NexaLiveActivationTicket) throws -> NexaUpdateHealthToken {
        guard ticket.storeIdentity == identity else { throw NexaUpdateStoreError.foreignToken }
        let store = try liveHandle()
        var healthToken: UInt64 = 0
        try Self.requireSuccess(nexa_update_store_commit_live_v1(store, ticket.value, &healthToken))
        guard healthToken != 0 else { throw NexaUpdateStoreError.invalidSelection }
        return NexaUpdateHealthToken(storeIdentity: identity, value: healthToken)
    }

    /// Imports one bounded NXAH v1 envelope staged by the native encoder
    /// for the currently verified Live candidate. Source bindings are the
    /// native snapshot's own release sequence, generation, revision, and
    /// 32-byte source schema digest; the store derives app/host identity
    /// and the candidate program digest itself. Any failure leaves the
    /// candidate and ledger untouched.
    public func importAotHandoff(
        _ handoff: Data,
        sourceReleaseSequence: UInt64,
        sourceGeneration: UInt64,
        snapshotRevision: UInt64,
        sourceSchemaDigest: Data
    ) throws -> NexaAotHandoffPreparedToken {
        guard !handoff.isEmpty, handoff.count <= 32 * 1024 * 1024,
              handoff.count <= Int(UInt32.max), sourceSchemaDigest.count == 32 else {
            throw NexaUpdateStoreError.invalidConfiguration("AOT handoff bytes or source schema digest exceed the ABI limit")
        }
        let store = try liveHandle()
        var token: UInt64 = 0
        let status = handoff.withUnsafeBytes { bytes in
            sourceSchemaDigest.withUnsafeBytes { digestBytes in
                nexa_update_store_import_aot_handoff_v1(
                    store,
                    bytes.bindMemory(to: UInt8.self).baseAddress,
                    UInt32(handoff.count),
                    sourceReleaseSequence,
                    sourceGeneration,
                    snapshotRevision,
                    digestBytes.bindMemory(to: UInt8.self).baseAddress,
                    &token
                )
            }
        }
        try Self.requireSuccess(status)
        guard token != 0 else { throw NexaUpdateStoreError.invalidSelection }
        return NexaAotHandoffPreparedToken(storeIdentity: identity, value: token)
    }

    /// Copies the NXVS snapshot staged by an import token. The successful
    /// full copy consumes the token; the candidate session boots the
    /// verified candidate program and seeds bindings from these bytes.
    public func copyAotHandoffSnapshot(_ token: NexaAotHandoffPreparedToken) throws -> Data {
        guard token.storeIdentity == identity else { throw NexaUpdateStoreError.foreignToken }
        let store = try liveHandle()
        var required: UInt64 = 0
        let queryStatus = nexa_update_store_copy_aot_handoff_snapshot_v1(
            store, token.value, nil, 0, &required)
        guard queryStatus.rawValue == NEXA_UPDATE_BUFFER_TOO_SMALL.rawValue
                || queryStatus.rawValue == NEXA_UPDATE_OK.rawValue else {
            try Self.requireSuccess(queryStatus)
            throw NexaUpdateStoreError.invalidSelection
        }
        guard required > 0, required <= UInt64(Int.max) else {
            throw NexaUpdateStoreError.invalidSelection
        }
        var buffer = [UInt8](repeating: 0, count: Int(required))
        var copied: UInt64 = 0
        let copyStatus = buffer.withUnsafeMutableBufferPointer { pointer in
            nexa_update_store_copy_aot_handoff_snapshot_v1(
                store, token.value, pointer.baseAddress, UInt64(pointer.count), &copied)
        }
        try Self.requireSuccess(copyStatus)
        guard copied == required else { throw NexaUpdateStoreError.invalidSelection }
        return Data(buffer)
    }

    private func liveHandle() throws -> OpaquePointer {
        handle.pointer
    }

    private func copyBuffers(
        using call: (
            UnsafeMutablePointer<UInt8>?, UInt64, UnsafeMutablePointer<UInt64>?,
            UnsafeMutablePointer<UInt8>?, UInt64, UnsafeMutablePointer<UInt64>?
        ) -> NexaUpdateStatusV1
    ) throws -> CopiedArtifact {
        var requiredProgram: UInt64 = 0
        var requiredResources: UInt64 = 0
        let queryStatus = call(nil, 0, &requiredProgram, nil, 0, &requiredResources)
        let tooSmall = queryStatus.rawValue == NEXA_UPDATE_BUFFER_TOO_SMALL.rawValue
        guard tooSmall || queryStatus.rawValue == NEXA_UPDATE_OK.rawValue else {
            try Self.requireSuccess(queryStatus)
            throw NexaUpdateStoreError.invalidSelection
        }
        guard requiredProgram > 0,
              requiredResources >= 16,
              requiredProgram <= UInt64(Int.max),
              requiredResources <= UInt64(Int.max) else {
            throw NexaUpdateStoreError.invalidSelection
        }

        var program = [UInt8](repeating: 0, count: Int(requiredProgram))
        var resources = [UInt8](repeating: 0, count: Int(requiredResources))
        var copiedProgramLength: UInt64 = 0
        var copiedResourcesLength: UInt64 = 0
        let copyStatus = program.withUnsafeMutableBufferPointer { programBuffer in
            resources.withUnsafeMutableBufferPointer { resourceBuffer in
                call(
                    programBuffer.baseAddress,
                    UInt64(programBuffer.count),
                    &copiedProgramLength,
                    resourceBuffer.baseAddress,
                    UInt64(resourceBuffer.count),
                    &copiedResourcesLength
                )
            }
        }
        try Self.requireSuccess(copyStatus)
        guard copiedProgramLength == requiredProgram,
              copiedResourcesLength == requiredResources else {
            throw NexaUpdateStoreError.invalidSelection
        }
        let programData = Data(program)
        let resourceData = Data(resources)
        let decodedResources: [NexaUpdateResource]
        do {
            decodedResources = try NexaUpdateResourceFrame.decode(resourceData)
        } catch let error as NexaUpdateResourceFrameError {
            throw NexaUpdateStoreError.invalidResourceFrame(error)
        }
        return CopiedArtifact(
            value: NexaUpdateArtifact(program: programData, resources: decodedResources),
            encodedResourceSize: UInt64(resourceData.count)
        )
    }

    private static func requireSuccess(_ status: NexaUpdateStatusV1) throws {
        guard status.rawValue != NEXA_UPDATE_OK.rawValue else { return }
        let typedStatus = NexaUpdateStoreStatus(rawValue: status.rawValue) ?? .panic
        throw NexaUpdateStoreError.updateStoreStatus(typedStatus)
    }
}

/// Owns the C store pointer across actor destruction. The pointer is immutable,
/// never exposed outside this file, and every C call remains actor-serialized;
/// ARC invokes the sole destroy operation when the actor releases this owner.
private final class NexaUpdateStoreHandle: @unchecked Sendable {
    let pointer: OpaquePointer

    init(pointer: OpaquePointer) { self.pointer = pointer }

    deinit { nexa_update_store_destroy_v1(pointer) }
}

private struct CopiedArtifact {
    let value: NexaUpdateArtifact
    let encodedResourceSize: UInt64
}

private struct PreparedConfiguration {
    private var bytes: [UInt8]
    private var privateDirectory: Range<Int> = 0..<0
    private var baseline: Range<Int> = 0..<0
    private var appID: Range<Int> = 0..<0
    private var channel: Range<Int> = 0..<0
    private var hostID: Range<Int> = 0..<0
    private var keyIDs: [Range<Int>]
    private var capabilityIDs: [Range<Int>]
    private let source: NexaUpdateStoreConfiguration

    init(_ source: NexaUpdateStoreConfiguration) throws {
        self.source = source
        self.bytes = []
        self.keyIDs = []
        self.capabilityIDs = []

        guard source.privateDirectory.isFileURL else {
            throw NexaUpdateStoreError.invalidConfiguration("private directory must be a file URL")
        }
        let directory = source.privateDirectory.standardizedFileURL.path
        try Self.validateText(directory, label: "private directory")
        try Self.validateText(source.appID, label: "app ID")
        try Self.validateText(source.channel, label: "channel")
        try Self.validateText(source.hostID, label: "host ID")
        guard !source.embeddedBaseline.isEmpty,
              source.embeddedBaseline.count <= Int(UInt32.max),
              source.baselineReleaseSequence > 0 else {
            throw NexaUpdateStoreError.invalidConfiguration("baseline bytes and release sequence must be nonempty")
        }
        guard source.trustedKeys.count <= 256, source.allowedCapabilities.count <= 512 else {
            throw NexaUpdateStoreError.invalidConfiguration("trusted key or capability count exceeds the ABI limit")
        }
        var keyNames = Set<Data>()
        for key in source.trustedKeys {
            try Self.validateText(key.id, label: "trusted key ID")
            guard key.publicKey.count == 32, key.validFromSequence > 0,
                  keyNames.insert(Data(key.id.utf8)).inserted else {
                throw NexaUpdateStoreError.invalidConfiguration("trusted keys need unique IDs, 32 byte public keys, and a nonzero valid-from sequence")
            }
        }
        var capabilityNames = Set<Data>()
        for capability in source.allowedCapabilities {
            try Self.validateText(capability.stableID, label: "capability ID")
            guard capability.abiVersion > 0,
                  capabilityNames.insert(Data(capability.stableID.utf8)).inserted else {
                throw NexaUpdateStoreError.invalidConfiguration("capabilities need unique IDs and a nonzero ABI version")
            }
        }

        privateDirectory = try append(Data(directory.utf8), label: "private directory")
        baseline = try append(
            source.embeddedBaseline,
            label: "embedded baseline",
            maximumSliceBytes: 64 * 1024 * 1024
        )
        appID = try append(Data(source.appID.utf8), label: "app ID")
        channel = try append(Data(source.channel.utf8), label: "channel")
        hostID = try append(Data(source.hostID.utf8), label: "host ID")
        for key in source.trustedKeys {
            keyIDs.append(try append(Data(key.id.utf8), label: "trusted key ID"))
        }
        for capability in source.allowedCapabilities {
            capabilityIDs.append(try append(Data(capability.stableID.utf8), label: "capability ID"))
        }
    }

    func withCConfiguration<Result>(
        _ body: (NexaUpdateStoreConfigV1) throws -> Result
    ) rethrows -> Result {
        try bytes.withUnsafeBufferPointer { byteBuffer in
            var rawKeys = source.trustedKeys.enumerated().map { index, key in
                var rawKey = NexaTrustedBundleKeyV1()
                rawKey.key_id = Self.slice(keyIDs[index], base: byteBuffer.baseAddress)
                rawKey.valid_from_sequence = key.validFromSequence
                rawKey.has_revoked_at = key.revokedAtSequence == nil ? 0 : 1
                rawKey.revoked_at_sequence = key.revokedAtSequence ?? 0
                return rawKey
            }
            for index in rawKeys.indices {
                source.trustedKeys[index].publicKey.withUnsafeBytes { sourceBytes in
                    withUnsafeMutableBytes(of: &rawKeys[index].public_key) { destinationBytes in
                        destinationBytes.copyBytes(from: sourceBytes)
                    }
                }
            }
            let rawCapabilities = source.allowedCapabilities.enumerated().map { index, capability in
                var rawCapability = NexaAllowedCapabilityV1()
                rawCapability.stable_id = Self.slice(capabilityIDs[index], base: byteBuffer.baseAddress)
                rawCapability.abi_version = capability.abiVersion
                return rawCapability
            }
            return try rawKeys.withUnsafeBufferPointer { keyBuffer in
                try rawCapabilities.withUnsafeBufferPointer { capabilityBuffer in
                    var config = NexaUpdateStoreConfigV1()
                    config.struct_size = UInt32(MemoryLayout<NexaUpdateStoreConfigV1>.size)
                    config.version = 1
                    config.private_directory = Self.slice(privateDirectory, base: byteBuffer.baseAddress)
                    config.embedded_baseline = Self.slice(baseline, base: byteBuffer.baseAddress)
                    config.baseline_release_sequence = source.baselineReleaseSequence
                    config.activation_policy = source.activationPolicy == .live ? 1 : 0
                    config.platform = 1
                    config.app_id = Self.slice(appID, base: byteBuffer.baseAddress)
                    config.channel = Self.slice(channel, base: byteBuffer.baseAddress)
                    config.host_id = Self.slice(hostID, base: byteBuffer.baseAddress)
                    config.vm_abi = source.vmABI
                    config.render_contract = source.renderContract
                    config.bytecode_major = source.bytecodeMajor
                    config.bytecode_minor = source.bytecodeMinor
                    config.minimum_release_sequence = source.minimumReleaseSequence
                    config.trusted_keys = keyBuffer.baseAddress
                    config.trusted_key_count = UInt32(keyBuffer.count)
                    config.allowed_capabilities = capabilityBuffer.baseAddress
                    config.allowed_capability_count = UInt32(capabilityBuffer.count)
                    return try body(config)
                }
            }
        }
    }

    private mutating func append(
        _ data: Data,
        label: String,
        maximumSliceBytes: Int = 1024 * 1024
    ) throws -> Range<Int> {
        guard !data.isEmpty, data.count <= maximumSliceBytes,
              bytes.count <= Int(UInt32.max) - data.count else {
            throw NexaUpdateStoreError.invalidConfiguration("\(label) exceeds the C ABI slice limit")
        }
        let lowerBound = bytes.count
        bytes.append(contentsOf: data)
        return lowerBound..<bytes.count
    }

    private static func slice(_ range: Range<Int>, base: UnsafePointer<UInt8>?) -> NexaByteSlice {
        NexaByteSlice(
            data: base.map { $0.advanced(by: range.lowerBound) },
            length: UInt32(range.count)
        )
    }

    private static func validateText(_ value: String, label: String) throws {
        let bytes = value.utf8
        guard !bytes.isEmpty, bytes.count <= 1024 * 1024,
              !bytes.contains(where: { $0 == 0 || $0 < 0x20 || $0 == 0x7f }) else {
            throw NexaUpdateStoreError.invalidConfiguration("\(label) is empty, too long, or contains an ASCII control byte")
        }
    }
}
#endif
