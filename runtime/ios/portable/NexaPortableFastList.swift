import SwiftUI

struct NexaPortableFastList: View {
    let count: Int
    let rowTemplate: NexaPortableNode
    let bindings: NexaPortableBindingStore
    let dispatch: (UInt32, UInt64) -> Void

    var body: some View {
        List(0..<count, id: \.self) { index in
            NexaPortableNodeHost(
                node: rowTemplate,
                bindings: bindings,
                dispatch: dispatch,
                rowIndex: index
            )
            .id(index)
        }
    }
}
