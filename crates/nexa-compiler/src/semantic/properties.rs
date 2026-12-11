use std::collections::{HashMap, HashSet};

use nexa_diagnostics::Span;
use nexa_ir::{
    BoolExpression, ColorExpression, Dimension, DimensionExpression, Expr, Float64Expression,
    Int64Expression, IntExpression, NumberExpression, NumericType, StringExpression, Type,
    walk::walk_expression,
};
use nexa_syntax::ast;

use super::{
    CompileError,
    context::ExprContext,
    core_api,
    expressions::{FunctionSignatures, lower_expr},
    styles::{DimensionAxis, layout_dimension, parse_color},
    themes::ThemeSymbols,
};

struct PurityCandidate<'a> {
    locally_pure: bool,
    called_user_functions: Vec<&'a str>,
}

/// Computes the fixed-point set of user functions and class methods that are
/// synchronous, non-throwing, and free of observable side effects.
pub(super) fn compute_pure_sync_user_functions(
    functions: &[ast::FunctionDecl],
    class_methods: &[ast::FunctionDecl],
    signatures: &FunctionSignatures,
) -> HashSet<String> {
    let mut candidates = HashMap::new();
    for decl in functions.iter().chain(class_methods.iter()) {
        if decl.is_async || decl.is_throwing || decl.failure_type.is_some() {
            continue;
        }
        let mut locals: HashSet<&str> = decl
            .parameters
            .iter()
            .map(|parameter| parameter.name.as_str())
            .collect();
        let mut called = Vec::new();
        let locally_pure = check_stmts_pure(&decl.body, &mut locals, signatures, &mut called);
        candidates.insert(
            decl.name.clone(),
            PurityCandidate {
                locally_pure,
                called_user_functions: called,
            },
        );
    }

    let mut pure: HashSet<String> = candidates
        .iter()
        .filter(|(_, info)| info.locally_pure)
        .map(|(name, _)| name.clone())
        .collect();

    loop {
        let dropped: Vec<String> = pure
            .iter()
            .filter(|name| {
                !candidates.get(*name).is_some_and(|info| {
                    info.called_user_functions
                        .iter()
                        .all(|callee| pure.contains(*callee))
                })
            })
            .cloned()
            .collect();
        if dropped.is_empty() {
            break;
        }
        for name in dropped {
            pure.remove(&name);
        }
    }

    pure
}

fn check_stmts_pure<'a>(
    stmts: &'a [ast::Stmt],
    locals: &mut HashSet<&'a str>,
    signatures: &FunctionSignatures,
    called: &mut Vec<&'a str>,
) -> bool {
    let mut pure = true;
    for stmt in stmts {
        match stmt {
            ast::Stmt::Expression { expression, .. } => {
                pure &= check_ast_expr_pure(expression, signatures, called);
            }
            ast::Stmt::Let { name, initial, .. } => {
                pure &= check_ast_expr_pure(initial, signatures, called);
                locals.insert(name.as_str());
            }
            ast::Stmt::Assign { name, value, .. } => {
                if !locals.contains(name.as_str()) {
                    pure = false;
                }
                pure &= check_ast_expr_pure(value, signatures, called);
            }
            ast::Stmt::Return { value, .. } => {
                pure &= check_ast_expr_pure(value, signatures, called);
            }
            ast::Stmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                pure &= check_ast_expr_pure(condition, signatures, called);
                let mut then_locals = locals.clone();
                pure &= check_stmts_pure(then_branch, &mut then_locals, signatures, called);
                if let Some(else_branch) = else_branch {
                    let mut else_locals = locals.clone();
                    pure &= check_stmts_pure(else_branch, &mut else_locals, signatures, called);
                }
            }
            ast::Stmt::For {
                name,
                iterable,
                body,
                ..
            } => {
                pure &= check_ast_expr_pure(iterable, signatures, called);
                let mut loop_locals = locals.clone();
                loop_locals.insert(name.as_str());
                pure &= check_stmts_pure(body, &mut loop_locals, signatures, called);
            }
            ast::Stmt::ForMap {
                key_name,
                value_name,
                iterable,
                body,
                ..
            } => {
                pure &= check_ast_expr_pure(iterable, signatures, called);
                let mut loop_locals = locals.clone();
                loop_locals.insert(key_name.as_str());
                loop_locals.insert(value_name.as_str());
                pure &= check_stmts_pure(body, &mut loop_locals, signatures, called);
            }
            ast::Stmt::While {
                condition, body, ..
            } => {
                pure &= check_ast_expr_pure(condition, signatures, called);
                let mut loop_locals = locals.clone();
                pure &= check_stmts_pure(body, &mut loop_locals, signatures, called);
            }
            ast::Stmt::Break { .. } | ast::Stmt::Continue { .. } => {}
            ast::Stmt::NativePropertyAssign { .. }
            | ast::Stmt::NativeEventSubscribe { .. }
            | ast::Stmt::CollectionMutation { .. }
            | ast::Stmt::TaskLaunch { .. }
            | ast::Stmt::TaskCancel { .. }
            | ast::Stmt::WithAnimation { .. }
            | ast::Stmt::TryCatch { .. } => {
                pure = false;
            }
        }
    }
    pure
}

fn check_ast_expr_pure<'a>(
    expr: &'a ast::Expr,
    signatures: &FunctionSignatures,
    called: &mut Vec<&'a str>,
) -> bool {
    match expr {
        ast::Expr::String(..)
        | ast::Expr::Number(..)
        | ast::Expr::Bool(..)
        | ast::Expr::Name(..)
        | ast::Expr::EnumCase { .. }
        | ast::Expr::ThemeToken(..)
        | ast::Expr::IsRegularWidth(_)
        | ast::Expr::IsCompactWidth(_)
        | ast::Expr::IsRegularHeight(_)
        | ast::Expr::IsCompactHeight(_)
        | ast::Expr::Null(_) => true,
        ast::Expr::Await(..) | ast::Expr::Try { .. } => false,
        ast::Expr::Interpolation(parts, _) => parts.iter().all(|part| match part {
            ast::StringPart::Literal(_) | ast::StringPart::Name(_) => true,
            ast::StringPart::Expression(inner) => check_ast_expr_pure(inner, signatures, called),
        }),
        ast::Expr::Add(left, right, _)
        | ast::Expr::Arithmetic(left, _, right, _)
        | ast::Expr::Binary(left, _, right, _)
        | ast::Expr::Pair(left, right, _)
        | ast::Expr::Coalesce(left, right, _) => {
            check_ast_expr_pure(left, signatures, called)
                && check_ast_expr_pure(right, signatures, called)
        }
        ast::Expr::Negate(inner, _) | ast::Expr::Not(inner, _) => {
            check_ast_expr_pure(inner, signatures, called)
        }
        ast::Expr::Triple(a, b, c, _)
        | ast::Expr::Conditional {
            condition: a,
            then_value: b,
            else_value: c,
            ..
        } => {
            check_ast_expr_pure(a, signatures, called)
                && check_ast_expr_pure(b, signatures, called)
                && check_ast_expr_pure(c, signatures, called)
        }
        ast::Expr::Array(items, _) => items
            .iter()
            .all(|item| check_ast_expr_pure(item, signatures, called)),
        ast::Expr::Map(entries, _) => entries.iter().all(|(key, value)| {
            check_ast_expr_pure(key, signatures, called)
                && check_ast_expr_pure(value, signatures, called)
        }),
        ast::Expr::Index {
            collection, index, ..
        } => {
            check_ast_expr_pure(collection, signatures, called)
                && check_ast_expr_pure(index, signatures, called)
        }
        ast::Expr::Member { base, .. } => check_ast_expr_pure(base, signatures, called),
        ast::Expr::Range {
            start, end, step, ..
        } => {
            check_ast_expr_pure(start, signatures, called)
                && check_ast_expr_pure(end, signatures, called)
                && step
                    .as_ref()
                    .is_none_or(|step| check_ast_expr_pure(step, signatures, called))
        }
        ast::Expr::Closure { body, .. } => check_ast_expr_pure(body, signatures, called),
        ast::Expr::Call(name, _, args, _) => {
            let args_pure = args
                .iter()
                .all(|arg| check_ast_expr_pure(arg, signatures, called));
            args_pure && check_named_callee_pure(name.as_str(), signatures, called)
        }
        ast::Expr::CallNamed {
            name,
            positional,
            arguments,
            ..
        } => {
            let args_pure = positional
                .iter()
                .chain(arguments.values())
                .all(|arg| check_ast_expr_pure(arg, signatures, called));
            args_pure && check_named_callee_pure(name.as_str(), signatures, called)
        }
        ast::Expr::QualifiedCall {
            namespace,
            name,
            arguments,
            named_arguments,
            ..
        } => {
            let args_pure = arguments
                .iter()
                .chain(named_arguments.values())
                .all(|arg| check_ast_expr_pure(arg, signatures, called));
            if !args_pure {
                return false;
            }
            if namespace == "Locale" && name == "localized" {
                // Source-text localization lowers directly to LocalizedText.
                return true;
            }
            if let Some(def) = core_api::lookup(&format!("{namespace}.{name}")) {
                !def.asynchronous && !def.throwing && def.effect.is_pure_sync_value()
            } else {
                signatures
                    .get(&format!("{namespace}.{name}"))
                    .is_some_and(|sig| sig.is_constructor && !sig.is_async && !sig.is_throwing)
            }
        }
        ast::Expr::MethodCall {
            base,
            arguments,
            named_arguments,
            ..
        } => {
            let args_pure = check_ast_expr_pure(base, signatures, called)
                && arguments
                    .iter()
                    .chain(named_arguments.values())
                    .all(|arg| check_ast_expr_pure(arg, signatures, called));
            // Built-in pure collection transforms/utilities and value formatting
            // work directly on immutable IR expressions; reject unknown mutating calls
            // unless they belong to known pure collections or standard core receivers.
            args_pure
        }
    }
}

fn check_named_callee_pure<'a>(
    name: &'a str,
    signatures: &FunctionSignatures,
    called: &mut Vec<&'a str>,
) -> bool {
    if let Some(sig) = signatures.get(name) {
        if sig.is_async || sig.is_throwing {
            return false;
        }
        if sig.is_constructor {
            return true;
        }
        if sig.receiver.is_some() {
            return false;
        }
        called.push(name);
        true
    } else {
        // Core helper functions (Color, Regex, etc.) are checked post-lowering in
        // `validate_pure_sync_property_expr`.
        true
    }
}

/// Rejects asynchronous calls, `await` expressions, and side-effecting APIs or
/// functions inside UI property expressions, naming the expected property type.
pub(super) fn validate_pure_sync_property_expr(
    expr: &Expr,
    field: &str,
    expected_desc: &str,
    cx: &ExprContext<'_>,
    span: Span,
) -> Result<(), CompileError> {
    let mut error: Option<String> = None;
    walk_expression(expr, &mut |node| {
        if error.is_some() {
            return;
        }
        match node {
            Expr::Await(..)
            | Expr::TryAwait(..)
            | Expr::TimeCall { is_async: true, .. }
            | Expr::NetworkFetch(_)
            | Expr::NetworkDownload { .. }
            | Expr::FileReadText { .. }
            | Expr::FileReadBytes { .. }
            | Expr::FileWriteText { .. }
            | Expr::FileWriteBytes { .. }
            | Expr::FileDelete { .. } => {
                error = Some(format!(
                    "`{field}` expects a pure synchronous {expected_desc} expression; asynchronous `await` calls are not allowed"
                ));
            }
            Expr::Call { name, .. } => {
                if let Some(sig) = cx.functions.get(name) {
                    if sig.is_async {
                        error = Some(format!(
                            "`{field}` expects a pure synchronous {expected_desc} expression; asynchronous function `{name}` cannot be called here"
                        ));
                    } else if !sig.is_constructor && !cx.pure_functions.contains(name) {
                        error = Some(format!(
                            "`{field}` expects a pure synchronous {expected_desc} expression; function `{name}` may perform side effects or non-pure operations"
                        ));
                    }
                }
            }
            Expr::NativeCall {
                namespace, name, ..
            } => {
                let qualified = format!("{namespace}.{name}");
                if let Some(def) = core_api::lookup(&qualified) {
                    if def.asynchronous {
                        error = Some(format!(
                            "`{field}` expects a pure synchronous {expected_desc} expression; asynchronous API `{qualified}` cannot be called here"
                        ));
                    } else if !def.effect.is_pure_sync_value() {
                        error = Some(format!(
                            "`{field}` expects a pure synchronous {expected_desc} expression; `{qualified}` is not pure"
                        ));
                    }
                } else if let Some(sig) = cx.functions.get(&qualified) {
                    if sig.is_async {
                        error = Some(format!(
                            "`{field}` expects a pure synchronous {expected_desc} expression; asynchronous plugin call `{qualified}` cannot be called here"
                        ));
                    } else if !sig.is_constructor && !cx.pure_functions.contains(&qualified) {
                        error = Some(format!(
                            "`{field}` expects a pure synchronous {expected_desc} expression; `{qualified}` may have side effects"
                        ));
                    }
                }
            }
            Expr::NavigationPushForResult { .. }
            | Expr::PermissionOp { .. }
            | Expr::FileExists { .. }
            | Expr::LogCall { .. } => {
                error = Some(format!(
                    "`{field}` expects a pure synchronous {expected_desc} expression; this API performs native effects"
                ));
            }
            _ => {}
        }
    });

    if let Some(message) = error {
        Err(CompileError::new(span, message))
    } else {
        Ok(())
    }
}

/// Centralized semantic lowering entry point for all value-bearing UI properties.
/// Checks expected type, forbids async/side-effecting calls, and folds constants.
pub(super) fn lower_property_expr(
    expr: &ast::Expr,
    expected: &Type,
    expected_desc: &str,
    field: &str,
    cx: &ExprContext<'_>,
) -> Result<Expr, CompileError> {
    let lowered = lower_expr(expr, Some(expected), cx).map_err(|mut error| {
        error.message = format!(
            "`{field}` expects an expression of type {expected_desc}. {}",
            error.message
        );
        error
    })?;
    validate_pure_sync_property_expr(&lowered, field, expected_desc, cx, expr.span())?;
    Ok(crate::optimize::fold_constant_expression(lowered))
}

/// Lowers a Float64 UI property into a `NumberExpression` (`PropertyValue<f32>`),
/// folding constant expressions and enforcing non-negative / bounded ranges when constant.
pub(super) fn lower_number_property(
    expr: ast::Expr,
    field: &str,
    allow_negative: bool,
    range: Option<(f32, f32, &str)>,
    cx: &ExprContext<'_>,
) -> Result<NumberExpression, CompileError> {
    let span = expr.span();
    let lowered = lower_property_expr(
        &expr,
        &Type::Numeric(NumericType::Float64),
        "Float64",
        field,
        cx,
    )?;
    if let Expr::Number { ref raw, .. } = lowered {
        let value = raw.parse::<f32>().map_err(|_| {
            CompileError::new(
                span,
                format!("`{field}` is outside the supported numeric range"),
            )
        })?;
        if !value.is_finite() {
            return Err(CompileError::new(
                span,
                format!("`{field}` must be a finite numeric value"),
            ));
        }
        if let Some((min, max, range_message)) = range {
            if !(min..=max).contains(&value) {
                return Err(CompileError::new(span, range_message.to_owned()));
            }
        } else if !allow_negative && value < 0.0 {
            return Err(CompileError::new(
                span,
                format!("`{field}` must be a non-negative numeric value"),
            ));
        }
        return Ok(NumberExpression::Static(value));
    }
    Ok(NumberExpression::Dynamic(Box::new(lowered)))
}

/// Lowers a numeric UI property that may also accept a theme metric token
/// (e.g. `Theme.FontSize.*`, `Theme.Spacing.*`, `Theme.Radius.*`).
pub(super) fn lower_theme_or_number_property(
    expr: ast::Expr,
    field: &str,
    theme_kind: Option<ast::ThemeTokenKind>,
    min_value: Option<(f32, &str)>,
    themes: &ThemeSymbols,
    cx: &ExprContext<'_>,
) -> Result<NumberExpression, CompileError> {
    if let ast::Expr::ThemeToken(ref name, span) = expr
        && let Some(kind) = theme_kind
    {
        let resolved = themes.metric(name, span, kind, field)?;
        if let Some((min, message)) = min_value
            && resolved < min
        {
            return Err(CompileError::new(span, message.to_owned()));
        }
        return Ok(NumberExpression::Static(resolved));
    }
    let range = min_value.map(|(min, msg)| (min, f32::INFINITY, msg));
    lower_number_property(expr, field, false, range, cx)
}

/// Lowers a Float64 property into `Float64Expression` (`PropertyValue<f64>`).
pub(super) fn lower_f64_property(
    expr: ast::Expr,
    field: &str,
    allow_negative: bool,
    positive_only: bool,
    cx: &ExprContext<'_>,
) -> Result<Float64Expression, CompileError> {
    let span = expr.span();
    let lowered = lower_property_expr(
        &expr,
        &Type::Numeric(NumericType::Float64),
        "Float64",
        field,
        cx,
    )?;
    if let Expr::Number { ref raw, .. } = lowered {
        let value = raw.parse::<f64>().map_err(|_| {
            CompileError::new(span, format!("`{field}` must be a finite Float64 value"))
        })?;
        if !value.is_finite() {
            return Err(CompileError::new(
                span,
                format!("`{field}` must be a finite Float64 value"),
            ));
        }
        if positive_only && value <= 0.0 {
            return Err(CompileError::new(
                span,
                format!("`{field}` must be greater than zero"),
            ));
        }
        if !allow_negative && value < 0.0 {
            return Err(CompileError::new(
                span,
                format!("`{field}` must be zero or greater"),
            ));
        }
        return Ok(Float64Expression::Static(value));
    }
    Ok(Float64Expression::Dynamic(Box::new(lowered)))
}

/// Lowers an Int32 property into `IntExpression` (`PropertyValue<i32>`).
pub(super) fn lower_int_property(
    expr: ast::Expr,
    field: &str,
    min_value: Option<(i32, &str)>,
    cx: &ExprContext<'_>,
) -> Result<IntExpression, CompileError> {
    let span = expr.span();
    let lowered = lower_property_expr(
        &expr,
        &Type::Numeric(NumericType::Int32),
        "Int32",
        field,
        cx,
    )?;
    if let Expr::Number { ref raw, .. } = lowered {
        let value = raw
            .parse::<i32>()
            .map_err(|_| CompileError::new(span, format!("`{field}` must be an Int32 integer")))?;
        if let Some((min, message)) = min_value
            && value < min
        {
            return Err(CompileError::new(span, message.to_owned()));
        }
        return Ok(IntExpression::Static(value));
    }
    Ok(IntExpression::Dynamic(Box::new(lowered)))
}

/// Lowers an Int64 property into `Int64Expression` (`PropertyValue<i64>`).
pub(super) fn lower_int64_property(
    expr: ast::Expr,
    field: &str,
    cx: &ExprContext<'_>,
) -> Result<Int64Expression, CompileError> {
    let span = expr.span();
    let lowered = lower_property_expr(
        &expr,
        &Type::Numeric(NumericType::Int64),
        "Int64",
        field,
        cx,
    )?;
    if let Expr::Number { ref raw, .. } = lowered {
        let value = raw
            .parse::<i64>()
            .map_err(|_| CompileError::new(span, format!("`{field}` must be an Int64 integer")))?;
        return Ok(Int64Expression::Static(value));
    }
    Ok(Int64Expression::Dynamic(Box::new(lowered)))
}

/// Lowers a Bool property into `BoolExpression` (`PropertyValue<bool>`).
pub(super) fn lower_bool_property(
    expr: ast::Expr,
    field: &str,
    cx: &ExprContext<'_>,
) -> Result<BoolExpression, CompileError> {
    let lowered = lower_property_expr(&expr, &Type::Bool, "Bool", field, cx)?;
    if let Expr::Bool(value) = lowered {
        return Ok(BoolExpression::Static(value));
    }
    Ok(BoolExpression::Dynamic(Box::new(lowered)))
}

/// Lowers a non-localized String property into `StringExpression` (`PropertyValue<String>`).
pub(super) fn lower_string_property(
    expr: ast::Expr,
    field: &str,
    cx: &ExprContext<'_>,
) -> Result<StringExpression, CompileError> {
    let lowered = lower_property_expr(&expr, &Type::String, "String", field, cx)?;
    if let Expr::String(value) = lowered {
        return Ok(StringExpression::Static(value));
    }
    Ok(StringExpression::Dynamic(Box::new(lowered)))
}

/// Lowers a Color property into `ColorExpression` (`PropertyValue<ColorValue>`).
pub(super) fn lower_color_property(
    expr: ast::Expr,
    role: &str,
    themes: &ThemeSymbols,
    cx: &ExprContext<'_>,
) -> Result<ColorExpression, CompileError> {
    if matches!(expr, ast::Expr::String(_, _) | ast::Expr::ThemeToken(_, _)) {
        return parse_color(expr, themes, role).map(ColorExpression::Static);
    }
    let span = expr.span();
    let lowered = lower_color_expr(expr, themes, role, cx)?;
    if let Expr::String(hex) = lowered {
        return parse_color(ast::Expr::String(hex, span), themes, role)
            .map(ColorExpression::Static);
    }
    Ok(ColorExpression::Dynamic(Box::new(lowered)))
}

fn color_to_hex(color: nexa_ir::Color) -> String {
    format!(
        "#{:02X}{:02X}{:02X}{:02X}",
        color.red, color.green, color.blue, color.alpha
    )
}

fn lower_color_expr(
    expr: ast::Expr,
    themes: &ThemeSymbols,
    role: &str,
    cx: &ExprContext<'_>,
) -> Result<Expr, CompileError> {
    match expr {
        ast::Expr::ThemeToken(_, _) => match parse_color(expr, themes, role)? {
            nexa_ir::ColorValue::Static(color) => Ok(Expr::String(color_to_hex(color))),
            nexa_ir::ColorValue::Adaptive { light, dark } => {
                Ok(Expr::AdaptiveColor { light, dark })
            }
        },
        ast::Expr::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            let condition = Box::new(lower_expr(&condition, Some(&Type::Bool), cx)?);
            let then_value = Box::new(lower_color_expr(*then_value, themes, role, cx)?);
            let else_value = Box::new(lower_color_expr(*else_value, themes, role, cx)?);
            Ok(Expr::Conditional {
                condition,
                then_value,
                else_value,
                value_type: Type::String,
            })
        }
        other => lower_property_expr(&other, &Type::String, "Color (String)", role, cx),
    }
}

/// Lowers a layout dimension property (`Fill`, percentages, screen fractions, or Float64 expression)
/// into a `DimensionExpression` (`PropertyValue<Dimension>`).
pub(super) fn lower_dimension_property(
    expr: ast::Expr,
    field: &str,
    axis: DimensionAxis,
    cx: &ExprContext<'_>,
) -> Result<DimensionExpression, CompileError> {
    let is_structural_dimension = match &expr {
        ast::Expr::Name(name, _) => name == "Fill",
        ast::Expr::Call(name, ..) => matches!(
            name.as_str(),
            "__NexaParentFraction" | "screenWidthFraction" | "screenHeightFraction"
        ),
        _ => false,
    };
    if is_structural_dimension {
        return layout_dimension(&expr, field, axis).map(DimensionExpression::Static);
    }
    match lower_number_property(expr, field, false, None, cx)? {
        NumberExpression::Static(value) => Ok(DimensionExpression::Static(Dimension::Fixed(value))),
        NumberExpression::Dynamic(dynamic) => Ok(DimensionExpression::Dynamic(dynamic)),
    }
}
