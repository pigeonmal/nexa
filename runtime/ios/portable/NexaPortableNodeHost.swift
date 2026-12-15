import SwiftUI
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

struct NexaPortableNodeHost: View {
    let node: NexaPortableNode
    @ObservedObject var bindings: NexaPortableBindingStore
    let dispatch: (UInt32, UInt64) -> Void
    /// Enclosing count-FastList row index for row-keyed extraction
    /// resolution; `nil` outside rows (canonical resolution).
    var rowIndex: Int? = nil
    @Environment(\.nexaPortableResourceResolver) private var resourceResolver
    @Environment(\.nexaPortableContentCatalogs) private var contentCatalogs

    @ViewBuilder
    var body: some View {
        switch node {
        case let .text(_, source):
            switch source {
            case let .extraction(extraction, fallback):
                NexaPortableExtractionReader(
                    bindings: bindings,
                    source: extraction,
                    rowIndex: rowIndex
                ) { value in
                    NexaPortableNativePrimitives.text(nexaPortableFormat(value, fallback: fallback))
                }
            case .constant, .binding:
                NexaPortableNativePrimitives.text(text(for: source))
            }
        case let .image(_, resourceKey, byteLength, sha256, fill, accessibilityDescription):
            NexaPortableImageHost(
                resourceURL: resourceResolver?.url(
                    for: resourceKey,
                    byteLength: byteLength,
                    sha256: sha256
                ),
                fill: fill,
                accessibilityDescription: accessibilityDescription,
                // Portable templates carry no color arguments (styled nodes
                // are rejected at lowering), so theming applies at this
                // native-default seam: catalog `color.placeholder` token,
                // else the historical placeholder fill.
                placeholderColor: contentCatalogs?
                    .themeColor(forToken: "color.placeholder")
                    .map(nexaPortableSwiftUIColor)
            )
        case let .column(_, spacing, children):
            NexaPortableNativePrimitives.column(spacing: spacing) {
                ForEach(children) { child in
                    NexaPortableNodeHost(node: child, bindings: bindings, dispatch: dispatch, rowIndex: rowIndex)
                }
            }
        case let .row(_, spacing, children):
            NexaPortableNativePrimitives.row(spacing: spacing) {
                ForEach(children) { child in
                    NexaPortableNodeHost(node: child, bindings: bindings, dispatch: dispatch, rowIndex: rowIndex)
                }
            }
        case let .button(_, title, functionID):
            switch title {
            case let .extraction(extraction, fallback):
                NexaPortableExtractionReader(
                    bindings: bindings,
                    source: extraction,
                    rowIndex: rowIndex
                ) { value in
                    NexaPortableNativePrimitives.button(nexaPortableFormat(value, fallback: fallback)) {
                        dispatch(functionID, node.id)
                    }
                }
            case .constant, .binding:
                NexaPortableNativePrimitives.button(text(for: title)) {
                    dispatch(functionID, node.id)
                }
            }
        case let .stack(_, children):
            NexaPortableNativePrimitives.stack {
                ForEach(children) { child in
                    NexaPortableNodeHost(node: child, bindings: bindings, dispatch: dispatch, rowIndex: rowIndex)
                }
            }
        case let .branch(_, isVisible, child):
            if isVisible {
                NexaPortableNodeHost(node: child, bindings: bindings, dispatch: dispatch, rowIndex: rowIndex)
            }
        case let .navigate(_, title, destination):
            NavigationLink(value: destination) {
                switch title {
                case let .extraction(extraction, fallback):
                    NexaPortableExtractionReader(
                        bindings: bindings,
                        source: extraction,
                        rowIndex: rowIndex
                    ) { value in
                        NexaPortableNativePrimitives.text(nexaPortableFormat(value, fallback: fallback))
                    }
                case .constant, .binding:
                    NexaPortableNativePrimitives.text(text(for: title))
                }
            }
        case let .virtualizedCount(_, count, rowTemplate):
            switch count {
            case let .extraction(extraction, _):
                NexaPortableExtractionReader(
                    bindings: bindings,
                    source: extraction,
                    rowIndex: rowIndex
                ) { value in
                    NexaPortableFastList(
                        count: count.resolvedCount(currentValue: value),
                        rowTemplate: rowTemplate,
                        bindings: bindings,
                        dispatch: dispatch
                    )
                }
            case .constant, .binding:
                NexaPortableFastList(
                    count: currentCount(for: count),
                    rowTemplate: rowTemplate,
                    bindings: bindings,
                    dispatch: dispatch
                )
            }
        }
    }

    private func text(for source: NexaPortableText) -> String {
        switch source {
        case let .constant(value):
            // Static text constants are their own localization keys; the
            // active artifact's string catalog overlays the compiled value.
            return contentCatalogs?.localizedText(value, fallback: value) ?? value
        case let .extraction(extractionSource, fallback):
            guard let value = bindings.extractedValue(
                for: extractionSource,
                rowIndex: rowIndex
            ) else { return fallback }
            switch value {
            case .null, .bytes, .composite: return fallback
            case let .bool(value): return value ? "true" : "false"
            case let .i32(value): return String(value)
            case let .i64(value): return String(value)
            case let .f32(value): return value.isFinite ? String(value) : fallback
            case let .f64(value): return value.isFinite ? String(value) : fallback
            case let .utf8(value): return value
            }
        case let .binding(key, fallback):
            guard let value = bindings.value(for: key) else { return fallback }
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
    }

    private func currentCount(for source: NexaPortableCount) -> Int {
        switch source {
        case .constant:
            return source.resolvedCount(currentValue: nil)
        case let .extraction(extractionSource, _):
            return source.resolvedCount(
                currentValue: bindings.extractedValue(
                    for: extractionSource,
                    rowIndex: rowIndex
                )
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

/// Observes exactly one state identity's box (when present) and re-renders
/// only when that box's value changes. The outer store observation is
/// limited to structural changes (identity added or removed).
private struct NexaPortableExtractionReader<Content: View>: View {
    @ObservedObject var bindings: NexaPortableBindingStore
    let source: NexaPortableExtractionSource
    let rowIndex: Int?
    let content: (NexaPortableBindingValue?) -> Content

    init(
        bindings: NexaPortableBindingStore,
        source: NexaPortableExtractionSource,
        rowIndex: Int?,
        @ViewBuilder content: @escaping (NexaPortableBindingValue?) -> Content
    ) {
        self.bindings = bindings
        self.source = source
        self.rowIndex = rowIndex
        self.content = content
    }

    var body: some View {
        if let box = bindings.stateBox(for: source, rowIndex: rowIndex) {
            NexaPortableStateBoxReader(box: box, source: source, content: content)
        } else {
            content(nil)
        }
    }
}

private struct NexaPortableStateBoxReader<Content: View>: View {
    @ObservedObject var box: NexaPortableStateBox
    let source: NexaPortableExtractionSource
    let content: (NexaPortableBindingValue?) -> Content

    var body: some View {
        content(nexaPortableApplyExtraction(box.entry.value, path: source.path) ?? source.fallbackValue)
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

private struct NexaPortableImageHost: View {    let resourceURL: URL?
    let fill: Bool
    let accessibilityDescription: String
    var placeholderColor: Color? = nil

    #if canImport(UIKit)
    private var decodedImage: UIImage? {
        guard let resourceURL,
              resourceURL.isFileURL,
              FileManager.default.isReadableFile(atPath: resourceURL.path) else {
            return nil
        }
        return UIImage(contentsOfFile: resourceURL.path)
    }
    #endif

    @ViewBuilder
    var body: some View {
        #if canImport(UIKit)
        if let decodedImage {
            Image(uiImage: decodedImage)
                .resizable()
                .aspectRatio(contentMode: fill ? .fill : .fit)
                .accessibilityLabel(accessibilityDescription)
                .accessibilityHidden(accessibilityDescription.isEmpty)
        } else {
            Rectangle()
                .fill(placeholderColor ?? Color.secondary.opacity(0.12))
                .accessibilityLabel(accessibilityDescription)
                .accessibilityHidden(accessibilityDescription.isEmpty)
        }
        #else
        Rectangle()
            .fill(placeholderColor ?? Color.secondary.opacity(0.12))
            .accessibilityLabel(accessibilityDescription)
            .accessibilityHidden(accessibilityDescription.isEmpty)
        #endif
    }
}

/// Mounts a complete typed app program in a native NavigationStack. Screen
/// identifiers are route identity; hook IDs dispatch through the VM host.
struct NexaPortableAppHost: View {
    let program: NexaPortableAppProgram
    let bindings: NexaPortableBindingStore
    let dispatch: (UInt32, UInt64, UInt64) -> Void
    @State private var path: [UInt64]

    /// `initialPath` is the restored Live-handoff stack pushed above the
    /// root screen (empty = root only, the historical behavior). The
    /// caller must have validated it against this program; ids with no
    /// matching screen render nothing.
    init(
        program: NexaPortableAppProgram,
        bindings: NexaPortableBindingStore,
        initialPath: [UInt64] = [],
        dispatch: @escaping (UInt32, UInt64, UInt64) -> Void
    ) {
        self.program = program
        self.bindings = bindings
        self.dispatch = dispatch
        _path = State(initialValue: initialPath)
    }

    private var screensByID: [UInt64: NexaPortableScreen] {
        Dictionary(uniqueKeysWithValues: program.screens.map { ($0.id, $0) })
    }

    var body: some View {
        NavigationStack(path: $path) {
            Group {
                if let screen = screensByID[program.initialScreen] {
                    screenView(screen)
                }
            }
            .navigationDestination(for: UInt64.self) { screenID in
                if let screen = screensByID[screenID] { screenView(screen) }
            }
        }
    }

    @ViewBuilder
    private func screenView(_ screen: NexaPortableScreen) -> some View {
        NexaPortableNodeHost(
            node: screen.content,
            bindings: bindings,
            dispatch: { functionID, cancellationScope in
                dispatch(functionID, screen.id, cancellationScope)
            }
        )
            .navigationTitle(screen.title)
            .onAppear { if let action = screen.onAppear { dispatch(action, screen.id, screen.id) } }
            .onDisappear { if let action = screen.onDisappear { dispatch(action, screen.id, screen.id) } }
    }
}
