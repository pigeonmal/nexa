import Foundation
import SwiftUI
import UIKit

struct NexaDevAdaptiveColor {
    let light: [String: Any]
    let dark: [String: Any]
}

@MainActor
private func nexaDevColorExpression(
    _ value: Any?,
    isDark: Bool,
    store: NexaDevStateStore,
    locals: [String: Any],
    scope: String
) -> Color? {
    guard let tagged = value as? [String: Any],
          let expression = tagged[NexaDevKeys.propertyDynamic],
          !(expression is NSNull)
    else {
        return devColor(value, isDark: isDark)
    }
    let evaluated = store.evaluate(expression, locals: locals, scope: scope)
    if let adaptive = evaluated as? NexaDevAdaptiveColor {
        return devColor(["Static": isDark ? adaptive.dark : adaptive.light], isDark: isDark)
    }
    return devHexColor(store.stringify(evaluated))
}

@MainActor
private func nexaDevDoubleProperty(
    _ value: Any?,
    store: NexaDevStateStore,
    locals: [String: Any],
    scope: String
) -> Double? {
    guard let tagged = value as? [String: Any], let (kind, payload) = tagged.first else {
        return (value as? NSNumber).map { $0.doubleValue }
    }
    switch kind {
    case NexaDevKeys.propertyStatic:
        return (payload as? NSNumber).map { $0.doubleValue }
    case NexaDevKeys.propertyDynamic:
        let evaluated = store.evaluate(payload, locals: locals, scope: scope)
        if evaluated is NSNull { return nil }
        return store.number(evaluated)
    default:
        return nil
    }
}

@MainActor
private func nexaDevNumberExpression(
    _ value: Any?,
    store: NexaDevStateStore,
    locals: [String: Any],
    scope: String
) -> CGFloat? {
    nexaDevDoubleProperty(value, store: store, locals: locals, scope: scope).map { CGFloat($0) }
}

@MainActor
private func nexaDevIntProperty(
    _ value: Any?,
    store: NexaDevStateStore,
    locals: [String: Any],
    scope: String
) -> Int? {
    guard let tagged = value as? [String: Any], let (kind, payload) = tagged.first else {
        return (value as? NSNumber)?.intValue
    }
    switch kind {
    case NexaDevKeys.propertyStatic:
        return (payload as? NSNumber)?.intValue
    case NexaDevKeys.propertyDynamic:
        let evaluated = store.evaluate(payload, locals: locals, scope: scope)
        return (evaluated as? NSNumber)?.intValue
    default:
        return nil
    }
}

@MainActor
private func nexaDevInt64Property(
    _ value: Any?,
    store: NexaDevStateStore,
    locals: [String: Any],
    scope: String
) -> Int64? {
    guard let tagged = value as? [String: Any], let (kind, payload) = tagged.first else {
        if let number = value as? NSNumber { return number.int64Value }
        return value as? Int64
    }
    switch kind {
    case NexaDevKeys.propertyStatic:
        if let number = payload as? NSNumber { return number.int64Value }
        return payload as? Int64
    case NexaDevKeys.propertyDynamic:
        let evaluated = store.evaluate(payload, locals: locals, scope: scope)
        if let number = evaluated as? NSNumber { return number.int64Value }
        return evaluated as? Int64
    default:
        return nil
    }
}

@MainActor
private func nexaDevStringProperty(
    _ value: Any?,
    store: NexaDevStateStore,
    locals: [String: Any],
    scope: String
) -> String? {
    if let string = value as? String { return string }
    guard let tagged = value as? [String: Any], let (kind, payload) = tagged.first else {
        return nil
    }
    switch kind {
    case NexaDevKeys.propertyStatic:
        return payload as? String
    case NexaDevKeys.propertyDynamic:
        let evaluated = store.evaluate(payload, locals: locals, scope: scope)
        return evaluated is NSNull ? nil : store.stringify(evaluated)
    default:
        return nil
    }
}

@MainActor
private func nexaDevBoolProperty(
    _ value: Any?,
    store: NexaDevStateStore,
    locals: [String: Any],
    scope: String
) -> Bool? {
    guard let tagged = value as? [String: Any], let (kind, payload) = tagged.first else {
        return value as? Bool
    }
    switch kind {
    case NexaDevKeys.propertyStatic: return payload as? Bool
    case NexaDevKeys.propertyDynamic:
        let evaluated = store.evaluate(payload, locals: locals, scope: scope)
        return evaluated is NSNull ? nil : store.truthy(evaluated)
    default: return nil
    }
}

private func nexaDevContainsTaskLaunch(_ actions: [Any]) -> Bool {
    func containsTaskLaunch(_ value: Any) -> Bool {
        if let action = value as? [String: Any] {
            if action[NexaDevActionKind.taskLaunch] != nil { return true }
            return action.values.contains(where: containsTaskLaunch)
        }
        if let values = value as? [Any] {
            return values.contains(where: containsTaskLaunch)
        }
        return false
    }
    return actions.contains(where: containsTaskLaunch)
}

private func nexaDevNumberFlowAnimation(_ raw: Any?) -> Animation {
    guard let animation = raw as? [String: Any], let (kind, payload) = animation.first else {
        return .spring(response: 0.35, dampingFraction: 0.82)
    }
    switch kind {
    case "Spring":
        let values = payload as? [String: Any] ?? [:]
        return .spring(
            response: values["response"] as? Double ?? 0.35,
            dampingFraction: values["damping"] as? Double ?? 0.82
        )
    case "EaseIn": return .easeIn(duration: 0.3)
    case "EaseOut": return .easeOut(duration: 0.3)
    case "EaseInOut": return .easeInOut(duration: 0.3)
    case "Linear": return .linear(duration: 0.3)
    case "Tween":
        let values = payload as? [String: Any] ?? [:]
        let duration = values["duration"] as? Double ?? 0.3
        let delay = values["delay"] as? Double ?? 0
        let easingValue = values["easing"]
        let easing = easingValue as? [String: Any] ?? [:]
        let easingName = easingValue as? String ?? easing.keys.first
        let curve: Animation
        if let cubic = easing["CubicBezier"] as? [String: Any] {
            curve = .timingCurve(
                cubic["x1"] as? Double ?? 0.4,
                cubic["y1"] as? Double ?? 0,
                cubic["x2"] as? Double ?? 0.2,
                cubic["y2"] as? Double ?? 1,
                duration: duration
            )
        } else if easingName == "EaseIn" {
            curve = .easeIn(duration: duration)
        } else if easingName == "EaseOut" {
            curve = .easeOut(duration: duration)
        } else if easingName == "Linear" {
            curve = .linear(duration: duration)
        } else {
            curve = .easeInOut(duration: duration)
        }
        return delay > 0 ? curve.delay(delay) : curve
    default: return .spring(response: 0.35, dampingFraction: 0.82)
    }
}

private enum NexaDevDimension: Equatable {
    case fixed(CGFloat)
    case parentFraction(CGFloat)
    case fill
    case screenWidthFraction(CGFloat)
    case screenHeightFraction(CGFloat)
}

@MainActor
private func nexaDevDimension(
    _ raw: Any?,
    store: NexaDevStateStore? = nil,
    locals: [String: Any] = [:],
    scope: String = "app"
) -> NexaDevDimension? {
    if let value = raw as? NSNumber { return .fixed(CGFloat(value.doubleValue)) }
    if let value = raw as? String, value == "Fill" { return .fill }
    guard let tagged = raw as? [String: Any], let (kind, payload) = tagged.first else { return nil }
    if kind == "Static" {
        return nexaDevDimension(payload, store: store, locals: locals, scope: scope)
    }
    if kind == "Dynamic" {
        guard let store else { return nil }
        let evaluated = store.evaluate(payload, locals: locals, scope: scope)
        if evaluated is NSNull { return nil }
        return .fixed(CGFloat(store.number(evaluated)))
    }
    let value = (payload as? NSNumber).map { CGFloat($0.doubleValue) } ?? 0
    switch kind {
    case "Fixed": return .fixed(value)
    case "ParentFraction": return .parentFraction(value)
    case "ScreenWidthFraction": return .screenWidthFraction(value)
    case "ScreenHeightFraction": return .screenHeightFraction(value)
    default: return nil
    }
}

private func nexaDevContainsNativeScrollOwner(_ nodes: [Any]) -> Bool {
    for value in nodes {
        guard let node = value as? [String: Any],
              let kind = node.keys.first,
              let fields = node[kind] as? [String: Any] else {
            continue
        }
        if kind == NexaDevNodeKind.scrollView || kind == NexaDevNodeKind.fastList || kind == NexaDevNodeKind.form || kind == NexaDevNodeKind.keyboardAware || kind == NexaDevNodeKind.pagePager {
            return true
        }
        for key in ["children", "content", "then_body", "else_body", "sidebar", "detail"] {
            if let nested = fields[key] as? [Any], nexaDevContainsNativeScrollOwner(nested) {
                return true
            }
        }
        if let pages = fields["pages"] as? [Any] {
            for page in pages {
                if let nested = page as? [Any], nexaDevContainsNativeScrollOwner(nested) {
                    return true
                }
            }
        }
        if let cases = fields["cases"] as? [[String: Any]],
           cases.contains(where: { nexaDevContainsNativeScrollOwner($0["body"] as? [Any] ?? []) }) {
            return true
        }
    }
    return false
}

private let nexaDevFormRowMinHeight: CGFloat = __NEXA_FORM_ROW_MIN_HEIGHT__
private let nexaDevFormRowHorizontalInset: CGFloat = __NEXA_FORM_ROW_HORIZONTAL_INSET__

@MainActor
private func nexaDevTextBaseFontSize(
    _ style: [String: Any],
    store: NexaDevStateStore,
    locals: [String: Any],
    scope: String
) -> CGFloat {
    if let fontSize = nexaDevNumberExpression(style["font_size"], store: store, locals: locals, scope: scope) {
        return fontSize
    }
    switch style["font_style"] as? String {
__NEXA_SWIFT_TEXT_FONT_STYLE_SIZE_CASES__
    default:
        return CGFloat(__NEXA_DEFAULT_BODY_FONT_SIZE__)
    }
}

private func nexaDevFontFaceName(_ familyName: String, weight: String) -> String {
    switch (familyName.lowercased(), weight) {
__NEXA_FONT_FACE_CASES__
    default: return familyName
    }
}

private struct NexaDevContentSizePreferenceKey: PreferenceKey {
    static var defaultValue: [UUID: CGSize] { [:] }

    static func reduce(value: inout [UUID: CGSize], nextValue: () -> [UUID: CGSize]) {
        value.merge(nextValue()) { _, latest in latest }
    }
}

private struct NexaDevAnimateContentSizeLayout: Layout {
    var animatedSize: CGSize?

    struct Cache {}

    func makeCache(subviews: Subviews) -> Cache { Cache() }

    var animatableData: AnimatablePair<CGFloat, CGFloat> {
        get {
            guard let animatedSize else { return AnimatablePair(-1, -1) }
            return AnimatablePair(animatedSize.width, animatedSize.height)
        }
        set {
            guard newValue.first >= 0, newValue.second >= 0 else {
                animatedSize = nil
                return
            }
            animatedSize = CGSize(width: newValue.first, height: newValue.second)
        }
    }

    func sizeThatFits(
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout Cache
    ) -> CGSize {
        guard let subview = subviews.first else { return .zero }
        guard let animatedSize else { return subview.sizeThatFits(proposal) }
        return animatedSize
    }

    func placeSubviews(
        in bounds: CGRect,
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout Cache
    ) {
        guard let subview = subviews.first else { return }
        // Keep measuring against the parent's proposal while the visible
        // wrapper interpolates, so newly inserted text can widen the layout.
        subview.place(at: bounds.origin, anchor: .topLeading, proposal: proposal)
    }
}

@MainActor
private struct NexaDevAnimateContentSizeModifier: ViewModifier {
    let animation: Animation

    @State private var contentSize: CGSize?
    @State private var preferenceID = UUID()
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        NexaDevAnimateContentSizeLayout(animatedSize: contentSize) {
            content
                .transaction { transaction in
                    transaction.animation = nil
                }
                .fixedSize(horizontal: false, vertical: true)
                .background {
                    GeometryReader { geometry in
                        Color.clear.preference(
                            key: NexaDevContentSizePreferenceKey.self,
                            value: [preferenceID: geometry.size]
                        )
                    }
                }
                .onPreferenceChange(NexaDevContentSizePreferenceKey.self) { measurements in
                    guard let newSize = measurements[preferenceID],
                          newSize.width.isFinite,
                          newSize.height.isFinite else {
                        return
                    }

                    guard let contentSize else {
                        var transaction = Transaction()
                        transaction.disablesAnimations = true
                        withTransaction(transaction) {
                            self.contentSize = newSize
                        }
                        return
                    }

                    guard abs(newSize.width - contentSize.width) > 0.5
                        || abs(newSize.height - contentSize.height) > 0.5 else {
                        return
                    }
                    if reduceMotion {
                        self.contentSize = newSize
                    } else {
                        withAnimation(animation) {
                            self.contentSize = newSize
                        }
                    }
                }
        }
        .clipped()
    }
}

@MainActor
private final class NexaDevDragVelocityTracker {
    private var lastTranslation = CGSize.zero
    private var lastTime: Date?

    func update(_ value: DragGesture.Value) -> CGSize {
        defer {
            lastTranslation = value.translation
            lastTime = value.time
        }
        if #available(iOS 18.0, *) {
            return value.velocity
        }
        guard let lastTime else { return .zero }
        let elapsed = value.time.timeIntervalSince(lastTime)
        guard elapsed > 0 else { return .zero }
        return CGSize(
            width: (value.translation.width - lastTranslation.width) / elapsed,
            height: (value.translation.height - lastTranslation.height) / elapsed
        )
    }

    func reset() {
        lastTranslation = .zero
        lastTime = nil
    }
}

@MainActor
private final class NexaDevMagnificationTracker {
    private var previousMagnification = 1.0

    func consume(_ magnification: Double) -> Double? {
        guard previousMagnification > 0, magnification.isFinite else { return nil }
        let scaleFactor = magnification / previousMagnification
        previousMagnification = magnification
        return scaleFactor.isFinite ? scaleFactor : nil
    }

    func reset() {
        previousMagnification = 1.0
    }
}

@MainActor
private struct NexaDevDragGestureView<Content: View>: View {
    let enabled: Bool
    let content: Content
    let onDrag: ((Double, Double, Double, Double) -> Void)?
    let onPinch: ((Double) -> Void)?
    @State private var velocityTracker = NexaDevDragVelocityTracker()
    @State private var magnificationTracker = NexaDevMagnificationTracker()

    private var dragGesture: some Gesture {
        DragGesture()
            .onChanged { value in
                guard enabled else { return }
                let velocity = velocityTracker.update(value)
                onDrag?(
                    Double(value.translation.width),
                    Double(value.translation.height),
                    Double(velocity.width),
                    Double(velocity.height)
                )
            }
            .onEnded { _ in velocityTracker.reset() }
    }

    private var pinchGesture: some Gesture {
        MagnificationGesture()
            .onChanged { magnification in
                guard enabled,
                    let scaleFactor = magnificationTracker.consume(Double(magnification))
                else { return }
                onPinch?(scaleFactor)
            }
            .onEnded { _ in magnificationTracker.reset() }
    }

    @ViewBuilder
    var body: some View {
        if onDrag != nil, onPinch != nil {
            content
                .highPriorityGesture(dragGesture)
                .simultaneousGesture(pinchGesture)
        } else if onDrag != nil {
            content.highPriorityGesture(dragGesture)
        } else if onPinch != nil {
            content.simultaneousGesture(pinchGesture)
        } else {
            content
        }
    }
}

@MainActor
private enum NexaDevCanvasImageCache {
    private static var cache: [String: CGImage] = [:]

    static func cgImage(named name: String) -> CGImage? {
        let stem = (name as NSString).deletingPathExtension
        if let cached = cache[stem] {
            return cached
        }
        guard let image = UIImage(named: stem)?.cgImage else {
            return nil
        }
        cache[stem] = image
        return image
    }
}

@MainActor
private struct NexaDevPointerGestureView<Content: View>: View {
    let enabled: Bool
    let onPointer: (String, Double, Double, Double, Double) -> Void
    let content: Content
    @State private var active = false
    @State private var startPoint: CGPoint = .zero
    @State private var lastPoint: CGPoint = .zero
    @GestureState private var pressing = false

    var body: some View {
        content
            .highPriorityGesture(
                DragGesture(minimumDistance: 0, coordinateSpace: .local)
                    .updating($pressing) { _, state, _ in state = true }
                    .onChanged { value in
                        guard enabled else { return }
                        if !active {
                            active = true
                            startPoint = value.startLocation
                            lastPoint = value.startLocation
                            onPointer(
                                "down",
                                Double(value.startLocation.x),
                                Double(value.startLocation.y),
                                Double(value.startLocation.x),
                                Double(value.startLocation.y)
                            )
                        }
                        lastPoint = value.location
                        if value.location != value.startLocation {
                            onPointer(
                                "move",
                                Double(value.location.x),
                                Double(value.location.y),
                                Double(startPoint.x),
                                Double(startPoint.y)
                            )
                        }
                    }
                    .onEnded { value in
                        guard active else { return }
                        active = false
                        lastPoint = value.location
                        onPointer(
                            "up",
                            Double(value.location.x),
                            Double(value.location.y),
                            Double(startPoint.x),
                            Double(startPoint.y)
                        )
                    }
            )
            .onChange(of: pressing) { isPressing in
                if !isPressing && active {
                    DispatchQueue.main.async {
                        if !pressing && active {
                            active = false
                            onPointer(
                                "cancel",
                                Double(lastPoint.x),
                                Double(lastPoint.y),
                                Double(startPoint.x),
                                Double(startPoint.y)
                            )
                        }
                    }
                }
            }
    }
}

private func nexaDevTransition(_ raw: Any?) -> AnyTransition? {
    switch raw as? String {
    case "Fade": .opacity
    case "FadeSlideFromTop": .asymmetric(
        insertion: .opacity.combined(with: .move(edge: .top)),
        removal: .opacity.combined(with: .move(edge: .top))
    )
    case "SlideFromBottom": .move(edge: .bottom)
    case "SlideFromLeft": .move(edge: .leading)
    case "SlideFromRight": .move(edge: .trailing)
    case "Scale": .scale(scale: 0.0, anchor: .center)
    default: nil
    }
}

private func nexaDevUsesIconOnlyButtonLabel(_ rawLabel: Any?, comment: Any?) -> Bool {
    guard comment == nil || comment is NSNull,
          let expression = rawLabel as? [String: Any]
    else { return false }
    if let text = expression[NexaDevExprKind.literalString] as? String {
        return text.isEmpty
    }
    guard let localized = expression[NexaDevExprKind.localizedText] as? [String: Any],
          localized["comment"] == nil || localized["comment"] is NSNull,
          let value = localized["value"] as? [String: Any],
          let text = value[NexaDevExprKind.literalString] as? String
    else { return false }
    return text.isEmpty
}

private func nexaDevSharedIconSymbol(_ name: String) -> String? {
    switch name {
__NEXA_SHARED_ICON_SF_CASES__
    default: return nil
    }
}

@MainActor
private func nexaDevTabBadge(
    _ tab: [String: Any],
    store: NexaDevStateStore,
    locals: [String: Any],
    scope: String
) -> String {
    nexaDevStringProperty(tab["badge"], store: store, locals: locals, scope: scope) ?? ""
}

@MainActor
private func nexaDevIconSpec(
    _ rawIcon: Any?,
    store: NexaDevStateStore,
    locals: [String: Any],
    scope: String,
    isDark: Bool
) -> NexaIconSpec? {
    guard let raw = rawIcon, !(raw is NSNull) else { return nil }
    var iconDict = raw as? [String: Any]
    if let dict = iconDict,
       dict["source"] == nil,
       dict["shared"] == nil,
       dict["FontGlyph"] == nil,
       dict["font_glyph"] == nil,
       dict["System"] == nil,
       dict["system"] == nil,
       dict[NexaDevExprKind.icon] == nil,
       dict["IconWith"] == nil {
        iconDict = store.evaluate(raw, locals: locals, scope: scope) as? [String: Any]
    }
    guard let unwrapped = iconDict else { return nil }
    if let withSpec = unwrapped["IconWith"] as? [String: Any] {
        guard let base = nexaDevIconSpec(withSpec["base"], store: store, locals: locals, scope: scope, isDark: isDark) else {
            return nil
        }
        let description = withSpec["description"] as? String
        let size = nexaDevNumberExpression(withSpec["size"], store: store, locals: locals, scope: scope)
        let tint: Color? = {
            guard let value = withSpec["color"] as? [String: Any] else { return nil }
            if let dynamic = value["Dynamic"] {
                return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
            }
            return devColor(value, isDark: isDark)
        }()
        let layerColors = nexaDevIconLayerColors(withSpec["layer_colors"], store: store, locals: locals, scope: scope, isDark: isDark)
        return base.withOverrides(description: description, size: size, tint: tint, layerColors: layerColors)
    }
    let icon = (unwrapped[NexaDevExprKind.icon] as? [String: Any]) ?? unwrapped
    let source = icon["source"] as? [String: Any] ?? icon
    let description = icon["description"] as? String
    let size = nexaDevNumberExpression(icon["size"], store: store, locals: locals, scope: scope)
    let tint: Color? = {
        guard let value = icon["color"] as? [String: Any] else { return nil }
        if let dynamic = value["Dynamic"] {
            return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
        }
        return devColor(value, isDark: isDark)
    }()
    let layerColors = nexaDevIconLayerColors(icon["layer_colors"], store: store, locals: locals, scope: scope, isDark: isDark)
    if let glyph = (source["FontGlyph"] as? [String: Any] ?? source["font_glyph"] as? [String: Any]),
       let family = glyph["font_family"] as? String,
       let codepoint = glyph["glyph"] as? NSNumber,
       codepoint.int32Value >= 0 {
        return NexaIconSpec(
            glyph: codepoint.int32Value,
            fontFamily: family,
            description: description,
            size: size,
            tint: tint,
            layers: nexaDevIconLayers(glyph["layers"]),
            layerColors: layerColors,
            preservesColor: true
        )
    }
    let system = source["System"] as? [String: Any]
        ?? source["system"] as? [String: Any]
        ?? source
    if let shared = system["shared"] as? String,
       let symbol = nexaDevSharedIconSymbol(shared) {
        return NexaIconSpec(symbol: symbol, description: description, size: size, tint: tint, layerColors: layerColors)
    }
    return nil
}

@MainActor
private func nexaDevIconLayerColors(
    _ raw: Any?,
    store: NexaDevStateStore,
    locals: [String: Any],
    scope: String,
    isDark: Bool
) -> [Color] {
    guard let list = raw as? [[String: Any]] else { return [] }
    return list.compactMap { value in
        if let dynamic = value["Dynamic"] {
            return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
        }
        return devColor(value, isDark: isDark)
    }
}

private func nexaDevIconLayers(_ raw: Any?) -> [NexaIconLayer] {
    guard let layers = raw as? [[String: Any]] else { return [] }
    return layers.compactMap { layer in
        guard let glyph = layer["glyph"] as? NSNumber,
              let rgba = layer["rgba"] as? [NSNumber],
              rgba.count == 4 else { return nil }
        return NexaIconLayer(
            glyph: glyph.int32Value,
            color: Color(
                .sRGB,
                red: Double(rgba[0].intValue) / 255,
                green: Double(rgba[1].intValue) / 255,
                blue: Double(rgba[2].intValue) / 255,
                opacity: Double(rgba[3].intValue) / 255
            ),
            tintable: layer["tintable"] as? Bool ?? false
        )
    }
}

private enum NexaDevGlassShape {
    case circle
    case capsule
    case rounded(Double)
}

private func nexaDevTabContentWithoutToolbars(_ nodes: [Any]) -> [Any] {
    nodes.compactMap { rawNode in
        guard let tagged = rawNode as? [String: Any], let (tag, payload) = tagged.first else {
            return rawNode
        }
        guard tag != NexaDevNodeKind.toolbar else { return nil }
        guard tag == NexaDevNodeKind.layout, var fields = payload as? [String: Any] else { return rawNode }
        fields["children"] = nexaDevTabContentWithoutToolbars(fields["children"] as? [Any] ?? [])
        return [tag: fields]
    }
}

private func nexaDevTabToolbars(_ nodes: [Any]) -> [[String: Any]] {
    var toolbars: [[String: Any]] = []
    for rawNode in nodes {
        guard let tagged = rawNode as? [String: Any], let (tag, payload) = tagged.first,
              let fields = payload as? [String: Any]
        else { continue }
        if tag == NexaDevNodeKind.toolbar {
            toolbars.append(fields)
        } else if tag == NexaDevNodeKind.layout {
            toolbars.append(contentsOf: nexaDevTabToolbars(fields["children"] as? [Any] ?? []))
        }
    }
    return toolbars
}

private func nexaDevTabToolbars(_ tab: [String: Any]) -> [[String: Any]] {
    let navigationTitle = tab["navigation_title"] as? [String: Any]
    let configuredToolbars = navigationTitle?["toolbars"] as? [Any] ?? []
    if !configuredToolbars.isEmpty {
        return nexaDevTabToolbars(configuredToolbars)
    }
    return nexaDevTabToolbars(tab["children"] as? [Any] ?? [])
}

private func nexaDevContainsTabNavigationTitle(_ nodes: [Any]) -> Bool {
    for rawNode in nodes {
        guard let tagged = rawNode as? [String: Any], let (tag, payload) = tagged.first,
              let fields = payload as? [String: Any]
        else { continue }
        if tag == NexaDevNodeKind.appBottomBar {
            for tab in fields["tabs"] as? [[String: Any]] ?? [] {
                if tab["navigation_title"] is [String: Any]
                    || !nexaDevTabToolbars(tab).isEmpty {
                    return true
                }
            }
        }
        for key in ["children", "content", "then_body", "else_body", "sidebar", "detail"] {
            if let children = fields[key] as? [Any], nexaDevContainsTabNavigationTitle(children) {
                return true
            }
        }
    }
    return false
}

private func nexaDevScreenHasNavigationTitle(_ screen: [String: Any]) -> Bool {
    screen["navigation_title"] is [String: Any]
        || nexaDevContainsTabNavigationTitle(screen["body"] as? [Any] ?? [])
}

private extension View {
    @ViewBuilder
    func nexaDevGlass(tint: Color?, shape: NexaDevGlassShape) -> some View {
        if #available(iOS 26.0, *) {
            let effect = tint.map { Glass.clear.tint($0).interactive() } ?? Glass.clear.interactive()
            switch shape {
            case .circle: self.glassEffect(effect, in: Circle())
            case .capsule: self.glassEffect(effect, in: Capsule())
            case .rounded(let radius): self.glassEffect(effect, in: RoundedRectangle(cornerRadius: radius))
            }
        } else {
            switch shape {
            case .circle: self.background(.ultraThinMaterial, in: Circle())
            case .capsule: self.background(.ultraThinMaterial, in: Capsule())
            case .rounded(let radius): self.background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: radius))
            }
        }
    }


}

struct NexaDevContentSlot: @unchecked Sendable {
    let nodes: [Any]
    let scope: String
    let parameters: [String: Any]
}

struct NexaDevContentSlotKey: EnvironmentKey {
    static let defaultValue: NexaDevContentSlot? = nil
}

struct NexaDevPageRestoreRevisionKey: EnvironmentKey {
    static let defaultValue = 0
}

struct NexaDevNodeIdentityKey: EnvironmentKey {
    static let defaultValue = "root"
}

extension EnvironmentValues {
    var nexaDevContentSlot: NexaDevContentSlot? {
        get { self[NexaDevContentSlotKey.self] }
        set { self[NexaDevContentSlotKey.self] = newValue }
    }

    var nexaDevPageRestoreRevision: Int {
        get { self[NexaDevPageRestoreRevisionKey.self] }
        set { self[NexaDevPageRestoreRevisionKey.self] = newValue }
    }

    var nexaDevNodeIdentity: String {
        get { self[NexaDevNodeIdentityKey.self] }
        set { self[NexaDevNodeIdentityKey.self] = newValue }
    }

}

@MainActor
enum NexaDevFastListAxis {
    case vertical
    case horizontal
    case grid(Int)
    case adaptiveGrid(Int)
    case masonry(Int)
}

private struct NexaDevFastListRow: Identifiable {
    let id: AnyHashable
    let index: Int
    let sectionIndex: Int
    let itemIndex: Int
}

@MainActor
private struct NexaDevFastListSwipeActionContent: View {
    let nodes: [Any]
    let store: NexaDevStateStore
    let locals: [String: Any]
    let scope: String
    let isDark: Bool

    @ViewBuilder
    var body: some View {
        ForEach(nodes.indices, id: \.self) { index in
            actionButton(nodes[index])
        }
    }

    @ViewBuilder
    private func actionButton(_ rawNode: Any) -> some View {
        if let variant = rawNode as? [String: Any],
           let fields = variant[NexaDevNodeKind.button] as? [String: Any] {
            let label = store.stringify(store.evaluate(fields["label"] ?? "", locals: locals, scope: scope))
            let actions = fields["actions"] as? [Any] ?? []
            let loading = nexaDevBoolProperty(fields["loading"], store: store, locals: locals, scope: scope) ?? false
            let disabled = nexaDevBoolProperty(fields["disabled"], store: store, locals: locals, scope: scope) ?? false
            let icon = nexaDevIconSpec(fields["icon"], store: store, locals: locals, scope: scope, isDark: isDark)
            let tint: Color? = {
                guard let tintValue = fields["tint"] as? [String: Any] else { return nil }
                if let dynamic = tintValue["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                }
                return devColor(tintValue, isDark: isDark)
            }()

            let actionButton = Button(action: { store.perform(actions, scope: scope, locals: locals) }) {
                if loading {
                    ProgressView()
                } else if let icon {
                    if nexaDevUsesIconOnlyButtonLabel(fields["label"], comment: fields["comment"]) {
                        NexaIconView(icon: icon, description: "", size: 17)
                    } else {
                        Label {
                            Text(label)
                        } icon: {
                            NexaIconView(icon: icon, description: "", size: 17)
                        }
                    }
                } else {
                    Text(label)
                }
            }
            let baseButton = actionButton
                .font(.system(size: nexaDevTextBaseFontSize([:], store: store, locals: locals, scope: scope)))
                .disabled(disabled || loading)
                .tint(tint)
            // SwiftUI's swipeActions supplies the native row-action styling and
            // gesture recognizer. An explicit ButtonStyle can disable that native
            // swipe recognizer, so only pass through the supported tint override.
            baseButton
        } else {
            EmptyView()
        }
    }
}

@MainActor
struct NexaDevFastList<RowContent: View, StickyHeaderContent: View, SectionHeaderContent: View, SwipeActionContent: View>: View {
    let count: Int
    let usesPlatformList: Bool
    let showDividers: Bool
    let hideHorizontalScrollbar: Bool
    let hideVerticalScrollbar: Bool
    let axis: NexaDevFastListAxis
    let reverseLayout: Bool
    let pageSnap: Bool
    let scrollEnabled: Bool
    let rowHeight: Double?
    let spacing: Double
    let scrollPosition: Int?
    let sectionCounts: [Int]?
    let sectionOffsets: [Int]?
    let componentRef: NexaFastListRef?
    let rowKey: ((Int, Int, Int) -> AnyHashable)?
    let stickyHeader: StickyHeaderContent?
    let sectionHeader: ((Int) -> SectionHeaderContent)?
    let swipeActions: ((Int, Int, Int) -> SwipeActionContent)?
    let swipeEdge: HorizontalEdge
    let swipeAllowsFullSwipe: Bool
    let row: (Int, Int, Int) -> RowContent
    let onMove: ((IndexSet, Int) -> Void)?
    let moveEnabled: Bool
    let onScrollPositionChanged: ((Int) -> Void)?
    let onScroll: (() -> Void)?
    let onScrollBeginDrag: (() -> Void)?
    let onEndReached: (() -> Void)?
    let isRefreshing: Bool
    let onRefresh: (() -> Void)?
    @Environment(\.nexaDevPageRestoreRevision) private var pageRestoreRevision

    private func identifiedRows(
        count: Int,
        sectionIndex: Int = 0,
        flatOffset: Int = 0
    ) -> some RandomAccessCollection<NexaDevFastListRow> {
        (0..<max(0, count)).lazy.map { itemIndex in
            let index = flatOffset + itemIndex
            return NexaDevFastListRow(
                id: rowKey?(index, sectionIndex, itemIndex) ?? AnyHashable(index),
                index: index,
                sectionIndex: sectionIndex,
                itemIndex: itemIndex
            )
        }
    }

    @ViewBuilder
    private func nativeRow(_ item: NexaDevFastListRow) -> some View {
        let content = NexaNativeListRowPrimitive(
            position: item.index,
            showDividers: showDividers,
            prioritizeSwipeActions: swipeActions != nil
        ) {
            row(item.index, item.sectionIndex, item.itemIndex)
        }
        if let swipeActions {
            content.swipeActions(edge: swipeEdge, allowsFullSwipe: swipeAllowsFullSwipe) {
                swipeActions(item.index, item.sectionIndex, item.itemIndex)
            }
        } else {
            content
        }
    }

    @ViewBuilder
    var body: some View {
        if usesPlatformList {
            NexaNativeListPrimitive(
                spacing: CGFloat(spacing),
                scrollEnabled: scrollEnabled,
                hideHorizontalScrollbar: hideHorizontalScrollbar,
                hideVerticalScrollbar: hideVerticalScrollbar,
                rowCount: count,
                componentRef: componentRef
            ) {
                if let sectionCounts, let sectionOffsets {
                    ForEach(sectionCounts.indices, id: \.self) { sectionIndex in
                        let start = sectionOffsets[sectionIndex]
                        if let sectionHeader {
                            Section {
                                ForEach(identifiedRows(
                                    count: sectionCounts[sectionIndex],
                                    sectionIndex: sectionIndex,
                                    flatOffset: start
                                )) { item in
                                    nativeRow(item)
                                }
                            } header: {
                                sectionHeader(sectionIndex)
                            }
                        } else {
                            ForEach(identifiedRows(
                                count: sectionCounts[sectionIndex],
                                sectionIndex: sectionIndex,
                                flatOffset: start
                            )) { item in
                                nativeRow(item)
                            }
                        }
                    }
                } else if let onMove {
                    ForEach(identifiedRows(count: count)) { item in
                        nativeRow(item)
                    }
                    .onMove(perform: onMove)
                    .moveDisabled(!moveEnabled)
                } else {
                    ForEach(identifiedRows(count: count)) { item in
                        nativeRow(item)
                    }
                }
            }
        } else if case .vertical = axis, sectionCounts == nil {
            if let stickyHeader {
                NexaFastListPrimitive(
                    rowCount: count,
                    rowHeight: rowHeight.map { CGFloat($0) },
                    spacing: CGFloat(spacing),
                    showDividers: showDividers,
                    hideHorizontalScrollbar: hideHorizontalScrollbar,
                    hideVerticalScrollbar: hideVerticalScrollbar,
                    scrollEnabled: scrollEnabled,
                    rowKey: rowKey.map { key in { index in key(index, 0, index) } },
                    reverseLayout: reverseLayout,
                    pageSnap: pageSnap,
                    scrollPosition: scrollPosition.map(Int32.init),
                    componentRef: componentRef,
                    restoreRevision: pageRestoreRevision,
                    onScrollPositionChanged: onScrollPositionChanged,
                    isRefreshing: isRefreshing,
                    onRefresh: onRefresh,
                    onEndReached: onEndReached,
                    onScroll: onScroll,
                    onScrollBeginDrag: onScrollBeginDrag,
                    headerContent: { stickyHeader },
                    rowContent: { index in row(index, 0, index) }
                )
            } else {
                NexaFastListPrimitive(
                    rowCount: count,
                    rowHeight: rowHeight.map { CGFloat($0) },
                    spacing: CGFloat(spacing),
                    showDividers: showDividers,
                    hideHorizontalScrollbar: hideHorizontalScrollbar,
                    hideVerticalScrollbar: hideVerticalScrollbar,
                    scrollEnabled: scrollEnabled,
                    rowKey: rowKey.map { key in { index in key(index, 0, index) } },
                    reverseLayout: reverseLayout,
                    pageSnap: pageSnap,
                    scrollPosition: scrollPosition.map(Int32.init),
                    componentRef: componentRef,
                    restoreRevision: pageRestoreRevision,
                    onScrollPositionChanged: onScrollPositionChanged,
                    isRefreshing: isRefreshing,
                    onRefresh: onRefresh,
                    onEndReached: onEndReached,
                    onScroll: onScroll,
                    onScrollBeginDrag: onScrollBeginDrag,
                    rowContent: { index in row(index, 0, index) }
                )
            }
        } else if case .horizontal = axis, sectionCounts == nil {
            NexaFastHorizontalListPrimitive(
                rowCount: count,
                itemExtent: rowHeight.map { CGFloat($0) },
                spacing: CGFloat(spacing),
                hideHorizontalScrollbar: hideHorizontalScrollbar,
                hideVerticalScrollbar: hideVerticalScrollbar,
                scrollEnabled: scrollEnabled,
                rowKey: rowKey.map { key in { index in key(index, 0, index) } },
                scrollPosition: scrollPosition.map(Int32.init),
                componentRef: componentRef,
                onScrollPositionChanged: onScrollPositionChanged,
                isRefreshing: isRefreshing,
                onRefresh: onRefresh,
                onEndReached: onEndReached,
                onScroll: onScroll,
                rowContent: { index in row(index, 0, index) }
            )
        } else if case let .grid(columns) = axis, sectionCounts == nil {
            NexaFastGridListPrimitive(
                rowCount: count,
                columns: columns,
                itemHeight: rowHeight.map { CGFloat($0) },
                spacing: CGFloat(spacing),
                hideHorizontalScrollbar: hideHorizontalScrollbar,
                hideVerticalScrollbar: hideVerticalScrollbar,
                scrollEnabled: scrollEnabled,
                rowKey: rowKey.map { key in { index in key(index, 0, index) } },
                scrollPosition: scrollPosition.map(Int32.init),
                componentRef: componentRef,
                onScrollPositionChanged: onScrollPositionChanged,
                isRefreshing: isRefreshing,
                onRefresh: onRefresh,
                onEndReached: onEndReached,
                onScroll: onScroll,
                rowContent: { index in row(index, 0, index) }
            )
        } else if case let .adaptiveGrid(minCellWidth) = axis, sectionCounts == nil {
            NexaFastGridListPrimitive(
                rowCount: count,
                columns: 1,
                minCellWidth: CGFloat(minCellWidth),
                itemHeight: rowHeight.map { CGFloat($0) },
                spacing: CGFloat(spacing),
                hideHorizontalScrollbar: hideHorizontalScrollbar,
                hideVerticalScrollbar: hideVerticalScrollbar,
                scrollEnabled: scrollEnabled,
                rowKey: rowKey.map { key in { index in key(index, 0, index) } },
                scrollPosition: scrollPosition.map(Int32.init),
                componentRef: componentRef,
                onScrollPositionChanged: onScrollPositionChanged,
                isRefreshing: isRefreshing,
                onRefresh: onRefresh,
                onEndReached: onEndReached,
                onScroll: onScroll,
                rowContent: { index in row(index, 0, index) }
            )
        } else if case let .masonry(columns) = axis, sectionCounts == nil {
            NexaFastGridListPrimitive(
                rowCount: count,
                columns: columns,
                itemHeight: nil,
                spacing: CGFloat(spacing),
                hideHorizontalScrollbar: hideHorizontalScrollbar,
                hideVerticalScrollbar: hideVerticalScrollbar,
                scrollEnabled: scrollEnabled,
                rowKey: rowKey.map { key in { index in key(index, 0, index) } },
                onMove: onMove.map { move in
                    { source, target in
                        move(IndexSet(integer: source), target > source ? target + 1 : target)
                    }
                },
                moveEnabled: moveEnabled,
                masonry: true,
                scrollPosition: scrollPosition.map(Int32.init),
                componentRef: componentRef,
                onScrollPositionChanged: onScrollPositionChanged,
                isRefreshing: isRefreshing,
                onRefresh: onRefresh,
                onEndReached: onEndReached,
                onScroll: onScroll,
                rowContent: { index in row(index, 0, index) }
            )
        } else if case .vertical = axis, let sectionCounts, let sectionOffsets {
            NexaFastSectionedListPrimitive(
                sectionCount: sectionCounts.count,
                sectionCounts: sectionCounts,
                rowHeight: rowHeight.map { CGFloat($0) },
                spacing: CGFloat(spacing),
                showDividers: showDividers,
                hideHorizontalScrollbar: hideHorizontalScrollbar,
                hideVerticalScrollbar: hideVerticalScrollbar,
                scrollEnabled: scrollEnabled,
                rowKey: rowKey.map { key in
                    { sectionIndex, itemIndex in
                        let start = sectionOffsets[sectionIndex]
                        return key(start + itemIndex, sectionIndex, itemIndex)
                    }
                },
                componentRef: componentRef,
                isRefreshing: isRefreshing,
                onRefresh: onRefresh,
                headerContent: sectionHeader,
                rowContent: { sectionIndex, itemIndex in
                    let start = sectionOffsets[sectionIndex]
                    row(start + itemIndex, sectionIndex, itemIndex)
                }
            )
        }
    }
}

@MainActor
private struct NexaDevScopedRevisionView<Content: View>: View {
    @ObservedObject var revision: NexaDevScopeRevision
    @ViewBuilder var content: () -> Content

    var body: some View {
        let _ = revision.revision
        content()
    }
}

@MainActor
private struct NexaDevNodeRevisionView<Content: View>: View {
    @ObservedObject var revision: NexaDevScopeRevision
    @ViewBuilder var content: () -> Content

    var body: some View {
        let _ = revision.revision
        content()
    }
}

@MainActor
private struct NexaDevToolbarRevisionView<Content: View>: View {
    @ObservedObject var revision: NexaDevScopeRevision
    @ViewBuilder var content: () -> Content

    var body: some View {
        content().id(revision.revision)
    }
}

@MainActor
private struct NexaDevPagePagerView: View {
    let state: String
    let progressState: String?
    let showIndicator: Bool
    let pages: [[Any]]
    let module: [String: Any]
    let store: NexaDevStateStore
    let locals: [String: Any]
    let scope: String
    let identity: String

    @ObservedObject private var scopeRevision: NexaDevScopeRevision

    init(
        state: String,
        progressState: String?,
        showIndicator: Bool,
        pages: [[Any]],
        module: [String: Any],
        store: NexaDevStateStore,
        locals: [String: Any],
        scope: String,
        identity: String
    ) {
        self.state = state
        self.progressState = progressState
        self.showIndicator = showIndicator
        self.pages = pages
        self.module = module
        self.store = store
        self.locals = locals
        self.scope = scope
        self.identity = identity
        _scopeRevision = ObservedObject(wrappedValue: store.revisionObserver(for: scope))
    }

    var body: some View {
        let _ = scopeRevision.revision
        let selected = (store.value(state, scope: scope) as? NSNumber)?.intValue ?? 0
        let restoreRevision = store.pagePagerRestoreRevision(forState: state, scope: scope)
        NexaPagePagerPrimitive(
            pageCount: pages.count,
            selectedIndex: selected,
            showIndicator: showIndicator,
            onSelect: { newValue in
                let current = (store.value(state, scope: scope) as? NSNumber)?.intValue ?? 0
                if current != newValue {
                    store.setValue(state, value: newValue, scope: scope)
                }
            },
            onProgress: progressState.map { name in
                { value in store.setOutputValue(name, value: value, scope: scope) }
            }
        ) { index in
            NexaDevNodeList(
                nodes: pages[index],
                module: module,
                store: store,
                parameters: locals,
                stateScope: scope
            )
            .environment(\.nexaDevNodeIdentity, "\(identity)/page/\(index)")
            .environment(\.nexaDevPageRestoreRevision, restoreRevision)
            .environment(\.nexaSafeAreaRootFillsWidth, true)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

@MainActor
private func nexaDevNodeContainsFastList(
    _ value: Any,
    store: NexaDevStateStore,
    visitedComponents: inout Set<String>
) -> Bool {
    if let tagged = value as? [String: Any], tagged.count == 1,
       let (kind, rawPayload) = tagged.first {
        if kind == NexaDevNodeKind.fastList { return true }
        let fields = rawPayload as? [String: Any] ?? [:]
        if kind == NexaDevNodeKind.componentCall,
           let name = fields["name"] as? String,
           visitedComponents.insert(name).inserted {
            if let component = store.componentDeclaration(named: name), let body = component["body"] as? [Any],
               body.contains(where: {
                   nexaDevNodeContainsFastList($0, store: store, visitedComponents: &visitedComponents)
               }) {
                visitedComponents.remove(name)
                return true
            }
            visitedComponents.remove(name)
        }
        return fields.values.contains {
            nexaDevNodeContainsFastList($0, store: store, visitedComponents: &visitedComponents)
        }
    }
    if let nodes = value as? [Any] {
        return nodes.contains {
            nexaDevNodeContainsFastList($0, store: store, visitedComponents: &visitedComponents)
        }
    }
    if let fields = value as? [String: Any] {
        return fields.values.contains {
            nexaDevNodeContainsFastList($0, store: store, visitedComponents: &visitedComponents)
        }
    }
    return false
}

@MainActor
private struct NexaDevAnimatedWhen<Value: Hashable, Content: View>: View {
    let value: Value
    let animation: Animation
    let transition: AnyTransition
    private let content: (Value) -> Content
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var displayedValue: Value

    init(
        value: Value,
        animation: Animation,
        transition: AnyTransition,
        @ViewBuilder content: @escaping (Value) -> Content
    ) {
        self.value = value
        self.animation = animation
        self.transition = transition
        self.content = content
        self._displayedValue = State(initialValue: value)
    }

    var body: some View {
        content(displayedValue)
            .id(displayedValue)
            .transition(reduceMotion ? .identity : transition)
            .onChange(of: value) { nextValue in
                if reduceMotion {
                    displayedValue = nextValue
                } else {
                    withAnimation(animation) {
                        displayedValue = nextValue
                    }
                }
            }
    }
}

private func nexaDevTransitionStateName(_ expression: Any?) -> String? {
    guard let tagged = expression as? [String: Any] else { return nil }
    if let located = tagged[NexaDevExprKind.located] as? [String: Any] {
        return nexaDevTransitionStateName(located["expression"])
    }
    let payload = (tagged[NexaDevExprKind.state] ?? tagged[NexaDevExprKind.animatedState]) as? [Any]
    guard let name = payload?.first as? String, !name.isEmpty else { return nil }
    return name
}

private func nexaDevTransitionLocals(
    _ locals: [String: Any],
    stateName: String?,
    target: Any
) -> [String: Any] {
    guard let stateName else { return locals }
    var captured = locals
    captured[stateName] = target
    captured["__nexa_presented_animated:\(stateName)"] = target
    return captured
}

private func nexaDevProgramCacheKey(_ identity: String, _ property: String) -> String {
    let segments = identity.split(separator: "/", omittingEmptySubsequences: false)
    var stableSegments: [String] = []
    stableSegments.reserveCapacity(segments.count)
    var index = 0
    while index < segments.count {
        if segments[index] == "items",
           index + 1 < segments.count,
           Int(segments[index + 1]) != nil {
            stableSegments.append("items")
            stableSegments.append("*")
            index += 2
        } else {
            stableSegments.append(String(segments[index]))
            index += 1
        }
    }
    return "node:\(stableSegments.joined(separator: "/")):\(property)"
}

/// Boolean effective default for a contract argument, sourced from the generated
/// ComponentContract table (Track 1) instead of hand-coded literals.
@MainActor
private func nexaDevEffectiveBoolDefault(_ tag: NexaDevNodeTag, argument: String) -> Bool? {
    guard let entry = nexaDevComponentContract(for: tag).effectiveDefaults.first(where: { $0.argument == argument }),
          case .boolean(let value) = entry.value
    else { return nil }
    return value
}

/// Wire integers arrive as NSNumber; `as? Int` alone silently fails on them.
private func nexaDevWireInt(_ raw: Any?) -> Int? {
    (raw as? NSNumber)?.intValue ?? (raw as? Int)
}

// MARK: - Typed conditional style composition (no type-erased views)

@MainActor
private struct NexaDevClippedStepModifier: ViewModifier {
    let enabled: Bool
    func body(content: Content) -> some View {
        if enabled { content.clipped() } else { content }
    }
}

@MainActor
private struct NexaDevParentRelativeStepModifier: ViewModifier {
    let width: CGFloat?
    let height: CGFloat?
    let minWidth: CGFloat?
    let maxWidth: CGFloat?
    let minHeight: CGFloat?
    let maxHeight: CGFloat?
    func body(content: Content) -> some View {
        if width != nil || height != nil || minWidth != nil || maxWidth != nil || minHeight != nil || maxHeight != nil {
            content.modifier(NexaParentRelativeDimensionModifier(width: width, height: height, minWidth: minWidth, maxWidth: maxWidth, minHeight: minHeight, maxHeight: maxHeight))
        } else {
            content
        }
    }
}

@MainActor
private struct NexaDevMinMaxFrameStepModifier: ViewModifier {
    let minWidth: CGFloat?
    let maxWidth: CGFloat?
    let minHeight: CGFloat?
    let maxHeight: CGFloat?
    let alignment: Alignment
    func body(content: Content) -> some View {
        if minWidth != nil || maxWidth != nil || minHeight != nil || maxHeight != nil {
            content.frame(minWidth: minWidth, maxWidth: maxWidth, minHeight: minHeight, maxHeight: maxHeight, alignment: alignment)
        } else {
            content
        }
    }
}

@MainActor
private struct NexaDevFixedFrameStepModifier: ViewModifier {
    let width: CGFloat?
    let height: CGFloat?
    let alignment: Alignment
    func body(content: Content) -> some View {
        if let width, let height {
            content.frame(width: width, height: height, alignment: alignment)
        } else if let width {
            content.frame(width: width, alignment: alignment)
        } else if let height {
            content.frame(height: height, alignment: alignment)
        } else {
            content
        }
    }
}

/// Resolves style dimensions exactly as the former `applyViewSize` did, then
/// chains conditional frame/modifier steps without type erasure.
@MainActor
private struct NexaDevSizeModifier: ViewModifier {
    let style: [String: Any]
    let store: NexaDevStateStore
    let locals: [String: Any]
    let scope: String
    let frameAlignment: Alignment
    @Environment(\.nexaWindowMetrics) private var windowMetrics

    func body(content: Content) -> some View {
        let widthDimension = nexaDevDimension(style["width"], store: store, locals: locals, scope: scope)
        let heightDimension = nexaDevDimension(style["height"], store: store, locals: locals, scope: scope)
        let minWidthDimension = nexaDevDimension(style["min_width"], store: store, locals: locals, scope: scope)
        let maxWidthDimension = nexaDevDimension(style["max_width"], store: store, locals: locals, scope: scope)
        let minHeightDimension = nexaDevDimension(style["min_height"], store: store, locals: locals, scope: scope)
        let maxHeightDimension = nexaDevDimension(style["max_height"], store: store, locals: locals, scope: scope)
        func boundValue(_ raw: NexaDevDimension?, widthAxis: Bool, minimum: Bool) -> CGFloat? {
            guard let raw else { return nil }
            switch raw {
            case .fixed(let value): return value
            case .fill: return minimum ? 0 : .infinity
            case .screenWidthFraction(let fraction) where widthAxis: return windowMetrics.viewportSize.width * fraction
            case .screenHeightFraction(let fraction) where !widthAxis: return windowMetrics.viewportSize.height * fraction
            case .parentFraction, .screenWidthFraction, .screenHeightFraction: return nil
            }
        }
        func fixedSize(_ raw: NexaDevDimension?, widthAxis: Bool) -> CGFloat? {
            guard let raw else { return nil }
            switch raw {
            case .fixed(let value): return value
            case .screenWidthFraction(let fraction) where widthAxis: return windowMetrics.viewportSize.width * fraction
            case .screenHeightFraction(let fraction) where !widthAxis: return windowMetrics.viewportSize.height * fraction
            case .parentFraction, .fill, .screenWidthFraction, .screenHeightFraction: return nil
            }
        }
        let minWidth = boundValue(minWidthDimension, widthAxis: true, minimum: true)
            ?? (widthDimension == .fill ? 0 : nil)
        let maxWidth = boundValue(maxWidthDimension, widthAxis: true, minimum: false)
            ?? (widthDimension == .fill ? .infinity : nil)
        let minHeight = boundValue(minHeightDimension, widthAxis: false, minimum: true)
            ?? (heightDimension == .fill ? 0 : nil)
        let maxHeight = boundValue(maxHeightDimension, widthAxis: false, minimum: false)
            ?? (heightDimension == .fill ? .infinity : nil)
        func parentFraction(_ raw: NexaDevDimension?) -> CGFloat? {
            guard let raw, case .parentFraction(let value) = raw else { return nil }
            return value
        }
        return content
            .modifier(NexaDevMinMaxFrameStepModifier(
                minWidth: minWidth, maxWidth: maxWidth, minHeight: minHeight, maxHeight: maxHeight,
                alignment: frameAlignment
            ))
            .modifier(NexaDevFixedFrameStepModifier(
                width: fixedSize(widthDimension, widthAxis: true),
                height: fixedSize(heightDimension, widthAxis: false),
                alignment: frameAlignment
            ))
            .modifier(NexaDevParentRelativeStepModifier(
                width: parentFraction(widthDimension),
                height: parentFraction(heightDimension),
                minWidth: parentFraction(minWidthDimension),
                maxWidth: parentFraction(maxWidthDimension),
                minHeight: parentFraction(minHeightDimension),
                maxHeight: parentFraction(maxHeightDimension)
            ))
            .modifier(NexaDevClippedStepModifier(enabled: maxHeight != nil))
    }
}

@MainActor
private struct NexaDevOpacityStepModifier: ViewModifier {
    let opacity: CGFloat?
    func body(content: Content) -> some View {
        if let opacity { content.compositingGroup().opacity(min(1, max(0, Double(opacity)))) } else { content }
    }
}

@MainActor
private struct NexaDevScaleStepModifier: ViewModifier {
    let scaleX: CGFloat?
    let scaleY: CGFloat?
    func body(content: Content) -> some View {
        if let scaleY {
            content.scaleEffect(x: scaleX ?? 1, y: scaleY)
        } else if let scaleX {
            content.scaleEffect(scaleX)
        } else {
            content
        }
    }
}

@MainActor
private struct NexaDevOffsetYStepModifier: ViewModifier {
    let offsetY: CGFloat?
    func body(content: Content) -> some View {
        if let offsetY { content.offset(y: offsetY) } else { content }
    }
}

@MainActor
private struct NexaDevRotationStepModifier: ViewModifier {
    let degrees: Double?
    func body(content: Content) -> some View {
        if let degrees { content.rotationEffect(.degrees(degrees)) } else { content }
    }
}

@MainActor
private struct NexaDevShadowStepModifier: ViewModifier {
    let color: Color?
    let radius: CGFloat?
    let x: CGFloat
    let y: CGFloat
    func body(content: Content) -> some View {
        if let color, let radius {
            content.shadow(color: color, radius: radius, x: x, y: y)
        } else {
            content
        }
    }
}

@MainActor
private struct NexaDevBlurStepModifier: ViewModifier {
    let radius: CGFloat?
    func body(content: Content) -> some View {
        if let radius { content.blur(radius: radius) } else { content }
    }
}

@MainActor
private struct NexaDevClipRoundedStepModifier: ViewModifier {
    let radius: Double?
    func body(content: Content) -> some View {
        if let radius { content.clipShape(RoundedRectangle(cornerRadius: radius)) } else { content }
    }
}

@MainActor
private struct NexaDevZIndexStepModifier: ViewModifier {
    let zIndex: Double?
    func body(content: Content) -> some View {
        if let zIndex { content.zIndex(zIndex) } else { content }
    }
}

@MainActor
private struct NexaDevGlassStepModifier: ViewModifier {
    let tint: Color?
    let shape: NexaDevGlassShape?
    func body(content: Content) -> some View {
        if let shape { content.nexaDevGlass(tint: tint, shape: shape) } else { content }
    }
}

@MainActor
private struct NexaDevAnimateContentSizeStepModifier: ViewModifier {
    let animation: Animation?
    func body(content: Content) -> some View {
        if let animation { content.modifier(NexaDevAnimateContentSizeModifier(animation: animation)) } else { content }
    }
}

@MainActor
private struct NexaDevBackgroundStepModifier: ViewModifier {
    let color: Color?
    func body(content: Content) -> some View {
        if let color { content.background(color, ignoresSafeAreaEdges: []) } else { content }
    }
}

@MainActor
private struct NexaDevCornerClipStepModifier: ViewModifier {
    let hasCornerRadius: Bool
    let cornerRadius: CGFloat
    let bottomCornerRadius: CGFloat?
    func body(content: Content) -> some View {
        if let bottomCornerRadius {
            content.clipShape(UnevenRoundedRectangle(cornerRadii: RectangleCornerRadii(
                topLeading: cornerRadius,
                bottomLeading: bottomCornerRadius,
                bottomTrailing: bottomCornerRadius,
                topTrailing: cornerRadius
            )))
        } else if hasCornerRadius {
            content.clipShape(RoundedRectangle(cornerRadius: cornerRadius))
        } else {
            content
        }
    }
}

@MainActor
private struct NexaDevBorderOverlayStepModifier: ViewModifier {
    let hasCornerRadius: Bool
    let cornerRadius: CGFloat
    let bottomCornerRadius: CGFloat?
    let borderWidth: CGFloat?
    let border: Color?
    func body(content: Content) -> some View {
        if hasCornerRadius {
            if let bottomCornerRadius {
                let shape = UnevenRoundedRectangle(cornerRadii: RectangleCornerRadii(
                    topLeading: cornerRadius,
                    bottomLeading: bottomCornerRadius,
                    bottomTrailing: bottomCornerRadius,
                    topTrailing: cornerRadius
                ))
                if let borderWidth, let border {
                    content.overlay(shape.stroke(border, lineWidth: borderWidth))
                } else {
                    content
                }
            } else if let borderWidth, let border {
                content.overlay(RoundedRectangle(cornerRadius: cornerRadius).stroke(border, lineWidth: borderWidth))
            } else {
                content
            }
        } else if let borderWidth, let border {
            content.overlay(RoundedRectangle(cornerRadius: cornerRadius).stroke(border, lineWidth: borderWidth))
        } else {
            content
        }
    }
}

@MainActor
private struct NexaDevImageFillStepModifier: ViewModifier {
    let enabled: Bool
    func body(content: Content) -> some View {
        if enabled { content.frame(maxWidth: .infinity).clipped() } else { content }
    }
}

@MainActor
private struct NexaDevShapeAnimationStepModifier: ViewModifier {
    let animation: Animation?
    let value: CGSize
    func body(content: Content) -> some View {
        if let animation { content.animation(animation, value: value) } else { content }
    }
}

@MainActor
private struct NexaDevTextFixedSizeStepModifier: ViewModifier {
    let enabled: Bool
    func body(content: Content) -> some View {
        if enabled { content.fixedSize(horizontal: true, vertical: false) } else { content }
    }
}

/// Effects chain shared by general surface styling and Text styling. Resolves
/// values from `style` exactly as the former imperative code did.
@MainActor
private struct NexaDevEffectsModifier: ViewModifier {
    let style: [String: Any]
    let store: NexaDevStateStore
    let locals: [String: Any]
    let scope: String
    @Environment(\.colorScheme) private var colorScheme

    func body(content: Content) -> some View {
        let effects = style["effects"] as? [String: Any] ?? [:]
        let opacityValue = nexaDevNumberExpression(style["opacity"], store: store, locals: locals, scope: scope)
        let scaleX = nexaDevNumberExpression(effects["scale"], store: store, locals: locals, scope: scope)
        let scaleY = nexaDevNumberExpression(effects["scale_y"], store: store, locals: locals, scope: scope)
        let shadow = effects["shadow"] as? [String: Any]
        let shadowColor = shadow.flatMap { nexaDevColorExpression($0["color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) }
        let shadowRadius = shadow.flatMap { nexaDevNumberExpression($0["radius"], store: store, locals: locals, scope: scope) }
        let glass = effects["glass"] as? [String: Any]
        let glassShape: NexaDevGlassShape? = glass.map { glass in
            let shapeValue = glass["shape"] as? [String: Any] ?? [:]
            if shapeValue["Circle"] != nil { return .circle }
            if let radius = shapeValue["Rounded"] as? Double { return .rounded(radius) }
            return .capsule
        }
        let glassTint = glass.flatMap { nexaDevColorExpression($0["tint"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) }
        return content
            .modifier(NexaDevOpacityStepModifier(opacity: opacityValue != nil && opacityValue != 1 ? opacityValue : nil))
            .modifier(NexaDevScaleStepModifier(scaleX: scaleX, scaleY: scaleY))
            .modifier(NexaDevOffsetYStepModifier(offsetY: nexaDevNumberExpression(effects["offset_y"], store: store, locals: locals, scope: scope)))
            .modifier(NexaDevRotationStepModifier(degrees: nexaDevDoubleProperty(effects["rotation"], store: store, locals: locals, scope: scope)))
            .modifier(NexaDevShadowStepModifier(
                color: shadowColor,
                radius: shadowRadius,
                x: shadow.flatMap { nexaDevNumberExpression($0["x"], store: store, locals: locals, scope: scope) } ?? 0,
                y: shadow.flatMap { nexaDevNumberExpression($0["y"], store: store, locals: locals, scope: scope) } ?? 0
            ))
            .modifier(NexaDevBlurStepModifier(radius: nexaDevNumberExpression(effects["blur"], store: store, locals: locals, scope: scope)))
            .modifier(NexaDevClipRoundedStepModifier(radius: effects["clip_rounded"] as? Double))
            .modifier(NexaDevZIndexStepModifier(zIndex: nexaDevIntProperty(effects["z_index"], store: store, locals: locals, scope: scope).map(Double.init)))
            .modifier(NexaDevGlassStepModifier(tint: glassTint, shape: glassShape))
    }
}

/// Surface/background/corner/border + effects, replacing `applyViewSurfaceAndEffects`.
@MainActor
private struct NexaDevSurfaceModifier: ViewModifier {
    let style: [String: Any]
    let store: NexaDevStateStore
    let locals: [String: Any]
    let scope: String
    @Environment(\.colorScheme) private var colorScheme

    func body(content: Content) -> some View {
        let animationValue: Animation? = {
            guard let rawAnimation = style["animation"], !(rawAnimation is NSNull) else { return nil }
            return nexaDevAnimation(rawAnimation)
        }()
        let cornerRadiusValue = nexaDevNumberExpression(style["corner_radius"], store: store, locals: locals, scope: scope)
        let bottomCornerRadius = nexaDevNumberExpression(style["corner_radius_bottom"], store: store, locals: locals, scope: scope)
        let borderWidth = nexaDevNumberExpression(style["border_width"], store: store, locals: locals, scope: scope)
        let cornerRadius = cornerRadiusValue ?? 0
        let hasCornerRadius = cornerRadiusValue != nil || bottomCornerRadius != nil
        let borderColor = nexaDevColorExpression(style["border_color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope)
        return content
            .modifier(NexaDevAnimateContentSizeStepModifier(animation: animationValue))
            .modifier(NexaDevBackgroundStepModifier(color: nexaDevColorExpression(style["background"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope)))
            .modifier(NexaDevCornerClipStepModifier(hasCornerRadius: hasCornerRadius, cornerRadius: cornerRadius, bottomCornerRadius: bottomCornerRadius))
            .modifier(NexaDevBorderOverlayStepModifier(
                hasCornerRadius: hasCornerRadius,
                cornerRadius: cornerRadius,
                bottomCornerRadius: bottomCornerRadius,
                borderWidth: borderWidth,
                border: borderColor
            ))
            .modifier(NexaDevEffectsModifier(style: style, store: store, locals: locals, scope: scope))
    }
}

/// Full general style (size + surface), replacing `applyViewStyle`.
@MainActor
private struct NexaDevGeneralStyleModifier: ViewModifier {
    let style: [String: Any]
    let store: NexaDevStateStore
    let locals: [String: Any]
    let scope: String
    let frameAlignment: Alignment

    func body(content: Content) -> some View {
        content
            .modifier(NexaDevSizeModifier(style: style, store: store, locals: locals, scope: scope, frameAlignment: frameAlignment))
            .modifier(NexaDevSurfaceModifier(style: style, store: store, locals: locals, scope: scope))
    }
}

@MainActor
private func nexaDevApplyViewSize<V: View>(
    _ view: V, style: [String: Any], frameAlignment: Alignment = .center,
    locals: [String: Any], scope: String, store: NexaDevStateStore
) -> some View {
    view.modifier(NexaDevSizeModifier(style: style, store: store, locals: locals, scope: scope, frameAlignment: frameAlignment))
}

@MainActor
private func nexaDevApplyViewSurfaceAndEffects<V: View>(
    _ view: V, style: [String: Any], locals: [String: Any], scope: String, store: NexaDevStateStore
) -> some View {
    view.modifier(NexaDevSurfaceModifier(style: style, store: store, locals: locals, scope: scope))
}

@MainActor
private func nexaDevApplyViewStyle<V: View>(
    _ view: V, style: [String: Any], frameAlignment: Alignment = .center,
    locals: [String: Any], scope: String, store: NexaDevStateStore
) -> some View {
    view.modifier(NexaDevGeneralStyleModifier(style: style, store: store, locals: locals, scope: scope, frameAlignment: frameAlignment))
}

/// FastList uses concrete SwiftUI composition for built-in row constructs. Runtime
/// plugin components keep their established erased bridge until generated typed slots exist.
@MainActor
private func nexaDevFastListTypedSubsetSupports(
    _ nodes: [Any],
    store: NexaDevStateStore
) -> Bool {
    let textStyleKeys: Set<String> = [
        "alignment", "color", "font_design", "font_family", "font_size",
        "font_style", "font_weight", "italic", "letter_spacing", "line_height",
        "line_limit", "opacity", "padding", "selectable", "strikethrough",
        "underline", "effects", "reveal", "number_flow",
    ]
    let inertTextEffectKeys: Set<String> = [
        "scale", "scale_y", "offset_y", "rotation", "shadow", "blur",
        "clip_rounded", "z_index", "glass",
    ]
    let layoutStyleKeys: Set<String> = ["alignment", "horizontal_arrangement"]

    func hasOnlyFields(_ fields: [String: Any], keys: Set<String>) -> Bool {
        fields.keys.allSatisfy(keys.contains)
    }

    func childNodes(_ fields: [String: Any], _ key: String) -> [Any]? {
        guard let raw = fields[key] else { return nil }
        return raw as? [Any]
    }

    func styleUsesOnly(_ value: Any?, keys: Set<String>) -> Bool {
        guard let style = value as? [String: Any] else { return value == nil || value is NSNull }
        return hasOnlyFields(style, keys: keys)
    }

    func supports(_ rawNode: Any, remainingDepth: Int) -> Bool {
        guard remainingDepth > 0,
              let tagged = rawNode as? [String: Any],
              tagged.count == 1,
              let (kind, rawFields) = tagged.first,
              let tag = store.nodeTag(for: rawNode, wireName: kind)
        else { return false }
        guard let fields = rawFields as? [String: Any] else { return false }
        switch tag {
        case .text:
            guard hasOnlyFields(fields, keys: [NexaDevTextProperty.value, NexaDevTextProperty.style])
            else { return false }
            let style = fields[NexaDevTextProperty.style] as? [String: Any] ?? [:]
            guard styleUsesOnly(style, keys: textStyleKeys) else { return false }
            if let padding = style["padding"], !(padding is Double || padding is NSNull) {
                return false
            }
            if let effects = style["effects"], !(effects is NSNull) {
                guard let effects = effects as? [String: Any],
                      effects.keys.allSatisfy(inertTextEffectKeys.contains),
                      effects.values.allSatisfy({ $0 is NSNull }) else { return false }
            }
            for key in ["reveal", "number_flow"] {
                if let value = style[key], !(value is NSNull) { return false }
            }
            return true
        case .button:
            return hasOnlyFields(fields, keys: [
                NexaDevButtonProperty.label,
                NexaDevButtonProperty.icon,
                NexaDevButtonProperty.loading,
                NexaDevButtonProperty.disabled,
                NexaDevButtonProperty.style,
                NexaDevButtonProperty.size,
                NexaDevButtonProperty.shape,
                NexaDevButtonProperty.tint,
                NexaDevButtonProperty.glass,
                NexaDevButtonProperty.accessibilityLabel,
                NexaDevButtonProperty.actions,
                "comment",
            ])
        case .textInput:
            // Text input is a concrete Nexa primitive. Keep the FastList
            // adapter limited to its statically described native options.
            return hasOnlyFields(fields, keys: [
                "state", "placeholder", "max_length", "on_change", "on_focus", "focused",
                "component_ref", "actions", "keyboard", "capitalization", "autofill",
                "return_key", "secure", "multiline", "searchable", "font_size", "font_family",
                "font", "text_color", "placeholder_color", "clearable", "min_lines", "max_lines",
                "autocorrect",
            ])
        case .layout:
            guard hasOnlyFields(fields, keys: [
                NexaDevLayoutProperty.kind,
                NexaDevLayoutProperty.gap,
                NexaDevLayoutProperty.style,
                NexaDevLayoutProperty.children,
                "alignment",
            ])
            else { return false }
            let kind = fields[NexaDevLayoutProperty.kind] as? String
            guard kind == NexaDevLayoutKind.column
                || kind == NexaDevLayoutKind.row
                || kind == NexaDevLayoutKind.stack,
                  styleUsesOnly(fields[NexaDevLayoutProperty.style], keys: layoutStyleKeys)
            else { return false }
            guard let children = childNodes(fields, NexaDevLayoutProperty.children) else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .viewInsets:
            guard hasOnlyFields(fields, keys: ["child", "padding", "margin"]),
                  let child = fields["child"]
            else { return false }
            func insetFieldsAreTyped(_ value: Any?) -> Bool {
                guard let value else { return true }
                if value is NSNull { return true }
                guard let values = value as? [String: Any] else { return false }
                return hasOnlyFields(values, keys: ["top", "leading", "bottom", "trailing"])
            }
            return insetFieldsAreTyped(fields["padding"])
                && insetFieldsAreTyped(fields["margin"])
                && supports(child, remainingDepth: remainingDepth - 1)
        case .safeAreaInset:
            guard hasOnlyFields(fields, keys: ["plan", "children", "content"]),
                  let plan = fields["plan"] as? [String: Any],
                  hasOnlyFields(plan, keys: ["edge", "scroll_owner"])
            else { return false }
            guard let children = childNodes(fields, "children"),
                  let attached = childNodes(fields, "content") else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
                && attached.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .scrollHeader:
            guard hasOnlyFields(fields, keys: ["plan", "header", "children"]),
                  let plan = fields["plan"] as? [String: Any],
                  hasOnlyFields(plan, keys: ["behavior", "collapsed_height"])
            else { return false }
            guard let header = childNodes(fields, "header"),
                  let children = childNodes(fields, "children") else { return false }
            return header.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
                && children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .appearance:
            guard hasOnlyFields(fields, keys: ["mode", "children"]) else { return false }
            guard let children = childNodes(fields, "children") else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .ifNode:
            guard hasOnlyFields(fields, keys: [
                "condition", "then_body", "else_body", "transition", "transition_animation",
            ])
            else { return false }
            let transition = fields["transition"]
            let animation = fields["transition_animation"]
            guard transition == nil || transition is NSNull,
                  animation == nil || animation is NSNull
            else { return false }
            guard let thenBody = childNodes(fields, "then_body"),
                  let elseBody = childNodes(fields, "else_body") else { return false }
            return thenBody.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
                && elseBody.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .spacer:
            return hasOnlyFields(fields, keys: ["width", "height"])
        case .divider:
            return hasOnlyFields(fields, keys: ["thickness", "color"])
        case .shape:
            return hasOnlyFields(fields, keys: [
                NexaDevShapeProperty.shape,
                NexaDevShapeProperty.width,
                NexaDevShapeProperty.height,
                NexaDevShapeProperty.offsetX,
                NexaDevShapeProperty.offsetY,
                NexaDevShapeProperty.fill,
                NexaDevShapeProperty.animation,
            ])
        case .progressBar:
            return hasOnlyFields(fields, keys: ["progress", NexaDevKeys.style])
                && styleUsesOnly(fields[NexaDevKeys.style], keys: ["tint", "track_color", "thickness", "corner_radius"])
        case .progressRing:
            return hasOnlyFields(fields, keys: ["progress", NexaDevKeys.style])
                && styleUsesOnly(fields[NexaDevKeys.style], keys: ["tint", "track_color", "size", "thickness"])
        case .icon:
            return hasOnlyFields(fields, keys: ["icon"])
        case .systemIcon:
            return hasOnlyFields(fields, keys: ["icon", "description", "size", "tint"])
        case .fontIcon:
            return hasOnlyFields(fields, keys: ["glyph", "font_family", "description", "size", "tint", "layers", "layer_colors"])
        case .linearGradient:
            return hasOnlyFields(fields, keys: ["start_color", "end_color", "direction", "height"])
        case .switchNode:
            return hasOnlyFields(fields, keys: ["state", "label", "on_change"])
        case .slider:
            return hasOnlyFields(fields, keys: [
                "state", "min", "max", "step", "show_step_indicators", "tint", "track_color",
                "thumb_color", "track_height", "thumb_size", "hit_slop", "on_change", "on_editing_changed",
            ])
        case .segmentedControl:
            return hasOnlyFields(fields, keys: [
                "state", "items", "tint", "background", "text_color", "selected_text_color", "font_size",
                "font_weight", "height", "corner_radius", "animation", "border_color", "border_width",
            ])
        case .picker:
            return hasOnlyFields(fields, keys: ["state", "items", "item_icons", "icon", "label", "tint"])
        case .pickerDate:
            return hasOnlyFields(fields, keys: ["props", "timestamp_state", "start_timestamp_state", "end_timestamp_state", "picker_type", "style", "selection", "minimum", "maximum", "tint", "text_color", "background_color", "picker_background_color", "border_color", "border_width", "corner_radius", "locale", "time_zone", "is_24_hour", "enabled", "accessibility_label"])
        case .forEach:
            guard hasOnlyFields(fields, keys: [NexaDevForEachProperty.collection, NexaDevForEachProperty.item, NexaDevForEachProperty.index, NexaDevForEachProperty.children]) else { return false }
            guard let children = childNodes(fields, NexaDevForEachProperty.children) else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .selectionScope:
            guard hasOnlyFields(fields, keys: [NexaDevKeys.selectionBinding, NexaDevKeys.selectionSelector, NexaDevKeys.children]) else { return false }
            guard let children = childNodes(fields, NexaDevKeys.children) else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .nativeComponentCall:
            guard hasOnlyFields(fields, keys: ["namespace", "name", "arguments", "event_handlers", NexaDevKeys.componentRef, "children"]) else { return false }
            guard let children = childNodes(fields, "children") else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .contentUnavailable:
            return hasOnlyFields(fields, keys: ["title", "description", "icon", "title_color", "description_color", "icon_tint", "background"])
        case .link:
            guard hasOnlyFields(fields, keys: ["url", "children"]) else { return false }
            guard let children = childNodes(fields, "children") else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .accessibility:
            guard hasOnlyFields(fields, keys: ["label", "hint", "value", "role", "children"]) else { return false }
            guard let children = childNodes(fields, "children") else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .sharedTransition:
            guard hasOnlyFields(fields, keys: ["child", "source", "kind", "id"]), let child = fields["child"] else { return false }
            return supports(child, remainingDepth: remainingDepth - 1)
        case .image:
            // Image surface rendering is typed for rows when callers use the
            // unstyled primitive API. Styled images stay on the compatibility
            // path until their modifiers can be composed without type erasure.
            return hasOnlyFields(fields, keys: [
                "source", "description", "fit", "scale", "placeholder",
                "show_loading_indicator", "auto_replay",
            ])
        case .whenNode:
            guard hasOnlyFields(fields, keys: [
                "value", "cases", "else_body", "transition", "transition_animation",
            ]) else { return false }
            let transition = fields["transition"]
            let animation = fields["transition_animation"]
            guard transition == nil || transition is NSNull,
                  animation == nil || animation is NSNull
            else { return false }
            guard let rawCases = fields["cases"], let cases = rawCases as? [[String: Any]],
                  let elseBody = childNodes(fields, "else_body") else { return false }
            guard cases.allSatisfy({
                hasOnlyFields($0, keys: ["value", "body"]) && $0["body"] is [Any]
            }) else { return false }
            let caseBodies = cases.compactMap { $0["body"] as? [Any] }
            return caseBodies.allSatisfy { $0.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) } }
                && elseBody.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .column, .row, .stack, .statusBar, .direction, .navigationTitle,
             .onAppear, .onDisappear, .onFocus, .onBlur, .onActive, .onInactive, .onBackground:
            // Identity/metadata kinds render nothing in both renderers.
            return true
        case .content:
            return hasOnlyFields(fields, keys: [])
        case .dialog:
            guard hasOnlyFields(fields, keys: ["state", "title", "message", "children"]),
                  let children = childNodes(fields, "children") else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .confirmationDialog:
            guard hasOnlyFields(fields, keys: ["state", "title", "children"]),
                  let children = childNodes(fields, "children") else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .bottomSheet:
            guard hasOnlyFields(fields, keys: [
                "children", "component_ref", "content_sized", "corner_radius", "detents",
                "initial_detent", "show_drag_indicator", "content_padding", "allows_dismissal",
                "on_dismiss", "background_color", "scrim_color", "is_presented",
                "allows_background_interaction", "should_dismiss_on_back_press",
            ]), let children = childNodes(fields, "children") else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .refreshControl:
            guard hasOnlyFields(fields, keys: ["state", "enabled", "actions", "children"]),
                  let children = childNodes(fields, "children") else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .keyboardAware:
            guard hasOnlyFields(fields, keys: [
                "children", NexaDevKeys.keyboardToolbar, "dismiss", "behavior",
                NexaDevKeys.hideHorizontalScrollbar, NexaDevKeys.hideVerticalScrollbar,
                NexaDevKeys.focusedInputOffset, NexaDevKeys.keyboardOnShow, NexaDevKeys.keyboardOnHide,
            ]), let children = childNodes(fields, "children") else { return false }
            let toolbarOK = fields[NexaDevKeys.keyboardToolbar] == nil
                || childNodes(fields, NexaDevKeys.keyboardToolbar) != nil
            return toolbarOK
                && children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
                && (childNodes(fields, NexaDevKeys.keyboardToolbar) ?? []).allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .toolbar:
            guard hasOnlyFields(fields, keys: ["placement", "children"]),
                  let children = childNodes(fields, "children") else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .scrollView:
            guard hasOnlyFields(fields, keys: [
                NexaDevKeys.axis, "component_ref", NexaDevKeys.style,
                NexaDevKeys.hideHorizontalScrollbar, NexaDevKeys.hideVerticalScrollbar, "children",
            ]), let children = childNodes(fields, "children") else { return false }
            let scrollStyleKeys: Set<String> = [
                "width", "height", "min_width", "max_width", "min_height", "max_height",
                "background", "corner_radius", "corner_radius_bottom", "border_width", "border_color",
                "opacity", "effects", "animation",
            ]
            guard styleUsesOnly(fields[NexaDevKeys.style], keys: scrollStyleKeys) else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .form:
            guard hasOnlyFields(fields, keys: [
                "children", "show_dividers", "background",
                NexaDevKeys.hideHorizontalScrollbar, NexaDevKeys.hideVerticalScrollbar,
            ]), let children = childNodes(fields, "children") else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .formSection:
            guard hasOnlyFields(fields, keys: ["children", "show_dividers", "background", "title", "footer"]),
                  let children = childNodes(fields, "children") else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .pressable:
            // Tap-only subset: gesture/menu modifiers make the row ineligible.
            guard hasOnlyFields(fields, keys: ["children", "actions", "disabled", "fill_max_size", "haptic"]),
                  let children = childNodes(fields, "children") else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .componentCall:
            guard hasOnlyFields(fields, keys: ["name", "arguments", "children", NexaDevKeys.componentRef]),
                  let name = fields["name"] as? String,
                  let component = store.componentDeclaration(named: name),
                  let body = component["body"] as? [Any],
                  let children = childNodes(fields, "children") else { return false }
            return body.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
                && children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        case .navigationLink:
            guard hasOnlyFields(fields, keys: ["destination", "presentation", "guard", "arguments", "children", "transition", "animation"]),
                  let children = childNodes(fields, "children") else { return false }
            let linkPresentation = fields["presentation"] as? String ?? "Card"
            let linkTransition = fields["transition"]
            guard linkPresentation == "Card",
                  linkTransition == nil || linkTransition is NSNull else { return false }
            let linkScreens = store.currentModule["screens"] as? [[String: Any]] ?? []
            let linkDestination = (fields["destination"] as? NSNumber)?.intValue
                ?? (fields["destination"] as? Int) ?? -1
            guard linkScreens.indices.contains(linkDestination),
                  linkScreens[linkDestination]["name"] as? String != nil else { return false }
            return children.allSatisfy { supports($0, remainingDepth: remainingDepth - 1) }
        default:
            // Built-ins without typed row renderers are rejected by the row
            // boundary. FastList rows never enter the erased legacy renderer.
            return false
        }
    }

    return nodes.allSatisfy { supports($0, remainingDepth: 256) }
}

@MainActor
struct NexaDevNodeList: View {
    let nodes: [Any]
    let module: [String: Any]
    let store: NexaDevStateStore
    var parameters: [String: Any] = [:]
    var stateDeclarations: [[String: Any]]?
    var screenName: String?
    var stateScope: String = "app"
    var rendersFormRows = false
    var appliesFormRowMetrics = false
    var rendersNativeMenuItems = false
    var formShowDividers = true
    var firstFormSection = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.nexaDevContentSlot) private var contentSlot
    @Environment(\.nexaDevNodeIdentity) private var nodeIdentity
    @Environment(\.nexaDevNavigationStackIdentity) private var navigationStackIdentity
    @Environment(\.nexaDevNavigationPath) private var navigationPath
    @Environment(\.nexaVisualSafeAreaInsets) private var visualSafeInsets
    @Environment(\.nexaEdgeToEdgeRoot) private var isEdgeToEdgeRoot
    @Environment(\.nexaWindowMetrics) private var windowMetrics
    @Environment(\.layoutDirection) private var layoutDirection

    var body: some View {
        NexaDevScopedRevisionView(revision: store.revisionObserver(for: stateScope)) {
            renderedBody
        }
        .transaction { transaction in
            if reduceMotion {
                transaction.disablesAnimations = true
            }
        }
    }

    private var resolvedLocals: [String: Any] {
        var locals = resolvedStateDeclarations.map {
            store.bindings($0, parameters: parameters, scope: stateScope)
        } ?? store.locals(scope: stateScope, parameters: parameters)
        locals["__nexa_screen_width"] = Double(windowMetrics.viewportSize.width)
        locals["__nexa_screen_height"] = Double(windowMetrics.viewportSize.height)
        let safeInsets = windowMetrics.safeInsets.logical(layoutDirection)
        locals["__nexa_system_inset_top"] = Double(safeInsets.top)
        locals["__nexa_system_inset_bottom"] = Double(safeInsets.bottom)
        locals["__nexa_system_inset_leading"] = Double(safeInsets.leading)
        locals["__nexa_system_inset_trailing"] = Double(safeInsets.trailing)
        if let navigationStackIdentity {
            locals["__nexa_navigation_stack_identity"] = navigationStackIdentity
        }
        if let navigationPath {
            locals["__nexa_navigation_path_binding"] = navigationPath
        }
        return locals
    }

    private var resolvedNodes: [Any] {
        guard let screenName,
              let screen = store.screen(named: screenName),
              let screenNodes = screen["body"] as? [Any]
        else { return nodes }
        return screenNodes
    }

    private var resolvedStateDeclarations: [[String: Any]]? {
        guard let screenName,
              let screen = store.screen(named: screenName),
              let screenStates = screen["states"] as? [[String: Any]]
        else { return stateDeclarations }
        return screenStates
    }

    @ViewBuilder private var renderedBody: some View {
        let locals = resolvedLocals
        let activeNodes = resolvedNodes
        if activeNodes.isEmpty {
            EmptyView()
        } else if rendersNativeMenuItems {
            ForEach(activeNodes.indices, id: \.self) { index in
                renderNode(
                    activeNodes[index],
                    locals: locals,
                    scope: stateScope,
                    identity: "\(nodeIdentity)/\(index)",
                    isNativeMenuItem: true
                )
            }
        } else if rendersFormRows {
            ForEach(activeNodes.indices, id: \.self) { index in
                if appliesFormRowMetrics,
                   (activeNodes[index] as? [String: Any])?.keys.first != NexaDevNodeKind.formSection {
                    NexaFormRowPrimitive(
                        minHeight: nexaDevFormRowMinHeight,
                        horizontalInset: nexaDevFormRowHorizontalInset,
                        showDividers: formShowDividers
                    ) {
                        renderNode(activeNodes[index], locals: locals, scope: stateScope, identity: "\(nodeIdentity)/\(index)")
                    }
                } else {
                    renderNode(
                        activeNodes[index],
                        locals: locals,
                        scope: stateScope,
                        identity: "\(nodeIdentity)/\(index)",
                        isFirstFormSection: firstFormSection && index == 0
                    )
                }
            }
        } else if activeNodes.count == 1 {
            renderNode(activeNodes[0], locals: locals, scope: stateScope, identity: "\(nodeIdentity)/0")
        } else {
            NexaColumnPrimitive(alignment: .center, textAlignment: .center, spacing: 0) {
                ForEach(activeNodes.indices, id: \.self) { index in
                    renderNode(activeNodes[index], locals: locals, scope: stateScope, identity: "\(nodeIdentity)/\(index)")
                }
            }
        }
    }

    private func renderNode(
        _ rawNode: Any,
        locals: [String: Any],
        scope: String,
        identity: String,
        isFirstFormSection: Bool = false,
        isNativeMenuItem: Bool = false
    ) -> NexaDevDynamicNode {
        NexaDevDynamicNode(
            rawNode: rawNode,
            module: module,
            store: store,
            locals: locals,
            scope: scope,
            identity: identity,
            isFirstFormSection: isFirstFormSection,
            isNativeMenuItem: isNativeMenuItem,
            formShowDividers: formShowDividers
        )
    }
    /// Concrete recursive general renderer. Replaces the former
    /// type-erasing dispatcher: each node is this single
    /// concrete host type, and SwiftUI composes branch views through
    /// `@ViewBuilder` conditional content instead of type erasure. Children
    /// recurse through `NexaDevNodeList`/`NexaDevDynamicNode`, so arbitrary
    /// runtime depth stays typed.
    @MainActor
    private struct NexaDevDynamicNode: View {
        let rawNode: Any
        let module: [String: Any]
        let store: NexaDevStateStore
        let locals: [String: Any]
        let scope: String
        let identity: String
        var isFirstFormSection: Bool = false
        var isNativeMenuItem: Bool = false
        var isToolbarItem: Bool = false
        var formShowDividers: Bool = true
        var formContentPadding: EdgeInsets = .init()
        var formMargin: EdgeInsets = .init()
        @Environment(\.colorScheme) private var colorScheme
        @Environment(\.nexaWindowMetrics) private var windowMetrics
        @Environment(\.nexaDevContentSlot) private var contentSlot
        @Environment(\.nexaDevNodeIdentity) private var nodeIdentity
        @Environment(\.nexaEdgeToEdgeRoot) private var isEdgeToEdgeRoot

        var body: some View {
            let stableIdentity = store.stableNodeIdentity(for: rawNode, scope: scope, fallback: identity)
            Group {
                if isToolbarItem {
                    NexaDevToolbarRevisionView(revision: store.revisionObserver(for: scope)) {
                        nodeContent(stableIdentity)
                            .environment(\.nexaInToolbar, true)
                    }
                } else {
                    nodeContent(stableIdentity)
                }
            }
        }

        private func nodeContent(_ stableIdentity: String) -> some View {
            NexaDevNodeRevisionView(revision: store.nodeRevisionObserver(for: stableIdentity)) {
                store.withNodeEvaluation(identity: stableIdentity, scope: scope) {
                    renderedContent(stableIdentity)
                        .environment(\.nexaDevNodeIdentity, stableIdentity)
                }
            }
        }

        @ViewBuilder
        private func renderedContent(_ stableIdentity: String) -> some View {
            if let unitVariant = rawNode as? String {
                switchContent(kind: unitVariant, fields: [:], identity: stableIdentity, tag: store.nodeTag(for: rawNode, wireName: unitVariant))
            } else if let tagged = rawNode as? [String: Any], let (kind, payload) = tagged.first {
                switchContent(kind: kind, fields: payload as? [String: Any] ?? [:], identity: stableIdentity, tag: store.nodeTag(for: rawNode, wireName: kind))
            } else {
                EmptyView()
            }
        }

        private func renderChild(
            _ rawNode: Any,
            locals: [String: Any],
            scope: String,
            identity: String,
            isFirstFormSection: Bool = false,
            isNativeMenuItem: Bool = false
        ) -> NexaDevDynamicNode {
            NexaDevDynamicNode(
                rawNode: rawNode,
                module: module,
                store: store,
                locals: locals,
                scope: scope,
                identity: identity,
                isFirstFormSection: isFirstFormSection,
                isNativeMenuItem: isNativeMenuItem,
                formShowDividers: formShowDividers
            )
        }

        private func directContent(
            _ rawNode: Any,
            locals: [String: Any],
            scope: String,
            identity: String,
            formContentPadding: EdgeInsets = .init(),
            formMargin: EdgeInsets = .init()
        ) -> NexaDevDynamicNode {
            NexaDevDynamicNode(
                rawNode: rawNode,
                module: module,
                store: store,
                locals: locals,
                scope: scope,
                identity: identity,
                isFirstFormSection: isFirstFormSection,
                isNativeMenuItem: isNativeMenuItem,
                formShowDividers: formShowDividers,
                formContentPadding: formContentPadding,
                formMargin: formMargin
            )
        }

        private func toolbarItem(
            _ rawNode: Any,
            locals: [String: Any],
            scope: String,
            identity: String
        ) -> NexaDevDynamicNode {
            NexaDevDynamicNode(
                rawNode: rawNode,
                module: module,
                store: store,
                locals: locals,
                scope: scope,
                identity: identity,
                isToolbarItem: true,
                formShowDividers: formShowDividers
            )
        }

        private func applyViewSize<V: View>(
            _ view: V, style: [String: Any], frameAlignment: Alignment = .center, locals: [String: Any], scope: String
        ) -> some View {
            nexaDevApplyViewSize(view, style: style, frameAlignment: frameAlignment, locals: locals, scope: scope, store: store)
        }

        private func applyViewSurfaceAndEffects<V: View>(
            _ view: V, style: [String: Any], locals: [String: Any], scope: String
        ) -> some View {
            nexaDevApplyViewSurfaceAndEffects(view, style: style, locals: locals, scope: scope, store: store)
        }

        private func applyViewStyle<V: View>(
            _ view: V, style: [String: Any], frameAlignment: Alignment = .center, locals: [String: Any], scope: String
        ) -> some View {
            nexaDevApplyViewStyle(view, style: style, frameAlignment: frameAlignment, locals: locals, scope: scope, store: store)
        }

        private func renderNativeComponentCall(
            _ fields: [String: Any],
            locals: [String: Any],
            scope: String
        ) -> NexaDevPluginRenderedComponent<NexaDevNodeList> {
            let namespace = fields["namespace"] as? String ?? ""
            let name = fields["name"] as? String ?? ""
            var arguments: [String: Any] = [:]
            for argument in fields["arguments"] as? [[Any]] ?? [] where argument.count >= 2 {
                guard let argumentName = argument[0] as? String else { continue }
                arguments[argumentName] = store.evaluate(argument[1], locals: locals, scope: scope)
            }
            var events: [String: ([Any]) -> Void] = [:]
            for handler in fields["event_handlers"] as? [[String: Any]] ?? [] {
                guard let property = handler["property"] as? String else { continue }
                events[property] = store.devNativeEventHandler(
                    handler["actions"] as? [Any] ?? [],
                    parameters: handler["parameters"] as? [String] ?? [],
                    scope: scope,
                    locals: locals
                )
            }
            let children = fields["children"] as? [Any] ?? []
            let componentRef = fields[NexaDevKeys.componentRef].flatMap { value -> Any? in
                guard !(value is NSNull) else { return nil }
                return store.evaluate(value, locals: locals, scope: scope)
            }
            let content = NexaDevNodeList(
                nodes: children,
                module: module,
                store: store,
                parameters: locals,
                stateScope: scope
            )
            let component = NexaDevPluginBridge.renderComponent(
                namespace: namespace,
                name: name,
                arguments: arguments,
                events: events,
                componentRef: componentRef,
                content: content
            )
            if case .unsupported = component {
                NSLog("NexaDevRuntime: native component is unsupported: %@.%@", namespace, name)
            }
            return component
        }

        @ViewBuilder
        private func navigationStack(
            _ fields: [String: Any],
            locals: [String: Any],
            scope: String,
            identity: String
        ) -> some View {
            let screens = module["screens"] as? [[String: Any]] ?? []
            let rootIndex = (fields["root"] as? NSNumber)?.intValue ?? -1
            if screens.indices.contains(rootIndex) {
                let rootScreen = screens[rootIndex]
                let rootArguments = fields["arguments"] as? [Any] ?? []
                let showNavigationBar = fields["show_navigation_bar"] as? Bool ?? true
                let titleMode = fields["title_mode"] as? String ?? "Inline"
                let titleAlignment = fields["title_alignment"] as? String ?? "Automatic"
                let stackTransition = fields["transition"] as? String
                let stackAnimationData = nexaDevAnimationData(fields["animation"])
                let rootScreenName = rootScreen["name"] as? String ?? ""
                let stackIdentity = "\(identity)/root/\(rootScreenName)"
                let rootValues = argumentValues(rootScreen, expressions: rootArguments, locals: locals, scope: scope)
                let content = screenContentView(rootScreen, parameters: rootValues, scope: "screen/\(rootScreenName)", entryId: "root", navigatorId: stackIdentity)
                let hasRootHeader = nexaDevScreenHasNavigationTitle(rootScreen)
                    || !nexaDevTabToolbars(rootScreen["body"] as? [Any] ?? []).isEmpty
                NexaDevNavigationStackHostView(
                    store: store,
                    stackIdentity: stackIdentity,
                    showNavigationBar: showNavigationBar,
                    titleMode: titleMode,
                    titleAlignment: titleAlignment,
                    stackTransition: stackTransition,
                    stackAnimationData: stackAnimationData,
                    rootContent: content.modifier(NexaDevRootContentStepModifier(showNavigationBar: showNavigationBar, hasRootHeader: hasRootHeader)),
                    screens: screens,
                    renderScreen: { [self] screen, params, sc, entryId, navId in
                        screenContentView(screen, parameters: params, scope: sc, entryId: entryId, navigatorId: navId)
                    }
                )
            } else {
                EmptyView()
            }
        }

        private func argumentValues(
            _ screen: [String: Any],
            expressions: [Any],
            locals: [String: Any],
            scope: String
        ) -> [String: Any] {
            let parameters = screen["parameters"] as? [[String: Any]] ?? []
            return Dictionary(uniqueKeysWithValues: zip(parameters, expressions).compactMap { parameter, expression in
                guard let name = parameter["name"] as? String else { return nil }
                return (name, store.evaluate(expression, locals: locals, scope: scope))
            })
        }

        private func screenContentView(
            _ screen: [String: Any],
            parameters: [String: Any],
            scope: String? = nil,
            entryId: String = "root",
            navigatorId: String = "app/root"
        ) -> NexaDevScreenContentView {
            NexaDevScreenContentView(
                screen: screen,
                parameters: parameters,
                entryScope: scope,
                entryId: entryId,
                navigatorId: navigatorId,
                module: store.currentModule,
                store: store
            )
        }

        @ViewBuilder
        private func switchContent(kind: String, fields: [String: Any], identity: String, tag: NexaDevNodeTag?) -> some View {
            if let tag {
                let componentContract = nexaDevComponentContract(for: tag)
                Group {
                    if Self.isFirstHalfTag(tag) {
                        firstHalfContent(tag: tag, fields: fields, identity: identity, componentContract: componentContract)
                    } else {
                        secondHalfContent(tag: tag, fields: fields, identity: identity, componentContract: componentContract)
                    }
                }
            } else {
                EmptyView()
            }
        }

        private static func isFirstHalfTag(_ tag: NexaDevNodeTag) -> Bool {
            switch tag {
            case .sharedTransition, .viewInsets, .safeAreaInset, .scrollHeader, .appearance,
                 .form, .formSection, .scrollView, .layout, .contentUnavailable, .text,
                 .spacer, .divider, .shape, .canvas, .content, .componentCall,
                 .nativeComponentCall, .button, .pressable, .textInput:
                return true
            default:
                return false
            }
        }

        @ViewBuilder
        private func firstHalfContent(tag: NexaDevNodeTag, fields: [String: Any], identity: String, componentContract: NexaDevComponentContract) -> some View {
            switch tag {
        case .sharedTransition:
            if let child = fields["child"] {
                if fields["source"] as? Bool == true, let key = nexaDevSharedAnchorKey(fields) {
                    directContent(child, locals: locals, scope: scope, identity: identity)
                        .nexaSharedZoomAnchor(key: key)
                } else {
                    directContent(child, locals: locals, scope: scope, identity: identity)
                }
            } else {
                EmptyView()
            }
        case .viewInsets:
            let resolvedInsets: (Any?) -> EdgeInsets = { raw in
                let values = raw as? [String: Any] ?? [:]
                let value: (String) -> CGFloat = { edge in
                    max(0, nexaDevNumberExpression(values[edge], store: store, locals: locals, scope: scope) ?? 0)
                }
                return EdgeInsets(top: value("top"), leading: value("leading"), bottom: value("bottom"), trailing: value("trailing"))
            }
            let child = fields["child"] ?? NSNull()
            let padding = resolvedInsets(fields["padding"])
            let margin = resolvedInsets(fields["margin"])
            if let taggedChild = child as? [String: Any], taggedChild[NexaDevNodeKind.form] != nil {
                directContent(
                    child,
                    locals: locals,
                    scope: scope,
                    identity: "\(identity)/form",
                    formContentPadding: padding,
                    formMargin: margin
                )
            } else {
                NexaViewInsetsPrimitive(
                    padding: padding,
                    margin: margin,
                    scrollContent: (child as? [String: Any]).map { node in
                        node[NexaDevNodeKind.scrollView] != nil || node[NexaDevNodeKind.fastList] != nil || node[NexaDevNodeKind.keyboardAware] != nil || node[NexaDevNodeKind.refreshControl] != nil
                    } ?? false,
                    usesScrollMarginLayout: (child as? [String: Any])?[NexaDevNodeKind.scrollView] != nil
                ) {
                    renderChild(child, locals: locals, scope: scope, identity: "\(identity)/insets")
                }
            }
        case .safeAreaInset:
            let plan = fields["plan"] as? [String: Any] ?? [:]
            let edge: Edge = switch plan["edge"] as? String {
            case "Top": .top
            case "Leading": .leading
            case "Trailing": .trailing
            default: .bottom
            }
            let scrollOwner = plan["scroll_owner"]
            let isUniqueOwner = (scrollOwner as? [String: Any])?["Unique"] != nil
            let accommodatesEndpoint = isUniqueOwner || (scrollOwner as? String) == "RouteHost"
            let children = fields["children"] as? [Any] ?? []
            let attached = fields["content"] as? [Any] ?? []
            NexaSafeAreaInsetPrimitive(
                edge: edge,
                accommodatesEndpoint: accommodatesEndpoint
            ) {
                NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            } attachedContent: {
                NexaDevNodeList(nodes: attached, module: module, store: store, parameters: locals, stateScope: "\(scope)/safe-area-inset")
            }
        case .scrollHeader:
            let plan = fields["plan"] as? [String: Any] ?? [:]
            let behavior: NexaAdaptiveHeaderBehavior = switch plan["behavior"] as? String {
            case "Collapse": .collapse
            case "HideOnScroll": .hideOnScroll
            default: .pinned
            }
            let collapsedHeight = nexaDevNumberExpression(plan["collapsed_height"], store: store, locals: locals, scope: scope) ?? 56
            let header = fields["header"] as? [Any] ?? []
            let children = fields["children"] as? [Any] ?? []
            NexaAdaptiveScrollHeaderPrimitive(
                behavior: behavior,
                collapsedHeight: collapsedHeight,
                header: {
                    NexaDevNodeList(nodes: header, module: module, store: store, parameters: locals, stateScope: "\(scope)/scroll-header")
                },
                content: {
                    NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
                }
            )
        case .appearance:
            let mode = store.stringify(store.evaluate(fields["mode"] ?? "system", locals: locals, scope: scope))
            let children = fields["children"] as? [Any] ?? []
            let content = NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            NexaAppearancePrimitive(mode: mode) { content }
        case .form:
            let children = fields["children"] as? [Any] ?? []
            let firstChildIsSection = (children.first as? [String: Any])?[NexaDevNodeKind.formSection] != nil
            let showDividers = fields["show_dividers"] as? Bool ?? true
            let background = nexaDevColorExpression(fields["background"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope)
            NexaFormPrimitive(
                background: background,
                hideHorizontalScrollbar: fields[NexaDevKeys.hideHorizontalScrollbar] as? Bool ?? false,
                hideVerticalScrollbar: fields[NexaDevKeys.hideVerticalScrollbar] as? Bool ?? false,
                contentPadding: formContentPadding,
                margin: formMargin,
                firstChildIsSection: firstChildIsSection
            ) {
                NexaDevNodeList(
                    nodes: children,
                    module: module,
                    store: store,
                    parameters: locals,
                    stateScope: scope,
                    rendersFormRows: true,
                    appliesFormRowMetrics: true,
                    formShowDividers: showDividers,
                    firstFormSection: firstChildIsSection
                )
            }
        case .formSection:
            let children = fields["children"] as? [Any] ?? []
            let showDividers = fields["show_dividers"] as? Bool ?? formShowDividers
            let background = nexaDevColorExpression(fields["background"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope)
            let section = NexaFormSectionPrimitive(
                background: background,
                isFirstSection: isFirstFormSection,
                content: {
                NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope, rendersFormRows: true, appliesFormRowMetrics: true, formShowDividers: showDividers)
            }, header: {
                if let rawTitle = fields["title"], !(rawTitle is NSNull) {
                    Text(store.stringify(store.evaluate(rawTitle, locals: locals, scope: scope)))
                } else {
                    EmptyView()
                }
            }, footer: {
                if let rawFooter = fields["footer"], !(rawFooter is NSNull) {
                    Text(store.stringify(store.evaluate(rawFooter, locals: locals, scope: scope)))
                } else {
                    EmptyView()
                }
            })
            section
        case .scrollView:
            let axis: Axis.Set = fields[NexaDevKeys.axis] as? String == "Horizontal" ? .horizontal : .vertical
            let children = fields["children"] as? [Any] ?? []
            let componentRef = fields["component_ref"].flatMap { value -> NexaScrollViewRef? in
                guard !(value is NSNull) else { return nil }
                return store.evaluate(value, locals: locals, scope: scope) as? NexaScrollViewRef
            }
            let style = fields[NexaDevKeys.style] as? [String: Any] ?? [:]
            NexaScrollViewPrimitive(
                axis: axis,
                hideHorizontalScrollbar: fields[NexaDevKeys.hideHorizontalScrollbar] as? Bool ?? true,
                hideVerticalScrollbar: fields[NexaDevKeys.hideVerticalScrollbar] as? Bool ?? true,
                componentRef: componentRef
            ) {
                NexaScrollContent {
                    if axis == .horizontal {
                        NexaRowPrimitive(alignment: .center, spacing: 0) {
                            ForEach(children.indices, id: \.self) { index in
                                renderChild(children[index], locals: locals, scope: scope, identity: "\(identity)/children/\(index)")
                            }
                        }
                    } else {
                        NexaColumnPrimitive(alignment: .leading, textAlignment: .leading, spacing: 0) {
                            ForEach(children.indices, id: \.self) { index in
                                renderChild(children[index], locals: locals, scope: scope, identity: "\(identity)/children/\(index)")
                            }
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .modifier(NexaDevSizeModifier(style: style, store: store, locals: locals, scope: scope, frameAlignment: .topLeading))
            .modifier(NexaDevSurfaceModifier(style: style, store: store, locals: locals, scope: scope))
        case .layout:
            let children = fields[NexaDevLayoutProperty.children] as? [Any] ?? []
            let toolbarNodes = children.compactMap { rawNode -> [String: Any]? in
                guard let node = rawNode as? [String: Any],
                      let payload = node[NexaDevNodeKind.toolbar] as? [String: Any]
                else { return nil }
                return payload
            }
            let bottomSheetNodes = children.filter { rawNode in
                guard let node = rawNode as? [String: Any] else { return false }
                return node.keys.first == NexaDevNodeKind.bottomSheet
            }
            let contentChildren = children.filter { rawNode in
                guard let node = rawNode as? [String: Any] else { return true }
                return node.keys.first != NexaDevNodeKind.toolbar && node.keys.first != NexaDevNodeKind.bottomSheet
            }
            let spacing = nexaDevNumberExpression(
                fields[NexaDevLayoutProperty.gap],
                store: store,
                locals: locals,
                scope: scope
            ) ?? 0
            let style = fields[NexaDevLayoutProperty.style] as? [String: Any] ?? [:]
            let rawAlignment = fields["alignment"]
            let alignment = rawAlignment as? String
                ?? (rawAlignment as? [String: Any])?.keys.first
                ?? style["alignment"] as? String
            let rowAlignment: VerticalAlignment = switch alignment {
            case "Start": .top
            case "End": .bottom
            default: .center
            }
            let stackAlignment: Alignment = switch alignment {
            case "Start": .topLeading
            case "End": .bottomTrailing
            default: .center
            }
            let columnAlignment: HorizontalAlignment = switch alignment {
            case "Start": .leading
            case "End": .trailing
            default: .center
            }
            let columnTextAlignment: TextAlignment = switch alignment {
            case "Start": .leading
            case "End": .trailing
            default: .center
            }
            let frameAlignment: Alignment = switch fields[NexaDevLayoutProperty.kind] as? String {
            case NexaDevLayoutKind.row:
                switch alignment {
                case "Start": .topLeading
                case "End": .bottomLeading
                default: .leading
                }
            case NexaDevLayoutKind.stack: stackAlignment
            default:
                switch alignment {
                case "Start": .topLeading
                case "End": .topTrailing
                default: .top
                }
            }
            let nativeSpacing = CGFloat(spacing)
            let horizontalArrangement: NexaRowArrangement? = switch style["horizontal_arrangement"] as? String {
            case "Start": .start
            case "Center": .center
            case "End": .end
            default: nil
            }
            let rowHasFlexibleSpacer = (fields[NexaDevLayoutProperty.kind] as? String == NexaDevLayoutKind.row) && contentChildren.contains { child in
                guard let node = child as? [String: Any],
                      let spacer = node[NexaDevNodeKind.spacer] as? [String: Any] else { return false }
                let width = spacer["width"]
                let height = spacer["height"]
                return (width == nil || width is NSNull) && (height == nil || height is NSNull)
            }
            let stackOverlayStart: Int? = {
                guard fields[NexaDevLayoutProperty.kind] as? String == NexaDevLayoutKind.stack else { return nil }
                var hasFastListBelow = false
                for index in contentChildren.indices {
                    if hasFastListBelow {
                        return index
                    }
                    var visitedComponents = Set<String>()
                    hasFastListBelow = nexaDevNodeContainsFastList(
                        contentChildren[index],
                        store: store,
                        visitedComponents: &visitedComponents
                    )
                }
                return nil
            }()
            let layoutKind = fields[NexaDevLayoutProperty.kind] as? String
            Group {
                if layoutKind == NexaDevLayoutKind.row {
                    NexaRowPrimitive(alignment: rowAlignment, spacing: nativeSpacing, horizontalArrangement: horizontalArrangement) {
                        ForEach(contentChildren.indices, id: \.self) { index in
                            let child = contentChildren[index]
                            let rendered = renderChild(child, locals: locals, scope: scope, identity: "\(identity)/children/\(index)")
                            let isFlexibleSpacer: Bool = {
                                guard let node = child as? [String: Any],
                                      let spacer = node[NexaDevNodeKind.spacer] as? [String: Any] else { return false }
                                let width = spacer["width"]
                                let height = spacer["height"]
                                return (width == nil || width is NSNull) && (height == nil || height is NSNull)
                            }()
                            if rowHasFlexibleSpacer && !isFlexibleSpacer {
                                rendered.layoutPriority(1)
                            } else {
                                rendered
                            }
                        }
                    }
                } else if layoutKind == NexaDevLayoutKind.stack {
                    NexaStackPrimitive(alignment: stackAlignment) {
                        ForEach(0..<(stackOverlayStart ?? contentChildren.count), id: \.self) { index in
                            NexaStackLayer(order: index) {
                                renderChild(contentChildren[index], locals: locals, scope: scope, identity: "\(identity)/children/\(index)")
                            }
                        }
                    }
                } else {
                    NexaColumnPrimitive(alignment: columnAlignment, textAlignment: columnTextAlignment, spacing: nativeSpacing) {
                        ForEach(contentChildren.indices, id: \.self) { index in
                            renderChild(contentChildren[index], locals: locals, scope: scope, identity: "\(identity)/children/\(index)")
                        }
                    }
                }
            }
            .modifier(NexaDevMarqueeStepModifier(
                marquee: style["marquee"] as? [String: Any],
                horizontal: layoutKind == NexaDevLayoutKind.row,
                fillsCrossAxis: nexaDevDimension(style[layoutKind == NexaDevLayoutKind.row ? "height" : "width"]) != nil,
                store: store,
                locals: locals,
                scope: scope,
                revision: nexaDevMarqueeRevision(children, store: store, locals: locals, scope: scope),
                contentSlot: contentSlot,
                nodeIdentity: nodeIdentity
            ))
            .modifier(NexaDevStackOverlayStepModifier(
                overlayStart: stackOverlayStart,
                alignment: stackAlignment,
                children: contentChildren,
                module: module,
                store: store,
                locals: locals,
                scope: scope,
                identity: identity
            ))
            .modifier(NexaDevGeneralStyleModifier(style: style, store: store, locals: locals, scope: scope, frameAlignment: frameAlignment))
            .background {
                if !bottomSheetNodes.isEmpty {
                    ZStack {
                        ForEach(bottomSheetNodes.indices, id: \.self) { index in
                            renderChild(bottomSheetNodes[index], locals: locals, scope: scope, identity: "\(identity)/background/\(index)")
                        }
                    }
                }
            }
            .toolbar {
                if !toolbarNodes.isEmpty {
                    ForEach(toolbarNodes.indices, id: \.self) { toolbarIndex in
                        let toolbar = toolbarNodes[toolbarIndex]
                        let placement: ToolbarItemPlacement = toolbar["placement"] as? String == "Leading"
                            ? .topBarLeading
                            : .topBarTrailing
                        let items = toolbar["children"] as? [Any] ?? []
                        ForEach(items.indices, id: \.self) { itemIndex in
                            ToolbarItem(placement: placement) {
                                toolbarItem(items[itemIndex], locals: locals, scope: scope, identity: "\(identity)/toolbar/\(toolbarIndex)/\(itemIndex)")
                            }
                        }
                    }
                }
            }
        case .contentUnavailable:
            let title = store.stringify(store.evaluate(fields["title"] ?? "", locals: locals, scope: scope))
            let description: Text? = {
                if let rawDescription = fields["description"], !(rawDescription is NSNull) {
                    let value = store.stringify(store.evaluate(rawDescription, locals: locals, scope: scope))
                    return Text(value)
                }
                return nil
            }()
            let icon = nexaDevIconSpec(fields["icon"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
                ?? NexaIconSpec(symbol: "questionmark")
            let color: (String) -> Color? = { name in
                guard let value = fields[name] as? [String: Any] else { return nil }
                if let dynamic = value["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                }
                return devColor(value, isDark: colorScheme == .dark)
            }
            NexaContentUnavailablePrimitive(
                title: Text(title),
                icon: icon,
                description: description,
                titleColor: color("title_color"),
                descriptionColor: color("description_color"),
                iconTint: color("icon_tint"),
                background: color("background")
            )
        case .text:
            let text = store.stringify(store.evaluate(fields[NexaDevTextProperty.value] ?? "", locals: locals, scope: scope))
            let style = fields[NexaDevTextProperty.style] as? [String: Any] ?? [:]
            let alignment: TextAlignment? = switch style["alignment"] as? String {
            case "Leading": .leading
            case "Center": .center
            case "Trailing": .trailing
            default: nil
            }
            let textStyle: Font.TextStyle? = switch style["font_style"] as? String {
            case "LargeTitle": .largeTitle
            case "Title": .title
            case "Title2": .title2
            case "Title3": .title3
            case "Headline": .headline
            case "Subheadline": .subheadline
            case "Body": .body
            case "Callout": .callout
            case "Footnote": .footnote
            case "Caption": .caption
            case "Caption2": .caption2
            default: nil
            }
            let fontDesign: Font.Design? = switch style["font_design"] as? String {
            case "Default": .default
            case "Serif": .serif
            case "Rounded": .rounded
            case "Monospaced": .monospaced
            default: nil
            }
            let explicitFontSize = nexaDevNumberExpression(
                style["font_size"], store: store, locals: locals, scope: scope
            )
            let lineHeightFontSize = explicitFontSize ?? nexaDevTextBaseFontSize(style, store: store, locals: locals, scope: scope)
            let lineHeightFactor = nexaDevNumberExpression(
                style["line_height"], store: store, locals: locals, scope: scope
            ).map {
                $0 / lineHeightFontSize
            }
            let weight: Font.Weight? = switch style["font_weight"] as? String {
            case "Normal": .regular
            case "Medium": .medium
            case "Semibold": .semibold
            case "Bold": .bold
            default: nil
            }
            let semanticWeight: Font.Weight? = if style["font_size"] != nil,
                                                   style["font_style"] as? String == "Headline" {
                .semibold
            } else {
                nil
            }
            let resolvedFont: Font? = {
            if let fontFamily = style["font_family"] as? String {
                let faceWeight: String = switch style["font_weight"] as? String {
                case "Normal": "Normal"
                case "Medium": "Medium"
                case "Semibold": "Semibold"
                case "Bold": "Bold"
                default: style["font_style"] as? String == "Headline" ? "Semibold" : "Normal"
                }
                let faceName = nexaDevFontFaceName(fontFamily, weight: faceWeight)
                return Font.custom(faceName, size: lineHeightFontSize, relativeTo: textStyle ?? .body)
            } else if let fontSize = explicitFontSize {
                return Font.system(size: fontSize, design: fontDesign)
            } else if let textStyle {
                return Font.system(textStyle, design: fontDesign)
            } else if let fontDesign {
                return Font.system(.body, design: fontDesign)
            } else {
                return nil
            }
            }()
            let nativeStyle: NexaTextStyle = {
            var nativeStyle = NexaTextStyle()
            if let alignment {
                nativeStyle = nativeStyle.withAlignment(alignment)
            }
            if let color = nexaDevColorExpression(style["color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) {
                nativeStyle = nativeStyle.withColor(color)
            }
            if let resolvedFont { nativeStyle = nativeStyle.withFont(resolvedFont) }
            if !(style["font_family"] is String), let weight = weight ?? semanticWeight {
                nativeStyle = nativeStyle.withWeight(weight)
            }
            if let lineLimit = nexaDevIntProperty(style["line_limit"], store: store, locals: locals, scope: scope) {
                nativeStyle = nativeStyle.withLineLimit(lineLimit)
            }
            if let lineHeightFactor {
                nativeStyle = nativeStyle.withLineHeight(
                    factor: lineHeightFactor,
                    fontSize: lineHeightFontSize
                )
            }
            if let tracking = nexaDevNumberExpression(
                style["letter_spacing"], store: store, locals: locals, scope: scope
            ), tracking != 0 {
                nativeStyle = nativeStyle.withTracking(tracking)
            }
            if let active = nexaDevBoolProperty(style["strikethrough"], store: store, locals: locals, scope: scope) {
                nativeStyle = nativeStyle.withStrikethrough(active)
            }
            if let active = nexaDevBoolProperty(style["italic"], store: store, locals: locals, scope: scope) {
                nativeStyle = nativeStyle.withItalic(active)
            }
            if let active = nexaDevBoolProperty(style["underline"], store: store, locals: locals, scope: scope) {
                nativeStyle = nativeStyle.withUnderline(active)
            }
            if style["selectable"] as? Bool == true {
                nativeStyle = nativeStyle.withSelectable()
            }
            return nativeStyle
            }()
            let reveal = style["reveal"] as? [String: Any]
            let numberFlow = style["number_flow"] as? [String: Any]
            let effects = style["effects"] as? [String: Any] ?? [:]
            let scaleXValue = nexaDevNumberExpression(effects["scale"], store: store, locals: locals, scope: scope)
            Group {
            if let numberFlow {
                let value = store.number(store.evaluate(fields["value"] ?? 0, locals: locals, scope: scope))
                NexaNumberFlowPrimitive(
                    value: value,
                    format: numberFlow["format"] as? String ?? "Number",
                    currencyCode: numberFlow["currency_code"] as? String,
                    minimumFractionDigits: nexaDevWireInt(numberFlow["minimum_fraction_digits"]),
                    maximumFractionDigits: nexaDevWireInt(numberFlow["maximum_fraction_digits"]),
                    animation: nexaDevNumberFlowAnimation(numberFlow["animation"]),
                    fontSize: lineHeightFontSize,
                    style: nativeStyle
                )
            } else if let reveal {
                let segments = store.evaluate(reveal["segments"] ?? NSNull(), locals: locals, scope: scope) as? [Any] ?? []
                let field: (Any, String) -> Any? = { segment, name in
                    if let fields = segment as? [String: Any] { return fields[name] }
                    if let instance = segment as? NexaDevUserClassInstance { return instance.fields[name] }
                    return nil
                }
                let revealWeight: UIFont.Weight = switch style["font_weight"] as? String {
                case "Medium": .medium
                case "Semibold": .semibold
                case "Bold": .bold
                default: .regular
                }
                let revealFontName = (style["font_family"] as? String).map { family in
                    let faceWeight: String = switch style["font_weight"] as? String {
                    case "Medium": "Medium"
                    case "Semibold": "Semibold"
                    case "Bold": "Bold"
                    default: "Normal"
                    }
                    return nexaDevFontFaceName(family, weight: faceWeight)
                }
                NexaTextRevealPrimitive(
                    text: text,
                    segments: segments,
                    textOf: { segment in field(segment, "text") as? String ?? "" },
                    startTimeOf: { segment in store.number(field(segment, "startTimeSeconds") ?? 0) },
                    endTimeOf: { segment in store.number(field(segment, "endTimeSeconds") ?? 0) },
                    hasTrailingSpaceOf: { segment in field(segment, "hasTrailingSpace") as? Bool ?? true },
                    position: store.number(store.evaluate(reveal["position"] ?? NSNull(), locals: locals, scope: scope)),
                    isActive: store.truthy(store.evaluate(reveal["is_active"] ?? NSNull(), locals: locals, scope: scope)),
                    isPlaying: store.truthy(store.evaluate(reveal["is_playing"] ?? NSNull(), locals: locals, scope: scope)),
                    revealEnabled: store.truthy(store.evaluate(reveal["reveal_enabled"] ?? NSNull(), locals: locals, scope: scope)),
                    seekRevision: Int64(store.number(store.evaluate(reveal["seek_revision"] ?? NSNull(), locals: locals, scope: scope))),
                    dimOpacity: reveal["dim_opacity"] as? CGFloat ?? 0.38,
                    leadTime: reveal["lead_time"] as? Double ?? 0.3,
                    targetOffset: reveal["target_offset"] as? Double ?? 0.56,
                    smoothingDuration: reveal["smoothing_duration"] as? Double ?? 0.25,
                    fontName: revealFontName,
                    fontSize: lineHeightFontSize,
                    fontWeight: revealWeight,
                    fontDesign: style["font_design"] as? String ?? "Default",
                    color: UIColor(nexaDevColorExpression(style["color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) ?? Color.primary),
                    alignment: style["alignment"] as? String ?? "Natural",
                    lineHeight: nexaDevNumberExpression(
                        style["line_height"], store: store, locals: locals, scope: scope
                    ) ?? 0,
                    letterSpacing: nexaDevNumberExpression(
                        style["letter_spacing"], store: store, locals: locals, scope: scope
                    ) ?? 0,
                    maxLines: nexaDevIntProperty(style["line_limit"], store: store, locals: locals, scope: scope) ?? 0,
                    italic: nexaDevBoolProperty(style["italic"], store: store, locals: locals, scope: scope) ?? false,
                    underline: nexaDevBoolProperty(style["underline"], store: store, locals: locals, scope: scope) ?? false,
                    strikethrough: nexaDevBoolProperty(style["strikethrough"], store: store, locals: locals, scope: scope) ?? false
                )
            } else {
                NexaTextPrimitive(text: Text(text), style: nativeStyle)
            }
            }
            .padding(CGFloat(style["padding"] as? Double ?? 0))
            .modifier(NexaDevTextFixedSizeStepModifier(enabled: scaleXValue != nil))
            .modifier(NexaDevEffectsModifier(style: style, store: store, locals: locals, scope: scope))
        case .spacer:
            let widthDimension = nexaDevDimension(fields["width"], store: store, locals: locals, scope: scope)
            let heightDimension = nexaDevDimension(fields["height"], store: store, locals: locals, scope: scope)
            let fixedSize: (NexaDevDimension?, Bool) -> CGFloat? = { dimension, widthAxis in
                guard let dimension else { return nil }
                switch dimension {
                case .fixed(let value): return value
                case .screenWidthFraction(let fraction) where widthAxis:
                    return windowMetrics.viewportSize.width * fraction
                case .screenHeightFraction(let fraction) where !widthAxis:
                    return windowMetrics.viewportSize.height * fraction
                case .parentFraction, .fill, .screenWidthFraction, .screenHeightFraction:
                    return nil
                }
            }
            let parentFraction: (NexaDevDimension?) -> CGFloat? = { dimension in
                guard let dimension, case .parentFraction(let fraction) = dimension else { return nil }
                return fraction
            }
            let width = fixedSize(widthDimension, true)
            let height = fixedSize(heightDimension, false)
            Group {
                if widthDimension == nil && heightDimension == nil {
                    Spacer(minLength: 0).layoutPriority(-1)
                } else if let width, let height {
                    Color.clear.frame(width: width, height: height)
                } else {
                    Color.clear
                        .frame(maxWidth: widthDimension == .fill ? .infinity : nil)
                        .frame(maxHeight: heightDimension == .fill ? .infinity : nil)
                        .modifier(NexaDevFixedFrameStepModifier(width: width, height: height, alignment: .center))
                        .modifier(NexaDevParentRelativeStepModifier(
                            width: parentFraction(widthDimension),
                            height: parentFraction(heightDimension),
                            minWidth: nil,
                            maxWidth: nil,
                            minHeight: nil,
                            maxHeight: nil
                        ))
                }
            }
        case .divider:
            let thickness = nexaDevNumberExpression(fields["thickness"], store: store, locals: locals, scope: scope) ?? 1
            if thickness > 0 {
            let color = nexaDevColorExpression(fields["color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope)
            NexaDividerPrimitive(color: color ?? .gray, thickness: CGFloat(thickness))
            } else {
                EmptyView()
            }
        case .shape:
            let shapeFields = fields[NexaDevShapeProperty.shape] as? [String: Any] ?? [:]
            let encodedShape = fields[NexaDevShapeProperty.shape] as? String
            let dimension: (String, Double) -> CGFloat = { key, fallback in
                guard let number = nexaDevDoubleProperty(fields[key], store: store, locals: locals, scope: scope) else {
                    return CGFloat(fallback)
                }
                return CGFloat(number.isFinite ? max(0, number) : max(0, fallback))
            }
            let width = dimension(NexaDevShapeProperty.width, 0)
            let height = dimension(NexaDevShapeProperty.height, 0)
            let offsetXValue = nexaDevDoubleProperty(fields[NexaDevShapeProperty.offsetX], store: store, locals: locals, scope: scope)
            let offsetYValue = nexaDevDoubleProperty(fields[NexaDevShapeProperty.offsetY], store: store, locals: locals, scope: scope)
            let offsetX = CGFloat((offsetXValue?.isFinite == true) ? offsetXValue! : 0)
            let offsetY = CGFloat((offsetYValue?.isFinite == true) ? offsetYValue! : 0)
            let hasOffset = offsetX != 0 || offsetY != 0
            let animation = nexaDevAnimation(fields[NexaDevShapeProperty.animation])
            let fill = nexaDevColorExpression(
                fields[NexaDevShapeProperty.fill],
                isDark: colorScheme == .dark,
                store: store,
                locals: locals,
                scope: scope
            ) ?? .clear
            if shapeFields["Circle"] != nil || encodedShape == "Circle" {
                shapeView(Circle(), width: width, height: height, offsetX: offsetX, offsetY: offsetY, hasOffset: hasOffset, animation: animation, fill: fill)
            } else if let radius = shapeFields["Rounded"] as? Double {
                shapeView(RoundedRectangle(cornerRadius: CGFloat(radius)), width: width, height: height, offsetX: offsetX, offsetY: offsetY, hasOffset: hasOffset, animation: animation, fill: fill)
            } else {
                shapeView(Capsule(), width: width, height: height, offsetX: offsetX, offsetY: offsetY, hasOffset: hasOffset, animation: animation, fill: fill)
            }
        case .canvas:
            canvasCase(fields: fields)
        case .content:
            if let contentSlot {
                NexaDevNodeList(
                    nodes: contentSlot.nodes,
                    module: module,
                    store: store,
                    parameters: contentSlot.parameters,
                    stateScope: contentSlot.scope
                )
            } else {
                EmptyView()
            }
        case .componentCall:
            let name = fields["name"] as? String ?? ""
            if let component = store.componentDeclaration(named: name) {
            let componentParameters: [String: Any] = {
                var parameters: [String: Any] = [:]
                if let navId = locals["__nexa_navigation_stack_identity"] {
                    parameters["__nexa_navigation_stack_identity"] = navId
                }
                if let entryId = locals["__nexa_navigation_entry_id"] {
                    parameters["__nexa_navigation_entry_id"] = entryId
                }
                for argument in fields["arguments"] as? [[Any]] ?? [] where argument.count >= 2 {
                    guard let parameter = argument[0] as? String else { continue }
                    parameters[parameter] = store.evaluate(argument[1], locals: locals, scope: scope)
                }
                return parameters
            }()
            let slot = NexaDevContentSlot(
                nodes: fields["children"] as? [Any] ?? [],
                scope: scope,
                parameters: locals
            )
            let componentRef = fields[NexaDevKeys.componentRef].map {
                store.evaluate($0, locals: locals, scope: scope)
            } as? NexaDevComponentRef
            let componentIdentity = componentRef.map { "ref/\($0.identity)" } ?? identity
            let componentScope: String = {
                let componentScope = "component/\(name)/\(componentIdentity)"
                _ = componentRef?.attach(scope: componentScope, parameters: componentParameters)
                return componentScope
            }()
            let content = NexaDevNodeList(
                nodes: component["body"] as? [Any] ?? [],
                module: module,
                store: store,
                parameters: componentParameters,
                stateDeclarations: component["states"] as? [[String: Any]] ?? [],
                stateScope: componentScope
            ).environment(\.nexaDevContentSlot, slot)
            let onAppearActions = component["on_appear"] as? [Any] ?? []
            let relaunchesTasksOnModuleUpdate = nexaDevContainsTaskLaunch(onAppearActions)
            let onAppearIsAsync = component["on_appear_async"] as? Bool == true
            let onAppearLifecycleRevision = onAppearIsAsync || relaunchesTasksOnModuleUpdate
                ? store.moduleGeneration
                : 0
            content.onAppear {
                let bindings = store.bindings(component["states"] as? [[String: Any]] ?? [], parameters: componentParameters, scope: componentScope)
                if !onAppearIsAsync {
                    store.perform(onAppearActions, scope: componentScope, locals: bindings)
                }
            }.task(id: onAppearLifecycleRevision) {
                if onAppearIsAsync {
                    let bindings = store.bindings(component["states"] as? [[String: Any]] ?? [], parameters: componentParameters, scope: componentScope)
                    do { _ = try await store.performAsync(onAppearActions, scope: componentScope, locals: bindings) }
                    catch is CancellationError { return }
                    catch { store.reportRuntimeFailure(error) }
                }
            }.onChange(of: store.moduleGeneration) { _ in
                guard !onAppearIsAsync, relaunchesTasksOnModuleUpdate else { return }
                let bindings = store.bindings(component["states"] as? [[String: Any]] ?? [], parameters: componentParameters, scope: componentScope)
                store.perform(onAppearActions, scope: componentScope, locals: bindings)
            }.onDisappear {
                store.perform(component["on_disappear"] as? [Any] ?? [], scope: componentScope, locals: componentParameters)
                store.clearNativeEventSubscriptions(scope: componentScope)
                store.clearNativeTasks(scope: componentScope)
                componentRef?.detach()
            }
            } else {
                EmptyView()
            }
        case .nativeComponentCall:
            if componentContract.family == .plugin {
                renderNativeComponentCall(fields, locals: locals, scope: scope)
            } else {
                EmptyView()
            }
        case .button:
            let label = store.stringify(store.evaluate(fields[NexaDevButtonProperty.label] ?? "", locals: locals, scope: scope))
            let actions = fields[NexaDevButtonProperty.actions] as? [Any] ?? []
            let disabled = nexaDevBoolProperty(fields[NexaDevButtonProperty.disabled], store: store, locals: locals, scope: scope) ?? nexaDevEffectiveBoolDefault(tag, argument: NexaDevButtonProperty.disabled) ?? false
            let loading = nexaDevBoolProperty(fields[NexaDevButtonProperty.loading], store: store, locals: locals, scope: scope) ?? nexaDevEffectiveBoolDefault(tag, argument: NexaDevButtonProperty.loading) ?? false
            let accessibilityLabel: String = {
                if let expression = fields[NexaDevButtonProperty.accessibilityLabel], !(expression is NSNull) {
                    return store.stringify(store.evaluate(expression, locals: locals, scope: scope))
                }
                return label
            }()
            let style: NexaSharedButtonStyleKind? = switch fields[NexaDevButtonProperty.style] as? String {
            case "Bordered": .bordered
            case "Borderless": .borderless
            case "Plain": .plain
            case "BorderedProminent": .borderedProminent
            default: nil
            }
            let size: NexaSharedButtonSizeKind? = switch fields[NexaDevButtonProperty.size] as? String {
            case "Small": .small
            case "Regular": .regular
            case "Large": .large
            default: nil
            }
            let shapeFields = fields[NexaDevButtonProperty.shape] as? [String: Any] ?? [:]
            let encodedShape = fields[NexaDevButtonProperty.shape] as? String
            let shape: NexaSharedButtonShapeKind = {
                if shapeFields["Circle"] != nil || encodedShape == "Circle" { return .circle }
                if let radius = shapeFields["Rounded"] as? Double { return .rounded(CGFloat(radius)) }
                return .capsule
            }()
            let icon = nexaDevIconSpec(fields[NexaDevButtonProperty.icon], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
            let iconOnlyCircle: Bool = {
                if icon != nil, label.isEmpty, case .circle = shape { return true }
                return false
            }()
            let tint: Color? = {
                guard let tintValue = fields[NexaDevButtonProperty.tint] as? [String: Any] else { return nil }
                if let dynamic = tintValue["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                }
                return devColor(tintValue, isDark: colorScheme == .dark)
            }()
            if isNativeMenuItem {
                
                    Button(action: { store.perform(actions, scope: scope, locals: locals) }) {
                        if loading {
                            ProgressView()
                        } else if let icon, let symbol = icon.symbol {
                            Label(label, systemImage: symbol)
                        } else if let icon {
                            Label {
                                Text(label)
                            } icon: {
                                NexaIconView(icon: icon, description: "", size: 17)
                            }
                        } else {
                            Text(label)
                        }
                    }
                    .disabled(disabled || loading)
                    .accessibilityLabel(accessibilityLabel)
                    .tint(tint)
                
            } else {
            NexaButtonPrimitive(
                style: style,
                size: size,
                shape: shape,
                tint: tint,
                loading: loading,
                disabled: disabled,
                accessibilityLabel: accessibilityLabel,
                glass: fields[NexaDevButtonProperty.glass] as? Bool == true,
                iconOnlyCircle: iconOnlyCircle,
                action: { store.perform(actions, scope: scope, locals: locals) },
                label: {
                    if let icon {
                        if nexaDevUsesIconOnlyButtonLabel(fields[NexaDevButtonProperty.label], comment: fields["comment"]) {
                            NexaIconView(icon: icon, description: "", size: 17)
                        } else {
                            Label {
                                Text(label)
                            } icon: {
                                NexaIconView(icon: icon, description: "", size: 17)
                            }
                        }
                    } else {
                        Text(label)
                    }
                }
            )
            }
        case .pressable:
            NexaDevPressableNodeView(fields: fields, module: module, store: store, locals: locals, scope: scope, identity: identity)
        case .textInput:
            let name = fields["state"] as? String ?? ""
            let sourcePlaceholder = fields["placeholder"] as? String ?? ""
            let placeholder = store.localizedText(key: sourcePlaceholder, fallback: sourcePlaceholder)
            let maxLength = nexaDevIntProperty(fields["max_length"], store: store, locals: locals, scope: scope)
            let onChange = fields["on_change"] as? [String: Any]
            let onFocus = fields["on_focus"] as? [Any]
            let initialFocus = store.evaluate(fields["focused"], locals: locals, scope: scope) as? Bool ?? nexaDevEffectiveBoolDefault(tag, argument: "focused") ?? false
            let componentRef = fields["component_ref"].flatMap { value -> NexaTextInputRef? in
                guard !(value is NSNull) else { return nil }
                return store.evaluate(value, locals: locals, scope: scope) as? NexaTextInputRef
            }
            let submitActions = fields["actions"] as? [Any] ?? []
            let keyboard: UIKeyboardType = switch fields["keyboard"] as? String {
            case "Number": .numberPad
            case "Email": .emailAddress
            case "Phone": .phonePad
            case "Url": .URL
            default: .default
            }
            let capitalization: UITextAutocapitalizationType = switch fields["capitalization"] as? String {
            case "None": .none
            case "Words": .words
            case "Characters": .allCharacters
            default: .sentences
            }
            let autofill: UITextContentType? = switch fields["autofill"] as? String {
            case "Username": .username
            case "Password": .password
            case "OneTimeCode": .oneTimeCode
            default: nil
            }
            let returnKey: UIReturnKeyType = switch fields["return_key"] as? String {
            case "Done": .done
            case "Search": .search
            case "Send": .send
            case "Next": .next
            default: .default
            }
            NexaTextInputPrimitive(
                text: Binding(
                    get: { store.stringify(store.value(name, scope: scope)) },
                    set: { store.setValue(name, value: $0, scope: scope) }
                ),
                placeholder: placeholder,
                secure: fields["secure"] as? Bool == true,
                multiline: fields["multiline"] as? Bool == true,
                searchable: fields["searchable"] as? Bool == true,
                maxLength: maxLength,
                fontSize: nexaDevNumberExpression(fields["font_size"], store: store, locals: locals, scope: scope),
                fontFamily: fields["font_family"] as? String,
                fontRelativeTo: fields["font"] as? String == "Title3" ? .title3 : .body,
                fontDefaultSize: fields["font"] as? String == "Title3" ? 20 : 17,
                textColor: nexaDevColorExpression(fields["text_color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope),
                placeholderColor: nexaDevColorExpression(fields["placeholder_color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope),
                clearable: fields["clearable"] as? Bool == true,
                minLines: nexaDevWireInt(fields["min_lines"]),
                maxLines: nexaDevWireInt(fields["max_lines"]),
                keyboard: keyboard,
                returnKey: returnKey,
                autofill: autofill,
                autocorrect: fields["autocorrect"] as? Bool,
                capitalization: capitalization,
                initialFocus: initialFocus,
                componentRef: componentRef,
                onFocusAction: {
                    if let onFocus { store.perform(onFocus, scope: scope, locals: locals) }
                },
                onSubmitAction: submitActions.isEmpty ? nil : { store.perform(submitActions, scope: scope, locals: locals) },
                onChange: { value in
                    if let onChange, let parameter = onChange["parameter"] as? String {
                        var changeLocals = locals
                        changeLocals[parameter] = value
                        store.perform(onChange["actions"] as? [Any] ?? [], scope: scope, locals: changeLocals)
                    }
                }
            )
            default:
                EmptyView()
            }
        }

        @ViewBuilder
        private func secondHalfContent(tag: NexaDevNodeTag, fields: [String: Any], identity: String, componentContract: NexaDevComponentContract) -> some View {
            switch tag {
        case .fastList:
            if let plan = fields["plan"] as? [String: Any],
               let countPlan = plan["Count"] as? [String: Any]
                 ?? plan["Items"] as? [String: Any]
                 ?? plan["Sections"] as? [String: Any],
               let options = countPlan["common"] as? [String: Any] {
            let countSource = plan["Count"] as? [String: Any]
            let itemSource = plan["Items"] as? [String: Any]
            let sectionSource = plan["Sections"] as? [String: Any]
            let countExpression = countSource?["count"]
            let itemExpression = itemSource?["collection"]
            let sourceItems: [Any]? = itemExpression.map { store.evaluate($0, locals: locals, scope: scope) as? [Any] ?? [] }
            let sectionExpression = sectionSource?["collection"]
            let sourceSections: [[Any]]? = sectionExpression.map { store.evaluate($0, locals: locals, scope: scope) as? [[Any]] ?? [] }
            if countExpression != nil || sourceItems != nil || sourceSections != nil {
            let itemCount = countExpression.map {
                max(0, (store.evaluate($0, locals: locals, scope: scope) as? NSNumber)?.intValue ?? 0)
            } ?? (sourceItems?.count ?? 0)
            let sectionMetadata = sourceSections.map { sections in
                var counts: [Int] = []
                var offsets: [Int] = []
                counts.reserveCapacity(sections.count)
                offsets.reserveCapacity(sections.count)
                var total = 0
                for section in sections {
                    offsets.append(total)
                    counts.append(section.count)
                    total += section.count
                }
                return (counts: counts, offsets: offsets, total: total)
            }
            let count = sectionMetadata?.total ?? itemCount
            let axis: NexaDevFastListAxis = {
                if options["axis"] as? String == "Horizontal" {
                    return .horizontal
                }
                if let grid = (options["axis"] as? [String: Any])?["Grid"] as? [String: Any],
                   let columns = nexaDevWireInt(grid["columns"]) {
                    return .grid(max(1, columns))
                }
                if let grid = (options["axis"] as? [String: Any])?["AutoGrid"] as? [String: Any],
                   let minCellWidth = nexaDevWireInt(grid["min_cell_width"]) {
                    return .adaptiveGrid(max(1, minCellWidth))
                }
                if let masonry = (options["axis"] as? [String: Any])?["Masonry"] as? [String: Any],
                   let columns = nexaDevWireInt(masonry["columns"]) {
                    return .masonry(max(1, columns))
                }
                return .vertical
            }()
            let reverseLayout = options[NexaDevKeys.reverseLayout] as? Bool ?? false
            let pageSnap = options[NexaDevKeys.pageSnap] as? Bool ?? false
            let scrollEnabled = nexaDevBoolProperty(options["scroll_enabled"], store: store, locals: locals, scope: scope) ?? true
            let showDividers = options["show_dividers"] as? Bool ?? true
            let hideHorizontalScrollbar = options[NexaDevKeys.hideHorizontalScrollbar] as? Bool ?? false
            let hideVerticalScrollbar = options[NexaDevKeys.hideVerticalScrollbar] as? Bool ?? false
            let indexName = options["index"] as? String ?? "index"
            let itemName = countPlan["item"] as? String
            let sectionName = countPlan["section"] as? String ?? "section"
            let children = options["children"] as? [Any] ?? []
            let itemExtent = options["item_extent"] as? Double
            let spacing = nexaDevDoubleProperty(options["gap"], store: store, locals: locals, scope: scope) ?? 0
            let scrollPositionName = options["scroll_position"] as? String
            let requestedIndex = scrollPositionName.flatMap { name in
                (store.value(name, scope: scope) as? NSNumber)?.intValue
            }
            let scrollPositionCommandRevision = scrollPositionName.map {
                store.stateCommandRevision($0, scope: scope)
            } ?? 0
            let stickyHeaderNodes = options["sticky_header"] as? [Any]
            let swipeConfig = options["swipe_actions"] as? [String: Any]
            let swipeActionNodes = swipeConfig?["children"] as? [Any]
            let swipeEdge: HorizontalEdge = (swipeConfig?["edge"] as? String) == "Leading" ? .leading : .trailing
            let swipeAllowsFullSwipe = swipeConfig?["allows_full_swipe"] as? Bool ?? false
            let stickyHeader = stickyHeaderNodes.map { nodes in
                NexaDevNodeList(nodes: nodes, module: module, store: store, parameters: locals, stateScope: scope)
                    .environment(\.nexaDevNodeIdentity, "\(identity)/sticky-header")
            }
            let sectionHeaderNodes = options["section_header"] as? [Any]
            let sectionHeader = sectionHeaderNodes.map { nodes in
                { (sectionIndex: Int) in
                    var headerLocals = locals
                    headerLocals[sectionName] = sectionIndex
                    if let sourceSections, sourceSections.indices.contains(sectionIndex) {
                        headerLocals["sectionItems"] = sourceSections[sectionIndex]
                    }
                    return NexaDevNodeList(
                        nodes: nodes,
                        module: module,
                        store: store,
                        parameters: headerLocals,
                        stateScope: scope
                    )
                    .environment(\.nexaDevNodeIdentity, "\(identity)/section-header/\(sectionIndex)")
                }
            }
            let onScrollActions = options["on_scroll"] as? [Any]
            let onScrollBeginDragActions = options["on_scroll_begin_drag"] as? [Any]
            let onEndReachedActions = options["on_end_reached"] as? [Any]
            let componentRef = options["component_ref"].flatMap { value -> NexaFastListRef? in
                guard !(value is NSNull) else { return nil }
                return store.evaluate(value, locals: locals, scope: scope) as? NexaFastListRef
            }
            let onMove = options["on_move"] as? [String: Any]
            let isMasonry: Bool = {
                if case .masonry = axis { return true }
                return false
            }()
            let usesPlatformList = (onMove != nil && !isMasonry) || swipeActionNodes != nil
            let moveEnabled = onMove?["enabled"].map {
                store.truthy(store.evaluate($0, locals: locals, scope: scope))
            } ?? false
            let refresh = options["refresh"] as? [String: Any]
            let refreshState = refresh?["state"] as? String
            let refreshActions = refresh?["actions"] as? [Any] ?? []
            let makeRowLocals: (Int, Int, Int) -> [String: Any] = { index, sectionIndex, itemIndex in
                var rowLocals = locals
                rowLocals[indexName] = itemIndex
                if let sourceSections, let itemName,
                   sourceSections.indices.contains(sectionIndex),
                   sourceSections[sectionIndex].indices.contains(itemIndex) {
                    rowLocals[itemName] = sourceSections[sectionIndex][itemIndex]
                    rowLocals[sectionName] = sectionIndex
                } else if let itemName, let sourceItems, sourceItems.indices.contains(index) {
                    rowLocals[itemName] = sourceItems[index]
                }
                return rowLocals
            }
            let keyExpression = options["key"].flatMap { $0 is NSNull ? nil : $0 }
            let rowKey: ((Int, Int, Int) -> AnyHashable)? = keyExpression.map { expression in
                { index, sectionIndex, itemIndex in
                    let value = store.evaluate(
                        expression,
                        locals: makeRowLocals(index, sectionIndex, itemIndex),
                        scope: scope
                    )
                    return (value as? AnyHashable) ?? AnyHashable(store.stringify(value))
                }
            }
            let taskOwner = onEndReachedActions.map { _ in "\(scope)/fast-list/\(identity)" }
            NexaDevFastList(
                count: count,
                usesPlatformList: usesPlatformList,
                showDividers: showDividers,
                hideHorizontalScrollbar: hideHorizontalScrollbar,
                hideVerticalScrollbar: hideVerticalScrollbar,
                axis: axis,
                reverseLayout: reverseLayout,
                pageSnap: pageSnap,
                scrollEnabled: scrollEnabled,
                rowHeight: itemExtent,
                spacing: spacing,
                scrollPosition: requestedIndex,
                sectionCounts: sectionMetadata?.counts,
                sectionOffsets: sectionMetadata?.offsets,
                componentRef: componentRef,
                rowKey: rowKey,
                stickyHeader: stickyHeader,
                sectionHeader: sectionHeader,
                swipeActions: swipeActionNodes.map { nodes in
                    { index, sectionIndex, itemIndex in
                        let rowLocals = makeRowLocals(index, sectionIndex, itemIndex)
                        return NexaDevFastListSwipeActionContent(
                            nodes: nodes,
                            store: store,
                            locals: rowLocals,
                            scope: scope,
                            isDark: colorScheme == .dark
                        ).environment(\.nexaDevNodeIdentity, "\(identity)/swipe-actions/\(index)")
                    }
                },
                swipeEdge: swipeEdge,
                swipeAllowsFullSwipe: swipeAllowsFullSwipe,
                row: { index, sectionIndex, itemIndex in
                    let rowLocals = makeRowLocals(index, sectionIndex, itemIndex)
                    return NexaDevFastListRowContent(
                        nodes: children,
                        module: module,
                        store: store,
                        parameters: rowLocals,
                        stateScope: scope,
                        identity: "\(identity)/row/\(index)"
                    )
                },
                onMove: onMove.map { callback in
                    { source, destination in
                        guard moveEnabled else { return }
                        guard let from = source.first else { return }
                        let to = destination > from ? destination - 1 : destination
                        guard from != to else { return }
                        let callbackLocals = locals.merging([
                            callback["from"] as? String ?? "from": NSNumber(value: from),
                            callback["to"] as? String ?? "to": NSNumber(value: to),
                        ]) { _, newest in newest }
                        store.perform(callback["actions"] as? [Any] ?? [], scope: scope, locals: callbackLocals)
                    }
                },
                moveEnabled: moveEnabled,
                onScrollPositionChanged: scrollPositionName.map { name in
                    { index in
                        store.setScrollPositionFromNative(
                            name,
                            value: index,
                            scope: scope,
                            expectedCommandRevision: scrollPositionCommandRevision
                        )
                    }
                },
                onScroll: onScrollActions.map { actions in
                    {
                        guard scrollPositionName.map({
                            store.stateCommandRevision($0, scope: scope) == scrollPositionCommandRevision
                        }) ?? true else { return }
                        store.perform(actions, scope: scope, locals: locals)
                    }
                },
                onScrollBeginDrag: onScrollBeginDragActions.map { actions in
                    { store.perform(actions, scope: scope, locals: locals) }
                },
                onEndReached: onEndReachedActions.map { actions in
                    {
                        var callbackLocals = locals
                        if let taskOwner { callbackLocals[nexaDevTaskOwnerLocal] = taskOwner }
                        store.perform(actions, scope: scope, locals: callbackLocals)
                    }
                },
                isRefreshing: refreshState.map { store.truthy(store.value($0, scope: scope)) } ?? false,
                onRefresh: refresh.map { _ in
                    { store.perform(refreshActions, scope: scope, locals: locals) }
                }
            ).onDisappear {
                if let taskOwner { store.clearNativeTasks(owner: taskOwner) }
            }
            } else {
                Text("FastList source could not be evaluated.")
            }
            } else {
                Text("FastList source could not be evaluated.")
            }
        case .switchNode:
            let name = fields["state"] as? String ?? ""
            let label = store.stringify(store.evaluate(fields["label"] ?? "", locals: locals, scope: scope))
            let change = fields["on_change"] as? [String: Any]
            let onChange: ((Bool) -> Void)? = {
                if let parameter = change?["parameter"] as? String,
                   let actions = change?["actions"] as? [Any], !actions.isEmpty {
                    return { nextValue in
                        var changeLocals = locals
                        changeLocals[parameter] = nextValue
                        store.perform(actions, scope: scope, locals: changeLocals)
                    }
                }
                return nil
            }()
            NexaSwitchPrimitive(label: Text(label), isOn: Binding(
                get: { store.truthy(store.value(name, scope: scope)) },
                set: { store.setValue(name, value: $0, scope: scope) }
            ), onChange: onChange)
        case .slider:
            let name = fields["state"] as? String ?? ""
            let min = nexaDevDoubleProperty(fields["min"], store: store, locals: locals, scope: scope) ?? 0
            let max = nexaDevDoubleProperty(fields["max"], store: store, locals: locals, scope: scope) ?? 1
            let step = nexaDevDoubleProperty(fields["step"], store: store, locals: locals, scope: scope) ?? 0.0
            let showStepIndicators = nexaDevBoolProperty(fields["show_step_indicators"], store: store, locals: locals, scope: scope) ?? true
            let color: (String) -> Color? = { key in
                guard let value = fields[key] as? [String: Any] else { return nil }
                if let dynamic = value["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                }
                return devColor(value, isDark: colorScheme == .dark)
            }
            let onChange = fields["on_change"] as? [String: Any]
            let onEditingChanged = fields["on_editing_changed"] as? [String: Any]
            NexaSliderPrimitive(value: Binding(
                get: { (store.value(name, scope: scope) as? NSNumber)?.doubleValue ?? min },
                set: { store.setValue(name, value: $0, scope: scope) }
            ), minValue: min, maxValue: max, step: step,
                showStepIndicators: showStepIndicators,
                tint: color("tint"), trackColor: color("track_color"), thumbColor: color("thumb_color"),
                trackHeight: nexaDevNumberExpression(fields["track_height"], store: store, locals: locals, scope: scope),
                thumbSize: nexaDevNumberExpression(fields["thumb_size"], store: store, locals: locals, scope: scope),
                hitSlop: nexaDevNumberExpression(fields["hit_slop"], store: store, locals: locals, scope: scope),
                onChange: { value in
                    if let onChange, let parameter = onChange["parameter"] as? String {
                        var changeLocals = locals
                        changeLocals[parameter] = value
                        store.perform(onChange["actions"] as? [Any] ?? [], scope: scope, locals: changeLocals)
                    }
                },
                onEditingChanged: { editing in
                    if let onEditingChanged, let parameter = onEditingChanged["parameter"] as? String {
                        var changeLocals = locals
                        changeLocals[parameter] = editing
                        store.perform(onEditingChanged["actions"] as? [Any] ?? [], scope: scope, locals: changeLocals)
                    }
                })
        case .progressBar:
            let progress = nexaDevDoubleProperty(fields["progress"], store: store, locals: locals, scope: scope)
            let style = fields[NexaDevKeys.style] as? [String: Any] ?? [:]
            let color: (String) -> Color? = { key in
                guard let value = style[key] as? [String: Any] else { return nil }
                if let dynamic = value["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                }
                return devColor(value, isDark: colorScheme == .dark)
            }
            NexaProgressBarPrimitive(
                progress: progress,
                tint: color("tint"),
                trackColor: color("track_color"),
                thickness: nexaDevNumberExpression(style["thickness"], store: store, locals: locals, scope: scope).map { max($0, 0) },
                cornerRadius: nexaDevNumberExpression(style["corner_radius"], store: store, locals: locals, scope: scope).map { max($0, 0) }
            )
        case .progressRing:
            let progress = nexaDevDoubleProperty(fields["progress"], store: store, locals: locals, scope: scope)
            let style = fields[NexaDevKeys.style] as? [String: Any] ?? [:]
            let color: (String) -> Color? = { key in
                guard let value = style[key] as? [String: Any] else { return nil }
                if let dynamic = value["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                }
                return devColor(value, isDark: colorScheme == .dark)
            }
            NexaProgressRingPrimitive(
                progress: progress,
                tint: color("tint"),
                trackColor: color("track_color"),
                size: nexaDevNumberExpression(style["size"], store: store, locals: locals, scope: scope).map { max($0, 0) },
                thickness: nexaDevNumberExpression(style["thickness"], store: store, locals: locals, scope: scope).map { max($0, 0) }
            )
        case .segmentedControl:
            let name = fields["state"] as? String ?? ""
            let items = store.evaluate(fields["items"] ?? NSNull(), locals: locals, scope: scope) as? [String] ?? []
            let color: (String) -> Color? = { key in
                guard let value = fields[key] as? [String: Any] else { return nil }
                if let dynamic = value["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                }
                return devColor(value, isDark: colorScheme == .dark)
            }
            let fontSize = nexaDevNumberExpression(fields["font_size"], store: store, locals: locals, scope: scope)
            let fontWeight: Font.Weight? = switch fields["font_weight"] as? String {
            case "Normal": .regular
            case "Medium": .medium
            case "Semibold": .semibold
            case "Bold": .bold
            default: nil
            }
            NexaSegmentedControlPrimitive(items: items, selection: Binding(
                get: { store.value(name, scope: scope) as? String ?? "" },
                set: { store.setValue(name, value: $0, scope: scope) }
            ), animation: nexaDevAnimation(fields["animation"]), tint: color("tint"), background: color("background"), textColor: color("text_color"), selectedTextColor: color("selected_text_color"), fontSize: fontSize, fontWeight: fontWeight, height: nexaDevNumberExpression(fields["height"], store: store, locals: locals, scope: scope), cornerRadius: nexaDevNumberExpression(fields["corner_radius"], store: store, locals: locals, scope: scope), borderColor: color("border_color"), borderWidth: nexaDevNumberExpression(fields["border_width"], store: store, locals: locals, scope: scope))
        case .picker:
            let name = fields["state"] as? String ?? ""
            let items = store.evaluate(fields["items"] ?? NSNull(), locals: locals, scope: scope) as? [String] ?? []
            let evaluatedItemIcons = fields["item_icons"].flatMap { value -> [Any]? in
                if value is NSNull { return nil }
                return store.evaluate(value, locals: locals, scope: scope) as? [Any]
            } ?? []
            let itemIcons = evaluatedItemIcons.compactMap { nexaDevIconSpec($0, store: store, locals: locals, scope: scope, isDark: colorScheme == .dark) }
            let icon = nexaDevIconSpec(fields["icon"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
            let label = fields["label"].flatMap { value in
                value is NSNull ? nil : store.stringify(store.evaluate(value, locals: locals, scope: scope))
            }
            let tint: Color? = {
                guard let tintValue = fields["tint"] as? [String: Any] else { return nil }
                if let dynamic = tintValue["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                }
                return devColor(tintValue, isDark: colorScheme == .dark)
            }()
            NexaPickerPrimitive(selection: Binding(
                get: { store.value(name, scope: scope) as? String ?? "" },
                set: { store.setValue(name, value: $0, scope: scope) }
            ), items: items, itemIcons: itemIcons, icon: icon, tint: tint, hasLabel: label != nil) {
                if let label {
                    Text(label)
                } else {
                    EmptyView()
                }
            }
        case .pickerDate:
            let pickerFields = fields["props"] as? [String: Any] ?? fields
            let integer: (String) -> Int64? = { key in
                nexaDevInt64Property(pickerFields[key], store: store, locals: locals, scope: scope)
            }
            let string: (String) -> String? = { key in
                nexaDevStringProperty(pickerFields[key], store: store, locals: locals, scope: scope)
            }
            let boolean: (String) -> Bool? = { key in
                nexaDevBoolProperty(pickerFields[key], store: store, locals: locals, scope: scope)
            }
            let number: (String) -> CGFloat? = { key in
                nexaDevNumberExpression(pickerFields[key], store: store, locals: locals, scope: scope)
            }
            let color: (String) -> Color? = { key in
                guard let value = pickerFields[key] as? [String: Any] else { return nil }
                if let dynamic = value["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                }
                return devColor(value, isDark: colorScheme == .dark)
            }
            let timestampName = pickerFields["timestamp_state"] as? String
            let startName = pickerFields["start_timestamp_state"] as? String
            let endName = pickerFields["end_timestamp_state"] as? String
            let timestampBinding: Binding<Int64>? = timestampName.map { name in
                Binding(
                    get: {
                        let value = store.value(name, scope: scope)
                        return (value as? NSNumber)?.int64Value ?? (value as? Int64) ?? 0
                    },
                    set: { store.setValue(name, value: $0, scope: scope) }
                )
            }
            let startBinding: Binding<Int64>? = startName.map { name in
                Binding(
                    get: {
                        let value = store.value(name, scope: scope)
                        return (value as? NSNumber)?.int64Value ?? (value as? Int64) ?? 0
                    },
                    set: { store.setValue(name, value: $0, scope: scope) }
                )
            }
            let endBinding: Binding<Int64>? = endName.map { name in
                Binding(
                    get: {
                        let value = store.value(name, scope: scope)
                        return (value as? NSNumber)?.int64Value ?? (value as? Int64) ?? 0
                    },
                    set: { store.setValue(name, value: $0, scope: scope) }
                )
            }
            NexaDatePickerPrimitive(
                timestamp: timestampBinding,
                startTimestamp: startBinding,
                endTimestamp: endBinding,
                pickerType: pickerFields["picker_type"] as? String ?? "Date",
                style: pickerFields["style"] as? String ?? "Automatic",
                selection: pickerFields["selection"] as? String ?? "Single",
                minimum: integer("minimum"),
                maximum: integer("maximum"),
                tint: color("tint"),
                textColor: color("text_color"),
                backgroundColor: color("background_color"),
                pickerBackgroundColor: color("picker_background_color"),
                borderColor: color("border_color"),
                borderWidth: number("border_width"),
                cornerRadius: number("corner_radius"),
                localeIdentifier: string("locale"),
                timeZoneIdentifier: string("time_zone"),
                is24Hour: boolean("is_24_hour"),
                enabled: boolean("enabled"),
                accessibilityLabel: string("accessibility_label")
            )
        case .icon:
            let icon = nexaDevIconSpec(fields["icon"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
                ?? NexaIconSpec(symbol: "questionmark")
            NexaIconView(icon: icon, description: nil, size: nil)
        case .systemIcon:
            let icon = nexaDevIconSpec(fields["icon"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
                ?? NexaIconSpec(symbol: "questionmark")
            let description = fields["description"] as? String
            let size = nexaDevNumberExpression(fields["size"], store: store, locals: locals, scope: scope)
            let tintValue = fields["tint"] as? [String: Any] ?? [:]
            let tint: Color? = if let dynamic = tintValue["Dynamic"] {
                devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
            } else {
                devColor(fields["tint"], isDark: colorScheme == .dark)
            }
            NexaIconView(icon: icon, description: description, size: size, tint: tint)
        case .fontIcon:
            let glyphValue = store.evaluate(fields["glyph"] ?? 0, locals: locals, scope: scope)
            let glyph = (glyphValue as? NSNumber)?.int32Value ?? -1
            let family = fields["font_family"] as? String ?? ""
            let description = fields["description"] as? String
            let size: CGFloat? = nexaDevDoubleProperty(fields["size"], store: store, locals: locals, scope: scope)
                .map { CGFloat(min(512.0, max(1.0, $0))) }
            let tintValue = fields["tint"] as? [String: Any] ?? [:]
            let tint: Color? = if let dynamic = tintValue["Dynamic"] {
                devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
            } else {
                devColor(fields["tint"], isDark: colorScheme == .dark)
            }
            NexaFontIconPrimitive(
                glyph: glyph,
                fontFamily: family,
                description: description,
                size: size,
                tint: tint,
                layers: nexaDevIconLayers(fields["layers"]),
                layerColors: nexaDevIconLayerColors(fields["layer_colors"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
            )
        case .linearGradient:
            let start = nexaDevColorExpression(fields["start_color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) ?? .clear
            let end = nexaDevColorExpression(fields["end_color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) ?? .clear
            let direction = fields["direction"] as? String ?? "top_to_bottom"
            let points: (UnitPoint, UnitPoint) = switch direction {
            case "bottom_to_top", "BottomToTop": (.bottom, .top)
            case "leading_to_trailing", "LeadingToTrailing": (.leading, .trailing)
            case "trailing_to_leading", "TrailingToLeading": (.trailing, .leading)
            case "top_to_bottom", "TopToBottom": (.top, .bottom)
            default: (.top, .bottom)
            }
            let height = nexaDevDoubleProperty(fields["height"], store: store, locals: locals, scope: scope) ?? 180
            NexaLinearGradientPrimitive(colors: [start, end], startPoint: points.0, endPoint: points.1, height: height)
        case .image:
            let source = fields["source"] as? [String: Any] ?? [:]
            let description = fields["description"] as? String ?? ""
            let fit: NexaImageScale = (fields["fit"] as? String ?? fields["scale"] as? String) == "Fill" ? .fill : .fit
            let placeholder = fields["placeholder"] as? String
            let showLoadingIndicator = fields["show_loading_indicator"] as? Bool ?? false
            let autoReplay = fields["auto_replay"] as? Bool ?? true
            let style = fields[NexaDevKeys.style] as? [String: Any] ?? [:]
            let fitHeight: CGFloat? = {
                let h = nexaDevDimension(style["height"], store: store, locals: locals, scope: scope)
                    ?? nexaDevDimension(style["max_height"], store: store, locals: locals, scope: scope)
                let w = nexaDevDimension(style["width"], store: store, locals: locals, scope: scope)
                let hv: CGFloat? = if case .fixed(let v) = h { v } else { nil }
                let wv: CGFloat? = if case .fixed(let v) = w { v } else { nil }
                return switch (wv, hv) {
                case (let a?, let b?): max(a, b)
                case (nil, let b?): b
                case (let a?, nil): a
                case (nil, nil): nil
                }
            }()
            let hasHeightBound = nexaDevDimension(style["height"], store: store, locals: locals, scope: scope) != nil
                || nexaDevDimension(style["max_height"], store: store, locals: locals, scope: scope) != nil
            let fillWidthWithoutBound = fit == .fill
                && nexaDevDimension(style["width"], store: store, locals: locals, scope: scope) == nil
                && nexaDevDimension(style["max_width"], store: store, locals: locals, scope: scope) == nil
            let sizeStyle: [String: Any] = {
                var sizedStyle = style
                if nexaDevDimension(sizedStyle["width"], store: store, locals: locals, scope: scope) == nil
                    && nexaDevDimension(sizedStyle["max_width"], store: store, locals: locals, scope: scope) == nil {
                    sizedStyle["width"] = "Fill"
                }
                if nexaDevDimension(sizedStyle["height"], store: store, locals: locals, scope: scope) == nil {
                    sizedStyle["height"] = sizedStyle["max_height"]
                }
                return sizedStyle
            }()
            Group {
                if fit == .fill && hasHeightBound {
                    Color.clear
                        .modifier(NexaDevSizeModifier(style: sizeStyle, store: store, locals: locals, scope: scope, frameAlignment: .center))
                        .overlay { imageSourceView(source: source, description: description, fit: fit, placeholder: placeholder, showLoadingIndicator: showLoadingIndicator, autoReplay: autoReplay, fitHeight: fitHeight) }
                        .clipped()
                        .contentShape(Rectangle())
                        .modifier(NexaDevSurfaceModifier(style: style, store: store, locals: locals, scope: scope))
                } else {
                    imageSourceView(source: source, description: description, fit: fit, placeholder: placeholder, showLoadingIndicator: showLoadingIndicator, autoReplay: autoReplay, fitHeight: fitHeight)
                        .modifier(NexaDevImageFillStepModifier(enabled: fillWidthWithoutBound))
                        .modifier(NexaDevGeneralStyleModifier(style: style, store: store, locals: locals, scope: scope, frameAlignment: .center))
                }
            }
        case .refreshControl:
            let state = fields["state"] as? String ?? ""
            let enabled = nexaDevBoolProperty(fields["enabled"], store: store, locals: locals, scope: scope) ?? true
            let actions = fields["actions"] as? [Any] ?? []
            let children = fields["children"] as? [Any] ?? []
            let content = NexaRefreshPrimitive(hasNativeScrollOwner: nexaDevContainsNativeScrollOwner(children)) {
                NexaDevNodeList(
                    nodes: children,
                    module: module,
                    store: store,
                    parameters: locals,
                    stateScope: scope
                )
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            if !enabled {
                content
            } else {
            content.refreshable {
                store.perform(actions, scope: scope, locals: locals)
                while store.truthy(store.value(state, scope: scope)) {
                    try? await Task.sleep(nanoseconds: 100_000_000)
                }
            }
            }
        case .forEach:
            let collection = fields[NexaDevForEachProperty.collection] ?? []
            let programKey = nexaDevProgramCacheKey(identity, "foreach.collection")
            let values = store.evaluate(
                collection,
                locals: locals,
                scope: scope,
                programKey: programKey
            ) as? [Any] ?? []
            let itemName = fields[NexaDevForEachProperty.item] as? String ?? "item"
            let indexName = fields[NexaDevForEachProperty.index] as? String ?? "index"
            let children = fields[NexaDevForEachProperty.children] as? [Any] ?? []
            ForEach(values.indices, id: \.self) { position in
                let rowLocals = {
                    var itemLocals = locals
                    itemLocals[itemName] = values[position]
                    itemLocals[indexName] = Int32(position)
                    return itemLocals
                }()
                Group {
                    ForEach(children.indices, id: \.self) { childIndex in
                        renderChild(
                            children[childIndex],
                            locals: rowLocals,
                            scope: scope,
                            identity: "\(identity)/items/\(position)/\(childIndex)"
                        )
                    }
                }
            }
        case .selectionScope:
            let binding = fields[NexaDevKeys.selectionBinding] as? String ?? ""
            let selectorValue = store.evaluate(
                fields[NexaDevKeys.selectionSelector] ?? NSNull(),
                locals: locals,
                scope: scope,
                programKey: nexaDevProgramCacheKey(identity, "selection.selector")
            )
            let scopedLocals: [String: Any] = {
                var scoped = locals
                if !binding.isEmpty {
                    scoped[binding] = selectorValue
                }
                return scoped
            }()
            let children = fields[NexaDevKeys.children] as? [Any] ?? []
            NexaDevNodeList(
                nodes: children,
                module: module,
                store: store,
                parameters: scopedLocals,
                stateScope: scope
            ).transition(.identity)
        case .ifNode:
            let condition = fields["condition"].map { store.truthy(store.evaluate($0, locals: locals, scope: scope)) } ?? false
            let stateName = nexaDevTransitionStateName(fields["condition"])
            let renderContent: (Bool, [String: Any]) -> NexaDevNodeList = { target, targetLocals in
                let children = target
                    ? fields["then_body"] as? [Any] ?? []
                    : fields["else_body"] as? [Any] ?? []
                return NexaDevNodeList(
                    nodes: children,
                    module: module,
                    store: store,
                    parameters: targetLocals,
                    stateScope: scope
                )
            }
            Group {
                if let transition = nexaDevTransition(fields["transition"]) {
                    let animation = nexaDevAnimation(fields["transition_animation"]) ?? .default
                    if stateName != nil {
                        NexaDevAnimatedWhen(
                            value: condition,
                            animation: animation,
                            transition: transition
                        ) { target in
                            renderContent(target, nexaDevTransitionLocals(locals, stateName: stateName, target: target))
                        }
                    } else {
                        renderContent(condition, locals)
                            .transition(transition)
                            .animation(animation, value: condition)
                    }
                } else {
                    renderContent(condition, locals)
                        .transition(.identity)
                }
            }
        case .whenNode:
            let rawValue = store.evaluate(
                fields["value"] ?? NSNull(),
                locals: locals,
                scope: scope,
                programKey: nexaDevProgramCacheKey(identity, "when.value")
            )
            let value = store.stringify(rawValue)
            let cases = fields["cases"] as? [[String: Any]] ?? []
            let staticCaseBodies = store.cachedStaticWhenCaseBodies(
                cases,
                cacheKey: nexaDevProgramCacheKey(identity, "when.cases")
            )
            let stateName = nexaDevTransitionStateName(fields["value"])
            let renderContent: (String, [String: Any]) -> NexaDevNodeList = { target, targetLocals in
                let selectedChildren: [Any]
                if let staticCaseBodies {
                    selectedChildren = staticCaseBodies[target] ?? fields["else_body"] as? [Any] ?? []
                } else {
                    let matchingCase = cases.first { item in
                        store.stringify(store.evaluate(item["value"] ?? NSNull(), locals: targetLocals, scope: scope)) == target
                    }
                    selectedChildren = matchingCase?["body"] as? [Any] ?? fields["else_body"] as? [Any] ?? []
                }
                return NexaDevNodeList(
                    nodes: selectedChildren,
                    module: module,
                    store: store,
                    parameters: targetLocals,
                    stateScope: scope
                )
            }
            Group {
                if let transition = nexaDevTransition(fields["transition"]) {
                    let animation = nexaDevAnimation(fields["transition_animation"]) ?? .default
                    if let stableValue = rawValue as? AnyHashable, stateName != nil {
                        NexaDevAnimatedWhen(
                            value: stableValue,
                            animation: animation,
                            transition: transition
                        ) { target in
                            renderContent(store.stringify(target.base), nexaDevTransitionLocals(locals, stateName: stateName, target: target.base))
                        }
                    } else {
                        renderContent(value, locals)
                            .transition(transition)
                            .animation(animation, value: value)
                    }
                } else {
                    renderContent(value, locals)
                        .transition(.identity)
                }
            }
        case .link:
            let urlText = store.stringify(store.evaluate(fields["url"] ?? "", locals: locals, scope: scope))
            let children = fields["children"] as? [Any] ?? []
            NexaLinkPrimitive(destination: URL(string: urlText)) {
                NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            }
        case .accessibility:
            let label = store.stringify(store.evaluate(fields["label"] ?? "", locals: locals, scope: scope))
            let hint = fields["hint"].flatMap { $0 is NSNull ? nil : store.stringify(store.evaluate($0, locals: locals, scope: scope)) }
            let value = fields["value"].flatMap { $0 is NSNull ? nil : store.stringify(store.evaluate($0, locals: locals, scope: scope)) }
            let children = fields["children"] as? [Any] ?? []
            let omitLabel = children.count == 1
                && ((children.first as? [String: Any])?[NexaDevNodeKind.image] as? [String: Any])?["description"] as? String == label
            NexaAccessibilityPrimitive(
                label: Text(label),
                hint: hint.map { Text($0) },
                value: value.map { Text($0) },
                role: fields["role"] as? String ?? "None",
                omitLabel: omitLabel
            ) {
                NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            }
        case .keyboardAware:
            let children = fields["children"] as? [Any] ?? []
            let toolbar = fields[NexaDevKeys.keyboardToolbar] as? [Any]
            let dismissMode = fields["dismiss"] as? String == "Interactive" ? ScrollDismissesKeyboardMode.interactively : .never
            let behavior = fields["behavior"] as? String == "Avoid" ? "avoid" : "stay"
            let hasNativeScrollOwner = nexaDevContainsNativeScrollOwner(children)
            let renderedChildren = NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            let renderedToolbar = toolbar.map {
                NexaDevNodeList(nodes: $0, module: module, store: store, parameters: locals, stateScope: scope)
            }
            let eventHandler: (Any?) -> ((NexaKeyboardEvent) -> Void)? = { raw in
                guard let handler = raw as? [String: Any],
                      let parameter = handler["parameter"] as? String else { return nil }
                let actions = handler["actions"] as? [Any] ?? []
                return { event in
                    var eventLocals = locals
                    eventLocals[parameter] = [
                        "height": event.nexa_field_height,
                        "duration": event.nexa_field_duration,
                    ]
                    store.perform(actions, scope: scope, locals: eventLocals)
                }
            }
            NexaKeyboardAwarePrimitive(
                behavior: behavior == "stay" ? .stay : .avoid,
                hasNativeScrollOwner: hasNativeScrollOwner,
                dismissMode: dismissMode,
                hideHorizontalScrollbar: fields[NexaDevKeys.hideHorizontalScrollbar] as? Bool ?? false,
                hideVerticalScrollbar: fields[NexaDevKeys.hideVerticalScrollbar] as? Bool ?? false,
                focusedInputOffset: nexaDevNumberExpression(fields[NexaDevKeys.focusedInputOffset], store: store, locals: locals, scope: scope) ?? 0,
                hasToolbar: toolbar != nil,
                onShow: eventHandler(fields[NexaDevKeys.keyboardOnShow]),
                onHide: eventHandler(fields[NexaDevKeys.keyboardOnHide])
            ) { renderedChildren } toolbar: {
                if let renderedToolbar { renderedToolbar }
            }
        case .appBottomBar:
            let rawState = fields["state"] as? String ?? ""
            let state = rawState.isEmpty ? "__nexa_auto_tab_\(identity)" : rawState
            let tabs = fields["tabs"] as? [[String: Any]] ?? []
            let initialTab = rawState.isEmpty ? (tabs.first?["index"] as? Int ?? 0) : 0
            let customBar = fields["custom_bar"] as? [Any]
            let hideWhenPushed = fields["hide_when_pushed"] as? Bool ?? false
            let reselectToRoot = fields["reselect_to_root"] as? Bool ?? false
            let minimizeOnScroll = fields["minimize_on_scroll"] as? Bool ?? false
            let tintValue = fields["tint"] as? [String: Any]
            let tint: Color? = {
                guard let tintValue else { return nil }
                if let dynamic = tintValue["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                }
                return devColor(tintValue, isDark: colorScheme == .dark)
            }()
            let selection = Binding(
                get: { (store.value(state, scope: scope) as? NSNumber)?.intValue ?? initialTab },
                set: {
                    let current = (store.value(state, scope: scope) as? NSNumber)?.intValue ?? initialTab
                    if reselectToRoot && current == $0 {
                        NotificationCenter.default.post(
                            name: NSNotification.Name("NexaTabReselect"),
                            object: Int32($0)
                        )
                    }
                    store.setValue(state, value: $0, scope: scope)
                }
            )
            let selectedTab = selection.wrappedValue
            let tabToolbars = tabs.map { tab -> [[String: Any]] in
                nexaDevTabToolbars(tab)
            }
            let tabTitle: ([String: Any]) -> String = { tab in
                nexaDevStringProperty(tab["label"], store: store, locals: locals, scope: scope) ?? ""
            }
            let titledTabs = tabs.filter {
                $0["navigation_title"] is [String: Any] || !nexaDevTabToolbars($0).isEmpty
            }
            let activeToolbars = tabs.indices.first { tabIndex in
                let tab = tabs[tabIndex]
                let tag = tab["index"] as? Int ?? tabIndex
                return selectedTab == tag
            }.map { tabToolbars[$0] } ?? []
            let activeTabForTitle = tabs.first(where: { nexaDevWireInt($0["index"]) == selectedTab })
            let activeNavTitleForTabs = activeTabForTitle?["navigation_title"] as? [String: Any]
            let activeTabsTitle = activeNavTitleForTabs?["title"].map { store.stringify(store.evaluate($0, locals: locals, scope: scope)) } ?? ""
            let activeTabsInline = (activeNavTitleForTabs?["mode"] as? String) != "Large"
            let tabPage: (Int) -> NexaDevTabPageView = { index in
                NexaDevTabPageView(
                    tab: tabs[index],
                    index: index,
                    module: module,
                    store: store,
                    locals: locals,
                    scope: scope,
                    identity: identity,
                    isEdgeToEdgeRoot: isEdgeToEdgeRoot
                )
            }
            Group {
            if customBar != nil {
                TabView(selection: selection) {
                    ForEach(tabs.indices, id: \.self) { index in
                        tabPage(index)
                            .background(NexaCustomTabBarAttachmentPrimitive().frame(width: 0, height: 0))
                            .modifier(NexaCustomTabBarVisibilityPrimitive())
                            .tag(tabs[index]["index"] as? Int ?? index)
                    }
                }.modifier(NexaAppBottomBarPrimitive(
                    tint: tint,
                    adaptiveStyle: false,
                    activatesSearchTab: false,
                    minimizeOnScroll: minimizeOnScroll
                ))
            } else if #available(iOS 18.0, *) {
                TabView(selection: selection) {
                    ForEach(0..<tabs.count, id: \.self) { index in
                        let tab = tabs[index]
                        let icon = nexaDevIconSpec(tab["icon"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
                        let title = tabTitle(tab)
                        let tag = tab["index"] as? Int ?? index
                        let badge = nexaDevTabBadge(tab, store: store, locals: locals, scope: scope)
                        if let icon {
                            if tab["role"] as? String == "search" {
                                if badge.isEmpty {
                                    Tab(value: tag, role: .search) { tabPage(index) } label: {
                                        NexaTabLabelPrimitive(title: Text(title), icon: icon)
                                    }
                                } else {
                                    Tab(value: tag, role: .search) { tabPage(index) } label: {
                                        NexaTabLabelPrimitive(title: Text(title), icon: icon)
                                    }
                                        .badge(badge)
                                }
                            } else {
                                if badge.isEmpty {
                                    Tab(value: tag) { tabPage(index) } label: {
                                        NexaTabLabelPrimitive(title: Text(title), icon: icon)
                                    }
                                } else {
                                    Tab(value: tag) { tabPage(index) } label: {
                                        NexaTabLabelPrimitive(title: Text(title), icon: icon)
                                    }
                                        .badge(badge)
                                }
                            }
                        } else {
                            if badge.isEmpty {
                                Tab(value: tag) { tabPage(index) } label: { Text(title) }
                            } else {
                                Tab(value: tag) { tabPage(index) } label: { Text(title) }
                                    .badge(badge)
                            }
                        }
                    }
                }.modifier(NexaAppBottomBarPrimitive(
                    tint: tint,
                    adaptiveStyle: customBar == nil,
                    activatesSearchTab: tabs.contains { $0["role"] as? String == "search" },
                    minimizeOnScroll: minimizeOnScroll
                ))
            } else {
                TabView(selection: selection) {
                    ForEach(tabs.indices, id: \.self) { index in
                        let tab = tabs[index]
                        let tabItem = tabPage(index)
                            .tabItem {
                                let icon = nexaDevIconSpec(tab["icon"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
                                let legacyTitle = tabTitle(tab)
                                if let icon {
                                    NexaTabLabelPrimitive(title: Text(legacyTitle), icon: icon)
                                } else {
                                    Text(legacyTitle)
                                }
                            }
                            .tag(tab["index"] as? Int ?? index)
                        let badge = nexaDevTabBadge(tab, store: store, locals: locals, scope: scope)
                        if badge.isEmpty {
                            tabItem
                        } else {
                            tabItem.badge(badge)
                        }
                    }
                }.modifier(NexaAppBottomBarPrimitive(
                    tint: tint,
                    adaptiveStyle: false,
                    activatesSearchTab: false,
                    minimizeOnScroll: minimizeOnScroll
                ))
            }
            }
            .onReceive(NotificationCenter.default.publisher(for: NSNotification.Name("NexaSelectTab"))) { note in
                guard let target = (note.object as? String)?.lowercased() else { return }
                for (index, tab) in tabs.enumerated() {
                    let tag = tab["index"] as? Int ?? index
                    let label = (tab["label"] as? String ?? "").lowercased().replacingOccurrences(of: " ", with: "_")
                    let role = (tab["role"] as? String ?? "").lowercased()
                    let matches = [
                        "\(tag)", "tab_\(tag)", "tab\(tag)",
                        "\(index)", "tab_\(index)", "tab\(index)",
                        label, "tab_\(label)", role
                    ].filter { !$0.isEmpty }
                    if matches.contains(target) {
                        selection.wrappedValue = tag
                        break
                    }
                }
            }
            .environment(\.nexaDevHideTabBarWhenPushed, hideWhenPushed)
            .environment(\.nexaDevCustomTabBarPresent, customBar != nil)
            .environment(\.nexaDevTabReselectToRoot, reselectToRoot)
            .modifier(NexaDevTabBarMinimizeModifier(minimizeOnScroll: minimizeOnScroll))
            .modifier(NexaDevCustomTabBarStepModifier(customBar: customBar, module: module, store: store, locals: locals, scope: scope, identity: identity))
            .modifier(NexaDevTabsNavTitleStepModifier(
                show: !titledTabs.isEmpty || !activeToolbars.isEmpty,
                title: activeTabsTitle,
                inline: activeTabsInline,
                toolbars: activeToolbars,
                module: module,
                store: store,
                locals: locals,
                scope: scope,
                identity: identity
            ))
            .environment(\.nexaDevSelectedTabIndex, Int32(selectedTab))
            
        case .pagePager:
            let state = fields["state"] as? String ?? ""
            let progressState = fields["progress"] as? String
            let showIndicator = fields["show_indicator"] as? Bool ?? true
            let pages = fields["pages"] as? [[Any]] ?? []
            NexaDevPagePagerView(
                state: state,
                progressState: progressState,
                showIndicator: showIndicator,
                pages: pages,
                module: module,
                store: store,
                locals: locals,
                scope: scope,
                identity: identity
            )
        case .toolbar:
            let children = fields["children"] as? [Any] ?? []
            let placement: ToolbarItemPlacement = fields["placement"] as? String == "Leading" ? .topBarLeading : .topBarTrailing
            EmptyView().toolbar {
                ToolbarItemGroup(placement: placement) {
                    ForEach(children.indices, id: \.self) { index in
                        toolbarItem(children[index], locals: locals, scope: scope, identity: "\(identity)/children/\(index)")
                    }
                }
            }
        case .bottomSheet:
            let children = fields["children"] as? [Any] ?? []
            let componentRef = fields["component_ref"]
                .flatMap { value -> NexaBottomSheetRef? in
                    guard !(value is NSNull) else { return nil }
                    return store.evaluate(value, locals: locals, scope: scope) as? NexaBottomSheetRef
                } ?? NexaBottomSheetRef()
            let contentSized = fields["content_sized"] as? Bool ?? false
            let cornerRadius = nexaDevNumberExpression(fields["corner_radius"], store: store, locals: locals, scope: scope)
            let detentFractions = (fields["detents"] as? [NSNumber] ?? [0.5, 1.0])
                .map { CGFloat(truncating: $0) }
            let detents = Set(detentFractions.map { PresentationDetent.fraction($0) })
            let initialFraction = (fields["initial_detent"] as? NSNumber)
                .map { CGFloat(truncating: $0) } ?? detentFractions.first ?? 0.5
            let initialDetent = PresentationDetent.fraction(initialFraction)
            let showDragIndicator = nexaDevBoolProperty(fields["show_drag_indicator"], store: store, locals: locals, scope: scope) ?? true
            let contentPadding = nexaDevNumberExpression(fields["content_padding"], store: store, locals: locals, scope: scope) ?? 0
            let allowsDismissal = nexaDevBoolProperty(fields["allows_dismissal"], store: store, locals: locals, scope: scope) ?? true
            let onDismissActions = fields["on_dismiss"] as? [Any] ?? []
            let backgroundColor: Color? = {
                if let value = fields["background_color"] as? [String: Any] {
                    if let dynamic = value["Dynamic"] {
                        return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                    }
                    return devColor(value, isDark: colorScheme == .dark)
                }
                return nil
            }()
            let scrimColor: Color? = {
                if let value = fields["scrim_color"] as? [String: Any] {
                    if let dynamic = value["Dynamic"] {
                        return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                    }
                    return devColor(value, isDark: colorScheme == .dark)
                }
                return nil
            }()
            let isPresentedState = fields["is_presented"] as? String
            let externalPresented: Binding<Bool>? = isPresentedState.flatMap { stateName in
                guard !stateName.isEmpty else { return nil }
                return Binding(
                    get: { store.truthy(store.value(stateName, scope: scope)) },
                    set: { store.setValue(stateName, value: $0, scope: scope) }
                )
            }
            NexaBottomSheetPrimitive(
                componentRef: componentRef,
                externalPresented: externalPresented,
                contentSized: contentSized,
                contentPadding: contentPadding,
                cornerRadius: cornerRadius,
                detents: detents,
                initialDetent: initialDetent,
                showDragIndicator: showDragIndicator,
                allowsDismissal: allowsDismissal,
                allowsBackgroundInteraction: nexaDevBoolProperty(fields["allows_background_interaction"], store: store, locals: locals, scope: scope) ?? false,
                shouldDismissOnBackPress: nexaDevBoolProperty(fields["should_dismiss_on_back_press"], store: store, locals: locals, scope: scope) ?? true,
                backgroundColor: backgroundColor,
                scrimColor: scrimColor,
                onDismiss: { store.perform(onDismissActions, scope: scope, locals: locals) }
            ) {
                NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            }
        case .dialog:
            let state = fields["state"] as? String ?? ""
            let title = store.stringify(store.evaluate(fields["title"] ?? NSNull(), locals: locals, scope: scope))
            let message = store.stringify(store.evaluate(fields["message"] ?? NSNull(), locals: locals, scope: scope))
            let children = fields["children"] as? [Any] ?? []
            NexaAlertDialogPrimitive(isPresented: Binding(
                get: { store.truthy(store.value(state, scope: scope)) },
                set: { store.setValue(state, value: $0, scope: scope) }
            ), title: Text(title), message: message.isEmpty ? nil : Text(message)) {
                NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            }
        case .confirmationDialog:
            let state = fields["state"] as? String ?? ""
            let title = store.stringify(store.evaluate(fields["title"] ?? NSNull(), locals: locals, scope: scope))
            let children = fields["children"] as? [Any] ?? []
            NexaConfirmationDialogPrimitive(isPresented: Binding(
                get: { store.truthy(store.value(state, scope: scope)) },
                set: { store.setValue(state, value: $0, scope: scope) }
            ), title: Text(title)) {
                NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            }
        case .navigationStack:
            navigationStack(fields, locals: locals, scope: scope, identity: identity)
        case .navigationSplitView:
            let sidebar = fields["sidebar"] as? [Any] ?? []
            let detail = fields["detail"] as? [Any] ?? []
            let visibleState = fields["detail_visible"] as? String ?? ""
            let sidebarView = NexaDevNodeList(nodes: sidebar, module: module, store: store, parameters: locals, stateScope: scope)
            let detailView = NexaDevNodeList(nodes: detail, module: module, store: store, parameters: locals, stateScope: scope)
            NexaNavigationSplitViewPrimitive(
                detailVisible: Binding(
                    get: { store.value(visibleState, scope: scope) as? Bool ?? false },
                    set: { store.setValue(visibleState, value: $0, scope: scope) }
                ),
                sidebar: {
                    sidebarView
                },
                detail: {
                    detailView
                }
            )
        case .navigationLink:
            let screenIndex = (fields["destination"] as? NSNumber)?.intValue
                ?? (fields["destination"] as? Int) ?? -1
            let screens = module["screens"] as? [[String: Any]] ?? []
            let children = fields["children"] as? [Any] ?? []
            let guardExpression = fields["guard"]
            let linkEnabled = nexaDevBoolProperty(guardExpression, store: store, locals: locals, scope: scope) ?? nexaDevEffectiveBoolDefault(tag, argument: "guard") ?? true
            let staticallyDisabled = (guardExpression as? [String: Any])?["Static"] as? Bool == false
            let arguments = fields["arguments"] as? [Any] ?? []
            let presentation = fields["presentation"] as? String ?? "Card"
            let transition = fields["transition"] as? String
            let isDisclosureLabel = children.count == 1
                && (children.first as? [String: Any])?[NexaDevNodeKind.text] != nil
            Group {
                if screens.indices.contains(screenIndex), screens[screenIndex]["name"] as? String != nil {
                    if staticallyDisabled {
                        NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
                    } else if presentation != "Card" {
                        let detents = (fields["detents"] as? [NSNumber] ?? []).map(\.doubleValue)
                        Button {
                            store.pushNavigation(
                                destination: screenIndex, expressions: arguments, locals: locals, scope: scope,
                                presentation: presentation, detents: detents,
                                transition: fields["transition"] as? String,
                                animation: fields["animation"]
                            )
                        } label: {
                            NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
                        }
                        .buttonStyle(.plain)
                        .disabled(!linkEnabled)
                    } else if #available(iOS 18.0, *), transition == nil || transition == "Zoom",
                       let key = nexaDevSharedZoomKey(children) {
                        NexaSharedZoomLink(key: key) { navigationLinkLabelView(source: $0, enabled: linkEnabled, isDisclosureLabel: isDisclosureLabel, screenIndex: screenIndex, arguments: arguments, children: children, transition: transition, animation: fields["animation"]) }
                    } else {
                        navigationLinkLabelView(source: nil, enabled: linkEnabled, isDisclosureLabel: isDisclosureLabel, screenIndex: screenIndex, arguments: arguments, children: children, transition: transition, animation: fields["animation"])
                    }
                } else {
                    EmptyView()
                }
            }
        // Layout aliases are identity kinds. Screen metadata is consumed by its owner.
        case .column, .row, .stack, .statusBar, .direction, .navigationTitle,
             .onAppear, .onDisappear, .onFocus, .onBlur, .onActive, .onInactive, .onBackground:
            EmptyView()
            default:
                EmptyView()
            }
        }

        @ViewBuilder
        private func shapeView<S: Shape>(_ shape: S, width: CGFloat, height: CGFloat, offsetX: CGFloat, offsetY: CGFloat, hasOffset: Bool, animation: Animation?, fill: Color) -> some View {
            let framed = shape.fill(fill).frame(width: width, height: height)
            Group {
                if hasOffset {
                    framed.offset(x: offsetX, y: offsetY)
                } else {
                    framed
                }
            }
            .modifier(NexaDevShapeAnimationStepModifier(animation: animation, value: CGSize(width: width, height: height)))
        }

        private func navigationLinkLabelView(source: NexaSharedZoomSource?, enabled: Bool, isDisclosureLabel: Bool, screenIndex: Int, arguments: [Any], children: [Any], transition: String?, animation: Any?) -> some View {
            NexaNavigationLinkPrimitive(
                enabled: enabled,
                isDisclosureLabel: isDisclosureLabel,
                onClick: {
                    store.pushNavigation(
                        destination: screenIndex,
                        expressions: arguments,
                        locals: locals,
                        scope: scope,
                        transition: transition,
                        sourceID: source,
                        animation: animation
                    )
                }
            ) {
                NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            }
        }

        @ViewBuilder
        private func imageSourceView(source: [String: Any], description: String, fit: NexaImageScale, placeholder: String?, showLoadingIndicator: Bool, autoReplay: Bool, fitHeight: CGFloat?) -> some View {
            if let asset = source["Asset"] as? String {
                NexaAssetImagePrimitive(
                    name: asset,
                    description: description,
                    scale: fit,
                    autoReplay: autoReplay,
                    fitHeight: fitHeight
                )
            } else if let expression = source["RemoteUrl"] ?? source["LocalFile"] {
                let allowsFile = source["LocalFile"] != nil
                let urlText = store.stringify(store.evaluate(expression, locals: locals, scope: scope))
                NexaRemoteImagePrimitive(
                    url: urlText,
                    scale: fit,
                    placeholder: allowsFile ? nil : placeholder,
                    showLoadingIndicator: showLoadingIndicator,
                    autoReplay: autoReplay,
                    allowsFile: allowsFile,
                    description: description,
                    fitHeight: fitHeight
                )
            } else {
                NexaImagePlaceholderPrimitive(
                    name: placeholder ?? "",
                    scale: fit,
                    autoReplay: autoReplay
                )
            }
        }

        private func canvasCase(fields: [String: Any]) -> some View {
        let style = fields["style"] as? [String: Any] ?? [:]
        let draws = fields["draws"] as? [[String: Any]] ?? []
        let coordinateWidth = nexaDevNumberExpression(fields["coordinate_width"], store: store, locals: locals, scope: scope)
        let coordinateHeight = nexaDevNumberExpression(fields["coordinate_height"], store: store, locals: locals, scope: scope)
        enum DevCanvasOp {
            case shape(path: Path, fill: Color?, stroke: Color?, strokeWidth: CGFloat)
            case image(cgImage: CGImage, rect: CGRect, opacity: Double)
            case text(text: String, point: CGPoint, color: Color, fontSize: CGFloat, bold: Bool, centered: Bool)
        }
        func resolveDraws(_ rawDraws: [[String: Any]], currentLocals: [String: Any], into ops: inout [DevCanvasOp]) {
            func number(_ values: [String: Any], _ name: String) -> CGFloat {
                CGFloat(nexaDevNumberExpression(values[name], store: store, locals: currentLocals, scope: scope) ?? 0)
            }
            func color(_ raw: Any?) -> Color {
                nexaDevColorExpression(raw, isDark: colorScheme == .dark, store: store, locals: currentLocals, scope: scope) ?? .clear
            }
            func optionalColor(_ raw: Any?) -> Color? {
                guard let raw, !(raw is NSNull) else { return nil }
                return nexaDevColorExpression(raw, isDark: colorScheme == .dark, store: store, locals: currentLocals, scope: scope)
            }
            func optionalNumber(_ values: [String: Any], _ name: String) -> CGFloat? {
                guard let raw = values[name], !(raw is NSNull),
                      let value = nexaDevNumberExpression(raw, store: store, locals: currentLocals, scope: scope)
                else { return nil }
                return CGFloat(value.isFinite ? max(0, value) : 0)
            }
            for draw in rawDraws {
                guard let (kind, rawFields) = draw.first,
                      let values = rawFields as? [String: Any]
                else { continue }
                switch kind {
                case "Circle":
                    let radius = max(0, number(values, "radius"))
                    let centerX = number(values, "center_x")
                    let centerY = number(values, "center_y")
                    let rect = CGRect(x: centerX - radius, y: centerY - radius, width: radius * 2, height: radius * 2)
                    ops.append(.shape(
                        path: Path(ellipseIn: rect),
                        fill: color(values["fill"]),
                        stroke: optionalColor(values["stroke"]),
                        strokeWidth: optionalNumber(values, "stroke_width") ?? 1
                    ))
                case "Rectangle":
                    let rect = CGRect(
                        x: number(values, "x"),
                        y: number(values, "y"),
                        width: max(0, number(values, "width")),
                        height: max(0, number(values, "height"))
                    )
                    let radius = max(0, number(values, "corner_radius"))
                    let path = radius > 0 ? Path(roundedRect: rect, cornerRadius: radius) : Path(rect)
                    ops.append(.shape(
                        path: path,
                        fill: color(values["fill"]),
                        stroke: optionalColor(values["stroke"]),
                        strokeWidth: optionalNumber(values, "stroke_width") ?? 1
                    ))
                case "Line":
                    var path = Path()
                    path.move(to: CGPoint(x: number(values, "start_x"), y: number(values, "start_y")))
                    path.addLine(to: CGPoint(x: number(values, "end_x"), y: number(values, "end_y")))
                    ops.append(.shape(
                        path: path,
                        fill: nil,
                        stroke: color(values["color"]),
                        strokeWidth: optionalNumber(values, "width") ?? 1
                    ))
                case "Path":
                    var path = Path()
                    let commands = values["commands"] as? [Any] ?? []
                    for rawCommand in commands {
                        if rawCommand as? String == "Close" {
                            path.closeSubpath()
                            continue
                        }
                        guard let command = rawCommand as? [String: Any],
                              let (commandName, rawCommandFields) = command.first,
                              let commandFields = rawCommandFields as? [String: Any]
                        else { continue }
                        switch commandName {
                        case "MoveTo":
                            path.move(to: CGPoint(x: number(commandFields, "x"), y: number(commandFields, "y")))
                        case "LineTo":
                            path.addLine(to: CGPoint(x: number(commandFields, "x"), y: number(commandFields, "y")))
                        case "QuadraticTo":
                            path.addQuadCurve(
                                to: CGPoint(x: number(commandFields, "x"), y: number(commandFields, "y")),
                                control: CGPoint(x: number(commandFields, "control_x"), y: number(commandFields, "control_y"))
                            )
                        case "CubicTo":
                            path.addCurve(
                                to: CGPoint(x: number(commandFields, "x"), y: number(commandFields, "y")),
                                control1: CGPoint(x: number(commandFields, "control1_x"), y: number(commandFields, "control1_y")),
                                control2: CGPoint(x: number(commandFields, "control2_x"), y: number(commandFields, "control2_y"))
                            )
                        default:
                            break
                        }
                    }
                    ops.append(.shape(
                        path: path,
                        fill: color(values["fill"]),
                        stroke: optionalColor(values["stroke"]),
                        strokeWidth: optionalNumber(values, "stroke_width") ?? 1
                    ))
                case "Conditional":
                    let cond = nexaDevBoolProperty(values["condition"], store: store, locals: currentLocals, scope: scope) ?? false
                    if cond {
                        resolveDraws(values["then_draws"] as? [[String: Any]] ?? [], currentLocals: currentLocals, into: &ops)
                    } else {
                        resolveDraws(values["else_draws"] as? [[String: Any]] ?? [], currentLocals: currentLocals, into: &ops)
                    }
                case "ForEach":
                    let items = store.evaluate(values["collection"], locals: currentLocals, scope: scope) as? [Any] ?? []
                    let itemName = values["item"] as? String ?? "item"
                    let indexName = values["index"] as? String ?? "index"
                    let body = values["draws"] as? [[String: Any]] ?? []
                    for (idx, element) in items.enumerated() {
                        var loopLocals = currentLocals
                        loopLocals[itemName] = element
                        loopLocals[indexName] = Int32(clamping: idx)
                        resolveDraws(body, currentLocals: loopLocals, into: &ops)
                    }
                default:
                    if kind == "Image" {
                        let asset = values["asset"] as? String ?? ""
                        guard let baseCg = NexaDevCanvasImageCache.cgImage(named: asset) else { continue }
                        let finalCg: CGImage?
                        if let sx = optionalNumber(values, "src_x"),
                           let sy = optionalNumber(values, "src_y"),
                           let sw = optionalNumber(values, "src_width"),
                           let sh = optionalNumber(values, "src_height") {
                            finalCg = baseCg.cropping(to: CGRect(x: sx, y: sy, width: sw, height: sh))
                        } else {
                            finalCg = baseCg
                        }
                        guard let finalCg else { continue }
                        let rect = CGRect(
                            x: number(values, "x"),
                            y: number(values, "y"),
                            width: max(0, number(values, "width")),
                            height: max(0, number(values, "height"))
                        )
                        let opacity = max(0.0, min(1.0, Double(optionalNumber(values, "opacity") ?? 1.0)))
                        ops.append(.image(cgImage: finalCg, rect: rect, opacity: opacity))
                    } else if kind == "Text" {
                        let textValue = store.stringify(store.evaluate(values["text"], locals: currentLocals, scope: scope))
                        let fontSize = max(1, optionalNumber(values, "font_size") ?? 12)
                        let bold = nexaDevBoolProperty(values["bold"], store: store, locals: currentLocals, scope: scope) ?? false
                        let centered = nexaDevBoolProperty(values["centered"], store: store, locals: currentLocals, scope: scope) ?? false
                        ops.append(.text(
                            text: textValue,
                            point: CGPoint(x: number(values, "x"), y: number(values, "y")),
                            color: color(values["color"]),
                            fontSize: fontSize,
                            bold: bold,
                            centered: centered
                        ))
                    }
                }
            }
        }
        var resolvedOps: [DevCanvasOp] = []
        resolveDraws(draws, currentLocals: locals, into: &resolvedOps)
        let preparedOps = resolvedOps
        let canvas = Canvas { context, size in
            if let coordinateWidth, let coordinateHeight {
                context.scaleBy(
                    x: size.width / max(coordinateWidth, 0.000001),
                    y: size.height / max(coordinateHeight, 0.000001)
                )
            }
            for op in preparedOps {
                switch op {
                case .shape(let path, let fill, let stroke, let strokeWidth):
                    if let fill {
                        context.fill(path, with: .color(fill))
                    }
                    if let stroke {
                        context.stroke(path, with: .color(stroke), lineWidth: strokeWidth)
                    }
                case .image(let cgImage, let rect, let opacity):
                    let prevOpacity = context.opacity
                    context.opacity = prevOpacity * opacity
                    context.draw(Image(decorative: cgImage, scale: 1.0), in: rect)
                    context.opacity = prevOpacity
                case .text(let textValue, let point, let textColor, let fontSize, let bold, let centered):
                    let resolved = context.resolve(
                        Text(textValue)
                            .font(.system(size: fontSize, weight: bold ? .bold : .regular))
                            .foregroundColor(textColor)
                    )
                    context.draw(resolved, at: point, anchor: centered ? .center : .topLeading)
                }
            }
        }
        return applyViewStyle(canvas, style: style, locals: locals, scope: scope)
        }

    }

@MainActor
private struct NexaDevNavigationBackSwipeModifier: ViewModifier {
    @Binding var path: [NexaDevRoute]

    func body(content: Content) -> some View {
        content.background(
            NexaDevNavigationBackGestureProbe(path: $path)
                .frame(width: 1, height: 1)
                .allowsHitTesting(false)
        )
    }
}

@MainActor
private struct NexaDevFastListTypedNodeList: View {
    let nodes: [Any]
    let module: [String: Any]
    let store: NexaDevStateStore
    let locals: [String: Any]
    let scope: String
    @Environment(\.nexaDevNodeIdentity) private var nodeIdentity

    @ViewBuilder
    var body: some View {
        if nodes.isEmpty {
            EmptyView()
        } else if nodes.count == 1 {
            node(nodes[0], identity: "\(nodeIdentity)/0")
        } else {
            NexaColumnPrimitive(alignment: .center, textAlignment: .center, spacing: 0) {
                ForEach(nodes.indices, id: \.self) { index in
                    node(nodes[index], identity: "\(nodeIdentity)/\(index)")
                }
            }
        }
    }

    private func node(_ rawNode: Any, identity: String) -> NexaDevFastListTypedNode {
        NexaDevFastListTypedNode(
            rawNode: rawNode,
            module: module,
            store: store,
            locals: locals,
            scope: scope,
            identity: identity
        )
    }
}

@MainActor
private struct NexaDevFastListTypedNode: View {
    let rawNode: Any
    let module: [String: Any]
    let store: NexaDevStateStore
    let locals: [String: Any]
    let scope: String
    let identity: String
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.nexaWindowMetrics) private var windowMetrics
    @Environment(\.nexaDevContentSlot) private var contentSlot

    var body: some View {
        let stableIdentity = store.stableNodeIdentity(for: rawNode, scope: scope, fallback: identity)
        NexaDevNodeRevisionView(revision: store.nodeRevisionObserver(for: stableIdentity)) {
            store.withNodeEvaluation(identity: stableIdentity, scope: scope) {
                renderedContent
                    .environment(\.nexaDevNodeIdentity, stableIdentity)
            }
        }
    }

    @ViewBuilder
    private var renderedContent: some View {
        if let tagged = rawNode as? [String: Any],
           tagged.count == 1,
           let (kind, rawFields) = tagged.first,
           let tag = store.nodeTag(for: rawNode, wireName: kind) {
            let fields = rawFields as? [String: Any] ?? [:]
            switch tag {
            case .text:
                renderText(fields)
            case .button:
                renderButton(fields)
            case .textInput:
                renderTextInput(fields)
            case .layout:
                renderLayout(fields)
            case .viewInsets:
                renderViewInsets(fields)
            case .safeAreaInset:
                renderSafeAreaInset(fields)
            case .scrollHeader:
                renderScrollHeader(fields)
            case .appearance:
                renderAppearance(fields)
            case .ifNode:
                renderConditional(fields)
            case .spacer:
                renderSpacer(fields)
            case .divider:
                renderDivider(fields)
            case .shape:
                renderShape(fields)
            case .progressBar:
                renderProgressBar(fields)
            case .progressRing:
                renderProgressRing(fields)
            case .icon:
                renderIcon(fields)
            case .systemIcon:
                renderSystemIcon(fields)
            case .fontIcon:
                renderFontIcon(fields)
            case .linearGradient:
                renderLinearGradient(fields)
            case .switchNode:
                renderSwitch(fields)
            case .slider:
                renderSlider(fields)
            case .segmentedControl:
                renderSegmentedControl(fields)
            case .picker:
                renderPicker(fields)
            case .pickerDate:
                renderDatePicker(fields)
            case .forEach:
                renderForEach(fields)
            case .selectionScope:
                renderSelectionScope(fields)
            case .nativeComponentCall:
                renderNativeComponent(fields)
            case .contentUnavailable:
                renderContentUnavailable(fields)
            case .link:
                renderLink(fields)
            case .accessibility:
                renderAccessibility(fields)
            case .sharedTransition:
                renderSharedTransition(fields)
            case .image:
                renderImage(fields)
            case .whenNode:
                renderWhen(fields)
            case .column, .row, .stack, .statusBar, .direction, .navigationTitle,
                 .onAppear, .onDisappear, .onFocus, .onBlur, .onActive, .onInactive, .onBackground:
                EmptyView()
            case .content:
                renderContentSlot(fields)
            case .dialog:
                renderDialog(fields)
            case .confirmationDialog:
                renderConfirmationDialog(fields)
            case .bottomSheet:
                renderBottomSheet(fields)
            case .refreshControl:
                renderRefreshControl(fields)
            case .keyboardAware:
                renderKeyboardAware(fields)
            case .toolbar:
                renderToolbar(fields)
            case .scrollView:
                renderScrollView(fields)
            case .form:
                renderForm(fields)
            case .formSection:
                renderFormSection(fields)
            case .pressable:
                renderPressable(fields)
            case .componentCall:
                renderComponentCall(fields)
            case .navigationLink:
                renderNavigationLink(fields)
            default:
                EmptyView()
            }
        } else {
            EmptyView()
        }
    }

    @ViewBuilder
    private func renderText(_ fields: [String: Any]) -> some View {
        let text = store.stringify(store.evaluate(fields[NexaDevTextProperty.value] ?? "", locals: locals, scope: scope))
        let style = fields[NexaDevTextProperty.style] as? [String: Any] ?? [:]
        let nativeStyle = NexaDevNodeList.nexaDevFastListTypedTextStyle(
            style,
            store: store,
            locals: locals,
            scope: scope,
            isDark: colorScheme == .dark
        )
        let opacity = nexaDevNumberExpression(style["opacity"], store: store, locals: locals, scope: scope) ?? 1
        if let padding = style["padding"] as? Double {
            NexaTextPrimitive(text: Text(text), style: nativeStyle).padding(padding).opacity(opacity)
        } else {
            NexaTextPrimitive(text: Text(text), style: nativeStyle).opacity(opacity)
        }
    }

    private func renderButton(_ fields: [String: Any]) -> some View {
        let label = store.stringify(store.evaluate(fields[NexaDevButtonProperty.label] ?? "", locals: locals, scope: scope))
        let actions = fields[NexaDevButtonProperty.actions] as? [Any] ?? []
        let disabled = nexaDevBoolProperty(fields[NexaDevButtonProperty.disabled], store: store, locals: locals, scope: scope) ?? nexaDevEffectiveBoolDefault(.button, argument: NexaDevButtonProperty.disabled) ?? false
        let loading = nexaDevBoolProperty(fields[NexaDevButtonProperty.loading], store: store, locals: locals, scope: scope) ?? nexaDevEffectiveBoolDefault(.button, argument: NexaDevButtonProperty.loading) ?? false
        let accessibilityLabel: String
        if let expression = fields[NexaDevButtonProperty.accessibilityLabel], !(expression is NSNull) {
            accessibilityLabel = store.stringify(store.evaluate(expression, locals: locals, scope: scope))
        } else {
            accessibilityLabel = label
        }
        let style: NexaSharedButtonStyleKind? = switch fields[NexaDevButtonProperty.style] as? String {
        case "Bordered": .bordered
        case "Borderless": .borderless
        case "Plain": .plain
        case "BorderedProminent": .borderedProminent
        default: nil
        }
        let size: NexaSharedButtonSizeKind? = switch fields[NexaDevButtonProperty.size] as? String {
        case "Small": .small
        case "Regular": .regular
        case "Large": .large
        default: nil
        }
        let shapeFields = fields[NexaDevButtonProperty.shape] as? [String: Any] ?? [:]
        let encodedShape = fields[NexaDevButtonProperty.shape] as? String
        let shape: NexaSharedButtonShapeKind
        if shapeFields["Circle"] != nil || encodedShape == "Circle" { shape = .circle }
        else if let radius = shapeFields["Rounded"] as? Double { shape = .rounded(CGFloat(radius)) }
        else if shapeFields["Capsule"] != nil || encodedShape == "Capsule" { shape = .capsule }
        else { shape = .capsule }
        let icon = nexaDevIconSpec(fields[NexaDevButtonProperty.icon], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
        let iconOnlyCircle: Bool
        if icon != nil, label.isEmpty, case .circle = shape { iconOnlyCircle = true }
        else { iconOnlyCircle = false }
        let tint: Color? = {
            guard let tintValue = fields[NexaDevButtonProperty.tint] as? [String: Any] else { return nil }
            if let dynamic = tintValue["Dynamic"] {
                return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
            }
            return devColor(tintValue, isDark: colorScheme == .dark)
        }()
        return NexaButtonPrimitive(
            style: style,
            size: size,
            shape: shape,
            tint: tint,
            loading: loading,
            disabled: disabled,
            accessibilityLabel: accessibilityLabel,
            glass: fields[NexaDevButtonProperty.glass] as? Bool == true,
            iconOnlyCircle: iconOnlyCircle,
            action: { store.perform(actions, scope: scope, locals: locals) },
            label: {
                if let icon {
                    if nexaDevUsesIconOnlyButtonLabel(fields[NexaDevButtonProperty.label], comment: fields["comment"]) {
                        NexaIconView(icon: icon, description: "", size: 17)
                    } else {
                        Label {
                            Text(label)
                        } icon: {
                            NexaIconView(icon: icon, description: "", size: 17)
                        }
                    }
                } else {
                    Text(label)
                }
            }
        )
    }

    private func renderTextInput(_ fields: [String: Any]) -> some View {
        let name = fields["state"] as? String ?? ""
        let sourcePlaceholder = fields["placeholder"] as? String ?? ""
        let placeholder = store.localizedText(key: sourcePlaceholder, fallback: sourcePlaceholder)
        let maxLength = nexaDevIntProperty(fields["max_length"], store: store, locals: locals, scope: scope)
        let onChange = fields["on_change"] as? [String: Any]
        let onFocus = fields["on_focus"] as? [Any]
        let initialFocus = store.evaluate(fields["focused"], locals: locals, scope: scope) as? Bool ?? nexaDevEffectiveBoolDefault(.textInput, argument: "focused") ?? false
        let componentRef = fields["component_ref"].flatMap { value -> NexaTextInputRef? in
            guard !(value is NSNull) else { return nil }
            return store.evaluate(value, locals: locals, scope: scope) as? NexaTextInputRef
        }
        let submitActions = fields["actions"] as? [Any] ?? []
        let keyboard: UIKeyboardType = switch fields["keyboard"] as? String {
        case "Number": .numberPad
        case "Email": .emailAddress
        case "Phone": .phonePad
        case "Url": .URL
        default: .default
        }
        let capitalization: UITextAutocapitalizationType = switch fields["capitalization"] as? String {
        case "None": .none
        case "Words": .words
        case "Characters": .allCharacters
        default: .sentences
        }
        let autofill: UITextContentType? = switch fields["autofill"] as? String {
        case "Username": .username
        case "Password": .password
        case "OneTimeCode": .oneTimeCode
        default: nil
        }
        let returnKey: UIReturnKeyType = switch fields["return_key"] as? String {
        case "Done": .done
        case "Search": .search
        case "Send": .send
        case "Next": .next
        default: .default
        }
        return NexaTextInputPrimitive(
            text: Binding(
                get: { store.stringify(store.value(name, scope: scope)) },
                set: { store.setValue(name, value: $0, scope: scope) }
            ),
            placeholder: placeholder,
            secure: fields["secure"] as? Bool == true,
            multiline: fields["multiline"] as? Bool == true,
            searchable: fields["searchable"] as? Bool == true,
            maxLength: maxLength,
            fontSize: nexaDevNumberExpression(fields["font_size"], store: store, locals: locals, scope: scope),
            fontFamily: fields["font_family"] as? String,
            fontRelativeTo: fields["font"] as? String == "Title3" ? .title3 : .body,
            fontDefaultSize: fields["font"] as? String == "Title3" ? 20 : 17,
            textColor: nexaDevColorExpression(fields["text_color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope),
            placeholderColor: nexaDevColorExpression(fields["placeholder_color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope),
            clearable: fields["clearable"] as? Bool == true,
            minLines: nexaDevWireInt(fields["min_lines"]),
            maxLines: nexaDevWireInt(fields["max_lines"]),
            keyboard: keyboard,
            returnKey: returnKey,
            autofill: autofill,
            autocorrect: fields["autocorrect"] as? Bool,
            capitalization: capitalization,
            initialFocus: initialFocus,
            componentRef: componentRef,
            onFocusAction: {
                if let onFocus { store.perform(onFocus, scope: scope, locals: locals) }
            },
            onSubmitAction: submitActions.isEmpty ? nil : { store.perform(submitActions, scope: scope, locals: locals) },
            onChange: { value in
                if let onChange, let parameter = onChange["parameter"] as? String {
                    var changeLocals = locals
                    changeLocals[parameter] = value
                    store.perform(onChange["actions"] as? [Any] ?? [], scope: scope, locals: changeLocals)
                }
            }
        )
    }

    @ViewBuilder
    private func renderLayout(_ fields: [String: Any]) -> some View {
        let children = fields[NexaDevLayoutProperty.children] as? [Any] ?? []
        let spacing = nexaDevNumberExpression(
            fields[NexaDevLayoutProperty.gap],
            store: store,
            locals: locals,
            scope: scope
        ) ?? 0
        let style = fields[NexaDevLayoutProperty.style] as? [String: Any] ?? [:]
        let rawAlignment = fields["alignment"]
        let alignment = rawAlignment as? String
            ?? (rawAlignment as? [String: Any])?.keys.first
            ?? style["alignment"] as? String
        let rowAlignment: VerticalAlignment = switch alignment {
        case "Start": .top
        case "End": .bottom
        default: .center
        }
        let stackAlignment: Alignment = switch alignment {
        case "Start": .topLeading
        case "End": .bottomTrailing
        default: .center
        }
        let columnAlignment: HorizontalAlignment = switch alignment {
        case "Start": .leading
        case "End": .trailing
        default: .center
        }
        let columnTextAlignment: TextAlignment = switch alignment {
        case "Start": .leading
        case "End": .trailing
        default: .center
        }
        let horizontalArrangement: NexaRowArrangement? = switch style["horizontal_arrangement"] as? String {
        case "Start": .start
        case "Center": .center
        case "End": .end
        default: nil
        }
        switch fields[NexaDevLayoutProperty.kind] as? String {
        case NexaDevLayoutKind.row:
            NexaRowPrimitive(
                alignment: rowAlignment,
                spacing: spacing,
                horizontalArrangement: horizontalArrangement
            ) {
                ForEach(children.indices, id: \.self) { index in
                    child(children[index], identity: "\(identity)/children/\(index)")
                }
            }
        case NexaDevLayoutKind.stack:
            NexaStackPrimitive(alignment: stackAlignment) {
                ForEach(children.indices, id: \.self) { index in
                    NexaStackLayer(order: index) {
                        child(children[index], identity: "\(identity)/children/\(index)")
                    }
                }
            }
        default:
            NexaColumnPrimitive(
                alignment: columnAlignment,
                textAlignment: columnTextAlignment,
                spacing: spacing
            ) {
                ForEach(children.indices, id: \.self) { index in
                    child(children[index], identity: "\(identity)/children/\(index)")
                }
            }
        }
    }

    private func renderViewInsets(_ fields: [String: Any]) -> some View {
        func resolvedInsets(_ raw: Any?) -> EdgeInsets {
            let values = raw as? [String: Any] ?? [:]
            func value(_ edge: String) -> CGFloat {
                max(0, nexaDevNumberExpression(values[edge], store: store, locals: locals, scope: scope) ?? 0)
            }
            return EdgeInsets(top: value("top"), leading: value("leading"), bottom: value("bottom"), trailing: value("trailing"))
        }
        let rawChild = fields["child"] ?? NSNull()
        let childNode = rawChild as? [String: Any] ?? [:]
        return NexaViewInsetsPrimitive(
            padding: resolvedInsets(fields["padding"]),
            margin: resolvedInsets(fields["margin"]),
            scrollContent: childNode[NexaDevNodeKind.scrollView] != nil
                || childNode[NexaDevNodeKind.fastList] != nil
                || childNode[NexaDevNodeKind.keyboardAware] != nil
                || childNode[NexaDevNodeKind.refreshControl] != nil,
            usesScrollMarginLayout: childNode[NexaDevNodeKind.scrollView] != nil
        ) {
            child(rawChild, identity: "\(identity)/insets")
        }
    }

    @ViewBuilder
    private func renderSafeAreaInset(_ fields: [String: Any]) -> some View {
        let plan = fields["plan"] as? [String: Any] ?? [:]
        let edge: Edge = switch plan["edge"] as? String {
        case "Top": .top
        case "Leading": .leading
        case "Trailing": .trailing
        default: .bottom
        }
        let scrollOwner = plan["scroll_owner"]
        let accommodatesEndpoint = (scrollOwner as? [String: Any])?["Unique"] != nil
            || (scrollOwner as? String) == "RouteHost"
        let children = fields["children"] as? [Any] ?? []
        let attached = fields["content"] as? [Any] ?? []
        NexaSafeAreaInsetPrimitive(edge: edge, accommodatesEndpoint: accommodatesEndpoint) {
            NexaDevFastListTypedNodeList(
                nodes: children,
                module: module,
                store: store,
                locals: locals,
                scope: scope
            )
        } attachedContent: {
            NexaDevFastListTypedNodeList(
                nodes: attached,
                module: module,
                store: store,
                locals: locals,
                scope: "\(scope)/safe-area-inset"
            )
        }
    }

    @ViewBuilder
    private func renderScrollHeader(_ fields: [String: Any]) -> some View {
        let plan = fields["plan"] as? [String: Any] ?? [:]
        let behavior: NexaAdaptiveHeaderBehavior = switch plan["behavior"] as? String {
        case "Collapse": .collapse
        case "HideOnScroll": .hideOnScroll
        default: .pinned
        }
        let collapsedHeight = nexaDevNumberExpression(plan["collapsed_height"], store: store, locals: locals, scope: scope) ?? 56
        let header = fields["header"] as? [Any] ?? []
        let children = fields["children"] as? [Any] ?? []
        NexaAdaptiveScrollHeaderPrimitive(
            behavior: behavior,
            collapsedHeight: collapsedHeight,
            header: {
                NexaDevFastListTypedNodeList(
                    nodes: header,
                    module: module,
                    store: store,
                    locals: locals,
                    scope: "\(scope)/scroll-header"
                )
            },
            content: {
                NexaDevFastListTypedNodeList(
                    nodes: children,
                    module: module,
                    store: store,
                    locals: locals,
                    scope: scope
                )
            }
        )
    }

    @ViewBuilder
    private func renderAppearance(_ fields: [String: Any]) -> some View {
        let mode = store.stringify(store.evaluate(fields["mode"] ?? "system", locals: locals, scope: scope))
        let children = fields["children"] as? [Any] ?? []
        NexaAppearancePrimitive(mode: mode) {
            NexaDevFastListTypedNodeList(
                nodes: children,
                module: module,
                store: store,
                locals: locals,
                scope: scope
            )
        }
    }

    @ViewBuilder
    private func renderConditional(_ fields: [String: Any]) -> some View {
        let condition = fields["condition"].map {
            store.truthy(store.evaluate($0, locals: locals, scope: scope))
        } ?? false
        let children = condition
            ? fields["then_body"] as? [Any] ?? []
            : fields["else_body"] as? [Any] ?? []
        if children.count == 1 {
            child(children[0], identity: "\(identity)/0")
                .transition(.identity)
        } else {
            NexaColumnPrimitive(alignment: .center, textAlignment: .center, spacing: 0) {
                ForEach(children.indices, id: \.self) { index in
                    child(children[index], identity: "\(identity)/\(index)")
                }
            }
            .transition(.identity)
        }
    }

    @ViewBuilder
    private func renderSpacer(_ fields: [String: Any]) -> some View {
        let widthDimension = nexaDevDimension(fields["width"], store: store, locals: locals, scope: scope)
        let heightDimension = nexaDevDimension(fields["height"], store: store, locals: locals, scope: scope)
        if widthDimension == nil && heightDimension == nil {
            Spacer(minLength: 0).layoutPriority(-1)
        } else {
            let width = fixedSize(widthDimension, widthAxis: true)
            let height = fixedSize(heightDimension, widthAxis: false)
            Color.clear
                .frame(maxWidth: widthDimension == .fill ? .infinity : nil,
                       maxHeight: heightDimension == .fill ? .infinity : nil)
                .frame(width: width, height: height)
                .modifier(NexaParentRelativeDimensionModifier(
                    width: parentFraction(widthDimension), height: parentFraction(heightDimension),
                    minWidth: nil, maxWidth: nil, minHeight: nil, maxHeight: nil
                ))
        }
    }

    private func fixedSize(_ dimension: NexaDevDimension?, widthAxis: Bool) -> CGFloat? {
        guard let dimension else { return nil }
        return switch dimension {
        case .fixed(let value): value
        case .screenWidthFraction(let fraction) where widthAxis: windowMetrics.viewportSize.width * fraction
        case .screenHeightFraction(let fraction) where !widthAxis: windowMetrics.viewportSize.height * fraction
        case .parentFraction, .fill, .screenWidthFraction, .screenHeightFraction: nil
        }
    }

    private func parentFraction(_ dimension: NexaDevDimension?) -> CGFloat? {
        guard let dimension, case .parentFraction(let fraction) = dimension else { return nil }
        return fraction
    }

    @ViewBuilder
    private func renderDivider(_ fields: [String: Any]) -> some View {
        let thickness = nexaDevNumberExpression(fields["thickness"], store: store, locals: locals, scope: scope) ?? 1
        if thickness > 0 {
            NexaDividerPrimitive(
                color: nexaDevColorExpression(fields["color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) ?? .gray,
                thickness: CGFloat(thickness)
            )
        } else {
            EmptyView()
        }
    }

    @ViewBuilder
    private func renderShape(_ fields: [String: Any]) -> some View {
        let shapeFields = fields[NexaDevShapeProperty.shape] as? [String: Any] ?? [:]
        let encodedShape = fields[NexaDevShapeProperty.shape] as? String
        let width = shapeDimension(fields[NexaDevShapeProperty.width], fallback: 0)
        let height = shapeDimension(fields[NexaDevShapeProperty.height], fallback: 0)
        let offsetXValue = nexaDevDoubleProperty(fields[NexaDevShapeProperty.offsetX], store: store, locals: locals, scope: scope)
        let offsetYValue = nexaDevDoubleProperty(fields[NexaDevShapeProperty.offsetY], store: store, locals: locals, scope: scope)
        let offsetX = CGFloat(offsetXValue?.isFinite == true ? offsetXValue! : 0)
        let offsetY = CGFloat(offsetYValue?.isFinite == true ? offsetYValue! : 0)
        let fill = nexaDevColorExpression(fields[NexaDevShapeProperty.fill], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) ?? .clear
        let animation = nexaDevAnimation(fields[NexaDevShapeProperty.animation])
        let size = CGSize(width: width, height: height)
        Group {
            if shapeFields["Circle"] != nil || encodedShape == "Circle" {
                shapeView(Circle(), fill: fill, size: size, offsetX: offsetX, offsetY: offsetY, animation: animation)
            } else if let radius = shapeFields["Rounded"] as? Double {
                shapeView(RoundedRectangle(cornerRadius: CGFloat(radius)), fill: fill, size: size, offsetX: offsetX, offsetY: offsetY, animation: animation)
            } else {
                shapeView(Capsule(), fill: fill, size: size, offsetX: offsetX, offsetY: offsetY, animation: animation)
            }
        }
    }

    private func shapeDimension(_ rawValue: Any?, fallback: Double) -> CGFloat {
        guard let number = nexaDevDoubleProperty(rawValue, store: store, locals: locals, scope: scope) else { return CGFloat(fallback) }
        return CGFloat(number.isFinite ? max(0, number) : max(0, fallback))
    }

    @ViewBuilder
    private func shapeView<S: Shape>(_ shape: S, fill: Color, size: CGSize, offsetX: CGFloat, offsetY: CGFloat, animation: Animation?) -> some View {
        let framed = shape.fill(fill).frame(width: size.width, height: size.height)
        if let animation {
            framed.offset(x: offsetX, y: offsetY).animation(animation, value: size)
        } else {
            framed.offset(x: offsetX, y: offsetY)
        }
    }

    private func progressColor(_ style: [String: Any], key: String) -> Color? {
        guard let value = style[key] as? [String: Any] else { return nil }
        if let dynamic = value["Dynamic"] {
            return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
        }
        return devColor(value, isDark: colorScheme == .dark)
    }

    private func renderProgressBar(_ fields: [String: Any]) -> some View {
        let style = fields[NexaDevKeys.style] as? [String: Any] ?? [:]
        return NexaProgressBarPrimitive(
            progress: nexaDevDoubleProperty(fields["progress"], store: store, locals: locals, scope: scope),
            tint: progressColor(style, key: "tint"), trackColor: progressColor(style, key: "track_color"),
            thickness: nexaDevNumberExpression(style["thickness"], store: store, locals: locals, scope: scope).map { max($0, 0) },
            cornerRadius: nexaDevNumberExpression(style["corner_radius"], store: store, locals: locals, scope: scope).map { max($0, 0) }
        )
    }

    private func renderProgressRing(_ fields: [String: Any]) -> some View {
        let style = fields[NexaDevKeys.style] as? [String: Any] ?? [:]
        return NexaProgressRingPrimitive(
            progress: nexaDevDoubleProperty(fields["progress"], store: store, locals: locals, scope: scope),
            tint: progressColor(style, key: "tint"), trackColor: progressColor(style, key: "track_color"),
            size: nexaDevNumberExpression(style["size"], store: store, locals: locals, scope: scope).map { max($0, 0) },
            thickness: nexaDevNumberExpression(style["thickness"], store: store, locals: locals, scope: scope).map { max($0, 0) }
        )
    }

    private func renderIcon(_ fields: [String: Any]) -> some View {
        let icon = nexaDevIconSpec(fields["icon"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
            ?? NexaIconSpec(symbol: "questionmark")
        return NexaIconView(icon: icon, description: nil, size: nil)
    }

    private func renderSystemIcon(_ fields: [String: Any]) -> some View {
        let icon = nexaDevIconSpec(fields["icon"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
            ?? NexaIconSpec(symbol: "questionmark")
        let tintValue = fields["tint"] as? [String: Any] ?? [:]
        let tint: Color? = if let dynamic = tintValue["Dynamic"] {
            devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
        } else {
            devColor(fields["tint"], isDark: colorScheme == .dark)
        }
        return NexaIconView(
            icon: icon,
            description: fields["description"] as? String,
            size: nexaDevNumberExpression(fields["size"], store: store, locals: locals, scope: scope),
            tint: tint
        )
    }

    private func renderFontIcon(_ fields: [String: Any]) -> some View {
        let glyphValue = store.evaluate(fields["glyph"] ?? 0, locals: locals, scope: scope)
        let glyph = (glyphValue as? NSNumber)?.int32Value ?? -1
        let tintValue = fields["tint"] as? [String: Any] ?? [:]
        let tint: Color? = if let dynamic = tintValue["Dynamic"] {
            devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
        } else {
            devColor(fields["tint"], isDark: colorScheme == .dark)
        }
        return NexaFontIconPrimitive(
            glyph: glyph,
            fontFamily: fields["font_family"] as? String ?? "",
            description: fields["description"] as? String,
            size: nexaDevDoubleProperty(fields["size"], store: store, locals: locals, scope: scope)
                .map { CGFloat(min(512.0, max(1.0, $0))) },
            tint: tint,
            layers: nexaDevIconLayers(fields["layers"]),
            layerColors: nexaDevIconLayerColors(fields["layer_colors"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
        )
    }

    private func renderLinearGradient(_ fields: [String: Any]) -> some View {
        let start = nexaDevColorExpression(fields["start_color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) ?? .clear
        let end = nexaDevColorExpression(fields["end_color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) ?? .clear
        let points: (UnitPoint, UnitPoint) = switch fields["direction"] as? String {
        case "bottom_to_top", "BottomToTop": (.bottom, .top)
        case "leading_to_trailing", "LeadingToTrailing": (.leading, .trailing)
        case "trailing_to_leading", "TrailingToLeading": (.trailing, .leading)
        case "top_to_bottom", "TopToBottom", nil: (.top, .bottom)
        default: (.top, .bottom)
        }
        let height = nexaDevDoubleProperty(fields["height"], store: store, locals: locals, scope: scope) ?? 180
        return NexaLinearGradientPrimitive(colors: [start, end], startPoint: points.0, endPoint: points.1, height: height)
    }

    private func renderSwitch(_ fields: [String: Any]) -> some View {
        let name = fields["state"] as? String ?? ""
        let label = store.stringify(store.evaluate(fields["label"] ?? "", locals: locals, scope: scope))
        let change = fields["on_change"] as? [String: Any]
        let onChange: ((Bool) -> Void)?
        if let parameter = change?["parameter"] as? String,
           let actions = change?["actions"] as? [Any], !actions.isEmpty {
            onChange = { nextValue in
                var changeLocals = locals
                changeLocals[parameter] = nextValue
                store.perform(actions, scope: scope, locals: changeLocals)
            }
        } else {
            onChange = nil
        }
        return NexaSwitchPrimitive(label: Text(label), isOn: Binding(
            get: { store.truthy(store.value(name, scope: scope)) },
            set: { store.setValue(name, value: $0, scope: scope) }
        ), onChange: onChange)
    }

    private func renderSlider(_ fields: [String: Any]) -> some View {
        let name = fields["state"] as? String ?? ""
        let min = nexaDevDoubleProperty(fields["min"], store: store, locals: locals, scope: scope) ?? 0
        let max = nexaDevDoubleProperty(fields["max"], store: store, locals: locals, scope: scope) ?? 1
        let step = nexaDevDoubleProperty(fields["step"], store: store, locals: locals, scope: scope) ?? 0
        let showStepIndicators = nexaDevBoolProperty(fields["show_step_indicators"], store: store, locals: locals, scope: scope) ?? true
        let onChange = fields["on_change"] as? [String: Any]
        let onEditingChanged = fields["on_editing_changed"] as? [String: Any]
        return NexaSliderPrimitive(value: Binding(
            get: { (store.value(name, scope: scope) as? NSNumber)?.doubleValue ?? min },
            set: { store.setValue(name, value: $0, scope: scope) }
        ), minValue: min, maxValue: max, step: step,
            showStepIndicators: showStepIndicators,
            tint: progressColor(fields, key: "tint"),
            trackColor: progressColor(fields, key: "track_color"),
            thumbColor: progressColor(fields, key: "thumb_color"),
            trackHeight: nexaDevNumberExpression(fields["track_height"], store: store, locals: locals, scope: scope),
            thumbSize: nexaDevNumberExpression(fields["thumb_size"], store: store, locals: locals, scope: scope),
            hitSlop: nexaDevNumberExpression(fields["hit_slop"], store: store, locals: locals, scope: scope),
            onChange: { value in
                if let onChange, let parameter = onChange["parameter"] as? String {
                    var changeLocals = locals
                    changeLocals[parameter] = value
                    store.perform(onChange["actions"] as? [Any] ?? [], scope: scope, locals: changeLocals)
                }
            },
            onEditingChanged: { editing in
                if let onEditingChanged, let parameter = onEditingChanged["parameter"] as? String {
                    var changeLocals = locals
                    changeLocals[parameter] = editing
                    store.perform(onEditingChanged["actions"] as? [Any] ?? [], scope: scope, locals: changeLocals)
                }
            })
    }

    private func renderSegmentedControl(_ fields: [String: Any]) -> some View {
        let name = fields["state"] as? String ?? ""
        let items = store.evaluate(fields["items"] ?? NSNull(), locals: locals, scope: scope) as? [String] ?? []
        let fontWeight: Font.Weight? = switch fields["font_weight"] as? String {
        case "Normal": .regular
        case "Medium": .medium
        case "Semibold": .semibold
        case "Bold": .bold
        default: nil
        }
        return NexaSegmentedControlPrimitive(
            items: items,
            selection: Binding(
                get: { store.value(name, scope: scope) as? String ?? "" },
                set: { store.setValue(name, value: $0, scope: scope) }
            ),
            animation: nexaDevAnimation(fields["animation"]),
            tint: progressColor(fields, key: "tint"),
            background: progressColor(fields, key: "background"),
            textColor: progressColor(fields, key: "text_color"),
            selectedTextColor: progressColor(fields, key: "selected_text_color"),
            fontSize: nexaDevNumberExpression(fields["font_size"], store: store, locals: locals, scope: scope),
            fontWeight: fontWeight,
            height: nexaDevNumberExpression(fields["height"], store: store, locals: locals, scope: scope),
            cornerRadius: nexaDevNumberExpression(fields["corner_radius"], store: store, locals: locals, scope: scope),
            borderColor: progressColor(fields, key: "border_color"),
            borderWidth: nexaDevNumberExpression(fields["border_width"], store: store, locals: locals, scope: scope)
        )
    }

    @ViewBuilder
    private func renderPicker(_ fields: [String: Any]) -> some View {
        let name = fields["state"] as? String ?? ""
        let items = store.evaluate(fields["items"] ?? NSNull(), locals: locals, scope: scope) as? [String] ?? []
        let itemIcons: [NexaIconSpec] = (fields["item_icons"].flatMap { value -> [Any]? in
            if value is NSNull { return nil }
            return store.evaluate(value, locals: locals, scope: scope) as? [Any]
        } ?? []).compactMap {
            nexaDevIconSpec($0, store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
        }
        let icon = nexaDevIconSpec(fields["icon"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
        let label = fields["label"].flatMap { value in
            value is NSNull ? nil : store.stringify(store.evaluate(value, locals: locals, scope: scope))
        }
        NexaPickerPrimitive(
            selection: Binding(
                get: { store.value(name, scope: scope) as? String ?? "" },
                set: { store.setValue(name, value: $0, scope: scope) }
            ), items: items, itemIcons: itemIcons, icon: icon,
            tint: progressColor(fields, key: "tint"), hasLabel: label != nil
        ) {
            if let label { Text(label) } else { EmptyView() }
        }
    }

    private func renderDatePicker(_ fields: [String: Any]) -> some View {
        let pickerFields = fields["props"] as? [String: Any] ?? fields
        func integer(_ key: String) -> Int64? {
            nexaDevInt64Property(pickerFields[key], store: store, locals: locals, scope: scope)
        }
        func string(_ key: String) -> String? {
            nexaDevStringProperty(pickerFields[key], store: store, locals: locals, scope: scope)
        }
        func boolean(_ key: String) -> Bool? {
            nexaDevBoolProperty(pickerFields[key], store: store, locals: locals, scope: scope)
        }
        func number(_ key: String) -> CGFloat? {
            nexaDevNumberExpression(pickerFields[key], store: store, locals: locals, scope: scope)
        }
        let color: (String) -> Color? = { key in
            nexaDevColorExpression(pickerFields[key], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope)
        }
        func binding(_ rawName: Any?) -> Binding<Int64>? {
            guard let name = rawName as? String else { return nil }
            return Binding(
                get: {
                    let value = store.value(name, scope: scope)
                    return (value as? NSNumber)?.int64Value ?? (value as? Int64) ?? 0
                },
                set: { store.setValue(name, value: $0, scope: scope) }
            )
        }
        return NexaDatePickerPrimitive(
            timestamp: binding(pickerFields["timestamp_state"]),
            startTimestamp: binding(pickerFields["start_timestamp_state"]),
            endTimestamp: binding(pickerFields["end_timestamp_state"]),
            pickerType: pickerFields["picker_type"] as? String ?? "Date",
            style: pickerFields["style"] as? String ?? "Automatic",
            selection: pickerFields["selection"] as? String ?? "Single",
            minimum: integer("minimum"), maximum: integer("maximum"),
            tint: color("tint"), textColor: color("text_color"),
            backgroundColor: color("background_color"),
            pickerBackgroundColor: color("picker_background_color"),
            borderColor: color("border_color"), borderWidth: number("border_width"),
            cornerRadius: number("corner_radius"), localeIdentifier: string("locale"),
            timeZoneIdentifier: string("time_zone"), is24Hour: boolean("is_24_hour"),
            enabled: boolean("enabled"), accessibilityLabel: string("accessibility_label")
        )
    }

    @ViewBuilder
    private func renderForEach(_ fields: [String: Any]) -> some View {
        let collection = fields[NexaDevForEachProperty.collection] ?? []
        let programKey = nexaDevProgramCacheKey(identity, "foreach.collection")
        let values = store.evaluate(collection, locals: locals, scope: scope, programKey: programKey) as? [Any] ?? []
        let itemName = fields[NexaDevForEachProperty.item] as? String ?? "item"
        let indexName = fields[NexaDevForEachProperty.index] as? String ?? "index"
        let children = fields[NexaDevForEachProperty.children] as? [Any] ?? []
        ForEach(values.indices, id: \.self) { position in
            let rowLocals = {
                var itemLocals = locals
                itemLocals[itemName] = values[position]
                itemLocals[indexName] = Int32(position)
                return itemLocals
            }()
            Group {
                ForEach(children.indices, id: \.self) { childIndex in
                    child(children[childIndex], identity: "\(identity)/items/\(position)/\(childIndex)", locals: rowLocals)
                }
            }
        }
    }

    @ViewBuilder
    private func renderSelectionScope(_ fields: [String: Any]) -> some View {
        let binding = fields[NexaDevKeys.selectionBinding] as? String ?? ""
        let selectorValue = store.evaluate(
            fields[NexaDevKeys.selectionSelector] ?? NSNull(),
            locals: locals,
            scope: scope,
            programKey: nexaDevProgramCacheKey(identity, "selection.selector")
        )
        let scopedLocals = {
            var result = locals
            if !binding.isEmpty { result[binding] = selectorValue }
            return result
        }()
        let children = fields[NexaDevKeys.children] as? [Any] ?? []
        if children.count == 1 {
            child(children[0], identity: "\(identity)/0", locals: scopedLocals).transition(.identity)
        } else {
            NexaColumnPrimitive(alignment: .center, textAlignment: .center, spacing: 0) {
                ForEach(children.indices, id: \.self) { index in
                    child(children[index], identity: "\(identity)/\(index)", locals: scopedLocals)
                }
            }.transition(.identity)
        }
    }

    private func renderNativeComponent(_ fields: [String: Any]) -> some View {
        let namespace = fields["namespace"] as? String ?? ""
        let name = fields["name"] as? String ?? ""
        var arguments: [String: Any] = [:]
        for argument in fields["arguments"] as? [[Any]] ?? [] where argument.count >= 2 {
            guard let argumentName = argument[0] as? String else { continue }
            arguments[argumentName] = store.evaluate(argument[1], locals: locals, scope: scope)
        }
        var events: [String: ([Any]) -> Void] = [:]
        for handler in fields["event_handlers"] as? [[String: Any]] ?? [] {
            guard let property = handler["property"] as? String else { continue }
            events[property] = store.devNativeEventHandler(
                handler["actions"] as? [Any] ?? [],
                parameters: handler["parameters"] as? [String] ?? [],
                scope: scope,
                locals: locals
            )
        }
        let children = fields["children"] as? [Any] ?? []
        let componentRef = fields[NexaDevKeys.componentRef].flatMap { value -> Any? in
            guard !(value is NSNull) else { return nil }
            return store.evaluate(value, locals: locals, scope: scope)
        }
        let content = NexaDevFastListTypedNodeList(nodes: children, module: module, store: store, locals: locals, scope: scope)
        let rendered = NexaDevPluginBridge.renderComponent(
            namespace: namespace,
            name: name,
            arguments: arguments,
            events: events,
            componentRef: componentRef,
            content: content
        )
        if case .unsupported = rendered {
            NSLog("NexaDevRuntime: native component is unsupported: %@.%@", namespace, name)
        }
        return rendered
    }

    private func renderContentUnavailable(_ fields: [String: Any]) -> some View {
        let title = store.stringify(store.evaluate(fields["title"] ?? "", locals: locals, scope: scope))
        let description: Text? = fields["description"].flatMap { rawDescription in
            rawDescription is NSNull ? nil : Text(store.stringify(store.evaluate(rawDescription, locals: locals, scope: scope)))
        }
        let icon = nexaDevIconSpec(fields["icon"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
            ?? NexaIconSpec(symbol: "questionmark")
        return NexaContentUnavailablePrimitive(
            title: Text(title), icon: icon, description: description,
            titleColor: nexaDevColorExpression(fields["title_color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope),
            descriptionColor: nexaDevColorExpression(fields["description_color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope),
            iconTint: nexaDevColorExpression(fields["icon_tint"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope),
            background: nexaDevColorExpression(fields["background"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope)
        )
    }

    @ViewBuilder
    private func renderLink(_ fields: [String: Any]) -> some View {
        let urlText = store.stringify(store.evaluate(fields["url"] ?? "", locals: locals, scope: scope))
        let children = fields["children"] as? [Any] ?? []
        NexaLinkPrimitive(destination: URL(string: urlText)) {
            NexaDevFastListTypedNodeList(nodes: children, module: module, store: store, locals: locals, scope: scope)
        }
    }

    @ViewBuilder
    private func renderAccessibility(_ fields: [String: Any]) -> some View {
        let label = store.stringify(store.evaluate(fields["label"] ?? "", locals: locals, scope: scope))
        let hint = fields["hint"].flatMap { $0 is NSNull ? nil : store.stringify(store.evaluate($0, locals: locals, scope: scope)) }
        let value = fields["value"].flatMap { $0 is NSNull ? nil : store.stringify(store.evaluate($0, locals: locals, scope: scope)) }
        let children = fields["children"] as? [Any] ?? []
        let omitLabel = children.count == 1
            && ((children.first as? [String: Any])?[NexaDevNodeKind.image] as? [String: Any])?["description"] as? String == label
        NexaAccessibilityPrimitive(
            label: Text(label), hint: hint.map { Text($0) }, value: value.map { Text($0) },
            role: fields["role"] as? String ?? "None", omitLabel: omitLabel
        ) {
            NexaDevFastListTypedNodeList(nodes: children, module: module, store: store, locals: locals, scope: scope)
        }
    }

    @ViewBuilder
    private func renderSharedTransition(_ fields: [String: Any]) -> some View {
        if let rawChild = fields["child"] {
            let rendered = child(rawChild, identity: identity)
            if fields["source"] as? Bool == true, let key = nexaDevSharedAnchorKey(fields) {
                rendered.nexaSharedZoomAnchor(key: key)
            } else {
                rendered
            }
        } else {
            EmptyView()
        }
    }

    @ViewBuilder
    private func renderImage(_ fields: [String: Any]) -> some View {
        let source = fields["source"] as? [String: Any] ?? [:]
        let description = fields["description"] as? String ?? ""
        let fit: NexaImageScale = (fields["fit"] as? String ?? fields["scale"] as? String) == "Fill" ? .fill : .fit
        let placeholder = fields["placeholder"] as? String
        let showLoadingIndicator = fields["show_loading_indicator"] as? Bool ?? false
        let autoReplay = fields["auto_replay"] as? Bool ?? true
        if let asset = source["Asset"] as? String {
            NexaAssetImagePrimitive(
                name: asset,
                description: description,
                scale: fit,
                autoReplay: autoReplay,
                fitHeight: nil
            )
        } else if let expression = source["RemoteUrl"] ?? source["LocalFile"] {
            let allowsFile = source["LocalFile"] != nil
            let urlText = store.stringify(store.evaluate(expression, locals: locals, scope: scope))
            NexaRemoteImagePrimitive(
                url: urlText,
                scale: fit,
                placeholder: allowsFile ? nil : placeholder,
                showLoadingIndicator: showLoadingIndicator,
                autoReplay: autoReplay,
                allowsFile: allowsFile,
                description: description,
                fitHeight: nil
            )
        } else {
            NexaImagePlaceholderPrimitive(
                name: placeholder ?? "",
                scale: fit,
                autoReplay: autoReplay
            )
        }
    }

    private func renderWhen(_ fields: [String: Any]) -> some View {
        let rawValue = store.evaluate(
            fields["value"] ?? NSNull(),
            locals: locals,
            scope: scope,
            programKey: nexaDevProgramCacheKey(identity, "when.value")
        )
        let value = store.stringify(rawValue)
        let cases = fields["cases"] as? [[String: Any]] ?? []
        let staticCaseBodies = store.cachedStaticWhenCaseBodies(
            cases,
            cacheKey: nexaDevProgramCacheKey(identity, "when.cases")
        )
        let selectedChildren: [Any] = {
            if let staticCaseBodies {
                return staticCaseBodies[value] ?? fields["else_body"] as? [Any] ?? []
            }
            let matchingCase = cases.first { item in
                store.stringify(store.evaluate(item["value"] ?? NSNull(), locals: locals, scope: scope)) == value
            }
            return matchingCase?["body"] as? [Any] ?? fields["else_body"] as? [Any] ?? []
        }()
        return NexaDevFastListTypedNodeList(
            nodes: selectedChildren,
            module: module,
            store: store,
            locals: locals,
            scope: scope
        )
        .transition(.identity)
    }

    private func typedChildren(_ nodes: [Any]) -> NexaDevFastListTypedNodeList {
        NexaDevFastListTypedNodeList(nodes: nodes, module: module, store: store, locals: locals, scope: scope)
    }

    @ViewBuilder
    private func renderContentSlot(_ fields: [String: Any]) -> some View {
        if let contentSlot {
            NexaDevFastListTypedNodeList(
                nodes: contentSlot.nodes,
                module: module,
                store: store,
                locals: contentSlot.parameters,
                scope: contentSlot.scope
            )
        } else {
            EmptyView()
        }
    }

    private func renderDialog(_ fields: [String: Any]) -> some View {
        let state = fields["state"] as? String ?? ""
        let title = store.stringify(store.evaluate(fields["title"] ?? NSNull(), locals: locals, scope: scope))
        let message = store.stringify(store.evaluate(fields["message"] ?? NSNull(), locals: locals, scope: scope))
        let children = fields["children"] as? [Any] ?? []
        return NexaAlertDialogPrimitive(isPresented: Binding(
            get: { store.truthy(store.value(state, scope: scope)) },
            set: { store.setValue(state, value: $0, scope: scope) }
        ), title: Text(title), message: message.isEmpty ? nil : Text(message)) {
            typedChildren(children)
        }
    }

    private func renderConfirmationDialog(_ fields: [String: Any]) -> some View {
        let state = fields["state"] as? String ?? ""
        let title = store.stringify(store.evaluate(fields["title"] ?? NSNull(), locals: locals, scope: scope))
        let children = fields["children"] as? [Any] ?? []
        return NexaConfirmationDialogPrimitive(isPresented: Binding(
            get: { store.truthy(store.value(state, scope: scope)) },
            set: { store.setValue(state, value: $0, scope: scope) }
        ), title: Text(title)) {
            typedChildren(children)
        }
    }

    private func renderBottomSheet(_ fields: [String: Any]) -> some View {
        let children = fields["children"] as? [Any] ?? []
        let componentRef = fields["component_ref"]
            .flatMap { value -> NexaBottomSheetRef? in
                guard !(value is NSNull) else { return nil }
                return store.evaluate(value, locals: locals, scope: scope) as? NexaBottomSheetRef
            } ?? NexaBottomSheetRef()
        let contentSized = fields["content_sized"] as? Bool ?? false
        let cornerRadius = nexaDevNumberExpression(fields["corner_radius"], store: store, locals: locals, scope: scope)
        let detentFractions = (fields["detents"] as? [NSNumber] ?? [0.5, 1.0])
            .map { CGFloat(truncating: $0) }
        let detents = Set(detentFractions.map { PresentationDetent.fraction($0) })
        let initialFraction = (fields["initial_detent"] as? NSNumber)
            .map { CGFloat(truncating: $0) } ?? detentFractions.first ?? 0.5
        let initialDetent = PresentationDetent.fraction(initialFraction)
        let showDragIndicator = nexaDevBoolProperty(fields["show_drag_indicator"], store: store, locals: locals, scope: scope) ?? true
        let contentPadding = nexaDevNumberExpression(fields["content_padding"], store: store, locals: locals, scope: scope) ?? 0
        let allowsDismissal = nexaDevBoolProperty(fields["allows_dismissal"], store: store, locals: locals, scope: scope) ?? true
        let onDismissActions = fields["on_dismiss"] as? [Any] ?? []
        let colorValue: (String) -> Color? = { key in
            guard let value = fields[key] as? [String: Any] else { return nil }
            if let dynamic = value["Dynamic"] {
                return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
            }
            return devColor(value, isDark: colorScheme == .dark)
        }
        let isPresentedState = fields["is_presented"] as? String
        let externalPresented: Binding<Bool>? = isPresentedState.flatMap { stateName in
            guard !stateName.isEmpty else { return nil }
            return Binding(
                get: { store.truthy(store.value(stateName, scope: scope)) },
                set: { store.setValue(stateName, value: $0, scope: scope) }
            )
        }
        return NexaBottomSheetPrimitive(
            componentRef: componentRef,
            externalPresented: externalPresented,
            contentSized: contentSized,
            contentPadding: contentPadding,
            cornerRadius: cornerRadius,
            detents: detents,
            initialDetent: initialDetent,
            showDragIndicator: showDragIndicator,
            allowsDismissal: allowsDismissal,
            allowsBackgroundInteraction: nexaDevBoolProperty(fields["allows_background_interaction"], store: store, locals: locals, scope: scope) ?? false,
            shouldDismissOnBackPress: nexaDevBoolProperty(fields["should_dismiss_on_back_press"], store: store, locals: locals, scope: scope) ?? true,
            backgroundColor: colorValue("background_color"),
            scrimColor: colorValue("scrim_color"),
            onDismiss: { store.perform(onDismissActions, scope: scope, locals: locals) }
        ) {
            typedChildren(children)
        }
    }

    @ViewBuilder
    private func renderRefreshControl(_ fields: [String: Any]) -> some View {
        let state = fields["state"] as? String ?? ""
        let enabled = nexaDevBoolProperty(fields["enabled"], store: store, locals: locals, scope: scope) ?? true
        let actions = fields["actions"] as? [Any] ?? []
        let children = fields["children"] as? [Any] ?? []
        let content = NexaRefreshPrimitive(hasNativeScrollOwner: nexaDevContainsNativeScrollOwner(children)) {
            typedChildren(children)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        if !enabled {
            content
        } else {
            content.refreshable {
                store.perform(actions, scope: scope, locals: locals)
                while store.truthy(store.value(state, scope: scope)) {
                    try? await Task.sleep(nanoseconds: 100_000_000)
                }
            }
        }
    }

    private func renderKeyboardAware(_ fields: [String: Any]) -> some View {
        let children = fields["children"] as? [Any] ?? []
        let toolbar = fields[NexaDevKeys.keyboardToolbar] as? [Any]
        let dismissMode = fields["dismiss"] as? String == "Interactive" ? ScrollDismissesKeyboardMode.interactively : .never
        let behavior = fields["behavior"] as? String == "Avoid" ? "avoid" : "stay"
        let hasNativeScrollOwner = nexaDevContainsNativeScrollOwner(children)
        let renderedChildren = typedChildren(children)
        let renderedToolbar = toolbar.map { typedChildren($0) }
        let eventHandler: (Any?) -> ((NexaKeyboardEvent) -> Void)? = { raw in
            guard let handler = raw as? [String: Any],
                  let parameter = handler["parameter"] as? String else { return nil }
            let actions = handler["actions"] as? [Any] ?? []
            return { event in
                var eventLocals = locals
                eventLocals[parameter] = [
                    "height": event.nexa_field_height,
                    "duration": event.nexa_field_duration,
                ]
                store.perform(actions, scope: scope, locals: eventLocals)
            }
        }
        return NexaKeyboardAwarePrimitive(
            behavior: behavior == "stay" ? .stay : .avoid,
            hasNativeScrollOwner: hasNativeScrollOwner,
            dismissMode: dismissMode,
            hideHorizontalScrollbar: fields[NexaDevKeys.hideHorizontalScrollbar] as? Bool ?? false,
            hideVerticalScrollbar: fields[NexaDevKeys.hideVerticalScrollbar] as? Bool ?? false,
            focusedInputOffset: nexaDevNumberExpression(fields[NexaDevKeys.focusedInputOffset], store: store, locals: locals, scope: scope) ?? 0,
            hasToolbar: toolbar != nil,
            onShow: eventHandler(fields[NexaDevKeys.keyboardOnShow]),
            onHide: eventHandler(fields[NexaDevKeys.keyboardOnHide])
        ) { renderedChildren } toolbar: {
            if let renderedToolbar { renderedToolbar }
        }
    }

    private func renderToolbar(_ fields: [String: Any]) -> some View {
        let children = fields["children"] as? [Any] ?? []
        let placement: ToolbarItemPlacement = fields["placement"] as? String == "Leading" ? .topBarLeading : .topBarTrailing
        return EmptyView().toolbar {
            ToolbarItemGroup(placement: placement) {
                ForEach(children.indices, id: \.self) { index in
                    child(children[index], identity: "\(identity)/children/\(index)")
                        .environment(\.nexaInToolbar, true)
                }
            }
        }
    }

    private func renderScrollView(_ fields: [String: Any]) -> some View {
        let axis: Axis.Set = fields[NexaDevKeys.axis] as? String == "Horizontal" ? .horizontal : .vertical
        let children = fields["children"] as? [Any] ?? []
        let componentRef = fields["component_ref"].flatMap { value -> NexaScrollViewRef? in
            guard !(value is NSNull) else { return nil }
            return store.evaluate(value, locals: locals, scope: scope) as? NexaScrollViewRef
        }
        let style = fields[NexaDevKeys.style] as? [String: Any] ?? [:]
        return NexaScrollViewPrimitive(
            axis: axis,
            hideHorizontalScrollbar: fields[NexaDevKeys.hideHorizontalScrollbar] as? Bool ?? true,
            hideVerticalScrollbar: fields[NexaDevKeys.hideVerticalScrollbar] as? Bool ?? true,
            componentRef: componentRef
        ) {
            NexaScrollContent {
                if axis == .horizontal {
                    NexaRowPrimitive(alignment: .center, spacing: 0) {
                        ForEach(children.indices, id: \.self) { index in
                            child(children[index], identity: "\(identity)/children/\(index)")
                        }
                    }
                } else {
                    NexaColumnPrimitive(alignment: .leading, textAlignment: .leading, spacing: 0) {
                        ForEach(children.indices, id: \.self) { index in
                            child(children[index], identity: "\(identity)/children/\(index)")
                        }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .modifier(NexaDevSizeModifier(style: style, store: store, locals: locals, scope: scope, frameAlignment: .topLeading))
        .modifier(NexaDevSurfaceModifier(style: style, store: store, locals: locals, scope: scope))
    }

    private func renderForm(_ fields: [String: Any]) -> some View {
        let children = fields["children"] as? [Any] ?? []
        let firstChildIsSection = (children.first as? [String: Any])?[NexaDevNodeKind.formSection] != nil
        let background = nexaDevColorExpression(fields["background"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope)
        return NexaFormPrimitive(
            background: background,
            hideHorizontalScrollbar: fields[NexaDevKeys.hideHorizontalScrollbar] as? Bool ?? false,
            hideVerticalScrollbar: fields[NexaDevKeys.hideVerticalScrollbar] as? Bool ?? false,
            contentPadding: .init(),
            margin: .init(),
            firstChildIsSection: firstChildIsSection
        ) {
            typedChildren(children)
        }
    }

    private func renderFormSection(_ fields: [String: Any]) -> some View {
        let children = fields["children"] as? [Any] ?? []
        let background = nexaDevColorExpression(fields["background"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope)
        return NexaFormSectionPrimitive(
            background: background,
            isFirstSection: false,
            content: {
                typedChildren(children)
            }, header: {
                if let rawTitle = fields["title"], !(rawTitle is NSNull) {
                    Text(store.stringify(store.evaluate(rawTitle, locals: locals, scope: scope)))
                } else {
                    EmptyView()
                }
            }, footer: {
                if let rawFooter = fields["footer"], !(rawFooter is NSNull) {
                    Text(store.stringify(store.evaluate(rawFooter, locals: locals, scope: scope)))
                } else {
                    EmptyView()
                }
            })
    }

    private func renderPressable(_ fields: [String: Any]) -> some View {
        let children = fields["children"] as? [Any] ?? []
        let actions = fields["actions"] as? [Any] ?? []
        let disabled = nexaDevBoolProperty(fields["disabled"], store: store, locals: locals, scope: scope) ?? false
        let fillMaxSize = fields["fill_max_size"] as? Bool == true
        let haptic = fields["haptic"] as? String
        let performTap: () -> Void = {
            guard !disabled else { return }
            playNexaHaptic(haptic)
            store.perform(actions, scope: scope, locals: locals)
        }
        return typedChildren(children)
            .modifier(NexaPressableFrameModifier(fillMaxSize: fillMaxSize))
            .overlay {
                GeometryReader { geometry in
                    Color.clear
                        .contentShape(.interaction, Rectangle())
                        .gesture(SpatialTapGesture(coordinateSpace: .local).onEnded { value in
                            guard CGRect(origin: .zero, size: geometry.size).contains(value.location) else { return }
                            performTap()
                        })
                }
            }
            .accessibilityAction(.default) { performTap() }
            .accessibilityAddTraits(.isButton)
            .disabled(disabled)
            .opacity(disabled ? 0.5 : 1.0)
            .contentShape(.interaction, Rectangle())
    }

    private func renderComponentCall(_ fields: [String: Any]) -> some View {
        let name = fields["name"] as? String ?? ""
        let component = store.componentDeclaration(named: name) ?? [:]
        let componentParameters: [String: Any] = {
            var parameters: [String: Any] = [:]
            if let navId = locals["__nexa_navigation_stack_identity"] {
                parameters["__nexa_navigation_stack_identity"] = navId
            }
            if let entryId = locals["__nexa_navigation_entry_id"] {
                parameters["__nexa_navigation_entry_id"] = entryId
            }
            for argument in fields["arguments"] as? [[Any]] ?? [] where argument.count >= 2 {
                guard let parameter = argument[0] as? String else { continue }
                parameters[parameter] = store.evaluate(argument[1], locals: locals, scope: scope)
            }
            return parameters
        }()
        let slot = NexaDevContentSlot(
            nodes: fields["children"] as? [Any] ?? [],
            scope: scope,
            parameters: locals
        )
        let componentRef = fields[NexaDevKeys.componentRef].map {
            store.evaluate($0, locals: locals, scope: scope)
        } as? NexaDevComponentRef
        let componentIdentity = componentRef.map { "ref/\($0.identity)" } ?? identity
        let componentScope = "component/\(name)/\(componentIdentity)"
        _ = componentRef?.attach(scope: componentScope, parameters: componentParameters)
        let componentLocals = store.bindings(
            component["states"] as? [[String: Any]] ?? [],
            parameters: componentParameters,
            scope: componentScope
        )
        let content = NexaDevFastListTypedNodeList(
            nodes: component["body"] as? [Any] ?? [],
            module: module,
            store: store,
            locals: componentLocals,
            scope: componentScope
        ).environment(\.nexaDevContentSlot, slot)
        let onAppearActions = component["on_appear"] as? [Any] ?? []
        let relaunchesTasksOnModuleUpdate = nexaDevContainsTaskLaunch(onAppearActions)
        let onAppearIsAsync = component["on_appear_async"] as? Bool == true
        let onAppearLifecycleRevision = onAppearIsAsync || relaunchesTasksOnModuleUpdate
            ? store.moduleGeneration
            : 0
        return content.onAppear {
            let bindings = store.bindings(component["states"] as? [[String: Any]] ?? [], parameters: componentParameters, scope: componentScope)
            if !onAppearIsAsync {
                store.perform(onAppearActions, scope: componentScope, locals: bindings)
            }
        }.task(id: onAppearLifecycleRevision) {
            if onAppearIsAsync {
                let bindings = store.bindings(component["states"] as? [[String: Any]] ?? [], parameters: componentParameters, scope: componentScope)
                do { _ = try await store.performAsync(onAppearActions, scope: componentScope, locals: bindings) }
                catch is CancellationError { return }
                catch { store.reportRuntimeFailure(error) }
            }
        }.onChange(of: store.moduleGeneration) { _ in
            guard !onAppearIsAsync, relaunchesTasksOnModuleUpdate else { return }
            let bindings = store.bindings(component["states"] as? [[String: Any]] ?? [], parameters: componentParameters, scope: componentScope)
            store.perform(onAppearActions, scope: componentScope, locals: bindings)
        }.onDisappear {
            store.perform(component["on_disappear"] as? [Any] ?? [], scope: componentScope, locals: componentParameters)
            store.clearNativeEventSubscriptions(scope: componentScope)
            store.clearNativeTasks(scope: componentScope)
            componentRef?.detach()
        }
    }

    @ViewBuilder
    private func renderNavigationLink(_ fields: [String: Any]) -> some View {
        let screenIndex = (fields["destination"] as? NSNumber)?.intValue
            ?? (fields["destination"] as? Int) ?? -1
        let children = fields["children"] as? [Any] ?? []
        let guardExpression = fields["guard"]
        let enabled = nexaDevBoolProperty(guardExpression, store: store, locals: locals, scope: scope) ?? nexaDevEffectiveBoolDefault(.navigationLink, argument: "guard") ?? true
        let staticallyDisabled = (guardExpression as? [String: Any])?["Static"] as? Bool == false
        if staticallyDisabled {
            typedChildren(children)
        } else {
            let arguments = fields["arguments"] as? [Any] ?? []
            let isDisclosureLabel = children.count == 1
                && (children.first as? [String: Any])?[NexaDevNodeKind.text] != nil
            NexaNavigationLinkPrimitive(
                enabled: enabled,
                isDisclosureLabel: isDisclosureLabel,
                onClick: {
                    store.pushNavigation(
                        destination: screenIndex,
                        expressions: arguments,
                        locals: locals,
                        scope: scope,
                        transition: fields["transition"] as? String,
                        sourceID: nil,
                        animation: fields["animation"]
                    )
                }
            ) {
                typedChildren(children)
            }
        }
    }

    private func child(
        _ rawNode: Any,
        identity: String,
        locals childLocals: [String: Any]? = nil
    ) -> NexaDevFastListTypedNode {
        NexaDevFastListTypedNode(
            rawNode: rawNode,
            module: module,
            store: store,
            locals: childLocals ?? locals,
            scope: scope,
            identity: identity
        )
    }
}

@MainActor
private static func nexaDevFastListTypedTextStyle(
    _ style: [String: Any],
    store: NexaDevStateStore,
    locals: [String: Any],
    scope: String,
    isDark: Bool
) -> NexaTextStyle {
    let alignment: TextAlignment? = switch style["alignment"] as? String {
    case "Leading": .leading
    case "Center": .center
    case "Trailing": .trailing
    default: nil
    }
    let textStyle: Font.TextStyle? = switch style["font_style"] as? String {
    case "LargeTitle": .largeTitle
    case "Title": .title
    case "Title2": .title2
    case "Title3": .title3
    case "Headline": .headline
    case "Subheadline": .subheadline
    case "Body": .body
    case "Callout": .callout
    case "Footnote": .footnote
    case "Caption": .caption
    case "Caption2": .caption2
    default: nil
    }
    let fontDesign: Font.Design? = switch style["font_design"] as? String {
    case "Default": .default
    case "Serif": .serif
    case "Rounded": .rounded
    case "Monospaced": .monospaced
    default: nil
    }
    let explicitFontSize = nexaDevNumberExpression(style["font_size"], store: store, locals: locals, scope: scope)
    let lineHeightFontSize = explicitFontSize ?? nexaDevTextBaseFontSize(style, store: store, locals: locals, scope: scope)
    let weight: Font.Weight? = switch style["font_weight"] as? String {
    case "Normal": .regular
    case "Medium": .medium
    case "Semibold": .semibold
    case "Bold": .bold
    default: nil
    }
    let semanticWeight: Font.Weight? = if style["font_size"] != nil,
                                           style["font_style"] as? String == "Headline" {
        .semibold
    } else {
        nil
    }
    let resolvedFont: Font?
    if let fontFamily = style["font_family"] as? String {
        let faceWeight: String = switch style["font_weight"] as? String {
        case "Normal": "Normal"
        case "Medium": "Medium"
        case "Semibold": "Semibold"
        case "Bold": "Bold"
        default: style["font_style"] as? String == "Headline" ? "Semibold" : "Normal"
        }
        resolvedFont = Font.custom(
            nexaDevFontFaceName(fontFamily, weight: faceWeight),
            size: lineHeightFontSize,
            relativeTo: textStyle ?? .body
        )
    } else if let fontSize = explicitFontSize {
        resolvedFont = Font.system(size: fontSize, design: fontDesign)
    } else if let textStyle {
        resolvedFont = Font.system(textStyle, design: fontDesign)
    } else if let fontDesign {
        resolvedFont = Font.system(.body, design: fontDesign)
    } else {
        resolvedFont = nil
    }
    var nativeStyle = NexaTextStyle()
    if let alignment { nativeStyle = nativeStyle.withAlignment(alignment) }
    if let color = nexaDevColorExpression(style["color"], isDark: isDark, store: store, locals: locals, scope: scope) {
        nativeStyle = nativeStyle.withColor(color)
    }
    if let resolvedFont { nativeStyle = nativeStyle.withFont(resolvedFont) }
    if !(style["font_family"] is String), let weight = weight ?? semanticWeight {
        nativeStyle = nativeStyle.withWeight(weight)
    }
    if let lineLimit = nexaDevIntProperty(style["line_limit"], store: store, locals: locals, scope: scope) {
        nativeStyle = nativeStyle.withLineLimit(lineLimit)
    }
    if let lineHeight = nexaDevNumberExpression(style["line_height"], store: store, locals: locals, scope: scope) {
        nativeStyle = nativeStyle.withLineHeight(factor: lineHeight / lineHeightFontSize, fontSize: lineHeightFontSize)
    }
    if let tracking = nexaDevNumberExpression(style["letter_spacing"], store: store, locals: locals, scope: scope), tracking != 0 {
        nativeStyle = nativeStyle.withTracking(tracking)
    }
    if let active = nexaDevBoolProperty(style["strikethrough"], store: store, locals: locals, scope: scope) {
        nativeStyle = nativeStyle.withStrikethrough(active)
    }
    if let active = nexaDevBoolProperty(style["italic"], store: store, locals: locals, scope: scope) {
        nativeStyle = nativeStyle.withItalic(active)
    }
    if let active = nexaDevBoolProperty(style["underline"], store: store, locals: locals, scope: scope) {
        nativeStyle = nativeStyle.withUnderline(active)
    }
    if style["selectable"] as? Bool == true { nativeStyle = nativeStyle.withSelectable() }
    return nativeStyle
}

/// Concrete FastList row boundary. Keeping row identity, locals, and environment
/// setup here lets the list renderer migrate recursively without changing the
/// legacy renderer used by other DevRuntime content.
@MainActor
private struct NexaDevFastListRowContent: View {
    let nodes: [Any]
    let module: [String: Any]
    let store: NexaDevStateStore
    let parameters: [String: Any]
    let stateScope: String
    let identity: String

    @ViewBuilder
    var body: some View {
        if nexaDevFastListTypedSubsetSupports(nodes, store: store) {
            NexaDevFastListTypedNodeList(
                nodes: nodes,
                module: module,
                store: store,
                locals: parameters,
                scope: stateScope
            )
            .environment(\.nexaDevNodeIdentity, identity)
        } else {
            NexaDevFastListRowDiagnostic(nodes: nodes, identity: identity)
        }
    }
}

@MainActor
private struct NexaDevFastListRowDiagnostic: View {
    let nodes: [Any]
    let identity: String

    private var kinds: String {
        nodes.compactMap { node in
            guard let tagged = node as? [String: Any], let (kind, _) = tagged.first else { return nil }
            return kind
        }
        .joined(separator: ", ")
    }

    var body: some View {
        Text(kinds.isEmpty ? "Unsupported FastList row" : "Unsupported FastList row: \(kinds)")
            .font(.caption)
            .foregroundStyle(.secondary)
            .accessibilityLabel("FastList row could not be rendered")
            .accessibilityIdentifier("nexa.dev.fast-list.unsupported-row.\(identity)")
    }
}

@MainActor
private struct NexaDevNavigationBackGestureProbe: UIViewRepresentable {
    @Binding var path: [NexaDevRoute]

    func makeCoordinator() -> Coordinator {
        Coordinator(path: $path)
    }

    func makeUIView(context: Context) -> ProbeView {
        let view = ProbeView()
        view.coordinator = context.coordinator
        return view
    }

    func updateUIView(_ view: ProbeView, context: Context) {
        context.coordinator.path = $path
        view.coordinator = context.coordinator
        view.installGesture()
    }

    @MainActor
    final class Coordinator: NSObject, UIGestureRecognizerDelegate {
        var path: Binding<[NexaDevRoute]>

        init(path: Binding<[NexaDevRoute]>) {
            self.path = path
        }

        func install(from view: UIView) {
            var responder: UIResponder? = view
            while let current = responder {
                let nav = (current as? UINavigationController) ?? (current as? UIViewController)?.navigationController
                if let navigationController = nav,
                   let popGesture = navigationController.interactivePopGestureRecognizer {
                    popGesture.delegate = self
                    popGesture.isEnabled = true
                    return
                }
                responder = current.next
            }
            if let root = view.window?.rootViewController {
                if let nav = findNavController(in: root) {
                    nav.interactivePopGestureRecognizer?.delegate = self
                    nav.interactivePopGestureRecognizer?.isEnabled = true
                }
            }
        }

        private func findNavController(in root: UIViewController) -> UINavigationController? {
            if let nav = root as? UINavigationController {
                return nav
            }
            for child in root.children {
                if let found = findNavController(in: child) {
                    return found
                }
            }
            return nil
        }

        func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
            guard !path.wrappedValue.isEmpty else { return false }
            guard let pan = gestureRecognizer as? UIPanGestureRecognizer,
                  let view = gestureRecognizer.view else { return true }
            let velocity = pan.velocity(in: view)
            let isLeadingEdgeSwipe = view.effectiveUserInterfaceLayoutDirection == .rightToLeft
                ? velocity.x < 0
                : velocity.x > 0
            return isLeadingEdgeSwipe && abs(velocity.x) > abs(velocity.y)
        }
    }

    @MainActor
    final class ProbeView: UIView {
        weak var coordinator: Coordinator?

        override func didMoveToWindow() {
            super.didMoveToWindow()
            DispatchQueue.main.async { [weak self] in
                self?.installGesture()
            }
        }

        func installGesture() {
            coordinator?.install(from: self)
        }
    }
}

private struct NexaDevTabBarMinimizeModifier: ViewModifier {
    let minimizeOnScroll: Bool

    @ViewBuilder
    func body(content: Content) -> some View {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *), !minimizeOnScroll {
            // The automatic iOS 26 behavior collapses the tab bar on
            // scroll-down and leaves it collapsed when a pushed Form is
            // restored at a scrolled offset after pop, so tab buttons are
            // undiscoverable until the content scrolls back up. Only
            // minimize when the app opted in via minimizeOnScroll (handled
            // by NexaAppBottomBarPrimitive).
            content.tabBarMinimizeBehavior(.never)
        } else {
            content
        }
        #else
        content
        #endif
    }
}

private struct NexaHideTabBarModifier: ViewModifier {
    @Environment(\.nexaDevHideTabBarWhenPushed) private var hideTabBarWhenPushed

    @ViewBuilder
    func body(content: Content) -> some View {
        if hideTabBarWhenPushed {
            if #available(iOS 18.0, *) {
                content.toolbarVisibility(.hidden, for: .tabBar)
            } else {
                content.toolbar(.hidden, for: .tabBar)
            }
        } else {
            content
        }
    }
}

@MainActor
private enum NexaDevCanvasImageCache {
    private static var cache: [String: CGImage] = [:]

    static func cgImage(named name: String) -> CGImage? {
        let stem = (name as NSString).deletingPathExtension
        if let cached = cache[stem] {
            return cached
        }
        guard let image = UIImage(named: stem)?.cgImage else {
            return nil
        }
        cache[stem] = image
        return image
    }
}

@MainActor
private struct NexaDevPointerGestureView<Content: View>: View {
    let enabled: Bool
    let onPointer: (String, Double, Double, Double, Double) -> Void
    let content: Content
    @State private var active = false
    @State private var startPoint: CGPoint = .zero
    @State private var lastPoint: CGPoint = .zero
    @GestureState private var pressing = false

    var body: some View {
        content
            .highPriorityGesture(
                DragGesture(minimumDistance: 0, coordinateSpace: .local)
                    .updating($pressing) { _, state, _ in state = true }
                    .onChanged { value in
                        guard enabled else { return }
                        if !active {
                            active = true
                            startPoint = value.startLocation
                            lastPoint = value.startLocation
                            onPointer(
                                "down",
                                Double(value.startLocation.x),
                                Double(value.startLocation.y),
                                Double(value.startLocation.x),
                                Double(value.startLocation.y)
                            )
                        }
                        lastPoint = value.location
                        if value.location != value.startLocation {
                            onPointer(
                                "move",
                                Double(value.location.x),
                                Double(value.location.y),
                                Double(startPoint.x),
                                Double(startPoint.y)
                            )
                        }
                    }
                    .onEnded { value in
                        guard active else { return }
                        active = false
                        lastPoint = value.location
                        onPointer(
                            "up",
                            Double(value.location.x),
                            Double(value.location.y),
                            Double(startPoint.x),
                            Double(startPoint.y)
                        )
                    }
            )
            .onChange(of: pressing) { isPressing in
                if !isPressing && active {
                    DispatchQueue.main.async {
                        if !pressing && active {
                            active = false
                            onPointer(
                                "cancel",
                                Double(lastPoint.x),
                                Double(lastPoint.y),
                                Double(startPoint.x),
                                Double(startPoint.y)
                            )
                        }
                    }
                }
            }
    }
}

@MainActor
private final class NexaDevNavigationActivity: ObservableObject {
    @Published private(set) var activeRouteEntryId: String?

    func setActiveRouteEntryId(_ entryId: String?) {
        guard activeRouteEntryId != entryId else { return }
        activeRouteEntryId = entryId
    }
}

@MainActor
private struct NexaDevScreenFocusModifier: ViewModifier {
    @EnvironmentObject private var navigationActivity: NexaDevNavigationActivity
    @State private var isFocused = false
    let entryId: String
    let onFocus: () -> Void
    let onBlur: () -> Void

    func body(content: Content) -> some View {
        content
            .onAppear { updateFocus() }
            .onChange(of: navigationActivity.activeRouteEntryId) { _ in updateFocus() }
            .onDisappear {
                guard isFocused else { return }
                isFocused = false
                onBlur()
            }
    }

    private func updateFocus() {
        let shouldFocus = navigationActivity.activeRouteEntryId == entryId
        guard shouldFocus != isFocused else { return }
        isFocused = shouldFocus
        if shouldFocus {
            onFocus()
        } else {
            onBlur()
        }
    }
}

    @MainActor
    private struct NexaDevHideTabBarStepModifier: ViewModifier {
        let hide: Bool

        func body(content: Content) -> some View {
            if hide {
                if #available(iOS 18.0, *) {
                    content.toolbarVisibility(.hidden, for: .tabBar)
                } else {
                    content.toolbar(.hidden, for: .tabBar)
                }
            } else {
                content
            }
        }
    }

    @MainActor
    private struct NexaDevDestinationChromeStepModifier: ViewModifier {
        let showTitleChrome: Bool

        func body(content: Content) -> some View {
            if showTitleChrome {
                content
            } else {
                content
                    .toolbar(.hidden, for: .navigationBar)
                    .ignoresSafeArea(.container, edges: .all)
            }
        }
    }

    @MainActor
    private struct NexaDevNavigationStackHostView<RootContent: View, ScreenContent: View>: View {
        let store: NexaDevStateStore
        @ObservedObject private var stackRevision: NexaDevScopeRevision
        @State private var localPath: [NexaDevRoute]
        @StateObject private var navigationActivity = NexaDevNavigationActivity()
        @Environment(\.nexaDevTabIndex) private var tabIndex
        @Environment(\.nexaDevSelectedTabIndex) private var selectedTabIndex
        @Environment(\.nexaDevTabReselectToRoot) private var reselectToRoot
        @Environment(\.nexaDevHideTabBarWhenPushed) private var hideTabBarWhenPushed
        let stackIdentity: String
        let rootEntryId: String
        let showNavigationBar: Bool
        let titleMode: String
        let titleAlignment: String
        let stackTransition: String?
        let stackAnimationData: String?
        let rootContent: RootContent
        let screens: [[String: Any]]
        let renderScreen: ([String: Any], [String: Any], String, String, String) -> ScreenContent

        init(
            store: NexaDevStateStore,
            stackIdentity: String,
            rootEntryId: String = "root",
            showNavigationBar: Bool,
            titleMode: String,
            titleAlignment: String,
            stackTransition: String? = nil,
            stackAnimationData: String? = nil,
            rootContent: RootContent,
            screens: [[String: Any]],
            renderScreen: @escaping ([String: Any], [String: Any], String, String, String) -> ScreenContent
        ) {
            self.store = store
            self.stackRevision = store.revisionObserver(for: "navigation/\(stackIdentity)")
            self.stackIdentity = stackIdentity
            self.rootEntryId = rootEntryId
            self.showNavigationBar = showNavigationBar
            self.titleMode = titleMode
            self.titleAlignment = titleAlignment
            self.stackTransition = stackTransition
            self.stackAnimationData = stackAnimationData
            self.rootContent = rootContent
            self.screens = screens
            self.renderScreen = renderScreen
            _localPath = State(initialValue: store.navigationPath(for: stackIdentity))
        }

        private func presentationBinding(_ presentation: String) -> Binding<NexaDevPresentedRoute?> {
            Binding(
                get: { store.presentedRoute(for: stackIdentity, presentation: presentation) },
                set: { route in
                    if route == nil, store.presentedRoute(for: stackIdentity, presentation: presentation) != nil {
                        store.dismissNavigationPresentation(for: stackIdentity)
                    }
                }
            )
        }

        private func currentScreen(named name: String) -> [String: Any]? {
            store.screen(named: name) ?? screens.first(where: { $0["name"] as? String == name })
        }

        @ViewBuilder
        private func presentedContent(_ presented: NexaDevPresentedRoute) -> some View {
            let destination = presented.route
            if let screen = currentScreen(named: destination.screen) {
                let modalStack = presented.stackIdentity
                let scope = "navigator/\(modalStack)/entry/\(presented.id)/screen/\(destination.screen)"
                NexaDevNavigationStackHostView<ScreenContent, ScreenContent>(
                    store: store,
                    stackIdentity: modalStack,
                    rootEntryId: presented.id,
                    showNavigationBar: true,
                    titleMode: titleMode,
                    titleAlignment: titleAlignment,
                    stackTransition: stackTransition,
                    stackAnimationData: stackAnimationData,
                    rootContent: renderScreen(screen, destination.values, scope, presented.id, modalStack),
                    screens: screens,
                    renderScreen: renderScreen
                )
            } else {
                EmptyView()
            }
        }

        @ViewBuilder
        private func navigationDestination(
            for route: NexaDevRoute,
            path: Binding<[NexaDevRoute]>
        ) -> some View {
            if route.navigatorId == stackIdentity, let screen = currentScreen(named: route.screen) {
                let scope = "navigator/\(route.navigatorId)/entry/\(route.entryId)/screen/\(route.screen)"
                let screenContent = renderScreen(screen, route.values, scope, route.entryId, route.navigatorId)
                    .environment(\.nexaDevNavigationPath, path)
                    .environment(\.nexaDevNavigationStackIdentity, stackIdentity)
                    .environment(\.nexaDevHideTabBarWhenPushed, hideTabBarWhenPushed)
                let showTitleChrome = showNavigationBar && nexaDevScreenHasNavigationTitle(screen)
                screenContent
                    .modifier(NexaDevNavigationTransitionModifier(
                        routeTransition: route.transition,
                        stackTransition: stackTransition,
                        sourceID: route.sourceID
                    ))
                    .animation(nexaDevAnimation(route.animationData ?? stackAnimationData), value: path.wrappedValue.count)
                    .modifier(NexaHideTabBarModifier())
                    .modifier(NexaDevDestinationChromeStepModifier(showTitleChrome: showTitleChrome))
            } else {
                EmptyView()
            }
        }

        var body: some View {
            let _ = stackRevision.revision
            let presentedRoute = store.presentedRoute(for: stackIdentity, presentation: "FullScreen")
                ?? store.presentedRoute(for: stackIdentity, presentation: "Sheet")
            let activeRouteEntryId: String? = selectedTabIndex == tabIndex
                ? (presentedRoute?.id ?? localPath.last?.entryId ?? rootEntryId)
                : nil
            let path = Binding(
                get: { localPath },
                set: { updatedPath in
                    localPath = updatedPath
                    store.setNavigationPath(updatedPath, for: stackIdentity)
                }
            )
            let stack = NavigationStack(path: path) {
                rootContent
                    .environment(\.nexaDevNavigationPath, path)
                    .environment(\.nexaDevNavigationStackIdentity, stackIdentity)
                    .navigationDestination(for: NexaDevRoute.self) { route in
                        navigationDestination(for: route, path: path)
                    }
            }

            let styledStack = stack
                .environment(\.nexaDevNavigationPath, path)
                .environment(\.nexaDevNavigationStackIdentity, stackIdentity)
                .animation(nexaDevAnimation(stackAnimationData), value: path.wrappedValue.count)
                .environmentObject(navigationActivity)
                .onAppear {
                    navigationActivity.setActiveRouteEntryId(activeRouteEntryId)
                }
                .onChange(of: activeRouteEntryId) { updatedEntryId in
                    navigationActivity.setActiveRouteEntryId(updatedEntryId)
                }
                .onReceive(NotificationCenter.default.publisher(for: NSNotification.Name("NexaTabReselect"))) { note in
                    guard reselectToRoot,
                          (note.object as? NSNumber)?.int32Value == tabIndex,
                          !store.navigationPath(for: stackIdentity).isEmpty else { return }
                    store.setNavigationPath([], for: stackIdentity)
                    store.invalidateScope(stackIdentity)
                }
                .onOpenURL { url in
                    store.handleDeepLink(url: url, screens: screens, stackIdentity: stackIdentity)
                }
                .onChange(of: store.navigationPath(for: stackIdentity)) { updatedPath in
                    if localPath != updatedPath {
                        localPath = updatedPath
                    }
                }
                .modifier(NexaDevNavigationBackSwipeModifier(path: path))
                .sheet(item: presentationBinding("Sheet")) { presented in
                    if presented.detents.isEmpty {
                        presentedContent(presented)
                    } else {
                        presentedContent(presented)
                            .presentationDetents(Set(presented.detents.map { .fraction($0) }))
                    }
                }
                .fullScreenCover(item: presentationBinding("FullScreen")) { presented in
                    presentedContent(presented)
                }
            let hideTabBar = hideTabBarWhenPushed && !path.wrappedValue.isEmpty
            Group {
                if !showNavigationBar {
                    styledStack
                        .modifier(NexaDevHideTabBarStepModifier(hide: hideTabBar))
                        .toolbar(.hidden, for: .navigationBar)
                        .modifier(NexaHideTabBarModifier())
                        .ignoresSafeArea(.container, edges: .all)
                } else {
                    styledStack
                        .modifier(NexaDevHideTabBarStepModifier(hide: hideTabBar))
                }
            }
        }
    }
    @MainActor
    private struct NexaDevRootContentStepModifier: ViewModifier {
        let showNavigationBar: Bool
        let hasRootHeader: Bool
        func body(content: Content) -> some View {
            if !showNavigationBar {
                content
                    .environment(\.nexaEdgeToEdgeRoot, true)
                    .ignoresSafeArea(.container, edges: .all)
            } else if !hasRootHeader {
                content
                    .environment(\.nexaEdgeToEdgeRoot, true)
                    .toolbar(.hidden, for: .navigationBar)
                    .ignoresSafeArea(.container, edges: .top)
            } else {
                content
            }
        }
    }

    @MainActor
    private struct NexaDevMarqueeStepModifier: ViewModifier {
        let marquee: [String: Any]?
        let horizontal: Bool
        let fillsCrossAxis: Bool
        let store: NexaDevStateStore
        let locals: [String: Any]
        let scope: String
        let revision: [String]
        let contentSlot: NexaDevContentSlot?
        let nodeIdentity: String

        func body(content: Content) -> some View {
            if let marquee {
                let source = content
                    .environment(\.nexaDevContentSlot, contentSlot)
                    .environment(\.nexaDevNodeIdentity, nodeIdentity)
                NexaMarqueePrimitive(
                    horizontal: horizontal,
                    fillsCrossAxis: fillsCrossAxis,
                    speed: marquee["speed"] as? Double ?? 32,
                    gap: marquee["gap"] as? Double ?? 24,
                    delay: marquee["delay"] as? Double ?? 1,
                    edgeFade: marquee["edge_fade"] as? Double ?? 0,
                    playing: store.truthy(store.evaluate(marquee["playing"], locals: locals, scope: scope)),
                    revision: revision
                ) { source }
            } else {
                content
            }
        }
    }

    @MainActor
    private struct NexaDevStackOverlayStepModifier: ViewModifier {
        let overlayStart: Int?
        let alignment: Alignment
        let children: [Any]
        let module: [String: Any]
        let store: NexaDevStateStore
        let locals: [String: Any]
        let scope: String
        let identity: String

        func body(content: Content) -> some View {
            if let overlayStart {
                content
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .overlay(alignment: alignment) {
                        ZStack {
                            ForEach(overlayStart..<children.count, id: \.self) { index in
                                NexaStackLayer(order: index) {
                                    NexaDevDynamicNode(
                                        rawNode: children[index],
                                        module: module,
                                        store: store,
                                        locals: locals,
                                        scope: scope,
                                        identity: "\(identity)/children/\(index)"
                                    )
                                }
                            }
                        }
                    }
            } else {
                content
            }
        }
    }

    @MainActor
    private struct NexaDevTabPageView: View {
        let tab: [String: Any]
        let index: Int
        let module: [String: Any]
        let store: NexaDevStateStore
        let locals: [String: Any]
        let scope: String
        let identity: String
        let isEdgeToEdgeRoot: Bool
        @Environment(\.nexaDevNodeIdentity) private var nodeIdentity

        var body: some View {
            let navTitle = tab["navigation_title"] as? [String: Any]
            let sourceChildren = tab["children"] as? [Any] ?? []
            let hasConfiguredToolbars = !(navTitle?["toolbars"] as? [Any] ?? []).isEmpty
            let children = hasConfiguredToolbars
                ? sourceChildren
                : nexaDevTabContentWithoutToolbars(sourceChildren)
            let content = NexaDevNodeList(
                nodes: children,
                module: module,
                store: store,
                parameters: locals,
                stateScope: scope
            ).environment(\.nexaDevNodeIdentity, "\(identity)/tab/\(index)")
                .environment(\.nexaDevTabIndex, Int32(tab["index"] as? Int ?? index))
            Group {
                if let searchState = navTitle?["searchable"] as? String, !searchState.isEmpty {
                    let searchPrompt = navTitle?["search_prompt"].map {
                        store.stringify(store.evaluate($0, locals: locals, scope: scope))
                    } ?? "Search"
                    let searchInput: [String: Any] = [
                        NexaDevNodeKind.textInput: [
                            "state": searchState,
                            "placeholder": searchPrompt,
                            "keyboard": "Text",
                            "secure": false,
                            "multiline": false,
                            "return_key": "Search",
                            "autocorrect": false,
                            "capitalization": "None",
                            "max_lines": 1,
                            "searchable": true,
                        ]
                    ]
                    VStack(spacing: 0) {
                        NexaDevDynamicNode(
                            rawNode: searchInput,
                            module: module,
                            store: store,
                            locals: locals,
                            scope: scope,
                            identity: "\(identity)/search"
                        )
                        .padding(.horizontal, 16)
                        content
                    }
                } else {
                    content
                }
            }
            .frame(
                maxWidth: .infinity,
                maxHeight: .infinity,
                alignment: .topLeading
            )
            .environment(\.nexaEdgeToEdgeRoot, navTitle == nil ? isEdgeToEdgeRoot : false)
        }
    }

    @MainActor
    private struct NexaDevPressableContextMenuStepModifier: ViewModifier {
        let menuNodes: [Any]
        let module: [String: Any]
        let store: NexaDevStateStore
        let locals: [String: Any]
        let scope: String

        func body(content: Content) -> some View {
            if menuNodes.isEmpty {
                content
            } else {
                content.contextMenu {
                    NexaDevNodeList(
                        nodes: menuNodes,
                        module: module,
                        store: store,
                        parameters: locals,
                        stateScope: scope,
                        rendersNativeMenuItems: true
                    )
                }
            }
        }
    }

    @MainActor
    private struct NexaDevPressableNodeView: View {
        let fields: [String: Any]
        let module: [String: Any]
        let store: NexaDevStateStore
        let locals: [String: Any]
        let scope: String
        let identity: String

        var body: some View {
            let children = fields["children"] as? [Any] ?? []
            let contextMenu = fields["context_menu"] as? [Any] ?? []
            let actions = fields["actions"] as? [Any] ?? []
            let doubleTapActions = fields["double_tap_actions"] as? [Any] ?? []
            let longPressActions = fields["long_press_actions"] as? [Any] ?? []
            let dragParameters = fields[NexaDevKeys.dragParameters] as? [String] ?? []
            let dragActions = fields[NexaDevKeys.dragActions] as? [Any] ?? []
            let pinchParameter = fields[NexaDevKeys.pinchParameter] as? String
            let pinchActions = fields[NexaDevKeys.pinchActions] as? [Any] ?? []
            let pointerParameters = fields["pointer_parameters"] as? [String] ?? []
            let pointerActions = fields["pointer_actions"] as? [Any] ?? []
            let disabled = nexaDevBoolProperty(fields["disabled"], store: store, locals: locals, scope: scope) ?? false
            let fillMaxSize = fields["fill_max_size"] as? Bool == true
            let haptic = fields["haptic"] as? String
            let content = NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            let hitTarget = content.modifier(NexaPressableFrameModifier(fillMaxSize: fillMaxSize))
            let hasDoubleTap = !doubleTapActions.isEmpty
            let hasLongPress = !longPressActions.isEmpty
            let longPressMinimumDuration: Double = hasLongPress
                ? Double(max(1, nexaDevIntProperty(fields[NexaDevKeys.longPressDurationMs], store: store, locals: locals, scope: scope) ?? 500)) / 1000.0
                : 0
            let performTap: () -> Void = {
                guard !disabled else { return }
                playNexaHaptic(haptic)
                store.perform(actions, scope: scope, locals: locals)
            }
            let performDoubleTap: () -> Void = {
                guard !disabled else { return }
                playNexaHaptic(haptic)
                store.perform(doubleTapActions, scope: scope, locals: locals)
            }
            let performLongPress: () -> Void = {
                guard !disabled else { return }
                playNexaHaptic(haptic)
                store.perform(longPressActions, scope: scope, locals: locals)
            }
            let tapOverlay = hitTarget.overlay {
                GeometryReader { geometry in
                    Color.clear
                        .contentShape(.interaction, Rectangle())
                        .gesture(SpatialTapGesture(coordinateSpace: .local).onEnded { value in
                            guard CGRect(origin: .zero, size: geometry.size).contains(value.location) else { return }
                            performTap()
                        })
                }
            }
            let gesturePressable = Group {
                if hasLongPress && hasDoubleTap {
                    let gesture = LongPressGesture(minimumDuration: longPressMinimumDuration)
                        .onEnded { _ in performLongPress() }
                        .exclusively(before:
                            TapGesture(count: 2).onEnded { performDoubleTap() }
                                .exclusively(before: TapGesture(count: 1).onEnded { performTap() })
                        )
                    hitTarget.highPriorityGesture(gesture)
                } else if hasLongPress {
                    let gesture = LongPressGesture(minimumDuration: longPressMinimumDuration)
                        .onEnded { _ in performLongPress() }
                        .exclusively(before: TapGesture(count: 1).onEnded { performTap() })
                    hitTarget.highPriorityGesture(gesture)
                } else if hasDoubleTap {
                    let gesture = TapGesture(count: 2)
                        .onEnded { performDoubleTap() }
                        .exclusively(before: TapGesture(count: 1).onEnded { performTap() })
                    hitTarget.highPriorityGesture(gesture)
                } else if !actions.isEmpty {
                    tapOverlay
                } else {
                    hitTarget
                }
            }
            let pressable = gesturePressable
                .accessibilityAction(.default) { performTap() }
                .accessibilityAddTraits(.isButton)
                .disabled(disabled)
                .opacity(disabled ? 0.5 : 1.0)
                .contentShape(.interaction, Rectangle())
            let pressableWithMenu = pressable.modifier(NexaDevPressableContextMenuStepModifier(
                menuNodes: contextMenu,
                module: module,
                store: store,
                locals: locals,
                scope: scope
            ))
            Group {
                if (!contextMenu.isEmpty && !hasDoubleTap && !hasLongPress && dragParameters.isEmpty && pinchParameter == nil && pointerParameters.isEmpty) {
                    NexaPressableContextMenuWrapper(
                        disabled: disabled,
                        hasTapAction: !actions.isEmpty,
                        onTap: performTap,
                        label: {
                            hitTarget
                                .overlay {
                                    GeometryReader { geometry in
                                        Color.clear
                                            .contentShape(.interaction, Rectangle())
                                            .gesture(SpatialTapGesture(coordinateSpace: .local).onEnded { tap in
                                                guard CGRect(origin: .zero, size: geometry.size).contains(tap.location) else { return }
                                                performTap()
                                            })
                                    }
                                }
                                .accessibilityAction(.default) { performTap() }
                                .accessibilityAddTraits(.isButton)
                                .disabled(disabled)
                                .opacity(disabled ? 0.5 : 1.0)
                                .contentShape(.interaction, Rectangle())
                        },
                        toolbarLabel: { hitTarget },
                        menu: {
                            NexaDevNodeList(
                                nodes: contextMenu,
                                module: module,
                                store: store,
                                parameters: locals,
                                stateScope: scope,
                                rendersNativeMenuItems: true
                            )
                        }
                    )
                } else if dragParameters.count == 4 || pinchParameter != nil {
                    if pointerParameters.count == 5 {
                        var pointerLocals = locals
                        NexaDevPointerGestureView(
                            enabled: !disabled,
                            onPointer: { phase, x, y, startX, startY in
                                pointerLocals[pointerParameters[0]] = phase
                                pointerLocals[pointerParameters[1]] = x
                                pointerLocals[pointerParameters[2]] = y
                                pointerLocals[pointerParameters[3]] = startX
                                pointerLocals[pointerParameters[4]] = startY
                                store.perform(pointerActions, scope: scope, locals: pointerLocals)
                            },
                            content: NexaDevDragGestureView(
                                enabled: !disabled,
                                content: pressableWithMenu,
                                onDrag: dragParameters.count == 4 ? { translationX, translationY, velocityX, velocityY in
                                    var dragLocals = locals
                                    dragLocals[dragParameters[0]] = translationX
                                    dragLocals[dragParameters[1]] = translationY
                                    dragLocals[dragParameters[2]] = velocityX
                                    dragLocals[dragParameters[3]] = velocityY
                                    store.perform(dragActions, scope: scope, locals: dragLocals)
                                } : nil,
                                onPinch: pinchParameter.map { parameter in
                                    { scaleFactor in
                                        var pinchLocals = locals
                                        pinchLocals[parameter] = scaleFactor
                                        store.perform(pinchActions, scope: scope, locals: pinchLocals)
                                    }
                                }
                            )
                        )
                    } else {
                        NexaDevDragGestureView(
                            enabled: !disabled,
                            content: pressableWithMenu,
                            onDrag: dragParameters.count == 4 ? { translationX, translationY, velocityX, velocityY in
                                var dragLocals = locals
                                dragLocals[dragParameters[0]] = translationX
                                dragLocals[dragParameters[1]] = translationY
                                dragLocals[dragParameters[2]] = velocityX
                                dragLocals[dragParameters[3]] = velocityY
                                store.perform(dragActions, scope: scope, locals: dragLocals)
                            } : nil,
                            onPinch: pinchParameter.map { parameter in
                                { scaleFactor in
                                    var pinchLocals = locals
                                    pinchLocals[parameter] = scaleFactor
                                    store.perform(pinchActions, scope: scope, locals: pinchLocals)
                                }
                            }
                        )
                    }
                } else if pointerParameters.count == 5 {
                    var pointerLocals = locals
                    NexaDevPointerGestureView(
                        enabled: !disabled,
                        onPointer: { phase, x, y, startX, startY in
                            pointerLocals[pointerParameters[0]] = phase
                            pointerLocals[pointerParameters[1]] = x
                            pointerLocals[pointerParameters[2]] = y
                            pointerLocals[pointerParameters[3]] = startX
                            pointerLocals[pointerParameters[4]] = startY
                            store.perform(pointerActions, scope: scope, locals: pointerLocals)
                        },
                        content: pressableWithMenu
                    )
                } else {
                    pressableWithMenu
                }
            }
        }
    }

    @MainActor
    private struct NexaDevCustomTabBarStepModifier: ViewModifier {
        let customBar: [Any]?
        let module: [String: Any]
        let store: NexaDevStateStore
        let locals: [String: Any]
        let scope: String
        let identity: String

        func body(content: Content) -> some View {
            if let customBar {
                content
                    .modifier(NexaCustomTabBarVisibilityPrimitive())
                    .modifier(NexaAppBottomBarSafeAreaPrimitive())
                    .safeAreaInset(edge: .bottom, spacing: 0) {
                        NexaDevNodeList(
                            nodes: customBar,
                            module: module,
                            store: store,
                            parameters: locals,
                            stateScope: scope
                        )
                        .environment(\.nexaDevNodeIdentity, "\(identity)/custom-bar")
                        .frame(maxWidth: .infinity)
                        .ignoresSafeArea(.container, edges: .horizontal)
                    }
                    .ignoresSafeArea(.container, edges: .bottom)
            } else {
                content
            }
        }
    }

    @MainActor
    private struct NexaDevTabsNavTitleStepModifier: ViewModifier {
        let show: Bool
        let title: String
        let inline: Bool
        let toolbars: [[String: Any]]
        let module: [String: Any]
        let store: NexaDevStateStore
        let locals: [String: Any]
        let scope: String
        let identity: String

        func body(content: Content) -> some View {
            if show {
                content
                    .navigationTitle(title)
                    .modifier(NexaNavigationTitleDisplayModeModifier(inline: inline))
                    .toolbar {
                        if toolbars.contains(where: { $0["placement"] as? String == "Leading" }) {
                            ToolbarItemGroup(placement: .topBarLeading) {
                                ForEach(toolbars.indices, id: \.self) { toolbarIndex in
                                    let toolbar = toolbars[toolbarIndex]
                                    if toolbar["placement"] as? String == "Leading" {
                                        let children = toolbar["children"] as? [Any] ?? []
                                        ForEach(children.indices, id: \.self) { itemIndex in
                                            NexaDevDynamicNode(
                                                rawNode: children[itemIndex],
                                                module: module,
                                                store: store,
                                                locals: locals,
                                                scope: scope,
                                                identity: "\(identity)/toolbar/\(toolbarIndex)/leading/\(itemIndex)",
                                                isToolbarItem: true
                                            )
                                        }
                                    }
                                }
                            }
                        }
                        if toolbars.contains(where: { $0["placement"] as? String == "Trailing" }) {
                            ToolbarItemGroup(placement: .topBarTrailing) {
                                ForEach(toolbars.indices, id: \.self) { toolbarIndex in
                                    let toolbar = toolbars[toolbarIndex]
                                    if toolbar["placement"] as? String == "Trailing" {
                                        let children = toolbar["children"] as? [Any] ?? []
                                        ForEach(children.indices, id: \.self) { itemIndex in
                                            NexaDevDynamicNode(
                                                rawNode: children[itemIndex],
                                                module: module,
                                                store: store,
                                                locals: locals,
                                                scope: scope,
                                                identity: "\(identity)/toolbar/\(toolbarIndex)/trailing/\(itemIndex)",
                                                isToolbarItem: true
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
            } else {
                content
            }
        }
    }

    @MainActor
    private struct NexaDevScreenNavTitleStepModifier: ViewModifier {
        let enabled: Bool
        let title: String
        let inline: Bool
        let leadingTitle: Bool
        let hideBackButton: Bool
        let showBackButton: Bool
        let backTitle: String?

        func body(content: Content) -> some View {
            if enabled {
                NexaNavigationScreenPrimitive(
                    title: title,
                    inline: inline,
                    leadingTitle: leadingTitle,
                    hideBackButton: hideBackButton,
                    showBackButton: showBackButton,
                    checksNavigationPath: false,
                    backTitle: backTitle
                ) {
                    content
                }
            } else {
                content
            }
        }
    }

    @MainActor
    private struct NexaDevScreenPrincipalStepModifier: ViewModifier {
        let customTitle: [Any]
        let subtitle: String?
        let title: String
        let leading: Bool
        let tint: Color?
        let module: [String: Any]
        let store: NexaDevStateStore
        let locals: [String: Any]
        let scope: String

        func body(content: Content) -> some View {
            if !customTitle.isEmpty || subtitle != nil {
                content.toolbar {
                    ToolbarItem(placement: .principal) {
                        if !customTitle.isEmpty {
                            NexaDevNodeList(
                                nodes: customTitle,
                                module: module,
                                store: store,
                                parameters: locals,
                                stateScope: scope
                            )
                        } else if let subtitle {
                            VStack(alignment: leading ? .leading : .center, spacing: 0) {
                                Text(title)
                                    .font(.headline)
                                    .lineLimit(1)
                                    .foregroundStyle(tint ?? Color.primary)
                                Text(subtitle)
                                    .font(.caption)
                                    .foregroundStyle(tint?.opacity(0.72) ?? Color.secondary)
                                    .lineLimit(1)
                            }
                            .frame(maxWidth: leading ? .infinity : nil, alignment: leading ? .leading : .center)
                        }
                    }
                }
            } else {
                content
            }
        }
    }

    @MainActor
    private struct NexaDevScreenSearchTintStepModifier: ViewModifier {
        let searchText: Binding<String>?
        let searchPrompt: String?
        let background: Color?
        let tint: Color?

        func body(content: Content) -> some View {
            if let searchText, let searchPrompt {
                content
                    .searchable(text: searchText, prompt: Text(searchPrompt))
                    .modifier(NexaDevScreenBackgroundTintStepModifier(background: background, tint: tint))
            } else {
                content.modifier(NexaDevScreenBackgroundTintStepModifier(background: background, tint: tint))
            }
        }
    }

    @MainActor
    private struct NexaDevScreenBackgroundTintStepModifier: ViewModifier {
        let background: Color?
        let tint: Color?

        func body(content: Content) -> some View {
            Group {
                if let background {
                    content
                        .toolbarBackground(background, for: .navigationBar)
                        .toolbarBackground(.visible, for: .navigationBar)
                        .modifier(NexaDevScreenTintStepModifier(tint: tint))
                } else {
                    content.modifier(NexaDevScreenTintStepModifier(tint: tint))
                }
            }
        }
    }

    @MainActor
    private struct NexaDevScreenTintStepModifier: ViewModifier {
        let tint: Color?

        func body(content: Content) -> some View {
            if let tint { content.tint(tint) } else { content }
        }
    }

    @MainActor
    private struct NexaDevScreenToolbarsStepModifier: ViewModifier {
        let toolbars: [[String: Any]]
        let module: [String: Any]
        let store: NexaDevStateStore
        let locals: [String: Any]
        let scope: String

        func body(content: Content) -> some View {
            if toolbars.isEmpty {
                content
            } else {
                content.toolbar {
                    if toolbars.contains(where: { $0["placement"] as? String == "Leading" }) {
                        ToolbarItemGroup(placement: .topBarLeading) {
                            ForEach(toolbars.indices, id: \.self) { toolbarIndex in
                                let toolbar = toolbars[toolbarIndex]
                                if toolbar["placement"] as? String == "Leading" {
                                    let children = toolbar["children"] as? [Any] ?? []
                                    ForEach(children.indices, id: \.self) { itemIndex in
                                        NexaDevDynamicNode(
                                            rawNode: children[itemIndex],
                                            module: module,
                                            store: store,
                                            locals: locals,
                                            scope: scope,
                                            identity: "\(scope)/toolbar/\(toolbarIndex)/leading/\(itemIndex)",
                                            isToolbarItem: true
                                        )
                                    }
                                }
                            }
                        }
                    }
                    if toolbars.contains(where: { $0["placement"] as? String == "Trailing" }) {
                        ToolbarItemGroup(placement: .topBarTrailing) {
                            ForEach(toolbars.indices, id: \.self) { toolbarIndex in
                                let toolbar = toolbars[toolbarIndex]
                                if toolbar["placement"] as? String == "Trailing" {
                                    let children = toolbar["children"] as? [Any] ?? []
                                    ForEach(children.indices, id: \.self) { itemIndex in
                                        NexaDevDynamicNode(
                                            rawNode: children[itemIndex],
                                            module: module,
                                            store: store,
                                            locals: locals,
                                            scope: scope,
                                            identity: "\(scope)/toolbar/\(toolbarIndex)/trailing/\(itemIndex)",
                                            isToolbarItem: true
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    @MainActor
    private struct NexaDevScreenContentView: View {
        let screen: [String: Any]
        let parameters: [String: Any]
        let entryScope: String?
        let entryId: String
        let navigatorId: String
        let module: [String: Any]
        let store: NexaDevStateStore
        @Environment(\.nexaVisualSafeAreaInsets) private var visualSafeInsets
        @Environment(\.colorScheme) private var colorScheme

        var body: some View {
            let name = screen["name"] as? String ?? ""
            let currentScreen = store.screen(named: name) ?? screen
            let effectiveScope = entryScope ?? (entryId == "root" ? "screen/\(name)" : "navigator/\(navigatorId)/entry/\(entryId)/screen/\(name)")
            let stateDeclarations = currentScreen["states"] as? [[String: Any]] ?? []
            let screenParameters: [String: Any] = {
                var params = parameters
                params["__nexa_navigation_stack_identity"] = navigatorId
                params["__nexa_navigation_entry_id"] = entryId
                return params
            }()
            let screenStatusBar = (currentScreen["status_bar"] as? [String: Any])
                ?? (module["status_bar"] as? [String: Any])
            let screenBindings = store.bindings(
                stateDeclarations,
                parameters: screenParameters,
                scope: effectiveScope
            )
            let screenContent = NexaDevNodeList(
                nodes: currentScreen["body"] as? [Any] ?? [],
                module: store.currentModule,
                store: store,
                parameters: screenParameters,
                stateDeclarations: stateDeclarations,
                screenName: name,
                stateScope: effectiveScope
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            .modifier(NexaDevStatusBarConfigurationModifier(
                config: screenStatusBar,
                safeInsets: visualSafeInsets,
                isDark: colorScheme == .dark
            ))
            Group {
                if let navTitle = currentScreen["navigation_title"] as? [String: Any] {
                    let navTitleView = titledContent(navTitle, screenContent: screenContent, screenBindings: screenBindings, effectiveScope: effectiveScope, entryId: entryId)
                    navTitleView
                } else {
                    let hasTabNavigationTitle = nexaDevContainsTabNavigationTitle(
                        currentScreen["body"] as? [Any] ?? []
                    )
                    screenContent
                        .environment(\.nexaEdgeToEdgeRoot, true)
                        .modifier(NexaDevScreenEdgeStepModifier(hasTabNavigationTitle: hasTabNavigationTitle))
                }
            }
            .modifier(NexaDevScreenFocusModifier(
                entryId: entryId,
                onFocus: { performRouteLifecycle(currentScreen["on_focus"] as? [Any], stateDeclarations: stateDeclarations, parameters: screenParameters, effectiveScope: effectiveScope) },
                onBlur: { performRouteLifecycle(currentScreen["on_blur"] as? [Any], stateDeclarations: stateDeclarations, parameters: screenParameters, effectiveScope: effectiveScope) }
            ))
            .onAppear {
                var appearedBindings = store.bindings(
                    stateDeclarations,
                    parameters: screenParameters,
                    scope: effectiveScope
                )
                appearedBindings["__nexa_navigation_stack_identity"] = navigatorId
                appearedBindings["__nexa_navigation_entry_id"] = entryId
                store.screenDidAppear(scope: effectiveScope, parameters: appearedBindings)
                let actions = currentScreen["on_appear"] as? [Any] ?? []
                if currentScreen["on_appear_async"] as? Bool == true {
                    Task { @MainActor in
                        do {
                            _ = try await store.performAsync(actions, scope: effectiveScope, locals: appearedBindings)
                        } catch is CancellationError {
                            return
                        } catch {
                            store.reportRuntimeFailure(error)
                        }
                    }
                } else {
                    store.perform(actions, scope: effectiveScope, locals: appearedBindings)
                }
            }
            .onDisappear {
                var appearedBindings = store.bindings(
                    stateDeclarations,
                    parameters: screenParameters,
                    scope: effectiveScope
                )
                appearedBindings["__nexa_navigation_stack_identity"] = navigatorId
                appearedBindings["__nexa_navigation_entry_id"] = entryId
                store.perform(currentScreen["on_disappear"] as? [Any] ?? [], scope: effectiveScope, locals: appearedBindings)
                store.screenDidDisappear(scope: effectiveScope, navigationStackIdentity: navigatorId, routeIdentity: entryId)
            }
        }

        @MainActor
        private func titledContent<ScreenContent: View>(
            _ navTitle: [String: Any],
            screenContent: ScreenContent,
            screenBindings: [String: Any],
            effectiveScope: String,
            entryId: String
        ) -> some View {
            func text(_ key: String) -> String? {
                guard let expression = navTitle[key], !(expression is NSNull) else { return nil }
                return store.stringify(store.evaluate(expression, locals: screenBindings, scope: effectiveScope))
            }
            let color: (String) -> Color? = { key in
                guard let value = navTitle[key] as? [String: Any] else { return nil }
                if let dynamic = value["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: screenBindings, scope: effectiveScope)))
                }
                return devColor(value, isDark: colorScheme == .dark)
            }
            let title = text("title") ?? ""
            let subtitle = text("subtitle")
            let titleTint = color("tint")
            let backTitle = text("back_title")
            let inline = (navTitle["mode"] as? String) != "Large"
            let leading = (navTitle["alignment"] as? String) == "Leading"
            let hideBackButton = nexaDevBoolProperty(navTitle["hide_back_button"], store: store, locals: screenBindings, scope: effectiveScope) ?? false
            let toolbars = nexaDevTabToolbars(navTitle["toolbars"] as? [Any] ?? [])
            let customTitle = navTitle["custom_content"] as? [Any] ?? []
            let searchBinding: Binding<String>? = (navTitle["searchable"] as? String).flatMap { searchName in
                guard !searchName.isEmpty else { return nil }
                return Binding(
                    get: { store.stringify(store.value(searchName, scope: effectiveScope)) },
                    set: { store.setValue(searchName, value: $0, scope: effectiveScope) }
                )
            }
            let searchPrompt = searchBinding != nil ? (text("search_prompt") ?? "Search") : nil
            return screenContent
                .modifier(NexaDevScreenNavTitleStepModifier(
                    enabled: true,
                    title: title,
                    inline: inline,
                    leadingTitle: leading && subtitle == nil && customTitle.isEmpty,
                    hideBackButton: hideBackButton,
                    showBackButton: entryId != "root",
                    backTitle: backTitle
                ))
                .modifier(NexaDevScreenPrincipalStepModifier(
                    customTitle: customTitle,
                    subtitle: subtitle,
                    title: title,
                    leading: leading,
                    tint: titleTint,
                    module: store.currentModule,
                    store: store,
                    locals: screenBindings,
                    scope: effectiveScope
                ))
                .modifier(NexaDevScreenSearchTintStepModifier(
                    searchText: searchBinding,
                    searchPrompt: searchPrompt,
                    background: color("background"),
                    tint: titleTint
                ))
                .modifier(NexaDevScreenToolbarsStepModifier(
                    toolbars: toolbars,
                    module: store.currentModule,
                    store: store,
                    locals: screenBindings,
                    scope: effectiveScope
                ))
        }

        private func performRouteLifecycle(
            _ actions: [Any]?,
            stateDeclarations: [[String: Any]],
            parameters: [String: Any],
            effectiveScope: String
        ) {
            guard let actions, !actions.isEmpty else { return }
            var bindings = store.bindings(
                stateDeclarations,
                parameters: parameters,
                scope: effectiveScope
            )
            bindings["__nexa_navigation_stack_identity"] = navigatorId
            bindings["__nexa_navigation_entry_id"] = entryId
            store.perform(actions, scope: effectiveScope, locals: bindings)
        }
    }

    @MainActor
    private struct NexaDevScreenEdgeStepModifier: ViewModifier {
        let hasTabNavigationTitle: Bool

        func body(content: Content) -> some View {
            if hasTabNavigationTitle {
                content
            } else {
                content.toolbar(.hidden, for: .navigationBar)
            }
        }
    }

}

@MainActor
func playNexaHaptic(_ style: String?) {
    let impactStyle: UIImpactFeedbackGenerator.FeedbackStyle
    switch style {
    case "Light": impactStyle = .light
    case "Medium": impactStyle = .medium
    case "Heavy": impactStyle = .heavy
    default: return
    }
    let generator = UIImpactFeedbackGenerator(style: impactStyle)
    generator.prepare()
    generator.impactOccurred()
}

@MainActor
private func nexaDevMarqueeRevision(_ nodes: [Any], store: NexaDevStateStore, locals: [String: Any], scope: String) -> [String] {
    var values: [String] = []
    func visit(_ value: Any) {
        if let object = value as? [String: Any] {
            if object[NexaDevExprKind.state] != nil || object[NexaDevExprKind.literalString] != nil { values.append(store.stringify(store.evaluate(object, locals: locals, scope: scope))); return }
            for key in object.keys.sorted() { if let child = object[key] { visit(child) } }
        } else if let array = value as? [Any] { array.forEach(visit) }
    }
    nodes.forEach(visit)
    return values
}
