import Foundation
import NexaRuntimeFFI

enum NexaPortableAsyncValueType: UInt8, CaseIterable {
    case bool = 1
    case i32 = 2
    case i64 = 3
    case f64 = 5
    case utf8 = 6
    case bytes = 7
}

enum NexaPortableAsyncValue: Equatable {
    case bool(Bool)
    case i32(Int32)
    case i64(Int64)
    case f64(Double)
    case utf8(String)
    case bytes(Data)
    case composite(NexaPortableCompositeValue)

    var type: NexaPortableAsyncValueType? {
        switch self {
        case .bool: .bool
        case .i32: .i32
        case .i64: .i64
        case .f64: .f64
        case .utf8: .utf8
        case .bytes: .bytes
        case .composite: nil
        }
    }
}

struct NexaPortableCapabilityGrant {
    let capabilityID: UInt32
    let stableID: String
    let abiVersion: UInt32
    let argumentTypes: [NexaPortableAsyncValueType]
    let resultType: NexaPortableAsyncValueType?
    let interruptible: Bool
    let idempotent: Bool
}

extension NexaPortableCapabilityGrant {
    /// Host-owned grant for the frozen portable `Time.sleep` effect. The
    /// values are source constants and are never inferred from program bytes.
    static let timeSleep = NexaPortableCapabilityGrant(
        capabilityID: 1_689_796_146,
        stableID: "nexa.core.time.sleep",
        abiVersion: 1,
        argumentTypes: [.i64],
        resultType: nil,
        interruptible: true,
        idempotent: false
    )
}

struct NexaPortableTaskOwner {
    let declarationOwner: UInt64
    let mountedInstance: UInt64
    let cancellationScope: UInt64
}

struct NexaPortableAsyncTaskToken: Hashable {
    let runtimeInstance: UInt64
    let generation: UInt64
    let taskID: UInt64
}

struct NexaPortableAsyncEffectToken: Hashable {
    let runtimeInstance: UInt64
    let generation: UInt64
    let taskID: UInt64
    let requestID: UInt64
}

struct NexaPortableAsyncEffect {
    let token: NexaPortableAsyncEffectToken
    let capabilityID: UInt32
    let interruptible: Bool
    let idempotent: Bool
    let arguments: [NexaPortableAsyncValue]
}

struct NexaPortableAsyncStart {
    let completed: Bool
    let task: NexaPortableAsyncTaskToken?
}

enum NexaPortableBuiltInLoadResult {
    case registrationFailed(NexaFfiStatus)
    case loadResult(NexaFfiStatus)
}

enum NexaPortableAsyncPollResult {
    case effect(NexaPortableAsyncEffect)
    case empty
    case failure(NexaFfiStatus)
    case invalidRecord(cancelledTask: NexaPortableAsyncTaskToken?)
}

enum NexaPortableAsyncCompletion {
    case value(NexaPortableAsyncValue)
    case void
    case failure(UInt32)
}

let nexaPortableAsyncHeaderBytes = 64
let nexaPortableAsyncMaximumPayloadBytes = 1_048_576
let nexaPortableAsyncMaximumArguments = 256

/// Builds temporary C records whose string/byte pointers remain valid only
/// for the duration of the closure. The Rust ABI copies every slice in-call.
func withNexaPortableAsyncValues<Result>(
    _ values: [NexaPortableAsyncValue],
    _ body: (UnsafeBufferPointer<NexaValueV1>) -> Result
) -> Result? {
    guard values.count <= nexaPortableAsyncMaximumArguments else { return nil }
    var payload: [UInt8] = []
    var byteRanges: [Range<Int>?] = []
    byteRanges.reserveCapacity(values.count)
    var records: [NexaValueV1] = []
    records.reserveCapacity(values.count)

    for value in values {
        var record = NexaValueV1()
        guard let type = value.type else { return nil }
        record.value_tag = type.rawValue
        record.reserved = (0, 0, 0)
        switch value {
        case let .bool(value):
            record.value.boolean_value = value ? 1 : 0
            byteRanges.append(nil)
        case let .i32(value):
            record.value.i32_value = value
            byteRanges.append(nil)
        case let .i64(value):
            record.value.i64_value = value
            byteRanges.append(nil)
        case let .f64(value):
            record.value.f64_value = value
            byteRanges.append(nil)
        case let .utf8(value):
            let start = payload.count
            payload.append(contentsOf: value.utf8)
            byteRanges.append(start..<payload.count)
        case .composite: return nil
        case let .bytes(value):
            let start = payload.count
            payload.append(contentsOf: value)
            byteRanges.append(start..<payload.count)
        }
        records.append(record)
    }
    guard payload.count <= nexaPortableAsyncMaximumPayloadBytes else { return nil }

    return payload.withUnsafeBufferPointer { payloadBuffer in
        for (index, range) in byteRanges.enumerated() {
            guard let range else { continue }
            records[index].value.slice.data = range.isEmpty
                ? nil
                : payloadBuffer.baseAddress?.advanced(by: range.lowerBound)
            records[index].value.slice.length = UInt32(range.count)
        }
        return records.withUnsafeBufferPointer(body)
    }
}

private struct NexaPortableNXEFReader {
    let bytes: [UInt8]
    private(set) var offset = 0

    mutating func readBytes(count: Int) -> [UInt8]? {
        guard count >= 0,
              offset <= bytes.count,
              count <= bytes.count - offset else { return nil }
        defer { offset += count }
        return Array(bytes[offset..<(offset + count)])
    }

    private mutating func integer<T: FixedWidthInteger>(_ type: T.Type) -> T? {
        guard bytes.count - offset >= MemoryLayout<T>.size else { return nil }
        defer { offset += MemoryLayout<T>.size }
        return bytes.withUnsafeBytes { T(littleEndian: $0.loadUnaligned(fromByteOffset: offset, as: type)) }
    }

    mutating func readUInt8() -> UInt8? { integer(UInt8.self) }
    mutating func readUInt16() -> UInt16? { integer(UInt16.self) }
    mutating func readUInt32() -> UInt32? { integer(UInt32.self) }
    mutating func readUInt64() -> UInt64? { integer(UInt64.self) }

}

func decodeNexaPortableNXEF(_ data: Data) -> NexaPortableAsyncEffect? {
    guard data.count >= nexaPortableAsyncHeaderBytes,
          data.count <= nexaPortableAsyncHeaderBytes + nexaPortableAsyncMaximumPayloadBytes else {
        return nil
    }
    var reader = NexaPortableNXEFReader(bytes: Array(data))
    guard reader.readBytes(count: 4) == Array("NXEF".utf8),
          reader.readUInt16() == 1,
          reader.readUInt16() == 0,
          reader.readUInt32() == UInt32(nexaPortableAsyncHeaderBytes),
          reader.readUInt32() == 0,
          let runtimeInstance = reader.readUInt64(),
          runtimeInstance != 0,
          let generation = reader.readUInt64(),
          let taskID = reader.readUInt64(),
          taskID != 0,
          let requestID = reader.readUInt64(),
          requestID != 0,
          let capabilityID = reader.readUInt32(),
          let effectFlags = reader.readUInt32(),
          effectFlags & ~UInt32(0b11) == 0,
          let argumentCount = reader.readUInt32(),
          argumentCount <= nexaPortableAsyncMaximumArguments,
          let payloadLength = reader.readUInt32(),
          payloadLength <= nexaPortableAsyncMaximumPayloadBytes,
          Int(payloadLength) == data.count - nexaPortableAsyncHeaderBytes else {
        return nil
    }

    var arguments: [NexaPortableAsyncValue] = []
    arguments.reserveCapacity(Int(argumentCount))
    for _ in 0..<argumentCount {
        guard let tag = reader.readUInt8(),
              reader.readBytes(count: 3) == [0, 0, 0],
              let length = reader.readUInt32(),
              length <= payloadLength,
              let bytes = reader.readBytes(count: Int(length)) else {
            return nil
        }
        switch tag {
        case NexaPortableAsyncValueType.bool.rawValue:
            guard bytes.count == 1, bytes[0] <= 1 else { return nil }
            arguments.append(.bool(bytes[0] == 1))
        case NexaPortableAsyncValueType.i32.rawValue:
            guard bytes.count == 4 else { return nil }
            let bits = bytes.enumerated().reduce(UInt32(0)) { partial, item in
                partial | (UInt32(item.element) << (UInt32(item.offset) * 8))
            }
            arguments.append(.i32(Int32(bitPattern: bits)))
        case NexaPortableAsyncValueType.i64.rawValue:
            guard bytes.count == 8 else { return nil }
            let bits = bytes.enumerated().reduce(UInt64(0)) { partial, item in
                partial | (UInt64(item.element) << (UInt64(item.offset) * 8))
            }
            arguments.append(.i64(Int64(bitPattern: bits)))
        case NexaPortableAsyncValueType.f64.rawValue:
            guard bytes.count == 8 else { return nil }
            let bits = bytes.enumerated().reduce(UInt64(0)) { partial, item in
                partial | (UInt64(item.element) << (UInt64(item.offset) * 8))
            }
            arguments.append(.f64(Double(bitPattern: bits)))
        case NexaPortableAsyncValueType.utf8.rawValue:
            guard let string = String(bytes: bytes, encoding: .utf8) else { return nil }
            arguments.append(.utf8(string))
        case NexaPortableAsyncValueType.bytes.rawValue:
            arguments.append(.bytes(Data(bytes)))
        case 8:
            guard case .composite(let value) = decodeStateValue(tag: tag, payload: bytes, allowComposite: true) else { return nil }
            arguments.append(.composite(value))
        default:
            return nil
        }
    }
    guard reader.offset == data.count else { return nil }
    return NexaPortableAsyncEffect(
        token: NexaPortableAsyncEffectToken(
            runtimeInstance: runtimeInstance,
            generation: generation,
            taskID: taskID,
            requestID: requestID
        ),
        capabilityID: capabilityID,
        interruptible: effectFlags & 1 != 0,
        idempotent: effectFlags & 2 != 0,
        arguments: arguments
    )
}

func decodeNexaPortableNXEFTaskToken(_ data: Data) -> NexaPortableAsyncTaskToken? {
    guard data.count >= 40 else { return nil }
    var reader = NexaPortableNXEFReader(bytes: Array(data))
    guard reader.readBytes(count: 4) == Array("NXEF".utf8),
          reader.readUInt16() == 1,
          reader.readUInt16() == 0,
          reader.readUInt32() == UInt32(nexaPortableAsyncHeaderBytes),
          reader.readUInt32() == 0,
          let runtimeInstance = reader.readUInt64(),
          runtimeInstance != 0,
          let generation = reader.readUInt64(),
          let taskID = reader.readUInt64(),
          taskID != 0 else {
        return nil
    }
    return NexaPortableAsyncTaskToken(
        runtimeInstance: runtimeInstance,
        generation: generation,
        taskID: taskID
    )
}

indirect enum NexaRegisterType {
    case scalar(NexaPortableAsyncValueType)
    case list(NexaRegisterType), optional(NexaRegisterType)
    case value(UInt32), object(UInt32)

    func encode(to bytes: inout [UInt8]) {
        switch self {
        case .scalar(let scalar): bytes.append(scalar.rawValue)
        case .list(let inner): bytes.append(8); inner.encode(to: &bytes)
        case .optional(let inner): bytes.append(10); inner.encode(to: &bytes)
        case .value(let id), .object(let id):
            if case .value = self { bytes.append(9) } else { bytes.append(11) }
            withUnsafeBytes(of: id.littleEndian) { bytes.append(contentsOf: $0) }
        }
    }
}

struct NexaPortableTLV: Equatable {
    let tag: UInt8
    let bytes: [UInt8]

    static func optional(_ result: Self?) -> Self {
        guard let result else { return Self(tag: 8, bytes: [11, 0]) }
        var payload: [UInt8] = [11, 1]
        payload.reserveCapacity(7 + result.bytes.count)
        if result.tag != 8 { payload.append(result.tag) }
        if result.tag == 6 || result.tag == 7 {
            withUnsafeBytes(of: UInt32(result.bytes.count).littleEndian) { payload.append(contentsOf: $0) }
        }
        payload.append(contentsOf: result.bytes)
        return Self(tag: 8, bytes: payload)
    }
}

enum NexaGenericCompletion {
    case value(NexaPortableTLV), void, failure(String), typedFailure(NexaPortableTLV)

    var wire: (UInt8, NexaPortableTLV) {
        switch self {
        case .value(let value): (0, value)
        case .void: (1, .init(tag: 0, bytes: []))
        case .failure(let message): (2, .init(tag: 0, bytes: Array(message.utf8)))
        case .typedFailure(let value): (3, value)
        }
    }
}

struct NexaNavigationEvent {
    let stableID: String
    let result: NexaPortableTLV?

    var returnID: UInt32 {
        stableID.utf8.reduce(0x84222325) { ($0 ^ UInt32($1)) &* 0x1b3 }
    }

    static func decode(_ bytes: [UInt8]) -> Self? {
        var reader = NexaPortableNXEFReader(bytes: bytes)
        guard reader.readUInt32() == 0x454e584e, reader.readUInt32() == 1,
              reader.readUInt32() == 32, reader.readUInt32() == 0,
              let count = reader.readUInt32(), (1...128).contains(count),
              let tag = reader.readUInt8(), reader.readBytes(count: 3) == [0, 0, 0],
              let size = reader.readUInt32(), size <= nexaPortableAsyncMaximumPayloadBytes,
              reader.readUInt32() == 0,
              let name = reader.readBytes(count: Int(count)),
              let id = String(bytes: name, encoding: .utf8),
              let payload = reader.readBytes(count: Int(size)), reader.offset == bytes.count else { return nil }
        if id == "navigation.back", tag == 0, size == 0 { return Self(stableID: id, result: nil) }
        guard id.hasPrefix("navigation.back-with-result."), id.count > "navigation.back-with-result.".count,
              decodeStateValue(tag: tag, payload: payload, allowComposite: true) != nil else { return nil }
        return Self(stableID: id, result: .init(tag: tag, bytes: payload))
    }
}
