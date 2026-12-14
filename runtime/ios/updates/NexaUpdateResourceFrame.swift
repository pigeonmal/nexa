#if NEXA_ENABLE_OTA_STORE
import CryptoKit
import Foundation

public enum NexaUpdateResourceFrameError: Error, Sendable, Equatable, CustomStringConvertible {
    case truncated
    case badMagic
    case unsupportedVersion(UInt16)
    case nonzeroReservedField
    case lengthMismatch
    case excessiveCount
    case emptyIdentifier
    case invalidUTF8Identifier
    case duplicateIdentifier
    case unsortedIdentifiers
    case digestMismatch(String)

    public var description: String {
        switch self {
        case .truncated: "truncated input"
        case .badMagic: "wrong magic"
        case .unsupportedVersion(let version): "unsupported version \(version)"
        case .nonzeroReservedField: "reserved field is nonzero"
        case .lengthMismatch: "declared length does not match the frame"
        case .excessiveCount: "entry count exceeds the frame bounds"
        case .emptyIdentifier: "empty resource identifier"
        case .invalidUTF8Identifier: "resource identifier is not UTF-8"
        case .duplicateIdentifier: "duplicate resource identifier"
        case .unsortedIdentifiers: "resource identifiers are not in canonical byte order"
        case .digestMismatch(let id): "SHA-256 mismatch for resource \(id)"
        }
    }
}

public enum NexaUpdateResourceFrame {
    public static func decode(_ data: Data) throws -> [NexaUpdateResource] {
        let bytes = [UInt8](data)
        guard bytes.count >= 16 else { throw NexaUpdateResourceFrameError.truncated }
        guard Array(bytes[0..<4]) == Array("NXRS".utf8) else {
            throw NexaUpdateResourceFrameError.badMagic
        }
        let version = try readUInt16(bytes, at: 4)
        guard version == 1 else { throw NexaUpdateResourceFrameError.unsupportedVersion(version) }
        guard try readUInt16(bytes, at: 6) == 0 else {
            throw NexaUpdateResourceFrameError.nonzeroReservedField
        }
        let count = UInt64(try readUInt32(bytes, at: 8))
        guard UInt64(try readUInt32(bytes, at: 12)) == UInt64(bytes.count) else {
            throw NexaUpdateResourceFrameError.lengthMismatch
        }
        guard count <= UInt64((bytes.count - 16) / 44) else {
            throw NexaUpdateResourceFrameError.excessiveCount
        }

        var resources: [NexaUpdateResource] = []
        resources.reserveCapacity(Int(count))
        var cursor = 16
        var previousIdentifier: [UInt8]?
        var seenIdentifiers = Set<Data>()

        for _ in 0..<count {
            guard bytes.count - cursor >= 44 else { throw NexaUpdateResourceFrameError.truncated }
            let identifierLength = Int(try readUInt16(bytes, at: cursor))
            guard try readUInt16(bytes, at: cursor + 2) == 0 else {
                throw NexaUpdateResourceFrameError.nonzeroReservedField
            }
            let resourceLength64 = try readUInt64(bytes, at: cursor + 4)
            let digestStart = cursor + 12
            let identifierStart = digestStart + 32
            let payloadStart64 = UInt64(identifierStart) + UInt64(identifierLength)
            guard payloadStart64 <= UInt64(bytes.count), resourceLength64 <= UInt64(bytes.count) else {
                throw NexaUpdateResourceFrameError.truncated
            }
            let payloadStart = Int(payloadStart64)
            guard resourceLength64 <= UInt64(bytes.count - payloadStart) else {
                throw NexaUpdateResourceFrameError.truncated
            }
            let payloadEnd = payloadStart + Int(resourceLength64)
            let identifierBytes = Array(bytes[identifierStart..<payloadStart])
            guard !identifierBytes.isEmpty else { throw NexaUpdateResourceFrameError.emptyIdentifier }
            guard !identifierBytes.contains(0) else {
                throw NexaUpdateResourceFrameError.invalidUTF8Identifier
            }
            guard let identifier = String(bytes: identifierBytes, encoding: .utf8) else {
                throw NexaUpdateResourceFrameError.invalidUTF8Identifier
            }
            let identifierData = Data(identifierBytes)
            guard seenIdentifiers.insert(identifierData).inserted else {
                throw NexaUpdateResourceFrameError.duplicateIdentifier
            }
            if let previousIdentifier, !previousIdentifier.lexicographicallyPrecedes(identifierBytes) {
                throw NexaUpdateResourceFrameError.unsortedIdentifiers
            }
            previousIdentifier = identifierBytes

            let payload = Data(bytes[payloadStart..<payloadEnd])
            let expectedDigest = Data(bytes[digestStart..<identifierStart])
            let actualDigest = Data(SHA256.hash(data: payload))
            guard expectedDigest == actualDigest else {
                throw NexaUpdateResourceFrameError.digestMismatch(identifier)
            }
            resources.append(NexaUpdateResource(id: identifier, data: payload))
            cursor = payloadEnd
        }
        guard cursor == bytes.count else { throw NexaUpdateResourceFrameError.lengthMismatch }
        return resources
    }

    private static func readUInt16(_ bytes: [UInt8], at offset: Int) throws -> UInt16 {
        guard offset >= 0, bytes.count - offset >= 2 else { throw NexaUpdateResourceFrameError.truncated }
        return UInt16(bytes[offset]) | (UInt16(bytes[offset + 1]) << 8)
    }

    private static func readUInt32(_ bytes: [UInt8], at offset: Int) throws -> UInt32 {
        guard offset >= 0, bytes.count - offset >= 4 else { throw NexaUpdateResourceFrameError.truncated }
        return UInt32(bytes[offset])
            | (UInt32(bytes[offset + 1]) << 8)
            | (UInt32(bytes[offset + 2]) << 16)
            | (UInt32(bytes[offset + 3]) << 24)
    }

    private static func readUInt64(_ bytes: [UInt8], at offset: Int) throws -> UInt64 {
        guard offset >= 0, bytes.count - offset >= 8 else { throw NexaUpdateResourceFrameError.truncated }
        var value: UInt64 = 0
        for index in 0..<8 {
            value |= UInt64(bytes[offset + index]) << (index * 8)
        }
        return value
    }
}
#endif
