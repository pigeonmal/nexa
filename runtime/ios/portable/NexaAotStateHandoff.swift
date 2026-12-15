import CryptoKit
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
/// yet produce this value. `NexaAotStateHandoffEncoder` turns a validated
/// input into the canonical NXAH v1 envelope the Rust receiver decodes.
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

/// Canonical NXAH v1 encoder, byte-identical to the Rust `AotStateHandoff`
/// codec in `nexa-program`: same header, domain-separated SHA-256 digest,
/// sorted full-identity entry order, tagged values, and caps. Fails closed
/// (via the shared preflight, plus control-character/context guards the Rust
/// validator applies) before producing any bytes.
enum NexaAotStateHandoffEncoder {
    static let maximumEnvelopeBytes = 32 * 1024 * 1024

    private static let magic: [UInt8] = [0x4E, 0x58, 0x41, 0x48] // NXAH
    private static let checksumDomain: [UInt8] = Array("NEXA-AOT-STATE-HANDOFF-V1\0".utf8)

    static func encode(_ input: NexaAotStateHandoffInput) throws -> Data {
        try NexaAotStateHandoffPreflight.validate(input)
        let context = input.context
        guard !containsControlCharacter(context.appIdentity),
              !containsControlCharacter(context.hostID) else {
            throw NexaAotStateHandoffPreflightError.invalidContext
        }

        var body = Writer()
        try body.string(context.appIdentity, maximum: 255)
        try body.string(context.hostID, maximum: 255)
        body.u64(context.sourceReleaseSequence)
        body.u64(context.sourceGeneration)
        body.raw(context.sourceSchemaDigest)
        body.raw(context.candidateArtifactDigest)
        body.u64(context.snapshotRevision)
        try body.count(input.navigationPath.count, maximum: NexaAotStateHandoffPreflight.maximumNavigationRoutes)
        for route in input.navigationPath {
            body.u32(route)
        }
        let sortedEntries = input.entries.sorted { identityLess($0.identity, $1.identity) }
        try body.count(sortedEntries.count, maximum: NexaAotStateHandoffPreflight.maximumEntries)
        for entry in sortedEntries {
            try writeIdentity(&body, entry.identity)
            body.raw(entry.typeFingerprint)
            try writeValue(&body, entry.value, depth: 0)
        }

        let totalLength = 12 + body.bytes.count + 32
        guard totalLength <= maximumEnvelopeBytes, body.bytes.count <= Int(UInt32.max) else {
            throw NexaAotStateHandoffPreflightError.limitExceeded
        }
        var envelope = Data()
        envelope.append(contentsOf: magic)
        envelope.append(contentsOf: Writer.littleEndian16(1))
        envelope.append(contentsOf: Writer.littleEndian16(0))
        envelope.append(contentsOf: Writer.littleEndian32(UInt32(body.bytes.count)))
        envelope.append(body.bytes)
        var digestInput = Data(checksumDomain)
        digestInput.append(envelope)
        envelope.append(contentsOf: SHA256.hash(data: digestInput))
        return envelope
    }

    private static func containsControlCharacter(_ value: String) -> Bool {
        value.unicodeScalars.contains { scalar in
            scalar.value < 0x20 || (0x7F...0x9F).contains(scalar.value)
        }
    }

    /// Rust `StateIdentity` ordering: app bytes, declaration owner, mounted
    /// instance, collection key (none < i64 < u64 < string, then value), and
    /// state declaration. String comparison is UTF-8 byte order.
    private static func identityLess(_ lhs: NexaAotStateIdentity, _ rhs: NexaAotStateIdentity) -> Bool {
        if lhs.appIdentity != rhs.appIdentity {
            return utf8Less(lhs.appIdentity, rhs.appIdentity)
        }
        if lhs.declarationOwner != rhs.declarationOwner {
            return lhs.declarationOwner < rhs.declarationOwner
        }
        if lhs.mountedInstance != rhs.mountedInstance {
            return lhs.mountedInstance < rhs.mountedInstance
        }
        if collectionKeyRank(lhs.collectionItemKey) != collectionKeyRank(rhs.collectionItemKey) {
            return collectionKeyRank(lhs.collectionItemKey) < collectionKeyRank(rhs.collectionItemKey)
        }
        switch (lhs.collectionItemKey, rhs.collectionItemKey) {
        case let (.i64(a)?, .i64(b)?) where a != b:
            return a < b
        case let (.u64(a)?, .u64(b)?) where a != b:
            return a < b
        case let (.string(a)?, .string(b)?) where a != b:
            return utf8Less(a, b)
        default:
            break
        }
        return lhs.stateDeclaration < rhs.stateDeclaration
    }

    private static func collectionKeyRank(_ key: NexaAotStateIdentity.CollectionItemKey?) -> Int {
        switch key {
        case nil: 0
        case .i64: 1
        case .u64: 2
        case .string: 3
        }
    }

    private static func utf8Less(_ lhs: String, _ rhs: String) -> Bool {
        Array(lhs.utf8).lexicographicallyPrecedes(Array(rhs.utf8))
    }

    private static func writeIdentity(_ writer: inout Writer, _ identity: NexaAotStateIdentity) throws {
        try writer.string(identity.appIdentity, maximum: 255)
        writer.u32(identity.declarationOwner)
        writer.u64(identity.mountedInstance)
        switch identity.collectionItemKey {
        case nil:
            writer.u8(0)
        case let .i64(value)?:
            writer.u8(1)
            writer.i64(value)
        case let .u64(value)?:
            writer.u8(2)
            writer.u64(value)
        case let .string(value)?:
            writer.u8(3)
            try writer.string(value, maximum: 1_024)
        }
        writer.u32(identity.stateDeclaration)
    }

    private static func writeValue(_ writer: inout Writer, _ value: NexaAotStateValue, depth: Int) throws {
        guard depth <= NexaAotStateHandoffPreflight.maximumDepth else {
            throw NexaAotStateHandoffPreflightError.limitExceeded
        }
        switch value {
        case .null:
            writer.u8(0)
        case let .bool(flag):
            writer.u8(1)
            writer.u8(flag ? 1 : 0)
        case let .i32(number):
            writer.u8(2)
            writer.i32(number)
        case let .i64(number):
            writer.u8(3)
            writer.i64(number)
        case let .f64(number):
            writer.u8(4)
            writer.u64(number.bitPattern)
        case let .string(text):
            writer.u8(5)
            try writer.string(text, maximum: NexaAotStateHandoffPreflight.maximumSingleValueBytes)
        case let .bytes(data):
            writer.u8(6)
            try writer.bytes(data, maximum: NexaAotStateHandoffPreflight.maximumSingleValueBytes)
        case let .list(items):
            writer.u8(7)
            try writer.count(items.count, maximum: NexaAotStateHandoffPreflight.maximumEntries)
            for item in items {
                try writeValue(&writer, item, depth: depth + 1)
            }
        case let .record(fields):
            writer.u8(8)
            try writer.count(fields.count, maximum: NexaAotStateHandoffPreflight.maximumEntries)
            for field in fields {
                writer.u32(field.fieldID)
                try writeValue(&writer, field.value, depth: depth + 1)
            }
        case let .enumeration(variantID, payload):
            writer.u8(9)
            writer.u32(variantID)
            if let payload {
                writer.u8(1)
                try writeValue(&writer, payload, depth: depth + 1)
            } else {
                writer.u8(0)
            }
        }
    }

    private struct Writer {
        var bytes = Data()

        mutating func raw(_ data: Data) {
            bytes.append(data)
        }

        mutating func u8(_ value: UInt8) {
            bytes.append(value)
        }

        mutating func u32(_ value: UInt32) {
            bytes.append(contentsOf: Self.littleEndian32(value))
        }

        mutating func u64(_ value: UInt64) {
            bytes.append(contentsOf: Self.littleEndian64(value))
        }

        mutating func i32(_ value: Int32) {
            u32(UInt32(bitPattern: value))
        }

        mutating func i64(_ value: Int64) {
            u64(UInt64(bitPattern: value))
        }

        mutating func count(_ value: Int, maximum: Int) throws {
            guard value >= 0, value <= maximum, let counted = UInt32(exactly: value) else {
                throw NexaAotStateHandoffPreflightError.limitExceeded
            }
            u32(counted)
        }

        mutating func bytes(_ data: Data, maximum: Int) throws {
            try count(data.count, maximum: maximum)
            bytes.append(data)
        }

        mutating func string(_ value: String, maximum: Int) throws {
            try bytes(Data(value.utf8), maximum: maximum)
        }

        static func littleEndian16(_ value: UInt16) -> [UInt8] {
            [UInt8(value & 0xFF), UInt8((value >> 8) & 0xFF)]
        }

        static func littleEndian32(_ value: UInt32) -> [UInt8] {
            (0..<4).map { UInt8((value >> UInt32($0 * 8)) & 0xFF) }
        }

        static func littleEndian64(_ value: UInt64) -> [UInt8] {
            (0..<8).map { UInt8((value >> UInt64($0 * 8)) & 0xFF) }
        }
    }
}
