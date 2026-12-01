//! Typed app_bottom_bar component lowering. Keep recursive nodes in separate stack frames.
use super::*;

#[inline(never)]
pub(super) fn lower_app_bottom_bar_component(
    inv: ast::ComponentInvocation,
    cx: &SemanticContext<'_>,
) -> Result<Node, CompileError> {
    let symbols = cx.symbols;

    let child_cx = cx.with_navigation(false, cx.allow_navigation_back);

    let span = inv.span;
    let is_pager = inv.name == "PagePager";
    let tab_cx = cx.with_navigation(!is_pager, cx.allow_navigation_back);
    let mut args = inv.arguments;
    let selected = if is_pager {
        Some(take_required_arg(&mut args, &inv.name, "selected", span)?)
    } else {
        args.remove("selected")
    };
    let tint = args
        .remove("tint")
        .map(|value| lower_color_expression(value, "AppBottomBar tint", cx))
        .transpose()?;
    let hide_when_pushed = if is_pager {
        false
    } else {
        optional_bool(
            args.remove("hideWhenPushed"),
            false,
            "AppBottomBar hideWhenPushed",
        )?
    };
    let reselect_to_root = if is_pager {
        true
    } else {
        optional_bool(
            args.remove("reselectToRoot"),
            true,
            "AppBottomBar reselectToRoot",
        )?
    };
    let minimize_on_scroll = if is_pager {
        false
    } else {
        optional_bool(
            args.remove("minimizeOnScroll"),
            false,
            "AppBottomBar minimizeOnScroll",
        )?
    };
    let (tabs, custom_bar) = match inv.children {
        ast::ChildBody::Tabs(tabs) => (tabs, None),
        ast::ChildBody::AppBottomBar { tabs, custom_bar } if !is_pager => (tabs, custom_bar),
        _ => return Err(child_mismatch(span)),
    };
    let state = match selected {
        Some(selected) => require_mutable_binding(
            &selected,
            &Type::Numeric(NumericType::Int32),
            symbols,
            span,
            &inv.name,
        )?,
        None => String::new(),
    };
    let mut lowered_tabs = Vec::with_capacity(tabs.len());
    for tab in tabs {
        let (index, index_span) = match tab.index {
            ast::Expr::Number(raw, index_span) => (raw, index_span),
            expr => {
                return Err(CompileError::new(
                    expr.span(),
                    "Tab index must be a non-negative Int32 literal",
                ));
            }
        };
        let index = index.parse::<i32>().map_err(|_| {
            CompileError::new(index_span, "Tab index must be a non-negative Int32 literal")
        })?;
        if index < 0
            || lowered_tabs
                .iter()
                .any(|tab: &BottomBarTab| tab.index == index)
        {
            return Err(CompileError::new(
                index_span,
                "AppBottomBar tab indexes must be unique and non-negative",
            ));
        }
        let (label, label_expr) = match &tab.label {
            ast::Expr::String(value, _) => (value.clone(), None),
            expr => (
                String::new(),
                Some(lower_expr(expr, Some(&Type::String), &cx.exprs(false))?),
            ),
        };
        let comment = tab.comment;
        let icon = tab
            .icon
            .as_ref()
            .map(|icon| lower_expr(icon, Some(&Type::Icon), &cx.exprs(false)))
            .transpose()?;
        let (badge, badge_expr) = match tab.badge.as_ref() {
            None => (None, None),
            Some(ast::Expr::String(value, _)) => (Some(value.clone()), None),
            Some(expr) => (
                None,
                Some(lower_expr(
                    expr,
                    Some(&Type::Optional(Box::new(Type::String))),
                    &cx.exprs(false),
                )?),
            ),
        };
        let role = tab
            .role
            .as_ref()
            .map(|role| require_string_literal(role, "Tab role"))
            .transpose()?;
        let lowered_children = lower_nodes(tab.children, &tab_cx)?;
        let (navigation_title, children) = if is_pager {
            let (nav_title, body) = super::super::extract_navigation_title(
                lowered_children,
                tab.span,
                "PagePager tab",
            )?;
            if nav_title.is_some() {
                return Err(CompileError::new(
                    tab.span,
                    "PagePager tabs cannot declare NavigationTitle",
                ));
            }
            (None, body)
        } else {
            super::super::extract_navigation_title(lowered_children, tab.span, "tab")?
        };
        lowered_tabs.push(BottomBarTab {
            index,
            label,
            label_expr,
            comment,
            icon,
            badge,
            badge_expr,
            role,
            navigation_title,
            children,
        });
    }
    if is_pager {
        if lowered_tabs
            .iter()
            .enumerate()
            .any(|(index, tab)| tab.index != index as i32)
        {
            return Err(CompileError::new(
                span,
                "PagePager indexes must be contiguous, starting at zero",
            ));
        }
        return Ok(Node::PagePager {
            state,
            pages: lowered_tabs.into_iter().map(|tab| tab.children).collect(),
        });
    }
    Ok(Node::AppBottomBar {
        state,
        tint,
        hide_when_pushed,
        reselect_to_root,
        minimize_on_scroll,
        tabs: lowered_tabs,
        custom_bar: custom_bar
            .map(|nodes| lower_nodes(nodes, &child_cx))
            .transpose()?
            .filter(|nodes| !nodes.is_empty()),
    })
}
