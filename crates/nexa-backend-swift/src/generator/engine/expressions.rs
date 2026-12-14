use nexa_codegen::names::{function_name, state_name};
use nexa_ir::{
    ArithmeticOp, BinaryOp, BoolExpression, CollectionTransform, CollectionUtilityKind, Expr,
    Float64Expression, Int64Expression, IntExpression, InterpolatedPart, LogMethod, MemberKind,
    NetworkRequest, NumberExpression, NumericType, PermissionOpKind, PluginCodec, StringExpression,
    TimeMethod, TuplePosition, Type, adaptive_layout::LayoutEdge,
};

use super::utils::{number, swift_string, swift_string_content};
use crate::generator::engine::types::swift_type;

pub(crate) fn expression(expr: &Expr) -> String {
    expression_with_locals(expr, &[])
}

pub(crate) fn property_number_expression(value: &NumberExpression) -> String {
    match value {
        NumberExpression::Static(value) => number(*value),
        NumberExpression::Dynamic(value_expr) => {
            format!("CGFloat({})", expression(value_expr))
        }
    }
}

pub(crate) fn property_f64_expression(value: &Float64Expression) -> String {
    match value {
        Float64Expression::Static(value) => value.to_string(),
        Float64Expression::Dynamic(value_expr) => {
            format!("Double({})", expression(value_expr))
        }
    }
}

pub(crate) fn property_int_expression(value: &IntExpression) -> String {
    match value {
        IntExpression::Static(value) => value.to_string(),
        IntExpression::Dynamic(value_expr) => {
            format!("Int({})", expression(value_expr))
        }
    }
}

pub(crate) fn property_int64_expression(value: &Int64Expression) -> String {
    match value {
        Int64Expression::Static(value) => value.to_string(),
        Int64Expression::Dynamic(value_expr) => {
            format!("Int64({})", expression(value_expr))
        }
    }
}

pub(crate) fn property_bool_expression(value: &BoolExpression) -> String {
    match value {
        BoolExpression::Static(value) => value.to_string(),
        BoolExpression::Dynamic(value_expr) => expression(value_expr),
    }
}

pub(crate) fn property_string_expression(value: &StringExpression) -> String {
    match value {
        StringExpression::Static(value) => swift_string(value),
        StringExpression::Dynamic(value_expr) => expression(value_expr),
    }
}

fn expression_with_locals(expr: &Expr, locals: &[String]) -> String {
    let render = |value: &Expr| expression_with_locals(value, locals);
    match expr {
        Expr::This(_) => "self".to_owned(),
        Expr::ComponentRefCreate {
            namespace, name, ..
        } => {
            let reference_type = if namespace == "Nexa" {
                format!("{}Ref", nexa_codegen::names::struct_name(name))
            } else {
                format!("{name}Ref")
            };
            format!("{reference_type}()")
        }
        Expr::String(value) => swift_string(value),
        Expr::AdaptiveColor { light, dark } => format!(
            "(nexaColorScheme == .dark ? \"#{:02X}{:02X}{:02X}{:02X}\" : \"#{:02X}{:02X}{:02X}{:02X}\")",
            dark.red,
            dark.green,
            dark.blue,
            dark.alpha,
            light.red,
            light.green,
            light.blue,
            light.alpha
        ),
        Expr::Interpolation(parts) => {
            let mut value = String::from("\"");
            for part in parts {
                match part {
                    InterpolatedPart::Literal(literal) => {
                        value.push_str(&swift_string_content(literal));
                    }
                    InterpolatedPart::Value(value_expr) => {
                        value.push_str("\\(");
                        value.push_str(&render(value_expr));
                        value.push(')');
                    }
                }
            }
            value.push('"');
            value
        }
        Expr::LocalizedText {
            key,
            value,
            comment,
        } => localized_text_expression(key, value, comment.as_deref(), locals),
        Expr::Located { expression, .. } => render(expression),
        Expr::Bool(value) => value.to_string(),
        Expr::IsRegularWidth => "(nexaHorizontalSizeClass == .regular)".to_owned(),
        Expr::IsCompactWidth => "(nexaHorizontalSizeClass == .compact)".to_owned(),
        Expr::IsRegularHeight => "(nexaVerticalSizeClass == .regular)".to_owned(),
        Expr::IsCompactHeight => "(nexaVerticalSizeClass == .compact)".to_owned(),
        Expr::ScreenWidth => "Double(nexaWindowMetrics.viewportSize.width)".to_owned(),
        Expr::ScreenHeight => "Double(nexaWindowMetrics.viewportSize.height)".to_owned(),
        Expr::NavigationCanGoBack => "(!nexaNavigationPath.wrappedValue.isEmpty)".to_owned(),
        Expr::NavigationPushForResult {
            destination,
            arguments,
            result_type,
        } => {
            let route_case = nexa_codegen::names::navigation_case_name(*destination);
            let mut values = vec!["nexaResultRouteId".to_owned()];
            values.extend(arguments.iter().map(render));
            values.push("nil".to_owned());
            values.push("nil".to_owned());
            values.push("nil".to_owned());
            let target_type = crate::generator::engine::types::swift_type(result_type);
            format!(
                "((await withCheckedContinuation {{ (nexaContinuation: CheckedContinuation<NexaNavigationResultBox, Never>) in let nexaResultRouteId = UUID(); NexaNavigationResultRegistry.shared.register(id: nexaResultRouteId, continuation: nexaContinuation); nexaNavigationPath.wrappedValue.append(NexaNavigationRoute.{route_case}({})) }}).value as? {target_type})",
                values.join(", ")
            )
        }
        Expr::SystemInset(edge) => format!(
            "Double(nexaWindowMetrics.safeInsets.logical(layoutDirection).{})",
            match edge {
                LayoutEdge::Top => "top",
                LayoutEdge::Bottom => "bottom",
                LayoutEdge::Leading => "leading",
                LayoutEdge::Trailing => "trailing",
            }
        ),
        Expr::Number { raw, ty } => match ty {
            NumericType::Float32 => format!("Float({raw})"),
            NumericType::Float64 => format!("Double({raw})"),
            _ => raw.clone(),
        },
        Expr::Local(name, _) => name.clone(),
        Expr::State(name, _) | Expr::AnimatedState(name, _)
            if locals.iter().any(|local| local == name) =>
        {
            name.clone()
        }
        Expr::State(name, _) | Expr::AnimatedState(name, _) => match name.split_once("::") {
            Some((class, property)) => format!(
                "{}.{}",
                nexa_codegen::names::struct_name(class),
                state_name(property)
            ),
            None => state_name(name),
        },
        // AOT payload-enum rendering is not in the portable subset yet.
        Expr::EnumValue {
            enum_name,
            case_name,
        }
        | Expr::EnumPayloadValue {
            enum_name,
            case_name,
            ..
        } => format!(
            "{}.{}",
            nexa_codegen::names::enum_name(enum_name),
            case_name
        ),
        Expr::PluginEnumValue {
            enum_name,
            case_name,
            ..
        } => format!("{enum_name}.{case_name}"),
        Expr::PluginEnumConstructor {
            enum_name,
            case_name,
            payload_names,
            arguments,
            ..
        } => {
            let arguments = payload_names
                .iter()
                .zip(arguments)
                .map(|(name, argument)| format!("{name}: {}", render(argument)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{enum_name}.{case_name}({arguments})")
        }
        Expr::PluginEnumOptionalConstructor {
            enum_name,
            case_name,
            null_case_name,
            payload_name,
            value,
            ..
        } => format!(
            "({}).map {{ {enum_name}.{case_name}({payload_name}: $0) }} ?? {enum_name}.{null_case_name}",
            render(value)
        ),
        Expr::Not(value) => format!("(!{})", render(value)),
        Expr::Null(_) => "nil".to_owned(),
        Expr::Coalesce(left, right) => {
            format!("({} ?? {})", render(left), render(right))
        }
        Expr::Index {
            collection,
            index,
            optional,
            collection_type,
            ..
        } => {
            let index = render(index);
            let is_array = match collection_type {
                Type::Array(_) => true,
                Type::Optional(inner) => matches!(inner.as_ref(), Type::Array(_)),
                _ => false,
            };
            let index = if is_array {
                format!("Int({index})")
            } else {
                index
            };
            if *optional {
                format!("{}?[{index}]", render(collection))
            } else {
                format!("{}[{index}]", render(collection))
            }
        }
        Expr::Range {
            start,
            end,
            inclusive,
            step,
        } => match step {
            Some(step) => format!(
                "stride(from: {}, {}: {}, by: Int({}))",
                range_bound(start, locals),
                if *inclusive { "through" } else { "to" },
                range_bound(end, locals),
                range_bound(step, locals)
            ),
            None => format!(
                "{}{}{}",
                range_bound(start, locals),
                if *inclusive { "..." } else { "..<" },
                range_bound(end, locals)
            ),
        },
        Expr::Member {
            base,
            optional,
            base_type,
            kind,
            ..
        } => {
            if let MemberKind::ClassStaticField(field) = kind {
                let owner = match base_type {
                    Type::Class { name, .. } => nexa_codegen::names::struct_name(name),
                    _ => render(base),
                };
                return format!("{}.{}", owner, nexa_codegen::names::state_name(field));
            }
            let (field, wrap_status_code) = match kind {
                MemberKind::TupleIndex(TuplePosition::First) => (".0".to_owned(), false),
                MemberKind::TupleIndex(TuplePosition::Second) => (".1".to_owned(), false),
                MemberKind::TupleIndex(TuplePosition::Third) => (".2".to_owned(), false),
                MemberKind::StructField(field) => (
                    format!(".{}", nexa_codegen::names::struct_field_name(field)),
                    false,
                ),
                MemberKind::ClassField(field) => (
                    format!(".{}", nexa_codegen::names::state_name(field)),
                    false,
                ),
                MemberKind::ClassStaticField(field) => (
                    format!(".{}", nexa_codegen::names::state_name(field)),
                    false,
                ),
                MemberKind::PluginField(field) => (format!(".{field}"), false),
                MemberKind::NetworkStatusCode => (".statusCode".to_owned(), true),
                MemberKind::NetworkBody => (".text".to_owned(), false),
                MemberKind::CollectionCount => (".count".to_owned(), false),
                MemberKind::CollectionIsEmpty => (".isEmpty".to_owned(), false),
                MemberKind::StringTrimmed => (
                    ".trimmingCharacters(in: .whitespacesAndNewlines)".to_owned(),
                    false,
                ),
                MemberKind::SignalValue => (".value".to_owned(), false),
                MemberKind::ResultIsSuccess => (".isSuccess".to_owned(), false),
                MemberKind::ResultValue => (".value".to_owned(), false),
                MemberKind::ResultError => (".error".to_owned(), false),
            };
            let access = format!(
                "{}{}{}",
                render(base),
                if *optional { "?" } else { "" },
                field
            );
            if matches!(kind, MemberKind::CollectionCount) {
                if *optional {
                    format!("{}.map {{ Int32($0.count) }}", render(base))
                } else {
                    format!("Int32({access})")
                }
            } else if wrap_status_code {
                format!("Int32({access})")
            } else {
                access
            }
        }
        Expr::Array(items) => format!(
            "[{}]",
            items.iter().map(render).collect::<Vec<_>>().join(", ")
        ),
        Expr::Set(items) => format!(
            "[{}]",
            items.iter().map(render).collect::<Vec<_>>().join(", ")
        ),
        Expr::Map(entries) if entries.is_empty() => "[:]".to_owned(),
        Expr::Map(entries) => format!(
            "Dictionary([{}], uniquingKeysWith: {{ _, newValue in newValue }})",
            entries
                .iter()
                .map(|(key, value)| format!("({}, {})", render(key), render(value)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Expr::Pair(first, second) => {
            format!("({}, {})", render(first), render(second))
        }
        Expr::Triple(first, second, third) => {
            format!("({}, {}, {})", render(first), render(second), render(third))
        }
        Expr::Call {
            name,
            arguments,
            return_type,
            is_async,
            is_throwing,
            is_constructor,
            ..
        } => {
            let callee = if *is_constructor {
                swift_type(return_type)
            } else if let Some((class_name, method_name)) = name.split_once('.') {
                format!(
                    "{}.{}",
                    nexa_codegen::names::struct_name(class_name),
                    nexa_codegen::names::function_name(method_name)
                )
            } else {
                function_name(name)
            };
            let arguments = if *is_constructor {
                match return_type {
                    Type::Class { .. } => {
                        arguments.iter().map(render).collect::<Vec<_>>().join(", ")
                    }
                    Type::Struct { fields, .. } => arguments
                        .iter()
                        .zip(fields)
                        .map(|(argument, (field, _))| {
                            format!(
                                "{}: {}",
                                nexa_codegen::names::struct_field_name(field),
                                render(argument)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(", "),
                    _ => arguments.iter().map(render).collect::<Vec<_>>().join(", "),
                }
            } else {
                arguments.iter().map(render).collect::<Vec<_>>().join(", ")
            };
            let call = format!("{callee}({arguments})");
            if *is_throwing && !*is_async {
                format!("try {call}")
            } else {
                call
            }
        }
        Expr::CollectionTransform {
            operation,
            collection,
            initial,
            closure,
        } => {
            let collection = render(collection);
            let closure_expression = closure;
            let rendered_closure = render(closure_expression);
            match operation {
                CollectionTransform::Map => format!("{collection}.map {rendered_closure}"),
                CollectionTransform::FlatMap => {
                    format!("{collection}.flatMap {rendered_closure}")
                }
                CollectionTransform::Filter => format!("{collection}.filter {rendered_closure}"),
                CollectionTransform::Reduce => format!(
                    "{collection}.reduce({}, {rendered_closure})",
                    initial
                        .as_deref()
                        .map(render)
                        .unwrap_or_else(|| "0".to_owned())
                ),
                CollectionTransform::SortedBy => {
                    let Expr::Closure { parameters, body } = closure_expression.as_ref() else {
                        return "[]".to_owned();
                    };
                    let Some(parameter) = parameters.first() else {
                        return "[]".to_owned();
                    };
                    let key = expression_with_locals(body, parameters);
                    let lhs_key = replace_identifier(&key, parameter, "nexaLeft");
                    let rhs_key = replace_identifier(&key, parameter, "nexaRight");
                    format!(
                        "{collection}.sorted {{ nexaLeft, nexaRight in {lhs_key} < {rhs_key} }}"
                    )
                }
                CollectionTransform::GroupedBy => {
                    format!("nexaGroupByStable({collection}, by: {rendered_closure})")
                }
            }
        }
        Expr::CollectionUtility {
            operation,
            collection,
            start,
            end,
            inclusive,
            ..
        } => {
            let collection = render(collection);
            match operation {
                CollectionUtilityKind::Random => format!("{collection}.randomElement()"),
                CollectionUtilityKind::First => format!("{collection}.first"),
                CollectionUtilityKind::Last => format!("{collection}.last"),
                CollectionUtilityKind::Shuffled => format!("{collection}.shuffled()"),
                CollectionUtilityKind::Reverse => format!("Array({collection}.reversed())"),
                CollectionUtilityKind::Slice => {
                    let start = start
                        .as_deref()
                        .map(render)
                        .unwrap_or_else(|| "0".to_owned());
                    let end = end.as_deref().map(render).unwrap_or_else(|| "0".to_owned());
                    let range = if *inclusive {
                        format!("Int({start})...Int({end})")
                    } else {
                        format!("Int({start})..<Int({end})")
                    };
                    format!("Array({collection}[{range}])")
                }
                CollectionUtilityKind::Take => {
                    let count = end.as_deref().map(render).unwrap_or_else(|| "0".to_owned());
                    format!("Array({collection}.prefix(max(0, Int({count}))))")
                }
                CollectionUtilityKind::Appending => {
                    let value = end
                        .as_deref()
                        .map(render)
                        .unwrap_or_else(|| "nil".to_owned());
                    format!("{collection} + [{value}]")
                }
            }
        }
        Expr::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => format!(
            "({} ? {} : {})",
            render(condition),
            render(then_value),
            render(else_value)
        ),
        Expr::Selection {
            value,
            cases,
            else_value,
            value_type,
        } => {
            let mut output = format!(
                "({{ () -> {} in switch {} {{",
                swift_type(value_type),
                render(value)
            );
            for case in cases {
                output.push_str(&format!(
                    " case {}: return {}",
                    render(&case.value),
                    render(&case.result)
                ));
            }
            if let Some(else_value) = else_value {
                output.push_str(&format!(" default: return {}", render(else_value)));
            }
            output.push_str(" } })()");
            output
        }
        Expr::TimeCall {
            method, arguments, ..
        } => time_call(*method, arguments, locals),
        Expr::LogCall { method, message } => {
            let severity = match method {
                LogMethod::Info => "INFO",
                LogMethod::Warning => "WARNING",
                LogMethod::Error => "ERROR",
            };
            format!("NSLog(\"[Nexa][{severity}] %@\", {})", render(message))
        }
        Expr::Closure { parameters, body } => {
            let body = expression_with_locals(body, parameters);
            format!("{{ {} in {} }}", parameters.join(", "), body)
        }
        Expr::NativeCall {
            receiver,
            namespace,
            name,
            arguments,
            codecs,
            is_async,
            is_throwing,
            ..
        } => native_call(
            receiver.as_deref(),
            namespace,
            name,
            arguments,
            codecs,
            locals,
            *is_async,
            *is_throwing,
        ),
        Expr::NetworkFetch(request) => render_network_request(request, None, None, locals),
        Expr::NetworkDownload {
            destination,
            request,
            append_on_206,
        } => render_network_request(request, Some(destination), Some(append_on_206), locals),
        Expr::PathJoin { path, component } => {
            format!("NexaPath.join({}, {})", render(path), render(component))
        }
        Expr::FileExists { path } => format!("NexaFile.exists({})", render(path)),
        Expr::FileReadText { path } => format!("NexaFile.readText({})", render(path)),
        Expr::FileReadBytes { path } => format!("NexaFile.read({})", render(path)),
        Expr::FileWriteText { path, contents } => format!(
            "NexaFile.writeText({}, to: {})",
            render(contents),
            render(path)
        ),
        Expr::FileWriteBytes { path, contents } => {
            format!("NexaFile.write({}, to: {})", render(contents), render(path))
        }
        Expr::FileDelete { path } => format!("NexaFile.delete({})", render(path)),
        // `Data` conversions stay in the standard library: no generated
        // runtime support, and no intermediate array for `fromText`.
        Expr::BytesFromText { text } => format!("Data({}.utf8)", render(text)),
        Expr::BytesFromArray { values } => format!("Data({})", render(values)),
        Expr::BytesCount { bytes } => format!("Int32({}.count)", render(bytes)),
        Expr::PermissionOp { op, permission } => {
            let method = match op {
                PermissionOpKind::Status => "status",
                PermissionOpKind::Request => "request",
            };
            format!("NexaPermissions.{method}({})", render(permission))
        }
        Expr::Await(value) => {
            if matches!(value.as_ref(), Expr::NavigationPushForResult { .. }) {
                render(value)
            } else if value.is_throwing_call() {
                format!("(try await {})", render(value))
            } else {
                format!("(await {})", render(value))
            }
        }
        Expr::TryAwait(value) => format!("(try await {})", render(value)),
        Expr::Add(left, right, ty) => {
            let operator = if matches!(ty, NumericType::Float32 | NumericType::Float64) {
                "+"
            } else {
                "&+"
            };
            format!("({} {operator} {})", render(left), render(right))
        }
        Expr::Concat(left, right) => {
            format!("({} + {})", render(left), render(right))
        }
        Expr::Arithmetic {
            op,
            left,
            right,
            ty,
        } => {
            let floating = matches!(ty, NumericType::Float32 | NumericType::Float64);
            let signed_integer = matches!(
                ty,
                NumericType::Int8 | NumericType::Int16 | NumericType::Int32 | NumericType::Int64
            );
            let left = render(left);
            let right = render(right);
            if signed_integer {
                match op {
                    ArithmeticOp::Divide => {
                        return format!(
                            "({left}.dividedReportingOverflow(by: {right}).partialValue)"
                        );
                    }
                    ArithmeticOp::Remainder => {
                        return format!(
                            "({left}.remainderReportingOverflow(dividingBy: {right}).partialValue)"
                        );
                    }
                    _ => {}
                }
            }
            if floating && matches!(op, ArithmeticOp::Remainder) {
                return format!("({left}.truncatingRemainder(dividingBy: {right}))");
            }
            let operator = match op {
                ArithmeticOp::Subtract if !floating => "&-",
                ArithmeticOp::Subtract => "-",
                ArithmeticOp::Multiply if !floating => "&*",
                ArithmeticOp::Multiply => "*",
                ArithmeticOp::Divide => "/",
                ArithmeticOp::Remainder => "%",
            };
            format!("({left} {operator} {right})")
        }
        Expr::Negate { value, ty } => {
            let operator = if matches!(ty, NumericType::Float32 | NumericType::Float64) {
                "-"
            } else {
                "0 &- "
            };
            if operator == "-" {
                format!("(-{})", render(value))
            } else {
                format!("({operator}{})", render(value))
            }
        }
        Expr::Binary { op, left, right } => format!(
            "({} {} {})",
            render(left),
            binary_operator(*op),
            render(right)
        ),
        Expr::Contains {
            value,
            collection,
            collection_type,
        } => {
            let collection = render(collection);
            if matches!(collection_type, Type::String) {
                return format!(
                    "{}.localizedCaseInsensitiveContains({})",
                    collection,
                    render(value)
                );
            }
            let receiver = if matches!(collection_type, Type::Map(_, _)) {
                format!("{}.keys", collection)
            } else {
                collection
            };
            format!("{}.contains({})", receiver, render(value))
        }
        Expr::ResultOk { value, .. } => format!(".success({})", render(value)),
        Expr::ResultErr { error, .. } => format!(".failure({})", render(error)),
        Expr::Try { expr, .. } => format!("try {}.get()", render(expr)),
        Expr::Icon(spec) => crate::generator::components::system_icons::spec(spec),
        Expr::IconWith {
            base,
            description,
            size,
            color,
            layer_colors,
        } => {
            let mut args = Vec::new();
            if let Some(description) = description {
                args.push(format!("description: {}", swift_string(description)));
            }
            if let Some(size) = size {
                args.push(format!("size: {}", property_number_expression(size)));
            }
            if let Some(color) = color {
                args.push(format!(
                    "tint: {}",
                    crate::generator::colors::expression_for_color(color)
                ));
            }
            if !layer_colors.is_empty() {
                args.push(format!(
                    "layerColors: [{}]",
                    layer_colors
                        .iter()
                        .map(crate::generator::colors::expression_for_color)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if args.is_empty() {
                render(base)
            } else {
                format!("({}).withOverrides({})", render(base), args.join(", "))
            }
        }
    }
}

fn localized_text_expression(
    key: &str,
    value: &Expr,
    comment: Option<&str>,
    locals: &[String],
) -> String {
    let comment = swift_string(comment.unwrap_or(""));
    let fallback =
        nexa_ir::localization::apple_format_value(value).unwrap_or_else(|| key.to_owned());
    let catalog_key =
        nexa_ir::localization::apple_catalog_key(value).unwrap_or_else(|| key.to_owned());
    let localized = format!(
        "NexaLocale.localizedString(key: {}, value: {}, comment: {})",
        swift_string(&catalog_key),
        swift_string(&fallback),
        comment
    );
    let arguments = nexa_ir::localization::interpolation_arguments(value)
        .into_iter()
        .map(|argument| {
            let rendered = expression_with_locals(argument, locals);
            if nexa_ir::localization::is_numeric_argument(argument) {
                format!("{rendered} as CVarArg")
            } else {
                format!("String(describing: {rendered}) as CVarArg")
            }
        })
        .collect::<Vec<_>>();
    if arguments.is_empty() {
        localized
    } else {
        format!(
            "String(format: {localized}, locale: NexaLocale.formatLocale, arguments: [{}])",
            arguments.join(", ")
        )
    }
}

/// A core clock call. Every one is a direct platform call: a system clock, a
/// monotonic counter, or the generated ISO 8601 helpers.
fn time_call(method: TimeMethod, arguments: &[Expr], locals: &[String]) -> String {
    let rendered = arguments
        .iter()
        .map(|argument| expression_with_locals(argument, locals))
        .collect::<Vec<_>>();
    let first = rendered.first().cloned().unwrap_or_else(|| "0".to_owned());
    match method {
        TimeMethod::Now => "Int64((Date().timeIntervalSince1970 * 1000).rounded())".to_owned(),
        // `uptimeNanoseconds` is a `UInt64` that only overflows after ~584
        // years of uptime, so the reinterpretation is the direct spelling.
        TimeMethod::Monotonic => {
            "Int64(bitPattern: DispatchTime.now().uptimeNanoseconds)".to_owned()
        }
        TimeMethod::Elapsed => format!(
            "(Int64(bitPattern: DispatchTime.now().uptimeNanoseconds) - {})",
            rendered.first().cloned().unwrap_or_else(|| "0".to_owned())
        ),
        TimeMethod::ElapsedSeconds => format!(
            "(Double(Int64(bitPattern: DispatchTime.now().uptimeNanoseconds) - {}) / 1_000_000_000.0)",
            rendered.first().cloned().unwrap_or_else(|| "0".to_owned())
        ),
        // The surrounding `Await` writes `try await`; a sleep is the one method
        // that needs it, because cancelling the task throws out of `Task.sleep`.
        TimeMethod::Sleep => {
            let milliseconds = rendered.first().cloned().unwrap_or_else(|| "0".to_owned());
            format!("Task.sleep(nanoseconds: UInt64(max(0, {milliseconds})) &* 1_000_000)")
        }
        TimeMethod::Iso8601 => {
            format!(
                "nexaIso8601({})",
                rendered.first().cloned().unwrap_or_default()
            )
        }
        TimeMethod::Iso8601ToMillis => {
            format!(
                "nexaIso8601ToMillis({})",
                rendered.first().cloned().unwrap_or_default()
            )
        }
        TimeMethod::StartOfDay => {
            format!("nexaStartOfDay({first})")
        }
        TimeMethod::AddCalendarDays => {
            let days = rendered.get(1).cloned().unwrap_or_else(|| "0".to_owned());
            format!("nexaAddCalendarDays({first}, {days})")
        }
        TimeMethod::LocalizedDate => format!(
            "DateFormatter.localizedString(from: Date(timeIntervalSince1970: Double({first}) / 1000.0), dateStyle: .short, timeStyle: .none)"
        ),
        TimeMethod::LocalizedLongDate => {
            let locale = rendered
                .get(1)
                .cloned()
                .unwrap_or_else(|| "\"en\"".to_owned());
            format!("nexaLocalizedLongDate({first}, {locale})")
        }
        TimeMethod::LocalizedTime => format!(
            "DateFormatter.localizedString(from: Date(timeIntervalSince1970: Double({first}) / 1000.0), dateStyle: .none, timeStyle: .short)"
        ),
        TimeMethod::LocalizedDateTime => format!(
            "DateFormatter.localizedString(from: Date(timeIntervalSince1970: Double({first}) / 1000.0), dateStyle: .short, timeStyle: .short)"
        ),
        TimeMethod::Format => {
            let pattern = rendered
                .get(1)
                .cloned()
                .unwrap_or_else(|| "\"\"".to_owned());
            format!("nexaFormatDate({first}, {pattern})")
        }
        TimeMethod::FormatDuration => format!("nexaFormatDuration({first})"),
    }
}

#[allow(clippy::too_many_arguments)]
fn native_call(
    receiver: Option<&Expr>,
    namespace: &str,
    name: &str,
    arguments: &[(String, Expr)],
    codecs: &[PluginCodec],
    locals: &[String],
    is_async: bool,
    is_throwing: bool,
) -> String {
    let mut rendered = arguments
        .iter()
        .map(|(_, value)| expression_with_locals(value, locals))
        .collect::<Vec<_>>();
    if namespace == "Storage"
        && let Some(codec) = codecs.first()
    {
        let key = rendered.first().map(String::as_str).unwrap_or("\"\"");
        let codec_name = nexa_codegen::value::json_codec_name(&codec.ty);
        return match name {
            "get" => format!("nexaStorageGetJson({key}, using: {codec_name}.self)"),
            "set" => {
                let value = rendered.get(1).map(String::as_str).unwrap_or("nil");
                format!(
                    "NexaStorage.setJson({key}, nexaJsonStringify({value}, using: {codec_name}.self))"
                )
            }
            _ => format!("NexaStorage.unsupportedTypedCall_{name}()"),
        };
    }
    if namespace == "Json" {
        let raw_or_value = rendered.first().map(String::as_str).unwrap_or("\"\"");
        if let Some(codec) = codecs.first() {
            let codec_name = nexa_codegen::value::json_codec_name(&codec.ty);
            return match name {
                "parse" => format!("nexaJsonParse({raw_or_value}, using: {codec_name}.self)"),
                "stringify" => {
                    format!("nexaJsonStringify({raw_or_value}, using: {codec_name}.self)")
                }
                _ => format!("nexaInvalidJsonCall_{name}()"),
            };
        }
    }
    // A generic plugin call carries its value codecs as trailing closures, so
    // the bound type never appears as a string in the generated code.
    for codec in codecs {
        if codec.row_mapper {
            if let Some(mapper) = plugin_row_mapper(&codec.ty) {
                rendered.push(mapper);
            }
            continue;
        }
        let function = nexa_codegen::value::codec_name(
            &codec.ty,
            if codec.decodes {
                nexa_codegen::value::Direction::Read
            } else {
                nexa_codegen::value::Direction::Write
            },
        );
        rendered.push(if codec.decodes {
            format!("{{ reader in {function}(reader) }}")
        } else {
            format!("{{ item, writer in {function}(item, into: writer) }}")
        });
    }
    if let Some(receiver) = receiver {
        if namespace == "NexaFastListRef" || namespace == "NexaScrollViewRef" {
            let rendered_receiver = expression_with_locals(receiver, locals);
            let call = match name {
                "scrollToIndex" => format!(
                    "{rendered_receiver}.scrollToIndex({}, animated: {}, viewPosition: {})",
                    rendered.first().map(String::as_str).unwrap_or("0"),
                    rendered.get(1).map(String::as_str).unwrap_or("true"),
                    rendered.get(2).map(String::as_str).unwrap_or("0.0"),
                ),
                "scrollToTop" | "scrollToEnd" => format!(
                    "{rendered_receiver}.{name}(animated: {})",
                    rendered.first().map(String::as_str).unwrap_or("true"),
                ),
                "scrollToOffset" => format!(
                    "{rendered_receiver}.scrollToOffset({}, animated: {})",
                    rendered.first().map(String::as_str).unwrap_or("0.0"),
                    rendered.get(1).map(String::as_str).unwrap_or("true"),
                ),
                _ => format!("{rendered_receiver}.{name}({})", rendered.join(", ")),
            };
            return if is_throwing && !is_async {
                format!("try {call}")
            } else {
                call
            };
        }
        if namespace == "Regex" {
            let rendered_receiver = expression_with_locals(receiver, locals);
            let arguments = match name {
                "matches" | "find" | "findAll" => rendered
                    .first()
                    .map(|text| format!("({text})"))
                    .unwrap_or_else(|| "(\"\")".to_owned()),
                "replace" => format!(
                    "({}, with: {})",
                    rendered.first().map(String::as_str).unwrap_or("\"\""),
                    rendered.get(1).map(String::as_str).unwrap_or("\"\"")
                ),
                _ => format!("({})", rendered.join(", ")),
            };
            return format!("{rendered_receiver}.{name}{arguments}");
        }
        if namespace == "__NexaString" {
            let rendered_receiver = expression_with_locals(receiver, locals);
            return match name {
                "trim" => {
                    format!("{rendered_receiver}.trimmingCharacters(in: .whitespacesAndNewlines)")
                }
                "toLowercase" => format!("{rendered_receiver}.lowercased()"),
                "toUppercase" => format!("{rendered_receiver}.uppercased()"),
                "normalizeNFKD" => {
                    format!("{rendered_receiver}.decomposedStringWithCompatibilityMapping")
                }
                "split" => {
                    let delimiter = rendered.first().map(String::as_str).unwrap_or("\" \"");
                    format!("{rendered_receiver}.components(separatedBy: {delimiter})")
                }
                "contains" => {
                    let sub = rendered.first().map(String::as_str).unwrap_or("\"\"");
                    format!("{rendered_receiver}.contains({sub})")
                }
                "startsWith" => {
                    let prefix = rendered.first().map(String::as_str).unwrap_or("\"\"");
                    format!("{rendered_receiver}.hasPrefix({prefix})")
                }
                "endsWith" => {
                    let suffix = rendered.first().map(String::as_str).unwrap_or("\"\"");
                    format!("{rendered_receiver}.hasSuffix({suffix})")
                }
                _ => format!("{rendered_receiver}.{name}()"),
            };
        }
        if namespace == "__NexaMap" {
            let rendered_receiver = expression_with_locals(receiver, locals);
            return match name {
                "get" => {
                    let key = rendered.first().map(String::as_str).unwrap_or("\"\"");
                    format!("{rendered_receiver}[{key}]")
                }
                "contains" => {
                    let key = rendered.first().map(String::as_str).unwrap_or("\"\"");
                    format!("({rendered_receiver}[{key}] != nil)")
                }
                "keys" => format!("Array({rendered_receiver}.keys)"),
                "values" => format!("Array({rendered_receiver}.values)"),
                _ => format!("{rendered_receiver}.{name}()"),
            };
        }
        let native_name = if namespace.starts_with("__NexaUserClass:") || namespace == "Nexa" {
            nexa_codegen::names::function_name(name)
        } else {
            name.to_owned()
        };
        let call = format!(
            "{}.{}({})",
            expression_with_locals(receiver, locals),
            native_name,
            rendered.join(", ")
        );
        return if is_throwing && !is_async {
            format!("try {call}")
        } else {
            call
        };
    }
    match (namespace, name) {
        ("Regex", "new") => format!(
            "NexaRegex(pattern: {})",
            rendered.first().map(String::as_str).unwrap_or("\"\"")
        ),
        ("Regex", "isMatch") => {
            let pattern = rendered.first().map(String::as_str).unwrap_or("\"\"");
            let text = rendered.get(1).map(String::as_str).unwrap_or("\"\"");
            format!("nexaRegexIsMatch({pattern}, in: {text})")
        }
        ("Regex", "matches") => {
            let pattern = rendered.first().map(String::as_str).unwrap_or("\"\"");
            let text = rendered.get(1).map(String::as_str).unwrap_or("\"\"");
            format!("nexaRegexMatches({pattern}, in: {text})")
        }
        ("Regex", "replace") => {
            let pattern = rendered.first().map(String::as_str).unwrap_or("\"\"");
            let text = rendered.get(1).map(String::as_str).unwrap_or("\"\"");
            let replacement = rendered.get(2).map(String::as_str).unwrap_or("\"\"");
            format!("nexaRegexReplace({pattern}, in: {text}, with: {replacement})")
        }
        ("Screen", "lockOrientation") => format!(
            "NexaScreen.lockOrientation({})",
            rendered.first().map(String::as_str).unwrap_or("\"All\"")
        ),
        ("AppIcon", "set") => format!(
            "nexaSetAlternateAppIcon({})",
            rendered.first().map(String::as_str).unwrap_or("nil")
        ),
        ("Network", "isOnline") => "NexaNetwork.isOnline()".to_owned(),
        ("Network", "upload") => format!(
            "NexaNetwork.upload(url: {}, file: {}, fields: {}, headers: {}, timeout: {}, followRedirects: {}, maxResponseBytes: {}, certificatePins: {})",
            rendered.first().map(String::as_str).unwrap_or("\"\""),
            rendered.get(1).map(String::as_str).unwrap_or("\"\""),
            rendered.get(2).map(String::as_str).unwrap_or("[:]"),
            rendered.get(3).map(String::as_str).unwrap_or("[:]"),
            rendered.get(4).map(String::as_str).unwrap_or("30"),
            rendered.get(5).map(String::as_str).unwrap_or("true"),
            rendered.get(6).map(String::as_str).unwrap_or("64 * 1024 * 1024"),
            rendered.get(7).map(String::as_str).unwrap_or("[]"),
        ),
        ("Haptics", "impact") => {
            let style = arguments
                .iter()
                .find(|(argument, _)| argument == "style")
                .and_then(|(_, value)| match value {
                    Expr::String(style) => Some(style.as_str()),
                    _ => None,
                });
            let style = match style {
                Some("Medium") => "medium",
                Some("Heavy") => "heavy",
                _ => "light",
            };
            format!("UIImpactFeedbackGenerator(style: .{style}).impactOccurred()")
        }
        ("Haptics", "notification") => {
            let kind = arguments
                .iter()
                .find(|(argument, _)| argument == "kind")
                .and_then(|(_, value)| match value {
                    Expr::String(kind) => Some(kind.as_str()),
                    _ => None,
                });
            let kind = if kind == Some("Error") { "error" } else { "success" };
            format!("UINotificationFeedbackGenerator().notificationOccurred(.{kind})")
        }
        ("Haptics", "selection") => "UISelectionFeedbackGenerator().selectionChanged()".to_owned(),
        ("Number", "formatCurrency") => format!(
            "nexaFormatCurrency({}, {})",
            rendered.first().map(String::as_str).unwrap_or("0.0"),
            rendered.get(1).map(String::as_str).unwrap_or("\"\"")
        ),
        ("Locale", "currentLanguageCode") => "NexaLocale.currentLanguageCode".to_owned(),
        ("Locale", "preferredLanguageCodes") => "NexaLocale.preferredLanguageCodes".to_owned(),
        ("Locale", "setLanguageOverride") => format!(
            "NexaLocale.setLanguageOverride({})",
            rendered.first().map(String::as_str).unwrap_or("nil")
        ),
        ("Locale", "displayName") => format!(
            "NexaLocale.displayName(languageCode: {})",
            rendered.first().map(String::as_str).unwrap_or("\"und\"")
        ),
        ("Crypto", "sha1") => format!(
            "nexaCryptoSha1({})",
            rendered.first().map(String::as_str).unwrap_or("\"\"")
        ),
        ("Crypto", "sha256") => format!(
            "nexaCryptoSha256({})",
            rendered.first().map(String::as_str).unwrap_or("\"\"")
        ),
        ("Crypto", "sha512") => format!(
            "nexaCryptoSha512({})",
            rendered.first().map(String::as_str).unwrap_or("\"\"")
        ),
        ("Crypto", "hmacSha256") => format!(
            "nexaCryptoHmacSha256({}, {})",
            rendered.first().map(String::as_str).unwrap_or("\"\""),
            rendered.get(1).map(String::as_str).unwrap_or("\"\"")
        ),
        ("Crypto", "randomBytes") => format!(
            "nexaCryptoRandomBytes({})",
            rendered.first().map(String::as_str).unwrap_or("0")
        ),
        ("SecureStorage", "get") => format!(
            "NexaSecureStorage.get({}, {})",
            rendered.first().map(String::as_str).unwrap_or("\"\""),
            rendered.get(1).map(String::as_str).unwrap_or("nil")
        ),
        ("SecureStorage", "set") => format!(
            "NexaSecureStorage.set({}, {}, {})",
            rendered.first().map(String::as_str).unwrap_or("\"\""),
            rendered.get(1).map(String::as_str).unwrap_or("\"\""),
            rendered.get(2).map(String::as_str).unwrap_or("nil")
        ),
        ("SecureStorage", "delete") => format!(
            "NexaSecureStorage.delete({}, {})",
            rendered.first().map(String::as_str).unwrap_or("\"\""),
            rendered.get(1).map(String::as_str).unwrap_or("nil")
        ),
        ("SecureStorage", "clear") => format!(
            "NexaSecureStorage.clear({})",
            rendered.first().map(String::as_str).unwrap_or("nil")
        ),
        ("Storage", "getString") => format!(
            "NexaStorage.getString({})",
            rendered.first().map(String::as_str).unwrap_or("\"\"")
        ),
        ("Storage", "setString") => format!(
            "NexaStorage.setString({}, {})",
            rendered.first().map(String::as_str).unwrap_or("\"\""),
            rendered.get(1).map(String::as_str).unwrap_or("\"\"")
        ),
        ("Storage", "getBool") => format!(
            "NexaStorage.getBool({})",
            rendered.first().map(String::as_str).unwrap_or("\"\"")
        ),
        ("Storage", "setBool") => format!(
            "NexaStorage.setBool({}, {})",
            rendered.first().map(String::as_str).unwrap_or("\"\""),
            rendered.get(1).map(String::as_str).unwrap_or("false")
        ),
        ("Storage", "getInt64") => format!(
            "NexaStorage.getInt64({})",
            rendered.first().map(String::as_str).unwrap_or("\"\"")
        ),
        ("Storage", "setInt64") => format!(
            "NexaStorage.setInt64({}, {})",
            rendered.first().map(String::as_str).unwrap_or("\"\""),
            rendered.get(1).map(String::as_str).unwrap_or("0")
        ),
        ("Storage", "getFloat64") => format!(
            "NexaStorage.getFloat64({})",
            rendered.first().map(String::as_str).unwrap_or("\"\"")
        ),
        ("Storage", "setFloat64") => format!(
            "NexaStorage.setFloat64({}, {})",
            rendered.first().map(String::as_str).unwrap_or("\"\""),
            rendered.get(1).map(String::as_str).unwrap_or("0.0")
        ),
        ("Storage", "delete") => format!(
            "NexaStorage.delete({})",
            rendered.first().map(String::as_str).unwrap_or("\"\"")
        ),
        ("Storage", "clear") => "NexaStorage.clear()".to_owned(),
        ("Clipboard", "setText") => format!(
            "NexaClipboard.setText({})",
            rendered.first().map(String::as_str).unwrap_or("\"\"")
        ),
        ("Clipboard", "getText") => "NexaClipboard.getText()".to_owned(),
        ("Clipboard", "hasText") => "NexaClipboard.hasText()".to_owned(),
        ("Path", path_name) => {
            format!("NexaPath.{path_name}()")
        }
        ("Keyboard", "dismiss") => {
            "UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)".to_owned()
        }
        _ => {
            let call = format!(
                "{}Plugin.shared.{}({})",
                namespace,
                name,
                rendered.join(", ")
            );
            if is_throwing && !is_async {
                format!("try {call}")
            } else {
                call
            }
        }
    }
}

/// Emits a static native row decoder. Column names are resolved once before
/// iteration, and each row reads only the requested typed fields.
fn plugin_row_mapper(ty: &Type) -> Option<String> {
    let Type::Struct { name, fields } = ty else {
        return None;
    };
    let mut setup = Vec::with_capacity(fields.len() + 4);
    let mut values = Vec::with_capacity(fields.len());
    let expected_columns = fields
        .iter()
        .map(|(field, _)| swift_string(field))
        .collect::<Vec<_>>()
        .join(", ");
    setup.push(format!(
        "let nexaExpectedColumns: Set<String> = [{expected_columns}]"
    ));
    setup.push("var nexaColumnIndices: [String: Int32] = [:]".to_owned());
    setup.push("nexaColumnIndices.reserveCapacity(nexaExpectedColumns.count)".to_owned());
    setup.push("var nexaDuplicateColumns = Set<String>()".to_owned());
    setup.push(
        "for (index, name) in columnNames.enumerated() where nexaExpectedColumns.contains(name) {\n        if nexaColumnIndices.updateValue(Int32(index), forKey: name) != nil {\n            nexaDuplicateColumns.insert(name)\n        }\n    }"
            .to_owned(),
    );
    for (index, (field, field_type)) in fields.iter().enumerate() {
        let column = format!("nexaColumn{index}");
        setup.push(format!(
            "guard let {column} = nexaColumnIndices[{}], !nexaDuplicateColumns.contains({}) else {{ throw rowFailure({}) }}",
            swift_string(field),
            swift_string(field),
            swift_string(&format!("Query must select column `{field}` exactly once.")),
        ));
        let (decoded, row_failure) = plugin_swift_decode(field_type, &column, field, index);
        if let Some(row_failure) = row_failure {
            setup.push(row_failure);
        }
        values.push(format!(
            "{}: {decoded}",
            nexa_codegen::names::struct_field_name(field),
        ));
    }
    Some(format!(
        "{{ columnNames, rowFailure throws(Failure) in\n    {}\n    return {{ row throws(Failure) in {}({}) }}\n}}",
        setup.join("\n    "),
        nexa_codegen::names::struct_name(name),
        values.join(", "),
    ))
}

fn plugin_swift_decode(
    ty: &Type,
    index: &str,
    column: &str,
    field_index: usize,
) -> (String, Option<String>) {
    let (optional, value_type) = match ty {
        Type::Optional(inner) => (true, inner.as_ref()),
        other => (false, other),
    };
    let failure = swift_string(&format!("Row field `{column}` has an incompatible value."));
    let row_failure_name = format!("nexaRowFailure{field_index}");
    let row_failure = format!("let {row_failure_name} = rowFailure({failure})");
    let (getter, conversion) = match value_type {
        Type::Bool => ("boolean", None),
        Type::String => ("text", None),
        Type::Bytes => ("bytes", None),
        Type::Numeric(NumericType::Float32) => ("decimal", Some("Float")),
        Type::Numeric(NumericType::Float64) => ("decimal", None),
        Type::Numeric(NumericType::Int8) => ("integer", Some("Int8")),
        Type::Numeric(NumericType::Int16) => ("integer", Some("Int16")),
        Type::Numeric(NumericType::Int32) => ("integer", Some("Int32")),
        Type::Numeric(NumericType::Int64) => ("integer", None),
        Type::Numeric(NumericType::UInt8) => ("integer", Some("UInt8")),
        Type::Numeric(NumericType::UInt16) => ("integer", Some("UInt16")),
        Type::Numeric(NumericType::UInt32) => ("integer", Some("UInt32")),
        Type::Numeric(NumericType::UInt64) => ("integer", Some("UInt64")),
        _ => {
            return (
                format!(
                    "try {{ () throws(Failure) -> {} in throw {row_failure_name} }}()",
                    crate::generator::engine::types::swift_type(ty)
                ),
                Some(row_failure),
            );
        }
    };
    let reader_method = if optional {
        format!("optional{}", capitalize_ascii(getter))
    } else {
        getter.to_owned()
    };
    let read = format!("try row.{reader_method}({index}, {})", swift_string(column));
    match (optional, conversion) {
        (false, Some("Float")) => (format!("Float({read})"), None),
        (true, Some("Float")) => (format!("{read}.map {{ Float($0) }}"), None),
        (false, Some(target)) => (
            format!(
                "try {{ () throws(Failure) -> {} in guard let converted = {target}(exactly: {read}) else {{ throw {row_failure_name} }}; return converted }}()",
                crate::generator::engine::types::swift_type(ty)
            ),
            Some(row_failure),
        ),
        (true, Some(target)) => (
            format!(
                "try {{ () throws(Failure) -> {} in guard let raw = {read} else {{ return nil }}; guard let converted = {target}(exactly: raw) else {{ throw {row_failure_name} }}; return converted }}()",
                crate::generator::engine::types::swift_type(ty)
            ),
            Some(row_failure),
        ),
        (_, None) => (read, None),
    }
}

fn capitalize_ascii(value: &str) -> String {
    let mut characters = value.chars();
    match characters.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + characters.as_str(),
        None => String::new(),
    }
}

/// Renders a validated network request. `destination` is present only for
/// `Network.download`; the format strings match the previous
/// argument-lookup rendering exactly.
fn render_network_request(
    request: &NetworkRequest,
    destination: Option<&Expr>,
    append_on_206: Option<&Expr>,
    locals: &[String],
) -> String {
    let render = |value: &Expr| expression_with_locals(value, locals);
    let body = match request.body.as_deref() {
        None => "nil".to_owned(),
        Some(body) if is_optional_expression(body) => {
            format!("{}.map {{ Data($0.utf8) }}", render(body))
        }
        Some(body) => format!("Data({}.utf8)", render(body)),
    };
    let url = render(&request.url);
    let method = render(&request.method);
    let headers = render(&request.headers);
    let timeout = render(&request.timeout);
    let cache_policy = render(&request.cache_policy);
    let follow_redirects = render(&request.follow_redirects);
    let max_response_bytes = render(&request.max_response_bytes);
    let certificate_pins = render(&request.certificate_pins);
    let append_on_206 = append_on_206
        .map(render)
        .unwrap_or_else(|| "false".to_owned());
    match destination {
        Some(destination) => format!(
            "NexaNetwork.download(url: {url}, destinationPath: {}, method: {method}, body: {body}, headers: {headers}, timeout: {timeout}, cachePolicy: {cache_policy}, followRedirects: {follow_redirects}, maxResponseBytes: Int({max_response_bytes}), certificatePins: {certificate_pins}, appendOn206: {append_on_206})",
            render(destination),
        ),
        None => format!(
            "NexaNetwork.fetch(url: {url}, method: {method}, body: {body}, headers: {headers}, timeout: {timeout}, cachePolicy: {cache_policy}, followRedirects: {follow_redirects}, maxResponseBytes: Int({max_response_bytes}), certificatePins: {certificate_pins})"
        ),
    }
}

fn is_optional_expression(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::State(_, Type::Optional(_))
            | Expr::Member {
                field_type: Type::Optional(_),
                ..
            }
            | Expr::Index {
                element_type: Type::Optional(_),
                ..
            }
            | Expr::Null(_)
    )
}

fn range_bound(expr: &Expr, locals: &[String]) -> String {
    match expr {
        Expr::Number {
            raw,
            ty: NumericType::Int32,
        } => format!("Int32({raw})"),
        _ => expression_with_locals(expr, locals),
    }
}

fn replace_identifier(source: &str, identifier: &str, replacement: &str) -> String {
    if identifier.is_empty() {
        return source.to_owned();
    }
    let bytes = source.as_bytes();
    let identifier_bytes = identifier.as_bytes();
    let mut output = String::with_capacity(source.len());
    let mut index = 0;
    let mut in_string = false;
    let mut escaped = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii()
            && let Some(character) = source[index..].chars().next()
        {
            output.push(character);
            index += character.len_utf8();
            continue;
        }
        if in_string {
            output.push(byte as char);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        if byte == b'"' {
            in_string = true;
            output.push('"');
            index += 1;
            continue;
        }
        let end = index + identifier_bytes.len();
        let before_is_identifier =
            index > 0 && (bytes[index - 1].is_ascii_alphanumeric() || bytes[index - 1] == b'_');
        let after_is_identifier =
            end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
        if !before_is_identifier
            && !after_is_identifier
            && end <= bytes.len()
            && &bytes[index..end] == identifier_bytes
        {
            output.push_str(replacement);
            index = end;
        } else {
            output.push(byte as char);
            index += 1;
        }
    }
    output
}

fn binary_operator(operator: BinaryOp) -> &'static str {
    match operator {
        BinaryOp::And => "&&",
        BinaryOp::Or => "||",
        BinaryOp::Contains => "contains",
        BinaryOp::Equal => "==",
        BinaryOp::NotEqual => "!=",
        BinaryOp::Less => "<",
        BinaryOp::LessEqual => "<=",
        BinaryOp::Greater => ">",
        BinaryOp::GreaterEqual => ">=",
    }
}

pub(crate) fn text_expression(expr: &Expr) -> String {
    match expr {
        Expr::LocalizedText { value, .. } if matches!(value.as_ref(), Expr::String(_)) => {
            expression(value)
        }
        Expr::LocalizedText { .. } => expression(expr),
        Expr::State(_, Type::String)
        | Expr::Member {
            field_type: Type::String,
            ..
        }
        | Expr::Call {
            return_type: Type::String,
            ..
        }
        | Expr::NativeCall {
            return_type: Type::String,
            ..
        }
        | Expr::TimeCall {
            return_type: Type::String,
            ..
        }
        | Expr::Conditional {
            value_type: Type::String,
            ..
        }
        | Expr::Concat(..)
        | Expr::String(_)
        | Expr::Interpolation(_) => expression(expr),
        _ => format!("String(describing: {})", expression(expr)),
    }
}

pub(crate) fn localized_text_view(expr: &Expr, comment: Option<&str>) -> String {
    if let Expr::LocalizedText {
        key,
        value,
        comment: source_comment,
    } = expr
        && matches!(value.as_ref(), Expr::Interpolation(_))
    {
        let localized =
            localized_text_expression(key, value, comment.or(source_comment.as_deref()), &[]);
        return format!("Text({localized})");
    }

    let value = text_expression(expr);
    let source_comment = match expr {
        Expr::LocalizedText {
            comment: Some(source_comment),
            ..
        } => Some(source_comment.as_str()),
        _ => None,
    };
    match comment
        .or(source_comment)
        .filter(|comment| !comment.trim().is_empty())
    {
        Some(comment) => format!("Text({value}, comment: {})", swift_string(comment)),
        None => format!("Text({value})"),
    }
}

#[cfg(test)]
mod tests {
    use super::{PluginCodec, expression, localized_text_view, plugin_row_mapper, text_expression};
    use nexa_ir::{
        ArithmeticOp, CollectionTransform, CollectionUtilityKind, Expr, InterpolatedPart,
        MemberKind, NumericType, TimeMethod, Type,
    };

    #[test]
    fn current_language_code_reads_the_persisted_language_override() {
        let call = Expr::NativeCall {
            receiver: None,
            namespace: "Locale".to_owned(),
            name: "currentLanguageCode".to_owned(),
            arguments: Vec::new(),
            codecs: Vec::new(),
            return_type: Type::String,
            source_span: None,
            is_async: false,
            is_throwing: false,
        };

        assert_eq!(expression(&call), "NexaLocale.currentLanguageCode");
    }

    #[test]
    fn conditional_expressions_use_the_native_ternary_operator() {
        let conditional = Expr::Conditional {
            condition: Box::new(Expr::Bool(true)),
            then_value: Box::new(Expr::String("ready".to_owned())),
            else_value: Box::new(Expr::String("waiting".to_owned())),
            value_type: Type::String,
        };

        assert_eq!(expression(&conditional), "(true ? \"ready\" : \"waiting\")");
        assert_eq!(
            text_expression(&conditional),
            "(true ? \"ready\" : \"waiting\")"
        );
    }

    #[test]
    fn localized_boolean_interpolation_uses_a_formatted_string_value() {
        let expression = Expr::LocalizedText {
            key: "Drag updated: {updated}".to_owned(),
            value: Box::new(Expr::Interpolation(vec![
                InterpolatedPart::Literal("Drag updated: ".to_owned()),
                InterpolatedPart::Value(Box::new(Expr::State(
                    "dragUpdated".to_owned(),
                    Type::Bool,
                ))),
            ])),
            comment: None,
        };

        let generated = localized_text_view(&expression, None);
        assert!(generated.contains("String(format: NexaLocale.localizedString("));
        assert!(generated.contains("String(describing: nexa_dragUpdated) as CVarArg"));
        assert!(!generated.contains("\\(nexa_dragUpdated)"));
    }

    #[test]
    fn localized_numeric_struct_fields_use_numeric_c_var_arg() {
        let video_type = Type::Struct {
            name: "ShortVideo".to_owned(),
            fields: vec![("commentCount".to_owned(), Type::Numeric(NumericType::Int32))],
        };
        let comment_count = Expr::Member {
            base: Box::new(Expr::State("video".to_owned(), video_type.clone())),
            name: "commentCount".to_owned(),
            optional: false,
            base_type: video_type,
            field_type: Type::Numeric(NumericType::Int32),
            kind: MemberKind::StructField("commentCount".to_owned()),
        };
        let localized = Expr::LocalizedText {
            key: "Comments · {commentCount}".to_owned(),
            value: Box::new(Expr::Interpolation(vec![
                InterpolatedPart::Literal("Comments · ".to_owned()),
                InterpolatedPart::Value(Box::new(comment_count)),
            ])),
            comment: None,
        };

        let generated = localized_text_view(&localized, None);
        assert!(generated.contains("nexa_video.nexa_field_commentCount as CVarArg"));
        assert!(!generated.contains("String(describing: nexa_video.nexa_field_commentCount)"));
    }

    #[test]
    fn typed_string_calls_are_not_wrapped_in_string_describing() {
        let call = Expr::Call {
            name: "taskCommentButtonLabel".to_owned(),
            arguments: Vec::new(),
            return_type: Type::String,
            is_async: false,
            is_throwing: false,
            is_constructor: false,
        };

        assert_eq!(text_expression(&call), "nexa_fn_taskCommentButtonLabel()");
    }

    #[test]
    fn trimmed_string_member_uses_foundation_whitespace_and_newline_trimming() {
        let trimmed = Expr::Member {
            base: Box::new(Expr::String(" name ".to_owned())),
            name: "trimmed".to_owned(),
            optional: false,
            base_type: Type::String,
            field_type: Type::String,
            kind: MemberKind::StringTrimmed,
        };
        assert_eq!(
            expression(&trimmed),
            "\" name \".trimmingCharacters(in: .whitespacesAndNewlines)"
        );
    }

    #[test]
    fn optional_plugin_payload_is_mapped_once_and_uses_the_null_case() {
        let mapped = Expr::PluginEnumOptionalConstructor {
            namespace: "SQLite".to_owned(),
            enum_name: "Value".to_owned(),
            case_name: "int64".to_owned(),
            null_case_name: "nullValue".to_owned(),
            payload_name: "value".to_owned(),
            value: Box::new(Expr::State(
                "id".to_owned(),
                Type::Optional(Box::new(Type::Numeric(NumericType::Int64))),
            )),
            return_type: Type::Plugin {
                namespace: "SQLite".to_owned(),
                name: "Value".to_owned(),
            },
        };

        assert_eq!(
            expression(&mapped),
            "(nexa_id).map { Value.int64(value: $0) } ?? Value.nullValue"
        );
    }

    #[test]
    fn plugin_row_mapper_resolves_columns_once_and_reads_only_typed_fields() {
        let ty = Type::Struct {
            name: "Note".to_owned(),
            fields: vec![
                (
                    "id".to_owned(),
                    Type::Optional(Box::new(Type::Numeric(NumericType::Int64))),
                ),
                ("title".to_owned(), Type::String),
            ],
        };

        let mapper = plugin_row_mapper(&ty).expect("structs should receive typed row mappers");
        assert!(
            mapper.contains(
                "columnNames, rowFailure throws(Failure) in\n    let nexaExpectedColumns"
            )
        );
        assert!(mapper.contains("rowFailure("));
        assert!(!mapper.contains("NexaRowReader<Value"));
        assert!(mapper.contains("nexaColumnIndices: [String: Int32] = [:]\n"));
        assert!(!mapper.contains("[:]; nexaColumnIndices"));
        assert!(mapper.contains("for (index, name) in columnNames.enumerated()"));
        assert!(!mapper.contains("columnNames.firstIndex"));
        assert!(mapper.contains("row.optionalInteger(nexaColumn0, \"id\")"));
        assert!(mapper.contains("row.text(nexaColumn1, \"title\")"));
        assert!(!mapper.contains("SQLite.Value"));
        assert!(!mapper.contains("row["));
    }

    #[test]
    fn plugin_row_mapper_generates_direct_optional_and_range_checked_reads() {
        let ty = Type::Struct {
            name: "TypedNote".to_owned(),
            fields: vec![
                (
                    "count".to_owned(),
                    Type::Optional(Box::new(Type::Numeric(NumericType::Int32))),
                ),
                ("enabled".to_owned(), Type::Bool),
                ("ratio".to_owned(), Type::Numeric(NumericType::Float32)),
                ("payload".to_owned(), Type::Optional(Box::new(Type::Bytes))),
            ],
        };

        let mapper = plugin_row_mapper(&ty).expect("structs should receive typed row mappers");
        assert!(mapper.contains("row.optionalInteger(nexaColumn0, \"count\")"));
        assert!(mapper.contains("Int32(exactly: raw)"));
        assert!(mapper.contains("throws(Failure) -> Int32? in guard let raw"));
        assert!(mapper.contains("row.boolean(nexaColumn1, \"enabled\")"));
        assert!(mapper.contains("row.decimal(nexaColumn2, \"ratio\")"));
        assert!(mapper.contains("row.optionalBytes(nexaColumn3, \"payload\")"));
        assert!(mapper.contains(
            "let nexaRowFailure0 = rowFailure(\"Row field `count` has an incompatible value.\")"
        ));
        let row_decoder = mapper
            .split_once("return { row throws(Failure) in")
            .map(|(_, decoder)| decoder)
            .expect("mapper should return a row decoder");
        assert!(
            !row_decoder.contains("rowFailure("),
            "the escaping decoder must capture a typed error value, not the non-escaping factory"
        );
    }

    #[test]
    fn typed_row_mapping_works_for_any_plugin_namespace() {
        let item = Type::Struct {
            name: "Item".to_owned(),
            fields: vec![("title".to_owned(), Type::String)],
        };
        let call = Expr::NativeCall {
            receiver: None,
            namespace: "Records".to_owned(),
            name: "load".to_owned(),
            arguments: Vec::new(),
            codecs: vec![PluginCodec {
                ty: item.clone(),
                decodes: true,
                row_mapper: true,
            }],
            return_type: Type::Array(Box::new(item)),
            source_span: None,
            is_async: true,
            is_throwing: true,
        };

        let generated = expression(&call);
        assert!(generated.contains("RecordsPlugin.shared.load"));
        assert!(generated.contains("rowFailure"));
        assert!(generated.contains("row.text(nexaColumn0, \"title\")"));
        assert!(!generated.contains("SQLite"));
    }

    #[test]
    fn clipboard_calls_use_direct_native_helpers() {
        let call =
            |name: &str, arguments: Vec<(String, Expr)>, return_type: Type| Expr::NativeCall {
                receiver: None,
                namespace: "Clipboard".to_owned(),
                name: name.to_owned(),
                arguments,
                codecs: Vec::new(),
                return_type,
                source_span: None,
                is_async: false,
                is_throwing: false,
            };

        assert_eq!(
            expression(&call(
                "setText",
                vec![("text".to_owned(), Expr::String("copy".to_owned()))],
                Type::Void,
            )),
            "NexaClipboard.setText(\"copy\")"
        );
        assert_eq!(
            expression(&call(
                "getText",
                Vec::new(),
                Type::Optional(Box::new(Type::String)),
            )),
            "NexaClipboard.getText()"
        );
        assert_eq!(
            expression(&call("hasText", Vec::new(), Type::Bool)),
            "NexaClipboard.hasText()"
        );
    }

    #[test]
    fn network_status_calls_use_the_direct_native_helper() {
        let call = Expr::NativeCall {
            receiver: None,
            namespace: "Network".to_owned(),
            name: "isOnline".to_owned(),
            arguments: Vec::new(),
            codecs: Vec::new(),
            return_type: Type::Bool,
            source_span: None,
            is_async: false,
            is_throwing: false,
        };

        assert_eq!(expression(&call), "NexaNetwork.isOnline()");
    }

    #[test]
    fn network_upload_is_rendered_as_a_throwing_async_native_call() {
        let call = Expr::NativeCall {
            receiver: None,
            namespace: "Network".to_owned(),
            name: "upload".to_owned(),
            arguments: vec![
                (
                    "url".to_owned(),
                    Expr::String("https://example.com".to_owned()),
                ),
                ("file".to_owned(), Expr::String("receipt.pdf".to_owned())),
                ("fields".to_owned(), Expr::Map(Vec::new())),
            ],
            codecs: Vec::new(),
            return_type: Type::NetworkResponse,
            source_span: None,
            is_async: true,
            is_throwing: true,
        };

        assert_eq!(
            expression(&Expr::TryAwait(Box::new(call))),
            "(try await NexaNetwork.upload(url: \"https://example.com\", file: \"receipt.pdf\", fields: [:], headers: [:], timeout: 30, followRedirects: true, maxResponseBytes: 64 * 1024 * 1024, certificatePins: []))"
        );
    }

    #[test]
    fn app_storage_calls_use_direct_native_helpers() {
        let call =
            |name: &str, arguments: Vec<(String, Expr)>, return_type: Type| Expr::NativeCall {
                receiver: None,
                namespace: "Storage".to_owned(),
                name: name.to_owned(),
                arguments,
                codecs: Vec::new(),
                return_type,
                source_span: None,
                is_async: false,
                is_throwing: false,
            };

        assert_eq!(
            expression(&call(
                "getString",
                vec![("key".to_owned(), Expr::String("theme".to_owned()))],
                Type::Optional(Box::new(Type::String)),
            )),
            "NexaStorage.getString(\"theme\")"
        );
        assert_eq!(
            expression(&call(
                "setString",
                vec![
                    ("key".to_owned(), Expr::String("theme".to_owned())),
                    ("value".to_owned(), Expr::String("dark".to_owned())),
                ],
                Type::Void,
            )),
            "NexaStorage.setString(\"theme\", \"dark\")"
        );
        assert_eq!(
            expression(&call(
                "delete",
                vec![("key".to_owned(), Expr::String("theme".to_owned()))],
                Type::Void,
            )),
            "NexaStorage.delete(\"theme\")"
        );
        assert_eq!(
            expression(&call("clear", Vec::new(), Type::Void)),
            "NexaStorage.clear()"
        );
    }

    #[test]
    fn haptics_calls_emit_direct_uikit_feedback_generators() {
        let call = |name: &str, arguments: Vec<(String, Expr)>| Expr::NativeCall {
            receiver: None,
            namespace: "Haptics".to_owned(),
            name: name.to_owned(),
            arguments,
            codecs: Vec::new(),
            return_type: Type::Void,
            source_span: None,
            is_async: false,
            is_throwing: false,
        };

        assert_eq!(
            expression(&call(
                "impact",
                vec![("style".to_owned(), Expr::String("Heavy".to_owned()))],
            )),
            "UIImpactFeedbackGenerator(style: .heavy).impactOccurred()"
        );
        assert_eq!(
            expression(&call(
                "notification",
                vec![("kind".to_owned(), Expr::String("Error".to_owned()))],
            )),
            "UINotificationFeedbackGenerator().notificationOccurred(.error)"
        );
        assert_eq!(
            expression(&call("selection", Vec::new())),
            "UISelectionFeedbackGenerator().selectionChanged()"
        );
    }

    #[test]
    fn array_utilities_use_direct_swift_collection_operations() {
        let int = |raw: &str| Expr::Number {
            raw: raw.to_owned(),
            ty: NumericType::Int32,
        };
        let collection = || Expr::Array(vec![int("1"), int("2")]);
        let utility = |operation: CollectionUtilityKind,
                       start: Option<&str>,
                       end: Option<&str>,
                       inclusive: bool| Expr::CollectionUtility {
            operation,
            collection: Box::new(collection()),
            start: start.map(|value| Box::new(int(value))),
            end: end.map(|value| Box::new(int(value))),
            inclusive,
            element_type: Type::Numeric(NumericType::Int32),
        };

        assert_eq!(
            expression(&utility(CollectionUtilityKind::Random, None, None, false)),
            "[1, 2].randomElement()"
        );
        assert_eq!(
            expression(&utility(CollectionUtilityKind::First, None, None, false)),
            "[1, 2].first"
        );
        assert_eq!(
            expression(&utility(CollectionUtilityKind::Last, None, None, false)),
            "[1, 2].last"
        );
        assert_eq!(
            expression(&utility(CollectionUtilityKind::Shuffled, None, None, false)),
            "[1, 2].shuffled()"
        );
        assert_eq!(
            expression(&utility(CollectionUtilityKind::Reverse, None, None, false)),
            "Array([1, 2].reversed())"
        );
        assert_eq!(
            expression(&utility(
                CollectionUtilityKind::Slice,
                Some("0"),
                Some("1"),
                false
            )),
            "Array([1, 2][Int(0)..<Int(1)])"
        );
        assert_eq!(
            expression(&utility(
                CollectionUtilityKind::Slice,
                Some("0"),
                Some("1"),
                true
            )),
            "Array([1, 2][Int(0)...Int(1)])"
        );
    }

    #[test]
    fn arithmetic_and_negation_use_wrapping_integer_operators() {
        let int = |raw: &str| Expr::Number {
            raw: raw.to_owned(),
            ty: NumericType::Int32,
        };
        let subtract = Expr::Arithmetic {
            op: ArithmeticOp::Subtract,
            left: Box::new(int("8")),
            right: Box::new(int("3")),
            ty: NumericType::Int32,
        };
        let negate = Expr::Negate {
            value: Box::new(int("8")),
            ty: NumericType::Int32,
        };

        assert_eq!(expression(&subtract), "(8 &- 3)");
        assert_eq!(expression(&negate), "(0 &- 8)");
    }

    #[test]
    fn signed_division_and_remainder_preserve_wrapping_overflow_semantics() {
        let signed_types = [
            NumericType::Int8,
            NumericType::Int16,
            NumericType::Int32,
            NumericType::Int64,
        ];

        for ty in signed_types {
            let operation = |op| Expr::Arithmetic {
                op,
                left: Box::new(Expr::State("value".to_owned(), Type::Numeric(ty))),
                right: Box::new(Expr::State("divisor".to_owned(), Type::Numeric(ty))),
                ty,
            };

            assert_eq!(
                expression(&operation(ArithmeticOp::Divide)),
                "(nexa_value.dividedReportingOverflow(by: nexa_divisor).partialValue)"
            );
            assert_eq!(
                expression(&operation(ArithmeticOp::Remainder)),
                "(nexa_value.remainderReportingOverflow(dividingBy: nexa_divisor).partialValue)"
            );
        }
    }

    #[test]
    fn floating_remainder_uses_the_native_truncating_operation() {
        for ty in [NumericType::Float32, NumericType::Float64] {
            let remainder = Expr::Arithmetic {
                op: ArithmeticOp::Remainder,
                left: Box::new(Expr::State("value".to_owned(), Type::Numeric(ty))),
                right: Box::new(Expr::State("divisor".to_owned(), Type::Numeric(ty))),
                ty,
            };

            assert_eq!(
                expression(&remainder),
                "(nexa_value.truncatingRemainder(dividingBy: nexa_divisor))"
            );
        }
    }

    #[test]
    fn awaited_values_are_parenthesized_inside_binary_expressions() {
        let awaited = |name: &str| {
            Expr::Await(Box::new(Expr::Call {
                name: name.to_owned(),
                arguments: Vec::new(),
                return_type: Type::Numeric(NumericType::Int32),
                is_async: true,
                is_throwing: false,
                is_constructor: false,
            }))
        };
        let sum = Expr::Add(
            Box::new(awaited("first")),
            Box::new(awaited("second")),
            NumericType::Int32,
        );

        assert_eq!(
            expression(&sum),
            "((await nexa_fn_first()) &+ (await nexa_fn_second()))"
        );
    }

    #[test]
    fn string_concatenation_uses_the_native_operator() {
        let concat = Expr::Concat(
            Box::new(Expr::String("Nexa".to_owned())),
            Box::new(Expr::String(" 1.0".to_owned())),
        );

        assert_eq!(expression(&concat), "(\"Nexa\" + \" 1.0\")");
    }

    #[test]
    fn throwing_native_calls_preserve_errors_for_explicit_recovery() {
        let value = Expr::Await(Box::new(Expr::NativeCall {
            receiver: None,
            namespace: "Camera".to_owned(),
            name: "stop".to_owned(),
            arguments: Vec::new(),
            codecs: Vec::new(),
            return_type: Type::Void,
            source_span: None,
            is_async: true,
            is_throwing: true,
        }));

        assert_eq!(expression(&value), "(try await CameraPlugin.shared.stop())");
    }

    #[test]
    fn file_calls_use_the_generated_native_helper_names_and_labels() {
        let path = || Box::new(Expr::String("notes.txt".to_owned()));
        let read = Expr::Await(Box::new(Expr::FileReadText { path: path() }));
        let read_bytes = Expr::Await(Box::new(Expr::FileReadBytes { path: path() }));
        let write = Expr::Await(Box::new(Expr::FileWriteText {
            path: path(),
            contents: Box::new(Expr::String("saved".to_owned())),
        }));
        let write_bytes = Expr::Await(Box::new(Expr::FileWriteBytes {
            path: path(),
            contents: Box::new(Expr::NativeCall {
                receiver: None,
                namespace: "Crypto".to_owned(),
                name: "randomBytes".to_owned(),
                arguments: vec![(
                    "count".to_owned(),
                    Expr::Number {
                        raw: "4".to_owned(),
                        ty: NumericType::Int32,
                    },
                )],
                codecs: Vec::new(),
                return_type: Type::Bytes,
                source_span: None,
                is_async: false,
                is_throwing: false,
            }),
        }));
        let delete = Expr::Await(Box::new(Expr::FileDelete { path: path() }));
        let exists = Expr::Await(Box::new(Expr::FileExists { path: path() }));

        assert_eq!(
            expression(&read),
            "(try await NexaFile.readText(\"notes.txt\"))"
        );
        assert_eq!(
            expression(&read_bytes),
            "(try await NexaFile.read(\"notes.txt\"))"
        );
        assert_eq!(
            expression(&write),
            "(try await NexaFile.writeText(\"saved\", to: \"notes.txt\"))"
        );
        assert_eq!(
            expression(&write_bytes),
            "(try await NexaFile.write(nexaCryptoRandomBytes(4), to: \"notes.txt\"))"
        );
        assert_eq!(
            expression(&delete),
            "(try await NexaFile.delete(\"notes.txt\"))"
        );
        assert_eq!(
            expression(&exists),
            "(await NexaFile.exists(\"notes.txt\"))"
        );
    }

    #[test]
    fn clock_calls_render_direct_platform_calls() {
        let now = Expr::TimeCall {
            method: TimeMethod::Now,
            arguments: Vec::new(),
            return_type: Type::Numeric(NumericType::Int64),
            is_async: false,
        };
        assert_eq!(
            expression(&now),
            "Int64((Date().timeIntervalSince1970 * 1000).rounded())"
        );
        assert_eq!(
            expression(&Expr::TimeCall {
                method: TimeMethod::Monotonic,
                arguments: Vec::new(),
                return_type: Type::Numeric(NumericType::Int64),
                is_async: false,
            }),
            "Int64(bitPattern: DispatchTime.now().uptimeNanoseconds)"
        );
        assert_eq!(
            expression(&Expr::TimeCall {
                method: TimeMethod::ElapsedSeconds,
                arguments: vec![Expr::State(
                    "start".to_owned(),
                    Type::Numeric(NumericType::Int64)
                )],
                return_type: Type::Numeric(NumericType::Float64),
                is_async: false,
            }),
            "(Double(Int64(bitPattern: DispatchTime.now().uptimeNanoseconds) - nexa_start) / 1_000_000_000.0)"
        );
        // A sleep is the one clock call that can throw, so the `Await` node is
        // what writes `try`.
        assert_eq!(
            expression(&Expr::Await(Box::new(Expr::TimeCall {
                method: TimeMethod::Sleep,
                arguments: vec![Expr::Number {
                    raw: "5".to_owned(),
                    ty: NumericType::Int64,
                }],
                return_type: Type::Void,
                is_async: true,
            }))),
            "(try await Task.sleep(nanoseconds: UInt64(max(0, 5)) &* 1_000_000))"
        );
        assert_eq!(
            expression(&Expr::TimeCall {
                method: TimeMethod::Iso8601,
                arguments: vec![Expr::Number {
                    raw: "1700000000000".to_owned(),
                    ty: NumericType::Int64,
                }],
                return_type: Type::String,
                is_async: false,
            }),
            "nexaIso8601(1700000000000)"
        );
        assert_eq!(
            expression(&Expr::TimeCall {
                method: TimeMethod::Iso8601ToMillis,
                arguments: vec![Expr::String("2026-09-27T09:41:02.123Z".to_owned())],
                return_type: Type::Optional(Box::new(Type::Numeric(NumericType::Int64))),
                is_async: false,
            }),
            "nexaIso8601ToMillis(\"2026-09-27T09:41:02.123Z\")"
        );
        assert_eq!(
            expression(&Expr::TimeCall {
                method: TimeMethod::AddCalendarDays,
                arguments: vec![
                    Expr::Number {
                        raw: "1700000000000".to_owned(),
                        ty: NumericType::Int64,
                    },
                    Expr::Number {
                        raw: "2".to_owned(),
                        ty: NumericType::Int32,
                    },
                ],
                return_type: Type::Numeric(NumericType::Int64),
                is_async: false,
            }),
            "nexaAddCalendarDays(1700000000000, 2)"
        );
        for (method, expected) in [
            (
                TimeMethod::LocalizedDate,
                "DateFormatter.localizedString(from: Date(timeIntervalSince1970: Double(1700000000000) / 1000.0), dateStyle: .short, timeStyle: .none)",
            ),
            (
                TimeMethod::LocalizedTime,
                "DateFormatter.localizedString(from: Date(timeIntervalSince1970: Double(1700000000000) / 1000.0), dateStyle: .none, timeStyle: .short)",
            ),
            (
                TimeMethod::LocalizedDateTime,
                "DateFormatter.localizedString(from: Date(timeIntervalSince1970: Double(1700000000000) / 1000.0), dateStyle: .short, timeStyle: .short)",
            ),
        ] {
            assert_eq!(
                expression(&Expr::TimeCall {
                    method,
                    arguments: vec![Expr::Number {
                        raw: "1700000000000".to_owned(),
                        ty: NumericType::Int64,
                    }],
                    return_type: Type::String,
                    is_async: false,
                }),
                expected
            );
        }
        assert_eq!(
            expression(&Expr::TimeCall {
                method: TimeMethod::LocalizedLongDate,
                arguments: vec![
                    Expr::Number {
                        raw: "1700000000000".to_owned(),
                        ty: NumericType::Int64,
                    },
                    Expr::String("fr".to_owned()),
                ],
                return_type: Type::String,
                is_async: false,
            }),
            "nexaLocalizedLongDate(1700000000000, \"fr\")"
        );
    }

    #[test]
    fn native_instance_calls_keep_the_receiver_and_use_positional_arguments() {
        let call = Expr::NativeCall {
            receiver: Some(Box::new(Expr::State(
                "player".to_owned(),
                Type::Plugin {
                    namespace: "Video".to_owned(),
                    name: "VideoPlayer".to_owned(),
                },
            ))),
            namespace: "Video".to_owned(),
            name: "prepare".to_owned(),
            arguments: vec![("url".to_owned(), Expr::String("clip.mp4".to_owned()))],
            codecs: Vec::new(),
            return_type: Type::Void,
            source_span: None,
            is_async: true,
            is_throwing: false,
        };

        assert_eq!(
            expression(&Expr::Await(Box::new(call))),
            "(await nexa_player.prepare(\"clip.mp4\"))"
        );
    }

    #[test]
    fn string_membership_uses_native_case_insensitive_search() {
        let search = Expr::Contains {
            value: Box::new(Expr::String("meeting".to_owned())),
            collection: Box::new(Expr::String("Team Meeting".to_owned())),
            collection_type: Type::String,
        };

        assert_eq!(
            expression(&search),
            "\"Team Meeting\".localizedCaseInsensitiveContains(\"meeting\")"
        );
    }

    #[test]
    fn sorted_by_uses_a_native_comparator_without_rebuilding_the_source_array() {
        let sorted = Expr::CollectionTransform {
            operation: CollectionTransform::SortedBy,
            collection: Box::new(Expr::State(
                "values".to_owned(),
                Type::Array(Box::new(Type::Numeric(NumericType::Int32))),
            )),
            initial: None,
            closure: Box::new(Expr::Closure {
                parameters: vec!["value".to_owned()],
                body: Box::new(Expr::State(
                    "value".to_owned(),
                    Type::Numeric(NumericType::Int32),
                )),
            }),
        };
        assert_eq!(
            expression(&sorted),
            "nexa_values.sorted { nexaLeft, nexaRight in nexaLeft < nexaRight }"
        );
    }

    #[test]
    fn component_ref_creation_uses_builtin_and_plugin_native_names() {
        assert_eq!(
            expression(&Expr::ComponentRefCreate {
                namespace: "Nexa".to_owned(),
                name: "FastList".to_owned(),
                identity: "test-list-ref".to_owned(),
            }),
            "NexaFastListRef()"
        );
        assert_eq!(
            expression(&Expr::ComponentRefCreate {
                namespace: "Video".to_owned(),
                name: "VideoPlayer".to_owned(),
                identity: "test-video-ref".to_owned(),
            }),
            "VideoPlayerRef()"
        );
    }
}
