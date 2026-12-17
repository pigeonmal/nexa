import ImageIO
import SwiftUI
#if canImport(BackgroundTasks)
import BackgroundTasks
#endif
#if canImport(UIKit)
import UIKit
#endif

private struct NexaPortableResourceResolverEnvironmentKey: EnvironmentKey {
    static let defaultValue: NexaPortableResourceResolver? = nil
}

extension EnvironmentValues {
    var nexaPortableResourceResolver: NexaPortableResourceResolver? {
        get { self[NexaPortableResourceResolverEnvironmentKey.self] }
        set { self[NexaPortableResourceResolverEnvironmentKey.self] = newValue }
    }
}

private struct NexaPortableContentCatalogsEnvironmentKey: EnvironmentKey {
    static let defaultValue: NexaPortableContentCatalogResolver? = nil
}

extension EnvironmentValues {
    /// Artifact-scoped string/theme catalogs installed by the OTA startup
    /// transaction. `nil` (embedded baseline / non-OTA hosts) renders the
    /// compiled constants exactly as authored.
    var nexaPortableContentCatalogs: NexaPortableContentCatalogResolver? {
        get { self[NexaPortableContentCatalogsEnvironmentKey.self] }
        set { self[NexaPortableContentCatalogsEnvironmentKey.self] = newValue }
    }
}

#if canImport(UIKit)
typealias NexaAdapterView = UIView
#else
typealias NexaAdapterView = NSView
#endif

/// Register before mounting. Declared arity disambiguates a final I64
/// property from the optional trailing ComponentRef token.
@MainActor
enum NexaPortableAdapters {
    struct Input {
        let arguments: [NexaPortableBindingValue]
        let componentRef: Int64?
        let invoke: (Int) -> Void
    }

    struct Factory {
        let argumentCount: Int
        let make: (Input) -> NexaAdapterView
        let update: (NexaAdapterView, Input) -> Void
    }

    private static var factories: [String: Factory] = [:]

    static func register(_ id: String, factory: Factory?) { factories[id] = factory }

    static func resolve(_ fields: [NexaPortableStyleFieldValue],
                        value: (NexaPortableValueSource) -> NexaPortableBindingValue?,
                        dispatch: @escaping (UInt32) -> Void) -> (String, Factory, Input)? {
        guard let first = fields.first, first.field == 200,
              case let .utf8(id)? = value(first.source), let factory = factories[id] else { return nil }
        var arguments: [NexaPortableBindingValue] = []
        var handlers: [UInt32] = []
        for field in fields.dropFirst() {
            guard let argument = value(field.source) else { return nil }
            if field.field < 210 {
                guard Int(field.field) == 201 + handlers.count, case let .i64(raw) = argument,
                      let function = UInt32(exactly: raw) else { return nil }
                handlers.append(function)
            } else {
                guard Int(field.field) == 210 + arguments.count else { return nil }
                arguments.append(argument)
            }
        }
        var token: Int64?
        if arguments.count > factory.argumentCount {
            guard case let .i64(raw)? = arguments.popLast(), raw != 0 else { return nil }
            token = raw
        }
        guard arguments.count == factory.argumentCount else { return nil }
        let input = Input(arguments: arguments, componentRef: token) { index in
            if handlers.indices.contains(index) { dispatch(handlers[index]) }
        }
        return (id, factory, input)
    }
}

private struct NexaAdapterHost {
    let factory: NexaPortableAdapters.Factory
    let input: NexaPortableAdapters.Input
}

#if canImport(UIKit)
extension NexaAdapterHost: UIViewRepresentable {
    func makeUIView(context: Context) -> UIView { factory.make(input) }
    func updateUIView(_ view: UIView, context: Context) { factory.update(view, input) }
}
#else
extension NexaAdapterHost: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { factory.make(input) }
    func updateNSView(_ view: NSView, context: Context) { factory.update(view, input) }
}
#endif

private struct NexaPortableFastListOptionsKey: EnvironmentKey {
    static let defaultValue = NexaPortableFastListOptions()
}

extension EnvironmentValues {
    var nexaPortableFastListOptions: NexaPortableFastListOptions {
        get { self[NexaPortableFastListOptionsKey.self] }
        set { self[NexaPortableFastListOptionsKey.self] = newValue }
    }
}

struct NexaPortableNodeHost: View {
    @Environment(\.nexaPortableFastListOptions) private var fastListOptions
    let node: NexaPortableNode
    @ObservedObject var bindings: NexaPortableBindingStore
    /// Dispatches one VM action: function id, node-id cancellation
    /// scope, and hidden row arguments (ABI 9: `[item, index]` or
    /// `[item, index, section]` inside collection rows, empty
    /// elsewhere).
    let dispatch: (UInt32, UInt64, [NexaPortableAsyncValue]) -> Void
    /// Enclosing count-FastList row index for row-keyed extraction
    /// resolution; `nil` outside rows (canonical resolution).
    var rowIndex: Int? = nil
    /// Enclosing section index for ABI 8 section-item extraction
    /// resolution (sectioned lists); `nil` outside sections.
    var sectionIndex: Int? = nil
    /// Enclosing collection-row context for ABI 9 row-action
    /// dispatch; `nil` outside collection rows (count rows included).
    var rowContext: NexaPortableRowContext? = nil
    /// Collection extraction for this node when it is a collection
    /// list (set by the decoder's recognition wrapper); per-row
    /// contexts are minted from it by the list hosts.
    var rowCollectionSource: NexaPortableExtractionSource? = nil
    @Environment(\.nexaPortableResourceResolver) private var resourceResolver
    @Environment(\.nexaPortableContentCatalogs) private var contentCatalogs

    @ViewBuilder
    var body: some View {
        switch node {
        case let .styled(_, style, child):
            let resolved = resolvedStyle(style)
            // Decoder recognition wrapper for collection-row lists:
            // field 230 carries the collection extraction the row
            // dispatcher reads live row items from. Any other styled
            // wrapper inherits the enclosing row context unchanged.
            let effectiveRowCollectionSource: NexaPortableExtractionSource? =
                style.dynamicFields.first(where: { $0.field == nexaPortableRowCollectionField }).flatMap { entry in
                    if case let .extraction(source) = entry.source { return source }
                    return nil
                } ?? rowCollectionSource
            Group {
                switch child {
                case let .column(_, spacing, children):
                    NexaPortableNativePrimitives.column(
                        spacing: gapValue(style, fallback: spacing),
                        alignment: nexaHorizontalAlignment(resolved.alignment)
                    ) {
                        ForEach(children) { grandchild in
                            NexaPortableNodeHost(node: grandchild, bindings: bindings, dispatch: dispatch, rowIndex: rowIndex, sectionIndex: sectionIndex, rowContext: rowContext, rowCollectionSource: effectiveRowCollectionSource)
                        }
                    }
                case let .row(_, spacing, children):
                    NexaPortableNativePrimitives.row(
                        spacing: gapValue(style, fallback: spacing),
                        alignment: nexaVerticalAlignment(resolved.alignment)
                    ) {
                        ForEach(children) { grandchild in
                            NexaPortableNodeHost(node: grandchild, bindings: bindings, dispatch: dispatch, rowIndex: rowIndex, sectionIndex: sectionIndex, rowContext: rowContext, rowCollectionSource: effectiveRowCollectionSource)
                        }
                    }
                case let .stack(_, children):
                    if let (id, factory, input) = NexaPortableAdapters.resolve(
                        style.dynamicFields, value: value(for:), dispatch: { dispatch($0, node.id, []) }
                    ) {
                        NexaAdapterHost(factory: factory, input: input).id(id)
                    } else {
                        NexaPortableNativePrimitives.stack {
                            ForEach(children) { grandchild in
                                NexaPortableNodeHost(node: grandchild, bindings: bindings, dispatch: dispatch, rowIndex: rowIndex, sectionIndex: sectionIndex, rowContext: rowContext, rowCollectionSource: effectiveRowCollectionSource)
                            }
                        }
                    }
                default:
                    NexaPortableNodeHost(node: child, bindings: bindings, dispatch: dispatch, rowIndex: rowIndex, sectionIndex: sectionIndex, rowContext: rowContext, rowCollectionSource: effectiveRowCollectionSource)
                        .environment(\.nexaPortableFastListOptions, style.fastListOptions ?? fastListOptions)
                }
            }
            .modifier(NexaPortableStyleModifier(style: resolved, catalogs: contentCatalogs))
        case let .text(_, source):
            switch source {
            case let .extraction(extraction, fallback):
                NexaPortableExtractionReader(
                    bindings: bindings,
                    source: extraction,
                    rowIndex: rowIndex, sectionIndex: sectionIndex
                ) { value in
                    NexaPortableNativePrimitives.text(nexaPortableFormat(value, fallback: fallback))
                }
            case .constant, .binding, .interpolated:
                NexaPortableNativePrimitives.text(text(for: source))
            }
        case let .image(_, resourceKey, byteLength, sha256, fill, accessibilityDescription, remoteURL, placeholder):
            let resolvedRemoteURL = remoteURL.map { text(for: $0, localize: false) }
            NexaPortableImageHost(
                resourceURL: resourceKey.isEmpty ? nil : resourceResolver?.url(
                    for: resourceKey,
                    byteLength: byteLength,
                    sha256: sha256
                ),
                remoteURLString: resolvedRemoteURL,
                fill: fill,
                accessibilityDescription: accessibilityDescription,
                // Portable templates carry no color arguments (styled nodes
                // are rejected at lowering), so theming applies at this
                // native-default seam: catalog `color.placeholder` token,
                // else the historical placeholder fill.
                placeholderColor: contentCatalogs?
                    .themeColor(forToken: "color.placeholder")
                    .map(nexaPortableSwiftUIColor),
                placeholderContent: placeholder.map { placeholderNode in
                    AnyView(
                        NexaPortableNodeHost(
                            node: placeholderNode,
                            bindings: bindings,
                            dispatch: dispatch,
                            rowIndex: rowIndex,
                            sectionIndex: sectionIndex,
                            rowContext: rowContext,
                            rowCollectionSource: rowCollectionSource
                        )
                    )
                }
            )
        case let .column(_, spacing, children):
            NexaPortableNativePrimitives.column(spacing: spacing) {
                ForEach(children) { child in
                    NexaPortableNodeHost(node: child, bindings: bindings, dispatch: dispatch, rowIndex: rowIndex, sectionIndex: sectionIndex, rowContext: rowContext, rowCollectionSource: rowCollectionSource)
                }
            }
        case let .row(_, spacing, children):
            NexaPortableNativePrimitives.row(spacing: spacing) {
                ForEach(children) { child in
                    NexaPortableNodeHost(node: child, bindings: bindings, dispatch: dispatch, rowIndex: rowIndex, sectionIndex: sectionIndex, rowContext: rowContext, rowCollectionSource: rowCollectionSource)
                }
            }
        case let .button(_, title, functionID):
            switch title {
            case let .extraction(extraction, fallback):
                NexaPortableExtractionReader(
                    bindings: bindings,
                    source: extraction,
                    rowIndex: rowIndex, sectionIndex: sectionIndex
                ) { value in
                    NexaPortableNativePrimitives.button(nexaPortableFormat(value, fallback: fallback)) {
                        dispatch(functionID, node.id, rowActionArguments())
                    }
                }
            case .constant, .binding, .interpolated:
                NexaPortableNativePrimitives.button(text(for: title)) {
                    dispatch(functionID, node.id, rowActionArguments())
                }
            }
        case let .stack(_, children):
            NexaPortableNativePrimitives.stack {
                ForEach(children) { child in
                    NexaPortableNodeHost(node: child, bindings: bindings, dispatch: dispatch, rowIndex: rowIndex, sectionIndex: sectionIndex, rowContext: rowContext, rowCollectionSource: rowCollectionSource)
                }
            }
        case let .branch(_, source, child):
            branchContent(source: source, child: child)
        case let .navigate(_, title, destination):
            NavigationLink(value: destination) {
                switch title {
                case let .extraction(extraction, fallback):
                    NexaPortableExtractionReader(
                        bindings: bindings,
                        source: extraction,
                        rowIndex: rowIndex, sectionIndex: sectionIndex
                    ) { value in
                        NexaPortableNativePrimitives.text(nexaPortableFormat(value, fallback: fallback))
                    }
                case .constant, .binding, .interpolated:
                    NexaPortableNativePrimitives.text(text(for: title))
                }
            }
        case let .navigateLabel(_, label, destination):
            NavigationLink(value: destination) {
                NexaPortableNodeHost(
                    node: label, bindings: bindings, dispatch: dispatch,
                    rowIndex: rowIndex, sectionIndex: sectionIndex,
                    rowContext: rowContext, rowCollectionSource: rowCollectionSource
                )
            }
            .buttonStyle(.plain)
        case let .virtualizedCount(listID, count, rowTemplate, horizontal):
            switch count {
            case let .extraction(extraction, _):
                NexaPortableExtractionReader(
                    bindings: bindings,
                    source: extraction,
                    rowIndex: rowIndex, sectionIndex: sectionIndex
                ) { value in
                    NexaPortableFastList(
                        nodeID: listID,
                        count: count.resolvedCount(currentValue: value),
                        rowTemplate: rowTemplate,
                        bindings: bindings,
                        dispatch: dispatch,
                        horizontal: horizontal,
                        rowCollectionSource: rowCollectionSource,
                        options: fastListOptions
                    )
                }
            case .constant, .binding:
                NexaPortableFastList(
                    nodeID: listID,
                    count: currentCount(for: count),
                    rowTemplate: rowTemplate,
                    bindings: bindings,
                    dispatch: dispatch,
                    horizontal: horizontal,
                    rowCollectionSource: rowCollectionSource,
                    options: fastListOptions
                )
            }
        case let .componentRef(mountedInstance, token, child):
            NexaPortableNodeHost(
                node: child,
                bindings: bindings,
                dispatch: dispatch,
                rowIndex: rowIndex,
                sectionIndex: sectionIndex,
                rowContext: rowContext,
                rowCollectionSource: rowCollectionSource
            )
            .onAppear {
                NexaPortableComponentRefRegistry.shared.attach(token: token, mountedInstance: mountedInstance)
            }
            .onDisappear {
                NexaPortableComponentRefRegistry.shared.detach(token: token, mountedInstance: mountedInstance)
            }
        case let .virtualizedSections(_, sections, collection, headerTemplates, rowTemplate):
            // Re-render on collection state changes via the sections
            // count extraction (same state identity as `collection`).
            switch sections {
            case let .extraction(extraction, _):
                NexaPortableExtractionReader(
                    bindings: bindings,
                    source: extraction,
                    rowIndex: rowIndex,
                    sectionIndex: sectionIndex
                ) { _ in
                    NexaPortableSectionsList(
                        collection: collection,
                        headerTemplates: headerTemplates,
                        rowTemplate: rowTemplate,
                        bindings: bindings,
                        dispatch: dispatch
                    )
                }
            case .constant, .binding:
                NexaPortableSectionsList(
                    collection: collection,
                    headerTemplates: headerTemplates,
                    rowTemplate: rowTemplate,
                    bindings: bindings,
                    dispatch: dispatch
                )
            }
        }
    }

    private func text(for source: NexaPortableText, localize: Bool = true) -> String {
        switch source {
        case let .constant(value):
            // Static text constants are their own localization keys; the
            // active artifact's string catalog overlays the compiled value.
            return (localize ? contentCatalogs?.localizedText(value, fallback: value) : nil) ?? value
        case let .extraction(extractionSource, fallback):
            return nexaPortableFormat(
                hostExtractedValue(extractionSource),
                fallback: fallback
            )
        case let .binding(key, fallback):
            return nexaPortableFormat(bindings.value(for: key), fallback: fallback)
        case let .interpolated(key, arguments):
            // Catalog-present: substitute into the localized format string.
            // Absent key: compiled interpolation rendering (substitute into
            // the key constant itself, which is the compiled format).
            let template = (localize ? contentCatalogs?.stringValue(forKey: key) : nil) ?? key
            let resolvedArguments = arguments.map { argument -> String in
                switch argument {
                case let .constant(value):
                    return value
                case let .binding(bindingKey, fallback):
                    return nexaPortableFormat(bindings.value(for: bindingKey), fallback: fallback)
                case let .extraction(extractionSource, fallback):
                    return nexaPortableFormat(
                        hostExtractedValue(extractionSource),
                        fallback: fallback
                    )
                }
            }
            return nexaPortableFormatInterpolated(template, arguments: resolvedArguments)
        }
    }

    /// ABI 8-aware extraction resolution: modes 0/1 delegate to the
    /// binding store; mode 2/3 walk the canonical collection value with
    /// row/section element steps; modes 4/5 are the live indices.
    private func hostExtractedValue(_ source: NexaPortableExtractionSource) -> NexaPortableBindingValue? {
        switch source.mode {
        case 4:
            return .i32(Int32(rowIndex ?? 0))
        case 5:
            return .i32(Int32(sectionIndex ?? 0))
        case 2, 3:
            guard let box = bindings.stateBox(for: source, rowIndex: nil) else {
                return source.fallbackValue
            }
            return nexaPortableHostApplyExtraction(
                box.entry.value,
                path: source.path,
                rowIndex: rowIndex ?? 0,
                sectionIndex: sectionIndex ?? 0
            ) ?? source.fallbackValue
        default:
            return bindings.extractedValue(for: source, rowIndex: rowIndex)
        }
    }

    /// ABI 9 row-argument channel: hidden dispatch arguments for a
    /// Button inside a collection row, read from the live binding
    /// store at tap time so the item is the row's current element
    /// after state updates/reorders (never a render-time capture).
    /// Convention (compiler-verified): `[item, index]` for
    /// FastList `items:`/ForEach rows, `[item, index, section]` for
    /// `sections:` rows, empty outside collection rows. When the
    /// current item has no scalar async-value form (record/enum/list
    /// /null/F32 items cannot cross the FFI argument channel), the
    /// dispatch carries no arguments and the VM rejects the arity —
    /// a loud failure instead of a misaligned value.
    func rowActionArguments() -> [NexaPortableAsyncValue] {
        nexaPortableRowActionArguments(bindings: bindings, context: rowContext)
    }

    func value(for source: NexaPortableValueSource) -> NexaPortableBindingValue? {
        switch source {
        case let .constant(value):
            return value
        case let .binding(key, fallback):
            return bindings.value(for: key) ?? fallback
        case let .extraction(extractionSource):
            return hostExtractedValue(extractionSource)
        case let .conditional(condition, thenValue, elseValue):
            return boolValue(value(for: condition))
                ? value(for: thenValue)
                : value(for: elseValue)
        case .choice:
            return nil
        }
    }

    private func boolValue(_ value: NexaPortableBindingValue?) -> Bool {
        if case let .bool(flag) = value { return flag }
        return false
    }

    private func stackChildren(of node: NexaPortableNode) -> [NexaPortableNode]? {
        if case let .stack(_, children) = node { return children }
        return nil
    }

    @ViewBuilder
    private func branchContent(source: NexaPortableValueSource, child: NexaPortableNode) -> some View {
        switch source {
        case let .choice(selector, cases):
            let selected = value(for: selector)
            let children = stackChildren(of: child) ?? [child]
            let matchIndex = cases.firstIndex { value(for: $0) == selected } ?? cases.count
            if children.indices.contains(matchIndex) {
                NexaPortableNodeHost(
                    node: children[matchIndex], bindings: bindings, dispatch: dispatch,
                    rowIndex: rowIndex, sectionIndex: sectionIndex, rowContext: rowContext, rowCollectionSource: rowCollectionSource)
            }
        case .constant(.i64):
            // Lifecycle marker: always render the wrapped child (empty
            // for node-level markers); hosts dispatch the hook itself.
            NexaPortableNodeHost(
                node: child, bindings: bindings, dispatch: dispatch,
                rowIndex: rowIndex, sectionIndex: sectionIndex, rowContext: rowContext, rowCollectionSource: rowCollectionSource)
        default:
            let flag = boolValue(value(for: source))
            if let children = stackChildren(of: child), children.count == 2 {
                NexaPortableNodeHost(
                    node: flag ? children[0] : children[1], bindings: bindings,
                    dispatch: dispatch, rowIndex: rowIndex, sectionIndex: sectionIndex, rowContext: rowContext, rowCollectionSource: rowCollectionSource)
            } else if flag {
                NexaPortableNodeHost(
                    node: child, bindings: bindings, dispatch: dispatch,
                    rowIndex: rowIndex, sectionIndex: sectionIndex, rowContext: rowContext, rowCollectionSource: rowCollectionSource)
            }
        }
    }

    /// Resolve ABI 8 dynamic style fields over a static spec for this
    /// render. Recognition fields (200+) and animation-family fields
    /// (50...60) do not mutate the visual spec here; hosts that
    /// implement those effects read them from the decoded spec.
    /// Internal (not private) so the macOS-host harness can exercise
    /// dynamic-color evaluation without rendering.
    func resolvedStyle(_ style: NexaPortableStyleSpec) -> NexaPortableStyleSpec {
        guard !style.dynamicFields.isEmpty else { return style }
        var resolved = style
        resolved.dynamicFields = []
        func number(_ field: UInt8) -> Double? {
            guard let entry = style.dynamicFields.first(where: { $0.field == field }),
                  let raw = value(for: entry.source) else { return nil }
            switch raw {
            case let .i32(v): return Double(v)
            case let .i64(v): return Double(v)
            case let .f32(v): return Double(v)
            case let .f64(v): return v.isFinite ? v : nil
            default: return nil
            }
        }
        func color(_ field: UInt8) -> NexaPortableStyleColor? {
            guard let entry = style.dynamicFields.first(where: { $0.field == field }),
                  case let .utf8(text) = value(for: entry.source),
                  let parsed = nexaPortableStyleColorFromString(text) else { return nil }
            // Theme tokens resolve through the artifact catalog; an
            // unresolvable token keeps the static spec color instead
            // of erasing it to the native default.
            if case let .token(name) = parsed,
               contentCatalogs?.themeColor(forToken: name) == nil {
                return nil
            }
            return parsed
        }
        func edge(_ base: UInt8, _ current: [Double]?) -> [Double]? {
            var edges = current ?? [0, 0, 0, 0]
            var changed = false
            for offset in 0...3 {
                if let v = number(base + UInt8(offset)) {
                    edges[offset] = v
                    changed = true
                }
            }
            return changed || current != nil ? edges : nil
        }
        if let v = number(1) { resolved.width = v }
        if let v = number(2) { resolved.height = v }
        if let v = number(3) { resolved.minWidth = v }
        if let v = number(4) { resolved.maxWidth = v }
        if let v = number(5) { resolved.minHeight = v }
        if let v = number(6) { resolved.maxHeight = v }
        if let v = color(7) { resolved.background = v }
        if let v = color(8) { resolved.borderColor = v }
        if let v = number(9) { resolved.borderWidth = v }
        if let v = number(10) { resolved.cornerRadius = v }
        if let v = number(11) { resolved.cornerRadiusBottom = v }
        if let v = number(12) { resolved.opacity = v }
        if let v = number(13) { resolved.fontSize = v }
        if let v = number(14) { resolved.lineHeight = v }
        if let v = number(15) { resolved.letterSpacing = v }
        if let v = color(16) { resolved.textColor = v }
        if let v = color(17) { resolved.tint = v }
        if let v = number(18) { resolved.zIndex = Int32(v) }
        if let v = number(19) { resolved.lineLimit = Int32(v) }
        if let v = number(20) { resolved.scale = v }
        if let v = number(21) { resolved.scaleY = v }
        if let v = number(22) { resolved.offsetY = v }
        if let v = number(23) { resolved.rotation = v }
        if let v = number(24) { resolved.blur = v }
        // ABI 9 dynamic shadow parts (codes 61..=64) over the static
        // shadow placeholder.
        if style.dynamicFields.contains(where: { (61...64).contains($0.field) }) {
            var shadow = resolved.shadow ?? NexaPortableStyleShadow(
                color: .rgba(0, 0, 0, 255), radius: 0, x: 0, y: 0)
            if let v = color(61) { shadow.color = v }
            if let v = number(62) { shadow.radius = v }
            if let v = number(63) { shadow.x = v }
            if let v = number(64) { shadow.y = v }
            resolved.shadow = shadow
        }
        resolved.padding = edge(25, resolved.padding)
        resolved.margin = edge(29, resolved.margin)
        for (field, target) in [(33 as UInt8, \NexaPortableStyleSpec.italic), (34 as UInt8, \NexaPortableStyleSpec.underline), (35 as UInt8, \NexaPortableStyleSpec.strikethrough)] {
            if let entry = style.dynamicFields.first(where: { $0.field == field }),
               case let .bool(flag) = value(for: entry.source) {
                resolved[keyPath: target] = flag
            }
        }
        if let v = color(41) { resolved.tint = v; resolved.glass = true }
        return resolved
    }

    private func gapValue(_ style: NexaPortableStyleSpec, fallback: CGFloat) -> CGFloat {
        guard let entry = style.dynamicFields.first(where: { $0.field == 40 }),
              let raw = value(for: entry.source) else { return fallback }
        switch raw {
        case let .i32(v): return CGFloat(max(0, v))
        case let .i64(v): return CGFloat(max(0, v))
        case let .f32(v): return CGFloat(max(0, v))
        case let .f64(v): return v.isFinite ? CGFloat(max(0, v)) : fallback
        default: return fallback
        }
    }

    private func currentCount(for source: NexaPortableCount) -> Int {
        switch source {
        case .constant:
            return source.resolvedCount(currentValue: nil)
        case let .extraction(extractionSource, _):
            return source.resolvedCount(
                currentValue: hostExtractedValue(extractionSource)
            )
        case let .binding(key, _):
            return source.resolvedCount(currentValue: bindings.value(for: key))
        }
    }
}

/// Formats one resolved extraction/binding value for a native text control.
private func nexaPortableFormat(_ value: NexaPortableBindingValue?, fallback: String) -> String {
    guard let value else { return fallback }
    switch value {
    case .null, .bytes, .composite: return fallback
    case let .bool(value): return value ? "true" : "false"
    case let .i32(value): return String(value)
    case let .i64(value): return String(value)
    case let .f32(value): return value.isFinite ? String(value) : fallback
    case let .f64(value): return value.isFinite ? String(value) : fallback
    case let .utf8(value): return value
    }
}

private func nexaHorizontalAlignment(_ code: UInt8?) -> HorizontalAlignment {
    switch code {
    case 1: return .center
    case 2: return .trailing
    default: return .leading
    }
}

private func nexaVerticalAlignment(_ code: UInt8?) -> VerticalAlignment {
    switch code {
    case 1: return .center
    case 2: return .bottom
    default: return .top
    }
}

/// Resolves one portable style color: rgba verbatim, adaptive through the
/// current interface style, theme tokens through the artifact catalog.
private func nexaPortableResolveStyleColor(
    _ color: NexaPortableStyleColor?,
    catalogs: NexaPortableContentCatalogResolver?
) -> Color? {
    guard let color else { return nil }
    switch color {
    case let .rgba(red, green, blue, alpha):
        return Color(
            red: Double(red) / 255.0,
            green: Double(green) / 255.0,
            blue: Double(blue) / 255.0,
            opacity: Double(alpha) / 255.0
        )
    case let .adaptive(light, dark):
        func component(_ rgba: [UInt8]) -> Color {
            Color(
                red: Double(rgba[0]) / 255.0,
                green: Double(rgba[1]) / 255.0,
                blue: Double(rgba[2]) / 255.0,
                opacity: Double(rgba[3]) / 255.0
            )
        }
        #if canImport(UIKit)
        let lightColor = component(light)
        let darkColor = component(dark)
        return Color(UIColor { traits in
            traits.userInterfaceStyle == .dark
                ? UIColor(darkColor)
                : UIColor(lightColor)
        })
        #else
        return component(light)
        #endif
    case let .token(name):
        return catalogs?.themeColor(forToken: name).map(nexaPortableSwiftUIColor)
    }
}

/// Applies one decoded style spec in canonical declaration order:
/// margin/padding, frame, background, border/corner, opacity, shadow,
/// effects (scale/offset/rotation/blur), clip, z-index, tint, typography.
/// Absent fields use neutral values so unstyled present-fields keep their
/// native defaults. (Glass has no SwiftUI equivalent on supported OS
/// versions and is intentionally not rendered.)
private struct NexaPortableStyleModifier: ViewModifier {
    let style: NexaPortableStyleSpec
    let catalogs: NexaPortableContentCatalogResolver?

    private func edgeInsets(_ values: [Double]?) -> EdgeInsets {
        guard let values, values.count == 4 else {
            return EdgeInsets(top: 0, leading: 0, bottom: 0, trailing: 0)
        }
        return EdgeInsets(
            top: CGFloat(values[0]),
            leading: CGFloat(values[2]),
            bottom: CGFloat(values[1]),
            trailing: CGFloat(values[3])
        )
    }

    private var font: Font? {
        let hasTypography = style.textColor != nil || style.fontSize != nil ||
            style.fontWeight != nil || style.fontStyle != nil ||
            style.fontDesign != nil || style.fontFamily != nil ||
            style.lineHeight != nil || style.letterSpacing != nil ||
            style.italic || style.underline || style.strikethrough
        guard hasTypography else { return nil }
        let size = style.fontSize ?? style.fontStyle.map(Self.fontStyleSize) ?? 17
        if let family = style.fontFamily {
            return .custom(family, size: CGFloat(size))
        }
        let weight: Font.Weight = switch style.fontWeight {
        case 1: .medium
        case 2: .semibold
        case 3: .bold
        default: .regular
        }
        let design: Font.Design = switch style.fontDesign {
        case 1: .serif
        case 3: .monospaced
        default: .default
        }
        var font = Font.system(size: CGFloat(size), weight: weight, design: design)
        if style.italic { font = font.italic() }
        return font
    }

    private static func fontStyleSize(_ code: UInt8) -> Double {
        switch code {
        case 0: return 34 // LargeTitle
        case 1: return 28 // Title
        case 2: return 22 // Title2
        case 3: return 20 // Title3
        case 4: return 17 // Headline
        case 5: return 15 // Subheadline
        case 6: return 17 // Body
        case 7: return 16 // Callout
        case 8: return 13 // Footnote
        case 9: return 12 // Caption
        default: return 11 // Caption2
        }
    }

    func body(content: Content) -> some View {
        // Button presentation styles are concrete-typed; apply them around
        // the (otherwise untyped) canonical chain only when present.
        switch style.buttonStyle {
        case 0:
            return AnyView(styledContent(content).buttonStyle(.borderedProminent).controlSize(controlSize))
        case 1:
            return AnyView(styledContent(content).buttonStyle(.bordered).controlSize(controlSize))
        case 2:
            return AnyView(styledContent(content).buttonStyle(.borderless).controlSize(controlSize))
        case 3:
            return AnyView(styledContent(content).buttonStyle(.plain).controlSize(controlSize))
        default:
            return AnyView(styledContent(content).controlSize(controlSize))
        }
    }

    private var controlSize: ControlSize {
        switch style.buttonSize {
        case 0: return .small
        case 2: return .large
        default: return .regular
        }
    }

    private func styledContent(_ content: Content) -> some View {
        let background = nexaPortableResolveStyleColor(style.background, catalogs: catalogs)
        let borderColor = nexaPortableResolveStyleColor(style.borderColor, catalogs: catalogs)
        let textColor = nexaPortableResolveStyleColor(style.textColor, catalogs: catalogs)
        let tintColor = nexaPortableResolveStyleColor(style.tint, catalogs: catalogs)
        let shadowColor = style.shadow.flatMap {
            nexaPortableResolveStyleColor($0.color, catalogs: catalogs)
        }
        let cornerRadius = CGFloat(style.cornerRadius ?? 0)
        let clipShape: AnyShape? = {
            if let clipRounded = style.clipRounded {
                return AnyShape(RoundedRectangle(cornerRadius: CGFloat(clipRounded)))
            }
            switch style.buttonShape {
            case .capsule: return AnyShape(Capsule())
            case .circle: return AnyShape(Circle())
            case let .rounded(radius): return AnyShape(RoundedRectangle(cornerRadius: CGFloat(radius)))
            case nil: return nil
            }
        }()
        let lineSpacing: CGFloat = {
            guard let lineHeight = style.lineHeight else { return 0 }
            let size = style.fontSize ?? style.fontStyle.map(Self.fontStyleSize) ?? 17
            return CGFloat(max(0, lineHeight - size))
        }()
        // Staged helper extensions: one giant modifier chain makes the
        // SwiftUI type checker fail to produce diagnostics.
        return content
            .nexaStyleInsetsStage(margin: edgeInsets(style.margin), padding: edgeInsets(style.padding))
            .nexaStyleFrameStage(style: style)
            .nexaStyleBackgroundStage(
                style: style,
                background: background,
                borderColor: borderColor,
                cornerRadius: cornerRadius
            )
            .nexaStyleOpacityShadowStage(style: style, shadowColor: shadowColor)
            .nexaStyleTransformStage(style: style)
            .nexaStyleClipStage(
                style: style,
                clipShape: clipShape ?? AnyShape(RoundedRectangle(cornerRadius: cornerRadius))
            )
            .nexaStyleFontStage(tintColor: tintColor, textColor: textColor, font: font)
            .nexaStyleTextEffectsStage(style: style, lineSpacing: lineSpacing)
    }
}

/// Staged style-application helpers (see `NexaPortableStyleModifier`).
/// Each stage applies at most three modifiers: longer SwiftUI chains
/// overflow the type checker on this toolchain.
private extension View {
    func nexaStyleInsetsStage(margin: EdgeInsets, padding: EdgeInsets) -> some View {
        self.padding(margin).padding(padding)
    }

    func nexaStyleFrameStage(style: NexaPortableStyleSpec) -> some View {
        self
            .frame(width: style.width.map { CGFloat($0) }, height: style.height.map { CGFloat($0) })
            .frame(
                minWidth: style.minWidth.map { CGFloat($0) },
                maxWidth: style.maxWidth.map { CGFloat($0) },
                minHeight: style.minHeight.map { CGFloat($0) },
                maxHeight: style.maxHeight.map { CGFloat($0) }
            )
    }

    func nexaStyleBackgroundStage(
        style: NexaPortableStyleSpec,
        background: Color?,
        borderColor: Color?,
        cornerRadius: CGFloat
    ) -> some View {
        self
            .background(background ?? Color.clear)
            .overlay(
                RoundedRectangle(cornerRadius: cornerRadius)
                    .strokeBorder(borderColor ?? Color.clear, lineWidth: CGFloat(style.borderWidth ?? 0))
            )
    }

    func nexaStyleOpacityShadowStage(
        style: NexaPortableStyleSpec,
        shadowColor: Color?
    ) -> some View {
        self
            .opacity(style.opacity.map { min(max($0, 0), 1) } ?? 1)
            .shadow(
                color: shadowColor ?? Color.clear,
                radius: CGFloat(style.shadow?.radius ?? 0),
                x: CGFloat(style.shadow?.x ?? 0),
                y: CGFloat(style.shadow?.y ?? 0)
            )
    }

    func nexaStyleTransformStage(style: NexaPortableStyleSpec) -> some View {
        self
            .scaleEffect(
                x: CGFloat(style.scale ?? style.scaleY ?? 1),
                y: CGFloat(style.scaleY ?? style.scale ?? 1)
            )
            .offset(y: CGFloat(style.offsetY ?? 0))
            .rotationEffect(.degrees(style.rotation ?? 0))
    }

    func nexaStyleClipStage(
        style: NexaPortableStyleSpec,
        clipShape: AnyShape
    ) -> some View {
        self
            .blur(radius: CGFloat(style.blur ?? 0))
            .clipShape(clipShape)
            .zIndex(Double(style.zIndex ?? 0))
    }

    func nexaStyleFontStage(
        tintColor: Color?,
        textColor: Color?,
        font: Font?
    ) -> some View {
        self
            .tint(tintColor)
            .font(font)
            .foregroundColor(textColor)
    }

    func nexaStyleTextEffectsStage(
        style: NexaPortableStyleSpec,
        lineSpacing: CGFloat
    ) -> some View {
        self
            .strikethrough(style.strikethrough)
            .underline(style.underline)
            .lineLimit(style.lineLimit.flatMap { $0 > 0 ? Int($0) : nil })
            .lineSpacing(lineSpacing)
            .tracking(CGFloat(style.letterSpacing ?? 0))
    }
}

/// Observes exactly one state identity's box (when present) and re-renders
/// only when that box's value changes. The outer store observation is
/// limited to structural changes (identity added or removed).
private struct NexaPortableExtractionReader<Content: View>: View {
    @ObservedObject var bindings: NexaPortableBindingStore
    let source: NexaPortableExtractionSource
    let rowIndex: Int?
    var sectionIndex: Int? = nil
    let content: (NexaPortableBindingValue?) -> Content

    init(
        bindings: NexaPortableBindingStore,
        source: NexaPortableExtractionSource,
        rowIndex: Int?,
        sectionIndex: Int? = nil,
        @ViewBuilder content: @escaping (NexaPortableBindingValue?) -> Content
    ) {
        self.bindings = bindings
        self.source = source
        self.rowIndex = rowIndex
        self.sectionIndex = sectionIndex
        self.content = content
    }

    var body: some View {
        if let box = bindings.stateBox(for: source, rowIndex: rowIndex) {
            NexaPortableStateBoxReader(box: box, source: source, rowIndex: rowIndex, sectionIndex: sectionIndex, content: content)
        } else {
            content(nil)
        }
    }
}

/// ABI 8-aware extraction application for the node host: mirrors the
/// decoder's row-aware walk (row/section element steps included).
private func nexaPortableHostApplyExtraction(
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
            guard fields.indices.contains(Int(index)) else { return nil }
            current = fields[Int(index)]
        case let (.index(index), .list(items)):
            guard items.indices.contains(Int(index)) else { return nil }
            current = items[Int(index)]
        case (.listLength, .list(let items)):
            guard position == path.count - 1,
                  let count = Int32(exactly: items.count) else { return nil }
            return .i32(count)
        case let (.enumPayload(variant), .enumValue(_, actual, payload)):
            guard actual == variant, let payload else { return nil }
            current = payload
        case (.rowItemElement, .list(let items)):
            guard items.indices.contains(rowIndex) else { return nil }
            current = items[rowIndex]
        case (.sectionRowElement, .list(let sections)):
            guard sections.indices.contains(sectionIndex),
                  case let .list(rows) = sections[sectionIndex],
                  rows.indices.contains(rowIndex) else { return nil }
            current = rows[rowIndex]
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

/// Parse a runtime color string (hex or theme-token name) into a style
/// color, mirroring the compiler's `style_color_from_text`.
private func nexaPortableStyleColorFromString(_ text: String) -> NexaPortableStyleColor? {
    if text.hasPrefix("#") {
        let hex = String(text.dropFirst())
        guard hex.count == 6 || hex.count == 8 else { return nil }
        func component(_ start: String.Index) -> UInt8? {
            UInt8(hex[start..<hex.index(start, offsetBy: 2)], radix: 16)
        }
        let start0 = hex.startIndex
        let start2 = hex.index(start0, offsetBy: 2)
        let start4 = hex.index(start0, offsetBy: 4)
        let start6 = hex.index(start0, offsetBy: 6)
        guard let r = component(start0), let g = component(start2), let b = component(start4) else {
            return nil
        }
        let a: UInt8 = hex.count == 8 ? (component(start6) ?? 255) : 255
        return .rgba(r, g, b, a)
    }
    guard !text.isEmpty, text.count <= 256,
          text.allSatisfy({ $0.isLetter || $0.isNumber || $0 == "." || $0 == "-" || $0 == "_" || $0 == ":" }) else {
        return nil
    }
    return .token(text)
}

/// Converts one scalar row item to the typed async-value channel the
/// FFI argument records carry. Composite/null/F32 items have no
/// encoding there and fail closed (`nil`).
func nexaPortableAsyncValue(fromRowItem value: NexaPortableBindingValue) -> NexaPortableAsyncValue? {
    switch value {
    case let .bool(flag): return .bool(flag)
    case let .i32(number): return .i32(number)
    case let .i64(number): return .i64(number)
    case let .f64(number): return number.isFinite ? .f64(number) : nil
    case let .utf8(text): return .utf8(text)
    case let .bytes(data): return .bytes(data)
    case .f32, .null, .composite:
        return nil
    }
}

/// ABI 9 row-argument supply (compiler-verified convention):
/// `[item, index]` inside FastList `items:`/ForEach rows and
/// `[item, index, section]` inside `sections:` rows, indices as I32.
/// The item is read from the live binding store at call time (tap),
/// so it is the row's current element after mutations/reorders.
/// Internal so the macOS-host harness can pin the supply semantics
/// without rendering.
@MainActor
func nexaPortableRowActionArguments(
    bindings: NexaPortableBindingStore,
    context: NexaPortableRowContext?
) -> [NexaPortableAsyncValue] {
    guard let context,
          let box = bindings.stateBox(for: context.collection, rowIndex: nil),
          let item = nexaPortableHostApplyExtraction(
              box.entry.value,
              path: context.collection.path + [context.sectionIndex == nil ? .rowItemElement : .sectionRowElement],
              rowIndex: context.rowIndex,
              sectionIndex: context.sectionIndex ?? 0
          ),
          let asyncItem = nexaPortableAsyncValue(fromRowItem: item) else {
        return []
    }
    var arguments: [NexaPortableAsyncValue] = [
        asyncItem,
        .i32(Int32(clamping: context.rowIndex)),
    ]
    if let sectionIndex = context.sectionIndex {
        arguments.append(.i32(Int32(clamping: sectionIndex)))
    }
    return arguments
}

/// Composite-preserving extraction walk for sectioned lists: applies
/// field/index/enum-payload steps and returns the composite value
/// itself (the scalar walk above rejects lists at the end).
private func nexaPortableHostComposite(
    _ value: NexaPortableBindingValue,
    path: [NexaPortableExtractionStep]
) -> NexaPortableCompositeValue? {
    guard case let .composite(start) = value else { return path.isEmpty ? nil : nil }
    var current = start
    for step in path {
        switch (step, current) {
        case let (.field(index), .record(_, fields)):
            guard fields.indices.contains(Int(index)) else { return nil }
            current = fields[Int(index)]
        case let (.index(index), .list(items)):
            guard items.indices.contains(Int(index)) else { return nil }
            current = items[Int(index)]
        case let (.enumPayload(variant), .enumValue(_, actual, payload)):
            guard actual == variant, let payload else { return nil }
            current = payload
        default:
            return nil
        }
    }
    return current
}

struct NexaPortableSectionRowID: Hashable {
    let section: Int
    let row: Int
}

/// ABI 8 sectioned FastList rendering (wire tag 13): one SwiftUI
/// `Section` per list-of-lists element, header templates in the
/// section header (section-index context), row templates keyed by
/// (section, row) with both indices in context for mode 3/4/5
/// extraction resolution.
private struct NexaPortableSectionsList: View {
    let collection: NexaPortableExtractionSource
    let headerTemplates: [NexaPortableNode]
    let rowTemplate: NexaPortableNode
    let bindings: NexaPortableBindingStore
    let dispatch: (UInt32, UInt64, [NexaPortableAsyncValue]) -> Void

    var body: some View {
        let counts = sectionCounts()
        List {
            ForEach(0..<counts.count, id: \.self) { section in
                Section {
                    ForEach(0..<counts[section], id: \.self) { row in
                        NexaPortableNodeHost(
                            node: rowTemplate,
                            bindings: bindings,
                            dispatch: dispatch,
                            rowIndex: row,
                            sectionIndex: section,
                            // ABI 9 sections convention: [item, index, section].
                            rowContext: NexaPortableRowContext(
                                collection: collection, rowIndex: row, sectionIndex: section)
                        )
                        .id(NexaPortableSectionRowID(section: section, row: row))
                    }
                } header: {
                    ForEach(headerTemplates) { header in
                        NexaPortableNodeHost(
                            node: header,
                            bindings: bindings,
                            dispatch: dispatch,
                            sectionIndex: section
                        )
                    }
                }
            }
        }
    }

    private func sectionCounts() -> [Int] {
        guard let box = bindings.stateBox(for: collection, rowIndex: nil),
              let composite = nexaPortableHostComposite(box.entry.value, path: collection.path),
              case let .list(sections) = composite else {
            return []
        }
        return sections.map { section in
            if case let .list(rows) = section {
                return min(rows.count, 100_000)
            }
            return 0
        }
    }
}

private struct NexaPortableStateBoxReader<Content: View>: View {
    @ObservedObject var box: NexaPortableStateBox
    let source: NexaPortableExtractionSource
    let rowIndex: Int?
    var sectionIndex: Int? = nil
    let content: (NexaPortableBindingValue?) -> Content

    var body: some View {
        content(
            nexaPortableHostApplyExtraction(
                box.entry.value, path: source.path,
                rowIndex: rowIndex ?? 0, sectionIndex: sectionIndex ?? 0
            ) ?? source.fallbackValue
        )
    }
}

private func nexaPortableSwiftUIColor(_ color: NexaPortableThemeColor) -> Color {
    Color(
        .sRGB,
        red: Double(color.red) / 255.0,
        green: Double(color.green) / 255.0,
        blue: Double(color.blue) / 255.0,
        opacity: Double(color.alpha) / 255.0
    )
}

/// A prior load, including an earlier attempt for the same URL, cannot
/// publish into a newer source's image state.
struct NexaPortableImageRequestState<Output> {
    private var request: URL?
    private var attempt: UUID?
    private var output: Output?

    mutating func begin(_ request: URL?) -> UUID {
        let nonce = UUID()
        self.request = request
        attempt = nonce
        output = nil
        return nonce
    }

    mutating func complete(_ output: Output, attempt: UUID) {
        guard self.attempt == attempt else { return }
        self.output = output
    }

    func value(for request: URL?) -> Output? {
        guard let request, self.request == request else { return nil }
        return output
    }
}

enum NexaPortableRemoteImageLimits {
    static let maxBytes = 16 * 1024 * 1024

    static func read<Bytes: AsyncSequence>(
        _ stream: Bytes,
        limit: Int = NexaPortableRemoteImageLimits.maxBytes
    ) async throws -> Data? where Bytes.Element == UInt8 {
        precondition(limit > 0)
        try Task.checkCancellation()
        var body = Data()
        let chunkSize = min(limit, 16 * 1024)
        var chunk: [UInt8] = []
        chunk.reserveCapacity(chunkSize)
        for try await byte in stream {
            guard chunk.count < limit - body.count else { return nil }
            chunk.append(byte)
            if chunk.count == chunkSize {
                try Task.checkCancellation()
                body.append(contentsOf: chunk)
                chunk.removeAll(keepingCapacity: true)
            }
        }
        try Task.checkCancellation()
        body.append(contentsOf: chunk)
        return body.isEmpty ? nil : body
    }

    static func accepts(width: Int, height: Int) -> Bool {
        (1...16_384).contains(width) && (1...16_384).contains(height) && width * height <= 16_777_216
    }

    static func hasSafeDimensions(_ data: Data) -> Bool {
        guard let source = CGImageSourceCreateWithData(
            data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary
        ), let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
           let width = properties[kCGImagePropertyPixelWidth] as? Int,
           let height = properties[kCGImagePropertyPixelHeight] as? Int else { return false }
        return accepts(width: width, height: height)
    }
}

#if canImport(UIKit)
private func nexaPortableReadRemoteImage(_ request: URL) async throws -> Data? {
    let worker = Task.detached(priority: .utility) { () throws -> Data? in
        try Task.checkCancellation()
        let (bytes, response) = try await URLSession.shared.bytes(from: request)
        defer { bytes.task.cancel() }
        guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
              response.expectedContentLength <= Int64(NexaPortableRemoteImageLimits.maxBytes),
              let data = try await NexaPortableRemoteImageLimits.read(bytes),
              NexaPortableRemoteImageLimits.hasSafeDimensions(data) else { return nil }
        try Task.checkCancellation()
        return data
    }
    return try await withTaskCancellationHandler(
        operation: { try await worker.value },
        onCancel: { worker.cancel() }
    )
}
#endif

private struct NexaPortableImageHost: View {
    let resourceURL: URL?
    var remoteURLString: String? = nil
    let fill: Bool
    let accessibilityDescription: String
    var placeholderColor: Color? = nil
    var placeholderContent: AnyView? = nil

    #if canImport(UIKit)
    @State private var remoteImage = NexaPortableImageRequestState<UIImage>()

    private var decodedPackagedImage: UIImage? {
        guard let resourceURL,
              resourceURL.isFileURL,
              FileManager.default.isReadableFile(atPath: resourceURL.path) else {
            return nil
        }
        return UIImage(contentsOfFile: resourceURL.path)
    }

    private var validatedRemoteURL: URL? {
        guard let remoteURLString, !remoteURLString.isEmpty,
              let url = URL(string: remoteURLString),
              url.scheme?.lowercased() == "https" else {
            return nil
        }
        return url
    }
    #endif

    @ViewBuilder
    private var placeholderView: some View {
        if let placeholderContent {
            placeholderContent
                .accessibilityLabel(accessibilityDescription)
                .accessibilityHidden(accessibilityDescription.isEmpty)
        } else {
            Rectangle()
                .fill(placeholderColor ?? Color.secondary.opacity(0.12))
                .accessibilityLabel(accessibilityDescription)
                .accessibilityHidden(accessibilityDescription.isEmpty)
        }
    }

    @ViewBuilder
    var body: some View {
        #if canImport(UIKit)
        let packaged = decodedPackagedImage
        let request = packaged == nil ? validatedRemoteURL : nil
        // Keep the task mounted when a placeholder becomes an image, so
        // a subsequent binding change can start a different request.
        ZStack {
            if let activeImage = packaged ?? remoteImage.value(for: request) {
                Image(uiImage: activeImage)
                    .resizable()
                    .aspectRatio(contentMode: fill ? .fill : .fit)
                    .accessibilityLabel(accessibilityDescription)
                    .accessibilityHidden(accessibilityDescription.isEmpty)
            } else {
                placeholderView
            }
        }
        .task(id: request) {
            guard !Task.isCancelled else { return }
            let attempt = remoteImage.begin(request)
            guard let request else { return }
            do {
                guard let data = try await nexaPortableReadRemoteImage(request),
                      !Task.isCancelled, let image = UIImage(data: data),
                      !Task.isCancelled else { return }
                remoteImage.complete(image, attempt: attempt)
            } catch {
                // Leave this attempt's placeholder in place.
            }
        }
        #else
        placeholderView
        #endif
    }
}

/// Mounts a complete typed app program in a native NavigationStack. Screen
/// identifiers are route identity; hook IDs dispatch through the VM host.
struct NexaPortableAppHost: View {
    let program: NexaPortableAppProgram
    let bindings: NexaPortableBindingStore
    let dispatch: (UInt32, UInt64, UInt64) -> Void
    /// Argument-carrying dispatch (ABI 9 row actions). When nil, the
    /// historical zero-argument `dispatch` serves every action and
    /// row arguments are dropped — external callers keep compiling
    /// and behaving exactly as before.
    let dispatchWithArguments: ((UInt32, UInt64, UInt64, [NexaPortableAsyncValue]) -> Void)?
    @State private var path: [UInt64]
    let sessionPath: Binding<[UInt64]>?
    private let screensByID: [UInt64: NexaPortableScreen]

    /// `initialPath` is the restored Live-handoff stack pushed above the
    /// root screen (empty = root only, the historical behavior). The
    /// caller must have validated it against this program; ids with no
    /// matching screen render nothing.
    init(
        program: NexaPortableAppProgram,
        bindings: NexaPortableBindingStore,
        initialPath: [UInt64] = [],
        sessionPath: Binding<[UInt64]>? = nil,
        dispatch: @escaping (UInt32, UInt64, UInt64) -> Void,
        dispatchWithArguments: ((UInt32, UInt64, UInt64, [NexaPortableAsyncValue]) -> Void)? = nil
    ) {
        self.program = program
        self.bindings = bindings
        self.dispatch = dispatch
        self.dispatchWithArguments = dispatchWithArguments
        self.sessionPath = sessionPath
        _path = State(initialValue: initialPath)
        screensByID = Dictionary(uniqueKeysWithValues: program.screens.map { ($0.id, $0) })
    }

    var body: some View {
        NavigationStack(path: sessionPath ?? $path) {
            Group {
                if let screen = screensByID[program.initialScreen] {
                    screenView(screen, isPushed: false)
                }
            }
            .navigationDestination(for: UInt64.self) { screenID in
                if let screen = screensByID[screenID] { screenView(screen, isPushed: true) }
            }
        }
        .onAppear {
            NexaPortableBackgroundTaskScheduler.shared.registerAndSchedule(
                tasks: program.backgroundTasks,
                dispatch: { functionID in dispatch(functionID, program.initialScreen, 0) }
            )
        }
    }

    @ViewBuilder
    private func screenView(_ screen: NexaPortableScreen, isPushed: Bool) -> some View {
        NexaPortableNodeHost(
            node: screen.content,
            bindings: bindings,
            dispatch: { functionID, cancellationScope, arguments in
                if let dispatchWithArguments {
                    dispatchWithArguments(functionID, screen.id, cancellationScope, arguments)
                } else {
                    dispatch(functionID, screen.id, cancellationScope)
                }
            }
        )
            .modifier(NexaScreenPresentationModifier(
                presentation: screen.presentation,
                title: screen.title,
                isPushed: isPushed,
                bindings: bindings,
                dispatch: { functionID, cancellationScope, arguments in
                    if let dispatchWithArguments {
                        dispatchWithArguments(functionID, screen.id, cancellationScope, arguments)
                    } else {
                        dispatch(functionID, screen.id, cancellationScope)
                    }
                }
            ))
            .modifier(NexaRouteAppearance(action: screen.onAppear) { dispatch($0, screen.id, screen.id) })
            .onDisappear { if let action = screen.onDisappear { dispatch(action, screen.id, screen.id) } }
    }
}

/// ABI 12 screen presentation: status bar and navigation title
/// configuration extracted from template markers, applied with the
/// same SwiftUI modifiers as AOT output (custom principal item for
/// title + subtitle, display mode, tint/background toolbars, back
/// button hiding).
private struct NexaScreenPresentationModifier: ViewModifier {
    let presentation: NexaPortableScreenPresentation
    let title: String
    let isPushed: Bool
    let bindings: NexaPortableBindingStore
    let dispatch: (UInt32, UInt64, [NexaPortableAsyncValue]) -> Void
    @Environment(\.dismiss) private var dismiss

    private func resolve(_ source: NexaPortableText?) -> String? {
        guard let source else { return nil }
        switch source {
        case let .constant(value):
            return value.isEmpty ? nil : value
        case let .binding(key, fallback):
            switch bindings.value(for: key) {
            case let .utf8(text): return text
            case .none: return fallback
            default: return fallback
            }
        case let .extraction(extraction, fallback):
            switch bindings.extractedValue(for: extraction, rowIndex: nil) {
            case let .utf8(text): return text
            case .none: return fallback
            default: return fallback
            }
        case .interpolated:
            return nil
        }
    }

    private func color(_ hex: String?) -> Color? {
        guard let hex, !hex.isEmpty else { return nil }
        let body = hex.hasPrefix("#") ? String(hex.dropFirst()) : hex
        guard body.count == 6 || body.count == 8,
              let value = UInt64(body, radix: 16) else { return nil }
        let r = Double((value >> (body.count == 8 ? 24 : 16)) & 0xFF) / 255
        let g = Double((value >> (body.count == 8 ? 16 : 8)) & 0xFF) / 255
        let b = Double((value >> (body.count == 8 ? 8 : 0)) & 0xFF) / 255
        let a = body.count == 8 ? Double(value & 0xFF) / 255 : 1
        return Color(red: r, green: g, blue: b, opacity: a)
    }

    func body(content: Content) -> some View {
        let searchBinding: Binding<String>? = if let query = presentation.searchQuery,
                                                 let setterID = presentation.searchQuerySetterFunctionID {
            Binding(
                get: { resolve(query) ?? "" },
                set: { newValue in dispatch(setterID, 0, [.utf8(newValue)]) }
            )
        } else {
            nil
        }
        content
            .modifier(NexaScreenBarChrome(presentation: presentation, title: title,
                                          titleText: resolve(presentation.navigationTitle),
                                          subtitleText: resolve(presentation.navigationSubtitle),
                                          backTitleText: isPushed && presentation.hidesBackButton != true
                    ? resolve(presentation.navigationBackTitle) : nil,
                                          background: color(resolve(presentation.navigationBackground)),
                                          tint: color(resolve(presentation.navigationTint)),
                                          searchBinding: searchBinding,
                                          searchPrompt: resolve(presentation.searchPrompt),
                                          bindings: bindings,
                                          dispatch: dispatch,
                                          onBack: { dismiss() }))
    }
}

private struct NexaScreenBarChrome: ViewModifier {
    let presentation: NexaPortableScreenPresentation
    let title: String
    let titleText: String?
    let subtitleText: String?
    let backTitleText: String?
    let background: Color?
    let tint: Color?
    let searchBinding: Binding<String>?
    let searchPrompt: String?
    let bindings: NexaPortableBindingStore
    let dispatch: (UInt32, UInt64, [NexaPortableAsyncValue]) -> Void
    let onBack: () -> Void

    @ViewBuilder
    private func renderNodes(_ nodes: [NexaPortableNode]) -> some View {
        if nodes.count == 1 {
            NexaPortableNodeHost(node: nodes[0], bindings: bindings, dispatch: dispatch)
        } else {
            HStack(spacing: 8) {
                ForEach(nodes) { node in
                    NexaPortableNodeHost(node: node, bindings: bindings, dispatch: dispatch)
                }
            }
        }
    }

    func body(content: Content) -> some View {
        #if os(iOS)
        let base = content
            .navigationBarTitleDisplayMode(presentation.titleDisplayLarge == true ? .large : .inline)
            .navigationBarBackButtonHidden(presentation.hidesBackButton == true || backTitleText != nil)
            .toolbar {
                if !presentation.leadingToolbarItems.isEmpty {
                    ToolbarItemGroup(placement: .navigationBarLeading) {
                        if let backTitleText {
                            Button(action: onBack) {
                                HStack(spacing: 4) {
                                    Image(systemName: "chevron.backward")
                                    Text(backTitleText)
                                }
                            }
                            .accessibilityLabel(backTitleText)
                        }
                        renderNodes(presentation.leadingToolbarItems)
                    }
                } else if let backTitleText {
                    ToolbarItem(placement: .navigationBarLeading) {
                        Button(action: onBack) {
                            HStack(spacing: 4) {
                                Image(systemName: "chevron.backward")
                                Text(backTitleText)
                            }
                        }
                        .accessibilityLabel(backTitleText)
                    }
                }
                if !presentation.customTitleContent.isEmpty {
                    ToolbarItem(placement: .principal) {
                        renderNodes(presentation.customTitleContent)
                    }
                } else if let titleText, let subtitleText {
                    ToolbarItem(placement: .principal) {
                        VStack(
                            alignment: presentation.titleLeadingAligned == true ? .leading : .center,
                            spacing: 0
                        ) {
                            Text(titleText).font(.headline).lineLimit(1)
                            Text(subtitleText).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                        }
                    }
                } else if let titleText {
                    ToolbarItem(placement: .principal) {
                        Text(titleText).font(.headline).lineLimit(1)
                    }
                }
                if !presentation.trailingToolbarItems.isEmpty {
                    ToolbarItemGroup(placement: .navigationBarTrailing) {
                        renderNodes(presentation.trailingToolbarItems)
                    }
                }
            }
            .modifier(NexaOptionalToolbarChrome(background: background, tint: tint))
            .modifier(NexaStatusBarChrome(presentation: presentation))
        if let searchBinding {
            if let searchPrompt {
                base.searchable(text: searchBinding, prompt: Text(searchPrompt))
            } else {
                base.searchable(text: searchBinding)
            }
        } else {
            base
        }
        #else
        content
        #endif
    }
}

private struct NexaOptionalToolbarChrome: ViewModifier {
    let background: Color?
    let tint: Color?

    func body(content: Content) -> some View {
        #if os(iOS)
        content
            .toolbarBackground(background ?? Color.clear, for: .navigationBar)
            .toolbarBackground(background != nil ? .visible : .automatic, for: .navigationBar)
            .tint(tint)
        #else
        content
        #endif
    }
}

/// Status bar configuration: SwiftUI has no per-screen status-bar API
/// in this host, so hidden/style map to the standard view modifiers.
private struct NexaStatusBarChrome: ViewModifier {
    let presentation: NexaPortableScreenPresentation

    func body(content: Content) -> some View {
        #if os(iOS)
        content
            .statusBarHidden(presentation.statusBarHidden == true)
            .preferredColorScheme(presentation.statusBarStyle == 1 ? .dark
                : presentation.statusBarStyle == 2 ? .light : nil)
        #else
        content
        #endif
    }
}

/// A route can reappear when a pushed screen returns. Its original
/// onAppear task has just resumed and must not push the same screen again.
private struct NexaRouteAppearance: ViewModifier {
    let action: UInt32?
    let dispatch: (UInt32) -> Void
    @State private var appeared: UInt32?

    func body(content: Content) -> some View {
        content.onAppear {
            guard let action, appeared != action else { return }
            appeared = action
            dispatch(action)
        }
    }
}

/// Per-instance handle registry mapping `ComponentRef` tokens to mounted
/// component instance IDs in the portable host.
final class NexaPortableComponentRefRegistry: @unchecked Sendable {
    static let shared = NexaPortableComponentRefRegistry()
    private let lock = NSLock()
    private var instancesByToken: [Int64: UInt64] = [:]

    func attach(token: Int64, mountedInstance: UInt64) {
        lock.lock()
        instancesByToken[token] = mountedInstance
        lock.unlock()
    }

    func detach(token: Int64, mountedInstance: UInt64) {
        lock.lock()
        if instancesByToken[token] == mountedInstance {
            instancesByToken.removeValue(forKey: token)
        }
        lock.unlock()
    }

    func mountedInstance(for token: Int64) -> UInt64? {
        lock.lock()
        defer { lock.unlock() }
        return instancesByToken[token]
    }
}

/// Registers and schedules manifest-declared portable background tasks
/// with `BGTaskScheduler` on iOS when `BackgroundTasks` is available.
final class NexaPortableBackgroundTaskScheduler: @unchecked Sendable {
    static let shared = NexaPortableBackgroundTaskScheduler()
    private let lock = NSLock()
    private var registeredIdentifiers: Set<String> = []
    private var handlers: [String: () -> Void] = [:]

    func registerAndSchedule(
        tasks: [NexaPortableBackgroundTask],
        dispatch: @escaping (UInt32) -> Void
    ) {
        guard !tasks.isEmpty else { return }
        for task in tasks {
            lock.lock()
            handlers[task.identifier] = { dispatch(task.functionID) }
            let alreadyRegistered = registeredIdentifiers.contains(task.identifier)
            if !alreadyRegistered {
                registeredIdentifiers.insert(task.identifier)
            }
            lock.unlock()
            #if canImport(BackgroundTasks) && os(iOS)
            if !alreadyRegistered {
                BGTaskScheduler.shared.register(forTaskWithIdentifier: task.identifier, using: nil) { bgTask in
                    self.lock.lock()
                    let handler = self.handlers[task.identifier]
                    self.lock.unlock()
                    handler?()
                    bgTask.setTaskCompleted(success: true)
                }
            }
            let request = BGAppRefreshTaskRequest(identifier: task.identifier)
            request.earliestBeginDate = Date(timeIntervalSinceNow: TimeInterval(max(1, task.intervalMinutes) * 60))
            try? BGTaskScheduler.shared.submit(request)
            #endif
        }
    }
}
