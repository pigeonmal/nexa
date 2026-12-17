import Foundation

/// One step of an ABI 6 extraction path applied to a composite state value.
enum NexaPortableExtractionStep: Equatable {
    case field(UInt32)
    case index(UInt32)
    case listLength
    case enumPayload(variant: UInt32)
    /// ABI 8 (wire tag 5): the enclosing collection row's element.
    case rowItemElement
    /// ABI 8 (wire tag 6): the enclosing section row's element.
    case sectionRowElement
}

/// Typed source for an extraction binding: the base state declaration plus
/// the path/mode the host walks on every snapshot replace. `rowIndexed`
/// keys resolution by the enclosing FastList row item; canonical entries
/// remain the fallback when no item-keyed entry exists.
///
/// ABI 8 `mode` refines resolution: 0 canonical, 1 row-indexed instance,
/// 2 collection row element (path contains `.rowItemElement`), 3 section
/// row element, 4 the row index value itself, 5 the section index value.
struct NexaPortableExtractionSource: Equatable {
    let key: NexaPortableBindingKey
    let stateID: UInt32
    let owner: UInt32
    let fingerprint: Data
    let rowIndexed: Bool
    let path: [NexaPortableExtractionStep]
    /// Scalar fallback constant converted to a binding value, when the
    /// template carries one (enum-variant mismatch / index miss).
    let fallbackValue: NexaPortableBindingValue?
    /// ABI 8 extraction mode (wire mode byte); 0/1 mirror `rowIndexed`.
    var mode: UInt8 = 0
}

/// A runtime-evaluated typed value source decoded from a section-4 node
/// value (ABI 8). Used by conditional branch selectors, dynamic style
/// fields, navigation arguments, and plugin adapter arguments, where
/// the value must be re-resolved against the binding store on every
/// render rather than baked at decode time.
indirect enum NexaPortableValueSource: Equatable {
    case constant(NexaPortableBindingValue)
    case binding(NexaPortableBindingKey, fallback: NexaPortableBindingValue?)
    case extraction(NexaPortableExtractionSource)
    /// ABI 8 `when` selector: the evaluated selector's index into
    /// `cases` (or -1 for no match) selects the branch child.
    case choice(selector: NexaPortableValueSource, cases: [NexaPortableValueSource])
    /// ABI 9 conditional (wire tag 9): a Bool condition selects the
    /// then/else scalar value, re-evaluated on every render. Used as a
    /// dynamic style-field value for computed colors.
    case conditional(condition: NexaPortableValueSource, thenValue: NexaPortableValueSource, elseValue: NexaPortableValueSource)
}

/// Decoder-synthesized recognition field (never emitted by the
/// compiler) marking a collection-row list (FastList `items:` /
/// ForEach): its source is the collection extraction the row-action
/// dispatcher reads the live row item from at tap time. Count-based
/// lists never carry it, matching the compiler's zero hidden row
/// parameters for count rows.
let nexaPortableRowCollectionField: UInt8 = 230

/// One ABI 8 dynamic style field: a `style_fields` code plus the value
/// source the host substitutes into the style spec on every render.
/// Codes 200+ are host-recognition payloads (200 plugin adapter id,
/// 201.. plugin handler function ids, 210.. plugin adapter arguments,
/// 220.. navigation arguments) carried on styled wrappers; they do not
/// mutate the visual style itself.
struct NexaPortableStyleFieldValue: Equatable {
    let field: UInt8
    let source: NexaPortableValueSource
}

/// Enclosing collection-row context for host dispatch (ABI 9
/// row-argument channel): a Button action lowered inside a
/// FastList `items:`/ForEach row declares hidden parameters
/// `[item, index]`, and inside `sections:` rows `[item, index,
/// section]` (compiler-verified convention). The node host carries
/// this context into row templates and reads the item lazily from
/// the live binding store at tap time, so the dispatched value is
/// the row's current item after state updates/reorders. Count-based
/// rows never set a context (their actions take no arguments).
struct NexaPortableRowContext: Equatable {
    let collection: NexaPortableExtractionSource
    let rowIndex: Int
    let sectionIndex: Int?
}

/// One evaluated argument of an interpolated localized text.
enum NexaPortableTextArgument: Equatable {
    case constant(String)
    case binding(NexaPortableBindingKey, fallback: String)
    case extraction(NexaPortableExtractionSource, fallback: String)
}

indirect enum NexaPortableText: Equatable {
    case constant(String)
    case binding(NexaPortableBindingKey, fallback: String)
    case extraction(NexaPortableExtractionSource, fallback: String)
    /// ABI 7 interpolated localized text: `key` is the leading string
    /// constant (localization key and, when absent from the active
    /// catalog, the compiled format template); `arguments` are the binding
    /// args substituted sequentially into `{}`/`{name}` placeholders.
    case interpolated(key: String, arguments: [NexaPortableTextArgument])
}

/// One color inside a portable style spec (section-2 tag 10 payload).
enum NexaPortableStyleColor: Equatable {
    case rgba(UInt8, UInt8, UInt8, UInt8)
    case adaptive(light: [UInt8], dark: [UInt8])
    case token(String)
}

/// Bounded shadow inside a style spec: color, radius, x/y offsets.
struct NexaPortableStyleShadow: Equatable {
    var color: NexaPortableStyleColor
    var radius: Double
    var x: Double
    var y: Double
}

/// Button corner shape inside a style spec.
enum NexaPortableStyleButtonShape: Equatable {
    case capsule
    case circle
    case rounded(Double)
}

/// Canonical decoded ABI 7 `Constant::Style` payload. Every field is
/// optional (absent = native default); enum codes follow IR declaration
/// order. Edge insets are [top, bottom, leading, trailing]. Hosts apply
/// present fields in declaration order via the `.styled` node wrapper.
struct NexaPortableFastListOptions: Equatable {
    var itemExtent: Double? = nil
    var gap: Double = 0
    var reverseLayout: Bool = false
    var showDividers: Bool = true
    var hideHorizontalScrollbar: Bool = false
    var hideVerticalScrollbar: Bool = false
    var pageSnap: Bool = false

    static func parse(_ raw: String) -> Self {
        var options = Self()
        for part in raw.split(separator: ";", omittingEmptySubsequences: true) {
            let kv = part.split(separator: "=", maxSplits: 1, omittingEmptySubsequences: false)
            guard kv.count == 2 else { continue }
            let key = kv[0]
            let val = String(kv[1])
            switch key {
            case "itemExtent":
                if !val.isEmpty, let v = Double(val), v.isFinite, v > 0 { options.itemExtent = v }
            case "gap":
                if let v = Double(val), v.isFinite, v >= 0 { options.gap = v }
            case "reverse":
                options.reverseLayout = (val == "1")
            case "dividers":
                options.showDividers = (val == "1")
            case "hideH":
                options.hideHorizontalScrollbar = (val == "1")
            case "hideV":
                options.hideVerticalScrollbar = (val == "1")
            case "pageSnap":
                options.pageSnap = (val == "1")
            default:
                break
            }
        }
        return options
    }
}

struct NexaPortableStyleSpec: Equatable {
    var padding: [Double]? = nil
    var margin: [Double]? = nil
    var width: Double? = nil
    var height: Double? = nil
    var minWidth: Double? = nil
    var maxWidth: Double? = nil
    var minHeight: Double? = nil
    var maxHeight: Double? = nil
    var background: NexaPortableStyleColor? = nil
    var borderColor: NexaPortableStyleColor? = nil
    var borderWidth: Double? = nil
    var cornerRadius: Double? = nil
    var cornerRadiusBottom: Double? = nil
    var opacity: Double? = nil
    var alignment: UInt8? = nil
    var horizontalArrangement: UInt8? = nil
    var shadow: NexaPortableStyleShadow? = nil
    var scale: Double? = nil
    var scaleY: Double? = nil
    var offsetY: Double? = nil
    var fastListOptions: NexaPortableFastListOptions? = nil
    var rotation: Double? = nil
    var blur: Double? = nil
    var clipRounded: Double? = nil
    var zIndex: Int32? = nil
    var textColor: NexaPortableStyleColor? = nil
    var fontSize: Double? = nil
    var fontWeight: UInt8? = nil
    var fontStyle: UInt8? = nil
    var fontDesign: UInt8? = nil
    var fontFamily: String? = nil
    var lineLimit: Int32? = nil
    var lineHeight: Double? = nil
    var letterSpacing: Double? = nil
    var italic: Bool = false
    var underline: Bool = false
    var strikethrough: Bool = false
    var selectable: Bool = false
    var buttonStyle: UInt8? = nil
    var buttonSize: UInt8? = nil
    var buttonShape: NexaPortableStyleButtonShape? = nil
    var tint: NexaPortableStyleColor? = nil
    var glass: Bool = false
    /// ABI 8 runtime-evaluated fields (section-4 tag 8) applied over
    /// this static spec on every render by the node host.
    var dynamicFields: [NexaPortableStyleFieldValue] = []
}

enum NexaPortableCount: Equatable {
    case constant(Int)
    case binding(NexaPortableBindingKey, fallback: Int)
    case extraction(NexaPortableExtractionSource, fallback: Int)

    func resolvedCount(currentValue: NexaPortableBindingValue?) -> Int {
        switch self {
        case let .constant(value): return value
        case let .extraction(_, fallback): return fallback
        case let .binding(_, fallback):
            guard case let .i32(value) = currentValue,
                  (0...100_000).contains(value) else {
                return fallback
            }
            return Int(value)
        }
    }
}

/// Minimal recursive runtime render schema. Production bytecode refers to
/// contract IDs and register indexes rather than storing Swift closures.
indirect enum NexaPortableNode: Identifiable {
    case text(id: UInt64, value: NexaPortableText)
    case image(
        id: UInt64,
        resourceKey: String,
        byteLength: UInt64,
        sha256: Data,
        fill: Bool,
        accessibilityDescription: String,
        remoteURL: NexaPortableText? = nil,
        placeholder: NexaPortableNode? = nil
    )
    case column(id: UInt64, spacing: CGFloat, children: [NexaPortableNode])
    case row(id: UInt64, spacing: CGFloat, children: [NexaPortableNode])
    case button(id: UInt64, title: NexaPortableText, functionID: UInt32)
    case stack(id: UInt64, children: [NexaPortableNode])
    /// ABI 8 conditional/lifecycle branch (wire kind 255 Other). The
    /// source drives visibility at render time: a Bool source selects
    /// between the child's first two stack children (or renders the
    /// child when true), a `.choice` source selects one stack child by
    /// matching case index, and a constant I64 source is a lifecycle
    /// marker encoding `(tag << 32) | hookFunctionID` that always
    /// renders its child (hosts dispatch the hook at transitions).
    case branch(id: UInt64, source: NexaPortableValueSource, child: NexaPortableNode)
    case navigate(id: UInt64, title: NexaPortableText, destination: UInt64)
    /// ABI 13 preserves a rich NavigationLink label as a portable subtree.
    case navigateLabel(id: UInt64, label: NexaPortableNode, destination: UInt64)
    case virtualizedCount(id: UInt64, count: NexaPortableCount, rowTemplate: NexaPortableNode, horizontal: Bool)
    /// ABI 8 sectioned FastList (wire tag 13): `sections` is the outer
    /// list length extraction, `collection` walks to the list-of-lists
    /// value for per-section row counts, header templates render once
    /// per section (section-index context), `rowTemplate` renders per
    /// (section, row) with both indices in context.
    case virtualizedSections(
        id: UInt64,
        sections: NexaPortableCount,
        collection: NexaPortableExtractionSource,
        headerTemplates: [NexaPortableNode],
        rowTemplate: NexaPortableNode
    )
    /// ABI 7 styled node: the trailing style-constant argument of `child`
    /// (same node id), applied by the host in canonical order.
    case styled(id: UInt64, style: NexaPortableStyleSpec, child: NexaPortableNode)
    /// ABI 12 per-instance custom component handle wrapper (wire tag 30).
    case componentRef(id: UInt64, token: Int64, child: NexaPortableNode)

    var id: UInt64 {
        switch self {
        case let .text(id, _), let .column(id, _, _), let .row(id, _, _),
             let .image(id, _, _, _, _, _, _, _),
             let .button(id, _, _), let .stack(id, _), let .branch(id, _, _),
             let .navigate(id, _, _), let .navigateLabel(id, _, _), let .virtualizedCount(id, _, _, _),
             let .virtualizedSections(id, _, _, _, _),
             let .styled(id, _, _),
             let .componentRef(id, _, _): id
        }
    }
}

/// Immutable lookup installed for the exact artifact selected by the OTA
/// store. An absent key is a missing image, never a request to search another
/// slot or a global asset directory.
struct NexaPortableResolvedResource: Sendable {
    let url: URL
    let byteLength: UInt64
    let sha256: Data
}

/// One `.nxb` section-7 descriptor as decoded from the selected program.
/// The resolver and the OTA content-catalog validator both key on these
/// exact values; a frame entry that disagrees never resolves.
struct NexaPortableResourceDescriptor: Sendable, Equatable {
    let mediaType: String
    let byteLength: UInt64
    let sha256: Data

    static let imageMediaTypes: Set<String> = ["image/png", "image/jpeg", "image/webp"]
}

struct NexaPortableResourceResolver: Sendable {
    let artifactDigest: Data
    private let files: [String: NexaPortableResolvedResource]

    init(artifactDigest: Data, files: [String: NexaPortableResolvedResource]) {
        self.artifactDigest = artifactDigest
        self.files = files
    }

    func url(for resourceKey: String, byteLength: UInt64, sha256: Data) -> URL? {
        guard let resource = files[resourceKey],
              resource.byteLength == byteLength,
              resource.sha256 == sha256 else { return nil }
        return resource.url
    }
}

struct NexaPortableScreen: Identifiable {
    let id: UInt64
    let title: String
    let content: NexaPortableNode
    let onAppear: UInt32?
    let onDisappear: UInt32?
    var presentation = NexaPortableScreenPresentation()
}

struct NexaPortableBackgroundTask: Equatable, Sendable {
    let name: String
    let identifier: String
    let intervalMinutes: Int64
    let functionID: UInt32
}

/// ABI 12 screen presentation configuration extracted from template
/// marker nodes (Other tags 28 status bar / 29 navigation title).
struct NexaPortableScreenPresentation {
    // Status bar (tag 28): style code, hidden flag, static hex colors.
    var statusBarStyle: Int?
    var statusBarHidden: Bool?
    var statusBarBackground: String?
    var statusBarNavigationBackground: String?
    // Navigation title (tag 29, mask-gated fields).
    var navigationTitle: NexaPortableText?
    var navigationSubtitle: NexaPortableText?
    var navigationBackTitle: NexaPortableText?
    var hidesBackButton: Bool?
    var navigationBackground: NexaPortableText?
    var navigationTint: NexaPortableText?
    var titleDisplayLarge: Bool?
    var titleLeadingAligned: Bool?
    var searchQuery: NexaPortableText?
    var searchQuerySetterFunctionID: UInt32?
    var searchPrompt: NexaPortableText?
    var customTitleContent: [NexaPortableNode] = []
    var leadingToolbarItems: [NexaPortableNode] = []
    var trailingToolbarItems: [NexaPortableNode] = []
    var backgroundTasks: [NexaPortableBackgroundTask] = []
}

struct NexaPortableAppProgram {
    let initialScreen: UInt64
    let screens: [NexaPortableScreen]

    var backgroundTasks: [NexaPortableBackgroundTask] {
        screens.flatMap(\.presentation.backgroundTasks)
    }
}

/// Substitutes placeholders in `template` with `arguments` in order:
/// `{}` (sequential), `{name}` (named holes from the source key, also
/// sequential — the wire carries arguments positionally), and `{n}`
/// (indexed, does not advance the sequential counter). Placeholders
/// without a corresponding argument stay literal.
func nexaPortableFormatInterpolated(_ template: String, arguments: [String]) -> String {
    var output = ""
    output.reserveCapacity(template.utf8.count)
    var index = template.startIndex
    var nextSequential = 0
    while index < template.endIndex {
        let character = template[index]
        if character == "{",
           let close = template[index...].firstIndex(of: "}") {
            let inside = template[template.index(after: index)..<close]
            if let positional = Int(inside), arguments.indices.contains(positional) {
                output += arguments[positional]
                index = template.index(after: close)
                continue
            }
            if Int(inside) == nil {
                if nextSequential < arguments.count {
                    output += arguments[nextSequential]
                    nextSequential += 1
                } else {
                    output += template[index...close]
                }
                index = template.index(after: close)
                continue
            }
        }
        output.append(character)
        index = template.index(after: index)
    }
    return output
}
