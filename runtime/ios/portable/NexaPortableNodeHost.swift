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
        case let .styled(_, style, child):
            Group {
                switch child {
                case let .column(_, spacing, children):
                    NexaPortableNativePrimitives.column(
                        spacing: spacing,
                        alignment: nexaHorizontalAlignment(style.alignment)
                    ) {
                        ForEach(children) { grandchild in
                            NexaPortableNodeHost(node: grandchild, bindings: bindings, dispatch: dispatch, rowIndex: rowIndex)
                        }
                    }
                case let .row(_, spacing, children):
                    NexaPortableNativePrimitives.row(
                        spacing: spacing,
                        alignment: nexaVerticalAlignment(style.alignment)
                    ) {
                        ForEach(children) { grandchild in
                            NexaPortableNodeHost(node: grandchild, bindings: bindings, dispatch: dispatch, rowIndex: rowIndex)
                        }
                    }
                case let .stack(_, children):
                    NexaPortableNativePrimitives.stack {
                        ForEach(children) { grandchild in
                            NexaPortableNodeHost(node: grandchild, bindings: bindings, dispatch: dispatch, rowIndex: rowIndex)
                        }
                    }
                default:
                    NexaPortableNodeHost(node: child, bindings: bindings, dispatch: dispatch, rowIndex: rowIndex)
                }
            }
            .modifier(NexaPortableStyleModifier(style: style, catalogs: contentCatalogs))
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
            case .constant, .binding, .interpolated:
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
            case .constant, .binding, .interpolated:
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
                case .constant, .binding, .interpolated:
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
            return nexaPortableFormat(
                bindings.extractedValue(for: extractionSource, rowIndex: rowIndex),
                fallback: fallback
            )
        case let .binding(key, fallback):
            return nexaPortableFormat(bindings.value(for: key), fallback: fallback)
        case let .interpolated(key, arguments):
            // Catalog-present: substitute into the localized format string.
            // Absent key: compiled interpolation rendering (substitute into
            // the key constant itself, which is the compiled format).
            let template = contentCatalogs?.stringValue(forKey: key) ?? key
            let resolvedArguments = arguments.map { argument -> String in
                switch argument {
                case let .constant(value):
                    return value
                case let .binding(bindingKey, fallback):
                    return nexaPortableFormat(bindings.value(for: bindingKey), fallback: fallback)
                case let .extraction(extractionSource, fallback):
                    return nexaPortableFormat(
                        bindings.extractedValue(for: extractionSource, rowIndex: rowIndex),
                        fallback: fallback
                    )
                }
            }
            return nexaPortableFormatInterpolated(template, arguments: resolvedArguments)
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
