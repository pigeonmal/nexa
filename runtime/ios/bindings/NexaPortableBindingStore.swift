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
    /// NXVS v2 outer tag 8 (ABI 5/6 aggregate state). Decoded snapshots
    /// carry composites as typed values; the FFI binding-update path cannot
    /// send them (`apply` rejects them). ABI 6 extraction bindings consume
    /// them through `nexaPortableApplyExtraction`; direct scalar bindings
    /// over a composite still fail closed at mount — never silently dropped.
    case composite(NexaPortableCompositeValue)
}

/// Recursive record/enum/list value decoded from the NXVS v2 composite
/// TLV payload (inner tags 1,2,3,5,6,7,8,9,10; depth <= 64).
indirect enum NexaPortableCompositeValue: Equatable {
    case bool(Bool)
    case i32(Int32)
    case i64(Int64)
    case f64(Double)
    case utf8(String)
    case bytes(Data)
    case record(typeID: UInt32, fields: [NexaPortableCompositeValue])
    case enumValue(typeID: UInt32, variant: UInt32, payload: NexaPortableCompositeValue?)
    case list([NexaPortableCompositeValue])
    case optional(NexaPortableCompositeValue?)
    case object(typeID: UInt32, id: UInt64, fields: [NexaPortableCompositeValue])
    case closure(function: UInt32, captures: [NexaPortableCompositeValue])
}

struct NexaPortableBindingUpdate {
    let key: NexaPortableBindingKey
    let value: NexaPortableBindingValue
    var extraction: NexaPortableExtractionSource? = nil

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
        case .composite: 8 // NXVS v2 outer composite tag; not sendable via FFI.
        }
    }
}

/// Observable box for exactly one `StateIdentity`. SwiftUI views observe the
/// box for the identity they render, so a snapshot replace that leaves this
/// entry unchanged neither replaces the box nor publishes `objectWillChange`.
@MainActor
final class NexaPortableStateBox: ObservableObject {
    let identity: NexaPortableStateIdentity
    @Published fileprivate(set) var entry: NexaPortableStateValue

    var value: NexaPortableBindingValue { entry.value }

    init(_ entry: NexaPortableStateValue) {
        identity = entry.identity
        self.entry = entry
    }
}

@MainActor
final class NexaPortableBindingStore: ObservableObject {
    private let owner: NexaPortableRuntime
    private var runtime: OpaquePointer { owner.bindingHandle }
    @Published private(set) var generation: UInt64
    private(set) var values: [NexaPortableBindingKey: NexaPortableBindingValue] = [:]
    /// Bumped only when the set of state identities changes (add/remove).
    /// Value changes publish through the per-identity box instead.
    @Published private(set) var stateStructureVersion: UInt64 = 0
    private struct Lookup: Hashable {
        let state: UInt32
        let owner: UInt32
        let fingerprint: Data
        let item: NexaPortableCollectionItemKey?
    }
    private var lookup: [Lookup: NexaPortableStateBox] = [:]
    private var extractions: [NexaPortableBindingKey: NexaPortableExtractionSource] = [:]
    private var stateBoxes: [NexaPortableStateIdentity: NexaPortableStateBox] = [:]
    private var schema: [NexaPortableBindingKey: NexaPortableBindingType] = [:]

    /// Complete decoded VM state by full five-level `StateIdentity`
    /// (app, declaration owner, mounted instance, collection item key,
    /// state declaration), including per-instance and composite entries
    /// that node bindings cannot yet consume. Derived from the per-identity
    /// boxes; reading this does not subscribe to value changes.
    var stateValues: [NexaPortableStateIdentity: NexaPortableStateValue] {
        var result: [NexaPortableStateIdentity: NexaPortableStateValue] = [:]
        result.reserveCapacity(stateBoxes.count)
        for (identity, box) in stateBoxes { result[identity] = box.entry }
        return result
    }

    /// Complete state in canonical identity order (the NXVS record order),
    /// for snapshot comparisons and consumers that need a stable sequence.
    var sortedStateValues: [NexaPortableStateValue] {
        stateBoxes.values.map(\.entry).sorted { $0.identity.isOrdered(before: $1.identity) }
    }

    /// Whether this store is the projection of `runtime`'s current handle.
    /// Used to reuse one observable store across value-only refreshes.
    func isOwned(by runtime: NexaPortableRuntime) -> Bool {
        owner === runtime
    }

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
        // Composite values have no FFI binding-update encoding yet; fail
        // closed instead of dropping or mangling them. They remain
        // observable through `stateValues` after a snapshot decode.
        guard !updates.contains(where: {
            if case .composite = $0.value { return true }
            return false
        }) else { return NEXA_FFI_INVALID_VALUE }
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

        seed(updates)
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
    /// observable update. The Rust VM remains the source of truth. An
    /// unchanged projection does not notify observers.
    func seed(_ updates: [NexaPortableBindingUpdate]) {
        guard updates.contains(where: { values[$0.key] != $0.value }) else { return }
        objectWillChange.send()
        for update in updates { values[update.key] = update.value }
    }

    func value(forIdentity identity: NexaPortableStateIdentity) -> NexaPortableStateValue? {
        stateBoxes[identity]?.entry
    }

    /// Observable box for one exact identity, or nil when the current
    /// snapshot does not contain it.
    func stateBox(forIdentity identity: NexaPortableStateIdentity) -> NexaPortableStateBox? {
        stateBoxes[identity]
    }

    /// Resolves the observable box for one extraction source with the same
    /// canonical/row-keyed matching rules as `stateEntry`.
    func stateBox(for source: NexaPortableExtractionSource, rowIndex: Int?) -> NexaPortableStateBox? {
        indexedBox(source.stateID, source.owner, source.fingerprint, source.rowIndexed ? rowIndex : nil)
    }

    private func indexedBox(_ state: UInt32, _ owner: UInt32, _ fingerprint: Data, _ row: Int?) -> NexaPortableStateBox? {
        if let row, let box = lookup[Lookup(state: state, owner: owner, fingerprint: fingerprint, item: .i64(Int64(row)))] {
            return box
        }
        return lookup[Lookup(state: state, owner: owner, fingerprint: fingerprint, item: nil)]
    }

    /// Publishes one complete decoded state snapshot keyed by full
    /// identity. Only changed entries notify their box observers: unchanged
    /// identities keep the exact same box object, and the store's own
    /// published structure version changes only when identities are added
    /// or removed. Duplicate identities cannot occur in a validated NXVS
    /// snapshot; the first entry wins defensively rather than trapping.
    func replaceStateSnapshot(_ entries: [NexaPortableStateValue]) {
        var next: [NexaPortableStateIdentity: NexaPortableStateBox] = [:]
        next.reserveCapacity(entries.count)
        lookup.removeAll(keepingCapacity: true)
        lookup.reserveCapacity(entries.count)
        var structureChanged = false
        for entry in entries where next[entry.identity] == nil {
            let identity = entry.identity
            let box: NexaPortableStateBox
            if let existing = stateBoxes[identity] {
                if existing.entry != entry { existing.entry = entry }
                box = existing
            } else {
                box = NexaPortableStateBox(entry)
                structureChanged = true
            }
            next[identity] = box
            if identity.isCanonical || identity.collectionItemKey != nil {
                let key = Lookup(state: entry.stateID, owner: entry.declarationOwner,
                                 fingerprint: entry.typeFingerprint, item: identity.collectionItemKey)
                if lookup[key] == nil { lookup[key] = box }
            }
        }
        if stateBoxes.count != next.count { structureChanged = true }
        stateBoxes = next
        if structureChanged { stateStructureVersion &+= 1 }
    }

    /// Carries observable boxes from the previous generation's projection
    /// into this store when the complete entry (identity, type fingerprint,
    /// value) is unchanged. A live delta then leaves unchanged SwiftUI
    /// subtrees observing the exact same box object, so their native focus
    /// and scroll state is not invalidated by the store swap. Boxes are never
    /// mutated here, so the retained last-known-good projection stays intact.
    func adoptUnchangedStateBoxes(
        from previous: NexaPortableBindingStore,
        entries: [NexaPortableStateValue]
    ) {
        var incoming: [NexaPortableStateIdentity: NexaPortableStateValue] = [:]
        incoming.reserveCapacity(entries.count)
        for entry in entries where incoming[entry.identity] == nil {
            incoming[entry.identity] = entry
        }
        for (identity, entry) in incoming {
            guard let box = previous.stateBoxes[identity], box.entry == entry else { continue }
            stateBoxes[identity] = box
        }
    }

    /// Resolves the base entry for one extraction source: the row-keyed
    /// instance (`collectionItemKey = .i64(rowIndex)`, any mounted instance)
    /// when row-indexed, else the canonical entry; row-indexed lookups fall
    /// back to canonical when no item-keyed entry exists for the row.
    func stateEntry(
        stateID: UInt32,
        owner: UInt32,
        fingerprint: Data,
        rowIndex: Int?
    ) -> NexaPortableStateValue? {
        indexedBox(stateID, owner, fingerprint, rowIndex)?.entry
    }

    /// Same-generation NXVS refresh. Verify identity stability before publishing anything.
    func updateState(_ entries: [NexaPortableStateValue], keys: [UInt32: [NexaPortableBindingKey]]) -> Bool {
        guard entries.count == stateBoxes.count else { return false }
        var changed: [(NexaPortableStateBox, NexaPortableStateValue)] = []
        var updates: [NexaPortableBindingUpdate] = []
        for entry in entries {
            guard let box = stateBoxes[entry.identity], box.entry.typeFingerprint == entry.typeFingerprint else { return false }
            if box.entry.value == entry.value { continue }
            changed.append((box, entry))
            guard let observed = keys[entry.stateID] else { continue }
            for key in observed {
                var value = entry.value
                if let source = extractions[key] {
                    guard indexedBox(source.stateID, source.owner, source.fingerprint, source.rowIndexed ? 0 : nil) === box else { continue }
                    if source.mode == 4 || source.mode == 5 { continue }
                    guard let extracted = NexaPortableProgramDecoder.nexaPortableApplyExtractionWithRow(
                        value, path: source.path, rowIndex: 0, sectionIndex: 0
                    ) ?? source.fallbackValue else { return false }
                    value = extracted
                } else if !entry.identity.isCanonical { continue }
                if values[key] != value { updates.append(.init(key: key, value: value)) }
            }
        }
        for (box, entry) in changed { box.entry = entry }
        seed(updates)
        return true
    }

    /// Extracts the scalar for one template extraction source from the
    /// current identity-keyed snapshot, or the source's fallback constant
    /// when the path cannot be taken on the current value.
    func extractedValue(
        for source: NexaPortableExtractionSource,
        rowIndex: Int?
    ) -> NexaPortableBindingValue? {
        let entry = stateEntry(
            stateID: source.stateID,
            owner: source.owner,
            fingerprint: source.fingerprint,
            rowIndex: source.rowIndexed ? rowIndex : nil
        )
        if let entry,
           let extracted = nexaPortableApplyExtraction(entry.value, path: source.path) {
            return extracted
        }
        return source.fallbackValue
    }

    /// Replaces the observable projection with one complete, consistent VM
    /// snapshot. Assigning once publishes the batch atomically to SwiftUI;
    /// an unchanged projection does not publish at all.
    func replaceSnapshot(_ updates: [NexaPortableBindingUpdate]) {
        var candidate: [NexaPortableBindingKey: NexaPortableBindingValue] = [:]
        candidate.reserveCapacity(updates.count)
        extractions.removeAll(keepingCapacity: true)
        for update in updates {
            if let source = update.extraction { extractions[update.key] = source }
            candidate[update.key] = update.value
        }
        if candidate != values {
            objectWillChange.send()
            values = candidate
        }
    }
}

/// Applies an ABI 6 extraction path to one decoded state value. Returns the
/// extracted scalar binding value, or `nil` when any step cannot be taken
/// (shape mismatch, variant mismatch, index out of bounds, non-scalar
/// result). Pure and allocation-bounded by the already-validated snapshot.
func nexaPortableApplyExtraction(
    _ value: NexaPortableBindingValue,
    path: [NexaPortableExtractionStep]
) -> NexaPortableBindingValue? {
    var current: NexaPortableCompositeValue?
    switch value {
    case let .composite(composite): current = composite
    case .bool, .i32, .i64, .f32, .f64, .utf8, .bytes, .null:
        guard path.isEmpty else { return nil }
        return value
    }
    for (position, step) in path.enumerated() {
        guard let composite = current else { return nil }
        switch (step, composite) {
        case let (.field(index), .record(_, fields)):
            guard let field = fields[safe: Int(index)] else { return nil }
            current = field
        case let (.index(index), .list(items)):
            guard let item = items[safe: Int(index)] else { return nil }
            current = item
        case (.listLength, .list(let items)):
            guard position == path.count - 1,
                  let count = Int32(exactly: items.count) else { return nil }
            return .i32(count)
        case let (.enumPayload(variant), .enumValue(_, actual, payload)):
            guard actual == variant, let payload else { return nil }
            current = payload
        default:
            return nil
        }
    }
    guard let current else { return nil }
    switch current {
    case let .bool(value): return .bool(value)
    case let .i32(value): return .i32(value)
    case let .i64(value): return .i64(value)
    case let .f64(value): return value.isFinite ? .f64(value) : nil
    case let .utf8(value): return .utf8(value)
    case let .bytes(value): return .bytes(value)
    case .record, .enumValue, .list, .optional, .object, .closure: return nil
    }
}

private extension Array {
    subscript(safe index: Int) -> Element? {
        indices.contains(index) ? self[index] : nil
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
    case .composite:
        // Unreachable: `apply` rejects composite updates before recording.
        record.value = NexaValuePayload()
    }
    return record
}
/// Collection-item component of a portable state identity (NXVS v2
/// item-key tags 1/2/3). Variant order matches Rust `CollectionItemKey`
/// derived `Ord`: I64 < U64 < String.
enum NexaPortableCollectionItemKey: Equatable, Hashable {
    case i64(Int64)
    case u64(UInt64)
    case string(String)

    var orderingRank: UInt8 {
        switch self {
        case .i64: 0
        case .u64: 1
        case .string: 2
        }
    }
}

/// Complete portable state identity: app, declaration owner, mounted
/// instance, optional collection item key, state declaration. Ordering
/// mirrors Rust `StateIdentity` derived `Ord` (field declaration order).
struct NexaPortableStateIdentity: Equatable, Hashable {
    let app: String
    let declarationOwner: UInt32
    let mountedInstance: UInt64
    let collectionItemKey: NexaPortableCollectionItemKey?
    let stateID: UInt32

    var isCanonical: Bool { mountedInstance == 0 && collectionItemKey == nil }

    /// Strict Rust-`Ord` comparison: app (UTF-8 lexicographic), owner,
    /// mounted instance, item key (none < some, then variant, then value),
    /// state declaration.
    func isOrdered(before other: NexaPortableStateIdentity) -> Bool {
        let appOrder = nexaPortableCompareUTF8(app, other.app)
        if appOrder != 0 { return appOrder < 0 }
        if declarationOwner != other.declarationOwner {
            return declarationOwner < other.declarationOwner
        }
        if mountedInstance != other.mountedInstance {
            return mountedInstance < other.mountedInstance
        }
        switch (collectionItemKey, other.collectionItemKey) {
        case (nil, nil): break
        case (nil, .some): return true
        case (.some, nil): return false
        case let (.some(left), .some(right)):
            if left.orderingRank != right.orderingRank {
                return left.orderingRank < right.orderingRank
            }
            switch (left, right) {
            case let (.i64(a), .i64(b)) where a != b: return a < b
            case let (.u64(a), .u64(b)) where a != b: return a < b
            case let (.string(a), .string(b)) where a != b:
                return nexaPortableCompareUTF8(a, b) < 0
            default: break
            }
        }
        return stateID < other.stateID
    }
}

private func nexaPortableCompareUTF8(_ lhs: String, _ rhs: String) -> Int {
    let a = Array(lhs.utf8)
    let b = Array(rhs.utf8)
    let shared = min(a.count, b.count)
    var index = 0
    while index < shared {
        if a[index] != b[index] { return a[index] < b[index] ? -1 : 1 }
        index += 1
    }
    if a.count == b.count { return 0 }
    return a.count < b.count ? -1 : 1
}

struct NexaPortableStateValue: Equatable {
    let identity: NexaPortableStateIdentity
    let typeFingerprint: Data
    let value: NexaPortableBindingValue

    var stateID: UInt32 { identity.stateID }
    var declarationOwner: UInt32 { identity.declarationOwner }

    init(identity: NexaPortableStateIdentity, typeFingerprint: Data, value: NexaPortableBindingValue) {
        self.identity = identity
        self.typeFingerprint = typeFingerprint
        self.value = value
    }

    /// Legacy canonical identity (mounted instance 0, no item key, app
    /// supplied by host context); retained for in-memory fixtures.
    init(stateID: UInt32, declarationOwner: UInt32, typeFingerprint: Data, value: NexaPortableBindingValue) {
        identity = NexaPortableStateIdentity(
            app: "",
            declarationOwner: declarationOwner,
            mountedInstance: 0,
            collectionItemKey: nil,
            stateID: stateID
        )
        self.typeFingerprint = typeFingerprint
        self.value = value
    }
}

struct NexaPortableStateSnapshot: Equatable {
    let generation: UInt64
    let stateRevision: UInt64
    let values: [NexaPortableStateValue]

    /// Decodes NXVS major 1 (legacy, upgraded to the canonical identity
    /// with `appIdentity` from host context) and major 2 (full identity
    /// per record). Mirrors the Rust codec in `nexa-vm/src/snapshot.rs`:
    /// fail closed (`nil`) on any malformed, out-of-order, duplicate,
    /// truncated, or trailing-byte input; no force-unwraps on wire data.
    static func decode(
        _ data: Data,
        appIdentity: String = ""
    ) -> NexaPortableStateSnapshot? {
        guard data.count <= 16 * 1024 * 1024, let declaredTotal = UInt32(exactly: data.count) else {
            return nil
        }
        var reader = NexaSnapshotReader(data: data)
        guard reader.readUInt32() == 0x5356584e,
              let major = reader.readUInt16(),
              major == 1 || major == 2,
              reader.readUInt16() == 0,
              reader.readUInt32() == 40,
              reader.readUInt32() == 0,
              let generation = reader.readUInt64(),
              let stateRevision = reader.readUInt64(),
              let entryCount = reader.readUInt32(),
              entryCount <= 65_536,
              reader.readUInt32() == declaredTotal else {
            return nil
        }

        var values: [NexaPortableStateValue] = []
        values.reserveCapacity(Int(entryCount))
        var previousID: UInt32?
        var previousIdentity: NexaPortableStateIdentity?

        for _ in 0..<entryCount {
            let identity: NexaPortableStateIdentity
            let fingerprintBytes: Data
            let value: NexaPortableBindingValue
            if major == 1 {
                guard let stateID = reader.readUInt32(),
                      let declarationOwner = reader.readUInt32(),
                      let fp = reader.readBytes(count: 32),
                      let tag = reader.readUInt8(),
                      reader.readUInt16() == 0, reader.readUInt8() == 0,
                      let payloadLength = reader.readUInt32(),
                      payloadLength <= 1_048_576,
                      let payload = reader.readBytes(count: Int(payloadLength)),
                      previousID.map({ $0 < stateID }) ?? true,
                      let decoded = decodeSnapshotPayload(tag: tag, payload: payload, allowComposite: false, objects: reader.objects) else {
                    return nil
                }
                previousID = stateID
                identity = NexaPortableStateIdentity(
                    app: appIdentity,
                    declarationOwner: declarationOwner,
                    mountedInstance: 0,
                    collectionItemKey: nil,
                    stateID: stateID
                )
                fingerprintBytes = fp
                value = decoded
            } else {
                guard let stateID = reader.readUInt32(),
                      let declarationOwner = reader.readUInt32(),
                      let mountedInstance = reader.readUInt64(),
                      let itemKeyTag = reader.readUInt8() else {
                    return nil
                }
                let collectionItemKey: NexaPortableCollectionItemKey?
                switch itemKeyTag {
                case 0: collectionItemKey = nil
                case 1:
                    guard let raw = reader.readInt64() else { return nil }
                    collectionItemKey = .i64(raw)
                case 2:
                    guard let raw = reader.readUInt64() else { return nil }
                    collectionItemKey = .u64(raw)
                case 3:
                    guard let text = reader.readString(maximum: 1_024) else { return nil }
                    collectionItemKey = .string(text)
                default:
                    return nil
                }
                guard let app = reader.readString(maximum: 255),
                      !app.isEmpty,
                      let fp = reader.readBytes(count: 32),
                      let tag = reader.readUInt8(),
                      reader.readUInt16() == 0, reader.readUInt8() == 0,
                      let payloadLength = reader.readUInt32(),
                      payloadLength <= 1_048_576,
                      let payload = reader.readBytes(count: Int(payloadLength)),
                      let decoded = decodeSnapshotPayload(tag: tag, payload: payload, allowComposite: true, objects: reader.objects) else {
                    return nil
                }
                // Rust `identity.validate()`: non-empty app (<=255 checked
                // by the reader) and item-key string <=1024 (checked).
                identity = NexaPortableStateIdentity(
                    app: app,
                    declarationOwner: declarationOwner,
                    mountedInstance: mountedInstance,
                    collectionItemKey: collectionItemKey,
                    stateID: stateID
                )
                if let previousIdentity {
                    // DuplicateIdentity and RecordsOutOfOrder both fail closed.
                    if previousIdentity == identity
                        || identity.isOrdered(before: previousIdentity) {
                        return nil
                    }
                }
                previousIdentity = identity
                fingerprintBytes = fp
                value = decoded
            }
            values.append(
                NexaPortableStateValue(
                    identity: identity,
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

private let nexaPortableCompositeOuterTag: UInt8 = 8
private let nexaPortableMaxCompositeDepth = 64
private let nexaPortableMaxCollectionItems = 65_536

/// Outer scalar tags mirror Rust `decode_value`: NULL(0) and F32(4) have
/// no VM representation and are rejected, as are unknown tags. Composite
/// outer tag 8 is accepted only when `allowComposite` (NXVS v2 records).
final class NexaSnapshotObjects {
    var values: [UInt64: NexaPortableCompositeValue] = [:]
}

func decodeStateValue(
    tag: UInt8,
    payload: [UInt8],
    allowComposite: Bool, objects: NexaSnapshotObjects = NexaSnapshotObjects()
) -> NexaPortableBindingValue? {
    decodeSnapshotPayload(tag: tag, payload: Data(payload), allowComposite: allowComposite, objects: objects)
}

private func decodeSnapshotPayload(
    tag: UInt8, payload: Data, allowComposite: Bool, objects: NexaSnapshotObjects
) -> NexaPortableBindingValue? {
    var reader = NexaSnapshotReader(data: payload, objects: objects)
    switch tag {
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
    case nexaPortableCompositeOuterTag where allowComposite:
        guard let rootTag = reader.readUInt8(),
              (8...13).contains(rootTag),
              let root = decodeCompositeInner(tag: rootTag, reader: &reader, depth: 0),
              reader.isAtEnd else {
            return nil
        }
        return .composite(root)
    default:
        return nil
    }
}

/// Recursive composite TLV decode mirroring Rust `decode_inner`: inner
/// tags 1 BOOL, 2 I32, 3 I64, 5 F64, 6 UTF8, 7 BYTES, 8 RECORD, 9 ENUM,
/// 10 LIST. Depth <= 64 (root = 0), collections <= 65,536, and every
/// count/length is checked against remaining bytes before allocation.
private func decodeCompositeInner(
    tag: UInt8,
    reader: inout NexaSnapshotReader,
    depth: Int
) -> NexaPortableCompositeValue? {
    guard depth <= nexaPortableMaxCompositeDepth else { return nil }
    switch tag {
    case 1:
        guard let raw = reader.readUInt8(), raw <= 1 else { return nil }
        return .bool(raw == 1)
    case 2:
        guard let bits = reader.readUInt32() else { return nil }
        return .i32(Int32(bitPattern: bits))
    case 3:
        guard let bits = reader.readInt64() else { return nil }
        return .i64(bits)
    case 5:
        guard let bits = reader.readUInt64() else { return nil }
        return .f64(Double(bitPattern: bits))
    case 6:
        guard let length = reader.readUInt32(),
              length <= 1_048_576,
              let bytes = reader.readBytes(count: Int(length)),
              let text = String(bytes: bytes, encoding: .utf8) else {
            return nil
        }
        return .utf8(text)
    case 7:
        guard let length = reader.readUInt32(),
              length <= 1_048_576,
              let bytes = reader.readBytes(count: Int(length)) else {
            return nil
        }
        return .bytes(Data(bytes))
    case 11:
        guard let present = reader.readUInt8(), present <= 1 else { return nil }
        if present == 0 { return .optional(nil) }
        guard let nested = reader.readUInt8(),
              let payload = decodeCompositeInner(tag: nested, reader: &reader, depth: depth + 1) else { return nil }
        return .optional(payload)
    case 8, 12, 13:
        guard let typeID = reader.readUInt32() else { return nil }
        let id = tag == 12 ? reader.readUInt64() : nil
        guard tag != 12 || (id ?? 0) != 0,
              let count = reader.readUInt32(), tag != 13 || count <= 256,
              count <= nexaPortableMaxCollectionItems,
              Int(count) <= reader.remaining else {
            return nil
        }
        var fields: [NexaPortableCompositeValue] = []
        fields.reserveCapacity(Int(count))
        for _ in 0..<count {
            guard let fieldTag = reader.readUInt8(),
                  let field = decodeCompositeInner(tag: fieldTag, reader: &reader, depth: depth + 1) else {
                return nil
            }
            fields.append(field)
        }
        if tag == 13 { return .closure(function: typeID, captures: fields) }
        if let id {
            if let existing = reader.objects.values[id] { return existing }
            let value = NexaPortableCompositeValue.object(typeID: typeID, id: id, fields: fields)
            reader.objects.values[id] = value
            return value
        }
        return .record(typeID: typeID, fields: fields)
    case 9:
        guard let typeID = reader.readUInt32(),
              let variant = reader.readUInt32(),
              let hasPayload = reader.readUInt8() else {
            return nil
        }
        switch hasPayload {
        case 0:
            return .enumValue(typeID: typeID, variant: variant, payload: nil)
        case 1:
            guard let payloadTag = reader.readUInt8(),
                  let payload = decodeCompositeInner(tag: payloadTag, reader: &reader, depth: depth + 1) else {
                return nil
            }
            return .enumValue(typeID: typeID, variant: variant, payload: payload)
        default:
            return nil
        }
    case 10:
        guard let count = reader.readUInt32(),
              count <= nexaPortableMaxCollectionItems,
              Int(count) <= reader.remaining else {
            return nil
        }
        var items: [NexaPortableCompositeValue] = []
        items.reserveCapacity(Int(count))
        for _ in 0..<count {
            guard let itemTag = reader.readUInt8(),
                  let item = decodeCompositeInner(tag: itemTag, reader: &reader, depth: depth + 1) else {
                return nil
            }
            items.append(item)
        }
        return .list(items)
    default:
        return nil
    }
}

private struct NexaSnapshotReader {
    private let bytes: Data
    private(set) var offset = 0

    let objects: NexaSnapshotObjects

    init(data: Data, objects: NexaSnapshotObjects = NexaSnapshotObjects()) {
        self.objects = objects
        self.bytes = data
    }

    var isAtEnd: Bool { offset == bytes.count }

    var remaining: Int {
        offset >= 0 && offset <= bytes.count ? bytes.count - offset : 0
    }

    private mutating func integer<T: FixedWidthInteger>(_ type: T.Type) -> T? {
        guard remaining >= MemoryLayout<T>.size else { return nil }
        defer { offset += MemoryLayout<T>.size }
        return bytes.withUnsafeBytes { T(littleEndian: $0.loadUnaligned(fromByteOffset: offset, as: type)) }
    }

    mutating func readUInt8() -> UInt8? { integer(UInt8.self) }
    mutating func readUInt16() -> UInt16? { integer(UInt16.self) }
    mutating func readUInt32() -> UInt32? { integer(UInt32.self) }
    mutating func readUInt64() -> UInt64? { integer(UInt64.self) }

    mutating func readInt64() -> Int64? {
        guard let bits = readUInt64() else { return nil }
        return Int64(bitPattern: bits)
    }

    /// `u32` length-prefixed UTF-8, length checked against `maximum`
    /// before any allocation, mirroring Rust `Reader::utf8`.
    mutating func readString(maximum: UInt32) -> String? {
        guard let length = readUInt32(), length <= maximum,
              let bytes = readBytes(count: Int(length)),
              let text = String(bytes: bytes, encoding: .utf8) else {
            return nil
        }
        return text
    }

    mutating func readBytes(count: Int) -> Data? {
        guard count >= 0, offset >= 0, offset <= bytes.count,
              count <= bytes.count - offset else { return nil }
        let end = offset + count
        let result = bytes[(bytes.startIndex + offset)..<(bytes.startIndex + end)]
        offset = end
        return result
    }
}
