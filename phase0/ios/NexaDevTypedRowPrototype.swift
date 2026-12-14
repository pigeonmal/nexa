import SwiftUI

/// A reduced dynamic row representation with statically typed values.
/// Production development IR still arrives as dynamic tagged dictionaries.
enum NexaDevTypedRowText {
    case constant(String)
    case binding(String, fallback: String)
}

struct NexaDevTypedRowStyle: ViewModifier {
    var padding: Double = 0
    var opacity: Double = 1
    var scale: Double = 1
    var offsetX: Double = 0
    var offsetY: Double = 0
    var cornerRadius: Double = 0
    var background: Color = .clear

    func body(content: Content) -> some View {
        content
            .padding(padding)
            .background(background, in: RoundedRectangle(cornerRadius: cornerRadius))
            .opacity(opacity)
            .scaleEffect(scale)
            .offset(x: offsetX, y: offsetY)
    }
}

indirect enum NexaDevTypedRowNode: Identifiable {
    case text(id: UInt64, value: NexaDevTypedRowText, style: NexaDevTypedRowStyle)
    case button(id: UInt64, title: NexaDevTypedRowText, actionID: UInt32, style: NexaDevTypedRowStyle)
    case column(id: UInt64, spacing: Double, children: [NexaDevTypedRowNode], style: NexaDevTypedRowStyle)
    case row(id: UInt64, spacing: Double, children: [NexaDevTypedRowNode], style: NexaDevTypedRowStyle)
    case branch(id: UInt64, isVisible: Bool, child: NexaDevTypedRowNode, style: NexaDevTypedRowStyle)

    var id: UInt64 {
        switch self {
        case let .text(id, _, _), let .button(id, _, _, _),
             let .column(id, _, _, _), let .row(id, _, _, _),
             let .branch(id, _, _, _): id
        }
    }
}

struct NexaDevTypedRowHost: View {
    let node: NexaDevTypedRowNode
    let stringBindings: [String: String]
    let dispatch: (UInt32) -> Void

    @ViewBuilder
    var body: some View {
        switch node {
        case let .text(_, value, style):
            Text(resolve(value)).modifier(style)
        case let .button(_, title, actionID, style):
            Button(resolve(title)) { dispatch(actionID) }
                .modifier(style)
        case let .column(_, spacing, children, style):
            VStack(spacing: spacing) {
                ForEach(children) { child in
                    NexaDevTypedRowHost(
                        node: child,
                        stringBindings: stringBindings,
                        dispatch: dispatch
                    )
                }
            }
            .modifier(style)
        case let .row(_, spacing, children, style):
            HStack(spacing: spacing) {
                ForEach(children) { child in
                    NexaDevTypedRowHost(
                        node: child,
                        stringBindings: stringBindings,
                        dispatch: dispatch
                    )
                }
            }
            .modifier(style)
        case let .branch(_, isVisible, child, style):
            VStack {
                if isVisible {
                    NexaDevTypedRowHost(
                        node: child,
                        stringBindings: stringBindings,
                        dispatch: dispatch
                    )
                }
            }
            .modifier(style)
        }
    }

    private func resolve(_ value: NexaDevTypedRowText) -> String {
        switch value {
        case let .constant(text): text
        case let .binding(name, fallback): stringBindings[name] ?? fallback
        }
    }
}

struct NexaDevTypedRowList: View {
    let rows: [NexaDevTypedRowNode]
    let stringBindings: [String: String]
    let dispatch: (UInt32) -> Void

    var body: some View {
        List(rows) { row in
            NexaDevTypedRowHost(
                node: row,
                stringBindings: stringBindings,
                dispatch: dispatch
            )
        }
    }
}
