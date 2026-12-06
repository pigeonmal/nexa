use nexa_codegen::SourceWriter;

pub(crate) fn render(out: &mut SourceWriter) {
    out.push_str(
        r#"private struct NexaSharedZoomSourceKey: EnvironmentKey {
    static let defaultValue: NexaSharedZoomSource? = nil
}

struct NexaSharedZoomLink<Content: View>: View {
    @Namespace private var namespace
    let key: String
    @ViewBuilder let content: (NexaSharedZoomSource) -> Content

    var body: some View {
        let source = NexaSharedZoomSource(key: key, namespace: namespace)
        content(source).environment(\.nexaSharedZoomSource, source)
    }
}

private extension EnvironmentValues {
    var nexaSharedZoomSource: NexaSharedZoomSource? {
        get { self[NexaSharedZoomSourceKey.self] }
        set { self[NexaSharedZoomSourceKey.self] = newValue }
    }
}

private struct NexaSharedZoomAnchor: ViewModifier {
    @Environment(\.nexaSharedZoomSource) private var source
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let key: String

    @ViewBuilder
    func body(content: Content) -> some View {
        if #available(iOS 18.0, *), !reduceMotion, let source, source.key == key {
            content.matchedTransitionSource(id: source.key, in: source.namespace)
        } else {
            content
        }
    }
}

extension View {
    func nexaSharedZoomAnchor(key: String) -> some View {
        modifier(NexaSharedZoomAnchor(key: key))
    }
}

"#,
    );
}

pub(crate) fn key_prefix(kind: nexa_ir::SharedTransitionKind) -> &'static str {
    match kind {
        nexa_ir::SharedTransitionKind::Element => "Element:",
        nexa_ir::SharedTransitionKind::Container => "Container:",
    }
}
