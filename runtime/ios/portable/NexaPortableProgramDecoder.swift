import CryptoKit
import Foundation

private let nexaPortableProgramLimit = 64 * 1024 * 1024
private let nexaPortablePoolLimit = 1_000_000
private let nexaPortableRenderLimit = 65_536
private let nexaPortableRenderDepthLimit = 256

enum NexaPortableProgramDecodeError: Error, Equatable {
    case invalidHeader
    case unsupportedVersion
    case invalidSection
    case missingSection(UInt16)
    case invalidManifest
    case digestMismatch(UInt16)
    case invalidPayload
    case unsupportedProgramShape(String)
    case unsupportedNodeKind(UInt16)
    case invalidRenderGraph
    case invalidBinding(UInt32)
    case invalidState(UInt32)
}

struct NexaPortableDecodedProgram {
    let app: NexaPortableAppProgram
    /// Tokens for the consistent program and VM-state snapshot used to decode.
    let generation: UInt64
    let stateRevision: UInt64
    /// State identity to the mounted node/binding keys that observe it.
    let stateBindings: [UInt32: [NexaPortableBindingKey]]
    /// Full five-level identity to observing keys (canonical entries today).
    let stateIdentityBindings: [NexaPortableStateIdentity: [NexaPortableBindingKey]]
    /// Complete decoded state values, including per-instance and composite
    /// entries consumed by extraction bindings; never silently dropped.
    let stateValues: [NexaPortableStateValue]
    /// Initial VM values projected onto mounted node/binding identities.
    let initialBindings: [NexaPortableBindingUpdate]
    /// Section-7 descriptors keyed `resource-<id>` (images and content
    /// catalogs alike); empty when the program packages no resources.
    let resourceDescriptors: [String: NexaPortableResourceDescriptor]
}

enum NexaPortableProgramDecoder {
    static func decode(
        _ snapshot: NexaPortableRuntimeSnapshot
    ) throws -> NexaPortableDecodedProgram {
        let sections = try decodeContainer(snapshot.program)
        let manifest = try decodeManifest(sections[1], allSections: sections)
        guard manifest.minimumRuntimeABI <= 15, manifest.semanticContractVersion == 1 else {
            throw NexaPortableProgramDecodeError.unsupportedVersion
        }
        let constants = try decodeConstants(
            sections[2],
            minimumRuntimeABI: manifest.minimumRuntimeABI
        )
        let resourceKeys = try decodeResourceKeys(sections[7])
        let schema = try decodeStateSchema(sections[3], constants: constants)
        let templates = try decodeTemplates(
            sections[4],
            minimumRuntimeABI: manifest.minimumRuntimeABI
        )
        guard !templates.isEmpty else {
            throw NexaPortableProgramDecodeError.unsupportedProgramShape("program must contain a root screen template")
        }
        let templateIDs = Set(templates.map(\.id))
        guard templateIDs.count == templates.count else {
            throw NexaPortableProgramDecodeError.invalidRenderGraph
        }
        guard templates.count == 1 || manifest.minimumRuntimeABI >= 2 else {
            throw NexaPortableProgramDecodeError.unsupportedVersion
        }
        guard snapshot.generation == snapshot.state.generation,
              snapshot.stateRevision == snapshot.state.stateRevision else {
            throw NexaPortableProgramDecodeError.invalidPayload
        }

        // NXVS v2 may carry several instances of one declaration; only the
        // canonical instance (mounted 0, no item key, this app) feeds direct
        // node bindings. Others stay in `stateValues` (below) — selecting
        // canonically also avoids trapping on duplicate state IDs.
        var rowZero: [UInt32: NexaPortableStateValue] = [:]
        for entry in snapshot.state.values where entry.identity.collectionItemKey == .i64(0) && rowZero[entry.stateID] == nil {
            rowZero[entry.stateID] = entry
        }
        var stateValues: [UInt32: NexaPortableStateValue] = [:]
        for entry in snapshot.state.values
        where entry.identity.isCanonical
            && (entry.identity.app.isEmpty || entry.identity.app == manifest.appIdentity) {
            if stateValues[entry.stateID] == nil {
                stateValues[entry.stateID] = entry
            }
        }
        let slotsByState = Dictionary(uniqueKeysWithValues: schema.slots.map { ($0.id, $0) })
        let bindingsByID = Dictionary(uniqueKeysWithValues: schema.bindings.map { ($0.id, $0) })
        // Extraction bindings resolve against the full identity-keyed
        // snapshot in `buildTree`; the direct-binding pass must skip them
        // (their fingerprint is the extracted scalar type, not the base
        // slot's, and row-keyed bases may have no canonical entry).
        var extractionBindingIDs = Set<UInt32>()
        for template in templates {
            for node in template.nodes {
                for argument in node.arguments {
                    if case let .extraction(bindingID, _, _, _) = argument {
                        extractionBindingIDs.insert(bindingID)
                    }
                }
            }
        }
        let directBindings = try resolveBindings(
            schema: schema,
            slotsByState: slotsByState,
            stateValues: stateValues,
            constants: constants,
            extractionBindings: extractionBindingIDs
        )
        var screens: [NexaPortableScreen] = []
        screens.reserveCapacity(templates.count)
        var allNodeIDs = Set<UInt64>()
        var stateBindings: [UInt32: [NexaPortableBindingKey]] = [:]
        var initialBindings: [NexaPortableBindingUpdate] = []
        for template in templates {
            guard template.nodes.allSatisfy({ allNodeIDs.insert($0.id).inserted }) else {
                throw NexaPortableProgramDecodeError.invalidRenderGraph
            }
            let nodeMap = Dictionary(uniqueKeysWithValues: template.nodes.map { ($0.id, $0) })
            let built = try buildTree(
                template: template,
                nodeMap: nodeMap,
                bindingsByID: bindingsByID,
                slotsByState: slotsByState,
                directBindings: directBindings,
                constants: constants,
                resourceKeys: resourceKeys,
                templateIDs: templateIDs,
                minimumRuntimeABI: manifest.minimumRuntimeABI,
                canonical: stateValues, rowZero: rowZero
            )
            let content: NexaPortableNode
            if built.roots.count == 1, let root = built.roots.first {
                content = root
            } else {
                let syntheticID = syntheticNodeID(template.id)
                guard allNodeIDs.insert(syntheticID).inserted else {
                    throw NexaPortableProgramDecodeError.invalidRenderGraph
                }
                content = .column(id: syntheticID, spacing: 0, children: built.roots)
            }
            screens.append(NexaPortableScreen(
                id: UInt64(template.id),
                title: manifest.appIdentity,
                content: content,
                onAppear: template.roots.lazy.compactMap { root -> UInt32? in
                    guard let node = nodeMap[root], node.kind == 255, node.childSlots.isEmpty,
                          case let .i64(tag)? = node.arguments.first, tag == 20 || tag == 21 else { return nil }
                    return node.functions.first
                }.first,
                onDisappear: nil,
                presentation: built.presentation
            ))
            for (stateID, keys) in built.stateBindings {
                stateBindings[stateID, default: []].append(contentsOf: keys)
            }
            initialBindings.append(contentsOf: built.initialBindings)
        }
        let app = NexaPortableAppProgram(
            initialScreen: UInt64(templates[0].id),
            screens: screens
        )
        return NexaPortableDecodedProgram(
            app: app,
            generation: snapshot.generation,
            stateRevision: snapshot.stateRevision,
            stateBindings: stateBindings.mapValues { keys in
                keys.sorted {
                    $0.nodeID == $1.nodeID
                        ? $0.bindingID < $1.bindingID
                        : $0.nodeID < $1.nodeID
                }
            },
            stateIdentityBindings: Dictionary(
                uniqueKeysWithValues: stateBindings.compactMap { stateID, keys in
                    let identity = stateValues[stateID]?.identity
                        ?? NexaPortableStateIdentity(
                            app: manifest.appIdentity,
                            declarationOwner: 0,
                            mountedInstance: 0,
                            collectionItemKey: nil,
                            stateID: stateID
                        )
                    return (identity, keys)
                }
            ),
            stateValues: snapshot.state.values,
            initialBindings: initialBindings.sorted {
                $0.key.nodeID == $1.key.nodeID
                    ? $0.key.bindingID < $1.key.bindingID
                    : $0.key.nodeID < $1.key.nodeID
            },
            resourceDescriptors: resourceKeys
        )
    }

    /// One tag-7 extraction record as parsed by the production template
    /// decoder. Exposed for native wire-parity harnesses only.
    struct ExtractionWireRecord: Equatable {
        let bindingID: UInt32
        let rowIndexed: Bool
        let path: [NexaPortableExtractionStep]
        let fallback: UInt32?
    }

    /// Test seam: parses the program's constant and template sections with the
    /// same readers used at mount and returns every tag-7 record.
    /// `minimumRuntimeABI` overrides the manifest value so the ABI gate can be
    /// exercised against the exact same bytes without rewriting them.
    static func extractionWireRecords(
        in program: Data,
        minimumRuntimeABI: UInt32? = nil
    ) throws -> [ExtractionWireRecord] {
        let sections = try decodeContainer(program)
        let manifest = try decodeManifest(sections[1], allSections: sections)
        let abi = minimumRuntimeABI ?? manifest.minimumRuntimeABI
        guard abi <= 12, manifest.semanticContractVersion == 1 else {
            throw NexaPortableProgramDecodeError.unsupportedVersion
        }
        let templates = try decodeTemplates(sections[4], minimumRuntimeABI: abi)
        return templates.flatMap { template in
            template.nodes.flatMap { node in
                node.arguments.compactMap { argument -> ExtractionWireRecord? in
                    switch argument {
                    case let .extraction(binding, rowIndexed, path, fallback):
                        return ExtractionWireRecord(
                            bindingID: binding,
                            rowIndexed: rowIndexed,
                            path: path,
                            fallback: fallback
                        )
                    case let .extractionMode(binding, _, path, fallback):
                        return ExtractionWireRecord(
                            bindingID: binding,
                            rowIndexed: false,
                            path: path,
                            fallback: fallback
                        )
                    default:
                        return nil
                    }
                }
            }
        }
    }

    private struct Manifest {
        let appIdentity: String
        let minimumRuntimeABI: UInt32
        let semanticContractVersion: UInt32
    }

    private indirect enum Constant {
        case bool(Bool)
        case i32(Int32)
        case i64(Int64)
        case f64(Double)
        case string(String)
        case bytes(Data)
        // ABI 6 aggregate constants (section-2 wire tags 7/8/9).
        case record(typeID: UInt32, fields: [Constant])
        case enumValue(typeID: UInt32, variant: UInt32, payload: Constant?)
        case list([Constant])
        case optional(Constant?)
        // ABI 7 style constant (section-2 wire tag 10).
        case style(NexaPortableStyleSpec)
    }

    private struct StateSlot {
        let id: UInt32
        let owner: UInt32
        let fingerprint: Data
        let initializer: UInt32?
        let dependencies: [UInt32]
    }

    private struct BindingDescriptor {
        let id: UInt32
        let fingerprint: Data
        let dependencies: [UInt32]
    }

    private struct StateSchema {
        let slots: [StateSlot]
        let bindings: [BindingDescriptor]
    }

    private indirect enum NodeValue {
        case constant(UInt32)
        case binding(UInt32)
        case function(UInt32)
        case type(UInt32)
        case bool(Bool)
        case i64(Int64)
        case extraction(
            binding: UInt32,
            rowIndexed: Bool,
            path: [NexaPortableExtractionStep],
            fallback: UInt32?
        )
        // ABI 8 extraction modes 2...5 (wire mode byte >= 2).
        case extractionMode(
            binding: UInt32,
            mode: UInt8,
            path: [NexaPortableExtractionStep],
            fallback: UInt32?
        )
        // ABI 8 dynamic style field (wire tag 8).
        case styleField(field: UInt8, value: NodeValue)
        // ABI 9 conditional style-field value (wire tag 9).
        case conditional(condition: NodeValue, thenValue: NodeValue, elseValue: NodeValue)
    }

    private struct RenderNode {
        let id: UInt64
        let kind: UInt16
        let arguments: [NodeValue]
        let childSlots: [[UInt64]]
        let bindings: [UInt32]
        let functions: [UInt32]

        var children: [UInt64] { childSlots.flatMap { $0 } }
    }

    private struct Template {
        let id: UInt32
        let roots: [UInt64]
        let nodes: [RenderNode]
    }

    private struct DirectBinding {
        let stateID: UInt32
        let value: NexaPortableBindingValue
    }

    private struct BuiltTree {
        let roots: [NexaPortableNode]
        let initialBindings: [NexaPortableBindingUpdate]
        let stateBindings: [UInt32: [NexaPortableBindingKey]]
        var presentation = NexaPortableScreenPresentation()
    }

    private static func decodeContainer(_ data: Data) throws -> [UInt16: Data] {
        guard data.count >= 32, data.count <= nexaPortableProgramLimit else {
            throw NexaPortableProgramDecodeError.invalidHeader
        }
        var reader = Reader(data)
        guard try reader.readBytes(count: 4) == Array("NXB\0".utf8) else {
            throw NexaPortableProgramDecodeError.invalidHeader
        }
        guard try reader.readUInt16() == 1, try reader.readUInt16() == 0 else {
            throw NexaPortableProgramDecodeError.unsupportedVersion
        }
        guard try reader.readUInt32() == 32 else { throw NexaPortableProgramDecodeError.invalidHeader }
        let sectionCount = try reader.readCount(maximum: 64)
        guard (6...64).contains(sectionCount), try reader.readUInt32() == 0 else {
            throw NexaPortableProgramDecodeError.invalidHeader
        }
        guard try reader.readUInt64() == UInt64(data.count), try reader.readUInt32() == 32 else {
            throw NexaPortableProgramDecodeError.invalidHeader
        }
        let tableSize = sectionCount.multipliedReportingOverflow(by: 24)
        guard !tableSize.overflow else { throw NexaPortableProgramDecodeError.invalidHeader }
        let tableEnd = 32.addingReportingOverflow(tableSize.partialValue)
        guard !tableEnd.overflow, tableEnd.partialValue <= data.count else {
            throw NexaPortableProgramDecodeError.invalidHeader
        }

        struct Entry {
            let kind: UInt16
            let flags: UInt16
            let offset: Int
            let length: Int
        }
        var entries: [Entry] = []
        entries.reserveCapacity(sectionCount)
        var previousKind: UInt16 = 0
        var previousEnd = try aligned(tableEnd.partialValue, to: 8)
        for _ in 0..<sectionCount {
            let kind = try reader.readUInt16()
            let flags = try reader.readUInt16()
            let offset = try reader.readIntegerOffset()
            let length = try reader.readIntegerOffset()
            let alignment = try reader.readUInt32()
            let end = offset.addingReportingOverflow(length)
            guard kind > previousKind,
                  flags & ~UInt16(1) == 0,
                  alignment >= 8,
                  alignment.nonzeroBitCount == 1,
                  offset % Int(alignment) == 0,
                  offset >= previousEnd,
                  !end.overflow,
                  end.partialValue <= data.count else {
                throw NexaPortableProgramDecodeError.invalidSection
            }
            if kind <= 6, flags != 0 { throw NexaPortableProgramDecodeError.invalidSection }
            if kind >= 7, flags != 1 { throw NexaPortableProgramDecodeError.invalidSection }
            if !(1...8).contains(kind), flags == 0 {
                throw NexaPortableProgramDecodeError.invalidSection
            }
            previousKind = kind
            previousEnd = end.partialValue
            entries.append(Entry(kind: kind, flags: flags, offset: offset, length: length))
        }
        guard previousEnd == data.count else { throw NexaPortableProgramDecodeError.invalidSection }

        var sections: [UInt16: Data] = [:]
        for entry in entries {
            sections[entry.kind] = data.subdata(in: entry.offset..<(entry.offset + entry.length))
        }
        for kind in UInt16(1)...UInt16(6) where sections[kind] == nil {
            throw NexaPortableProgramDecodeError.missingSection(kind)
        }
        return sections
    }

    private static func aligned(_ value: Int, to alignment: Int) throws -> Int {
        let mask = alignment - 1
        let result = value.addingReportingOverflow(mask)
        guard !result.overflow else { throw NexaPortableProgramDecodeError.invalidSection }
        return result.partialValue & ~mask
    }

    private static func decodeManifest(
        _ data: Data?,
        allSections: [UInt16: Data]
    ) throws -> Manifest {
        guard let data else { throw NexaPortableProgramDecodeError.missingSection(1) }
        var reader = Reader(data)
        let appIdentity = try reader.readString(maximum: 4096)
        guard !appIdentity.isEmpty else { throw NexaPortableProgramDecodeError.invalidManifest }
        let minimumRuntimeABI = try reader.readUInt32()
        let semanticContractVersion = try reader.readUInt32()
        let digestCount = try reader.readCount(maximum: 64)
        var digests: [UInt16: Data] = [:]
        var previousKind: UInt16 = 0
        for _ in 0..<digestCount {
            let kind = try reader.readUInt16()
            let digest = Data(try reader.readBytes(count: 32))
            guard kind > previousKind, kind != 1 else {
                throw NexaPortableProgramDecodeError.invalidManifest
            }
            previousKind = kind
            digests[kind] = digest
        }
        try reader.finish()
        guard digests.count == allSections.count - 1 else {
            throw NexaPortableProgramDecodeError.invalidManifest
        }
        for (kind, section) in allSections where kind != 1 {
            guard let digest = digests[kind] else { throw NexaPortableProgramDecodeError.invalidManifest }
            guard Data(SHA256.hash(data: section)) == digest else {
                throw NexaPortableProgramDecodeError.digestMismatch(kind)
            }
        }
        return Manifest(
            appIdentity: appIdentity,
            minimumRuntimeABI: minimumRuntimeABI,
            semanticContractVersion: semanticContractVersion
        )
    }

    private static func decodeConstants(
        _ data: Data?,
        minimumRuntimeABI: UInt32
    ) throws -> [Constant] {
        guard let data else { throw NexaPortableProgramDecodeError.missingSection(2) }
        var reader = Reader(data)
        let typeCount = try reader.readCount(maximum: nexaPortablePoolLimit)
        var typeIDs = Set<UInt32>()
        for _ in 0..<typeCount {
            guard typeIDs.insert(try reader.readUInt32()).inserted else {
                throw NexaPortableProgramDecodeError.invalidPayload
            }
            try skipType(&reader)
        }

        let constantCount = try reader.readCount(maximum: nexaPortablePoolLimit)
        var constants: [Constant] = []
        constants.reserveCapacity(constantCount)
        for _ in 0..<constantCount {
            constants.append(try readConstant(
                &reader,
                depth: 0,
                minimumRuntimeABI: minimumRuntimeABI
            ))
        }
        try reader.finish()
        return constants
    }

    /// Section-2 constants: scalar tags 1-6 as before; ABI 6 aggregate
    /// tags 7 RECORD / 8 ENUM / 9 LIST (depth <= 16, collections
    /// <= 65,536, counts checked against remaining bytes first).
    private static func readConstant(
        _ reader: inout Reader,
        depth: Int,
        minimumRuntimeABI: UInt32
    ) throws -> Constant {
        guard depth <= 16 else {
            throw NexaPortableProgramDecodeError.invalidPayload
        }
        switch try reader.readUInt8() {
        case 1:
            let raw = try reader.readUInt8()
            guard raw <= 1 else { throw NexaPortableProgramDecodeError.invalidPayload }
            return .bool(raw == 1)
        case 2: return .i32(try reader.readInt32())
        case 3: return .i64(try reader.readInt64())
        case 4:
            let value = try reader.readDouble()
            guard value.isFinite else { throw NexaPortableProgramDecodeError.invalidPayload }
            return .f64(value)
        case 5: return .string(try reader.readString(maximum: nexaPortableProgramLimit))
        case 6: return .bytes(Data(try reader.readLengthPrefixedBytes(maximum: nexaPortableProgramLimit)))
        case 7:
            guard minimumRuntimeABI >= 6 else {
                throw NexaPortableProgramDecodeError.unsupportedVersion
            }
            let typeID = try reader.readUInt32()
            let count = try reader.readCount(maximum: 65_536)
            guard count <= reader.remaining else {
                throw NexaPortableProgramDecodeError.invalidPayload
            }
            var fields: [Constant] = []
            fields.reserveCapacity(count)
            for _ in 0..<count {
                fields.append(try readConstant(&reader, depth: depth + 1, minimumRuntimeABI: minimumRuntimeABI))
            }
            return .record(typeID: typeID, fields: fields)
        case 8:
            guard minimumRuntimeABI >= 6 else {
                throw NexaPortableProgramDecodeError.unsupportedVersion
            }
            let typeID = try reader.readUInt32()
            let variant = try reader.readUInt32()
            switch try reader.readUInt8() {
            case 0:
                return .enumValue(typeID: typeID, variant: variant, payload: nil)
            case 1:
                let payload = try readConstant(&reader, depth: depth + 1, minimumRuntimeABI: minimumRuntimeABI)
                return .enumValue(typeID: typeID, variant: variant, payload: payload)
            default:
                throw NexaPortableProgramDecodeError.invalidPayload
            }
        case 9:
            guard minimumRuntimeABI >= 6 else {
                throw NexaPortableProgramDecodeError.unsupportedVersion
            }
            let count = try reader.readCount(maximum: 65_536)
            guard count <= reader.remaining else {
                throw NexaPortableProgramDecodeError.invalidPayload
            }
            var items: [Constant] = []
            items.reserveCapacity(count)
            for _ in 0..<count {
                items.append(try readConstant(&reader, depth: depth + 1, minimumRuntimeABI: minimumRuntimeABI))
            }
            return .list(items)
        case 11:
            switch try reader.readUInt8() {
            case 0: return .optional(nil)
            case 1: return .optional(try readConstant(&reader, depth: depth + 1, minimumRuntimeABI: minimumRuntimeABI))
            default: throw NexaPortableProgramDecodeError.invalidPayload
            }
        case 10:
            // ABI 7 style constant (Rust `read_style_spec`): canonical
            // bounded payload; unknown tags fail closed at decode.
            guard minimumRuntimeABI >= 7 else {
                throw NexaPortableProgramDecodeError.unsupportedVersion
            }
            return .style(try readStyleSpec(&reader))
        default:
            throw NexaPortableProgramDecodeError.invalidPayload
        }
    }

    /// Reads one ABI 7 style spec in Rust declaration order, mirroring
    /// `read_style_spec` bounds (finite, non-`-0.0`, |v| <= 1e6, token and
    /// family strings <= 256 bytes, enum codes range-checked).
    private static func readStyleSpec(_ reader: inout Reader) throws -> NexaPortableStyleSpec {
        func canonicalF64(_ reader: inout Reader) throws -> Double {
            let value = try reader.readDouble()
            guard value.isFinite, !(value == 0 && value.sign == .minus),
                  value.magnitude <= 1_000_000 else {
                throw NexaPortableProgramDecodeError.invalidPayload
            }
            return value
        }
        func optF64(_ reader: inout Reader) throws -> Double? {
            switch try reader.readUInt8() {
            case 0: return nil
            case 1: return try canonicalF64(&reader)
            default: throw NexaPortableProgramDecodeError.invalidPayload
            }
        }
        func edge(_ reader: inout Reader) throws -> [Double]? {
            switch try reader.readUInt8() {
            case 0: return nil
            case 1:
                return try [canonicalF64(&reader), canonicalF64(&reader), canonicalF64(&reader), canonicalF64(&reader)]
            default: throw NexaPortableProgramDecodeError.invalidPayload
            }
        }
        func optCode(_ reader: inout Reader, maximum: UInt8) throws -> UInt8? {
            switch try reader.readUInt8() {
            case 0: return nil
            case 1:
                let code = try reader.readUInt8()
                guard code <= maximum else { throw NexaPortableProgramDecodeError.invalidPayload }
                return code
            default: throw NexaPortableProgramDecodeError.invalidPayload
            }
        }
        func optI32(_ reader: inout Reader) throws -> Int32? {
            switch try reader.readUInt8() {
            case 0: return nil
            case 1: return try reader.readInt32()
            default: throw NexaPortableProgramDecodeError.invalidPayload
            }
        }
        func boolByte(_ reader: inout Reader) throws -> Bool {
            switch try reader.readUInt8() {
            case 0: return false
            case 1: return true
            default: throw NexaPortableProgramDecodeError.invalidPayload
            }
        }
        func boundedString(_ reader: inout Reader) throws -> String {
            let value = try reader.readString(maximum: 256)
            guard !value.isEmpty else { throw NexaPortableProgramDecodeError.invalidPayload }
            return value
        }
        func rgba(_ reader: inout Reader) throws -> [UInt8] {
            [try reader.readUInt8(), try reader.readUInt8(), try reader.readUInt8(), try reader.readUInt8()]
        }
        func color(_ reader: inout Reader) throws -> NexaPortableStyleColor? {
            switch try reader.readUInt8() {
            case 0: return nil
            case 1:
                switch try reader.readUInt8() {
                case 1:
                    let b = try rgba(&reader)
                    return .rgba(b[0], b[1], b[2], b[3])
                case 2:
                    return .adaptive(light: try rgba(&reader), dark: try rgba(&reader))
                case 3:
                    return .token(try boundedString(&reader))
                default:
                    throw NexaPortableProgramDecodeError.invalidPayload
                }
            default:
                throw NexaPortableProgramDecodeError.invalidPayload
            }
        }

        var spec = NexaPortableStyleSpec()
        spec.padding = try edge(&reader)
        spec.margin = try edge(&reader)
        spec.width = try optF64(&reader); spec.height = try optF64(&reader)
        spec.minWidth = try optF64(&reader); spec.maxWidth = try optF64(&reader)
        spec.minHeight = try optF64(&reader); spec.maxHeight = try optF64(&reader)
        spec.background = try color(&reader)
        spec.borderColor = try color(&reader)
        spec.borderWidth = try optF64(&reader); spec.cornerRadius = try optF64(&reader)
        spec.cornerRadiusBottom = try optF64(&reader); spec.opacity = try optF64(&reader)
        spec.alignment = try optCode(&reader, maximum: 2)
        spec.horizontalArrangement = try optCode(&reader, maximum: 2)
        switch try reader.readUInt8() {
        case 0: break
        case 1:
            guard let shadowColor = try color(&reader) else {
                throw NexaPortableProgramDecodeError.invalidPayload
            }
            spec.shadow = NexaPortableStyleShadow(
                color: shadowColor,
                radius: try canonicalF64(&reader),
                x: try canonicalF64(&reader),
                y: try canonicalF64(&reader)
            )
        default:
            throw NexaPortableProgramDecodeError.invalidPayload
        }
        spec.scale = try optF64(&reader); spec.scaleY = try optF64(&reader); spec.offsetY = try optF64(&reader)
        spec.rotation = try optF64(&reader); spec.blur = try optF64(&reader); spec.clipRounded = try optF64(&reader)
        spec.zIndex = try optI32(&reader)
        spec.textColor = try color(&reader)
        spec.fontSize = try optF64(&reader)
        spec.fontWeight = try optCode(&reader, maximum: 3)
        spec.fontStyle = try optCode(&reader, maximum: 10)
        spec.fontDesign = try optCode(&reader, maximum: 3)
        switch try reader.readUInt8() {
        case 0: break
        case 1: spec.fontFamily = try boundedString(&reader)
        default: throw NexaPortableProgramDecodeError.invalidPayload
        }
        spec.lineLimit = try optI32(&reader)
        spec.lineHeight = try optF64(&reader); spec.letterSpacing = try optF64(&reader)
        spec.italic = try boolByte(&reader); spec.underline = try boolByte(&reader)
        spec.strikethrough = try boolByte(&reader); spec.selectable = try boolByte(&reader)
        spec.buttonStyle = try optCode(&reader, maximum: 3)
        spec.buttonSize = try optCode(&reader, maximum: 2)
        switch try reader.readUInt8() {
        case 0: break
        case 1:
            switch try reader.readUInt8() {
            case 1: spec.buttonShape = .capsule
            case 2: spec.buttonShape = .circle
            case 3: spec.buttonShape = .rounded(try canonicalF64(&reader))
            default: throw NexaPortableProgramDecodeError.invalidPayload
            }
        default:
            throw NexaPortableProgramDecodeError.invalidPayload
        }
        spec.tint = try color(&reader)
        spec.glass = try boolByte(&reader)
        return spec
    }

    private static func decodeResourceKeys(_ data: Data?) throws -> [String: NexaPortableResourceDescriptor] {
        guard let data else { return [:] }
        var reader = Reader(data)
        let count = try reader.readCount(maximum: 65_536)
        var resources: [String: NexaPortableResourceDescriptor] = [:]
        for _ in 0..<count {
            let id = try reader.readUInt32()
            let mediaType = try reader.readString(maximum: 1024)
            let byteLength = try reader.readUInt64()
            let digest = Data(try reader.readBytes(count: 32))
            let isContentCatalog = mediaType == "application/x-nexa-strings+json"
                || mediaType == "application/x-nexa-theme+json"
            guard !mediaType.isEmpty,
                  mediaType.utf8.count <= 128,
                  byteLength >= 1,
                  byteLength <= 256 * 1024 * 1024,
                  !isContentCatalog || byteLength <= 1024 * 1024,
                  resources.updateValue(
                    NexaPortableResourceDescriptor(mediaType: mediaType, byteLength: byteLength, sha256: digest),
                    forKey: "resource-\(id)"
                  ) == nil else {
                throw NexaPortableProgramDecodeError.invalidPayload
            }
        }
        try reader.finish()
        return resources
    }

    private static func skipType(_ reader: inout Reader) throws {
        switch try reader.readUInt8() {
        case 1, 2, 3, 4, 5, 6: break
        case 7, 8, 12: _ = try reader.readUInt32()
        case 11: break
        case 13:
            _ = try reader.readUInt32()
            _ = try reader.readUInt32()
            _ = try reader.readUInt32()
        case 9, 14:
            let count = try reader.readCount(maximum: nexaPortablePoolLimit)
            for _ in 0..<count {
                _ = try reader.readString(maximum: nexaPortableProgramLimit)
                _ = try reader.readUInt32()
            }
        case 10:
            let count = try reader.readCount(maximum: nexaPortablePoolLimit)
            for _ in 0..<count {
                _ = try reader.readString(maximum: nexaPortableProgramLimit)
                switch try reader.readUInt8() {
                case 0: break
                case 1: _ = try reader.readUInt32()
                default: throw NexaPortableProgramDecodeError.invalidPayload
                }
            }
        default: throw NexaPortableProgramDecodeError.invalidPayload
        }
    }

    private static func decodeStateSchema(_ data: Data?, constants: [Constant]) throws -> StateSchema {
        guard let data else { throw NexaPortableProgramDecodeError.missingSection(3) }
        var reader = Reader(data)
        let slotCount = try reader.readCount(maximum: nexaPortableRenderLimit)
        var slots: [StateSlot] = []
        slots.reserveCapacity(slotCount)
        var slotIDs = Set<UInt32>()
        for _ in 0..<slotCount {
            let id = try reader.readUInt32()
            let owner = try reader.readUInt32()
            let fingerprint = Data(try reader.readBytes(count: 32))
            let initializer: UInt32?
            switch try reader.readUInt8() {
            case 0: initializer = nil
            case 1: initializer = try reader.readUInt32()
            default: throw NexaPortableProgramDecodeError.invalidPayload
            }
            if let initializer, constants[safe: Int(initializer)] == nil {
                throw NexaPortableProgramDecodeError.invalidPayload
            }
            let dependencyCount = try reader.readCount(maximum: nexaPortableRenderLimit)
            var dependencies: [UInt32] = []
            dependencies.reserveCapacity(dependencyCount)
            for _ in 0..<dependencyCount { dependencies.append(try reader.readUInt32()) }
            guard slotIDs.insert(id).inserted else { throw NexaPortableProgramDecodeError.invalidPayload }
            slots.append(StateSlot(id: id, owner: owner, fingerprint: fingerprint, initializer: initializer, dependencies: dependencies))
        }

        let bindingCount = try reader.readCount(maximum: nexaPortableRenderLimit)
        var bindings: [BindingDescriptor] = []
        bindings.reserveCapacity(bindingCount)
        var bindingIDs = Set<UInt32>()
        for _ in 0..<bindingCount {
            let id = try reader.readUInt32()
            let fingerprint = Data(try reader.readBytes(count: 32))
            let dependencyCount = try reader.readCount(maximum: nexaPortableRenderLimit)
            var dependencies: [UInt32] = []
            dependencies.reserveCapacity(dependencyCount)
            for _ in 0..<dependencyCount { dependencies.append(try reader.readUInt32()) }
            guard bindingIDs.insert(id).inserted,
                  dependencies.allSatisfy(slotIDs.contains) else {
                throw NexaPortableProgramDecodeError.invalidPayload
            }
            bindings.append(BindingDescriptor(id: id, fingerprint: fingerprint, dependencies: dependencies))
        }
        guard slots.allSatisfy({ $0.dependencies.allSatisfy(bindingIDs.contains) }) else {
            throw NexaPortableProgramDecodeError.invalidPayload
        }
        try reader.finish()
        return StateSchema(slots: slots, bindings: bindings)
    }

    private static func decodeTemplates(
        _ data: Data?,
        minimumRuntimeABI: UInt32
    ) throws -> [Template] {
        guard let data else { throw NexaPortableProgramDecodeError.missingSection(4) }
        var reader = Reader(data)
        let templateCount = try reader.readCount(maximum: nexaPortableRenderLimit)
        guard templateCount > 0 else {
            throw NexaPortableProgramDecodeError.unsupportedProgramShape("program must contain a root screen template")
        }
        var templates: [Template] = []
        templates.reserveCapacity(templateCount)
        for _ in 0..<templateCount {
            let id = try reader.readUInt32()
            let rootCount = try reader.readCount(maximum: nexaPortableRenderLimit)
            var roots: [UInt64] = []
            roots.reserveCapacity(rootCount)
            for _ in 0..<rootCount { roots.append(try reader.readUInt64()) }
            let nodeCount = try reader.readCount(maximum: nexaPortableRenderLimit)
            var nodes: [RenderNode] = []
            nodes.reserveCapacity(nodeCount)
            var nodeIDs = Set<UInt64>()
            for _ in 0..<nodeCount {
                let nodeID = try reader.readUInt64()
                let kind = try reader.readUInt16()
                let argumentCount = try reader.readCount(maximum: nexaPortableRenderLimit)
                var arguments: [NodeValue] = []
                arguments.reserveCapacity(argumentCount)
                for _ in 0..<argumentCount {
                    arguments.append(try readNodeValue(&reader, minimumRuntimeABI: minimumRuntimeABI))
                }
                let slotCount = try reader.readCount(maximum: nexaPortableRenderLimit)
                var childSlots: [[UInt64]] = []
                childSlots.reserveCapacity(slotCount)
                for _ in 0..<slotCount {
                    let childCount = try reader.readCount(maximum: nexaPortableRenderLimit)
                    var children: [UInt64] = []
                    children.reserveCapacity(childCount)
                    for _ in 0..<childCount { children.append(try reader.readUInt64()) }
                    childSlots.append(children)
                }
                let bindingCount = try reader.readCount(maximum: nexaPortableRenderLimit)
                var bindings: [UInt32] = []
                bindings.reserveCapacity(bindingCount)
                for _ in 0..<bindingCount { bindings.append(try reader.readUInt32()) }
                let functionCount = try reader.readCount(maximum: nexaPortableRenderLimit)
                var functions: [UInt32] = []
                functions.reserveCapacity(functionCount)
                for _ in 0..<functionCount { functions.append(try reader.readUInt32()) }
                guard nodeIDs.insert(nodeID).inserted else {
                    throw NexaPortableProgramDecodeError.invalidRenderGraph
                }
                nodes.append(RenderNode(
                    id: nodeID,
                    kind: kind,
                    arguments: arguments,
                    childSlots: childSlots,
                    bindings: bindings,
                    functions: functions
                ))
            }
            guard Set(roots).count == roots.count, roots.allSatisfy(nodeIDs.contains) else {
                throw NexaPortableProgramDecodeError.invalidRenderGraph
            }
            templates.append(Template(id: id, roots: roots, nodes: nodes))
        }
        try reader.finish()
        return templates
    }

    private static func readNodeValue(
        _ reader: inout Reader,
        minimumRuntimeABI: UInt32
    ) throws -> NodeValue {
        switch try reader.readUInt8() {
        case 1: return .constant(try reader.readUInt32())
        case 2: return .binding(try reader.readUInt32())
        case 3: return .function(try reader.readUInt32())
        case 4: return .type(try reader.readUInt32())
        case 5:
            let raw = try reader.readUInt8()
            guard raw <= 1 else { throw NexaPortableProgramDecodeError.invalidPayload }
            return .bool(raw == 1)
        case 6: return .i64(try reader.readInt64())
        case 7:
            // ABI 6 extraction binding: binding u32, mode u8 (0 canonical,
            // 1 row-indexed), fallback-present u8 + optional constant u32,
            // step count u32 (<=64), steps (tag u8 + optional u32).
            guard minimumRuntimeABI >= 6 else {
                throw NexaPortableProgramDecodeError.unsupportedVersion
            }
            let bindingID = try reader.readUInt32()
            let mode = try reader.readUInt8()
            let rowIndexed: Bool
            switch mode {
            case 0: rowIndexed = false
            case 1: rowIndexed = true
            case 2...5:
                guard minimumRuntimeABI >= 8 else {
                    throw NexaPortableProgramDecodeError.unsupportedVersion
                }
                rowIndexed = false
            default: throw NexaPortableProgramDecodeError.invalidPayload
            }
            let fallback: UInt32?
            switch try reader.readUInt8() {
            case 0: fallback = nil
            case 1: fallback = try reader.readUInt32()
            default: throw NexaPortableProgramDecodeError.invalidPayload
            }
            let stepCount = try reader.readCount(maximum: 64)
            var path: [NexaPortableExtractionStep] = []
            path.reserveCapacity(stepCount)
            for _ in 0..<stepCount {
                switch try reader.readUInt8() {
                case 1: path.append(.field(try reader.readUInt32()))
                case 2: path.append(.index(try reader.readUInt32()))
                case 3: path.append(.listLength)
                case 4: path.append(.enumPayload(variant: try reader.readUInt32()))
                case 5:
                    guard minimumRuntimeABI >= 8 else {
                        throw NexaPortableProgramDecodeError.unsupportedVersion
                    }
                    path.append(.rowItemElement)
                case 6:
                    guard minimumRuntimeABI >= 8 else {
                        throw NexaPortableProgramDecodeError.unsupportedVersion
                    }
                    path.append(.sectionRowElement)
                default: throw NexaPortableProgramDecodeError.invalidPayload
                }
            }
            if mode >= 2 {
                return .extractionMode(
                    binding: bindingID,
                    mode: mode,
                    path: path,
                    fallback: fallback
                )
            }
            return .extraction(
                binding: bindingID,
                rowIndexed: rowIndexed,
                path: path,
                fallback: fallback
            )
        case 8:
            // ABI 8 dynamic style field: field code u8 + nested value.
            guard minimumRuntimeABI >= 8 else {
                throw NexaPortableProgramDecodeError.unsupportedVersion
            }
            let field = try reader.readUInt8()
            let value = try readNodeValue(&reader, minimumRuntimeABI: minimumRuntimeABI)
            return .styleField(field: field, value: value)
        case 9:
            // ABI 9 conditional style-field value: condition, then
            // branch, else branch, each a nested node value.
            guard minimumRuntimeABI >= 9 else {
                throw NexaPortableProgramDecodeError.unsupportedVersion
            }
            let condition = try readNodeValue(&reader, minimumRuntimeABI: minimumRuntimeABI)
            let thenValue = try readNodeValue(&reader, minimumRuntimeABI: minimumRuntimeABI)
            let elseValue = try readNodeValue(&reader, minimumRuntimeABI: minimumRuntimeABI)
            return .conditional(condition: condition, thenValue: thenValue, elseValue: elseValue)
        default: throw NexaPortableProgramDecodeError.invalidPayload
        }
    }

    private static func resolveBindings(
        schema: StateSchema,
        slotsByState: [UInt32: StateSlot],
        stateValues: [UInt32: NexaPortableStateValue],
        constants: [Constant],
        extractionBindings: Set<UInt32> = []
    ) throws -> [UInt32: DirectBinding] {
        var result: [UInt32: DirectBinding] = [:]
        for binding in schema.bindings {
            if extractionBindings.contains(binding.id) { continue }
            guard binding.dependencies.count == 1,
                  let stateID = binding.dependencies.first,
                  let slot = slotsByState[stateID],
                  binding.fingerprint == slot.fingerprint,
                  slot.dependencies.contains(binding.id) else {
                continue
            }
            let value: NexaPortableBindingValue
            if let current = stateValues[stateID] {
                guard current.declarationOwner == slot.owner,
                      current.typeFingerprint == slot.fingerprint else {
                    throw NexaPortableProgramDecodeError.invalidState(stateID)
                }
                value = try portableValue(current.value, stateID: stateID)
            } else if let initializer = slot.initializer,
                      let constant = constants[safe: Int(initializer)] {
                value = try portableValue(constant, stateID: stateID)
            } else {
                throw NexaPortableProgramDecodeError.invalidState(stateID)
            }
            result[binding.id] = DirectBinding(stateID: stateID, value: value)
        }
        return result
    }

    private static func portableValue(
        _ value: NexaPortableBindingValue,
        stateID: UInt32
    ) throws -> NexaPortableBindingValue {
        // Bytes/composites surface as typed binding values; a template
        // that tries to render one fails closed in `textValue` / count
        // resolution at mount instead of the value being dropped here.
        switch value {
        case .null, .bool, .i32, .i64, .f32, .f64, .utf8, .bytes, .composite:
            return value
        }
    }

    private static func portableValue(
        _ value: Constant,
        stateID: UInt32
    ) throws -> NexaPortableBindingValue {
        switch value {
        case .bool(let value): return .bool(value)
        case .i32(let value): return .i32(value)
        case .i64(let value): return .i64(value)
        case .f64(let value): return .f64(value)
        case .string(let value): return .utf8(value)
        case .bytes(let value): return .bytes(value)
        case .record, .enumValue, .list, .optional:
            return .composite(try compositeValue(value))
        case .style:
            // Styles never inhabit registers/state (Rust validation rejects
            // style initializers and `Const` uses); materializing fails closed.
            throw NexaPortableProgramDecodeError.invalidPayload
        }
    }

    private static func compositeValue(_ constant: Constant) throws -> NexaPortableCompositeValue {
        switch constant {
        case .bool(let value): return .bool(value)
        case .i32(let value): return .i32(value)
        case .i64(let value): return .i64(value)
        case .f64(let value): return .f64(value)
        case .string(let value): return .utf8(value)
        case .bytes(let value): return .bytes(value)
        case let .record(typeID, fields):
            return .record(typeID: typeID, fields: try fields.map(compositeValue))
        case let .enumValue(typeID, variant, payload):
            return .enumValue(
                typeID: typeID,
                variant: variant,
                payload: try payload.map(compositeValue)
            )
        case .optional(let payload): return .optional(try payload.map(compositeValue))
        case .list(let items):
            return .list(try items.map(compositeValue))
        case .style:
            throw NexaPortableProgramDecodeError.invalidPayload
        }
    }

    /// ABI 8 extraction application with row-element steps: like
    /// `nexaPortableApplyExtraction`, plus `.rowItemElement`
    /// (`current[rowIndex]`) and `.sectionRowElement`
    /// (`current[sectionIndex][rowIndex]`).
    static func nexaPortableApplyExtractionWithRow(
        _ value: NexaPortableBindingValue,
        path: [NexaPortableExtractionStep],
        rowIndex: Int,
        sectionIndex: Int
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
            case (.rowItemElement, .list(let items)):
                guard let item = items[safe: rowIndex] else { return nil }
                current = item
            case (.sectionRowElement, .list(let sections)):
                guard let section = sections[safe: sectionIndex],
                      case let .list(rows) = section,
                      let row = rows[safe: rowIndex] else { return nil }
                current = row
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

    /// Splits the optional ABI 7 trailing style argument (a constant
    /// reference to a tag-10 style constant; leading position is also
    /// accepted) and any trailing ABI 8 StyleField arguments off a
    /// node's arguments. Two style arguments are invalid.
    private static func splitStyleArgument(
        _ node: RenderNode,
        constants: [Constant]
    ) throws -> (values: [NodeValue], style: NexaPortableStyleSpec?, dynamicFields: [(UInt8, NodeValue)]) {
        func styleOf(_ value: NodeValue?) -> NexaPortableStyleSpec? {
            guard let value, case .constant(let index) = value,
                  case .style(let spec) = constants[safe: Int(index)] ?? .bytes(Data()) else {
                return nil
            }
            return spec
        }
        var arguments = node.arguments
        var dynamicFields: [(UInt8, NodeValue)] = []
        while let last = arguments.last, case let .styleField(field, value) = last {
            dynamicFields.insert((field, value), at: 0)
            arguments.removeLast()
        }
        let first = styleOf(arguments.first)
        let last = arguments.count > 1 ? styleOf(arguments.last) : nil
        guard first == nil || last == nil else {
            throw NexaPortableProgramDecodeError.invalidPayload
        }
        if let first {
            return (Array(arguments.dropFirst()), first, dynamicFields)
        }
        if let last {
            return (Array(arguments.dropLast()), last, dynamicFields)
        }
        return (arguments, nil, dynamicFields)
    }

    private static func buildTree(
        template: Template,
        nodeMap: [UInt64: RenderNode],
        bindingsByID: [UInt32: BindingDescriptor],
        slotsByState: [UInt32: StateSlot],
        directBindings: [UInt32: DirectBinding],
        constants: [Constant],
        resourceKeys: [String: NexaPortableResourceDescriptor],
        templateIDs: Set<UInt32>,
        minimumRuntimeABI: UInt32,
        canonical: [UInt32: NexaPortableStateValue], rowZero: [UInt32: NexaPortableStateValue]
    ) throws -> BuiltTree {
        guard template.roots.allSatisfy({ nodeMap[$0] != nil }) else {
            throw NexaPortableProgramDecodeError.invalidRenderGraph
        }
        var parentCounts: [UInt64: Int] = [:]
        for node in template.nodes {
            for child in node.children {
                guard nodeMap[child] != nil else { throw NexaPortableProgramDecodeError.invalidRenderGraph }
                let count = (parentCounts[child] ?? 0) + 1
                guard count == 1 else { throw NexaPortableProgramDecodeError.invalidRenderGraph }
                parentCounts[child] = count
            }
        }
        guard template.roots.allSatisfy({ parentCounts[$0] == nil }) else {
            throw NexaPortableProgramDecodeError.invalidRenderGraph
        }

        var marks: [UInt64: UInt8] = [:]
        var postOrder: [UInt64] = []
        var pending = template.roots.reversed().map { ($0, false, 1) }
        while let (id, expanded, depth) = pending.popLast() {
            guard depth <= nexaPortableRenderDepthLimit else {
                throw NexaPortableProgramDecodeError.invalidRenderGraph
            }
            if expanded {
                marks[id] = 2
                postOrder.append(id)
                continue
            }
            if marks[id] == 1 { throw NexaPortableProgramDecodeError.invalidRenderGraph }
            if marks[id] == 2 { continue }
            guard let node = nodeMap[id] else { throw NexaPortableProgramDecodeError.invalidRenderGraph }
            marks[id] = 1
            pending.append((id, true, depth))
            for child in node.children.reversed() {
                if marks[child] == 1 { throw NexaPortableProgramDecodeError.invalidRenderGraph }
                if marks[child] != 2 { pending.append((child, false, depth + 1)) }
            }
        }
        guard postOrder.count == template.nodes.count else {
            throw NexaPortableProgramDecodeError.invalidRenderGraph
        }

        var built: [UInt64: NexaPortableNode] = [:]
        built.reserveCapacity(template.nodes.count)
        // Post-order classification avoids rewalking branches for every link.
        var inertNavigationLabels = Set<UInt64>()
        var initialBindings: [NexaPortableBindingUpdate] = []
        var stateBindings: [UInt32: [NexaPortableBindingKey]] = [:]
        var presentation = NexaPortableScreenPresentation()

        // Nodes inside a count-FastList row subtree resolve extraction
        // bindings against their row-keyed instance; the wire mode flag
        // must agree with this template-derived marking.
        var rowIndexedNodes = Set<UInt64>()
        for node in template.nodes where node.kind == 8 {
            var stack = node.children
            while let childID = stack.popLast() {
                guard rowIndexedNodes.insert(childID).inserted,
                      let child = nodeMap[childID] else { continue }
                stack.append(contentsOf: child.children)
            }
        }

        func resolveExtraction(
            bindingID: UInt32,
            rowIndexed: Bool,
            path: [NexaPortableExtractionStep],
            fallback: UInt32?,
            nodeID: UInt64
        ) throws -> (NexaPortableExtractionSource, NexaPortableBindingValue) {
            guard minimumRuntimeABI >= 6 else {
                throw NexaPortableProgramDecodeError.unsupportedVersion
            }
            guard rowIndexedNodes.contains(nodeID) == rowIndexed,
                  let binding = bindingsByID[bindingID],
                  binding.dependencies.count == 1,
                  let baseStateID = binding.dependencies.first,
                  let slot = slotsByState[baseStateID],
                  slot.dependencies.contains(bindingID) else {
                throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
            }
            // Extraction fingerprints name the extracted scalar type
            // (compiler scalar type IDs 1...5 repeated); anything else is
            // not an extraction binding this host can mount.
            let fingerprintByte = binding.fingerprint.first
            guard binding.fingerprint.count == 32,
                  let fingerprintByte,
                  (1...5).contains(fingerprintByte),
                  binding.fingerprint.allSatisfy({ $0 == fingerprintByte }) else {
                throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
            }
            let fallbackValue: NexaPortableBindingValue?
            if let fallback,
               let constant = constants[safe: Int(fallback)] {
                let converted = try portableValue(constant, stateID: baseStateID)
                if case .composite = converted {
                    throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                }
                fallbackValue = converted
            } else {
                fallbackValue = nil
            }
            let entry = rowIndexed ? rowZero[baseStateID] ?? canonical[baseStateID] : canonical[baseStateID]
            if let entry, entry.typeFingerprint != slot.fingerprint || entry.declarationOwner != slot.owner {
                throw NexaPortableProgramDecodeError.invalidState(baseStateID)
            }
            let baseValue: NexaPortableBindingValue?
            if let entry {
                baseValue = entry.value
            } else if let initializer = slot.initializer,
                      let constant = constants[safe: Int(initializer)] {
                baseValue = try portableValue(constant, stateID: baseStateID)
            } else {
                baseValue = nil
            }
            let extracted = baseValue.flatMap {
                nexaPortableApplyExtraction($0, path: path)
            } ?? fallbackValue
            guard let extracted else {
                throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
            }
            let key = NexaPortableBindingKey(nodeID: nodeID, bindingID: bindingID)
            stateBindings[baseStateID, default: []].append(key)
            let source = NexaPortableExtractionSource(
                key: key,
                stateID: baseStateID,
                owner: slot.owner,
                fingerprint: slot.fingerprint,
                rowIndexed: rowIndexed,
                path: path,
                fallbackValue: fallbackValue
            )
            initialBindings.append(.init(key: key, value: extracted, extraction: source))
            return (source, extracted)
        }
        /// ABI 8 extraction resolution for modes 2...5 and for
        /// composite (collection) sources. Modes 4/5 resolve to the
        /// live row/section index (initial fallback 0 at decode).
        func resolveExtractionMode(
            bindingID: UInt32,
            mode: UInt8,
            path: [NexaPortableExtractionStep],
            fallback: UInt32?,
            nodeID: UInt64,
            allowCompositeFingerprint: Bool = false
        ) throws -> (NexaPortableExtractionSource, NexaPortableBindingValue) {
            guard minimumRuntimeABI >= 8, (2...5).contains(mode) || allowCompositeFingerprint else {
                throw NexaPortableProgramDecodeError.unsupportedVersion
            }
            guard let binding = bindingsByID[bindingID],
                  binding.dependencies.count == 1,
                  let baseStateID = binding.dependencies.first,
                  let slot = slotsByState[baseStateID],
                  slot.dependencies.contains(bindingID) else {
                throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
            }
            if !allowCompositeFingerprint {
                let fingerprintByte = binding.fingerprint.first
                guard binding.fingerprint.count == 32,
                      let fingerprintByte,
                      (1...5).contains(fingerprintByte),
                      binding.fingerprint.allSatisfy({ $0 == fingerprintByte }) else {
                    throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                }
            }
            let fallbackValue: NexaPortableBindingValue?
            if let fallback,
               let constant = constants[safe: Int(fallback)] {
                let converted = try portableValue(constant, stateID: baseStateID)
                fallbackValue = converted
            } else {
                fallbackValue = nil
            }
            let entry = canonical[baseStateID]
            if let entry, entry.typeFingerprint != slot.fingerprint || entry.declarationOwner != slot.owner {
                throw NexaPortableProgramDecodeError.invalidState(baseStateID)
            }
            let baseValue: NexaPortableBindingValue?
            if let entry {
                baseValue = entry.value
            } else if let initializer = slot.initializer,
                      let constant = constants[safe: Int(initializer)] {
                baseValue = try portableValue(constant, stateID: baseStateID)
            } else {
                baseValue = nil
            }
            let extracted: NexaPortableBindingValue?
            if mode == 4 || mode == 5 {
                extracted = .i32(0)
            } else if let baseValue {
                extracted = nexaPortableApplyExtractionWithRow(
                    baseValue, path: path, rowIndex: 0, sectionIndex: 0
                ) ?? fallbackValue
            } else {
                extracted = fallbackValue
            }
            guard let extracted else {
                throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
            }
            let key = NexaPortableBindingKey(nodeID: nodeID, bindingID: bindingID)
            stateBindings[baseStateID, default: []].append(key)
            let source = NexaPortableExtractionSource(
                key: key,
                stateID: baseStateID,
                owner: slot.owner,
                fingerprint: slot.fingerprint,
                rowIndexed: false,
                path: path,
                fallbackValue: fallbackValue,
                mode: mode
            )
            initialBindings.append(.init(key: key, value: extracted, extraction: source))
            return (source, extracted)
        }

        /// Resolve one section-4 node value to a runtime value source
        /// (ABI 8 conditional selectors, style fields, navigation and
        /// plugin arguments).
        func textArgument(_ value: NodeValue, nodeID: UInt64) throws -> NexaPortableText {
            switch value {
            case .constant(let constantID):
                guard let constant = constants[safe: Int(constantID)] else {
                    throw NexaPortableProgramDecodeError.invalidPayload
                }
                return .constant(try textValue(constant))
            case .binding(let bindingID):
                guard let direct = directBindings[bindingID],
                      bindingsByID[bindingID]?.dependencies == [direct.stateID] else {
                    throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                }
                let key = NexaPortableBindingKey(nodeID: nodeID, bindingID: bindingID)
                stateBindings[direct.stateID, default: []].append(key)
                initialBindings.append(NexaPortableBindingUpdate(key: key, value: direct.value))
                return .binding(key, fallback: try textValue(direct.value))
            case let .extraction(bindingID, rowIndexed, path, fallback):
                let (source, extracted) = try resolveExtraction(
                    bindingID: bindingID, rowIndexed: rowIndexed, path: path,
                    fallback: fallback, nodeID: nodeID
                )
                guard case let .utf8(text) = extracted else {
                    throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                }
                return .extraction(source, fallback: text)
            default:
                throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                    "presentation text must be a constant, binding, or extraction")
            }
        }

        func resolveValueSource(_ value: NodeValue, nodeID: UInt64) throws -> NexaPortableValueSource {
            switch value {
            case .constant(let constantID):
                guard let constant = constants[safe: Int(constantID)] else {
                    throw NexaPortableProgramDecodeError.invalidPayload
                }
                return .constant(try portableValue(constant, stateID: 0))
            case .bool(let flag):
                return .constant(.bool(flag))
            case .i64(let raw):
                return .constant(.i64(raw))
            case .binding(let bindingID):
                guard let direct = directBindings[bindingID],
                      bindingsByID[bindingID]?.dependencies == [direct.stateID] else {
                    throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                }
                let key = NexaPortableBindingKey(nodeID: nodeID, bindingID: bindingID)
                stateBindings[direct.stateID, default: []].append(key)
                initialBindings.append(NexaPortableBindingUpdate(key: key, value: direct.value))
                return .binding(key, fallback: direct.value)
            case let .extraction(bindingID, rowIndexed, path, fallback):
                let (source, _) = try resolveExtraction(
                    bindingID: bindingID, rowIndexed: rowIndexed, path: path, fallback: fallback, nodeID: nodeID
                )
                return .extraction(source)
            case let .extractionMode(bindingID, mode, path, fallback):
                let (source, _) = try resolveExtractionMode(
                    bindingID: bindingID, mode: mode, path: path, fallback: fallback, nodeID: nodeID
                )
                return .extraction(source)
            case let .conditional(condition, thenValue, elseValue):
                return .conditional(
                    condition: try resolveValueSource(condition, nodeID: nodeID),
                    thenValue: try resolveValueSource(thenValue, nodeID: nodeID),
                    elseValue: try resolveValueSource(elseValue, nodeID: nodeID)
                )
            case .function, .type, .styleField:
                throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                    "value source must be a scalar constant, binding, or extraction"
                )
            }
        }

        /// Binding ids referenced by one (possibly conditional)
        /// dynamic style-field value. The compiler merges these into
        /// `node.bindings` alongside the node's primary value
        /// bindings, so per-kind guards accept them as extras
        /// instead of demanding the primary binding set exactly.
        func styleFieldBindingIDs(_ value: NodeValue) -> Set<UInt32> {
            switch value {
            case let .binding(bindingID):
                return [bindingID]
            case let .extraction(bindingID, _, _, _):
                return [bindingID]
            case let .extractionMode(bindingID, _, _, _):
                return [bindingID]
            case let .styleField(_, nested):
                return styleFieldBindingIDs(nested)
            case let .conditional(condition, thenValue, elseValue):
                return styleFieldBindingIDs(condition)
                    .union(styleFieldBindingIDs(thenValue))
                    .union(styleFieldBindingIDs(elseValue))
            case .constant, .function, .type, .bool, .i64:
                return []
            }
        }

        func syntheticChildID(_ nodeID: UInt64, _ salt: UInt64) -> UInt64 {
            nodeID ^ (0xF0E1_0000_0000_0000 &+ salt &* 0x100000001b3)
        }

        /// Wrap a collection-row list (FastList `items:` tag 12 /
        /// ForEach tag 10) in a styled recognition wrapper carrying
        /// the collection extraction (the count source minus its
        /// trailing list-length step) under
        /// `nexaPortableRowCollectionField`, so the node host can read
        /// the live row item at tap time. Count-based lists are never
        /// wrapped: their row actions take no hidden arguments.
        func collectionRowWrapper(
            id: UInt64,
            countSource: NexaPortableExtractionSource,
            child: NexaPortableNode
        ) -> NexaPortableNode {
            var collectionSteps = countSource.path
            if collectionSteps.last == .listLength {
                collectionSteps.removeLast()
            }
            let collectionSource = NexaPortableExtractionSource(
                key: countSource.key,
                stateID: countSource.stateID,
                owner: countSource.owner,
                fingerprint: countSource.fingerprint,
                rowIndexed: countSource.rowIndexed,
                path: collectionSteps,
                fallbackValue: countSource.fallbackValue,
                mode: 0
            )
            var spec = NexaPortableStyleSpec()
            spec.dynamicFields = [NexaPortableStyleFieldValue(
                field: nexaPortableRowCollectionField,
                source: .extraction(collectionSource)
            )]
            return .styled(id: id, style: spec, child: child)
        }

        for id in postOrder {
            guard let node = nodeMap[id] else { throw NexaPortableProgramDecodeError.invalidRenderGraph }
            let childSlots = try node.childSlots.map { slot in
                try slot.map { childID -> NexaPortableNode in
                    guard let child = built[childID] else {
                        throw NexaPortableProgramDecodeError.invalidRenderGraph
                    }
                    return child
                }
            }
            let styleSplit = try splitStyleArgument(node, constants: constants)
            // Bindings owned by trailing dynamic style fields; the
            // compiler merges them into `node.bindings` next to the
            // primary value bindings (see `styleFieldBindingIDs`).
            let dynamicBindingIDs = Set(styleSplit.dynamicFields.flatMap { styleFieldBindingIDs($0.1) })
            let values = styleSplit.values
            if minimumRuntimeABI >= 13,
               [1, 3, 4, 5, 6].contains(node.kind),
               node.functions.isEmpty,
               styleSplit.style?.selectable != true,
               node.children.allSatisfy({ inertNavigationLabels.contains($0) }),
               styleSplit.dynamicFields.allSatisfy({ field, _ in
                   // Reserved adapter/control metadata can turn a layout
                   // node into an interactive native view; do not allow it.
                   (1...35).contains(field) || (40...41).contains(field) || (50...64).contains(field)
               }) {
                inertNavigationLabels.insert(id)
            }
            var output: NexaPortableNode
            switch node.kind {
            case 1:
                guard !values.isEmpty,
                      node.childSlots.isEmpty,
                      node.functions.isEmpty else {
                    throw NexaPortableProgramDecodeError.unsupportedProgramShape("Text node payload")
                }
                if values.count > 1 {
                    // ABI 7 interpolated localized text: first constant is
                    // the localization key (template), followed by binding
                    // arguments substituted into its placeholders.
                    guard case .constant(let keyID) = values[0],
                          let keyConstant = constants[safe: Int(keyID)],
                          case .string(let key) = keyConstant else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "interpolated text requires a constant localization key"
                        )
                    }
                    let expectedBindings: [UInt32] = values.dropFirst().compactMap { argument in
                        switch argument {
                        case .binding(let bindingID): return bindingID
                        case let .extraction(bindingID, _, _, _): return bindingID
                        case let .extractionMode(bindingID, _, _, _): return bindingID
                        default: return nil
                        }
                    }
                    guard Set(expectedBindings).allSatisfy({ node.bindings.contains($0) }),
                          node.bindings.allSatisfy({ expectedBindings.contains($0) || dynamicBindingIDs.contains($0) }) else {
                        throw NexaPortableProgramDecodeError.invalidPayload
                    }
                    var textArguments: [NexaPortableTextArgument] = []
                    textArguments.reserveCapacity(values.count - 1)
                    for argument in values.dropFirst() {
                        switch argument {
                        case .constant(let constantID):
                            guard let value = constants[safe: Int(constantID)] else {
                                throw NexaPortableProgramDecodeError.invalidPayload
                            }
                            textArguments.append(.constant(try textValue(value)))
                        case .binding(let bindingID):
                            guard let direct = directBindings[bindingID],
                                  bindingsByID[bindingID]?.dependencies == [direct.stateID] else {
                                throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                            }
                            let key = NexaPortableBindingKey(nodeID: id, bindingID: bindingID)
                            stateBindings[direct.stateID, default: []].append(key)
                            initialBindings.append(NexaPortableBindingUpdate(key: key, value: direct.value))
                            textArguments.append(.binding(key, fallback: try textValue(direct.value)))
                        case let .extraction(bindingID, rowIndexed, path, fallback):
                            let (source, extracted) = try resolveExtraction(
                                bindingID: bindingID,
                                rowIndexed: rowIndexed,
                                path: path,
                                fallback: fallback,
                                nodeID: id
                            )
                            textArguments.append(.extraction(source, fallback: try textValue(extracted)))
                        case let .extractionMode(bindingID, mode, path, fallback):
                            let (source, extracted) = try resolveExtractionMode(
                                bindingID: bindingID,
                                mode: mode,
                                path: path,
                                fallback: fallback,
                                nodeID: id
                            )
                            textArguments.append(.extraction(source, fallback: try textValue(extracted)))
                        default:
                            throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                                "interpolated text arguments must be constants or bindings"
                            )
                        }
                    }
                    output = .text(id: id, value: .interpolated(key: key, arguments: textArguments))
                    break
                }
                switch values[0] {
                case .constant(let constantID):
                    guard node.bindings.allSatisfy({ dynamicBindingIDs.contains($0) }),
                          let value = constants[safe: Int(constantID)] else {
                        throw NexaPortableProgramDecodeError.invalidPayload
                    }
                    output = .text(id: id, value: .constant(try textValue(value)))
                case .binding(let bindingID):
                    guard node.bindings.contains(bindingID),
                          node.bindings.allSatisfy({ $0 == bindingID || dynamicBindingIDs.contains($0) }),
                          let direct = directBindings[bindingID],
                          bindingsByID[bindingID]?.dependencies == [direct.stateID] else {
                        throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                    }
                    let key = NexaPortableBindingKey(nodeID: id, bindingID: bindingID)
                    stateBindings[direct.stateID, default: []].append(key)
                    initialBindings.append(NexaPortableBindingUpdate(key: key, value: direct.value))
                    output = .text(id: id, value: .binding(key, fallback: try textValue(direct.value)))
                case let .extraction(bindingID, rowIndexed, path, fallback):
                    guard node.bindings.contains(bindingID),
                          node.bindings.allSatisfy({ $0 == bindingID || dynamicBindingIDs.contains($0) }) else {
                        throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                    }
                    let (source, extracted) = try resolveExtraction(
                        bindingID: bindingID,
                        rowIndexed: rowIndexed,
                        path: path,
                        fallback: fallback,
                        nodeID: id
                    )
                    output = .text(
                        id: id,
                        value: .extraction(source, fallback: try textValue(extracted))
                    )
                case let .extractionMode(bindingID, mode, path, fallback):
                    guard node.bindings.contains(bindingID),
                          node.bindings.allSatisfy({ $0 == bindingID || dynamicBindingIDs.contains($0) }) else {
                        throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                    }
                    let (source, extracted) = try resolveExtractionMode(
                        bindingID: bindingID,
                        mode: mode,
                        path: path,
                        fallback: fallback,
                        nodeID: id
                    )
                    output = .text(
                        id: id,
                        value: .extraction(source, fallback: try textValue(extracted))
                    )
                default:
                    throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                        "Text functions and typed values are not in the current native slice"
                    )
                }
            case 6:
                guard minimumRuntimeABI >= 4 else {
                    throw NexaPortableProgramDecodeError.unsupportedVersion
                }
                guard values.count == 3,
                      node.functions.isEmpty,
                      case .bool(let fill) = values[1],
                      case .constant(let descriptionConstantID) = values[2],
                      let descriptionValue = constants[safe: Int(descriptionConstantID)],
                      case .string(let description) = descriptionValue else {
                    throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                        "Image requires a source, fit flag, accessibility description, and no functions"
                    )
                }
                if case .constant(let resourceConstantID) = values[0],
                   let resourceValue = constants[safe: Int(resourceConstantID)],
                   case .string(let resourceKey) = resourceValue,
                   resourceKey.hasPrefix("resource-") {
                    guard node.childSlots.isEmpty,
                          node.bindings.allSatisfy({ dynamicBindingIDs.contains($0) }),
                          let resource = resourceKeys[resourceKey],
                          NexaPortableResourceDescriptor.imageMediaTypes.contains(resource.mediaType) else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "Image requires an ABI 4 packaged resource, fit flag, accessibility description, and no children or bindings"
                        )
                    }
                    output = .image(
                        id: id,
                        resourceKey: resourceKey,
                        byteLength: resource.byteLength,
                        sha256: resource.sha256,
                        fill: fill,
                        accessibilityDescription: description
                    )
                } else {
                    guard minimumRuntimeABI >= 12,
                          node.childSlots.count <= 1 else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "Remote Image requires ABI 12 and at most one placeholder child slot"
                        )
                    }
                    let remoteURL = try textArgument(values[0], nodeID: id)
                    if case let .constant(urlString) = remoteURL,
                       !urlString.hasPrefix("https://"),
                       !urlString.hasPrefix("file://") {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "Remote Image URL must use https:// or file://"
                        )
                    }
                    let placeholder: NexaPortableNode?
                    if let slot = childSlots.first {
                        guard slot.count == 1 else {
                            throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                                "Image placeholder slot must contain one node"
                            )
                        }
                        placeholder = slot[0]
                    } else {
                        placeholder = nil
                    }
                    output = .image(
                        id: id,
                        resourceKey: "",
                        byteLength: 0,
                        sha256: Data(),
                        fill: fill,
                        accessibilityDescription: description,
                        remoteURL: remoteURL,
                        placeholder: placeholder
                    )
                }
            case 2:
                guard values.count == 1,
                      node.childSlots.isEmpty,
                      node.functions.count == 1 else {
                    throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                        "Button requires one label and one action function"
                    )
                }
                let title: NexaPortableText
                switch values[0] {
                case .constant(let constantID):
                    guard node.bindings.allSatisfy({ dynamicBindingIDs.contains($0) }),
                          let value = constants[safe: Int(constantID)] else {
                        throw NexaPortableProgramDecodeError.invalidPayload
                    }
                    title = .constant(try textValue(value))
                case .binding(let bindingID):
                    guard node.bindings.contains(bindingID),
                          node.bindings.allSatisfy({ $0 == bindingID || dynamicBindingIDs.contains($0) }),
                          let direct = directBindings[bindingID],
                          bindingsByID[bindingID]?.dependencies == [direct.stateID] else {
                        throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                    }
                    let key = NexaPortableBindingKey(nodeID: id, bindingID: bindingID)
                    stateBindings[direct.stateID, default: []].append(key)
                    initialBindings.append(NexaPortableBindingUpdate(key: key, value: direct.value))
                    title = .binding(key, fallback: try textValue(direct.value))
                case let .extraction(bindingID, rowIndexed, path, fallback):
                    guard node.bindings.contains(bindingID),
                          node.bindings.allSatisfy({ $0 == bindingID || dynamicBindingIDs.contains($0) }) else {
                        throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                    }
                    let (source, extracted) = try resolveExtraction(
                        bindingID: bindingID,
                        rowIndexed: rowIndexed,
                        path: path,
                        fallback: fallback,
                        nodeID: id
                    )
                    guard case let .utf8(label) = extracted else {
                        throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                    }
                    title = .extraction(source, fallback: label)
                case let .extractionMode(bindingID, mode, path, fallback):
                    guard node.bindings.contains(bindingID),
                          node.bindings.allSatisfy({ $0 == bindingID || dynamicBindingIDs.contains($0) }) else {
                        throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                    }
                    let (source, extracted) = try resolveExtractionMode(
                        bindingID: bindingID,
                        mode: mode,
                        path: path,
                        fallback: fallback,
                        nodeID: id
                    )
                    guard case let .utf8(label) = extracted else {
                        throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                    }
                    title = .extraction(source, fallback: label)
                default:
                    throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                        "Button label must be a constant or direct state binding"
                    )
                }
                output = .button(id: id, title: title, functionID: node.functions[0])
            case 3, 4, 5:
                guard values.count == 1,
                      node.childSlots.count == 1,
                      node.bindings.allSatisfy({ dynamicBindingIDs.contains($0) }),
                      node.functions.isEmpty,
                      case .constant(let spacingIndex) = values[0],
                      let spacingConstant = constants[safe: Int(spacingIndex)],
                      case .f64(let spacing) = spacingConstant,
                      spacing.isFinite, spacing >= 0 else {
                    throw NexaPortableProgramDecodeError.unsupportedProgramShape("layout node payload")
                }
                let children = childSlots[0]
                switch node.kind {
                case 3: output = .column(id: id, spacing: CGFloat(spacing), children: children)
                case 4: output = .row(id: id, spacing: CGFloat(spacing), children: children)
                default:
                    guard spacing == 0 else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "Stack spacing is not represented by the native stack primitive"
                        )
                    }
                    output = .stack(id: id, children: children)
                }
            case 8:
                guard minimumRuntimeABI >= 2 else {
                    throw NexaPortableProgramDecodeError.unsupportedVersion
                }
                var values = values
                var fastListComponentRefToken: Int64? = nil
                var fastListOptions: NexaPortableFastListOptions? = nil
                if minimumRuntimeABI >= 14 {
                    if case let .constant(cid)? = values.last,
                       let constant = constants[safe: Int(cid)],
                       case let .i64(token) = constant {
                        fastListComponentRefToken = token
                        values.removeLast()
                    }
                    if values.count >= 2,
                       case .i64(16) = values[values.count - 2],
                       case let .constant(cid) = values[values.count - 1],
                       let constant = constants[safe: Int(cid)],
                       case let .string(rawOptions) = constant {
                        fastListOptions = NexaPortableFastListOptions.parse(rawOptions)
                        values.removeLast(2)
                    }
                }
                // ABI 8 collection plans: [collection extraction,
                // I64(12)] reuses the count path with a ListLength
                // extraction count; I64(13) (sections) carries the
                // header templates in child slot 0 and the single row
                // template in child slot 1. ABI 12: I64(14) is the
                // horizontal items plan; I64(15) is the horizontal
                // count plan ([count, I64(15)]), handled below.
                let horizontalCount: Bool = {
                    if values.count == 2, case .i64(15) = values[1] { return true }
                    return false
                }()
                if values.count == 2, case .i64(let abi8Tag) = values[1], abi8Tag != 15 {
                    guard minimumRuntimeABI >= 8 else {
                        throw NexaPortableProgramDecodeError.unsupportedVersion
                    }
                    if abi8Tag == 13 {
                        guard node.childSlots.count == 2,
                              childSlots.count == 2,
                              childSlots[1].count == 1,
                              node.functions.isEmpty,
                              case let .extraction(collectionBinding, _, collectionPath, _) = values[0] else {
                            throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                                "sectioned FastList requires one collection extraction, header templates, and one row template")
                        }
                        guard node.bindings.contains(collectionBinding),
                              node.bindings.allSatisfy({ $0 == collectionBinding || dynamicBindingIDs.contains($0) }) else {
                            throw NexaPortableProgramDecodeError.invalidBinding(collectionBinding)
                        }
                        let (countSource, extractedCount) = try resolveExtractionMode(
                            bindingID: collectionBinding,
                            mode: 0,
                            path: collectionPath + [.listLength],
                            fallback: nil,
                            nodeID: id,
                            allowCompositeFingerprint: true
                        )
                        guard case let .i32(sectionCount) = extractedCount,
                              (0...100_000).contains(sectionCount) else {
                            throw NexaPortableProgramDecodeError.invalidBinding(collectionBinding)
                        }
                        // The collection source walks to the
                        // list-of-lists value itself (the count source
                        // without its trailing listLength step); it
                        // shares the count source's binding key.
                        var collectionSteps = countSource.path
                        if collectionSteps.last == .listLength {
                            collectionSteps.removeLast()
                        }
                        let collectionSource = NexaPortableExtractionSource(
                            key: countSource.key,
                            stateID: countSource.stateID,
                            owner: countSource.owner,
                            fingerprint: countSource.fingerprint,
                            rowIndexed: countSource.rowIndexed,
                            path: collectionSteps,
                            fallbackValue: countSource.fallbackValue,
                            mode: 0
                        )
                        output = .virtualizedSections(
                            id: id,
                            sections: .extraction(countSource, fallback: Int(sectionCount)),
                            collection: collectionSource,
                            headerTemplates: childSlots[0],
                            rowTemplate: childSlots[1][0]
                        )
                        if let fastListOptions {
                            output = .styled(id: id, style: NexaPortableStyleSpec(fastListOptions: fastListOptions), child: output)
                        }
                        if let fastListComponentRefToken {
                            output = .componentRef(id: id, token: fastListComponentRefToken, child: output)
                        }
                        break
                    }
                    guard abi8Tag == 12 || abi8Tag == 14,
                          abi8Tag != 14 || minimumRuntimeABI >= 12,
                          node.childSlots.count == 1,
                          childSlots.count == 1,
                          childSlots[0].count == 1,
                          node.functions.isEmpty,
                          case let .extraction(collectionBinding, _, collectionPath, _) = values[0] else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "FastList items requires one collection extraction and one row template"
                        )
                    }
                    guard node.bindings.contains(collectionBinding),
                              node.bindings.allSatisfy({ $0 == collectionBinding || dynamicBindingIDs.contains($0) }) else {
                        throw NexaPortableProgramDecodeError.invalidBinding(collectionBinding)
                    }
                    let (countSource, extractedCount) = try resolveExtractionMode(
                        bindingID: collectionBinding,
                        mode: 0,
                        path: collectionPath + [.listLength],
                        fallback: nil,
                        nodeID: id,
                        allowCompositeFingerprint: true
                    )
                    guard case let .i32(itemCount) = extractedCount,
                          (0...100_000).contains(itemCount) else {
                        throw NexaPortableProgramDecodeError.invalidBinding(collectionBinding)
                    }
                    output = collectionRowWrapper(
                        id: id,
                        countSource: countSource,
                        child: .virtualizedCount(
                            id: id,
                            count: .extraction(countSource, fallback: Int(itemCount)),
                            rowTemplate: childSlots[0][0],
                            horizontal: abi8Tag == 14
                        )
                    )
                    if let fastListOptions {
                        output = .styled(id: id, style: NexaPortableStyleSpec(fastListOptions: fastListOptions), child: output)
                    }
                    if let fastListComponentRefToken {
                        output = .componentRef(id: id, token: fastListComponentRefToken, child: output)
                    }
                    break
                }
                if horizontalCount && minimumRuntimeABI < 12 {
                    throw NexaPortableProgramDecodeError.unsupportedVersion
                }
                guard values.count == 1 || horizontalCount,
                      node.childSlots.count == 1,
                      childSlots.count == 1,
                      childSlots[0].count == 1,
                      node.functions.isEmpty else {
                    throw NexaPortableProgramDecodeError.unsupportedProgramShape("FastList requires one count and one row template")
                }
                let count: NexaPortableCount
                switch values[0] {
                case .constant(let constantID):
                    guard node.bindings.allSatisfy({ dynamicBindingIDs.contains($0) }),
                          let value = constants[safe: Int(constantID)],
                          case .i32(let constantCount) = value,
                          (0...100_000).contains(constantCount) else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape("FastList count must be an I32 constant or direct I32 state binding")
                    }
                    count = .constant(Int(constantCount))
                case .binding(let bindingID):
                    guard node.bindings.contains(bindingID),
                          node.bindings.allSatisfy({ $0 == bindingID || dynamicBindingIDs.contains($0) }),
                          let direct = directBindings[bindingID],
                          bindingsByID[bindingID]?.dependencies == [direct.stateID],
                          case .i32(let boundCount) = direct.value else {
                        throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                    }
                    guard (0...100_000).contains(boundCount) else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape("FastList count must be between zero and 100000")
                    }
                    let key = NexaPortableBindingKey(nodeID: id, bindingID: bindingID)
                    stateBindings[direct.stateID, default: []].append(key)
                    initialBindings.append(NexaPortableBindingUpdate(key: key, value: direct.value))
                    count = .binding(key, fallback: Int(boundCount))
                case let .extraction(bindingID, rowIndexed, path, fallback):
                    guard node.bindings.contains(bindingID),
                          node.bindings.allSatisfy({ $0 == bindingID || dynamicBindingIDs.contains($0) }) else {
                        throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                    }
                    let (source, extracted) = try resolveExtraction(
                        bindingID: bindingID,
                        rowIndexed: rowIndexed,
                        path: path,
                        fallback: fallback,
                        nodeID: id
                    )
                    guard case let .i32(extractedCount) = extracted,
                          (0...100_000).contains(extractedCount) else {
                        throw NexaPortableProgramDecodeError.invalidBinding(bindingID)
                    }
                    count = .extraction(source, fallback: Int(extractedCount))
                default:
                    throw NexaPortableProgramDecodeError.unsupportedProgramShape("FastList count must be an I32 constant or direct I32 state binding")
                }
                guard let rowTemplate = childSlots[0].first else {
                    throw NexaPortableProgramDecodeError.unsupportedProgramShape("FastList requires one row template")
                }
                output = .virtualizedCount(id: id, count: count, rowTemplate: rowTemplate, horizontal: horizontalCount)
                if let fastListOptions {
                    output = .styled(id: id, style: NexaPortableStyleSpec(fastListOptions: fastListOptions), child: output)
                }
                if let fastListComponentRefToken {
                    output = .componentRef(id: id, token: fastListComponentRefToken, child: output)
                }
            case 9:
                guard minimumRuntimeABI >= 2 else {
                    throw NexaPortableProgramDecodeError.unsupportedVersion
                }
                guard (1...37).contains(values.count),
                      node.childSlots.count == 1,
                      childSlots.count == 1,
                      childSlots[0].count == 1,
                      node.functions.isEmpty,
                      case .i64(let rawDestination) = values[0],
                      let destination = UInt32(exactly: rawDestination),
                      templateIDs.contains(destination) else {
                    throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                        "NavigationLink requires one valid I64 screen destination and one label root")
                }
                if minimumRuntimeABI >= 13, !inertNavigationLabels.contains(node.childSlots[0][0]) {
                    throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                        "NavigationLink label must be an inert text, layout, or image subtree")
                }
                let label = childSlots[0][0]
                switch label {
                case let .text(_, title):
                    output = .navigate(id: id, title: title, destination: UInt64(destination))
                case _ where minimumRuntimeABI >= 13:
                    guard values.count == 1 else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "Rich NavigationLink labels do not support destination arguments")
                    }
                    output = .navigateLabel(id: id, label: label, destination: UInt64(destination))
                case let .styled(_, _, child):
                    // Previous hosts accepted styled Text but rendered its title only.
                    guard case let .text(_, title) = child else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "NavigationLink requires a Text label below ABI 13")
                    }
                    output = .navigate(id: id, title: title, destination: UInt64(destination))
                default:
                    throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                        "NavigationLink requires a Text label below ABI 13")
                }
                if values.count > 1 {
                    // ABI 8 navigation arguments (values[1...] in
                    // destination-parameter order) ride the styled
                    // wrapper as recognition fields 220+index; the host
                    // session resolves them into parameter slots.
                    var navSpec = NexaPortableStyleSpec()
                    var navFields: [NexaPortableStyleFieldValue] = []
                    for (offset, argument) in values[1...].enumerated() {
                        let source = try resolveValueSource(argument, nodeID: id)
                        navFields.append(NexaPortableStyleFieldValue(
                            field: UInt8(220 + offset), source: source))
                    }
                    navSpec.dynamicFields = navFields
                    output = .styled(id: id, style: navSpec, child: output)
                }
            case 255:
                // ABI 8 `Other` shapes (see NexaPortableNode.branch docs):
                // conditional templates, ForEach (tag 10), plugin
                // adapters (tag 11), and lifecycle markers (tags 20...27).
                if values.isEmpty {
                    guard node.childSlots.count == 1 else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "Other wrapper requires one child slot")
                    }
                    output = .stack(id: id, children: childSlots[0])
                    break
                }
                let abi8Tags: [Int64] = values.compactMap { argument in
                    if case .i64(let tag) = argument { return tag }
                    return nil
                }
                // ABI 12 screen presentation markers (tags 28/29):
                // extracted into `presentation`; the marker renders as
                // an empty stack.
                if let first = abi8Tags.first, first == 28 {
                    guard minimumRuntimeABI >= 12, values.count == 5, node.functions.isEmpty else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "status bar marker requires [28, style, hidden, background, navigation background]")
                    }
                    guard case .i64(let style) = values[1],
                          case .bool(let hidden) = values[2] else {
                        throw NexaPortableProgramDecodeError.invalidPayload
                    }
                    func colorText(_ value: NodeValue) throws -> String? {
                        guard case .constant(let constantID) = value,
                              let constant = constants[safe: Int(constantID)] else {
                            throw NexaPortableProgramDecodeError.invalidPayload
                        }
                        let text = try textValue(constant)
                        return text.isEmpty ? nil : text
                    }
                    presentation.statusBarStyle = Int(style)
                    presentation.statusBarHidden = hidden
                    presentation.statusBarBackground = try colorText(values[3])
                    presentation.statusBarNavigationBackground = try colorText(values[4])
                    built[id] = .stack(id: id, children: [])
                    continue
                }
                if let first = abi8Tags.first, first == 29 {
                    guard minimumRuntimeABI >= 12,
                          values.count == 10 || values.count == 12,
                          node.functions.count <= 1,
                          childSlots.isEmpty || childSlots.count == 3 else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "navigation title marker requires [29, mask, fields...]"
                        )
                    }
                    guard case .i64(let mask) = values[1],
                          case .bool(let hidesBack) = values[5],
                          case .i64(let mode) = values[8],
                          case .i64(let alignment) = values[9] else {
                        throw NexaPortableProgramDecodeError.invalidPayload
                    }
                    if mask & 1 != 0 {
                        presentation.navigationTitle = try textArgument(values[2], nodeID: id)
                    }
                    if mask & 2 != 0 {
                        presentation.navigationSubtitle = try textArgument(values[3], nodeID: id)
                    }
                    if mask & 8 != 0 {
                        presentation.navigationBackTitle = try textArgument(values[4], nodeID: id)
                    }
                    if mask & 32 != 0 { presentation.hidesBackButton = hidesBack }
                    if mask & 64 != 0 {
                        presentation.navigationBackground = try textArgument(values[6], nodeID: id)
                    }
                    if mask & 128 != 0 {
                        presentation.navigationTint = try textArgument(values[7], nodeID: id)
                    }
                    if mask & 256 != 0 { presentation.titleDisplayLarge = mode == 1 }
                    if mask & 512 != 0 { presentation.titleLeadingAligned = alignment == 1 }
                    if mask & 1024 != 0 {
                        guard values.count == 12, let setterID = node.functions.first else {
                            throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                                "searchable navigation title requires search text argument and setter function"
                            )
                        }
                        presentation.searchQuery = try textArgument(values[10], nodeID: id)
                        presentation.searchQuerySetterFunctionID = setterID
                    }
                    if mask & 2048 != 0 {
                        guard values.count == 12 else {
                            throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                                "search prompt requires 12-argument navigation title marker"
                            )
                        }
                        presentation.searchPrompt = try textArgument(values[11], nodeID: id)
                    }
                    if childSlots.count == 3 {
                        presentation.customTitleContent = childSlots[0]
                        presentation.leadingToolbarItems = childSlots[1]
                        presentation.trailingToolbarItems = childSlots[2]
                    }
                    built[id] = .stack(id: id, children: [])
                    continue
                }
                if let first = abi8Tags.first, first == 30 {
                    guard minimumRuntimeABI >= 12,
                          values.count == 2,
                          node.functions.isEmpty,
                          childSlots.count == 1,
                          !childSlots[0].isEmpty else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "ComponentRef wrapper requires [30, token] and one child slot"
                        )
                    }
                    let token: Int64
                    switch values[1] {
                    case let .i64(value):
                        token = value
                    case let .constant(constantID):
                        guard let constant = constants[safe: Int(constantID)],
                              case let .i64(value) = constant else {
                            throw NexaPortableProgramDecodeError.invalidPayload
                        }
                        token = value
                    default:
                        throw NexaPortableProgramDecodeError.invalidPayload
                    }
                    let child: NexaPortableNode = childSlots[0].count == 1
                        ? childSlots[0][0]
                        : .stack(id: id, children: childSlots[0])
                    built[id] = .componentRef(id: id, token: token, child: child)
                    continue
                }
                if let first = abi8Tags.first, first == 31 {
                    guard minimumRuntimeABI >= 12,
                          values.count == 4,
                          node.childSlots.isEmpty,
                          node.functions.count == 1,
                          let functionID = node.functions.first,
                          case .constant(let idConst) = values[1],
                          case .i64(let intervalMinutes) = values[2],
                          case .constant(let nameConst) = values[3],
                          let idVal = constants[safe: Int(idConst)],
                          let nameVal = constants[safe: Int(nameConst)],
                          case .string(let identifier) = idVal,
                          case .string(let taskName) = nameVal else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "background task marker requires [31, identifier, intervalMinutes, name] and one function"
                        )
                    }
                    presentation.backgroundTasks.append(NexaPortableBackgroundTask(
                        name: taskName,
                        identifier: identifier,
                        intervalMinutes: intervalMinutes,
                        functionID: functionID
                    ))
                    built[id] = .stack(id: id, children: [])
                    continue
                }
                if values.count == 2, abi8Tags.contains(10) {
                    guard minimumRuntimeABI >= 8,
                          values.count == 2,
                          node.childSlots.count == 1,
                          node.functions.isEmpty,
                          case let .extraction(collectionBinding, _, collectionPath, _) = values[0] else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "ForEach requires one collection extraction")
                    }
                    guard node.bindings.contains(collectionBinding),
                              node.bindings.allSatisfy({ $0 == collectionBinding || dynamicBindingIDs.contains($0) }) else {
                        throw NexaPortableProgramDecodeError.invalidBinding(collectionBinding)
                    }
                    let (countSource, extractedCount) = try resolveExtractionMode(
                        bindingID: collectionBinding,
                        mode: 0,
                        path: collectionPath + [.listLength],
                        fallback: nil,
                        nodeID: id,
                        allowCompositeFingerprint: true
                    )
                    guard case let .i32(itemCount) = extractedCount,
                          (0...100_000).contains(itemCount) else {
                        throw NexaPortableProgramDecodeError.invalidBinding(collectionBinding)
                    }
                    let rows = childSlots[0]
                    let rowTemplate: NexaPortableNode = rows.count == 1
                        ? rows[0]
                        : .stack(id: syntheticChildID(id, 10), children: rows)
                    output = collectionRowWrapper(
                        id: id,
                        countSource: countSource,
                        child: .virtualizedCount(
                            id: id,
                            count: .extraction(countSource, fallback: Int(itemCount)),
                            rowTemplate: rowTemplate,
                            horizontal: false
                        )
                    )
                    break
                }
                if abi8Tags.contains(11) {
                    guard minimumRuntimeABI >= 8,
                          (2...48).contains(values.count), node.functions.count <= 9,
                          case .constant(let adapterIndex) = values[0],
                          case .i64(11) = values[1],
                          let adapterConstant = constants[safe: Int(adapterIndex)],
                          case .string(let adapterID) = adapterConstant,
                          node.childSlots.count == 1 else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "plugin adapter requires [adapter id, tag 11, arguments...]")
                    }
                    var pluginSpec = NexaPortableStyleSpec()
                    var pluginFields: [NexaPortableStyleFieldValue] = [
                        NexaPortableStyleFieldValue(
                            field: 200, source: .constant(.utf8(adapterID)))
                    ]
                    for (offset, functionID) in node.functions.enumerated() {
                        pluginFields.append(NexaPortableStyleFieldValue(
                            field: UInt8(201 + offset), source: .constant(.i64(Int64(functionID)))))
                    }
                    for (offset, argument) in values[2...].enumerated() {
                        let source = try resolveValueSource(argument, nodeID: id)
                        pluginFields.append(NexaPortableStyleFieldValue(
                            field: UInt8(210 + offset), source: source))
                    }
                    pluginSpec.dynamicFields = pluginFields
                    output = .styled(
                        id: id,
                        style: pluginSpec,
                        child: .stack(id: syntheticChildID(id, 11), children: childSlots[0])
                    )
                    break
                }
                if let lifecycleTag = abi8Tags.first(where: { (20...27).contains($0) }) {
                    guard minimumRuntimeABI >= 8, node.functions.count == 1 else {
                        throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                            "lifecycle marker requires one hook function")
                    }
                    let functionID = node.functions[0]
                    let child: NexaPortableNode = childSlots.first?.first
                        ?? .stack(id: syntheticChildID(id, 20), children: [])
                    output = .branch(
                        id: id,
                        source: .constant(.i64((lifecycleTag << 32) | Int64(functionID))),
                        child: child
                    )
                    break
                }
                if values.count == 1, childSlots.count == 2 {
                    // If-node: Bool condition selects then/else stacks.
                    let condition = try resolveValueSource(values[0], nodeID: id)
                    output = .branch(
                        id: id,
                        source: condition,
                        child: .stack(id: syntheticChildID(id, 30), children: [
                            .stack(id: syntheticChildID(id, 31), children: childSlots[0]),
                            .stack(id: syntheticChildID(id, 32), children: childSlots[1]),
                        ])
                    )
                    break
                }
                // When-node: [selector, case values...] with one slot
                // per case plus the else slot last.
                guard values.count >= 2, childSlots.count == values.count else {
                    throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                        "conditional Other requires a condition or selector with matching case slots")
                }
                let selector = try resolveValueSource(values[0], nodeID: id)
                var caseSources: [NexaPortableValueSource] = []
                for caseValue in values[1...] {
                    caseSources.append(try resolveValueSource(caseValue, nodeID: id))
                }
                var branchStacks: [NexaPortableNode] = []
                for (offset, slot) in childSlots.enumerated() {
                    branchStacks.append(.stack(
                        id: syntheticChildID(id, UInt64(40 + offset)), children: slot))
                }
                output = .branch(
                    id: id,
                    source: .choice(selector: selector, cases: caseSources),
                    child: .stack(id: syntheticChildID(id, 33), children: branchStacks)
                )
            default:
                throw NexaPortableProgramDecodeError.unsupportedNodeKind(node.kind)
            }
            if styleSplit.style != nil || !styleSplit.dynamicFields.isEmpty {
                var spec = styleSplit.style ?? NexaPortableStyleSpec()
                if !styleSplit.dynamicFields.isEmpty {
                    var resolvedFields: [NexaPortableStyleFieldValue] = []
                    resolvedFields.reserveCapacity(styleSplit.dynamicFields.count)
                    for (field, fieldValue) in styleSplit.dynamicFields {
                        // Recognition payloads (plugin/navigation) use
                        // constant sources; visual dynamic fields use
                        // full value sources resolved here.
                        let source = try resolveValueSource(fieldValue, nodeID: id)
                        resolvedFields.append(NexaPortableStyleFieldValue(field: field, source: source))
                    }
                    spec.dynamicFields = resolvedFields
                }
                output = .styled(id: id, style: spec, child: output)
            }
            built[id] = output
        }
        let roots = try template.roots.map { root -> NexaPortableNode in
            guard let node = built[root] else { throw NexaPortableProgramDecodeError.invalidRenderGraph }
            return node
        }
        return BuiltTree(
            roots: roots,
            initialBindings: initialBindings,
            stateBindings: stateBindings,
            presentation: presentation
        )
    }

    private static func textValue(_ value: Constant) throws -> String {
        switch value {
        case .string(let value): return value
        case .bool(let value): return value ? "true" : "false"
        case .i32(let value): return String(value)
        case .i64(let value): return String(value)
        case .f64(let value):
            guard value.isFinite else { throw NexaPortableProgramDecodeError.invalidPayload }
            return String(value)
        case .bytes:
            throw NexaPortableProgramDecodeError.unsupportedProgramShape("byte values cannot render as Text")
        case .record, .enumValue, .list, .optional:
            throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                "aggregate constants cannot render as Text"
            )
        case .style:
            throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                "style constants cannot render as Text"
            )
        }
    }

    private static func textValue(_ value: NexaPortableBindingValue) throws -> String {
        switch value {
        case .null: throw NexaPortableProgramDecodeError.unsupportedProgramShape("null state cannot render as Text")
        case .bool(let value): return value ? "true" : "false"
        case .i32(let value): return String(value)
        case .i64(let value): return String(value)
        case .f32(let value):
            guard value.isFinite else { throw NexaPortableProgramDecodeError.invalidPayload }
            return String(value)
        case .f64(let value):
            guard value.isFinite else { throw NexaPortableProgramDecodeError.invalidPayload }
            return String(value)
        case .utf8(let value): return value
        case .bytes:
            throw NexaPortableProgramDecodeError.unsupportedProgramShape("byte values cannot render as Text")
        case .composite:
            throw NexaPortableProgramDecodeError.unsupportedProgramShape(
                "composite state cannot render as Text yet"
            )
        }
    }

    private static func syntheticNodeID(_ templateID: UInt32) -> UInt64 {
        0xFFFF_FFFF_0000_0000 | UInt64(templateID)
    }
}

private struct Reader {
    private let bytes: [UInt8]
    private(set) var offset = 0

    init(_ data: Data) {
        bytes = Array(data)
    }

    var remaining: Int {
        offset >= 0 && offset <= bytes.count ? bytes.count - offset : 0
    }

    mutating func readBytes(count: Int) throws -> [UInt8] {
        guard count >= 0, offset >= 0, offset <= bytes.count,
              count <= bytes.count - offset else {
            throw NexaPortableProgramDecodeError.invalidPayload
        }
        let end = offset + count
        defer { offset = end }
        return Array(bytes[offset..<end])
    }

    private mutating func integer<T: FixedWidthInteger>(_ type: T.Type) throws -> T {
        guard bytes.count - offset >= MemoryLayout<T>.size else { throw NexaPortableProgramDecodeError.invalidPayload }
        defer { offset += MemoryLayout<T>.size }
        return bytes.withUnsafeBytes { T(littleEndian: $0.loadUnaligned(fromByteOffset: offset, as: type)) }
    }

    mutating func readUInt8() throws -> UInt8 { try integer(UInt8.self) }
    mutating func readUInt16() throws -> UInt16 { try integer(UInt16.self) }
    mutating func readUInt32() throws -> UInt32 { try integer(UInt32.self) }
    mutating func readUInt64() throws -> UInt64 { try integer(UInt64.self) }

    mutating func readInt32() throws -> Int32 { Int32(bitPattern: try readUInt32()) }
    mutating func readInt64() throws -> Int64 { Int64(bitPattern: try readUInt64()) }
    mutating func readDouble() throws -> Double { Double(bitPattern: try readUInt64()) }

    mutating func readCount(maximum: Int) throws -> Int {
        let count = try readUInt32()
        guard count <= maximum else { throw NexaPortableProgramDecodeError.invalidPayload }
        return Int(count)
    }

    mutating func readIntegerOffset() throws -> Int {
        guard let value = Int(exactly: try readUInt64()) else {
            throw NexaPortableProgramDecodeError.invalidSection
        }
        return value
    }

    mutating func readLengthPrefixedBytes(maximum: Int) throws -> [UInt8] {
        let count = try readCount(maximum: maximum)
        return try readBytes(count: count)
    }

    mutating func readString(maximum: Int) throws -> String {
        let data = Data(try readLengthPrefixedBytes(maximum: maximum))
        guard let value = String(data: data, encoding: .utf8) else {
            throw NexaPortableProgramDecodeError.invalidPayload
        }
        return value
    }

    mutating func finish() throws {
        guard offset == bytes.count else { throw NexaPortableProgramDecodeError.invalidPayload }
    }
}

private extension Array {
    subscript(safe index: Int) -> Element? {
        indices.contains(index) ? self[index] : nil
    }
}
