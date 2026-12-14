import Foundation

/// Explicit identity supplied by a generated AOT exporter. This intentionally
/// does not derive mounted or collection identity from NXVS `StateId` values.
struct NexaAotStateIdentity: Hashable, Sendable {
    enum CollectionItemKey: Hashable, Sendable {
        case i64(Int64)
        case u64(UInt64)
        case string(String)

        static func == (lhs: Self, rhs: Self) -> Bool {
            switch (lhs, rhs) {
            case let (.i64(a), .i64(b)): a == b
            case let (.u64(a), .u64(b)): a == b
            case let (.string(a), .string(b)): a.utf8.elementsEqual(b.utf8)
            default: false
            }
        }

        func hash(into hasher: inout Hasher) {
            switch self {
            case let .i64(value): hasher.combine(1); hasher.combine(value)
            case let .u64(value): hasher.combine(2); hasher.combine(value)
            case let .string(value):
                hasher.combine(3)
                for byte in value.utf8 { hasher.combine(byte) }
            }
        }
    }

    let appIdentity: String
    let declarationOwner: UInt32
    let mountedInstance: UInt64
    let collectionItemKey: CollectionItemKey?
    let stateDeclaration: UInt32

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.appIdentity.utf8.elementsEqual(rhs.appIdentity.utf8) &&
            lhs.declarationOwner == rhs.declarationOwner &&
            lhs.mountedInstance == rhs.mountedInstance &&
            lhs.collectionItemKey == rhs.collectionItemKey &&
            lhs.stateDeclaration == rhs.stateDeclaration
    }

    func hash(into hasher: inout Hasher) {
        hasher.combine(appIdentity.utf8.count)
        for byte in appIdentity.utf8 { hasher.combine(byte) }
        hasher.combine(declarationOwner)
        hasher.combine(mountedInstance)
        hasher.combine(collectionItemKey)
        hasher.combine(stateDeclaration)
    }
}

indirect enum NexaAotStateValue: Sendable, Equatable {
    case null
    case bool(Bool)
    case i32(Int32)
    case i64(Int64)
    case f64(Double)
    case string(String)
    case bytes(Data)
    case list([NexaAotStateValue])
    case record([NexaAotStateField])
    case enumeration(variantID: UInt32, payload: NexaAotStateValue?)
}

struct NexaAotStateField: Sendable, Equatable {
    let fieldID: UInt32
    let value: NexaAotStateValue
}

struct NexaAotStateEntry: Sendable, Equatable {
    let identity: NexaAotStateIdentity
    let typeFingerprint: Data
    let value: NexaAotStateValue
}

struct NexaAotStateHandoffContext: Sendable, Equatable {
    let appIdentity: String
    let hostID: String
    let sourceReleaseSequence: UInt64
    let sourceGeneration: UInt64
    let snapshotRevision: UInt64
    let sourceSchemaDigest: Data
    let candidateArtifactDigest: Data
}

/// Input model for the frozen NXAH v1 codec. Generated hosts must provide the
/// full stable identities and fingerprints; the current AOT generators do not
/// yet produce this value. This preflight does not create an NXAH envelope.
struct NexaAotStateHandoffInput: Sendable, Equatable {
    let context: NexaAotStateHandoffContext
    let navigationPath: [UInt32]
    let entries: [NexaAotStateEntry]
}

enum NexaAotStateHandoffPreflightError: Error, Equatable {
    case invalidContext
    case invalidDigest
    case invalidIdentity
    case duplicateIdentity
    case invalidFingerprint
    case limitExceeded
    case duplicateRecordField
}

enum NexaAotStateHandoffPreflight {
    static let maximumEntries = 65_536
    static let maximumNavigationRoutes = 4_096
    static let maximumAggregateValueBytes = 16 * 1024 * 1024
    static let maximumSingleValueBytes = 1_048_576
    static let maximumValueNodes = 1_000_000
    static let maximumDepth = 64

    static func validate(_ input: NexaAotStateHandoffInput) throws {
        let context = input.context
        guard validUTF8Length(context.appIdentity, maximum: 255),
              validUTF8Length(context.hostID, maximum: 255),
              context.sourceReleaseSequence > 0,
              context.sourceGeneration > 0 else {
            throw NexaAotStateHandoffPreflightError.invalidContext
        }
        guard context.sourceSchemaDigest.count == 32,
              context.candidateArtifactDigest.count == 32 else {
            throw NexaAotStateHandoffPreflightError.invalidDigest
        }
        guard input.navigationPath.count <= maximumNavigationRoutes,
              input.entries.count <= maximumEntries else {
            throw NexaAotStateHandoffPreflightError.limitExceeded
        }

        var identities = Set<NexaAotStateIdentity>()
        var variableBytes = 0
        var valueNodes = 0
        for entry in input.entries {
            let identity = entry.identity
            guard identity.appIdentity == context.appIdentity,
                  validUTF8Length(identity.appIdentity, maximum: 255) else {
                throw NexaAotStateHandoffPreflightError.invalidIdentity
            }
            if case let .string(key)? = identity.collectionItemKey,
               !validUTF8Length(key, maximum: 1_024) {
                throw NexaAotStateHandoffPreflightError.limitExceeded
            }
            try addVariableBytes(identity.appIdentity.utf8.count, to: &variableBytes)
            if case let .string(key)? = identity.collectionItemKey {
                try addVariableBytes(key.utf8.count, to: &variableBytes)
            }
            guard identities.insert(identity).inserted else {
                throw NexaAotStateHandoffPreflightError.duplicateIdentity
            }
            guard entry.typeFingerprint.count == 32 else {
                throw NexaAotStateHandoffPreflightError.invalidFingerprint
            }
            try validateValue(entry.value, depth: 0, variableBytes: &variableBytes, valueNodes: &valueNodes)
        }
    }

    private static func validateValue(
        _ value: NexaAotStateValue,
        depth: Int,
        variableBytes: inout Int,
        valueNodes: inout Int
    ) throws {
        valueNodes += 1
        guard depth <= maximumDepth, valueNodes <= maximumValueNodes else {
            throw NexaAotStateHandoffPreflightError.limitExceeded
        }
        switch value {
        case .null, .bool, .i32, .i64, .f64:
            return
        case let .string(string):
            guard string.utf8.count <= maximumSingleValueBytes else {
                throw NexaAotStateHandoffPreflightError.limitExceeded
            }
            try addVariableBytes(string.utf8.count, to: &variableBytes)
        case let .bytes(bytes):
            guard bytes.count <= maximumSingleValueBytes else {
                throw NexaAotStateHandoffPreflightError.limitExceeded
            }
            try addVariableBytes(bytes.count, to: &variableBytes)
        case let .list(values):
            guard values.count <= maximumEntries else {
                throw NexaAotStateHandoffPreflightError.limitExceeded
            }
            for item in values {
                try validateValue(item, depth: depth + 1, variableBytes: &variableBytes, valueNodes: &valueNodes)
            }
        case let .record(fields):
            guard fields.count <= maximumEntries else {
                throw NexaAotStateHandoffPreflightError.limitExceeded
            }
            var previousFieldID: UInt32?
            for field in fields {
                guard previousFieldID.map({ $0 < field.fieldID }) ?? true else {
                    throw NexaAotStateHandoffPreflightError.duplicateRecordField
                }
                previousFieldID = field.fieldID
                try validateValue(field.value, depth: depth + 1, variableBytes: &variableBytes, valueNodes: &valueNodes)
            }
        case let .enumeration(_, payload):
            if let payload {
                try validateValue(payload, depth: depth + 1, variableBytes: &variableBytes, valueNodes: &valueNodes)
            }
        }
    }

    private static func addVariableBytes(_ count: Int, to total: inout Int) throws {
        let (next, overflow) = total.addingReportingOverflow(count)
        guard !overflow, next <= maximumAggregateValueBytes else {
            throw NexaAotStateHandoffPreflightError.limitExceeded
        }
        total = next
    }

    private static func validUTF8Length(_ value: String, maximum: Int) -> Bool {
        let count = value.utf8.count
        return count > 0 && count <= maximum
    }
}
