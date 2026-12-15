import SwiftUI

/// Prototype native primitives shared by the portable node host.
/// AOT adapters will call these same platform implementations during Phase 1.
enum NexaPortableNativePrimitives {
    @ViewBuilder
    static func text(_ value: String) -> some View {
        Text(value)
    }

    @ViewBuilder
    static func button(_ title: String, action: @escaping () -> Void) -> some View {
        Button(title, action: action)
    }

    @ViewBuilder
    static func column<Content: View>(
        spacing: CGFloat,
        alignment: HorizontalAlignment = .center,
        @ViewBuilder content: () -> Content
    ) -> some View {
        VStack(alignment: alignment, spacing: spacing, content: content)
    }

    @ViewBuilder
    static func row<Content: View>(
        spacing: CGFloat,
        alignment: VerticalAlignment = .center,
        @ViewBuilder content: () -> Content
    ) -> some View {
        HStack(alignment: alignment, spacing: spacing, content: content)
    }

    @ViewBuilder
    static func stack<Content: View>(
        @ViewBuilder content: () -> Content
    ) -> some View {
        ZStack(content: content)
    }
}
