import SwiftUI

final class NexaPortableFastListScrollRegistry: @unchecked Sendable {
    static let shared = NexaPortableFastListScrollRegistry()
    private let lock = NSLock()
    private var handlers: [UInt64: (Int, Bool, Double, Bool) -> Void] = [:]

    func register(nodeID: UInt64, handler: @escaping (Int, Bool, Double, Bool) -> Void) {
        lock.lock()
        handlers[nodeID] = handler
        lock.unlock()
    }

    func unregister(nodeID: UInt64) {
        lock.lock()
        handlers.removeValue(forKey: nodeID)
        lock.unlock()
    }

    func dispatch(event: NexaNavigationEvent) -> Bool {
        guard event.stableID.hasPrefix("component-ref.nexa-fast-list-ref."),
              let tlv = event.result,
              case let .utf8(payload) = decodeStateValue(
                  tag: tlv.tag, payload: tlv.bytes, allowComposite: false
              ) else {
            return false
        }
        let parts = payload.split(separator: ":", omittingEmptySubsequences: false).map(String.init)
        guard let token = Int64(parts[0]),
              let instanceID = NexaPortableComponentRefRegistry.shared.mountedInstance(for: token) else {
            return true
        }
        lock.lock()
        let handler = handlers[instanceID]
        lock.unlock()
        guard let handler else { return true }

        switch event.stableID {
        case "component-ref.nexa-fast-list-ref.scroll-to-index":
            guard parts.count >= 2, let index = Int(parts[1]) else { return true }
            let animated = parts.count >= 3 ? (parts[2] == "true") : true
            let viewPosition = parts.count >= 4 ? (Double(parts[3]) ?? 0.0) : 0.0
            DispatchQueue.main.async {
                handler(index, animated, viewPosition, false)
            }
        case "component-ref.nexa-fast-list-ref.scroll-to-top":
            let animated = parts.count >= 2 ? (parts[1] == "true") : true
            DispatchQueue.main.async {
                handler(0, animated, 0.0, false)
            }
        case "component-ref.nexa-fast-list-ref.scroll-to-end":
            let animated = parts.count >= 2 ? (parts[1] == "true") : true
            DispatchQueue.main.async {
                handler(0, animated, 1.0, true)
            }
        default:
            break
        }
        return true
    }
}

struct NexaPortableFastList: View {
    var nodeID: UInt64 = 0
    let count: Int
    let rowTemplate: NexaPortableNode
    let bindings: NexaPortableBindingStore
    let dispatch: (UInt32, UInt64, [NexaPortableAsyncValue]) -> Void
    /// ABI 12 horizontal axis (tags 14/15): rows lay out in a
    /// horizontal LazyHStack inside a horizontal ScrollView.
    var horizontal: Bool = false
    /// Collection extraction for FastList `items:`/ForEach rows
    /// (decoder recognition wrapper); `nil` for count-based rows,
    /// whose actions take no hidden arguments. Per-row contexts are
    /// minted here so button taps read the live item at tap time.
    var rowCollectionSource: NexaPortableExtractionSource? = nil
    var options: NexaPortableFastListOptions = .init()

    var body: some View {
        ScrollViewReader { proxy in
            Group {
                if horizontal {
                    ScrollView(.horizontal, showsIndicators: !options.hideHorizontalScrollbar) {
                        LazyHStack(spacing: options.gap) {
                            ForEach(0..<count, id: \.self) { index in
                                let resolvedIndex = options.reverseLayout ? (count - 1 - index) : index
                                row(at: resolvedIndex)
                            }
                        }
                    }
                } else {
                    List(0..<count, id: \.self) { index in
                        let resolvedIndex = options.reverseLayout ? (count - 1 - index) : index
                        row(at: resolvedIndex)
                            .listRowSeparator(options.showDividers ? .visible : .hidden)
                    }
                    .scrollIndicators(options.hideVerticalScrollbar ? .hidden : .automatic)
                }
            }
            .onAppear {
                guard nodeID != 0 else { return }
                NexaPortableFastListScrollRegistry.shared.register(nodeID: nodeID) { targetIndex, animated, viewPosition, toEnd in
                    let clamped = toEnd ? max(0, count - 1) : max(0, min(targetIndex, max(0, count - 1)))
                    let anchor: UnitPoint = if toEnd {
                        horizontal ? .trailing : .bottom
                    } else if viewPosition >= 0.75 {
                        horizontal ? .trailing : .bottom
                    } else if viewPosition >= 0.25 {
                        .center
                    } else {
                        horizontal ? .leading : .top
                    }
                    if animated {
                        withAnimation { proxy.scrollTo(clamped, anchor: anchor) }
                    } else {
                        proxy.scrollTo(clamped, anchor: anchor)
                    }
                }
            }
            .onDisappear {
                guard nodeID != 0 else { return }
                NexaPortableFastListScrollRegistry.shared.unregister(nodeID: nodeID)
            }
        }
    }

    @ViewBuilder
    private func row(at index: Int) -> some View {
        let base = NexaPortableNodeHost(
            node: rowTemplate,
            bindings: bindings,
            dispatch: dispatch,
            rowIndex: index,
            rowContext: rowCollectionSource.map {
                NexaPortableRowContext(collection: $0, rowIndex: index, sectionIndex: nil)
            }
        )
        if let extent = options.itemExtent {
            if horizontal {
                base.frame(width: extent).id(index)
            } else {
                base.frame(height: extent).id(index)
            }
        } else {
            base.id(index)
        }
    }
}
