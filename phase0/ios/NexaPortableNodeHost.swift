import SwiftUI

/// A reduced, typed render tree used to check recursive SwiftUI composition.
/// Production instructions carry indexes and typed values instead of closures.
indirect enum NexaPortableNode: Identifiable {
    case text(id: UInt64, value: String)
    case column(id: UInt64, spacing: CGFloat, children: [NexaPortableNode])
    case row(id: UInt64, spacing: CGFloat, children: [NexaPortableNode])
    case button(id: UInt64, title: String, action: () -> Void)
    case branch(id: UInt64, isVisible: Bool, child: NexaPortableNode)

    var id: UInt64 {
        switch self {
        case let .text(id, _), let .column(id, _, _), let .row(id, _, _),
             let .button(id, _, _), let .branch(id, _, _): id
        }
    }
}

struct NexaPortableNodeHost: View {
    let node: NexaPortableNode

    @ViewBuilder
    var body: some View {
        switch node {
        case let .text(_, value):
            Text(value)
        case let .column(_, spacing, children):
            VStack(spacing: spacing) {
                ForEach(children) { child in
                    NexaPortableNodeHost(node: child)
                }
            }
        case let .row(_, spacing, children):
            HStack(spacing: spacing) {
                ForEach(children) { child in
                    NexaPortableNodeHost(node: child)
                }
            }
        case let .button(_, title, action):
            Button(title, action: action)
        case let .branch(_, isVisible, child):
            if isVisible {
                NexaPortableNodeHost(node: child)
            }
        }
    }
}

struct NexaPortableListItem: Identifiable {
    let id: UInt64
    let node: NexaPortableNode
}

struct NexaPortableFastList: View {
    let rows: [NexaPortableListItem]

    var body: some View {
        List(rows) { row in
            NexaPortableNodeHost(node: row.node)
        }
    }
}
