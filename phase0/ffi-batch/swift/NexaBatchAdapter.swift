import Foundation
import NexaRuntimeFFI

struct NexaTextUpdate {
    let nodeID: UInt64
    let bindingID: UInt32
    let text: String
}

func nexaApplyTextBatch(
    runtime: OpaquePointer,
    generation: UInt64,
    updates input: [NexaTextUpdate]
) -> NexaFfiStatus {
    guard input.count <= 4096 else { return NEXA_FFI_INVALID_COUNT }
    let payloads = input.map { Data($0.text.utf8) }
    let byteCount = payloads.reduce(0) { $0 + $1.count }
    guard byteCount <= 1024 * 1024 else { return NEXA_FFI_INVALID_COUNT }
    let storage = Data(payloads.flatMap { $0 })
    var updates = input.map { item -> NexaBindingUpdate in
        var update = NexaBindingUpdate()
        update.node_id = item.nodeID
        update.binding_id = item.bindingID
        update.value_tag = UInt8(NEXA_VALUE_UTF8.rawValue)
        update.reserved = (0, 0, 0)
        return update
    }
    return storage.withUnsafeBytes { bytes in
        var offset = 0
        for index in updates.indices {
            let count = payloads[index].count
            updates[index].value.slice.data = count == 0 ? nil :
                bytes.baseAddress?.advanced(by: offset).assumingMemoryBound(to: UInt8.self)
            updates[index].value.slice.length = UInt32(count)
            offset += count
        }
        return updates.withUnsafeBufferPointer { records in
            nexa_runtime_apply_binding_updates_v1(runtime, records.baseAddress, UInt32(records.count), generation)
        }
    }
}
