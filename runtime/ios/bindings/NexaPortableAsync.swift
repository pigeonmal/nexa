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

    var type: NexaPortableAsyncValueType {
        switch self {
        case .bool: .bool
        case .i32: .i32
        case .i64: .i64
        case .f64: .f64
        case .utf8: .utf8
        case .bytes: .bytes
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
        record.value_tag = value.type.rawValue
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
            let bytes = Array(value.utf8)
            let start = payload.count
            payload.append(contentsOf: bytes)
            byteRanges.append(start..<payload.count)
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

    mutating func readUInt8() -> UInt8? {
        readBytes(count: 1)?.first
    }

    mutating func readUInt16() -> UInt16? {
        guard let value = readBytes(count: 2) else { return nil }
        return UInt16(value[0]) | (UInt16(value[1]) << 8)
    }

    mutating func readUInt32() -> UInt32? {
        guard let value = readBytes(count: 4) else { return nil }
        return value.enumerated().reduce(UInt32(0)) { partial, item in
            partial | (UInt32(item.element) << (UInt32(item.offset) * 8))
        }
    }

    mutating func readUInt64() -> UInt64? {
        guard let value = readBytes(count: 8) else { return nil }
        return value.enumerated().reduce(UInt64(0)) { partial, item in
            partial | (UInt64(item.element) << (UInt64(item.offset) * 8))
        }
    }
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
