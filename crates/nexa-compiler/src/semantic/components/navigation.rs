//! Typed navigation component lowering. Keep recursive nodes in separate stack frames.
use super::*;

#[inline(never)]
pub(super) fn lower_toolbar_component(
    inv: ast::ComponentInvocation,
    cx: &SemanticContext<'_>,
) -> Result<Node, CompileError> {
    let span = inv.span;
    if !cx.allow_toolbar {
        return Err(CompileError::new(
            span,
            "Toolbar is only allowed inside `NavigationTitle` or an `AppBottomBar` `Tab`",
        ));
    }
    let child_cx = cx
        .with_navigation(false, cx.allow_navigation_back)
        .with_toolbar(false);

    let mut args = inv.arguments;
    let placement = match args.remove("placement") {
        Some(ast::Expr::Name(name, _)) if name == "Leading" => ToolbarPlacement::Leading,
        Some(ast::Expr::Name(name, _)) if name == "Trailing" => ToolbarPlacement::Trailing,
        Some(value) => {
            return Err(CompileError::new(
                value.span(),
                "Toolbar placement must be `Leading` or `Trailing`",
            ));
        }
        None => ToolbarPlacement::Trailing,
    };
    let children = match inv.children {
        ast::ChildBody::Nodes(nodes) => lower_nodes(nodes, &child_cx)?,
        _ => return Err(child_mismatch(span)),
    };
    Ok(Node::Toolbar {
        placement,
        children,
    })
}

#[inline(never)]
pub(super) fn lower_navigation_title_component(
    inv: ast::ComponentInvocation,
    cx: &SemanticContext<'_>,
) -> Result<Node, CompileError> {
    let span = inv.span;
    let mut args = inv.arguments;
    let comment = take_translator_comment(&mut args, "NavigationTitle")?;
    let mut positional = inv.positional;
    let title = if !positional.is_empty() {
        let expr = take_positional(&mut positional, span, "NavigationTitle")?;
        let lowered = lower_expr(&expr, Some(&Type::String), &cx.exprs(false))?;
        Some(localize_ui_text(lowered, comment))
    } else {
        if comment.is_some() {
            return Err(CompileError::new(
                span,
                "NavigationTitle `comment` requires a positional title string",
            ));
        }
        None
    };
    let subtitle = args
        .remove("subtitle")
        .map(|expr| {
            let lowered = super::super::properties::lower_property_expr(
                &expr,
                &Type::String,
                "String",
                "NavigationTitle subtitle",
                &cx.exprs(false),
            )?;
            Ok(localize_ui_text(lowered, None))
        })
        .transpose()?;
    let mode = match args.remove("mode") {
        Some(ast::Expr::Name(name, _)) if name == "Inline" => {
            Some(nexa_ir::NavigationTitleMode::Inline)
        }
        Some(ast::Expr::Name(name, _)) if name == "Large" => {
            Some(nexa_ir::NavigationTitleMode::Large)
        }
        Some(value) => {
            return Err(CompileError::new(
                value.span(),
                "NavigationTitle mode must be `Inline` or `Large`",
            ));
        }
        None => None,
    };
    let alignment = match args.remove("alignment") {
        Some(ast::Expr::Name(name, _)) if name == "Automatic" => {
            Some(nexa_ir::NavigationTitleAlignment::Automatic)
        }
        Some(ast::Expr::Name(name, _)) if name == "Leading" => {
            Some(nexa_ir::NavigationTitleAlignment::Leading)
        }
        Some(ast::Expr::Name(name, _)) if name == "Center" => {
            Some(nexa_ir::NavigationTitleAlignment::Center)
        }
        Some(value) => {
            return Err(CompileError::new(
                value.span(),
                "NavigationTitle alignment must be `Automatic`, `Leading`, or `Center`",
            ));
        }
        None => None,
    };
    let searchable = args
        .remove("searchable")
        .map(|value| {
            require_mutable_binding(
                &value,
                &Type::String,
                cx.symbols,
                span,
                "NavigationTitle searchable",
            )
        })
        .transpose()?;
    let search_prompt = args
        .remove("searchPrompt")
        .map(|expr| {
            let lowered = super::super::properties::lower_property_expr(
                &expr,
                &Type::String,
                "String",
                "NavigationTitle searchPrompt",
                &cx.exprs(false),
            )?;
            Ok(localize_ui_text(lowered, None))
        })
        .transpose()?;
    if search_prompt.is_some() && searchable.is_none() {
        return Err(CompileError::new(
            span,
            "NavigationTitle `searchPrompt` requires `searchable` text state",
        ));
    }
    let hide_back_button = args
        .remove("hideBackButton")
        .map(|expr| {
            super::super::properties::lower_bool_property(
                expr,
                "NavigationTitle hideBackButton",
                &cx.exprs(false),
            )
        })
        .transpose()?
        .unwrap_or(nexa_ir::BoolExpression::Static(false));
    let back_title = args
        .remove("backTitle")
        .map(|expr| {
            let lowered = super::super::properties::lower_property_expr(
                &expr,
                &Type::String,
                "String",
                "NavigationTitle backTitle",
                &cx.exprs(false),
            )?;
            Ok(localize_ui_text(lowered, None))
        })
        .transpose()?;
    let background = args
        .remove("background")
        .map(|value| lower_color_expression(value, "NavigationTitle background", cx))
        .transpose()?;
    let tint = args
        .remove("tint")
        .map(|value| lower_color_expression(value, "NavigationTitle tint", cx))
        .transpose()?;
    let child_cx = cx
        .with_navigation(false, cx.allow_navigation_back)
        .with_toolbar(true);
    let children = match inv.children {
        ast::ChildBody::None => Vec::new(),
        ast::ChildBody::Nodes(nodes) => lower_nodes(nodes, &child_cx)?,
        _ => return Err(child_mismatch(span)),
    };
    let mut custom_content = Vec::new();
    let mut toolbars = Vec::new();
    for child in children {
        if matches!(child, Node::Toolbar { .. }) {
            toolbars.push(child);
        } else {
            custom_content.push(child);
        }
    }
    Ok(Node::NavigationTitle(Box::new(
        nexa_ir::NavigationTitleConfig {
            title,
            subtitle,
            mode,
            alignment,
            searchable,
            search_prompt,
            hide_back_button,
            back_title,
            background,
            tint,
            custom_content,
            toolbars,
        },
    )))
}

#[inline(never)]
pub(super) fn lower_navigation_stack_component(
    inv: ast::ComponentInvocation,
    cx: &SemanticContext<'_>,
) -> Result<Node, CompileError> {
    let symbols = cx.symbols;
    let screen_ids = cx.screen_ids;
    let functions = cx.functions;
    let allow_navigation_stack = cx.allow_navigation_stack;

    let span = inv.span;
    let mut args = inv.arguments;
    let root = take_required_arg(&mut args, &inv.name, "root", span)?;
    let show_navigation_bar = optional_bool(
        args.remove("showNavigationBar"),
        true,
        "NavigationStack showNavigationBar",
    )?;
    let title_mode = match args.remove("titleMode") {
        Some(ast::Expr::Name(name, _)) if name == "Inline" => nexa_ir::NavigationTitleMode::Inline,
        Some(ast::Expr::Name(name, _)) if name == "Large" => nexa_ir::NavigationTitleMode::Large,
        Some(value) => {
            return Err(CompileError::new(
                value.span(),
                "NavigationStack titleMode must be `Inline` or `Large`",
            ));
        }
        None => nexa_ir::NavigationTitleMode::default(),
    };
    let title_alignment = match args.remove("titleAlignment") {
        Some(ast::Expr::Name(name, _)) if name == "Automatic" => {
            nexa_ir::NavigationTitleAlignment::Automatic
        }
        Some(ast::Expr::Name(name, _)) if name == "Leading" => {
            nexa_ir::NavigationTitleAlignment::Leading
        }
        Some(ast::Expr::Name(name, _)) if name == "Center" => {
            nexa_ir::NavigationTitleAlignment::Center
        }
        Some(value) => {
            return Err(CompileError::new(
                value.span(),
                "NavigationStack titleAlignment must be `Automatic`, `Leading`, or `Center`",
            ));
        }
        None => nexa_ir::NavigationTitleAlignment::default(),
    };
    let (root, arguments) = ast::split_navigation_target(root);
    if !allow_navigation_stack {
        return Err(CompileError::new(
            span,
            "NavigationStack is only allowed at the app body or at the root of an AppBottomBar tab",
        ));
    }
    let root = lower_screen_target(
        &root,
        arguments,
        screen_ids,
        symbols,
        functions,
        cx.type_registries(),
        "NavigationStack root",
    )?;
    Ok(Node::NavigationStack {
        root: root.0,
        arguments: root.1,
        show_navigation_bar,
        title_mode,
        title_alignment,
    })
}

#[inline(never)]
pub(super) fn lower_navigation_split_view_component(
    inv: ast::ComponentInvocation,
    cx: &SemanticContext<'_>,
) -> Result<Node, CompileError> {
    let symbols = cx.symbols;
    let child_cx = cx.with_navigation(false, cx.allow_navigation_back);

    let span = inv.span;
    let mut args = inv.arguments;
    let detail_visible = take_required_arg(&mut args, &inv.name, "detailVisible", span)?;
    let detail_visible = require_mutable_binding(
        &detail_visible,
        &Type::Bool,
        symbols,
        span,
        "NavigationSplitView detailVisible",
    )?;
    let ast::ChildBody::SplitPanes { sidebar, detail } = inv.children else {
        return Err(child_mismatch(span));
    };
    Ok(Node::NavigationSplitView {
        detail_visible,
        sidebar: lower_nodes(sidebar, &child_cx)?,
        detail: lower_nodes(detail, &child_cx)?,
    })
}

pub(super) fn lower_navigation_presentation(
    presentation: Option<ast::Expr>,
    detents: Option<ast::Expr>,
    span: nexa_diagnostics::Span,
    context: &str,
) -> Result<(nexa_ir::NavigationPresentation, Vec<f32>), CompileError> {
    let presentation = match presentation {
        Some(ast::Expr::Name(name, _)) if name == "Card" => nexa_ir::NavigationPresentation::Card,
        Some(ast::Expr::Name(name, _)) if name == "Sheet" => nexa_ir::NavigationPresentation::Sheet,
        Some(ast::Expr::Name(name, _)) if name == "FullScreen" => {
            nexa_ir::NavigationPresentation::FullScreen
        }
        Some(value) => {
            return Err(CompileError::new(
                value.span(),
                format!("{context} presentation must be `Card`, `Sheet`, or `FullScreen`"),
            ));
        }
        None => nexa_ir::NavigationPresentation::Card,
    };
    let detents = match detents {
        Some(expr) => {
            if presentation != nexa_ir::NavigationPresentation::Sheet {
                return Err(CompileError::new(
                    span,
                    format!("{context} `detents` is only valid with `presentation: Sheet`"),
                ));
            }
            bottom_sheet_detents(Some(expr))?
        }
        None => Vec::new(),
    };
    Ok((presentation, detents))
}

#[inline(never)]
pub(super) fn lower_navigation_link_component(
    inv: ast::ComponentInvocation,
    cx: &SemanticContext<'_>,
) -> Result<Node, CompileError> {
    let symbols = cx.symbols;
    let screen_ids = cx.screen_ids;
    let functions = cx.functions;
    let child_cx = cx.with_navigation(false, cx.allow_navigation_back);

    let span = inv.span;
    let mut args = inv.arguments;
    let destination = take_required_arg(&mut args, &inv.name, "destination", span)?;
    let guard = args.remove("when");
    let presentation_arg = args.remove("presentation");
    let detents_arg = args.remove("detents");
    let (presentation, detents) =
        lower_navigation_presentation(presentation_arg, detents_arg, span, "NavigationLink")?;
    let (destination, arguments) = ast::split_navigation_target(destination);
    let children = match inv.children {
        ast::ChildBody::Nodes(children) => children,
        _ => return Err(child_mismatch(span)),
    };
    let destination = lower_screen_target(
        &destination,
        arguments,
        screen_ids,
        symbols,
        functions,
        cx.type_registries(),
        "NavigationLink destination",
    )
    .map_err(|error| {
        if screen_ids.is_empty() {
            CompileError::new(span, "NavigationLink requires declared app screens")
        } else {
            error
        }
    })?;
    let guard = guard
        .map(|guard| {
            super::super::properties::lower_bool_property(
                guard,
                "NavigationLink when",
                &cx.exprs(false),
            )
        })
        .transpose()?;
    let lowered_children = lower_nodes(children, &child_cx)?;
    Ok(Node::NavigationLink {
        destination: destination.0,
        arguments: destination.1,
        guard,
        presentation,
        detents,
        children: lowered_children,
    })
}

#[inline(never)]
pub(super) fn lower_link_component(
    inv: ast::ComponentInvocation,
    cx: &SemanticContext<'_>,
) -> Result<Node, CompileError> {
    let child_cx = cx.with_navigation(false, cx.allow_navigation_back);

    let span = inv.span;
    let mut args = inv.arguments;
    let url = take_required_arg(&mut args, &inv.name, "url", span)?;
    let children = match inv.children {
        ast::ChildBody::Nodes(children) => children,
        _ => return Err(child_mismatch(span)),
    };
    let lowered_url = super::super::properties::lower_property_expr(
        &url,
        &Type::String,
        "String",
        "Link url",
        &cx.exprs(false),
    )?;
    if let ast::Expr::String(value, _) = &url
        && !is_link_url(value)
    {
        return Err(CompileError::new(
            span,
            "Link URL must include a valid absolute scheme (for example `https://` or `mailto:`)",
        ));
    }
    let children = lower_nodes(children, &child_cx)?;
    Ok(Node::Link {
        url: lowered_url,
        children,
    })
}
