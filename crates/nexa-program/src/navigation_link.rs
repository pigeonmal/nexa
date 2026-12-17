//! Shared eligibility rules for ABI 13 rich NavigationLink labels.
//!
//! The compiler applies these to lowered nodes for source diagnostics, and
//! the decoder applies them independently to the received template graph.

use crate::{BuiltinNodeKind, Constant, RenderNode, TypedNodeValue, style_fields};

fn is_static_style(argument: &TypedNodeValue, constants: &[Constant]) -> bool {
    matches!(
        argument,
        TypedNodeValue::Constant(index)
            if matches!(constants.get(*index as usize), Some(Constant::Style(_)))
    )
}

fn is_visual_style_field(field: u8) -> bool {
    matches!(
        field,
        style_fields::WIDTH..=style_fields::STRIKETHROUGH
            | style_fields::GAP..=style_fields::GLASS_TINT
            | style_fields::ANIMATION..=style_fields::SHADOW_Y
    )
}

/// Whether this root needs subtree rendering rather than a legacy flat title.
///
/// This classifies the wire representation; it does not validate the node.
/// An unsupported style field still counts as a rich label and is rejected
/// by the separate eligibility check.
pub fn requires_rich_label(root: &RenderNode, constants: &[Constant]) -> bool {
    root.kind != BuiltinNodeKind::Text
        || root.arguments.iter().any(|argument| {
            matches!(argument, TypedNodeValue::StyleField { .. })
                || is_static_style(argument, constants)
        })
}

/// Whether this wire argument is visual styling rather than a route argument.
/// The template validator checks value indices and binding references separately.
pub(crate) fn is_visual_style_argument(argument: &TypedNodeValue, constants: &[Constant]) -> bool {
    matches!(argument, TypedNodeValue::StyleField { field, .. } if is_visual_style_field(*field))
        || is_static_style(argument, constants)
}

fn is_inert_label_value(value: &TypedNodeValue, constants: &[Constant]) -> bool {
    match value {
        TypedNodeValue::Constant(index) => !matches!(
            constants.get(*index as usize),
            Some(Constant::Style(style)) if style.selectable
        ),
        TypedNodeValue::Function(_) => false,
        TypedNodeValue::StyleField { field, value } => {
            is_visual_style_field(*field) && is_inert_label_value(value, constants)
        }
        TypedNodeValue::Conditional {
            condition,
            then_value,
            else_value,
        } => [condition, then_value, else_value]
            .into_iter()
            .all(|value| is_inert_label_value(value, constants)),
        _ => true,
    }
}

/// A rich label node must be visual and must not add another active tap
/// target. Callers must also check every reachable descendant separately.
pub fn is_inert_label_node(node: &RenderNode, constants: &[Constant]) -> bool {
    is_inert_label_node_for_abi(node, constants, 13)
}

/// ABI-aware label eligibility: ABI 13 allows Text/Column/Row/Stack/Image;
/// ABI 15 additionally allows inert visual widgets (Spacer, Divider, Shape,
/// Canvas, Gradient, Icons, ViewInsets, Accessibility, Direction, If/When).
pub fn is_inert_label_node_for_abi(
    node: &RenderNode,
    constants: &[Constant],
    minimum_runtime_abi: u32,
) -> bool {
    let kind_allowed = match node.kind {
        BuiltinNodeKind::Text
        | BuiltinNodeKind::Column
        | BuiltinNodeKind::Row
        | BuiltinNodeKind::Stack
        | BuiltinNodeKind::Image => true,
        BuiltinNodeKind::Other if minimum_runtime_abi >= crate::UNIVERSAL_OTA_RUNTIME_ABI => {
            !matches!(
                node.arguments.first(),
                Some(TypedNodeValue::I64(tag)) if (52..=59).contains(tag) || matches!(tag, 61 | 62 | 63 | 69 | 70 | 71 | 72 | 73 | 74 | 75 | 76)
            )
        }
        _ => false,
    };
    kind_allowed
        && node.functions.is_empty()
        && node
            .arguments
            .iter()
            .all(|arg| is_inert_label_value(arg, constants))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BindingId, FunctionId, NodeId, StyleSpec};

    fn text(arguments: Vec<TypedNodeValue>) -> RenderNode {
        RenderNode {
            id: NodeId(1),
            kind: BuiltinNodeKind::Text,
            arguments,
            child_slots: vec![],
            bindings: vec![],
            functions: vec![],
        }
    }

    fn dynamic(field: u8, value: TypedNodeValue) -> TypedNodeValue {
        TypedNodeValue::StyleField {
            field,
            value: Box::new(value),
        }
    }

    #[test]
    fn plain_text_is_legacy_but_static_or_dynamic_style_needs_rich_rendering() {
        let constants = [
            Constant::String("title".into()),
            Constant::Style(StyleSpec::default()),
        ];
        let plain = text(vec![TypedNodeValue::Constant(0)]);
        assert!(!requires_rich_label(&plain, &constants));
        assert!(is_inert_label_node(&plain, &constants));
        for style in [
            TypedNodeValue::Constant(1),
            dynamic(
                style_fields::FONT_SIZE,
                TypedNodeValue::Binding(BindingId(2)),
            ),
        ] {
            let styled = text(vec![TypedNodeValue::Constant(0), style]);
            assert!(requires_rich_label(&styled, &constants));
            assert!(is_inert_label_node(&styled, &constants));
        }
    }

    #[test]
    fn dynamic_label_checks_all_branches_and_fails_closed_for_non_visual_fields() {
        let constants = [Constant::Style(StyleSpec {
            selectable: true,
            ..StyleSpec::default()
        })];
        fn choice(other: TypedNodeValue) -> TypedNodeValue {
            TypedNodeValue::Conditional {
                condition: Box::new(TypedNodeValue::Binding(BindingId(2))),
                then_value: Box::new(TypedNodeValue::I64(10)),
                else_value: Box::new(other),
            }
        }
        let inert = text(vec![dynamic(
            style_fields::FONT_SIZE,
            choice(TypedNodeValue::I64(11)),
        )]);
        assert!(is_inert_label_node(&inert, &constants));

        for rejected in [
            dynamic(36, TypedNodeValue::I64(99)),
            dynamic(
                style_fields::FONT_SIZE,
                choice(TypedNodeValue::Function(FunctionId(3))),
            ),
            dynamic(style_fields::FONT_SIZE, choice(TypedNodeValue::Constant(0))),
        ] {
            let bad = text(vec![rejected]);
            assert!(requires_rich_label(&bad, &constants));
            assert!(!is_inert_label_node(&bad, &constants));
        }
    }
}
