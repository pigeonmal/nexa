#if NEXA_ENABLE_OTA_STORE
import Foundation
import NexaRuntimeFFI

public enum NexaUpdateActivationPolicy: Sendable {
    case nextLaunch
    case live
}

public enum NexaUpdateSlot: UInt8, Sendable {
    case baseline = 1
    case lastKnownGood = 2
    case candidate = 3
}

public enum NexaLiveDeferReason: UInt8, Sendable {
    case safe = 0
    case unsafeBoundary = 1
    case noninterruptibleOperation = 2
    case incompatibleContinuation = 3
    case incompatibleState = 4
    case nativeTransition = 5
    case unsafePersistentMigration = 6
}

public struct NexaTrustedBundleKey: Sendable {
    public let id: String
    public let publicKey: Data
    public let validFromSequence: UInt64
    public let revokedAtSequence: UInt64?

    public init(
        id: String,
        publicKey: Data,
        validFromSequence: UInt64,
        revokedAtSequence: UInt64? = nil
    ) {
        self.id = id
        self.publicKey = publicKey
        self.validFromSequence = validFromSequence
        self.revokedAtSequence = revokedAtSequence
    }
}

public struct NexaAllowedCapability: Sendable {
    public let stableID: String
    public let abiVersion: UInt32

    public init(stableID: String, abiVersion: UInt32) {
        self.stableID = stableID
        self.abiVersion = abiVersion
    }
}

public struct NexaUpdateStoreConfiguration: Sendable {
    public let privateDirectory: URL
    public let embeddedBaseline: Data
    public let baselineReleaseSequence: UInt64
    public let activationPolicy: NexaUpdateActivationPolicy
    public let appID: String
    public let channel: String
    public let hostID: String
    public let vmABI: UInt32
    public let renderContract: UInt16
    public let bytecodeMajor: UInt16
    public let bytecodeMinor: UInt16
    public let minimumReleaseSequence: UInt64
    public let trustedKeys: [NexaTrustedBundleKey]
    public let allowedCapabilities: [NexaAllowedCapability]

    public init(
        privateDirectory: URL,
        embeddedBaseline: Data,
        baselineReleaseSequence: UInt64,
        activationPolicy: NexaUpdateActivationPolicy = .nextLaunch,
        appID: String,
        channel: String,
        hostID: String,
        vmABI: UInt32,
        renderContract: UInt16,
        bytecodeMajor: UInt16,
        bytecodeMinor: UInt16,
        minimumReleaseSequence: UInt64 = 0,
        trustedKeys: [NexaTrustedBundleKey] = [],
        allowedCapabilities: [NexaAllowedCapability] = []
    ) {
        self.privateDirectory = privateDirectory
        self.embeddedBaseline = embeddedBaseline
        self.baselineReleaseSequence = baselineReleaseSequence
        self.activationPolicy = activationPolicy
        self.appID = appID
        self.channel = channel
        self.hostID = hostID
        self.vmABI = vmABI
        self.renderContract = renderContract
        self.bytecodeMajor = bytecodeMajor
        self.bytecodeMinor = bytecodeMinor
        self.minimumReleaseSequence = minimumReleaseSequence
        self.trustedKeys = trustedKeys
        self.allowedCapabilities = allowedCapabilities
    }
}

public struct NexaUpdateResource: Sendable, Equatable {
    public let id: String
    public let data: Data

    public init(id: String, data: Data) {
        self.id = id
        self.data = data
    }
}

public struct NexaUpdateArtifact: Sendable, Equatable {
    public let program: Data
    public let resources: [NexaUpdateResource]

    public init(program: Data, resources: [NexaUpdateResource]) {
        self.program = program
        self.resources = resources
    }
}

public struct NexaUpdateSelection: Sendable {
    public let slot: NexaUpdateSlot
    public let releaseSequence: UInt64
    public let programSize: UInt64
    public let resourceFrameSize: UInt64
    public let artifactDigest: Data
    public let manifestDigest: Data
    public let healthConfirmation: NexaUpdateHealthToken?

    let storeIdentity: UUID
    let selectionToken: UInt64

    init(
        slot: NexaUpdateSlot,
        releaseSequence: UInt64,
        programSize: UInt64,
        resourceFrameSize: UInt64,
        artifactDigest: Data,
        manifestDigest: Data,
        healthConfirmation: NexaUpdateHealthToken?,
        storeIdentity: UUID,
        selectionToken: UInt64
    ) {
        self.slot = slot
        self.releaseSequence = releaseSequence
        self.programSize = programSize
        self.resourceFrameSize = resourceFrameSize
        self.artifactDigest = artifactDigest
        self.manifestDigest = manifestDigest
        self.healthConfirmation = healthConfirmation
        self.storeIdentity = storeIdentity
        self.selectionToken = selectionToken
    }
}

public struct NexaUpdateHealthToken: Sendable {
    let storeIdentity: UUID
    let value: UInt64

    init(storeIdentity: UUID, value: UInt64) {
        self.storeIdentity = storeIdentity
        self.value = value
    }
}

public struct NexaLiveActivationTicket: Sendable {
    let storeIdentity: UUID
    let value: UInt64

    init(storeIdentity: UUID, value: UInt64) {
        self.storeIdentity = storeIdentity
        self.value = value
    }
}

public enum NexaLivePreparation: Sendable {
    case deferred(NexaLiveDeferReason)
    case ready(NexaLiveActivationTicket)
}

/// Host-observed signals consulted before a Live activation. The portable
/// hosts track no focus or critical-flow state today, so the session-level
/// flags are the minimal host-tracked signals: a generated host (or the
/// portable session) sets `textInputFocused` while a text input is first
/// responder and brackets non-interruptible work with the critical-flow
/// depth counter. `asyncWorkInFlight` and `nativeTransitionInProgress`
/// come from the session itself (suspended VM tasks, a pending live
/// activation). The remaining fields are supplied by the caller when a
/// handoff/structural check has already determined them.
public struct NexaLiveDeferralSignals: Sendable, Equatable {
    public var nativeTransitionInProgress: Bool
    public var criticalFlowDepth: Int
    public var textInputFocused: Bool
    public var asyncWorkInFlight: Bool
    public var navigationIncompatible: Bool
    public var stateSchemaIncompatible: Bool
    public var persistentMigrationNotRollbackSafe: Bool

    public init(
        nativeTransitionInProgress: Bool = false,
        criticalFlowDepth: Int = 0,
        textInputFocused: Bool = false,
        asyncWorkInFlight: Bool = false,
        navigationIncompatible: Bool = false,
        stateSchemaIncompatible: Bool = false,
        persistentMigrationNotRollbackSafe: Bool = false
    ) {
        self.nativeTransitionInProgress = nativeTransitionInProgress
        self.criticalFlowDepth = criticalFlowDepth
        self.textInputFocused = textInputFocused
        self.asyncWorkInFlight = asyncWorkInFlight
        self.navigationIncompatible = navigationIncompatible
        self.stateSchemaIncompatible = stateSchemaIncompatible
        self.persistentMigrationNotRollbackSafe = persistentMigrationNotRollbackSafe
    }
}

/// Pack host observations for the shared Rust Live deferral policy. An
/// unrecognized result fails closed; the InstallStore still checks admission.
public enum NexaLiveDeferralArbitration {
    public static func reason(for signals: NexaLiveDeferralSignals) -> NexaLiveDeferReason {
        var bits: UInt32 = 0
        if signals.nativeTransitionInProgress {
            bits |= UInt32(NEXA_LIVE_SIGNAL_NATIVE_TRANSITION.rawValue)
        }
        if signals.criticalFlowDepth > 0 {
            bits |= UInt32(NEXA_LIVE_SIGNAL_CRITICAL_FLOW_ACTIVE.rawValue)
        }
        if signals.asyncWorkInFlight {
            bits |= UInt32(NEXA_LIVE_SIGNAL_ASYNC_WORK_IN_FLIGHT.rawValue)
        }
        if signals.textInputFocused {
            bits |= UInt32(NEXA_LIVE_SIGNAL_TEXT_INPUT_FOCUSED.rawValue)
        }
        if signals.navigationIncompatible {
            bits |= UInt32(NEXA_LIVE_SIGNAL_NAVIGATION_INCOMPATIBLE.rawValue)
        }
        if signals.stateSchemaIncompatible {
            bits |= UInt32(NEXA_LIVE_SIGNAL_STATE_SCHEMA_INCOMPATIBLE.rawValue)
        }
        if signals.persistentMigrationNotRollbackSafe {
            bits |= UInt32(NEXA_LIVE_SIGNAL_PERSISTENT_MIGRATION_NOT_ROLLBACK_SAFE.rawValue)
        }
        var rawReason = NexaLiveDeferReason.unsafeBoundary.rawValue
        let status = nexa_runtime_arbitrate_live_deferral_v1(bits, &rawReason)
        guard status.rawValue == NEXA_FFI_OK.rawValue else { return .unsafeBoundary }
        return NexaLiveDeferReason(rawValue: rawReason) ?? .unsafeBoundary
    }
}

/// Single-use token for one NXAH import staged against a verified
/// candidate. Consumed by the first successful snapshot copy.
public struct NexaAotHandoffPreparedToken: Sendable {
    let storeIdentity: UUID
    let value: UInt64

    init(storeIdentity: UUID, value: UInt64) {
        self.storeIdentity = storeIdentity
        self.value = value
    }
}

public enum NexaUpdateStoreError: Error, Sendable, Equatable {
    case invalidConfiguration(String)
    case foreignToken
    case invalidSelection
    case invalidResourceFrame(NexaUpdateResourceFrameError)
    case updateStoreStatus(NexaUpdateStoreStatus)
}

public enum NexaUpdateStoreStatus: UInt32, Sendable, Equatable {
    case nullArgument = 1
    case invalidCount = 2
    case invalidValue = 3
    case invalidBundle = 4
    case incompatible = 5
    case untrustedKey = 6
    case signatureInvalid = 7
    case capabilityDenied = 8
    case storageFailure = 9
    case bufferTooSmall = 10
    case staleToken = 11
    case policyDenied = 12
    case noCandidate = 13
    case deferred = 14
    case noRollbackAvailable = 15
    case lockPoisoned = 16
    case panic = 255
}

extension NexaUpdateStoreError: CustomStringConvertible {
    public var description: String {
        switch self {
        case .invalidConfiguration(let reason): "Invalid OTA store configuration: \(reason)"
        case .foreignToken: "The OTA token belongs to a different store instance."
        case .invalidSelection: "The OTA store returned an invalid startup selection."
        case .invalidResourceFrame(let error): "Invalid OTA resource frame: \(error)"
        case .updateStoreStatus(let status): "OTA store operation failed: \(status)."
        }
    }
}
/// A first-render signal is meaningful only for the published candidate.
struct NexaOTAMountBoundary<Owner: AnyObject> {
    let owner: Owner
    let generation: UInt64

    func matches(renderedOwner: Owner, visibleOwner: Owner?, generation renderedGeneration: UInt64?) -> Bool {
        guard let visibleOwner, let renderedGeneration else { return false }
        return owner === renderedOwner && owner === visibleOwner && generation == renderedGeneration
    }
}
#endif
