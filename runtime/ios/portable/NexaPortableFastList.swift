import SwiftUI

struct NexaPortableFastList: View {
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

    var body: some View {
        if horizontal {
            ScrollView(.horizontal, showsIndicators: false) {
                LazyHStack(spacing: 0) {
                    ForEach(0..<count, id: \.self) { index in
                        row(at: index)
                    }
                }
            }
        } else {
            List(0..<count, id: \.self) { index in
                row(at: index)
            }
        }
    }

    private func row(at index: Int) -> some View {
        NexaPortableNodeHost(
            node: rowTemplate,
            bindings: bindings,
            dispatch: dispatch,
            rowIndex: index,
            rowContext: rowCollectionSource.map {
                NexaPortableRowContext(collection: $0, rowIndex: index, sectionIndex: nil)
            }
        )
        .id(index)
    }
}
