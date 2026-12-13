import Foundation
import CoreFoundation

__NEXA_DEV_IDENTITY_SCHEMA_SWIFT__

/// A retained immutable Dev IR module. Delta application copies only the
/// declarations and module sections that changed.
struct NexaDevProgramBase: @unchecked Sendable {
    let revision: String
    let module: NexaDevValue
    let nativeModule: [String: Any]
}

struct NexaDevProgramSnapshot: @unchecked Sendable {
    let revision: String
    let module: NexaDevValue
    let identities: [NexaDevStableIdentity]
    let nativeModule: [String: Any]
    let expressionPrograms: [String: NexaDevExpressionProgram]
    let translations: [String: [String: NexaDevValue]]
    let fontAssets: [String: [UInt8]]
}

__NEXA_DEV_DECLARATION_SCHEMA_SWIFT__

struct NexaDevDeclarationID: Hashable {
    let kind: NexaDevDeclarationKind
    let name: String
}

struct NexaDevDeclarationReplacement {
    let id: NexaDevDeclarationID
    let declaration: NexaDevDeclaration
}

__NEXA_DEV_DECLARATION_VALUES_SWIFT__

struct NexaDevDeclarationOrdering {
    let kind: NexaDevDeclarationKind
    let names: [String]
}

enum NexaDevResourceKind: String, Hashable {
    case translation
    case fontAsset = "font_asset"
}

struct NexaDevResourceID: Hashable {
    let kind: NexaDevResourceKind
    let namespace: String
    let name: String

    var key: String { "\(kind.rawValue)\u{0}\(namespace)\u{0}\(name)" }
}

enum NexaDevResourceValue {
    case translation(NexaDevValue)
    case fontAsset([UInt8])
}

struct NexaDevResourceReplacement {
    let id: NexaDevResourceID
    let value: NexaDevResourceValue
}

__NEXA_DEV_MODULE_UPDATE_SCHEMA_SWIFT__
__NEXA_DEV_MODULE_UPDATE_VALUES_SWIFT__

struct NexaDevPreparedUpdate: @unchecked Sendable {
    let baseRevision: String
    let revision: String
    let module: NexaDevValue
    let nativeModule: [String: Any]
    let replacements: [NexaDevDeclarationReplacement]
    let removals: [NexaDevDeclarationID]
    let orderings: [NexaDevDeclarationOrdering]
    let moduleUpdates: [NexaDevModuleUpdate]
    let screenDeclarations: [String: [String: Any]]
    let expressionPrograms: [String: NexaDevExpressionProgram]
    let functionDeclarations: [String: [String: Any]]
    let resourceReplacements: [NexaDevResourceReplacement]
    let resourceRemovals: [NexaDevResourceID]
    let functionBodies: [String: NexaDevFunctionBody]
    let functionPrograms: [String: NexaDevFunctionProgram]
    let identities: [NexaDevStableIdentity]?
    let startedAt: UInt64
}

/// Program records are decoded and candidate patches are built before returning to the UI actor.
enum NexaDevProgramFrame {
    case snapshot(NexaDevProgramSnapshot)
    case delta(NexaDevPreparedUpdate)
    case snapshotRequired
    case incompatibleFormat(Int?)

    @concurrent
    static func decode(_ data: Data, base: NexaDevProgramBase?) async -> sending NexaDevProgramFrame? {
        let startedAt = DispatchTime.now().uptimeNanoseconds
        let frame: NexaDevProgramFrame? = data.withUnsafeBytes { (bytes: UnsafeRawBufferPointer) -> NexaDevProgramFrame? in
            var reader = NexaDevMessagePackReader(bytes: bytes)
            guard let kind = reader.byte(),
                  let payload = reader.value(depth: 0)?.objectValue,
                  reader.isAtEnd else { return nil }
            let format = payload[NexaDevKeys.protocolVersion]?.integerValue
            guard format == NexaDevSchema.devIRFormatVersion else { return .incompatibleFormat(format) }
            guard let revision = payload[NexaDevKeys.revision]?.stringValue, !revision.isEmpty else { return nil }
            switch kind {
            case __NEXA_WIRE_SNAPSHOT__:
                guard let module = payload[NexaDevKeys.module], case .object = module,
                      let identities = decodeIdentities(payload[NexaDevKeys.identities]) else { return nil }
                guard let translations = decodeTranslations(payload["translations"]),
                      let fontAssets = decodeFontAssets(payload[NexaDevKeys.fontAssets]) else { return nil }
                guard let nativeModule = module.wireValue as? [String: Any] else { return nil }
                let expressionPrograms = compileSourceLocatedExpressions([nativeModule])
                return .snapshot(NexaDevProgramSnapshot(
                    revision: revision,
                    module: module,
                    identities: identities,
                    nativeModule: nativeModule,
                    expressionPrograms: expressionPrograms,
                    translations: translations,
                    fontAssets: fontAssets
                ))
            case __NEXA_WIRE_DELTA__:
                guard let base, let baseRevision = payload[NexaDevKeys.baseRevision]?.stringValue,
                      base.revision == baseRevision,
                      let replacements = decodeReplacements(payload[NexaDevKeys.replacements]),
                      let removals = decodeDeclarationIDs(payload[NexaDevKeys.removals]),
                      let orderings = decodeOrderings(payload[NexaDevKeys.orderings]),
                      let moduleUpdates = decodeModuleUpdates(payload[NexaDevKeys.moduleUpdates]),
                      let resourceReplacements = decodeResourceReplacements(payload[NexaDevKeys.resourceReplacements]),
                      let resourceRemovals = decodeResourceIDs(payload[NexaDevKeys.resourceRemovals]),
                      let functionBodies = NexaDevFunctionBody.decode(payload[NexaDevKeys.functionBodies])
                else { return .snapshotRequired }
                let identities: [NexaDevStableIdentity]?
                if payload[NexaDevKeys.identities] != nil {
                    guard let decoded = decodeIdentities(payload[NexaDevKeys.identities]) else { return .snapshotRequired }
                    identities = decoded
                } else {
                    identities = nil
                }
                guard !replacements.isEmpty || !removals.isEmpty || !orderings.isEmpty
                        || !moduleUpdates.isEmpty || !functionBodies.isEmpty
                        || !resourceReplacements.isEmpty || !resourceRemovals.isEmpty
                        || identities != nil else {
                    return .snapshotRequired
                }
                var candidate = base.module
                guard case .object = candidate else { return .snapshotRequired }
                if !apply(
                    replacements: replacements,
                    removals: removals,
                    orderings: orderings,
                    moduleUpdates: moduleUpdates,
                    resourceReplacements: resourceReplacements,
                    resourceRemovals: resourceRemovals,
                    hasFunctionBodyChanges: !functionBodies.isEmpty,
                    to: &candidate
                ) {
                    return .snapshotRequired
                }
                guard apply(functionBodies, to: &candidate) else { return .snapshotRequired }
                var screenDeclarations: [String: [String: Any]] = [:]
                var functionDeclarations: [String: [String: Any]] = [:]
                guard let nativeModule = applyNativeDelta(
                    base: base.nativeModule,
                    replacements: replacements,
                    removals: removals,
                    orderings: orderings,
                    moduleUpdates: moduleUpdates,
                    functionBodies: functionBodies,
                    screenDeclarations: &screenDeclarations,
                    functionDeclarations: &functionDeclarations
                ) else { return .snapshotRequired }
                let functionBodiesOnly = !functionBodies.isEmpty && replacements.isEmpty && removals.isEmpty
                    && orderings.isEmpty && moduleUpdates.isEmpty
                let screenScopedUpdate = !replacements.isEmpty && removals.isEmpty && orderings.isEmpty
                    && moduleUpdates.isEmpty
                    && replacements.allSatisfy { $0.id.kind == .screen }
                let noProgramChanges = replacements.isEmpty && removals.isEmpty && orderings.isEmpty
                    && moduleUpdates.isEmpty && functionBodies.isEmpty
                let expressionPrograms: [String: NexaDevExpressionProgram]
                if screenScopedUpdate {
                    expressionPrograms = compileSourceLocatedExpressions(Array(screenDeclarations.values))
                } else if functionBodiesOnly || noProgramChanges {
                    expressionPrograms = [:]
                } else {
                    expressionPrograms = compileSourceLocatedExpressions([nativeModule])
                }
                var functionPrograms: [String: NexaDevFunctionProgram] = [:]
                functionPrograms.reserveCapacity(functionDeclarations.count)
                for (name, declaration) in functionDeclarations {
                    if let program = NexaDevFunctionProgram.compile(
                        declaration,
                        typedBody: functionBodies[name]
                    ) {
                        functionPrograms[name] = program
                    }
                }
                return .delta(NexaDevPreparedUpdate(
                    baseRevision: baseRevision,
                    revision: revision,
                    module: candidate,
                    nativeModule: nativeModule,
                    replacements: replacements,
                    removals: removals,
                    orderings: orderings,
                    moduleUpdates: moduleUpdates,
                    screenDeclarations: screenDeclarations,
                    expressionPrograms: expressionPrograms,
                    functionDeclarations: functionDeclarations,
                    functionPrograms: functionPrograms,
                    resourceReplacements: resourceReplacements,
                    resourceRemovals: resourceRemovals,
                    functionBodies: functionBodies,
                    identities: identities,
                    startedAt: startedAt
                ))
            default: return nil
            }
        }
        return frame
    }

    private static func decodeIdentities(_ raw: NexaDevValue?) -> [NexaDevStableIdentity]? {
        guard let values = raw?.arrayValue else { return nil }
        var result: [NexaDevStableIdentity] = []
        result.reserveCapacity(values.count)
        var ids = Set<String>()
        for value in values {
            guard let identity = NexaDevStableIdentity.decode(value), ids.insert(identity.id).inserted else {
                return nil
            }
            result.append(identity)
        }
        return result
    }

    /// Compile source-located expressions before dispatching a snapshot or
    /// changed screen to the main actor. Render-time lookups can then reuse
    /// immutable programs instead of compiling on their first frame.
    private static func compileSourceLocatedExpressions(
        _ roots: [Any]
    ) -> [String: NexaDevExpressionProgram] {
        var programs: [String: NexaDevExpressionProgram] = [:]
        var pending = roots
        while let value = pending.popLast() {
            if let fields = value as? [String: Any] {
                if fields.count == 1,
                   let (variant, payload) = fields.first,
                   variant == NexaDevExprKind.located,
                   let located = payload as? [String: Any],
                   let sourceFile = located["source_file"] as? String,
                   let span = located["source_span"] as? [String: Any],
                   let start = (span["start"] as? NSNumber)?.intValue,
                   let end = (span["end"] as? NSNumber)?.intValue,
                   let program = NexaDevExpressionProgram.compile(fields) {
                    programs["__nexa_source_expr:\(sourceFile):\(start):\(end)"] = program
                }
                pending.append(contentsOf: fields.values)
            } else if let values = value as? [Any] {
                pending.append(contentsOf: values)
            }
        }
        return programs
    }

    private static func decodeReplacements(_ raw: NexaDevValue?) -> [NexaDevDeclarationReplacement]? {
        guard let raw else { return [] }
        guard let records = raw.arrayValue else { return nil }
        var result: [NexaDevDeclarationReplacement] = []
        result.reserveCapacity(records.count)
        var seen = Set<NexaDevDeclarationID>()
        for value in records {
            guard let record = value.objectValue,
                  record.count == 2,
                  let idValue = record["id"]?.objectValue,
                  let id = decodeDeclarationID(idValue),
                  let declaration = record["declaration"]?.objectValue,
                  declaration.count == 2,
                  declaration["kind"]?.stringValue == id.kind.rawValue,
                  let value = declaration["value"],
                  let typedDeclaration = NexaDevDeclaration.decode(kind: id.kind, value: value),
                  seen.insert(id).inserted
            else { return nil }
            result.append(NexaDevDeclarationReplacement(id: id, declaration: typedDeclaration))
        }
        return result
    }

    private static func decodeDeclarationIDs(_ raw: NexaDevValue?) -> [NexaDevDeclarationID]? {
        guard let raw else { return [] }
        guard let records = raw.arrayValue else { return nil }
        var result: [NexaDevDeclarationID] = []
        result.reserveCapacity(records.count)
        var seen = Set<NexaDevDeclarationID>()
        for record in records {
            guard let fields = record.objectValue,
                  let id = decodeDeclarationID(fields),
                  id.kind != .appBody,
                  seen.insert(id).inserted else { return nil }
            result.append(id)
        }
        return result
    }

    private static func decodeDeclarationID(_ record: [String: NexaDevValue]) -> NexaDevDeclarationID? {
        guard let kind = record["kind"]?.stringValue.flatMap(NexaDevDeclarationKind.init(rawValue:)),
              let name = record["name"]?.stringValue,
              !name.isEmpty,
              kind != .appBody || name == "app"
        else { return nil }
        return NexaDevDeclarationID(kind: kind, name: name)
    }

    private static func decodeOrderings(_ raw: NexaDevValue?) -> [NexaDevDeclarationOrdering]? {
        guard let raw else { return [] }
        guard let records = raw.arrayValue else { return nil }
        var result: [NexaDevDeclarationOrdering] = []
        result.reserveCapacity(records.count)
        var seen = Set<NexaDevDeclarationKind>()
        for record in records {
            guard let fields = record.objectValue,
                  let kind = fields["kind"]?.stringValue.flatMap(NexaDevDeclarationKind.init(rawValue:)),
                  kind != .appBody,
                  seen.insert(kind).inserted,
                  let names = fields["names"]?.arrayValue?.compactMap(\.stringValue),
                  fields["names"]?.arrayValue?.count == names.count,
                  names.allSatisfy({ !$0.isEmpty }),
                  Set(names).count == names.count
            else { return nil }
            result.append(NexaDevDeclarationOrdering(kind: kind, names: names))
        }
        return result
    }

    private static func decodeModuleUpdates(_ raw: NexaDevValue?) -> [NexaDevModuleUpdate]? {
        guard let raw else { return [] }
        guard let records = raw.arrayValue else { return nil }
        var result: [NexaDevModuleUpdate] = []
        result.reserveCapacity(records.count)
        var seen = Set<NexaDevModuleUpdateKind>()
        for record in records {
            guard let fields = record.objectValue,
                  fields.count == 2,
                  let kind = fields["kind"]?.stringValue.flatMap(NexaDevModuleUpdateKind.init(rawValue:)),
                  let value = fields["value"],
                  seen.insert(kind).inserted,
                  let update = NexaDevModuleUpdate.decode(kind: kind, value: value)
            else { return nil }
            result.append(update)
        }
        return result
    }

    private static func decodeResourceReplacements(_ raw: NexaDevValue?) -> [NexaDevResourceReplacement]? {
        guard let raw else { return [] }
        guard let records = raw.arrayValue else { return nil }
        var result: [NexaDevResourceReplacement] = []
        result.reserveCapacity(records.count)
        for record in records {
            guard let fields = record.objectValue,
                  fields.count == 2,
                  let idRecord = fields["id"]?.objectValue,
                  let id = decodeResourceID(idRecord),
                  let valueRecord = fields["value"]?.objectValue,
                  valueRecord.count == 2,
                  valueRecord["kind"]?.stringValue == id.kind.rawValue,
                  let value = valueRecord["value"]
            else { return nil }
            switch id.kind {
            case .translation:
                result.append(NexaDevResourceReplacement(id: id, value: .translation(value)))
            case .fontAsset:
                guard let rawBytes = value.arrayValue else { return nil }
                var bytes: [UInt8] = []
                bytes.reserveCapacity(rawBytes.count)
                for rawByte in rawBytes {
                    guard let number = rawByte.integerValue, number >= 0, number <= 255 else { return nil }
                    bytes.append(UInt8(number))
                }
                result.append(NexaDevResourceReplacement(id: id, value: .fontAsset(bytes)))
            }
        }
        return result
    }

    private static func decodeResourceIDs(_ raw: NexaDevValue?) -> [NexaDevResourceID]? {
        guard let raw else { return [] }
        guard let records = raw.arrayValue else { return nil }
        var result: [NexaDevResourceID] = []
        result.reserveCapacity(records.count)
        for record in records {
            guard let fields = record.objectValue,
                  let id = decodeResourceID(fields) else { return nil }
            result.append(id)
        }
        return result
    }

    private static func decodeResourceID(_ record: [String: NexaDevValue]) -> NexaDevResourceID? {
        guard let kind = record["kind"]?.stringValue.flatMap(NexaDevResourceKind.init(rawValue:)),
              let namespace = record["namespace"]?.stringValue,
              let name = record["name"]?.stringValue,
              !name.isEmpty,
              (kind != .translation || !namespace.isEmpty),
              (kind != .fontAsset || namespace.isEmpty)
        else { return nil }
        return NexaDevResourceID(kind: kind, namespace: namespace, name: name)
    }

    private static func decodeTranslations(_ raw: NexaDevValue?) -> [String: [String: NexaDevValue]]? {
        guard let raw else { return [:] }
        guard let locales = raw.objectValue else { return nil }
        var result: [String: [String: NexaDevValue]] = [:]
        result.reserveCapacity(locales.count)
        for (locale, values) in locales {
            guard !locale.isEmpty, let entries = values.objectValue else { return nil }
            result[locale] = entries
        }
        return result
    }

    private static func decodeFontAssets(_ raw: NexaDevValue?) -> [String: [UInt8]]? {
        guard let raw else { return [:] }
        guard let assets = raw.objectValue else { return nil }
        var result: [String: [UInt8]] = [:]
        result.reserveCapacity(assets.count)
        for (family, value) in assets {
            guard !family.isEmpty, let values = value.arrayValue else { return nil }
            var bytes: [UInt8] = []
            bytes.reserveCapacity(values.count)
            for value in values {
                guard let byte = value.integerValue, (0...255).contains(byte) else { return nil }
                bytes.append(UInt8(byte))
            }
            result[family] = bytes
        }
        return result
    }

    private static func apply(
        replacements: [NexaDevDeclarationReplacement],
        removals: [NexaDevDeclarationID],
        orderings: [NexaDevDeclarationOrdering],
        moduleUpdates: [NexaDevModuleUpdate],
        resourceReplacements: [NexaDevResourceReplacement],
        resourceRemovals: [NexaDevResourceID],
        hasFunctionBodyChanges: Bool,
        to module: inout NexaDevValue
    ) -> Bool {
        guard validDeltaRecords(
            replacements: replacements,
            removals: removals,
            orderings: orderings,
            moduleUpdates: moduleUpdates,
            resourceReplacements: resourceReplacements,
            resourceRemovals: resourceRemovals,
            hasFunctionBodyChanges: hasFunctionBodyChanges
        ) else { return false }
        guard case var .object(fields) = module else { return false }
        for id in removals {
            guard mutateDeclaration(id: id, replacement: nil, in: &fields) else { return false }
        }
        for replacement in replacements {
            guard mutateDeclaration(
                id: replacement.id,
                replacement: replacement.declaration.wireValue,
                in: &fields
            ) else { return false }
        }
        for ordering in orderings {
            guard applyOrdering(kind: ordering.kind, names: ordering.names, in: &fields)
            else { return false }
        }
        for update in moduleUpdates {
            fields[update.kind.rawValue] = update.wireValue
        }
        module = .object(fields)
        return isValidModule(module)
    }

    /// Bridges only changed records into the renderer's compatibility tree.
    /// Unchanged declarations and node arrays retain their existing objects.
    private static func applyNativeDelta(
        base: [String: Any],
        replacements: [NexaDevDeclarationReplacement],
        removals: [NexaDevDeclarationID],
        orderings: [NexaDevDeclarationOrdering],
        moduleUpdates: [NexaDevModuleUpdate],
        functionBodies: [String: NexaDevFunctionBody],
        screenDeclarations: inout [String: [String: Any]],
        functionDeclarations: inout [String: [String: Any]]
    ) -> [String: Any]? {
        var module = base
        for id in removals {
            guard id.kind != .appBody,
                  let section = id.kind.collection,
                  let identity = id.kind.collection?.identity,
                  var records = module[section.key] as? [Any]
            else { return nil }
            let matches = records.indices.filter { index in
                (records[index] as? [String: Any])?[identity] as? String == id.name
            }
            guard matches.count == 1 else { return nil }
            records.remove(at: matches[0])
            module[section.key] = records
        }
        for replacement in replacements {
            let id = replacement.id
            if id.kind == .appBody {
                guard id.name == "app",
                      case let .appBody(nodes) = replacement.declaration else { return nil }
                module["body"] = nodes.map { $0.wireValue.wireValue }
                continue
            }
            guard let section = id.kind.collection,
                  let declaration = replacement.declaration.wireValue.wireValue as? [String: Any],
                  var records = module[section.key] as? [Any]
            else { return nil }
            let identity = section.identity
            guard declaration[identity] as? String == id.name else { return nil }
            if id.kind == .screen { screenDeclarations[id.name] = declaration }
            let matches = records.indices.filter { index in
                (records[index] as? [String: Any])?[identity] as? String == id.name
            }
            guard matches.count <= 1 else { return nil }
            if let index = matches.first {
                records[index] = declaration
            } else {
                records.append(declaration)
            }
            module[section.key] = records
        }
        for ordering in orderings {
            guard let section = ordering.kind.collection,
                  let records = module[section.key] as? [Any],
                  records.count == ordering.names.count else { return nil }
            let identity = section.identity
            var byName: [String: Any] = [:]
            byName.reserveCapacity(records.count)
            for record in records {
                guard let fields = record as? [String: Any],
                      let name = fields[identity] as? String,
                      byName.updateValue(record, forKey: name) == nil else { return nil }
            }
            var reordered: [Any] = []
            reordered.reserveCapacity(ordering.names.count)
            for name in ordering.names {
                guard let record = byName.removeValue(forKey: name) else { return nil }
                reordered.append(record)
            }
            guard byName.isEmpty else { return nil }
            module[section.key] = reordered
        }
        for update in moduleUpdates {
            module[update.kind.rawValue] = update.wireValue.wireValue
        }
        if !functionBodies.isEmpty {
            guard var functions = module["functions"] as? [[String: Any]] else { return nil }
            var applied = Set<String>()
            for index in functions.indices {
                guard let name = functions[index]["name"] as? String else { return nil }
                guard let update = functionBodies[name] else { continue }
                guard applied.insert(name).inserted else { return nil }
                functions[index]["body"] = update.expression.wireValue.wireValue
                if let actions = update.actions {
                    functions[index]["body_actions"] = actions.map { $0.wireValue.wireValue }
                } else {
                    functions[index].removeValue(forKey: "body_actions")
                }
                functionDeclarations[name] = functions[index]
            }
            guard applied.count == functionBodies.count else { return nil }
            module["functions"] = functions
        }
        guard let appName = module["app_name"] as? String, !appName.isEmpty,
              module["body"] is [Any], module["screens"] is [Any],
              module["states"] is [Any], module["functions"] is [Any] else { return nil }
        return module
    }

    private static func validDeltaRecords(
        replacements: [NexaDevDeclarationReplacement],
        removals: [NexaDevDeclarationID],
        orderings: [NexaDevDeclarationOrdering],
        moduleUpdates: [NexaDevModuleUpdate],
        resourceReplacements: [NexaDevResourceReplacement],
        resourceRemovals: [NexaDevResourceID],
        hasFunctionBodyChanges: Bool
    ) -> Bool {
        var removed = Set<NexaDevDeclarationID>()
        for id in removals {
            guard id.kind != .appBody, removed.insert(id).inserted else { return false }
        }
        var replaced = Set<NexaDevDeclarationID>()
        for replacement in replacements {
            guard replaced.insert(replacement.id).inserted else { return false }
        }
        guard removed.isDisjoint(with: replaced) else { return false }
        let changedFunctions = (removed.union(replaced)).contains { $0.kind == .function }
        if changedFunctions && hasFunctionBodyChanges { return false }
        var orderedKinds = Set<NexaDevDeclarationKind>()
        for ordering in orderings {
            guard ordering.kind != .appBody,
                  orderedKinds.insert(ordering.kind).inserted,
                  Set(ordering.names).count == ordering.names.count
            else { return false }
        }
        var updatedFields = Set<NexaDevModuleUpdateKind>()
        for update in moduleUpdates {
            guard updatedFields.insert(update.kind).inserted else { return false }
        }
        var resourceIDs = Set<NexaDevResourceID>()
        for id in resourceRemovals {
            guard resourceIDs.insert(id).inserted else { return false }
        }
        for replacement in resourceReplacements {
            guard resourceIDs.insert(replacement.id).inserted else { return false }
        }
        return true
    }

    private static func isValidModule(_ module: NexaDevValue) -> Bool {
        guard let fields = module.objectValue,
              let appName = fields["app_name"]?.stringValue, !appName.isEmpty,
              fields["body"]?.arrayValue != nil,
              fields["screens"]?.arrayValue != nil,
              fields["states"]?.arrayValue != nil,
              fields["functions"]?.arrayValue != nil
        else { return false }
        return true
    }

    private static func mutateDeclaration(
        id: NexaDevDeclarationID,
        replacement: NexaDevValue?,
        in module: inout [String: NexaDevValue]
    ) -> Bool {
        guard !id.name.isEmpty else { return false }
        if id.kind == .appBody {
            guard id.name == "app" else { return false }
            if let nodes = replacement, case .array = nodes {
                module["body"] = nodes
                return true
            }
            return false
        }
        guard let section = id.kind.collection,
              var declarations = module[section.key]?.arrayValue
        else { return false }
        let identityField = section.identity
        let matches = declarations.indices.filter { index in
            declarations[index].objectValue?[identityField]?.stringValue == id.name
        }
        guard matches.count <= 1 else { return false }
        if let replacement {
            guard let record = replacement.objectValue,
                  record[identityField]?.stringValue == id.name
            else { return false }
            if let index = matches.first {
                declarations[index] = replacement
            } else {
                declarations.append(replacement)
            }
        } else {
            guard let index = matches.first else { return false }
            declarations.remove(at: index)
        }
        module[section.key] = .array(declarations)
        return true
    }

    private static func applyOrdering(kind: NexaDevDeclarationKind, names: [String], in module: inout [String: NexaDevValue]) -> Bool {
        guard let section = kind.collection,
              let declarations = module[section.key]?.arrayValue,
              Set(names).count == names.count,
              declarations.count == names.count
        else { return false }
        let identityField = section.identity
        var records: [String: NexaDevValue] = [:]
        for declaration in declarations {
            guard let name = declaration.objectValue?[identityField]?.stringValue,
                  records.updateValue(declaration, forKey: name) == nil
            else { return false }
        }
        var ordered: [NexaDevValue] = []
        ordered.reserveCapacity(names.count)
        for name in names {
            guard let record = records.removeValue(forKey: name) else { return false }
            ordered.append(record)
        }
        guard records.isEmpty else { return false }
        module[section.key] = .array(ordered)
        return true
    }

    private static func apply(
        _ updates: [String: NexaDevFunctionBody],
        to module: inout NexaDevValue
    ) -> Bool {
        guard !updates.isEmpty else { return true }
        guard case var .object(fields) = module,
              let currentFunctions = fields["functions"]?.arrayValue else { return false }
        var functions = currentFunctions
        var applied = Set<String>()
        for index in functions.indices {
            guard var function = functions[index].objectValue,
                  let name = function["name"]?.stringValue else { return false }
            guard let update = updates[name] else { continue }
            guard applied.insert(name).inserted else { return false }
            function["body"] = update.expression.wireValue
            if let actions = update.actions {
                function["body_actions"] = .array(actions.map(\.wireValue))
            } else {
                function.removeValue(forKey: "body_actions")
            }
            functions[index] = .object(function)
        }
        guard applied.count == updates.count else { return false }
        fields["functions"] = .array(functions)
        module = .object(fields)
        return true
    }
}

struct NexaDevFunctionBody: Sendable {
    let expression: NexaDevExpressionRecord
    let actions: [NexaDevActionRecord]?

    static func decode(_ rawValue: NexaDevValue?) -> [String: Self]? {
        guard let rawValue else { return [:] }
        guard let records = rawValue.objectValue else { return nil }
        var decoded = [String: Self](minimumCapacity: records.count)
        for (name, rawRecord) in records {
            guard !name.isEmpty, let record = rawRecord.objectValue,
                  let rawExpression = record["body"],
                  let expression = NexaDevExpressionRecord.decode(rawExpression),
                  let rawActions = record["body_actions"] else { return nil }
            let typedActions: [NexaDevActionRecord]?
            if case .null = rawActions {
                typedActions = nil
            } else if case let .array(values) = rawActions {
                let actions = values.compactMap(NexaDevActionRecord.decode)
                guard actions.count == values.count else { return nil }
                typedActions = actions
            } else {
                return nil
            }
            decoded[name] = Self(expression: expression, actions: typedActions)
        }
        return decoded
    }

}

private struct NexaDevMessagePackReader {
    let bytes: UnsafeRawBufferPointer
    private var offset = 0

    init(bytes: UnsafeRawBufferPointer) {
        self.bytes = bytes
    }

    var isAtEnd: Bool { offset == bytes.count }

    mutating func byte() -> UInt8? { integer(UInt8.self) }

    private mutating func integer<T: FixedWidthInteger>(_ type: T.Type) -> T? {
        guard bytes.count - offset >= MemoryLayout<T>.size else { return nil }
        let value = bytes.loadUnaligned(fromByteOffset: offset, as: type)
        offset += MemoryLayout<T>.size
        return T(bigEndian: value)
    }

    mutating func value(depth: Int) -> NexaDevValue? {
        guard depth < 256, let tag = byte() else { return nil }
        switch tag {
        case 0x00...0x7f: return .signed(Int64(tag))
        case 0x80...0x8f: return object(count: Int(tag & 0x0f), depth: depth)
        case 0x90...0x9f: return array(count: Int(tag & 0x0f), depth: depth)
        case 0xa0...0xbf: return string(count: Int(tag & 0x1f)).map(NexaDevValue.string)
        case 0xc0: return .null
        case 0xc2: return .boolean(false)
        case 0xc3: return .boolean(true)
        case 0xca: return integer(UInt32.self).map { .floating(Double(Float(bitPattern: $0))) }
        case 0xcb: return integer(UInt64.self).map { .floating(Double(bitPattern: $0)) }
        case 0xcc: return byte().map { .signed(Int64($0)) }
        case 0xcd: return integer(UInt16.self).map { .signed(Int64($0)) }
        case 0xce: return integer(UInt32.self).map { .unsigned(UInt64($0)) }
        case 0xcf: return integer(UInt64.self).map(NexaDevValue.unsigned)
        case 0xd0: return integer(Int8.self).map { .signed(Int64($0)) }
        case 0xd1: return integer(Int16.self).map { .signed(Int64($0)) }
        case 0xd2: return integer(Int32.self).map { .signed(Int64($0)) }
        case 0xd3: return integer(Int64.self).map(NexaDevValue.signed)
        case 0xd9: return string(count: byte().map { Int($0) }).map(NexaDevValue.string)
        case 0xda: return string(count: integer(UInt16.self).map { Int($0) }).map(NexaDevValue.string)
        case 0xdb: return string(count: integer(UInt32.self).map { Int($0) }).map(NexaDevValue.string)
        case 0xdc: return array(count: integer(UInt16.self).map { Int($0) }, depth: depth)
        case 0xdd: return array(count: integer(UInt32.self).map { Int($0) }, depth: depth)
        case 0xde: return object(count: integer(UInt16.self).map { Int($0) }, depth: depth)
        case 0xdf: return object(count: integer(UInt32.self).map { Int($0) }, depth: depth)
        case 0xe0...0xff: return .signed(Int64(Int8(bitPattern: tag)))
        default: return nil
        }
    }

    private mutating func string(count: Int?) -> String? {
        guard let count, count <= bytes.count - offset else { return nil }
        let end = offset + count
        let result = String(bytes: bytes[offset..<end], encoding: .utf8)
        offset = end
        return result
    }

    private mutating func array(count: Int?, depth: Int) -> NexaDevValue? {
        guard let count, count <= bytes.count - offset else { return nil }
        var result: [NexaDevValue] = []
        result.reserveCapacity(count)
        for _ in 0..<count {
            guard let item = value(depth: depth + 1) else { return nil }
            result.append(item)
        }
        return .array(result)
    }

    private mutating func object(count: Int?, depth: Int) -> NexaDevValue? {
        guard let count, count <= (bytes.count - offset) / 2 else { return nil }
        var result = [String: NexaDevValue](minimumCapacity: count)
        for _ in 0..<count {
            guard let key = value(depth: depth + 1)?.stringValue,
                  result[key] == nil,
                  let item = value(depth: depth + 1) else { return nil }
            result[key] = item
        }
        return .object(result)
    }
}
