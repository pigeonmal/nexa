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

private func nexaDevNodeContainsFastList(
    _ value: Any,
    module: [String: Any],
    visitedComponents: inout Set<String>
) -> Bool {
    if let tagged = value as? [String: Any], tagged.count == 1,
       let (kind, rawPayload) = tagged.first {
        if kind == NexaDevNodeKind.fastList { return true }
        let fields = rawPayload as? [String: Any] ?? [:]
        if kind == NexaDevNodeKind.componentCall,
           let name = fields["name"] as? String,
           visitedComponents.insert(name).inserted {
            if let component = (module["components"] as? [[String: Any]])?.first(where: {
                $0["name"] as? String == name
            }), let body = component["body"] as? [Any],
               body.contains(where: {
                   nexaDevNodeContainsFastList($0, module: module, visitedComponents: &visitedComponents)
               }) {
                visitedComponents.remove(name)
                return true
            }
            visitedComponents.remove(name)
        }
        return fields.values.contains {
            nexaDevNodeContainsFastList($0, module: module, visitedComponents: &visitedComponents)
        }
    }
    if let nodes = value as? [Any] {
        return nodes.contains {
            nexaDevNodeContainsFastList($0, module: module, visitedComponents: &visitedComponents)
        }
    }
    if let fields = value as? [String: Any] {
        return fields.values.contains {
            nexaDevNodeContainsFastList($0, module: module, visitedComponents: &visitedComponents)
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

    private func applyViewSize(_ view: AnyView, style: [String: Any], frameAlignment: Alignment = .center, locals: [String: Any], scope: String) -> AnyView {
        var styled = view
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
        if minWidth != nil || maxWidth != nil || minHeight != nil || maxHeight != nil {
            styled = AnyView(styled.frame(minWidth: minWidth, maxWidth: maxWidth, minHeight: minHeight, maxHeight: maxHeight, alignment: frameAlignment))
        }
        let width = fixedSize(widthDimension, widthAxis: true)
        let height = fixedSize(heightDimension, widthAxis: false)
        if let width, let height {
            styled = AnyView(styled.frame(width: width, height: height, alignment: frameAlignment))
        } else if let width {
            styled = AnyView(styled.frame(width: width, alignment: frameAlignment))
        } else if let height {
            styled = AnyView(styled.frame(height: height, alignment: frameAlignment))
        }
        func parentFraction(_ raw: NexaDevDimension?) -> CGFloat? {
            guard let raw, case .parentFraction(let value) = raw else { return nil }
            return value
        }
        let parentWidth = parentFraction(widthDimension)
        let parentHeight = parentFraction(heightDimension)
        let parentMinWidth = parentFraction(minWidthDimension)
        let parentMaxWidth = parentFraction(maxWidthDimension)
        let parentMinHeight = parentFraction(minHeightDimension)
        let parentMaxHeight = parentFraction(maxHeightDimension)
        if parentWidth != nil || parentHeight != nil || parentMinWidth != nil || parentMaxWidth != nil || parentMinHeight != nil || parentMaxHeight != nil {
            styled = AnyView(styled.modifier(NexaParentRelativeDimensionModifier(width: parentWidth, height: parentHeight, minWidth: parentMinWidth, maxWidth: parentMaxWidth, minHeight: parentMinHeight, maxHeight: parentMaxHeight)))
        }
        if maxHeight != nil { styled = AnyView(styled.clipped()) }
        return styled
    }

    private func applyViewSurfaceAndEffects(_ view: AnyView, style: [String: Any], locals: [String: Any], scope: String) -> AnyView {
        var styled = view
        if let rawAnimation = style["animation"],
           !(rawAnimation is NSNull),
           let value = nexaDevAnimation(rawAnimation) {
            styled = AnyView(styled.modifier(NexaDevAnimateContentSizeModifier(animation: value)))
        }
        if let background = nexaDevColorExpression(style["background"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) {
            styled = AnyView(styled.background(background, ignoresSafeAreaEdges: []))
        }
        let cornerRadiusValue = nexaDevNumberExpression(style["corner_radius"], store: store, locals: locals, scope: scope)
        let bottomCornerRadius = nexaDevNumberExpression(style["corner_radius_bottom"], store: store, locals: locals, scope: scope)
        let borderWidth = nexaDevNumberExpression(style["border_width"], store: store, locals: locals, scope: scope)
        let cornerRadius = cornerRadiusValue ?? 0
        let hasCornerRadius = cornerRadiusValue != nil || bottomCornerRadius != nil
        if hasCornerRadius {
            if let bottomCornerRadius {
                let shape = UnevenRoundedRectangle(cornerRadii: RectangleCornerRadii(
                    topLeading: cornerRadius,
                    bottomLeading: bottomCornerRadius,
                    bottomTrailing: bottomCornerRadius,
                    topTrailing: cornerRadius
                ))
                styled = AnyView(styled.clipShape(shape))
                if let borderWidth,
                   let border = nexaDevColorExpression(style["border_color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) {
                    styled = AnyView(styled.overlay(shape.stroke(border, lineWidth: borderWidth)))
                }
            } else {
                let shape = RoundedRectangle(cornerRadius: cornerRadius)
                styled = AnyView(styled.clipShape(shape))
                if let borderWidth,
                   let border = nexaDevColorExpression(style["border_color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) {
                    styled = AnyView(styled.overlay(shape.stroke(border, lineWidth: borderWidth)))
                }
            }
        } else if let borderWidth,
                  let border = nexaDevColorExpression(style["border_color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) {
            let shape = RoundedRectangle(cornerRadius: cornerRadius)
            styled = AnyView(styled.overlay(shape.stroke(border, lineWidth: borderWidth)))
        }
        let effects = style["effects"] as? [String: Any] ?? [:]
        if let opacity = nexaDevNumberExpression(style["opacity"], store: store, locals: locals, scope: scope), opacity != 1 {
            styled = AnyView(styled.compositingGroup().opacity(min(1, max(0, Double(opacity)))))
        }
        let scaleXValue = nexaDevNumberExpression(effects["scale"], store: store, locals: locals, scope: scope)
        let scaleYValue = nexaDevNumberExpression(effects["scale_y"], store: store, locals: locals, scope: scope)
        if let scaleYValue {
            styled = AnyView(styled.scaleEffect(x: scaleXValue ?? 1, y: scaleYValue))
        } else if let scaleXValue {
            styled = AnyView(styled.scaleEffect(scaleXValue))
        }
        if let offsetY = nexaDevNumberExpression(effects["offset_y"], store: store, locals: locals, scope: scope) {
            styled = AnyView(styled.offset(y: offsetY))
        }
        if let rotation = nexaDevDoubleProperty(effects["rotation"], store: store, locals: locals, scope: scope) {
            styled = AnyView(styled.rotationEffect(.degrees(rotation)))
        }
        if let shadow = effects["shadow"] as? [String: Any],
           let radius = nexaDevNumberExpression(shadow["radius"], store: store, locals: locals, scope: scope),
           let color = nexaDevColorExpression(shadow["color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) {
            styled = AnyView(styled.shadow(
                color: color,
                radius: radius,
                x: nexaDevNumberExpression(shadow["x"], store: store, locals: locals, scope: scope) ?? 0,
                y: nexaDevNumberExpression(shadow["y"], store: store, locals: locals, scope: scope) ?? 0
            ))
        }
        if let blur = nexaDevNumberExpression(effects["blur"], store: store, locals: locals, scope: scope) {
            styled = AnyView(styled.blur(radius: blur))
        }
        if let radius = effects["clip_rounded"] as? Double {
            styled = AnyView(styled.clipShape(RoundedRectangle(cornerRadius: radius)))
        }
        if let zIndex = nexaDevIntProperty(effects["z_index"], store: store, locals: locals, scope: scope) {
            styled = AnyView(styled.zIndex(Double(zIndex)))
        }
        if let glass = effects["glass"] as? [String: Any] {
            let shapeValue = glass["shape"] as? [String: Any] ?? [:]
            let glassShape: NexaDevGlassShape
            if shapeValue["Circle"] != nil { glassShape = .circle }
            else if let radius = shapeValue["Rounded"] as? Double { glassShape = .rounded(radius) }
            else { glassShape = .capsule }
            styled = AnyView(styled.nexaDevGlass(
                tint: nexaDevColorExpression(glass["tint"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope),
                shape: glassShape
            ))
        }
        return styled
    }

    private func applyViewStyle(_ view: AnyView, style: [String: Any], frameAlignment: Alignment = .center, locals: [String: Any], scope: String) -> AnyView {
        let sized = applyViewSize(view, style: style, frameAlignment: frameAlignment, locals: locals, scope: scope)
        return applyViewSurfaceAndEffects(sized, style: style, locals: locals, scope: scope)
    }

    private func renderNode(
        _ rawNode: Any,
        locals: [String: Any],
        scope: String,
        identity: String,
        isFirstFormSection: Bool = false,
        isNativeMenuItem: Bool = false
    ) -> AnyView {
        let stableIdentity = store.stableNodeIdentity(for: rawNode, scope: scope, fallback: identity)
        return AnyView(NexaDevNodeRevisionView(revision: store.nodeRevisionObserver(for: stableIdentity)) {
            store.withNodeEvaluation(identity: stableIdentity, scope: scope) {
                renderNodeContent(
                    rawNode,
                    locals: locals,
                    scope: scope,
                    identity: stableIdentity,
                    isFirstFormSection: isFirstFormSection,
                    isNativeMenuItem: isNativeMenuItem
                )
                .environment(\.nexaDevNodeIdentity, stableIdentity)
            }
        })
    }

    private func renderToolbarItem(
        _ rawNode: Any,
        locals: [String: Any],
        scope: String,
        identity: String
    ) -> AnyView {
        AnyView(NexaDevToolbarRevisionView(revision: store.revisionObserver(for: scope)) {
            renderNode(rawNode, locals: locals, scope: scope, identity: identity)
                .environment(\.nexaInToolbar, true)
        })
    }

    private func renderNodeContent(
        _ rawNode: Any,
        locals: [String: Any],
        scope: String,
        identity: String,
        formContentPadding: EdgeInsets = .init(),
        formMargin: EdgeInsets = .init(),
        isFirstFormSection: Bool = false,
        isNativeMenuItem: Bool = false
    ) -> AnyView {
        let kind: String
        let fields: [String: Any]
        if let unitVariant = rawNode as? String {
            kind = unitVariant
            fields = [:]
        } else if let tagged = rawNode as? [String: Any], let (tag, payload) = tagged.first {
            kind = tag
            fields = payload as? [String: Any] ?? [:]
        } else {
            return AnyView(EmptyView())
        }
        switch kind {
        case NexaDevNodeKind.sharedTransition:
            guard let child = fields["child"] else { return AnyView(EmptyView()) }
            let rendered = renderNodeContent(
                child,
                locals: locals,
                scope: scope,
                identity: identity
            )
            if fields["source"] as? Bool == true, let key = nexaDevSharedAnchorKey(fields) {
                return AnyView(rendered.nexaSharedZoomAnchor(key: key))
            }
            return rendered
        case NexaDevNodeKind.viewInsets:
            func resolvedInsets(_ raw: Any?) -> EdgeInsets {
                let values = raw as? [String: Any] ?? [:]
                func value(_ edge: String) -> CGFloat {
                    max(0, nexaDevNumberExpression(values[edge], store: store, locals: locals, scope: scope) ?? 0)
                }
                return EdgeInsets(top: value("top"), leading: value("leading"), bottom: value("bottom"), trailing: value("trailing"))
            }
            let child = fields["child"] ?? NSNull()
            let padding = resolvedInsets(fields["padding"])
            let margin = resolvedInsets(fields["margin"])
            if let taggedChild = child as? [String: Any], taggedChild[NexaDevNodeKind.form] != nil {
                return renderNodeContent(
                    child,
                    locals: locals,
                    scope: scope,
                    identity: "\(identity)/form",
                    formContentPadding: padding,
                    formMargin: margin
                )
            }
            return AnyView(NexaViewInsetsPrimitive(
                padding: padding,
                margin: margin,
                scrollContent: (child as? [String: Any]).map { node in
                    node[NexaDevNodeKind.scrollView] != nil || node[NexaDevNodeKind.fastList] != nil || node[NexaDevNodeKind.keyboardAware] != nil || node[NexaDevNodeKind.refreshControl] != nil
                } ?? false,
                usesScrollMarginLayout: (child as? [String: Any])?[NexaDevNodeKind.scrollView] != nil
            ) {
                renderNode(child, locals: locals, scope: scope, identity: "\(identity)/insets")
            })
        case NexaDevNodeKind.safeAreaInset:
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
            return AnyView(NexaDevSafeAreaInsetPrimitive(
                edge: edge,
                accommodatesEndpoint: accommodatesEndpoint
            ) {
                NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            } attachedContent: {
                NexaDevNodeList(nodes: attached, module: module, store: store, parameters: locals, stateScope: "\(scope)/safe-area-inset")
            })
        case NexaDevNodeKind.scrollHeader:
            let plan = fields["plan"] as? [String: Any] ?? [:]
            let behavior: NexaAdaptiveHeaderBehavior = switch plan["behavior"] as? String {
            case "Collapse": .collapse
            case "HideOnScroll": .hideOnScroll
            default: .pinned
            }
            let collapsedHeight = nexaDevNumberExpression(plan["collapsed_height"], store: store, locals: locals, scope: scope) ?? 56
            let header = fields["header"] as? [Any] ?? []
            let children = fields["children"] as? [Any] ?? []
            return AnyView(NexaAdaptiveScrollHeaderPrimitive(
                behavior: behavior,
                collapsedHeight: collapsedHeight,
                header: {
                    NexaDevNodeList(nodes: header, module: module, store: store, parameters: locals, stateScope: "\(scope)/scroll-header")
                },
                content: {
                    NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
                }
            ))
        case NexaDevNodeKind.appearance:
            let mode = store.stringify(store.evaluate(fields["mode"] ?? "system", locals: locals, scope: scope))
            let children = fields["children"] as? [Any] ?? []
            let content = NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            let resolvedColorScheme: ColorScheme
            switch mode {
            case "dark": resolvedColorScheme = .dark
            case "light": resolvedColorScheme = .light
            default: resolvedColorScheme = colorScheme
            }
            return AnyView(content.environment(\.colorScheme, resolvedColorScheme))
        case NexaDevNodeKind.form:
            let children = fields["children"] as? [Any] ?? []
            let firstChildIsSection = (children.first as? [String: Any])?[NexaDevNodeKind.formSection] != nil
            let showDividers = fields["show_dividers"] as? Bool ?? true
            let background = nexaDevColorExpression(fields["background"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope)
            return AnyView(NexaFormPrimitive(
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
            })
        case NexaDevNodeKind.formSection:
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
            return AnyView(section)
        case NexaDevNodeKind.scrollView:
            let axis: Axis.Set = fields[NexaDevKeys.axis] as? String == "Horizontal" ? .horizontal : .vertical
            let children = fields["children"] as? [Any] ?? []
            let componentRef = fields["component_ref"].flatMap { value -> NexaScrollViewRef? in
                guard !(value is NSNull) else { return nil }
                return store.evaluate(value, locals: locals, scope: scope) as? NexaScrollViewRef
            }
            let content = NexaScrollContent {
                if axis == .horizontal {
                    NexaRowPrimitive(alignment: .center, spacing: 0) {
                        ForEach(children.indices, id: \.self) { index in
                            renderNode(children[index], locals: locals, scope: scope, identity: "\(identity)/children/\(index)")
                        }
                    }
                } else {
                    NexaColumnPrimitive(alignment: .leading, textAlignment: .leading, spacing: 0) {
                        ForEach(children.indices, id: \.self) { index in
                            renderNode(children[index], locals: locals, scope: scope, identity: "\(identity)/children/\(index)")
                        }
                    }
                }
            }
            var scrollView = AnyView(NexaScrollViewPrimitive(
                axis: axis,
                hideHorizontalScrollbar: fields[NexaDevKeys.hideHorizontalScrollbar] as? Bool ?? true,
                hideVerticalScrollbar: fields[NexaDevKeys.hideVerticalScrollbar] as? Bool ?? true,
                componentRef: componentRef
            ) { content })
            let style = fields[NexaDevKeys.style] as? [String: Any] ?? [:]
            scrollView = AnyView(scrollView.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading))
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
            if minWidth != nil || maxWidth != nil || minHeight != nil || maxHeight != nil {
                scrollView = AnyView(scrollView.frame(
                    minWidth: minWidth,
                    maxWidth: maxWidth,
                    minHeight: minHeight,
                    maxHeight: maxHeight,
                    alignment: .topLeading
                ))
            }
            let width = fixedSize(widthDimension, widthAxis: true)
            let height = fixedSize(heightDimension, widthAxis: false)
            if let width, let height {
                scrollView = AnyView(scrollView.frame(width: width, height: height, alignment: .topLeading))
            } else if let width {
                scrollView = AnyView(scrollView.frame(width: width, alignment: .topLeading))
            } else if let height {
                scrollView = AnyView(scrollView.frame(height: height, alignment: .topLeading))
            }
            func parentFraction(_ raw: NexaDevDimension?) -> CGFloat? {
                guard let raw, case .parentFraction(let value) = raw else { return nil }
                return value
            }
            let parentWidth = parentFraction(widthDimension)
            let parentHeight = parentFraction(heightDimension)
            let parentMinWidth = parentFraction(minWidthDimension)
            let parentMaxWidth = parentFraction(maxWidthDimension)
            let parentMinHeight = parentFraction(minHeightDimension)
            let parentMaxHeight = parentFraction(maxHeightDimension)
            if parentWidth != nil || parentHeight != nil || parentMinWidth != nil || parentMaxWidth != nil || parentMinHeight != nil || parentMaxHeight != nil {
                scrollView = AnyView(scrollView.modifier(NexaParentRelativeDimensionModifier(
                    width: parentWidth,
                    height: parentHeight,
                    minWidth: parentMinWidth,
                    maxWidth: parentMaxWidth,
                    minHeight: parentMinHeight,
                    maxHeight: parentMaxHeight
                )))
            }
            if maxHeight != nil { scrollView = AnyView(scrollView.clipped()) }
            return applyViewSurfaceAndEffects(scrollView, style: style, locals: locals, scope: scope)
        case NexaDevNodeKind.layout:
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
            var stackOverlayStart: Int?
            if fields[NexaDevLayoutProperty.kind] as? String == NexaDevLayoutKind.stack {
                var hasFastListBelow = false
                for index in contentChildren.indices {
                    if hasFastListBelow {
                        stackOverlayStart = index
                        break
                    }
                    var visitedComponents = Set<String>()
                    hasFastListBelow = nexaDevNodeContainsFastList(
                        contentChildren[index],
                        module: module,
                        visitedComponents: &visitedComponents
                    )
                }
            }
            let container: AnyView
            switch fields[NexaDevLayoutProperty.kind] as? String {
            case NexaDevLayoutKind.row:
                container = AnyView(NexaRowPrimitive(alignment: rowAlignment, spacing: nativeSpacing, horizontalArrangement: horizontalArrangement) {
                    ForEach(contentChildren.indices, id: \.self) { index in
                        let child = contentChildren[index]
                        let rendered = renderNode(child, locals: locals, scope: scope, identity: "\(identity)/children/\(index)")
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
                })
            case NexaDevLayoutKind.stack:
                container = AnyView(NexaStackPrimitive(alignment: stackAlignment) {
                    ForEach(0..<(stackOverlayStart ?? contentChildren.count), id: \.self) { index in
                        NexaStackLayer(order: index) {
                            renderNode(contentChildren[index], locals: locals, scope: scope, identity: "\(identity)/children/\(index)")
                        }
                    }
                })
            default:
                container = AnyView(NexaColumnPrimitive(alignment: columnAlignment, textAlignment: columnTextAlignment, spacing: nativeSpacing) { ForEach(contentChildren.indices, id: \.self) { index in renderNode(contentChildren[index], locals: locals, scope: scope, identity: "\(identity)/children/\(index)") } })
            }
            var styled = container
            if let marquee = style["marquee"] as? [String: Any] {
                let source = container
                    .environment(\.nexaDevContentSlot, contentSlot)
                    .environment(\.nexaDevNodeIdentity, nodeIdentity)
                styled = AnyView(NexaMarqueePrimitive(
                    horizontal: (fields[NexaDevLayoutProperty.kind] as? String) == NexaDevLayoutKind.row,
                    fillsCrossAxis: nexaDevDimension(style[(fields[NexaDevLayoutProperty.kind] as? String) == NexaDevLayoutKind.row ? "height" : "width"]) != nil,
                    speed: marquee["speed"] as? Double ?? 32,
                    gap: marquee["gap"] as? Double ?? 24,
                    delay: marquee["delay"] as? Double ?? 1,
                    edgeFade: marquee["edge_fade"] as? Double ?? 0,
                    playing: store.truthy(store.evaluate(marquee["playing"], locals: locals, scope: scope)),
                    revision: nexaDevMarqueeRevision(children, store: store, locals: locals, scope: scope)
                ) { source })
            }
            if let stackOverlayStart {
                // Keep Stack overlays anchored to the parent's full proposal.
                // Otherwise a UIKit-backed AutoGrid reports an intrinsic height
                // smaller than the screen and the tab bar is placed halfway up.
                styled = AnyView(styled.frame(maxWidth: .infinity, maxHeight: .infinity))
                for index in stackOverlayStart..<contentChildren.count {
                    styled = AnyView(styled.overlay(alignment: stackAlignment) {
                        NexaStackLayer(order: index) {
                            renderNode(contentChildren[index], locals: locals, scope: scope, identity: "\(identity)/children/\(index)")
                        }
                    })
                }
            }
            styled = applyViewStyle(styled, style: style, frameAlignment: frameAlignment, locals: locals, scope: scope)
            if !bottomSheetNodes.isEmpty {
                styled = AnyView(styled.background {
                    ZStack {
                        ForEach(bottomSheetNodes.indices, id: \.self) { index in
                            renderNode(bottomSheetNodes[index], locals: locals, scope: scope, identity: "\(identity)/background/\(index)")
                        }
                    }
                })
            }
            if !toolbarNodes.isEmpty {
                styled = AnyView(styled.toolbar {
                    ForEach(toolbarNodes.indices, id: \.self) { toolbarIndex in
                        let toolbar = toolbarNodes[toolbarIndex]
                        let placement: ToolbarItemPlacement = toolbar["placement"] as? String == "Leading"
                            ? .topBarLeading
                            : .topBarTrailing
                        let items = toolbar["children"] as? [Any] ?? []
                        ForEach(items.indices, id: \.self) { itemIndex in
                            ToolbarItem(placement: placement) {
                                renderToolbarItem(items[itemIndex], locals: locals, scope: scope, identity: "\(identity)/toolbar/\(toolbarIndex)/\(itemIndex)")
                            }
                        }
                    }
                })
            }
            return styled
        case NexaDevNodeKind.contentUnavailable:
            let title = store.stringify(store.evaluate(fields["title"] ?? "", locals: locals, scope: scope))
            let description: Text?
            if let rawDescription = fields["description"], !(rawDescription is NSNull) {
                let value = store.stringify(store.evaluate(rawDescription, locals: locals, scope: scope))
                description = Text(value)
            } else {
                description = nil
            }
            let icon = nexaDevIconSpec(fields["icon"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
                ?? NexaIconSpec(symbol: "questionmark")
            func color(_ name: String) -> Color? {
                guard let value = fields[name] as? [String: Any] else { return nil }
                if let dynamic = value["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                }
                return devColor(value, isDark: colorScheme == .dark)
            }
            return AnyView(NexaContentUnavailablePrimitive(
                title: Text(title),
                icon: icon,
                description: description,
                titleColor: color("title_color"),
                descriptionColor: color("description_color"),
                iconTint: color("icon_tint"),
                background: color("background")
            ))
        case NexaDevNodeKind.text:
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
            let resolvedFont: Font?
            if let fontFamily = style["font_family"] as? String {
                let faceWeight: String = switch style["font_weight"] as? String {
                case "Normal": "Normal"
                case "Medium": "Medium"
                case "Semibold": "Semibold"
                case "Bold": "Bold"
                default: style["font_style"] as? String == "Headline" ? "Semibold" : "Normal"
                }
                let faceName = nexaDevFontFaceName(fontFamily, weight: faceWeight)
                resolvedFont = Font.custom(faceName, size: lineHeightFontSize, relativeTo: textStyle ?? .body)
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
            let reveal = style["reveal"] as? [String: Any]
            let numberFlow = style["number_flow"] as? [String: Any]
            let styledText: AnyView
            if let numberFlow {
                let value = store.number(store.evaluate(fields["value"] ?? 0, locals: locals, scope: scope))
                styledText = AnyView(NexaNumberFlowPrimitive(
                    value: value,
                    format: numberFlow["format"] as? String ?? "Number",
                    currencyCode: numberFlow["currency_code"] as? String,
                    minimumFractionDigits: numberFlow["minimum_fraction_digits"] as? Int,
                    maximumFractionDigits: numberFlow["maximum_fraction_digits"] as? Int,
                    animation: nexaDevNumberFlowAnimation(numberFlow["animation"]),
                    fontSize: lineHeightFontSize,
                    style: nativeStyle
                ))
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
                styledText = AnyView(NexaTextRevealPrimitive(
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
                ))
            } else {
                styledText = AnyView(NexaTextPrimitive(text: Text(text), style: nativeStyle))
            }
            var styled = styledText
            if let padding = style["padding"] as? Double { styled = AnyView(styled.padding(padding)) }
            let effects = style["effects"] as? [String: Any] ?? [:]
            let scaleXValue = nexaDevNumberExpression(effects["scale"], store: store, locals: locals, scope: scope)
            let scaleYValue = nexaDevNumberExpression(effects["scale_y"], store: store, locals: locals, scope: scope)
            if scaleXValue != nil {
                styled = AnyView(styled.fixedSize(horizontal: true, vertical: false))
            }
            if let opacity = nexaDevNumberExpression(style["opacity"], store: store, locals: locals, scope: scope), opacity != 1 {
                styled = AnyView(styled.compositingGroup().opacity(min(1, max(0, Double(opacity)))))
            }
            if let scaleYValue {
                styled = AnyView(styled.scaleEffect(x: scaleXValue ?? 1, y: scaleYValue))
            } else if let scaleXValue {
                styled = AnyView(styled.scaleEffect(scaleXValue))
            }
            if let offsetY = nexaDevNumberExpression(effects["offset_y"], store: store, locals: locals, scope: scope) {
                styled = AnyView(styled.offset(y: offsetY))
            }
            if let rotation = nexaDevDoubleProperty(effects["rotation"], store: store, locals: locals, scope: scope) {
                styled = AnyView(styled.rotationEffect(.degrees(rotation)))
            }
            if let shadow = effects["shadow"] as? [String: Any],
               let radius = nexaDevNumberExpression(shadow["radius"], store: store, locals: locals, scope: scope),
               let color = nexaDevColorExpression(shadow["color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope) {
                styled = AnyView(styled.shadow(
                    color: color,
                    radius: radius,
                    x: nexaDevNumberExpression(shadow["x"], store: store, locals: locals, scope: scope) ?? 0,
                    y: nexaDevNumberExpression(shadow["y"], store: store, locals: locals, scope: scope) ?? 0
                ))
            }
            if let blur = nexaDevNumberExpression(effects["blur"], store: store, locals: locals, scope: scope) {
                styled = AnyView(styled.blur(radius: blur))
            }
            if let radius = effects["clip_rounded"] as? Double {
                styled = AnyView(styled.clipShape(RoundedRectangle(cornerRadius: radius)))
            }
            if let zIndex = nexaDevIntProperty(effects["z_index"], store: store, locals: locals, scope: scope) {
                styled = AnyView(styled.zIndex(Double(zIndex)))
            }
            if let glass = effects["glass"] as? [String: Any] {
                let shapeValue = glass["shape"] as? [String: Any] ?? [:]
                let glassShape: NexaDevGlassShape
                if shapeValue["Circle"] != nil { glassShape = .circle }
                else if let radius = shapeValue["Rounded"] as? Double { glassShape = .rounded(radius) }
                else { glassShape = .capsule }
                styled = AnyView(styled.nexaDevGlass(
                    tint: nexaDevColorExpression(glass["tint"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope),
                    shape: glassShape
                ))
            }
            return styled
        case NexaDevNodeKind.spacer:
            let widthDimension = nexaDevDimension(fields["width"], store: store, locals: locals, scope: scope)
            let heightDimension = nexaDevDimension(fields["height"], store: store, locals: locals, scope: scope)
            if widthDimension == nil && heightDimension == nil {
                return AnyView(Spacer(minLength: 0).layoutPriority(-1))
            }
            func fixedSize(_ dimension: NexaDevDimension?, widthAxis: Bool) -> CGFloat? {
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
            let width = fixedSize(widthDimension, widthAxis: true)
            let height = fixedSize(heightDimension, widthAxis: false)
            if let width, let height {
                return AnyView(Color.clear.frame(width: width, height: height))
            }
            var sizedSpacer = AnyView(Color.clear)
            if widthDimension == .fill { sizedSpacer = AnyView(sizedSpacer.frame(maxWidth: .infinity)) }
            if heightDimension == .fill { sizedSpacer = AnyView(sizedSpacer.frame(maxHeight: .infinity)) }
            if let width {
                sizedSpacer = AnyView(sizedSpacer.frame(width: width))
            } else if let height {
                sizedSpacer = AnyView(sizedSpacer.frame(height: height))
            }
            func parentFraction(_ dimension: NexaDevDimension?) -> CGFloat? {
                guard let dimension, case .parentFraction(let fraction) = dimension else { return nil }
                return fraction
            }
            let parentWidth = parentFraction(widthDimension)
            let parentHeight = parentFraction(heightDimension)
            if parentWidth != nil || parentHeight != nil {
                sizedSpacer = AnyView(sizedSpacer.modifier(NexaParentRelativeDimensionModifier(
                    width: parentWidth,
                    height: parentHeight,
                    minWidth: nil,
                    maxWidth: nil,
                    minHeight: nil,
                    maxHeight: nil
                )))
            }
            return sizedSpacer
        case NexaDevNodeKind.divider:
            let thickness = nexaDevNumberExpression(fields["thickness"], store: store, locals: locals, scope: scope) ?? 1
            guard thickness > 0 else { return AnyView(EmptyView()) }
            let color = nexaDevColorExpression(fields["color"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope)
            return AnyView(NexaDividerPrimitive(color: color ?? .gray, thickness: CGFloat(thickness)))
        case NexaDevNodeKind.shape:
            let shapeFields = fields[NexaDevShapeProperty.shape] as? [String: Any] ?? [:]
            let encodedShape = fields[NexaDevShapeProperty.shape] as? String
            func dimension(_ key: String, fallback: Double) -> CGFloat {
                guard let number = nexaDevDoubleProperty(fields[key], store: store, locals: locals, scope: scope) else {
                    return CGFloat(fallback)
                }
                return CGFloat(number.isFinite ? max(0, number) : max(0, fallback))
            }
            let width = dimension(NexaDevShapeProperty.width, fallback: 0)
            let height = dimension(NexaDevShapeProperty.height, fallback: 0)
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
            func renderShape<S: Shape>(_ shape: S) -> AnyView {
                let framed = shape.fill(fill).frame(width: width, height: height)
                let positioned = hasOffset
                    ? AnyView(framed.offset(x: offsetX, y: offsetY))
                    : AnyView(framed)
                guard let animation else { return positioned }
                return AnyView(positioned.animation(animation, value: CGSize(width: width, height: height)))
            }
            if shapeFields["Circle"] != nil || encodedShape == "Circle" {
                return renderShape(Circle())
            }
            if let radius = shapeFields["Rounded"] as? Double {
                return renderShape(RoundedRectangle(cornerRadius: CGFloat(radius)))
            }
            return renderShape(Capsule())
        case NexaDevNodeKind.canvas:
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
            return applyViewStyle(AnyView(canvas), style: style, locals: locals, scope: scope)
        case NexaDevNodeKind.content:
            guard let contentSlot else { return AnyView(EmptyView()) }
            return AnyView(NexaDevNodeList(
                nodes: contentSlot.nodes,
                module: module,
                store: store,
                parameters: contentSlot.parameters,
                stateScope: contentSlot.scope
            ))
        case NexaDevNodeKind.componentCall:
            let name = fields["name"] as? String ?? ""
            guard let component = (module["components"] as? [[String: Any]])?.first(where: {
                $0["name"] as? String == name
            }) else { return AnyView(EmptyView()) }
            var componentParameters: [String: Any] = [:]
            if let navId = locals["__nexa_navigation_stack_identity"] {
                componentParameters["__nexa_navigation_stack_identity"] = navId
            }
            if let entryId = locals["__nexa_navigation_entry_id"] {
                componentParameters["__nexa_navigation_entry_id"] = entryId
            }
            for argument in fields["arguments"] as? [[Any]] ?? [] where argument.count >= 2 {
                guard let parameter = argument[0] as? String else { continue }
                componentParameters[parameter] = store.evaluate(argument[1], locals: locals, scope: scope)
            }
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
            componentRef?.attach(scope: componentScope, parameters: componentParameters)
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
            return AnyView(content.onAppear {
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
            })
        case NexaDevNodeKind.nativeComponentCall:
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
            let content = AnyView(NexaDevNodeList(
                nodes: children,
                module: module,
                store: store,
                parameters: locals,
                stateScope: scope
            ))
            if let component = NexaDevPluginBridge.renderComponent(
                namespace: namespace,
                name: name,
                arguments: arguments,
                events: events,
                componentRef: componentRef,
                content: content
            ) {
                return component
            }
            NSLog("NexaDevRuntime: native component is unsupported: %@.%@", namespace, name)
            return AnyView(EmptyView())
        case NexaDevNodeKind.button:
            let label = store.stringify(store.evaluate(fields[NexaDevButtonProperty.label] ?? "", locals: locals, scope: scope))
            let actions = fields[NexaDevButtonProperty.actions] as? [Any] ?? []
            let disabled = nexaDevBoolProperty(fields[NexaDevButtonProperty.disabled], store: store, locals: locals, scope: scope) ?? false
            let loading = nexaDevBoolProperty(fields[NexaDevButtonProperty.loading], store: store, locals: locals, scope: scope) ?? false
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
            if isNativeMenuItem {
                return AnyView(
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
                )
            }
            return AnyView(NexaButtonPrimitive(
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
            ))
        case NexaDevNodeKind.pressable:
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
            let hitTarget: AnyView = AnyView(
                content.modifier(NexaPressableFrameModifier(fillMaxSize: fillMaxSize))
            )
            let hasDoubleTap = !doubleTapActions.isEmpty
            let hasLongPress = !longPressActions.isEmpty
            let longPressMinimumDuration: Double
            if hasLongPress {
                let durationMs = nexaDevIntProperty(fields[NexaDevKeys.longPressDurationMs], store: store, locals: locals, scope: scope) ?? 500
                longPressMinimumDuration = Double(max(1, durationMs)) / 1000.0
            } else {
                longPressMinimumDuration = 0
            }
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
            let gesturePressable: AnyView
            if hasLongPress && hasDoubleTap {
                let gesture = LongPressGesture(minimumDuration: longPressMinimumDuration)
                    .onEnded { _ in performLongPress() }
                    .exclusively(before:
                        TapGesture(count: 2).onEnded { performDoubleTap() }
                            .exclusively(before: TapGesture(count: 1).onEnded { performTap() })
                    )
                gesturePressable = AnyView(hitTarget.highPriorityGesture(gesture))
            } else if hasLongPress {
                let gesture = LongPressGesture(minimumDuration: longPressMinimumDuration)
                    .onEnded { _ in performLongPress() }
                    .exclusively(before: TapGesture(count: 1).onEnded { performTap() })
                gesturePressable = AnyView(hitTarget.highPriorityGesture(gesture))
            } else if hasDoubleTap {
                let gesture = TapGesture(count: 2)
                    .onEnded { performDoubleTap() }
                    .exclusively(before: TapGesture(count: 1).onEnded { performTap() })
                gesturePressable = AnyView(hitTarget.highPriorityGesture(gesture))
            } else if !actions.isEmpty {
                gesturePressable = AnyView(hitTarget.overlay {
                    GeometryReader { geometry in
                        Color.clear
                            .contentShape(.interaction, Rectangle())
                            .gesture(SpatialTapGesture(coordinateSpace: .local).onEnded { value in
                                guard CGRect(origin: .zero, size: geometry.size).contains(value.location) else { return }
                                performTap()
                            })
                    }
                })
            } else {
                gesturePressable = hitTarget
            }
            if !contextMenu.isEmpty && !hasDoubleTap && !hasLongPress && dragParameters.isEmpty && pinchParameter == nil && pointerParameters.isEmpty {
                return AnyView(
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
                )
            }
            let pressable = AnyView(gesturePressable
                .accessibilityAction(.default) { performTap() }
                .accessibilityAddTraits(.isButton)
                .disabled(disabled)
                .opacity(disabled ? 0.5 : 1.0)
                .contentShape(.interaction, Rectangle()))
            let pressableWithMenu: AnyView
            if contextMenu.isEmpty {
                pressableWithMenu = pressable
            } else {
                pressableWithMenu = AnyView(pressable.contextMenu {
                    NexaDevNodeList(
                        nodes: contextMenu,
                        module: module,
                        store: store,
                        parameters: locals,
                        stateScope: scope,
                        rendersNativeMenuItems: true
                    )
                })
            }
            var currentView = pressableWithMenu
            if dragParameters.count == 4 || pinchParameter != nil {
                var dragLocals = locals
                var pinchLocals = locals
                currentView = AnyView(NexaDevDragGestureView(
                    enabled: !disabled,
                    content: currentView,
                    onDrag: dragParameters.count == 4 ? { translationX, translationY, velocityX, velocityY in
                        dragLocals[dragParameters[0]] = translationX
                        dragLocals[dragParameters[1]] = translationY
                        dragLocals[dragParameters[2]] = velocityX
                        dragLocals[dragParameters[3]] = velocityY
                        store.perform(dragActions, scope: scope, locals: dragLocals)
                    } : nil,
                    onPinch: pinchParameter.map { parameter in
                        { scaleFactor in
                            pinchLocals[parameter] = scaleFactor
                            store.perform(pinchActions, scope: scope, locals: pinchLocals)
                        }
                    }
                ))
            }
            if pointerParameters.count == 5 {
                var pointerLocals = locals
                currentView = AnyView(NexaDevPointerGestureView(
                    enabled: !disabled,
                    onPointer: { phase, x, y, startX, startY in
                        pointerLocals[pointerParameters[0]] = phase
                        pointerLocals[pointerParameters[1]] = x
                        pointerLocals[pointerParameters[2]] = y
                        pointerLocals[pointerParameters[3]] = startX
                        pointerLocals[pointerParameters[4]] = startY
                        store.perform(pointerActions, scope: scope, locals: pointerLocals)
                    },
                    content: currentView
                ))
            }
            return currentView
        case NexaDevNodeKind.textInput:
            let name = fields["state"] as? String ?? ""
            let sourcePlaceholder = fields["placeholder"] as? String ?? ""
            let placeholder = store.localizedText(key: sourcePlaceholder, fallback: sourcePlaceholder)
            let maxLength = nexaDevIntProperty(fields["max_length"], store: store, locals: locals, scope: scope)
            let onChange = fields["on_change"] as? [String: Any]
            let onFocus = fields["on_focus"] as? [Any]
            let initialFocus = store.evaluate(fields["focused"], locals: locals, scope: scope) as? Bool ?? false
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
            return AnyView(NexaTextInputPrimitive(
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
                minLines: fields["min_lines"] as? Int,
                maxLines: fields["max_lines"] as? Int,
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
            ))
        case NexaDevNodeKind.fastList:
            guard let plan = fields["plan"] as? [String: Any],
                  let countPlan = plan["Count"] as? [String: Any]
                    ?? plan["Items"] as? [String: Any]
                    ?? plan["Sections"] as? [String: Any],
                  let options = countPlan["common"] as? [String: Any] else {
                return AnyView(Text("FastList source could not be evaluated."))
            }
            let countSource = plan["Count"] as? [String: Any]
            let itemSource = plan["Items"] as? [String: Any]
            let sectionSource = plan["Sections"] as? [String: Any]
            let countExpression = countSource?["count"]
            let itemExpression = itemSource?["collection"]
            let sourceItems: [Any]?
            if let itemExpression {
                sourceItems = store.evaluate(itemExpression, locals: locals, scope: scope) as? [Any] ?? []
            } else {
                sourceItems = nil
            }
            let sectionExpression = sectionSource?["collection"]
            let sourceSections: [[Any]]?
            if let sectionExpression {
                sourceSections = store.evaluate(sectionExpression, locals: locals, scope: scope) as? [[Any]] ?? []
            } else {
                sourceSections = nil
            }
            guard countExpression != nil || sourceItems != nil || sourceSections != nil else {
                return AnyView(Text("FastList source could not be evaluated."))
            }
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
            let axis: NexaDevFastListAxis
            if options["axis"] as? String == "Horizontal" {
                axis = .horizontal
            } else if let grid = (options["axis"] as? [String: Any])?["Grid"] as? [String: Any],
                      let columns = grid["columns"] as? Int {
                axis = .grid(max(1, columns))
            } else if let grid = (options["axis"] as? [String: Any])?["AutoGrid"] as? [String: Any],
                      let minCellWidth = grid["min_cell_width"] as? Int {
                axis = .adaptiveGrid(max(1, minCellWidth))
            } else if let masonry = (options["axis"] as? [String: Any])?["Masonry"] as? [String: Any],
                      let columns = masonry["columns"] as? Int {
                axis = .masonry(max(1, columns))
            } else {
                axis = .vertical
            }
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
            let stickyHeader: AnyView? = stickyHeaderNodes.map { nodes in
                AnyView(NexaDevNodeList(nodes: nodes, module: module, store: store, parameters: locals, stateScope: scope)
                    .environment(\.nexaDevNodeIdentity, "\(identity)/sticky-header"))
            }
            let sectionHeaderNodes = options["section_header"] as? [Any]
            let sectionHeader: ((Int) -> AnyView)? = sectionHeaderNodes.map { nodes in
                { sectionIndex in
                    var headerLocals = locals
                    headerLocals[sectionName] = sectionIndex
                    if let sourceSections, sourceSections.indices.contains(sectionIndex) {
                        headerLocals["sectionItems"] = sourceSections[sectionIndex]
                    }
                    return AnyView(NexaDevNodeList(
                        nodes: nodes,
                        module: module,
                        store: store,
                        parameters: headerLocals,
                        stateScope: scope
                    )
                    .environment(\.nexaDevNodeIdentity, "\(identity)/section-header/\(sectionIndex)"))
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
            return AnyView(NexaDevFastList(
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
                    return AnyView(NexaDevNodeList(
                        nodes: children,
                        module: module,
                        store: store,
                            parameters: rowLocals,
                        stateScope: scope
                    ).environment(\.nexaDevNodeIdentity, "\(identity)/row/\(index)"))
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
            })
        case NexaDevNodeKind.switchNode:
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
            return AnyView(NexaSwitchPrimitive(label: Text(label), isOn: Binding(
                get: { store.truthy(store.value(name, scope: scope)) },
                set: { store.setValue(name, value: $0, scope: scope) }
            ), onChange: onChange))
        case NexaDevNodeKind.slider:
            let name = fields["state"] as? String ?? ""
            let min = nexaDevDoubleProperty(fields["min"], store: store, locals: locals, scope: scope) ?? 0
            let max = nexaDevDoubleProperty(fields["max"], store: store, locals: locals, scope: scope) ?? 1
            let step = nexaDevDoubleProperty(fields["step"], store: store, locals: locals, scope: scope) ?? 0.0
            let showStepIndicators = nexaDevBoolProperty(fields["show_step_indicators"], store: store, locals: locals, scope: scope) ?? true
            func color(_ key: String) -> Color? {
                guard let value = fields[key] as? [String: Any] else { return nil }
                if let dynamic = value["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                }
                return devColor(value, isDark: colorScheme == .dark)
            }
            let onChange = fields["on_change"] as? [String: Any]
            let onEditingChanged = fields["on_editing_changed"] as? [String: Any]
            return AnyView(NexaSliderPrimitive(value: Binding(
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
                }))
        case NexaDevNodeKind.progressBar:
            let progress = nexaDevDoubleProperty(fields["progress"], store: store, locals: locals, scope: scope)
            let style = fields[NexaDevKeys.style] as? [String: Any] ?? [:]
            func color(_ key: String) -> Color? {
                guard let value = style[key] as? [String: Any] else { return nil }
                if let dynamic = value["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                }
                return devColor(value, isDark: colorScheme == .dark)
            }
            return AnyView(NexaProgressBarPrimitive(
                progress: progress,
                tint: color("tint"),
                trackColor: color("track_color"),
                thickness: nexaDevNumberExpression(style["thickness"], store: store, locals: locals, scope: scope).map { max($0, 0) },
                cornerRadius: nexaDevNumberExpression(style["corner_radius"], store: store, locals: locals, scope: scope).map { max($0, 0) }
            ))
        case NexaDevNodeKind.progressRing:
            let progress = nexaDevDoubleProperty(fields["progress"], store: store, locals: locals, scope: scope)
            let style = fields[NexaDevKeys.style] as? [String: Any] ?? [:]
            func color(_ key: String) -> Color? {
                guard let value = style[key] as? [String: Any] else { return nil }
                if let dynamic = value["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                }
                return devColor(value, isDark: colorScheme == .dark)
            }
            return AnyView(NexaProgressRingPrimitive(
                progress: progress,
                tint: color("tint"),
                trackColor: color("track_color"),
                size: nexaDevNumberExpression(style["size"], store: store, locals: locals, scope: scope).map { max($0, 0) },
                thickness: nexaDevNumberExpression(style["thickness"], store: store, locals: locals, scope: scope).map { max($0, 0) }
            ))
        case NexaDevNodeKind.segmentedControl:
            let name = fields["state"] as? String ?? ""
            let items = store.evaluate(fields["items"] ?? NSNull(), locals: locals, scope: scope) as? [String] ?? []
            func color(_ key: String) -> Color? {
                guard let value = fields[key] as? [String: Any] else { return nil }
                if let dynamic = value["Dynamic"] {
                    return devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                }
                return devColor(value, isDark: colorScheme == .dark)
            }
            let fontSize = nexaDevNumberExpression(fields["font_size"], store: store, locals: locals, scope: scope)
            let fontWeight: Font.Weight?
            switch fields["font_weight"] as? String {
            case "Normal": fontWeight = .regular
            case "Medium": fontWeight = .medium
            case "Semibold": fontWeight = .semibold
            case "Bold": fontWeight = .bold
            default: fontWeight = nil
            }
            return AnyView(NexaSegmentedControlPrimitive(items: items, selection: Binding(
                get: { store.value(name, scope: scope) as? String ?? "" },
                set: { store.setValue(name, value: $0, scope: scope) }
            ), animation: nexaDevAnimation(fields["animation"]), tint: color("tint"), background: color("background"), textColor: color("text_color"), selectedTextColor: color("selected_text_color"), fontSize: fontSize, fontWeight: fontWeight, height: nexaDevNumberExpression(fields["height"], store: store, locals: locals, scope: scope), cornerRadius: nexaDevNumberExpression(fields["corner_radius"], store: store, locals: locals, scope: scope), borderColor: color("border_color"), borderWidth: nexaDevNumberExpression(fields["border_width"], store: store, locals: locals, scope: scope)))
        case NexaDevNodeKind.picker:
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
            return AnyView(NexaPickerPrimitive(selection: Binding(
                get: { store.value(name, scope: scope) as? String ?? "" },
                set: { store.setValue(name, value: $0, scope: scope) }
            ), items: items, itemIcons: itemIcons, icon: icon, tint: tint, hasLabel: label != nil) {
                if let label {
                    Text(label)
                } else {
                    EmptyView()
                }
            })
        case NexaDevNodeKind.pickerDate:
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
            func color(_ key: String) -> Color? {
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
            return AnyView(NexaDatePickerPrimitive(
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
            ))
        case NexaDevNodeKind.icon:
            let icon = nexaDevIconSpec(fields["icon"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
                ?? NexaIconSpec(symbol: "questionmark")
            return AnyView(NexaIconView(icon: icon, description: nil, size: nil))
        case NexaDevNodeKind.systemIcon:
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
            return AnyView(NexaIconView(icon: icon, description: description, size: size, tint: tint))
        case NexaDevNodeKind.fontIcon:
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
            return AnyView(NexaFontIconPrimitive(
                glyph: glyph,
                fontFamily: family,
                description: description,
                size: size,
                tint: tint,
                layers: nexaDevIconLayers(fields["layers"]),
                layerColors: nexaDevIconLayerColors(fields["layer_colors"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
            ))
        case NexaDevNodeKind.linearGradient:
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
            return AnyView(NexaLinearGradientPrimitive(colors: [start, end], startPoint: points.0, endPoint: points.1, height: height))
        case NexaDevNodeKind.image:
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
            var rendered: AnyView
            if let asset = source["Asset"] as? String {
                rendered = AnyView(NexaAssetImagePrimitive(
                    name: asset,
                    description: description,
                    scale: fit,
                    autoReplay: autoReplay,
                    fitHeight: fitHeight
                ))
            } else if let expression = source["RemoteUrl"] ?? source["LocalFile"] {
                let allowsFile = source["LocalFile"] != nil
                let urlText = store.stringify(store.evaluate(expression, locals: locals, scope: scope))
                rendered = AnyView(NexaRemoteImagePrimitive(
                    url: urlText,
                    scale: fit,
                    placeholder: allowsFile ? nil : placeholder,
                    showLoadingIndicator: showLoadingIndicator,
                    autoReplay: autoReplay,
                    allowsFile: allowsFile,
                    description: description,
                    fitHeight: fitHeight
                ))
            } else {
                rendered = AnyView(NexaImagePlaceholderPrimitive(
                    name: placeholder ?? "",
                    scale: fit,
                    autoReplay: autoReplay
                ))
            }
            let hasHeightBound = nexaDevDimension(style["height"], store: store, locals: locals, scope: scope) != nil
                || nexaDevDimension(style["max_height"], store: store, locals: locals, scope: scope) != nil
            if fit == .fill && hasHeightBound {
                var sizeStyle = style
                if nexaDevDimension(sizeStyle["width"], store: store, locals: locals, scope: scope) == nil
                    && nexaDevDimension(sizeStyle["max_width"], store: store, locals: locals, scope: scope) == nil {
                    sizeStyle["width"] = "Fill"
                }
                if nexaDevDimension(sizeStyle["height"], store: store, locals: locals, scope: scope) == nil {
                    sizeStyle["height"] = sizeStyle["max_height"]
                }
                let sizedBase = applyViewSize(AnyView(Color.clear), style: sizeStyle, locals: locals, scope: scope)
                rendered = AnyView(sizedBase.overlay(rendered).clipped().contentShape(Rectangle()))
                rendered = applyViewSurfaceAndEffects(rendered, style: style, locals: locals, scope: scope)
            } else {
                if fit == .fill
                    && nexaDevDimension(style["width"], store: store, locals: locals, scope: scope) == nil
                    && nexaDevDimension(style["max_width"], store: store, locals: locals, scope: scope) == nil {
                    rendered = AnyView(rendered.frame(maxWidth: .infinity).clipped())
                }
                rendered = applyViewStyle(rendered, style: style, frameAlignment: .center, locals: locals, scope: scope)
            }
            return rendered
        case NexaDevNodeKind.refreshControl:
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
                return AnyView(content)
            }
            return AnyView(content.refreshable {
                store.perform(actions, scope: scope, locals: locals)
                while store.truthy(store.value(state, scope: scope)) {
                    try? await Task.sleep(nanoseconds: 100_000_000)
                }
            })
        case NexaDevNodeKind.forEach:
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
            return AnyView(ForEach(values.indices, id: \.self) { position in
                let rowLocals = {
                    var itemLocals = locals
                    itemLocals[itemName] = values[position]
                    itemLocals[indexName] = Int32(position)
                    return itemLocals
                }()
                Group {
                    ForEach(children.indices, id: \.self) { childIndex in
                        self.renderNode(
                            children[childIndex],
                            locals: rowLocals,
                            scope: scope,
                            identity: "\(identity)/items/\(position)/\(childIndex)"
                        )
                    }
                }
            })
        case NexaDevNodeKind.selectionScope:
            let binding = fields[NexaDevKeys.selectionBinding] as? String ?? ""
            let selectorValue = store.evaluate(
                fields[NexaDevKeys.selectionSelector] ?? NSNull(),
                locals: locals,
                scope: scope,
                programKey: nexaDevProgramCacheKey(identity, "selection.selector")
            )
            var scopedLocals = locals
            if !binding.isEmpty {
                scopedLocals[binding] = selectorValue
            }
            let children = fields[NexaDevKeys.children] as? [Any] ?? []
            return AnyView(NexaDevNodeList(
                nodes: children,
                module: module,
                store: store,
                parameters: scopedLocals,
                stateScope: scope
            ).transition(.identity))
        case NexaDevNodeKind.ifNode:
            let condition = fields["condition"].map { store.truthy(store.evaluate($0, locals: locals, scope: scope)) } ?? false
            let stateName = nexaDevTransitionStateName(fields["condition"])
            let renderContent: (Bool, [String: Any]) -> AnyView = { target, targetLocals in
                let children = target
                    ? fields["then_body"] as? [Any] ?? []
                    : fields["else_body"] as? [Any] ?? []
                return AnyView(NexaDevNodeList(
                    nodes: children,
                    module: module,
                    store: store,
                    parameters: targetLocals,
                    stateScope: scope
                ))
            }
            guard let transition = nexaDevTransition(fields["transition"]) else {
                let rendered = renderContent(condition, locals)
                return AnyView(rendered.transition(.identity))
            }
            let animation = nexaDevAnimation(fields["transition_animation"]) ?? .default
            guard stateName != nil else {
                let rendered = renderContent(condition, locals)
                return AnyView(rendered.transition(transition).animation(animation, value: condition))
            }
            return AnyView(NexaDevAnimatedWhen(
                value: condition,
                animation: animation,
                transition: transition
            ) { target in
                let targetLocals = nexaDevTransitionLocals(locals, stateName: stateName, target: target)
                return renderContent(target, targetLocals)
            })
        case NexaDevNodeKind.whenNode:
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
            let renderContent: (String, [String: Any]) -> AnyView = { target, targetLocals in
                let selectedChildren: [Any]
                if let staticCaseBodies {
                    selectedChildren = staticCaseBodies[target] ?? fields["else_body"] as? [Any] ?? []
                } else {
                    let matchingCase = cases.first { item in
                        store.stringify(store.evaluate(item["value"] ?? NSNull(), locals: targetLocals, scope: scope)) == target
                    }
                    selectedChildren = matchingCase?["body"] as? [Any] ?? fields["else_body"] as? [Any] ?? []
                }
                return AnyView(NexaDevNodeList(
                    nodes: selectedChildren,
                    module: module,
                    store: store,
                    parameters: targetLocals,
                    stateScope: scope
                ))
            }
            guard let transition = nexaDevTransition(fields["transition"]) else {
                let rendered = renderContent(value, locals)
                return AnyView(rendered.transition(.identity))
            }
            let animation = nexaDevAnimation(fields["transition_animation"]) ?? .default
            guard let stableValue = rawValue as? AnyHashable, stateName != nil else {
                let rendered = renderContent(value, locals)
                return AnyView(rendered.transition(transition).animation(animation, value: value))
            }
            return AnyView(NexaDevAnimatedWhen(
                value: stableValue,
                animation: animation,
                transition: transition
            ) { target in
                let targetValue = target.base
                let targetLocals = nexaDevTransitionLocals(locals, stateName: stateName, target: targetValue)
                return renderContent(store.stringify(targetValue), targetLocals)
            })
        case NexaDevNodeKind.link:
            let urlText = store.stringify(store.evaluate(fields["url"] ?? "", locals: locals, scope: scope))
            let children = fields["children"] as? [Any] ?? []
            return AnyView(NexaLinkPrimitive(destination: URL(string: urlText)) {
                NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            })
        case NexaDevNodeKind.accessibility:
            let label = store.stringify(store.evaluate(fields["label"] ?? "", locals: locals, scope: scope))
            let hint = fields["hint"].flatMap { $0 is NSNull ? nil : store.stringify(store.evaluate($0, locals: locals, scope: scope)) }
            let value = fields["value"].flatMap { $0 is NSNull ? nil : store.stringify(store.evaluate($0, locals: locals, scope: scope)) }
            let children = fields["children"] as? [Any] ?? []
            let omitLabel = children.count == 1
                && ((children.first as? [String: Any])?[NexaDevNodeKind.image] as? [String: Any])?["description"] as? String == label
            return AnyView(NexaAccessibilityPrimitive(
                label: Text(label),
                hint: hint.map { Text($0) },
                value: value.map { Text($0) },
                role: fields["role"] as? String ?? "None",
                omitLabel: omitLabel
            ) {
                NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            })
        case NexaDevNodeKind.keyboardAware:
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
            return AnyView(NexaKeyboardAwarePrimitive(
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
            })
        case NexaDevNodeKind.appBottomBar:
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
            let tabContent: (Int) -> AnyView = { index in
                let tab = tabs[index]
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
                let tabContent: AnyView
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
                    tabContent = AnyView(VStack(spacing: 0) {
                        renderNode(searchInput, locals: locals, scope: scope, identity: "\(identity)/search")
                            .padding(.horizontal, 16)
                        content
                    })
                } else {
                    tabContent = AnyView(content)
                }
                // AOT tab helpers fill the native TabView page and pin Nexa
                // content to its top-leading corner. Keep the dynamic renderer's
                // proposal identical so tab contents align the same on both hosts.
                return AnyView(tabContent.frame(
                    maxWidth: .infinity,
                    maxHeight: .infinity,
                    alignment: .topLeading
                ).environment(\.nexaEdgeToEdgeRoot, navTitle == nil ? isEdgeToEdgeRoot : false))
            }
            var tabView: AnyView
            if customBar != nil {
                tabView = AnyView(TabView(selection: selection) {
                    ForEach(tabs.indices, id: \.self) { index in
                        tabContent(index)
                            .background(NexaCustomTabBarAttachmentPrimitive().frame(width: 0, height: 0))
                            .modifier(NexaCustomTabBarVisibilityPrimitive())
                            .tag(tabs[index]["index"] as? Int ?? index)
                    }
                }.modifier(NexaAppBottomBarPrimitive(
                    tint: tint,
                    adaptiveStyle: false,
                    activatesSearchTab: false,
                    minimizeOnScroll: minimizeOnScroll
                )))
            } else if #available(iOS 18.0, *) {
                tabView = AnyView(TabView(selection: selection) {
                    ForEach(0..<tabs.count, id: \.self) { index in
                        let tab = tabs[index]
                        let icon = nexaDevIconSpec(tab["icon"], store: store, locals: locals, scope: scope, isDark: colorScheme == .dark)
                        let title = tabTitle(tab)
                        let tag = tab["index"] as? Int ?? index
                        let badge = nexaDevTabBadge(tab, store: store, locals: locals, scope: scope)
                        if let icon {
                            if tab["role"] as? String == "search" {
                                if badge.isEmpty {
                                    Tab(value: tag, role: .search) { tabContent(index) } label: {
                                        NexaTabLabelPrimitive(title: Text(title), icon: icon)
                                    }
                                } else {
                                    Tab(value: tag, role: .search) { tabContent(index) } label: {
                                        NexaTabLabelPrimitive(title: Text(title), icon: icon)
                                    }
                                        .badge(badge)
                                }
                            } else {
                                if badge.isEmpty {
                                    Tab(value: tag) { tabContent(index) } label: {
                                        NexaTabLabelPrimitive(title: Text(title), icon: icon)
                                    }
                                } else {
                                    Tab(value: tag) { tabContent(index) } label: {
                                        NexaTabLabelPrimitive(title: Text(title), icon: icon)
                                    }
                                        .badge(badge)
                                }
                            }
                        } else {
                            if badge.isEmpty {
                                Tab(value: tag) { tabContent(index) } label: { Text(title) }
                            } else {
                                Tab(value: tag) { tabContent(index) } label: { Text(title) }
                                    .badge(badge)
                            }
                        }
                    }
                }.modifier(NexaAppBottomBarPrimitive(
                    tint: tint,
                    adaptiveStyle: customBar == nil,
                    activatesSearchTab: tabs.contains { $0["role"] as? String == "search" },
                    minimizeOnScroll: minimizeOnScroll
                )))
            } else {
                tabView = AnyView(TabView(selection: selection) {
                    ForEach(tabs.indices, id: \.self) { index in
                        let tab = tabs[index]
                        let tabItem = tabContent(index)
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
                )))
            }
            tabView = AnyView(tabView.onReceive(NotificationCenter.default.publisher(for: NSNotification.Name("NexaSelectTab"))) { note in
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
            })
            tabView = AnyView(
                tabView
                    .environment(\.nexaDevHideTabBarWhenPushed, hideWhenPushed)
                    .environment(\.nexaDevCustomTabBarPresent, customBar != nil)
                    .environment(\.nexaDevTabReselectToRoot, reselectToRoot)
            )
            if let customBar {
                tabView = AnyView(tabView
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
                    .ignoresSafeArea(.container, edges: .bottom))
            }
            let titledTabs = tabs.filter {
                $0["navigation_title"] is [String: Any] || !nexaDevTabToolbars($0).isEmpty
            }
            let activeToolbars = tabs.indices.first { tabIndex in
                let tab = tabs[tabIndex]
                let tag = tab["index"] as? Int ?? tabIndex
                return selectedTab == tag
            }.map { tabToolbars[$0] } ?? []
            if !titledTabs.isEmpty || !activeToolbars.isEmpty {
                let activeTab = tabs.first(where: { ($0["index"] as? Int) == selectedTab })
                let activeNavTitle = activeTab?["navigation_title"] as? [String: Any]
                let activeTitle = activeNavTitle?["title"].map { store.stringify(store.evaluate($0, locals: locals, scope: scope)) } ?? ""
                let inline = (activeNavTitle?["mode"] as? String) != "Large"
                tabView = AnyView(
                    tabView
                        .navigationTitle(activeTitle)
                        .modifier(NexaNavigationTitleDisplayModeModifier(inline: inline))
                        .toolbar {
                            if activeToolbars.contains(where: { $0["placement"] as? String == "Leading" }) {
                                ToolbarItemGroup(placement: .topBarLeading) {
                                    ForEach(activeToolbars.indices, id: \.self) { toolbarIndex in
                                        let toolbar = activeToolbars[toolbarIndex]
                                        if toolbar["placement"] as? String == "Leading" {
                                            let children = toolbar["children"] as? [Any] ?? []
                                            ForEach(children.indices, id: \.self) { itemIndex in
                                                renderToolbarItem(children[itemIndex], locals: locals, scope: scope, identity: "\(identity)/toolbar/\(toolbarIndex)/leading/\(itemIndex)")
                                            }
                                        }
                                    }
                                }
                            }
                            if activeToolbars.contains(where: { $0["placement"] as? String == "Trailing" }) {
                                ToolbarItemGroup(placement: .topBarTrailing) {
                                    ForEach(activeToolbars.indices, id: \.self) { toolbarIndex in
                                        let toolbar = activeToolbars[toolbarIndex]
                                        if toolbar["placement"] as? String == "Trailing" {
                                            let children = toolbar["children"] as? [Any] ?? []
                                            ForEach(children.indices, id: \.self) { itemIndex in
                                                renderToolbarItem(children[itemIndex], locals: locals, scope: scope, identity: "\(identity)/toolbar/\(toolbarIndex)/trailing/\(itemIndex)")
                                            }
                                        }
                                    }
                                }
                            }
                        }
                )
            }
            return AnyView(
                tabView.environment(\.nexaDevSelectedTabIndex, Int32(selectedTab))
            )
        case NexaDevNodeKind.pagePager:
            let state = fields["state"] as? String ?? ""
            let progressState = fields["progress"] as? String
            let showIndicator = fields["show_indicator"] as? Bool ?? true
            let pages = fields["pages"] as? [[Any]] ?? []
            return AnyView(NexaDevPagePagerView(
                state: state,
                progressState: progressState,
                showIndicator: showIndicator,
                pages: pages,
                module: module,
                store: store,
                locals: locals,
                scope: scope,
                identity: identity
            ))
        case NexaDevNodeKind.toolbar:
            let children = fields["children"] as? [Any] ?? []
            let placement: ToolbarItemPlacement = fields["placement"] as? String == "Leading" ? .topBarLeading : .topBarTrailing
            return AnyView(EmptyView().toolbar {
                ToolbarItemGroup(placement: placement) {
                    ForEach(children.indices, id: \.self) { index in
                        renderToolbarItem(children[index], locals: locals, scope: scope, identity: "\(identity)/children/\(index)")
                    }
                }
            })
        case NexaDevNodeKind.bottomSheet:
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
            let backgroundColor: Color?
            if let value = fields["background_color"] as? [String: Any] {
                if let dynamic = value["Dynamic"] {
                    backgroundColor = devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                } else {
                    backgroundColor = devColor(value, isDark: colorScheme == .dark)
                }
            } else {
                backgroundColor = nil
            }
            let scrimColor: Color?
            if let value = fields["scrim_color"] as? [String: Any] {
                if let dynamic = value["Dynamic"] {
                    scrimColor = devHexColor(store.stringify(store.evaluate(dynamic, locals: locals, scope: scope)))
                } else {
                    scrimColor = devColor(value, isDark: colorScheme == .dark)
                }
            } else {
                scrimColor = nil
            }
            let isPresentedState = fields["is_presented"] as? String
            let externalPresented: Binding<Bool>? = isPresentedState.flatMap { stateName in
                guard !stateName.isEmpty else { return nil }
                return Binding(
                    get: { store.truthy(store.value(stateName, scope: scope)) },
                    set: { store.setValue(stateName, value: $0, scope: scope) }
                )
            }
            return AnyView(NexaBottomSheetPrimitive(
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
            })
        case NexaDevNodeKind.dialog:
            let state = fields["state"] as? String ?? ""
            let title = store.stringify(store.evaluate(fields["title"] ?? NSNull(), locals: locals, scope: scope))
            let message = store.stringify(store.evaluate(fields["message"] ?? NSNull(), locals: locals, scope: scope))
            let children = fields["children"] as? [Any] ?? []
            return AnyView(NexaAlertDialogPrimitive(isPresented: Binding(
                get: { store.truthy(store.value(state, scope: scope)) },
                set: { store.setValue(state, value: $0, scope: scope) }
            ), title: Text(title), message: message.isEmpty ? nil : Text(message)) {
                NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            })
        case NexaDevNodeKind.confirmationDialog:
            let state = fields["state"] as? String ?? ""
            let title = store.stringify(store.evaluate(fields["title"] ?? NSNull(), locals: locals, scope: scope))
            let children = fields["children"] as? [Any] ?? []
            return AnyView(NexaConfirmationDialogPrimitive(isPresented: Binding(
                get: { store.truthy(store.value(state, scope: scope)) },
                set: { store.setValue(state, value: $0, scope: scope) }
            ), title: Text(title)) {
                NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
            })
        case NexaDevNodeKind.navigationStack:
            return navigationStack(fields, locals: locals, scope: scope, identity: identity)
        case NexaDevNodeKind.navigationSplitView:
            let sidebar = fields["sidebar"] as? [Any] ?? []
            let detail = fields["detail"] as? [Any] ?? []
            let visibleState = fields["detail_visible"] as? String ?? ""
            let sidebarView = NexaDevNodeList(nodes: sidebar, module: module, store: store, parameters: locals, stateScope: scope)
            let detailView = NexaDevNodeList(nodes: detail, module: module, store: store, parameters: locals, stateScope: scope)
            return AnyView(NexaNavigationSplitViewPrimitive(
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
            ))
        case NexaDevNodeKind.navigationLink:
            let screenIndex = fields["destination"] as? Int ?? -1
            let screens = module["screens"] as? [[String: Any]] ?? []
            guard screens.indices.contains(screenIndex),
                  let screenName = screens[screenIndex]["name"] as? String
            else { return AnyView(EmptyView()) }
            let children = fields["children"] as? [Any] ?? []
            let guardExpression = fields["guard"]
            let enabled = nexaDevBoolProperty(guardExpression, store: store, locals: locals, scope: scope) ?? true
            let staticallyDisabled = (guardExpression as? [String: Any])?["Static"] as? Bool == false
            guard !staticallyDisabled else {
                return AnyView(NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope))
            }
            let arguments = fields["arguments"] as? [Any] ?? []
            let presentation = fields["presentation"] as? String ?? "Card"
            if presentation != "Card" {
                let detents = (fields["detents"] as? [NSNumber] ?? []).map(\.doubleValue)
                return AnyView(Button {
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
                .disabled(!enabled))
            }
            let transition = fields["transition"] as? String
            let isDisclosureLabel = children.count == 1
                && (children.first as? [String: Any])?[NexaDevNodeKind.text] != nil
            func link(source: NexaSharedZoomSource?) -> some View {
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
                            animation: fields["animation"]
                        )
                    }
                ) {
                    NexaDevNodeList(nodes: children, module: module, store: store, parameters: locals, stateScope: scope)
                }
            }
            if #available(iOS 18.0, *), transition == nil || transition == "Zoom",
               let key = nexaDevSharedZoomKey(children) {
                return AnyView(NexaSharedZoomLink(key: key) { link(source: $0) })
            }
            return AnyView(link(source: nil))
        default:
            return AnyView(EmptyView())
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

private struct NexaDevNavigationStackHostView: View {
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
    let rootContent: AnyView
    let screens: [[String: Any]]
    let renderScreen: ([String: Any], [String: Any], String, String, String) -> AnyView

    init(
        store: NexaDevStateStore,
        stackIdentity: String,
        rootEntryId: String = "root",
        showNavigationBar: Bool,
        titleMode: String,
        titleAlignment: String,
        stackTransition: String? = nil,
        stackAnimationData: String? = nil,
        rootContent: AnyView,
        screens: [[String: Any]],
        renderScreen: @escaping ([String: Any], [String: Any], String, String, String) -> AnyView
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

    private func presentedContent(_ presented: NexaDevPresentedRoute) -> AnyView {
        let destination = presented.route
        guard let screen = screens.first(where: { $0["name"] as? String == destination.screen })
        else { return AnyView(EmptyView()) }
        let modalStack = presented.stackIdentity
        let scope = "navigator/\(modalStack)/entry/\(presented.id)/screen/\(destination.screen)"
        return AnyView(NexaDevNavigationStackHostView(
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
        ))
    }

    private func navigationDestination(
        for route: NexaDevRoute,
        path: Binding<[NexaDevRoute]>
    ) -> AnyView {
        guard route.navigatorId == stackIdentity,
              let screen = screens.first(where: { $0["name"] as? String == route.screen })
        else { return AnyView(EmptyView()) }
        let scope = "navigator/\(route.navigatorId)/entry/\(route.entryId)/screen/\(route.screen)"
        let screenContent = renderScreen(screen, route.values, scope, route.entryId, route.navigatorId)
            .environment(\.nexaDevNavigationPath, path)
            .environment(\.nexaDevNavigationStackIdentity, stackIdentity)
            .environment(\.nexaDevHideTabBarWhenPushed, hideTabBarWhenPushed)

        if showNavigationBar, nexaDevScreenHasNavigationTitle(screen) {
            return AnyView(
                screenContent
                    .modifier(NexaDevNavigationTransitionModifier(
                        routeTransition: route.transition,
                        stackTransition: stackTransition,
                        sourceID: route.sourceID
                    ))
                    .animation(nexaDevAnimation(route.animationData ?? stackAnimationData), value: path.wrappedValue.count)
                    .modifier(NexaHideTabBarModifier())
            )
        }
        return AnyView(
            screenContent
                .modifier(NexaDevNavigationTransitionModifier(
                    routeTransition: route.transition,
                    stackTransition: stackTransition,
                    sourceID: route.sourceID
                ))
                .animation(nexaDevAnimation(route.animationData ?? stackAnimationData), value: path.wrappedValue.count)
                .toolbar(.hidden, for: .navigationBar)
                .modifier(NexaHideTabBarModifier())
                .ignoresSafeArea(.container, edges: .all)
        )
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
        let tabBarStyledStack: AnyView
        if hideTabBar {
            if #available(iOS 18.0, *) {
                tabBarStyledStack = AnyView(styledStack.toolbarVisibility(.hidden, for: .tabBar))
            } else {
                tabBarStyledStack = AnyView(styledStack.toolbar(.hidden, for: .tabBar))
            }
        } else {
            // Don't force visibility on every route; a nested custom bar must
            // be able to hide its own native TabView chrome immediately.
            tabBarStyledStack = AnyView(styledStack)
        }

        if !showNavigationBar {
            return AnyView(
                tabBarStyledStack
                    .toolbar(.hidden, for: .navigationBar)
                    .modifier(NexaHideTabBarModifier())
                    .ignoresSafeArea(.container, edges: .all)
            )
        } else {
            return tabBarStyledStack
        }
    }
}

    private func navigationStack(
        _ fields: [String: Any],
        locals: [String: Any],
        scope: String,
        identity: String
    ) -> AnyView {
        let screens = module["screens"] as? [[String: Any]] ?? []
        let rootIndex = fields["root"] as? Int ?? -1
        guard screens.indices.contains(rootIndex) else { return AnyView(EmptyView()) }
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
        let content = renderScreen(rootScreen, parameters: rootValues, scope: "screen/\(rootScreenName)", entryId: "root", navigatorId: stackIdentity)
        let hasRootHeader = nexaDevScreenHasNavigationTitle(rootScreen)
            || !nexaDevTabToolbars(rootScreen["body"] as? [Any] ?? []).isEmpty
        let rootContent: AnyView = if !showNavigationBar {
            AnyView(
                content
                    .environment(\.nexaEdgeToEdgeRoot, true)
                    .ignoresSafeArea(.container, edges: .all)
            )
        } else if !hasRootHeader {
            AnyView(
                content
                    .environment(\.nexaEdgeToEdgeRoot, true)
                    .toolbar(.hidden, for: .navigationBar)
                    .ignoresSafeArea(.container, edges: .top)
            )
        } else {
            content
        }
        return AnyView(
            NexaDevNavigationStackHostView(
                store: store,
                stackIdentity: stackIdentity,
                showNavigationBar: showNavigationBar,
                titleMode: titleMode,
                titleAlignment: titleAlignment,
                stackTransition: stackTransition,
                stackAnimationData: stackAnimationData,
                rootContent: rootContent,
                screens: screens,
                renderScreen: { [self] screen, params, sc, entryId, navId in
                    renderScreen(screen, parameters: params, scope: sc, entryId: entryId, navigatorId: navId)
                }
            )
        )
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

    private func renderScreen(
        _ screen: [String: Any],
        parameters: [String: Any],
        scope: String? = nil,
        entryId: String = "root",
        navigatorId: String = "app/root"
    ) -> AnyView {
        let name = screen["name"] as? String ?? ""
        let currentScreen = store.screen(named: name) ?? screen
        let effectiveScope = scope ?? (entryId == "root" ? "screen/\(name)" : "navigator/\(navigatorId)/entry/\(entryId)/screen/\(name)")
        let stateDeclarations = currentScreen["states"] as? [[String: Any]] ?? []
        var screenParameters = parameters
        screenParameters["__nexa_navigation_stack_identity"] = navigatorId
        screenParameters["__nexa_navigation_entry_id"] = entryId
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
        var decoratedScreen: AnyView
        if let navTitle = currentScreen["navigation_title"] as? [String: Any] {
            func text(_ key: String) -> String? {
                guard let expression = navTitle[key], !(expression is NSNull) else { return nil }
                return store.stringify(store.evaluate(expression, locals: screenBindings, scope: effectiveScope))
            }
            func color(_ key: String) -> Color? {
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
            var titled = AnyView(NexaNavigationScreenPrimitive(
                title: title,
                inline: inline,
                leadingTitle: leading && subtitle == nil && customTitle.isEmpty,
                hideBackButton: hideBackButton,
                showBackButton: entryId != "root",
                checksNavigationPath: false,
                backTitle: backTitle
            ) {
                screenContent
            })
            if !customTitle.isEmpty {
                titled = AnyView(titled.toolbar {
                    ToolbarItem(placement: .principal) {
                        NexaDevNodeList(
                            nodes: customTitle,
                            module: store.currentModule,
                            store: store,
                            parameters: screenBindings,
                            stateScope: effectiveScope
                        )
                    }
                })
            } else if let subtitle {
                titled = AnyView(titled.toolbar {
                    ToolbarItem(placement: .principal) {
                        VStack(alignment: leading ? .leading : .center, spacing: 0) {
                            Text(title)
                                .font(.headline)
                                .lineLimit(1)
                                .foregroundStyle(titleTint ?? Color.primary)
                            Text(subtitle)
                                .font(.caption)
                                .foregroundStyle(titleTint?.opacity(0.72) ?? Color.secondary)
                                .lineLimit(1)
                        }
                        .frame(maxWidth: leading ? .infinity : nil, alignment: leading ? .leading : .center)
                    }
                })
            }
            if let name = navTitle["searchable"] as? String, !name.isEmpty {
                let search = Binding(
                    get: { store.stringify(store.value(name, scope: effectiveScope)) },
                    set: { store.setValue(name, value: $0, scope: effectiveScope) }
                )
                titled = AnyView(titled.searchable(text: search, prompt: Text(text("search_prompt") ?? "Search")))
            }
            if let background = color("background") {
                titled = AnyView(titled
                    .toolbarBackground(background, for: .navigationBar)
                    .toolbarBackground(.visible, for: .navigationBar))
            }
            if let tint = color("tint") {
                titled = AnyView(titled.tint(tint))
            }
            if !toolbars.isEmpty {
                titled = AnyView(titled.toolbar {
                    if toolbars.contains(where: { $0["placement"] as? String == "Leading" }) {
                        ToolbarItemGroup(placement: .topBarLeading) {
                            ForEach(toolbars.indices, id: \.self) { toolbarIndex in
                                let toolbar = toolbars[toolbarIndex]
                                if toolbar["placement"] as? String == "Leading" {
                                    let children = toolbar["children"] as? [Any] ?? []
                                    ForEach(children.indices, id: \.self) { itemIndex in
                                        renderToolbarItem(children[itemIndex], locals: screenBindings, scope: effectiveScope, identity: "\(effectiveScope)/toolbar/\(toolbarIndex)/leading/\(itemIndex)")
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
                                        renderToolbarItem(children[itemIndex], locals: screenBindings, scope: effectiveScope, identity: "\(effectiveScope)/toolbar/\(toolbarIndex)/trailing/\(itemIndex)")
                                    }
                                }
                            }
                        }
                    }
                })
            }
            decoratedScreen = titled
        } else {
            let hasTabNavigationTitle = nexaDevContainsTabNavigationTitle(
                currentScreen["body"] as? [Any] ?? []
            )
            let edgeContent = screenContent.environment(\.nexaEdgeToEdgeRoot, true)
            decoratedScreen = hasTabNavigationTitle
                ? AnyView(edgeContent)
                : AnyView(edgeContent.toolbar(.hidden, for: .navigationBar))
        }
        let performRouteLifecycle: ([Any]?) -> Void = { actions in
            guard let actions, !actions.isEmpty else { return }
            var screenBindings = store.bindings(
                stateDeclarations,
                parameters: screenParameters,
                scope: effectiveScope
            )
            screenBindings["__nexa_navigation_stack_identity"] = navigatorId
            screenBindings["__nexa_navigation_entry_id"] = entryId
            store.perform(actions, scope: effectiveScope, locals: screenBindings)
        }
        return AnyView(decoratedScreen
        .modifier(NexaDevScreenFocusModifier(
            entryId: entryId,
            onFocus: { performRouteLifecycle(currentScreen["on_focus"] as? [Any]) },
            onBlur: { performRouteLifecycle(currentScreen["on_blur"] as? [Any]) }
        ))
        .onAppear {
            var screenBindings = store.bindings(
                stateDeclarations,
                parameters: screenParameters,
                scope: effectiveScope
            )
            screenBindings["__nexa_navigation_stack_identity"] = navigatorId
            screenBindings["__nexa_navigation_entry_id"] = entryId
            store.screenDidAppear(scope: effectiveScope, parameters: screenBindings)
            let actions = currentScreen["on_appear"] as? [Any] ?? []
            if currentScreen["on_appear_async"] as? Bool == true {
                Task { @MainActor in
                    do {
                        _ = try await store.performAsync(actions, scope: effectiveScope, locals: screenBindings)
                    } catch is CancellationError {
                        return
                    } catch {
                        store.reportRuntimeFailure(error)
                    }
                }
            } else {
                store.perform(actions, scope: effectiveScope, locals: screenBindings)
            }
        }
        .onDisappear {
            var screenBindings = store.bindings(
                stateDeclarations,
                parameters: screenParameters,
                scope: effectiveScope
            )
            screenBindings["__nexa_navigation_stack_identity"] = navigatorId
            screenBindings["__nexa_navigation_entry_id"] = entryId
            store.perform(currentScreen["on_disappear"] as? [Any] ?? [], scope: effectiveScope, locals: screenBindings)
            store.screenDidDisappear(scope: effectiveScope, navigationStackIdentity: navigatorId, routeIdentity: entryId)
        })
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
