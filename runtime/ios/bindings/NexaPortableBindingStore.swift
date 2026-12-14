import Foundation
import NexaRuntimeFFI
import Combine

private let nexaPortableMaxBatchCount = 4_096
private let nexaPortableMaxBatchBytes = 1_048_576

struct NexaPortableBindingKey: Hashable {
    let nodeID: UInt64
    let bindingID: UInt32
}

enum NexaPortableBindingType: Equatable {
    case bool(nullable: Bool)
    case i32(nullable: Bool)
    case i64(nullable: Bool)
    case f32(nullable: Bool)
    case f64(nullable: Bool)
    case utf8(nullable: Bool)
    case bytes(nullable: Bool)

    var valueTag: UInt8 {
        switch self {
        case .bool: UInt8(NEXA_VALUE_BOOL.rawValue)
        case .i32: UInt8(NEXA_VALUE_I32.rawValue)
        case .i64: UInt8(NEXA_VALUE_I64.rawValue)
        case .f32: UInt8(NEXA_VALUE_F32.rawValue)
        case .f64: UInt8(NEXA_VALUE_F64.rawValue)
        case .utf8: UInt8(NEXA_VALUE_UTF8.rawValue)
        case .bytes: UInt8(NEXA_VALUE_BYTES.rawValue)
        }
    }

    var isNullable: Bool {
        switch self {
        case let .bool(nullable), let .i32(nullable), let .i64(nullable),
             let .f32(nullable), let .f64(nullable), let .utf8(nullable),
             let .bytes(nullable): nullable
        }
    }
}

enum NexaPortableBindingValue: Equatable {
    case null
    case bool(Bool)
    case i32(Int32)
    case i64(Int64)
    case f32(Float)
    case f64(Double)
    case utf8(String)
    case bytes(Data)
}

struct NexaPortableBindingUpdate {
    let key: NexaPortableBindingKey
    let value: NexaPortableBindingValue

    var valueTag: UInt8 {
        switch value {
        case .null: UInt8(NEXA_VALUE_NULL.rawValue)
        case .bool: UInt8(NEXA_VALUE_BOOL.rawValue)
        case .i32: UInt8(NEXA_VALUE_I32.rawValue)
        case .i64: UInt8(NEXA_VALUE_I64.rawValue)
        case .f32: UInt8(NEXA_VALUE_F32.rawValue)
        case .f64: UInt8(NEXA_VALUE_F64.rawValue)
        case .utf8: UInt8(NEXA_VALUE_UTF8.rawValue)
        case .bytes: UInt8(NEXA_VALUE_BYTES.rawValue)
        }
    }
}

@MainActor
final class NexaPortableBindingStore: ObservableObject {
    private let owner: NexaPortableRuntime
    private var runtime: OpaquePointer { owner.bindingHandle }
    @Published private(set) var generation: UInt64
    @Published private(set) var values: [NexaPortableBindingKey: NexaPortableBindingValue] = [:]
    private var schema: [NexaPortableBindingKey: NexaPortableBindingType] = [:]

    init(runtime: NexaPortableRuntime) {
        owner = runtime
        generation = runtime.generation
    }

    func define(_ key: NexaPortableBindingKey, as type: NexaPortableBindingType) -> NexaFfiStatus {
        let status = nexa_runtime_define_binding_v1(
            runtime,
            key.nodeID,
            key.bindingID,
            type.valueTag,
            type.isNullable ? 1 : 0
        )
        if status == NEXA_FFI_OK { schema[key] = type }
        return status
    }

    /// Performs one Rust call for the whole UI update set, then publishes one
    /// observable snapshot only after the native batch has committed.
    func apply(_ updates: [NexaPortableBindingUpdate]) -> NexaFfiStatus {
        guard updates.count <= nexaPortableMaxBatchCount else { return NEXA_FFI_INVALID_COUNT }
        var payloadByteCount = 0
        var payloadRanges: [Range<Int>?] = []
        payloadRanges.reserveCapacity(updates.count)
        var payloadStorage: [UInt8] = []
        for update in updates {
            let payloadSize: Int
            switch update.value {
            case let .utf8(text): payloadSize = text.utf8.count
            case let .bytes(data): payloadSize = data.count
            default:
                payloadRanges.append(nil)
                continue
            }
            let (nextCount, overflow) = payloadByteCount.addingReportingOverflow(payloadSize)
            guard !overflow, nextCount <= nexaPortableMaxBatchBytes else {
                return NEXA_FFI_INVALID_COUNT
            }
            let start = payloadStorage.count
            switch update.value {
            case let .utf8(text): payloadStorage.append(contentsOf: text.utf8)
            case let .bytes(data): payloadStorage.append(contentsOf: data)
            default: break
            }
            payloadByteCount = nextCount
            payloadRanges.append(start..<payloadStorage.count)
        }
        let status = payloadStorage.withUnsafeBufferPointer { payloadBuffer in
            let records = updates.enumerated().map { index, update in
                makeRecord(
                    update,
                    payloadBase: payloadBuffer.baseAddress,
                    payloadRange: payloadRanges[index]
                )
            }
            return records.withUnsafeBufferPointer { recordsBuffer in
                nexa_runtime_apply_binding_updates_v1(
                    runtime,
                    recordsBuffer.baseAddress,
                    UInt32(recordsBuffer.count),
                    generation
                )
            }
        }
        guard status == NEXA_FFI_OK else { return status }

        var candidate = values
        for update in updates {
            candidate[update.key] = update.value
        }
        values = candidate
        return status
    }

    func advanceGeneration(to next: UInt64) -> NexaFfiStatus {
        // The FFI activation transaction clears native binding slots; callers
        // must register the new generation's contract-derived schema again.
        guard generation < UInt64.max, next == generation + 1 else {
            return NEXA_FFI_STALE_GENERATION
        }
        schema.removeAll(keepingCapacity: true)
        values.removeAll(keepingCapacity: true)
        generation = next
        return NEXA_FFI_OK
    }

    func value(for key: NexaPortableBindingKey) -> NexaPortableBindingValue? {
        values[key]
    }

    /// Publishes values decoded from one consistent VM snapshot in one
    /// observable update. The Rust VM remains the source of truth.
    func seed(_ updates: [NexaPortableBindingUpdate]) {
        var candidate = values
        for update in updates {
            candidate[update.key] = update.value
        }
        values = candidate
    }

    /// Replaces the observable projection with one complete, consistent VM
    /// snapshot. Assigning once publishes the batch atomically to SwiftUI.
    func replaceSnapshot(_ updates: [NexaPortableBindingUpdate]) {
        var candidate: [NexaPortableBindingKey: NexaPortableBindingValue] = [:]
        candidate.reserveCapacity(updates.count)
        for update in updates {
            candidate[update.key] = update.value
        }
        values = candidate
    }
}

private func makeRecord(
    _ update: NexaPortableBindingUpdate,
    payloadBase: UnsafePointer<UInt8>?,
    payloadRange: Range<Int>?
) -> NexaBindingUpdate {
    var record = NexaBindingUpdate()
    record.node_id = update.key.nodeID
    record.binding_id = update.key.bindingID
    record.value_tag = update.valueTag
    record.reserved = (0, 0, 0)
    switch update.value {
    case .null:
        record.value = NexaValuePayload()
    case let .bool(value):
        record.value.boolean_value = value ? 1 : 0
    case let .i32(value):
        record.value.i32_value = value
    case let .i64(value):
        record.value.i64_value = value
    case let .f32(value):
        record.value.f32_value = value
    case let .f64(value):
        record.value.f64_value = value
    case .utf8, .bytes:
        record.value.slice.data = payloadRange.flatMap { range in
            payloadBase?.advanced(by: range.lowerBound)
        }
        record.value.slice.length = UInt32(payloadRange?.count ?? 0)
    }
    return record
}
struct NexaPortableStateValue: Equatable {
    let stateID: UInt32
    let declarationOwner: UInt32
    let typeFingerprint: Data
    let value: NexaPortableBindingValue
}

struct NexaPortableStateSnapshot: Equatable {
    let generation: UInt64
    let stateRevision: UInt64
    let values: [NexaPortableStateValue]

    static func decode(_ data: Data) -> NexaPortableStateSnapshot? {
        guard data.count <= 16 * 1024 * 1024 else { return nil }
        var reader = NexaSnapshotReader(data: data)
        guard reader.readBytes(count: 4) == Array("NXVS".utf8),
              reader.readUInt16() == 1,
              reader.readUInt16() == 0,
              reader.readUInt32() == 40,
              reader.readUInt32() == 0,
              let generation = reader.readUInt64(),
              let stateRevision = reader.readUInt64(),
              let entryCount = reader.readUInt32(),
              let totalBytes = reader.readUInt32(),
              totalBytes == UInt32(data.count),
              entryCount <= 65_536 else {
            return nil
        }

        var values: [NexaPortableStateValue] = []
        values.reserveCapacity(Int(entryCount))
        var previousID: UInt32?

        for _ in 0..<entryCount {
            guard let stateID = reader.readUInt32(),
                  let declarationOwner = reader.readUInt32(),
                  let fingerprintBytes = reader.readBytes(count: 32),
                  let tag = reader.readUInt8(),
                  let reserved = reader.readBytes(count: 3),
                  reserved == [0, 0, 0],
                  let payloadLength = reader.readUInt32(),
                  payloadLength <= 1_048_576,
                  let payload = reader.readBytes(count: Int(payloadLength)),
                  previousID.map({ $0 < stateID }) ?? true,
                  let value = decodeStateValue(tag: tag, payload: payload) else {
                return nil
            }
            previousID = stateID
            values.append(
                NexaPortableStateValue(
                    stateID: stateID,
                    declarationOwner: declarationOwner,
                    typeFingerprint: Data(fingerprintBytes),
                    value: value
                )
            )
        }

        guard reader.isAtEnd else { return nil }
        return NexaPortableStateSnapshot(
            generation: generation,
            stateRevision: stateRevision,
            values: values
        )
    }
}

private func decodeStateValue(tag: UInt8, payload: [UInt8]) -> NexaPortableBindingValue? {
    var reader = NexaSnapshotReader(bytes: payload)
    switch tag {
    case UInt8(NEXA_VALUE_NULL.rawValue):
        return payload.isEmpty ? .null : nil
    case UInt8(NEXA_VALUE_BOOL.rawValue):
        guard payload.count == 1, let value = reader.readUInt8(), value <= 1 else { return nil }
        return .bool(value == 1)
    case UInt8(NEXA_VALUE_I32.rawValue):
        guard payload.count == 4, let bits = reader.readUInt32() else { return nil }
        return .i32(Int32(bitPattern: bits))
    case UInt8(NEXA_VALUE_I64.rawValue):
        guard payload.count == 8, let bits = reader.readUInt64() else { return nil }
        return .i64(Int64(bitPattern: bits))
    case UInt8(NEXA_VALUE_F64.rawValue):
        guard payload.count == 8, let bits = reader.readUInt64() else { return nil }
        return .f64(Double(bitPattern: bits))
    case UInt8(NEXA_VALUE_UTF8.rawValue):
        guard let value = String(bytes: payload, encoding: .utf8) else { return nil }
        return .utf8(value)
    case UInt8(NEXA_VALUE_BYTES.rawValue):
        return .bytes(Data(payload))
    default:
        return nil
    }
}

private struct NexaSnapshotReader {
    private let bytes: [UInt8]
    private(set) var offset = 0

    init(data: Data) {
        bytes = Array(data)
    }

    init(bytes: [UInt8]) {
        self.bytes = bytes
    }

    var isAtEnd: Bool { offset == bytes.count }

    mutating func readUInt8() -> UInt8? {
        guard let byte = readBytes(count: 1)?.first else { return nil }
        return byte
    }

    mutating func readUInt16() -> UInt16? {
        guard let bytes = readBytes(count: 2) else { return nil }
        return UInt16(bytes[0]) | (UInt16(bytes[1]) << 8)
    }

    mutating func readUInt32() -> UInt32? {
        guard let bytes = readBytes(count: 4) else { return nil }
        return UInt32(bytes[0])
            | (UInt32(bytes[1]) << 8)
            | (UInt32(bytes[2]) << 16)
            | (UInt32(bytes[3]) << 24)
    }

    mutating func readUInt64() -> UInt64? {
        guard let bytes = readBytes(count: 8) else { return nil }
        return UInt64(bytes[0])
            | (UInt64(bytes[1]) << 8)
            | (UInt64(bytes[2]) << 16)
            | (UInt64(bytes[3]) << 24)
            | (UInt64(bytes[4]) << 32)
            | (UInt64(bytes[5]) << 40)
            | (UInt64(bytes[6]) << 48)
            | (UInt64(bytes[7]) << 56)
    }

    mutating func readBytes(count: Int) -> [UInt8]? {
        guard count >= 0, count <= bytes.count - offset else { return nil }
        let end = offset + count
        let result = Array(bytes[offset..<end])
        offset = end
        return result
    }
}
