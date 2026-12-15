import SwiftUI

struct NexaPortableFastList: View {
    let count: Int
    let rowTemplate: NexaPortableNode
    let bindings: NexaPortableBindingStore
    let dispatch: (UInt32, UInt64, [NexaPortableAsyncValue]) -> Void
    /// Collection extraction for FastList `items:`/ForEach rows
    /// (decoder recognition wrapper); `nil` for count-based rows,
    /// whose actions take no hidden arguments. Per-row contexts are
    /// minted here so button taps read the live item at tap time.
    var rowCollectionSource: NexaPortableExtractionSource? = nil

    var body: some View {
        List(0..<count, id: \.self) { index in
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
}
