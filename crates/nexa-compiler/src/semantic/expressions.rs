use std::collections::{BTreeMap, HashMap, HashSet};

use nexa_diagnostics::{CompileError, Span};
use nexa_ir::{
    ArithmeticOp as IrArithmeticOp, BinaryOp, CollectionTransform, CollectionUtilityKind, Expr,
    InterpolatedPart, MemberKind, NumericType, PluginCodec, TuplePosition, Type,
    adaptive_layout::LayoutEdge,
};
use nexa_plugin_idl::TypeRef;
use nexa_syntax::ast;

use super::context::{ExprContext, TypeRegistries};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct FunctionSignature {
    pub(super) parameters: Vec<(String, Type)>,
    /// Declared plugin value type parameters, in declaration order. A call
    /// binds every one of them to a concrete value type.
    pub(super) type_parameters: Vec<String>,
    pub(super) return_type: Type,
    pub(super) is_async: bool,
    pub(super) is_throwing: bool,
    pub(super) receiver: Option<Type>,
    pub(super) is_constructor: bool,
    pub(super) is_mutable_property: bool,
    pub(super) error_handling_allowed: bool,
    pub(super) error_type: Option<PluginErrorType>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PluginErrorType {
    pub(super) namespace: String,
    pub(super) name: String,
    pub(super) variants: Vec<PluginErrorVariant>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PluginErrorVariant {
    pub(super) name: String,
    pub(super) parameters: Vec<(String, Type)>,
}

pub(super) type FunctionSignatures = HashMap<String, FunctionSignature>;
pub(super) type StructTypes = HashMap<String, Type>;
const ERROR_HANDLING_SCOPE_KEY: &str = "\0nexa_error_handling_scope";

#[derive(Clone)]
pub(super) struct PluginComponentSignature {
    pub(super) namespace: String,
    pub(super) name: String,
    pub(super) has_content_slot: bool,
    pub(super) parameters: Vec<(String, Type)>,
    pub(super) defaults: HashMap<String, ast::Expr>,
    pub(super) events: Vec<PluginComponentEventSignature>,
}

#[derive(Clone)]
pub(super) struct PluginComponentEventSignature {
    pub(super) property: String,
    pub(super) parameters: Vec<(String, Type)>,
}

pub(super) fn collect_plugin_components(
    plugins: &[ast::PluginDecl],
) -> Result<Vec<PluginComponentSignature>, CompileError> {
    let mut components = Vec::new();
    for plugin in plugins {
        if plugin.pure {
            continue;
        }
        let Some(idl) = plugin.idl.as_ref() else {
            return Err(CompileError::new(
                plugin.span,
                format!("plugin `{}` has not been resolved", plugin.namespace),
            ));
        };
        for interface in &idl.interfaces {
            if !matches!(
                interface.kind,
                nexa_plugin_idl::InterfaceKind::NativeComponent
            ) {
                continue;
            }
            if !interface.constructors.is_empty() {
                return Err(CompileError::new(
                    plugin.span,
                    format!(
                        "native component `{}.{}` cannot declare constructors",
                        plugin.namespace, interface.name
                    ),
                ));
            }
            let parameters = interface
                .properties
                .iter()
                .map(|property| {
                    plugin_type(&plugin.namespace, &property.ty, false, &[])
                        .map(|ty| (property.name.clone(), ty))
                        .map_err(|message| CompileError::new(plugin.span, message))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let defaults = interface
                .properties
                .iter()
                .filter_map(|property| {
                    property
                        .default
                        .as_ref()
                        .map(|value| (property.name.clone(), idl_literal_expr(value, plugin.span)))
                })
                .collect();
            let events = interface
                .events
                .iter()
                .map(|event| {
                    let parameters = event
                        .parameters
                        .iter()
                        .map(|parameter| {
                            plugin_type(&plugin.namespace, &parameter.ty, false, &[])
                                .map(|ty| (parameter.name.clone(), ty))
                                .map_err(|message| CompileError::new(plugin.span, message))
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(PluginComponentEventSignature {
                        property: nexa_plugin_idl::event_callback_property(&event.name),
                        parameters,
                    })
                })
                .collect::<Result<Vec<_>, CompileError>>()?;
            components.push(PluginComponentSignature {
                namespace: plugin.namespace.clone(),
                name: interface.name.clone(),
                has_content_slot: interface.has_content_slot,
                parameters,
                defaults,
                events,
            });
        }
    }
    Ok(components)
}

fn idl_literal_expr(value: &nexa_plugin_idl::Literal, span: Span) -> ast::Expr {
    match value {
        nexa_plugin_idl::Literal::String(value) => ast::Expr::String(value.clone(), span),
        nexa_plugin_idl::Literal::Number(value) => ast::Expr::Number(value.clone(), span),
        nexa_plugin_idl::Literal::Bool(value) => ast::Expr::Bool(*value, span),
        nexa_plugin_idl::Literal::Null => ast::Expr::Null(span),
    }
}

pub(super) fn collect_plugin_signatures(
    plugins: &[ast::PluginDecl],
) -> Result<FunctionSignatures, CompileError> {
    let mut signatures = HashMap::new();
    for plugin in plugins {
        if plugin.pure {
            continue;
        }
        if is_core_native_namespace(&plugin.namespace) {
            return Err(CompileError::new(
                plugin.span,
                format!(
                    "plugin namespace `{}` is reserved for Nexa native APIs",
                    plugin.namespace
                ),
            ));
        }
        let Some(idl) = plugin.idl.as_ref() else {
            return Err(CompileError::new(
                plugin.span,
                format!("plugin `{}` has not been resolved", plugin.namespace),
            ));
        };
        if idl.interfaces.is_empty() {
            return Err(CompileError::new(
                plugin.span,
                format!(
                    "plugin `{}` does not declare a native interface",
                    plugin.namespace
                ),
            ));
        }
        for interface in &idl.interfaces {
            let native_class =
                matches!(interface.kind, nexa_plugin_idl::InterfaceKind::NativeClass);
            let native_component = matches!(
                interface.kind,
                nexa_plugin_idl::InterfaceKind::NativeComponent
            );
            if !native_class && !native_component && interface.name != plugin.namespace {
                return Err(CompileError::new(
                    plugin.span,
                    format!(
                        "plugin interface `{}` is not exported as `{}`; use the plugin alias as the service name",
                        interface.name, plugin.namespace
                    ),
                ));
            }
            if native_component {
                let receiver = Type::ComponentRef {
                    namespace: plugin.namespace.clone(),
                    name: interface.name.clone(),
                };
                signatures.insert(
                    format!("{}.{}.__component_ref", plugin.namespace, interface.name),
                    FunctionSignature {
                        parameters: Vec::new(),
                        type_parameters: Vec::new(),
                        return_type: receiver,
                        is_async: false,
                        is_throwing: false,
                        receiver: None,
                        is_constructor: true,
                        is_mutable_property: false,
                        error_handling_allowed: false,
                        error_type: None,
                    },
                );
            }
            if native_class {
                if interface.constructors.len() > 1 {
                    return Err(CompileError::new(
                        plugin.span,
                        format!(
                            "native class `{}` declares multiple constructors; Nexa requires one constructor",
                            interface.name
                        ),
                    ));
                }
                let constructor = interface.constructors.first();
                let parameters = constructor
                    .map(|constructor| {
                        constructor
                            .parameters
                            .iter()
                            .map(|parameter| {
                                plugin_type(&plugin.namespace, &parameter.ty, false, &[])
                                    .map(|ty| (parameter.name.clone(), ty))
                                    .map_err(|message| CompileError::new(plugin.span, message))
                            })
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .transpose()?
                    .unwrap_or_default();
                let class_type = Type::Plugin {
                    namespace: plugin.namespace.clone(),
                    name: interface.name.clone(),
                };
                let qualified_key = format!("{}.{}", plugin.namespace, interface.name);
                let signature = FunctionSignature {
                    parameters,
                    type_parameters: Vec::new(),
                    return_type: class_type.clone(),
                    is_async: false,
                    is_throwing: false,
                    receiver: None,
                    is_constructor: true,
                    is_mutable_property: false,
                    error_handling_allowed: false,
                    error_type: None,
                };
                if signatures
                    .insert(qualified_key.clone(), signature.clone())
                    .is_some()
                {
                    return Err(CompileError::new(
                        plugin.span,
                        format!(
                            "native class constructor `{qualified_key}` is declared more than once"
                        ),
                    ));
                }
                // Preserve the concise `VideoPlayer()` spelling when the
                // plugin alias and class name are identical.
                if interface.name == plugin.namespace {
                    signatures.insert(interface.name.clone(), signature);
                }
            }
            for method in &interface.methods {
                if native_class
                    && method.name == "dispose"
                    && (method.is_async
                        || !method.parameters.is_empty()
                        || method.return_type.name != "Void"
                        || method.throws.is_some())
                {
                    return Err(CompileError::new(
                        plugin.span,
                        format!(
                            "native class `{}.{}` must be synchronous, non-throwing, return `Void`, and take no parameters",
                            interface.name, method.name
                        ),
                    ));
                }
                let key = if native_class {
                    format!("{}.{}", interface.name, method.name)
                } else if native_component {
                    format!("{}.{}.{}", plugin.namespace, interface.name, method.name)
                } else {
                    format!("{}.{}", plugin.namespace, method.name)
                };
                if signatures.contains_key(&key) {
                    return Err(CompileError::new(
                        plugin.span,
                        format!("plugin method `{key}` is declared more than once"),
                    ));
                }
                let return_type = plugin_type(
                    &plugin.namespace,
                    &method.return_type,
                    true,
                    &method.type_parameters,
                )
                .map_err(|message| CompileError::new(plugin.span, message))?;
                let parameters = method
                    .parameters
                    .iter()
                    .map(|parameter| {
                        plugin_type(
                            &plugin.namespace,
                            &parameter.ty,
                            false,
                            &method.type_parameters,
                        )
                        .map(|ty| (parameter.name.clone(), ty))
                        .map_err(|message| CompileError::new(plugin.span, message))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let error_reference = method.throws.as_ref().or_else(|| {
                    (method.return_type.name == "Result")
                        .then(|| method.return_type.arguments.get(1))
                        .flatten()
                });
                let error_type = error_reference
                    .map(|reference| plugin_error_type(&plugin.namespace, idl, reference))
                    .transpose()
                    .map_err(|message| CompileError::new(plugin.span, message))?;
                signatures.insert(
                    key,
                    FunctionSignature {
                        parameters,
                        type_parameters: method
                            .type_parameters
                            .iter()
                            .map(|parameter| {
                                if method.struct_type_parameters.contains(parameter) {
                                    format!("{parameter}:Struct")
                                } else if method.row_type_parameters.contains(parameter) {
                                    format!("{parameter}:Row")
                                } else {
                                    parameter.clone()
                                }
                            })
                            .collect(),
                        return_type,
                        is_async: method.is_async,
                        is_throwing: method.return_type.name == "Result" || method.throws.is_some(),
                        receiver: if native_class {
                            Some(Type::Plugin {
                                namespace: plugin.namespace.clone(),
                                name: interface.name.clone(),
                            })
                        } else if native_component {
                            Some(Type::ComponentRef {
                                namespace: plugin.namespace.clone(),
                                name: interface.name.clone(),
                            })
                        } else {
                            None
                        },
                        is_constructor: false,
                        is_mutable_property: false,
                        error_handling_allowed: false,
                        error_type,
                    },
                );
            }
            if native_class {
                for property in &interface.properties {
                    let key = format!("{}.#property.{}", interface.name, property.name);
                    if signatures.contains_key(&key) {
                        return Err(CompileError::new(
                            plugin.span,
                            format!(
                                "native class property `{}` is declared more than once",
                                property.name
                            ),
                        ));
                    }
                    let return_type = plugin_type(&plugin.namespace, &property.ty, false, &[])
                        .map_err(|message| CompileError::new(plugin.span, message))?;
                    signatures.insert(
                        key,
                        FunctionSignature {
                            parameters: Vec::new(),
                            type_parameters: Vec::new(),
                            return_type,
                            is_async: false,
                            is_throwing: false,
                            receiver: Some(Type::Plugin {
                                namespace: plugin.namespace.clone(),
                                name: interface.name.clone(),
                            }),
                            is_constructor: false,
                            is_mutable_property: property.mutable,
                            error_handling_allowed: false,
                            error_type: None,
                        },
                    );
                }
                for event in &interface.events {
                    let key = format!("{}.#event.{}", interface.name, event.name);
                    if signatures.contains_key(&key) {
                        return Err(CompileError::new(
                            plugin.span,
                            format!(
                                "native class event `{}.{}` is declared more than once",
                                interface.name, event.name
                            ),
                        ));
                    }
                    let parameters = event
                        .parameters
                        .iter()
                        .map(|parameter| {
                            plugin_type(&plugin.namespace, &parameter.ty, false, &[])
                                .map(|ty| (parameter.name.clone(), ty))
                                .map_err(|message| CompileError::new(plugin.span, message))
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    let return_type = match &event.return_type {
                        Some(ty) => plugin_type(&plugin.namespace, ty, false, &[])
                            .map_err(|message| CompileError::new(plugin.span, message))?,
                        None => Type::Void,
                    };
                    signatures.insert(
                        key,
                        FunctionSignature {
                            parameters,
                            type_parameters: Vec::new(),
                            return_type,
                            is_async: event.is_async,
                            is_throwing: false,
                            receiver: Some(Type::Plugin {
                                namespace: plugin.namespace.clone(),
                                name: interface.name.clone(),
                            }),
                            is_constructor: false,
                            is_mutable_property: false,
                            error_handling_allowed: false,
                            error_type: None,
                        },
                    );
                }
            }
        }
        // Value types declared by a native plugin use the same direct member
        // syntax as app structs. Register their fields as immutable plugin
        // members so event payloads and native method results can be read
        // without flattening them into separate callback parameters.
        for declaration in idl
            .types
            .iter()
            .filter(|declaration| declaration.kind == nexa_plugin_idl::NamedTypeKind::Struct)
        {
            let receiver = Type::Plugin {
                namespace: plugin.namespace.clone(),
                name: declaration.name.clone(),
            };
            let constructor_key = format!("{}.{}", plugin.namespace, declaration.name);
            if signatures.contains_key(&constructor_key) {
                return Err(CompileError::new(
                    plugin.span,
                    format!(
                        "plugin value constructor `{constructor_key}` is declared more than once"
                    ),
                ));
            }
            let parameters = declaration
                .fields
                .iter()
                .map(|field| {
                    plugin_type(&plugin.namespace, &field.ty, false, &[])
                        .map(|ty| (field.name.clone(), ty))
                        .map_err(|message| CompileError::new(plugin.span, message))
                })
                .collect::<Result<Vec<_>, _>>()?;
            signatures.insert(
                constructor_key,
                FunctionSignature {
                    parameters,
                    type_parameters: Vec::new(),
                    return_type: receiver.clone(),
                    is_async: false,
                    is_throwing: false,
                    receiver: None,
                    is_constructor: true,
                    is_mutable_property: false,
                    error_handling_allowed: false,
                    error_type: None,
                },
            );
            for field in &declaration.fields {
                let key = format!("{}.#property.{}", declaration.name, field.name);
                if signatures.contains_key(&key) {
                    return Err(CompileError::new(
                        plugin.span,
                        format!(
                            "plugin value field `{}.{}` is declared more than once",
                            declaration.name, field.name
                        ),
                    ));
                }
                let return_type = plugin_type(&plugin.namespace, &field.ty, false, &[])
                    .map_err(|message| CompileError::new(plugin.span, message))?;
                signatures.insert(
                    key,
                    FunctionSignature {
                        parameters: Vec::new(),
                        type_parameters: Vec::new(),
                        return_type,
                        is_async: false,
                        is_throwing: false,
                        receiver: Some(receiver.clone()),
                        is_constructor: false,
                        is_mutable_property: false,
                        error_handling_allowed: false,
                        error_type: None,
                    },
                );
            }
        }
        // Payload enum cases are value constructors, not native calls. Their
        // signatures let contextual lowering adapt ordinary Nexa values to a
        // plugin's native representation without exposing constructors in app code.
        for declaration in idl.types.iter().filter(|declaration| {
            matches!(
                declaration.kind,
                nexa_plugin_idl::NamedTypeKind::Enum | nexa_plugin_idl::NamedTypeKind::Error
            )
        }) {
            let enum_type = Type::Plugin {
                namespace: plugin.namespace.clone(),
                name: declaration.name.clone(),
            };
            for case in &declaration.cases {
                let key = format!("{}.{}.{}", plugin.namespace, declaration.name, case.name);
                if signatures.contains_key(&key) {
                    return Err(CompileError::new(
                        plugin.span,
                        format!("plugin enum constructor `{key}` is declared more than once"),
                    ));
                }
                let parameters = case
                    .parameters
                    .iter()
                    .map(|parameter| {
                        plugin_type(&plugin.namespace, &parameter.ty, false, &[])
                            .map(|ty| (parameter.name.clone(), ty))
                            .map_err(|message| CompileError::new(plugin.span, message))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                signatures.insert(
                    key,
                    FunctionSignature {
                        parameters,
                        type_parameters: Vec::new(),
                        return_type: enum_type.clone(),
                        is_async: false,
                        is_throwing: false,
                        receiver: Some(enum_type.clone()),
                        is_constructor: true,
                        is_mutable_property: false,
                        error_handling_allowed: false,
                        error_type: None,
                    },
                );
            }
        }
    }
    Ok(signatures)
}

/// Resolves an IDL type reference to a language type. `scope` holds the
/// method's value type parameters; a name in scope becomes
/// [`Type::TypeParam`], which every call site must bind before code
/// generation.
fn plugin_type(
    namespace: &str,
    ty: &TypeRef,
    return_position: bool,
    scope: &[String],
) -> Result<Type, String> {
    let mut result = match ty.name.as_str() {
        "Void" if return_position => Type::Void,
        "Void" => return Err("`Void` is only valid as a native method return type".to_owned()),
        "String" => Type::String,
        "Bool" => Type::Bool,
        "Int8" => Type::Numeric(NumericType::Int8),
        "Int16" => Type::Numeric(NumericType::Int16),
        "Int32" => Type::Numeric(NumericType::Int32),
        "Int64" => Type::Numeric(NumericType::Int64),
        "UInt8" => Type::Numeric(NumericType::UInt8),
        "UInt16" => Type::Numeric(NumericType::UInt16),
        "UInt32" => Type::Numeric(NumericType::UInt32),
        "UInt64" => Type::Numeric(NumericType::UInt64),
        "Float32" => Type::Numeric(NumericType::Float32),
        "Float64" => Type::Numeric(NumericType::Float64),
        "Bytes" => Type::Bytes,
        // The IDL boundary borrows these bytes only for a synchronous native
        // call. At the Nexa source level it remains the ordinary owned Bytes
        // value; the generated C++ adapters pin or stage it for that call.
        "BufferView" => Type::Bytes,
        "Array" if ty.arguments.len() == 1 => Type::Array(Box::new(plugin_type(
            namespace,
            &ty.arguments[0],
            false,
            scope,
        )?)),
        "Set" if ty.arguments.len() == 1 => Type::Set(Box::new(plugin_type(
            namespace,
            &ty.arguments[0],
            false,
            scope,
        )?)),
        "Signal" if ty.arguments.len() == 1 => Type::Signal(Box::new(plugin_type(
            namespace,
            &ty.arguments[0],
            false,
            scope,
        )?)),
        "Map" if ty.arguments.len() == 2 => Type::Map(
            Box::new(plugin_type(namespace, &ty.arguments[0], false, scope)?),
            Box::new(plugin_type(namespace, &ty.arguments[1], false, scope)?),
        ),
        "Pair" if ty.arguments.len() == 2 => Type::Pair(
            Box::new(plugin_type(namespace, &ty.arguments[0], false, scope)?),
            Box::new(plugin_type(namespace, &ty.arguments[1], false, scope)?),
        ),
        "Triple" if ty.arguments.len() == 3 => Type::Triple(
            Box::new(plugin_type(namespace, &ty.arguments[0], false, scope)?),
            Box::new(plugin_type(namespace, &ty.arguments[1], false, scope)?),
            Box::new(plugin_type(namespace, &ty.arguments[2], false, scope)?),
        ),
        "Result" if return_position && ty.arguments.len() == 2 => {
            plugin_type(namespace, &ty.arguments[0], false, scope)?
        }
        "Result" => {
            return Err(
                "`Result<Success, Failure>` is only valid as a plugin return type".to_owned(),
            );
        }
        name if scope.iter().any(|parameter| parameter == name) => {
            if !ty.arguments.is_empty() {
                return Err(format!(
                    "type parameter `{name}` cannot take type arguments"
                ));
            }
            Type::TypeParam(name.to_owned())
        }
        name => Type::Plugin {
            namespace: namespace.to_owned(),
            name: name.to_owned(),
        },
    };
    if ty.optional {
        result = Type::Optional(Box::new(result));
    }
    Ok(result)
}

fn plugin_error_type(
    namespace: &str,
    idl: &nexa_plugin_idl::PluginIdl,
    reference: &TypeRef,
) -> Result<PluginErrorType, String> {
    let declaration = idl
        .types
        .iter()
        .find(|declaration| {
            declaration.name == reference.name
                && declaration.kind == nexa_plugin_idl::NamedTypeKind::Error
        })
        .ok_or_else(|| format!("`{}` is not a declared plugin error type", reference.name))?;
    let variants = declaration
        .cases
        .iter()
        .map(|variant| {
            let parameters = variant
                .parameters
                .iter()
                .map(|parameter| {
                    plugin_type(namespace, &parameter.ty, false, &[])
                        .map(|ty| (parameter.name.clone(), ty))
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(PluginErrorVariant {
                name: variant.name.clone(),
                parameters,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(PluginErrorType {
        namespace: namespace.to_owned(),
        name: declaration.name.clone(),
        variants,
    })
}

pub(super) fn collect_function_signatures(
    declarations: &[ast::FunctionDecl],
    structs: &StructTypes,
) -> Result<FunctionSignatures, CompileError> {
    let mut signatures = HashMap::with_capacity(declarations.len());
    for declaration in declarations {
        if declaration.failure_type.is_some() {
            return Err(CompileError::new(
                declaration.span,
                "typed `throws` is supported on reusable component ref methods only",
            ));
        }
        if signatures.contains_key(&declaration.name) {
            return Err(CompileError::new(
                declaration.span,
                format!("function `{}` is already declared", declaration.name),
            ));
        }
        let mut names = std::collections::HashSet::with_capacity(declaration.parameters.len());
        let mut parameters = Vec::with_capacity(declaration.parameters.len());
        for parameter in &declaration.parameters {
            if !names.insert(parameter.name.as_str()) {
                return Err(CompileError::new(
                    parameter.span,
                    format!(
                        "function parameter `{}` is declared more than once",
                        parameter.name
                    ),
                ));
            }
            parameters.push((
                parameter.name.clone(),
                resolve_struct_type(&parse_type(&parameter.ty)?, structs),
            ));
        }
        signatures.insert(
            declaration.name.clone(),
            FunctionSignature {
                parameters,
                type_parameters: Vec::new(),
                return_type: resolve_struct_type(
                    &parse_return_type(&declaration.return_type)?,
                    structs,
                ),
                is_async: declaration.is_async,
                is_throwing: declaration.is_throwing,
                receiver: None,
                is_constructor: false,
                is_mutable_property: false,
                error_handling_allowed: false,
                error_type: None,
            },
        );
    }
    Ok(signatures)
}

pub(super) fn references_mutable_state(
    expr: &ast::Expr,
    symbols: &HashMap<String, (Type, bool)>,
) -> bool {
    references_state_matching(expr, &|name| {
        symbols.get(name).is_some_and(|(_, is_mutable)| *is_mutable)
    })
}

fn references_state_matching(expr: &ast::Expr, matches_name: &impl Fn(&str) -> bool) -> bool {
    match expr {
        ast::Expr::Name(name, _) => matches_name(name),
        ast::Expr::EnumCase { .. } => false,
        ast::Expr::Add(left, right, _)
        | ast::Expr::Arithmetic(left, _, right, _)
        | ast::Expr::Binary(left, _, right, _) => {
            references_state_matching(left, matches_name)
                || references_state_matching(right, matches_name)
        }
        ast::Expr::Negate(value, _) | ast::Expr::Not(value, _) => {
            references_state_matching(value, matches_name)
        }
        ast::Expr::Array(items, _) => items
            .iter()
            .any(|item| references_state_matching(item, matches_name)),
        ast::Expr::Map(entries, _) => entries.iter().any(|(key, value)| {
            references_state_matching(key, matches_name)
                || references_state_matching(value, matches_name)
        }),
        ast::Expr::Pair(first, second, _) => {
            references_state_matching(first, matches_name)
                || references_state_matching(second, matches_name)
        }
        ast::Expr::Triple(first, second, third, _) => {
            references_state_matching(first, matches_name)
                || references_state_matching(second, matches_name)
                || references_state_matching(third, matches_name)
        }
        ast::Expr::Call(_, _, arguments, _) => arguments
            .iter()
            .any(|argument| references_state_matching(argument, matches_name)),
        ast::Expr::CallNamed { arguments, .. } => arguments
            .values()
            .any(|argument| references_state_matching(argument, matches_name)),
        ast::Expr::MethodCall {
            base,
            arguments,
            named_arguments,
            ..
        } => {
            references_state_matching(base, matches_name)
                || arguments
                    .iter()
                    .any(|argument| references_state_matching(argument, matches_name))
                || named_arguments
                    .values()
                    .any(|argument| references_state_matching(argument, matches_name))
        }
        ast::Expr::Closure { body, .. } => references_state_matching(body, matches_name),
        ast::Expr::QualifiedCall {
            arguments,
            named_arguments,
            ..
        } => {
            arguments
                .iter()
                .any(|argument| references_state_matching(argument, matches_name))
                || named_arguments
                    .values()
                    .any(|argument| references_state_matching(argument, matches_name))
        }
        ast::Expr::Index {
            collection, index, ..
        } => {
            references_state_matching(collection, matches_name)
                || references_state_matching(index, matches_name)
        }
        ast::Expr::Member { base, .. } => match base.as_ref() {
            ast::Expr::Name(name, _) if name.chars().next().is_some_and(char::is_uppercase) => {
                false
            }
            _ => references_state_matching(base, matches_name),
        },
        ast::Expr::Range {
            start, end, step, ..
        } => {
            references_state_matching(start, matches_name)
                || references_state_matching(end, matches_name)
                || step
                    .as_deref()
                    .is_some_and(|value| references_state_matching(value, matches_name))
        }
        ast::Expr::Coalesce(left, right, _) => {
            references_state_matching(left, matches_name)
                || references_state_matching(right, matches_name)
        }
        ast::Expr::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            references_state_matching(condition, matches_name)
                || references_state_matching(then_value, matches_name)
                || references_state_matching(else_value, matches_name)
        }
        ast::Expr::Await(value, _) | ast::Expr::Try { expr: value, .. } => {
            references_state_matching(value, matches_name)
        }
        ast::Expr::Interpolation(parts, _) => parts.iter().any(|part| match part {
            ast::StringPart::Name(name) => matches_name(name),
            ast::StringPart::Expression(expression) => {
                references_state_matching(expression, matches_name)
            }
            ast::StringPart::Literal(_) => false,
        }),
        ast::Expr::String(_, _)
        | ast::Expr::Number(_, _)
        | ast::Expr::Bool(_, _)
        | ast::Expr::Null(_)
        | ast::Expr::ThemeToken(_, _)
        | ast::Expr::IsRegularWidth(_)
        | ast::Expr::IsCompactWidth(_)
        | ast::Expr::IsRegularHeight(_)
        | ast::Expr::IsCompactHeight(_) => false,
    }
}

pub(super) fn record_native_alias(
    name: &str,
    ty: &Type,
    initial: &Expr,
    aliases: &mut HashMap<String, String>,
) {
    if !matches!(ty, Type::Plugin { .. }) {
        return;
    }
    let Expr::State(source, _) = initial else {
        return;
    };
    let root = aliases
        .get(source)
        .cloned()
        .unwrap_or_else(|| source.clone());
    aliases.insert(name.to_owned(), root);
}

/// Contextual conversion for payload-bearing plugin enums. A plugin can expose
/// a compact native value enum while application code writes ordinary typed
/// values and literals.
fn lower_contextual_plugin_enum(
    expression: &ast::Expr,
    expected: &Type,
    ctx: &ExprContext<'_>,
) -> Result<Option<Expr>, CompileError> {
    let Type::Plugin { namespace, name } = expected else {
        return Ok(None);
    };
    let prefix = format!("{namespace}.{name}.");
    if matches!(expression, ast::Expr::Null(_)) {
        let case = ctx
            .symbols
            .iter()
            .filter(|(key, (ty, _))| key.starts_with(&prefix) && ty == expected)
            .map(|(key, _)| key.rsplit('.').next().unwrap_or_default().to_owned())
            .collect::<Vec<_>>();
        if let [case_name] = case.as_slice() {
            return Ok(Some(Expr::PluginEnumValue {
                namespace: namespace.clone(),
                enum_name: name.clone(),
                case_name: case_name.clone(),
            }));
        }
        return Ok(None);
    }
    let Some(actual_type) = infer_expr_type(expression, ctx.symbols, ctx.functions) else {
        return Ok(None);
    };
    if let Type::Optional(payload_type) = &actual_type {
        let mut matching = ctx
            .functions
            .iter()
            .filter(|(key, signature)| {
                key.starts_with(&prefix)
                    && signature.is_constructor
                    && signature.receiver.as_ref() == Some(expected)
                    && signature.parameters.len() == 1
                    && &signature.parameters[0].1 == payload_type.as_ref()
            })
            .collect::<Vec<_>>();
        let null_cases = ctx
            .functions
            .iter()
            .filter(|(key, signature)| {
                key.starts_with(&prefix)
                    && signature.is_constructor
                    && signature.receiver.as_ref() == Some(expected)
                    && signature.parameters.is_empty()
            })
            .collect::<Vec<_>>();
        if matching.len() != 1 || null_cases.len() != 1 {
            return Ok(None);
        }
        let Some((key, signature)) = matching.pop() else {
            return Ok(None);
        };
        let Some((payload_name, _)) = signature.parameters.first() else {
            return Ok(None);
        };
        let Some((null_key, _)) = null_cases.first() else {
            return Ok(None);
        };
        let value = lower_expr(expression, Some(&actual_type), ctx)?;
        return Ok(Some(Expr::PluginEnumOptionalConstructor {
            namespace: namespace.clone(),
            enum_name: name.clone(),
            case_name: key.rsplit('.').next().unwrap_or_default().to_owned(),
            null_case_name: null_key.rsplit('.').next().unwrap_or_default().to_owned(),
            payload_name: payload_name.clone(),
            value: Box::new(value),
            return_type: expected.clone(),
        }));
    }
    let mut matching = ctx
        .functions
        .iter()
        .filter(|(key, signature)| {
            key.starts_with(&prefix)
                && signature.is_constructor
                && signature.receiver.as_ref() == Some(expected)
                && signature.parameters.len() == 1
                && signature.parameters[0].1 == actual_type
        })
        .collect::<Vec<_>>();
    if matching.len() != 1 {
        return Ok(None);
    }
    let Some((key, signature)) = matching.pop() else {
        return Ok(None);
    };
    let case_name = key.rsplit('.').next().unwrap_or_default().to_owned();
    let Some((payload_name, payload_type)) = signature.parameters.first() else {
        return Ok(None);
    };
    let argument = lower_expr(expression, Some(payload_type), ctx)?;
    Ok(Some(Expr::PluginEnumConstructor {
        namespace: namespace.clone(),
        enum_name: name.clone(),
        case_name,
        payload_names: vec![payload_name.clone()],
        arguments: vec![argument],
        return_type: expected.clone(),
    }))
}

pub(super) fn lower_expr(
    expr: &ast::Expr,
    expected: Option<&Type>,
    ctx: &ExprContext<'_>,
) -> Result<Expr, CompileError> {
    let lowered = lower_expr_inner(expr, expected, ctx)?;
    if let Some(source_file) = ctx.source_file
        && lowered.is_throwing_call()
    {
        return Ok(Expr::Located {
            source_file: source_file.to_owned(),
            source_span: expr.span(),
            expression: Box::new(lowered),
        });
    }
    Ok(lowered)
}

fn lower_expr_inner(
    expr: &ast::Expr,
    expected: Option<&Type>,
    ctx: &ExprContext<'_>,
) -> Result<Expr, CompileError> {
    // A non-null value may be promoted to its optional type without a runtime
    // wrapper. Keep an already-optional expression and the `null` literal on
    // the outer type so their nullability is checked exactly.
    let expected = match expected {
        Some(Type::Optional(inner))
            if !matches!(expr, ast::Expr::Null(_))
                && !matches!(expr, ast::Expr::Conditional { .. })
                && !matches!(
                    expr,
                    ast::Expr::QualifiedCall {
                        namespace,
                        name,
                        type_arguments,
                        ..
                    } if namespace == "Storage" && name == "get" && type_arguments.is_empty()
                )
                && !matches!(
                    infer_expr_type(expr, ctx.symbols, ctx.functions),
                    Some(Type::Optional(_))
                ) =>
        {
            Some(inner.as_ref())
        }
        _ => expected,
    };
    if let Some(expected @ Type::Plugin { .. }) = expected
        && let Some(value) = lower_contextual_plugin_enum(expr, expected, ctx)?
    {
        return Ok(value);
    }
    match expr {
        ast::Expr::String(value, _) => {
            require_expected(expected, &Type::String, expr.span())?;
            Ok(Expr::String(value.clone()))
        }
        ast::Expr::Interpolation(parts, span) => {
            require_expected(expected, &Type::String, *span)?;
            let mut lowered = Vec::with_capacity(parts.len());
            for part in parts {
                match part {
                    ast::StringPart::Literal(value) => {
                        lowered.push(InterpolatedPart::Literal(value.clone()));
                    }
                    ast::StringPart::Name(name) => {
                        let value = lower_expr(&ast::Expr::Name(name.clone(), *span), None, ctx)?;
                        lowered.push(InterpolatedPart::Value(Box::new(value)));
                    }
                    ast::StringPart::Expression(expression) => {
                        let value = lower_expr(expression, None, ctx).map_err(|mut error| {
                            // Interpolation's AST was parsed from decoded
                            // content, not from an absolute source slice.
                            error.span = *span;
                            error
                        })?;
                        lowered.push(InterpolatedPart::Value(Box::new(value)));
                    }
                }
            }
            Ok(Expr::Interpolation(lowered))
        }
        ast::Expr::Bool(value, _) => {
            require_expected(expected, &Type::Bool, expr.span())?;
            Ok(Expr::Bool(*value))
        }
        ast::Expr::Conditional {
            condition,
            then_value,
            else_value,
            span,
        } => {
            let value_type = expected
                .cloned()
                .or_else(|| {
                    conditional_value_type(then_value, else_value, ctx.symbols, ctx.functions)
                })
                .ok_or_else(|| {
                    CompileError::new(
                        *span,
                        "cannot infer the `if` expression value type; add an explicit type context",
                    )
                })?;
            let condition = lower_expr(condition, Some(&Type::Bool), ctx)?;
            let then_value = lower_expr(then_value, Some(&value_type), ctx)?;
            let else_value = lower_expr(else_value, Some(&value_type), ctx)?;
            require_expected(expected, &value_type, *span)?;
            Ok(Expr::Conditional {
                condition: Box::new(condition),
                then_value: Box::new(then_value),
                else_value: Box::new(else_value),
                value_type,
            })
        }
        ast::Expr::Null(span) => {
            let Some(Type::Optional(inner)) = expected else {
                return Err(CompileError::new(
                    *span,
                    "`null` requires an explicitly typed optional value",
                ));
            };
            Ok(Expr::Null(Type::Optional(inner.clone())))
        }
        ast::Expr::IsRegularWidth(_) => {
            require_expected(expected, &Type::Bool, expr.span())?;
            Ok(Expr::IsRegularWidth)
        }
        ast::Expr::IsCompactWidth(_) => {
            require_expected(expected, &Type::Bool, expr.span())?;
            Ok(Expr::IsCompactWidth)
        }
        ast::Expr::IsRegularHeight(_) => {
            require_expected(expected, &Type::Bool, expr.span())?;
            Ok(Expr::IsRegularHeight)
        }
        ast::Expr::IsCompactHeight(_) => {
            require_expected(expected, &Type::Bool, expr.span())?;
            Ok(Expr::IsCompactHeight)
        }
        ast::Expr::Array(items, span) => {
            let element_type = match expected {
                Some(Type::Array(element_type)) => element_type,
                Some(Type::Set(element_type)) => element_type,
                _ => {
                    return Err(CompileError::new(
                        *span,
                        "`[...]` literals require an explicit Array<T> or Set<T> type",
                    ));
                }
            };
            let mut lowered = Vec::with_capacity(items.len());
            for item in items {
                lowered.push(lower_expr(item, Some(element_type), ctx)?);
            }
            if matches!(expected, Some(Type::Set(_))) {
                Ok(Expr::Set(lowered))
            } else {
                Ok(Expr::Array(lowered))
            }
        }
        ast::Expr::Map(entries, span) => {
            let Some(Type::Map(key_type, value_type)) = expected else {
                return Err(CompileError::new(
                    *span,
                    "map literals require an explicit Map<K, V> type",
                ));
            };
            let mut lowered = Vec::with_capacity(entries.len());
            for (key, value) in entries {
                lowered.push((
                    lower_expr(key, Some(key_type), ctx)?,
                    lower_expr(value, Some(value_type), ctx)?,
                ));
            }
            Ok(Expr::Map(lowered))
        }
        ast::Expr::Pair(first, second, span) => {
            let Some(Type::Pair(first_type, second_type)) = expected else {
                return Err(CompileError::new(
                    *span,
                    "Pair(...) requires an explicit Pair<A, B> type",
                ));
            };
            Ok(Expr::Pair(
                Box::new(lower_expr(first, Some(first_type), ctx)?),
                Box::new(lower_expr(second, Some(second_type), ctx)?),
            ))
        }
        ast::Expr::Triple(first, second, third, span) => {
            let Some(Type::Triple(first_type, second_type, third_type)) = expected else {
                return Err(CompileError::new(
                    *span,
                    "Triple(...) requires an explicit Triple<A, B, C> type",
                ));
            };
            Ok(Expr::Triple(
                Box::new(lower_expr(first, Some(first_type), ctx)?),
                Box::new(lower_expr(second, Some(second_type), ctx)?),
                Box::new(lower_expr(third, Some(third_type), ctx)?),
            ))
        }
        ast::Expr::Number(raw, span) => {
            let ty = match expected {
                Some(Type::Numeric(ty)) => *ty,
                Some(other) => {
                    let literal_type = Type::Numeric(if raw.contains('.') {
                        NumericType::Float64
                    } else {
                        NumericType::Int32
                    });
                    return Err(CompileError::new(
                        *span,
                        type_mismatch_message(other, &literal_type),
                    ));
                }
                None if raw.contains('.') => NumericType::Float64,
                None => NumericType::Int32,
            };
            validate_number(raw, ty, *span)?;
            Ok(Expr::Number {
                raw: raw.clone(),
                ty,
            })
        }
        ast::Expr::Name(name, span) => {
            if matches!(expected, Some(Type::Enum(enum_name)) if enum_name == "Permission") {
                if !is_permission_case(name) {
                    return Err(CompileError::new(
                        *span,
                        format!("unknown permission `{name}`"),
                    ));
                }
                return Ok(Expr::EnumValue {
                    enum_name: "Permission".to_owned(),
                    case_name: name.clone(),
                });
            }
            let Some((ty, _)) = ctx.symbols.get(name) else {
                return Err(CompileError::new(*span, format!("unknown state `{name}`")));
            };
            require_expected(expected, ty, *span)?;
            if name == "this" && matches!(ty, Type::Class { .. }) {
                Ok(Expr::This(ty.clone()))
            } else {
                Ok(Expr::State(name.clone(), ty.clone()))
            }
        }
        ast::Expr::EnumCase {
            enum_name,
            case_name,
            span,
        } => {
            if enum_name == "PermissionStatus" {
                if !is_permission_status_case(case_name) {
                    return Err(CompileError::new(
                        *span,
                        format!("unknown permission status `{enum_name}.{case_name}`"),
                    ));
                }
                let ty = Type::Enum("PermissionStatus".to_owned());
                require_expected(expected, &ty, *span)?;
                return Ok(Expr::EnumValue {
                    enum_name: enum_name.clone(),
                    case_name: case_name.clone(),
                });
            }
            if enum_name == "Permission" {
                if !is_permission_case(case_name) {
                    return Err(CompileError::new(
                        *span,
                        format!("unknown permission `{enum_name}.{case_name}`"),
                    ));
                }
                let ty = Type::Enum("Permission".to_owned());
                require_expected(expected, &ty, *span)?;
                return Ok(Expr::EnumValue {
                    enum_name: enum_name.clone(),
                    case_name: case_name.clone(),
                });
            }
            let key = format!("{enum_name}.{case_name}");
            let Some((ty @ Type::Enum(_), _)) = ctx.symbols.get(&key) else {
                return Err(CompileError::new(
                    *span,
                    format!("unknown enum case `{enum_name}.{case_name}`"),
                ));
            };
            require_expected(expected, ty, *span)?;
            Ok(Expr::EnumValue {
                enum_name: enum_name.clone(),
                case_name: case_name.clone(),
            })
        }
        ast::Expr::ThemeToken(name, span) => Err(CompileError::new(
            *span,
            format!("`Theme.{name}` can only be used in supported style options"),
        )),
        ast::Expr::Add(left, right, span) => {
            if expected == Some(&Type::String)
                || matches!(
                    infer_expr_type(left, ctx.symbols, ctx.functions),
                    Some(Type::String)
                )
                || matches!(
                    infer_expr_type(right, ctx.symbols, ctx.functions),
                    Some(Type::String)
                )
            {
                let left = lower_expr(left, Some(&Type::String), ctx)?;
                let right = lower_expr(right, Some(&Type::String), ctx)?;
                return Ok(Expr::Concat(Box::new(left), Box::new(right)));
            }
            let ty = expected
                .and_then(as_numeric_type)
                .or_else(|| {
                    infer_expr_type(left, ctx.symbols, ctx.functions)
                        .and_then(|ty| as_numeric_type(&ty))
                })
                .or_else(|| {
                    infer_expr_type(right, ctx.symbols, ctx.functions)
                        .and_then(|ty| as_numeric_type(&ty))
                })
                .ok_or_else(|| {
                    CompileError::new(*span, "`+` requires numeric values of the same type")
                })?;
            let numeric = Type::Numeric(ty);
            if let Some(expected) = expected
                && expected != &numeric
            {
                return Err(CompileError::new(
                    *span,
                    type_mismatch_message(expected, &numeric),
                ));
            }
            let left = lower_expr(left, Some(&numeric), ctx)?;
            let right = lower_expr(right, Some(&numeric), ctx)?;
            let left_type = expr_numeric_type(&left);
            let right_type = expr_numeric_type(&right);
            if left_type != Some(ty) || right_type != Some(ty) {
                return Err(CompileError::new(
                    *span,
                    format!(
                        "`+` needs operands with the same numeric type; the left side is `{}` and the right side is `{}`",
                        left_type.map(numeric_name).unwrap_or("unknown"),
                        right_type.map(numeric_name).unwrap_or("unknown")
                    ),
                ));
            }
            Ok(Expr::Add(Box::new(left), Box::new(right), ty))
        }
        ast::Expr::Arithmetic(left, operator, right, span) => {
            let ty = expected
                .and_then(as_numeric_type)
                .or_else(|| {
                    infer_expr_type(left, ctx.symbols, ctx.functions)
                        .and_then(|ty| as_numeric_type(&ty))
                })
                .or_else(|| {
                    infer_expr_type(right, ctx.symbols, ctx.functions)
                        .and_then(|ty| as_numeric_type(&ty))
                })
                .ok_or_else(|| {
                    CompileError::new(*span, "arithmetic operators require numeric values")
                })?;
            let numeric = Type::Numeric(ty);
            if let Some(expected) = expected
                && expected != &numeric
            {
                return Err(CompileError::new(
                    *span,
                    type_mismatch_message(expected, &numeric),
                ));
            }
            let left = lower_expr(left, Some(&numeric), ctx)?;
            let right = lower_expr(right, Some(&numeric), ctx)?;
            let left_type = expr_numeric_type(&left);
            let right_type = expr_numeric_type(&right);
            if left_type != Some(ty) || right_type != Some(ty) {
                return Err(CompileError::new(
                    *span,
                    format!(
                        "arithmetic needs operands with the same numeric type; the left side is `{}` and the right side is `{}`",
                        left_type.map(numeric_name).unwrap_or("unknown"),
                        right_type.map(numeric_name).unwrap_or("unknown")
                    ),
                ));
            }
            let op = match operator {
                ast::ArithmeticOp::Subtract => IrArithmeticOp::Subtract,
                ast::ArithmeticOp::Multiply => IrArithmeticOp::Multiply,
                ast::ArithmeticOp::Divide => IrArithmeticOp::Divide,
                ast::ArithmeticOp::Remainder => IrArithmeticOp::Remainder,
            };
            Ok(Expr::Arithmetic {
                op,
                left: Box::new(left),
                right: Box::new(right),
                ty,
            })
        }
        ast::Expr::Negate(value, span) => {
            let ty = expected
                .and_then(as_numeric_type)
                .or_else(|| {
                    infer_expr_type(value, ctx.symbols, ctx.functions)
                        .and_then(|ty| as_numeric_type(&ty))
                })
                .ok_or_else(|| CompileError::new(*span, "unary `-` requires a numeric value"))?;
            let numeric = Type::Numeric(ty);
            if let Some(expected) = expected
                && expected != &numeric
            {
                return Err(CompileError::new(
                    *span,
                    type_mismatch_message(expected, &numeric),
                ));
            }
            let value = lower_expr(value, Some(&numeric), ctx)?;
            if expr_numeric_type(&value) != Some(ty) {
                return Err(CompileError::new(
                    *span,
                    "unary `-` requires a numeric value",
                ));
            }
            Ok(Expr::Negate {
                value: Box::new(value),
                ty,
            })
        }
        ast::Expr::Not(value, _span) => {
            let value = lower_expr(value, Some(&Type::Bool), ctx)?;
            Ok(Expr::Not(Box::new(value)))
        }
        ast::Expr::Binary(left, operator, right, span) => {
            lower_binary(left, *operator, right, *span, expected, ctx)
        }
        ast::Expr::Call(name, type_arguments, arguments, span) => {
            lower_call(name, type_arguments, arguments, *span, expected, ctx, false)
        }
        ast::Expr::CallNamed {
            name,
            type_arguments,
            positional,
            arguments,
            span,
        } => lower_named_call(
            name,
            type_arguments,
            positional,
            arguments,
            *span,
            expected,
            ctx,
            false,
        ),
        ast::Expr::MethodCall {
            base,
            name,
            type_arguments,
            arguments,
            named_arguments,
            span,
        } => {
            if matches!(
                infer_expr_type(base, ctx.symbols, ctx.functions),
                Some(Type::ComponentRef { .. })
            ) {
                return lower_component_ref_method_call(
                    base,
                    name,
                    arguments,
                    named_arguments,
                    *span,
                    expected,
                    ctx,
                );
            }
            if matches!(
                infer_expr_type(base, ctx.symbols, ctx.functions),
                Some(Type::NetworkResponse)
            ) {
                let Some(api) =
                    super::core_api::lookup_method(super::core_api::ApiType::NetworkResponse, name)
                else {
                    return Err(CompileError::new(
                        *span,
                        format!("`NetworkResponse` has no method `{name}`"),
                    ));
                };
                return lower_network_response_method_call(
                    base,
                    name,
                    CallArguments {
                        type_arguments,
                        arguments,
                        named_arguments,
                        span: *span,
                        expected,
                        ctx,
                        awaited: false,
                    },
                    api,
                );
            }
            if let Some((namespace, enum_name)) = qualified_plugin_enum_path(base)
                && ctx
                    .functions
                    .contains_key(&format!("{namespace}.{enum_name}.{name}"))
            {
                return lower_plugin_call(
                    namespace,
                    &format!("{enum_name}.{name}"),
                    CallArguments {
                        type_arguments,
                        arguments,
                        named_arguments,
                        span: *span,
                        expected,
                        ctx,
                        awaited: false,
                    },
                );
            }
            if let Some(Type::Class { .. }) = infer_expr_type(base, ctx.symbols, ctx.functions) {
                return lower_plugin_method_call(
                    base,
                    name,
                    CallArguments {
                        type_arguments,
                        arguments,
                        named_arguments,
                        span: *span,
                        expected,
                        ctx,
                        awaited: false,
                    },
                );
            }
            if matches!(
                infer_expr_type(base, ctx.symbols, ctx.functions),
                Some(Type::Plugin {
                    namespace,
                    name
                }) if namespace == "Regex" && name == "Regex"
            ) {
                if !type_arguments.is_empty() {
                    return Err(CompileError::new(
                        *span,
                        "type arguments are not supported on Regex methods",
                    ));
                }
                return lower_regex_method_call(
                    base,
                    name,
                    arguments,
                    named_arguments,
                    *span,
                    expected,
                    ctx,
                );
            }
            if matches!(
                infer_expr_type(base, ctx.symbols, ctx.functions),
                Some(Type::Plugin { .. } | Type::Class { .. })
            ) {
                lower_plugin_method_call(
                    base,
                    name,
                    CallArguments {
                        type_arguments,
                        arguments,
                        named_arguments,
                        span: *span,
                        expected,
                        ctx,
                        awaited: false,
                    },
                )
            } else {
                if !type_arguments.is_empty() {
                    return Err(CompileError::new(
                        *span,
                        "type arguments are only supported on plugin methods",
                    ));
                }
                if !named_arguments.is_empty() {
                    return Err(CompileError::new(
                        *span,
                        "named arguments are not supported for this method call",
                    ));
                }
                if let Some(Type::String) = infer_expr_type(base, ctx.symbols, ctx.functions) {
                    return lower_string_method(base, name, arguments, *span, expected, ctx);
                }
                if let Some(Type::Map(key_type, value_type)) =
                    infer_expr_type(base, ctx.symbols, ctx.functions)
                {
                    return lower_map_method(
                        base,
                        name,
                        &key_type,
                        &value_type,
                        arguments,
                        *span,
                        expected,
                        ctx,
                    );
                }
                if is_collection_utility(name) {
                    lower_collection_utility(base, name, arguments, *span, expected, ctx)
                } else {
                    lower_collection_transform(base, name, arguments, *span, expected, ctx)
                }
            }
        }
        ast::Expr::Closure { span, .. } => Err(CompileError::new(
            *span,
            "closures are only valid as collection transformation callbacks",
        )),
        ast::Expr::QualifiedCall {
            namespace,
            name,
            type_arguments,
            arguments,
            named_arguments,
            span,
        } => lower_native_call(
            namespace,
            name,
            CallArguments {
                type_arguments,
                arguments,
                named_arguments,
                span: *span,
                expected,
                ctx,
                awaited: false,
            },
        ),
        ast::Expr::Index {
            collection,
            index,
            optional,
            span,
        } => {
            let inferred_collection_type = infer_expr_type(collection, ctx.symbols, ctx.functions);
            let (index_type, result_type, collection_type) = match inferred_collection_type {
                Some(Type::Array(_)) if *optional => {
                    return Err(CompileError::new(
                        *span,
                        "`?[index]` requires an optional Array<T> or Map<K, V> value",
                    ));
                }
                Some(Type::Map(_, _)) if *optional => {
                    return Err(CompileError::new(
                        *span,
                        "`?[index]` requires an optional Array<T> or Map<K, V> value",
                    ));
                }
                Some(Type::Array(element_type)) => (
                    Type::Numeric(NumericType::Int32),
                    (*element_type).clone(),
                    Type::Array(element_type),
                ),
                Some(Type::Map(key_type, value_type)) => (
                    (*key_type).clone(),
                    Type::Optional(value_type.clone()),
                    Type::Map(key_type, value_type),
                ),
                Some(Type::Optional(inner)) if *optional => match *inner {
                    Type::Array(element_type) => (
                        Type::Numeric(NumericType::Int32),
                        Type::Optional(element_type.clone()),
                        Type::Optional(Box::new(Type::Array(element_type))),
                    ),
                    Type::Map(key_type, value_type) => (
                        (*key_type).clone(),
                        Type::Optional(value_type.clone()),
                        Type::Optional(Box::new(Type::Map(key_type, value_type))),
                    ),
                    _ => {
                        return Err(CompileError::new(
                            *span,
                            "optional collection indexing requires an optional Array<T> or Map<K, V> value",
                        ));
                    }
                },
                Some(Type::Optional(_)) => {
                    return Err(CompileError::new(
                        *span,
                        "optional collections require `?[index]` for safe indexing",
                    ));
                }
                _ => {
                    return Err(CompileError::new(
                        *span,
                        "collection indexing requires an Array<T> or Map<K, V> value",
                    ));
                }
            };
            let lowered_collection = lower_expr(collection, Some(&collection_type), ctx)?;
            let lowered_index = lower_expr(index, Some(&index_type), ctx)?;
            require_expected(expected, &result_type, *span)?;
            Ok(Expr::Index {
                collection: Box::new(lowered_collection),
                index: Box::new(lowered_index),
                optional: *optional,
                collection_type,
                element_type: result_type,
            })
        }
        ast::Expr::Member {
            base,
            name,
            optional,
            span,
        } => {
            if !*optional
                && let ast::Expr::Member {
                    base: root,
                    name: set_name,
                    optional: false,
                    ..
                } = base.as_ref()
                && let ast::Expr::Name(root_name, _) = root.as_ref()
                && root_name == "Icons"
            {
                return lower_icon_member(set_name, name, *span, expected, ctx);
            }
            if !*optional && let ast::Expr::Name(namespace, _) = base.as_ref() {
                if namespace == "Icons" {
                    return Err(CompileError::new(
                        *span,
                        format!(
                            "specify an icon name after `Icons.{name}`, such as `Icons.{name}.search`"
                        ),
                    ));
                }
                let geometry = match (namespace.as_str(), name.as_str()) {
                    ("Layout", "screenWidth") => Some(Expr::ScreenWidth),
                    ("Layout", "screenHeight") => Some(Expr::ScreenHeight),
                    ("SystemInsets", "top") => Some(Expr::SystemInset(LayoutEdge::Top)),
                    ("SystemInsets", "bottom") => Some(Expr::SystemInset(LayoutEdge::Bottom)),
                    ("SystemInsets", "leading") => Some(Expr::SystemInset(LayoutEdge::Leading)),
                    ("SystemInsets", "trailing") => Some(Expr::SystemInset(LayoutEdge::Trailing)),
                    _ => None,
                };
                if let Some(geometry) = geometry {
                    require_expected(expected, &Type::Numeric(NumericType::Float64), *span)?;
                    return Ok(geometry);
                }
            }
            if !*optional
                && let ast::Expr::Name(class_name, _) = base.as_ref()
                && let Some((field_type, _)) = ctx.symbols.get(&format!("{class_name}::{name}"))
            {
                let Type::Class {
                    name: class_type_name,
                    fields,
                    constructor_parameter_count,
                } = infer_expr_type(base, ctx.symbols, ctx.functions).unwrap_or_else(|| {
                    Type::Class {
                        name: class_name.clone(),
                        fields: Vec::new(),
                        constructor_parameter_count: 0,
                    }
                })
                else {
                    return Err(CompileError::new(
                        *span,
                        format!("`{class_name}` is not a class"),
                    ));
                };
                let class_type = Type::Class {
                    name: class_type_name,
                    fields,
                    constructor_parameter_count,
                };
                require_expected(expected, field_type, *span)?;
                return Ok(Expr::Member {
                    base: Box::new(Expr::State(class_name.clone(), class_type.clone())),
                    name: name.clone(),
                    optional: false,
                    base_type: class_type,
                    field_type: field_type.clone(),
                    kind: MemberKind::ClassStaticField(name.clone()),
                });
            }
            if !*optional
                && let ast::Expr::Name(class_name, _) = base.as_ref()
                && let Some((ty, _)) = ctx.symbols.get(&format!("{class_name}::{name}"))
            {
                require_expected(expected, ty, *span)?;
                return Ok(Expr::State(format!("{class_name}::{name}"), ty.clone()));
            }
            if !*optional
                && let Some((namespace, enum_name)) = qualified_plugin_enum_path(base)
                && let Some((ty @ Type::Plugin { .. }, _)) =
                    ctx.symbols.get(&format!("{namespace}.{enum_name}.{name}"))
            {
                require_expected(expected, ty, *span)?;
                return Ok(Expr::PluginEnumValue {
                    namespace: namespace.to_owned(),
                    enum_name: enum_name.to_owned(),
                    case_name: name.clone(),
                });
            }
            if !*optional
                && name == "isOnline"
                && matches!(base.as_ref(), ast::Expr::Name(namespace, _) if namespace == "Network")
            {
                let return_type = Type::Bool;
                require_expected(expected, &return_type, *span)?;
                return Ok(Expr::NativeCall {
                    receiver: None,
                    namespace: "Network".to_owned(),
                    name: "isOnline".to_owned(),
                    arguments: Vec::new(),
                    codecs: Vec::new(),
                    return_type,
                    source_span: Some(*span),
                    is_async: false,
                    is_throwing: false,
                });
            }
            if !*optional && let ast::Expr::Name(enum_name, _) = base.as_ref() {
                if enum_name == "PermissionStatus" && is_permission_status_case(name) {
                    let ty = Type::Enum("PermissionStatus".to_owned());
                    require_expected(expected, &ty, *span)?;
                    return Ok(Expr::EnumValue {
                        enum_name: enum_name.clone(),
                        case_name: name.clone(),
                    });
                }
                if enum_name == "Permission" && is_permission_case(name) {
                    let ty = Type::Enum("Permission".to_owned());
                    require_expected(expected, &ty, *span)?;
                    return Ok(Expr::EnumValue {
                        enum_name: enum_name.clone(),
                        case_name: name.clone(),
                    });
                }
                let key = format!("{enum_name}.{name}");
                if let Some((ty @ Type::Enum(_), _)) = ctx.symbols.get(&key) {
                    require_expected(expected, ty, *span)?;
                    return Ok(Expr::EnumValue {
                        enum_name: enum_name.clone(),
                        case_name: name.clone(),
                    });
                }
            }
            let Some(base_type) = infer_expr_type(base, ctx.symbols, ctx.functions) else {
                return Err(CompileError::new(
                    *span,
                    format!("cannot access member `{name}` on an untyped value"),
                ));
            };
            if !*optional
                && let Type::Map(key_type, value_type) = &base_type
                && matches!(name.as_str(), "keys" | "values")
            {
                let return_type = if name == "keys" {
                    Type::Array(Box::new((**key_type).clone()))
                } else {
                    Type::Array(Box::new((**value_type).clone()))
                };
                require_expected(expected, &return_type, *span)?;
                let receiver = lower_expr(base, Some(&base_type), ctx)?;
                return Ok(Expr::NativeCall {
                    receiver: Some(Box::new(receiver)),
                    namespace: "__NexaMap".to_owned(),
                    name: name.clone(),
                    arguments: Vec::new(),
                    codecs: Vec::new(),
                    return_type,
                    source_span: Some(*span),
                    is_async: false,
                    is_throwing: false,
                });
            }
            let (member_base_type, field_type) = if *optional {
                let Type::Optional(inner) = &base_type else {
                    return Err(CompileError::new(
                        *span,
                        "`?.` requires an optional Pair, Triple, struct, or collection value",
                    ));
                };
                let Some(field_type) = member_field_type_with_plugins(inner, name, ctx.functions)
                else {
                    return Err(CompileError::new(
                        *span,
                        format!("`{}` has no member `{name}`", type_name(inner)),
                    ));
                };
                // Safe member access follows Swift/Kotlin optional-chain
                // semantics: an already-optional member stays one optional
                // level instead of becoming a nested optional type.
                (base_type.clone(), optional_type(field_type))
            } else {
                if matches!(base_type, Type::Optional(_)) {
                    return Err(CompileError::new(
                        *span,
                        "optional values require `?.` for member access",
                    ));
                }
                let Some(field_type) =
                    member_field_type_with_plugins(&base_type, name, ctx.functions)
                else {
                    return Err(CompileError::new(
                        *span,
                        format!("`{}` has no member `{name}`", type_name(&base_type)),
                    ));
                };
                (base_type.clone(), field_type)
            };
            let base = lower_expr(base, Some(&member_base_type), ctx)?;
            require_expected(expected, &field_type, *span)?;
            let tuple_type = match &member_base_type {
                Type::Optional(inner) => inner.as_ref(),
                base_type => base_type,
            };
            // The (base type, member name) pair was validated above; record
            // the dispatch decision once so renderers match on it instead of
            // re-deriving legality.
            let kind = match (tuple_type, name.as_str()) {
                (Type::Pair(_, _), "first") | (Type::Triple(_, _, _), "first") => {
                    MemberKind::TupleIndex(TuplePosition::First)
                }
                (Type::Pair(_, _), "second") | (Type::Triple(_, _, _), "second") => {
                    MemberKind::TupleIndex(TuplePosition::Second)
                }
                (Type::Triple(_, _, _), "third") => MemberKind::TupleIndex(TuplePosition::Third),
                (Type::Struct { .. }, field) => MemberKind::StructField(field.to_owned()),
                (Type::Class { .. }, field) => MemberKind::ClassField(field.to_owned()),
                (Type::Plugin { .. }, field) => MemberKind::PluginField(field.to_owned()),
                (Type::NetworkResponse, "statusCode") => MemberKind::NetworkStatusCode,
                (Type::NetworkResponse, "body") => MemberKind::NetworkBody,
                (Type::Array(_) | Type::Set(_) | Type::Map(_, _), "count") => {
                    MemberKind::CollectionCount
                }
                (Type::Array(_) | Type::Set(_) | Type::Map(_, _), "isEmpty") => {
                    MemberKind::CollectionIsEmpty
                }
                (Type::String, "trimmed") => MemberKind::StringTrimmed,
                (Type::Signal(_), "value") => MemberKind::SignalValue,
                (Type::Result(_, _), "isSuccess") => MemberKind::ResultIsSuccess,
                (Type::Result(_, _), "value") => MemberKind::ResultValue,
                (Type::Result(_, _), "error") => MemberKind::ResultError,
                _ => {
                    return Err(CompileError::new(
                        *span,
                        format!("`{}` has no member `{name}`", type_name(&member_base_type)),
                    ));
                }
            };
            Ok(Expr::Member {
                base: Box::new(base),
                name: name.clone(),
                optional: *optional,
                base_type: member_base_type,
                field_type,
                kind,
            })
        }
        ast::Expr::Range { span, .. } => Err(CompileError::new(
            *span,
            "ranges are only valid as `for` loop iterables",
        )),
        ast::Expr::Coalesce(left, right, span) => {
            let Some(Type::Optional(inner)) = infer_expr_type(left, ctx.symbols, ctx.functions)
            else {
                return Err(CompileError::new(
                    *span,
                    "left side of `??` must be an optional value",
                ));
            };
            let optional_type = Type::Optional(inner.clone());
            let lowered_left = lower_expr(left, Some(&optional_type), ctx)?;
            // A generic plugin call reports its *unsubstituted* signature type
            // to inference, so the concrete value type comes from the lowered
            // call: the right side must see the type the left actually bound.
            let inner = match lowered_type(&lowered_left) {
                Some(Type::Optional(resolved)) => *resolved,
                _ => *inner,
            };
            let lowered_right = lower_expr(right, Some(&inner), ctx)?;
            require_expected(expected, &inner, *span)?;
            Ok(Expr::Coalesce(
                Box::new(lowered_left),
                Box::new(lowered_right),
            ))
        }
        ast::Expr::Await(value, span) => {
            if !ctx.allow_await {
                return Err(CompileError::new(
                    *span,
                    "`await` is only allowed in an async function or `onAppear async` block",
                ));
            }
            let call = match value.as_ref() {
                ast::Expr::Call(name, type_arguments, arguments, call_span) => lower_call(
                    name,
                    type_arguments,
                    arguments,
                    *call_span,
                    expected,
                    ctx,
                    true,
                )?,
                ast::Expr::CallNamed {
                    name,
                    type_arguments,
                    positional,
                    arguments,
                    span: call_span,
                } => lower_named_call(
                    name,
                    type_arguments,
                    positional,
                    arguments,
                    *call_span,
                    expected,
                    ctx,
                    true,
                )?,
                ast::Expr::QualifiedCall {
                    namespace,
                    name,
                    type_arguments,
                    arguments,
                    named_arguments,
                    span: call_span,
                } if namespace == "Navigation" && name == "pushForResult" => {
                    if !ctx.allow_navigation_actions {
                        return Err(CompileError::new(
                            *call_span,
                            "Navigation.pushForResult is only allowed inside a declared screen",
                        ));
                    }
                    if !type_arguments.is_empty() {
                        return Err(CompileError::new(
                            *call_span,
                            "Navigation.pushForResult does not accept type arguments",
                        ));
                    }
                    if !named_arguments.is_empty() {
                        return Err(CompileError::new(
                            *call_span,
                            "Navigation.pushForResult does not accept named arguments",
                        ));
                    }
                    if arguments.len() != 1 {
                        return Err(CompileError::new(
                            *call_span,
                            "Navigation.pushForResult expects one screen target, such as `ContactPicker`",
                        ));
                    }
                    let Some(screen_ids) = ctx.screen_ids else {
                        return Err(CompileError::new(
                            *call_span,
                            "Navigation.pushForResult requires declared app screens",
                        ));
                    };
                    let registries = TypeRegistries {
                        structs: ctx.structs,
                        enums: ctx.enums,
                        nullable_generic_plugin_reads: ctx.nullable_generic_plugin_reads,
                        screen_ids: ctx.screen_ids,
                        allow_navigation_actions: ctx.allow_navigation_actions,
                        screen_return_type: None,
                        source_file: ctx.source_file,
                        custom_icons: ctx.custom_icons,
                        themes: ctx.themes,
                    };
                    let (screen, route_arguments) =
                        ast::split_navigation_target(arguments[0].clone());
                    let (destination, lowered_args) = super::components::lower_screen_target(
                        &screen,
                        route_arguments,
                        screen_ids,
                        ctx.symbols,
                        ctx.functions,
                        registries,
                        "Navigation.pushForResult destination",
                    )?;
                    let result_type = screen_ids
                        .values()
                        .find(|sig| sig.id == destination)
                        .and_then(|sig| sig.return_type.clone())
                        .ok_or_else(|| {
                            CompileError::new(
                                *call_span,
                                "Navigation.pushForResult requires the target screen to declare a return type (`-> Type`)",
                            )
                        })?;
                    Expr::NavigationPushForResult {
                        destination,
                        arguments: lowered_args,
                        result_type,
                    }
                }
                ast::Expr::QualifiedCall {
                    namespace,
                    name,
                    type_arguments,
                    arguments,
                    named_arguments,
                    span: call_span,
                } => lower_native_call(
                    namespace,
                    name,
                    CallArguments {
                        type_arguments,
                        arguments,
                        named_arguments,
                        span: *call_span,
                        expected,
                        ctx,
                        awaited: true,
                    },
                )?,
                ast::Expr::MethodCall {
                    base,
                    name,
                    type_arguments,
                    arguments,
                    named_arguments,
                    span: call_span,
                } if matches!(
                    infer_expr_type(base, ctx.symbols, ctx.functions),
                    Some(Type::Plugin { .. } | Type::Class { .. } | Type::ComponentRef { .. })
                ) =>
                {
                    if matches!(
                        infer_expr_type(base, ctx.symbols, ctx.functions),
                        Some(Type::Plugin {
                            namespace,
                            name: class_name,
                        }) if namespace == "Regex" && class_name == "Regex"
                    ) {
                        return Err(CompileError::new(
                            *call_span,
                            format!("Regex.{name} is synchronous and cannot be awaited"),
                        ));
                    }
                    lower_plugin_method_call(
                        base,
                        name,
                        CallArguments {
                            type_arguments,
                            arguments,
                            named_arguments,
                            span: *call_span,
                            expected,
                            ctx,
                            awaited: true,
                        },
                    )?
                }
                _ => {
                    return Err(CompileError::new(
                        *span,
                        "`await` must be applied to an async function call",
                    ));
                }
            };
            if call.is_throwing_call() {
                if ctx
                    .functions
                    .values()
                    .any(|signature| signature.error_handling_allowed)
                {
                    Ok(Expr::TryAwait(Box::new(call)))
                } else {
                    Err(CompileError::new(
                        *span,
                        "native async call may throw; wrap it in a `try { ... } catch { ... }` action",
                    ))
                }
            } else {
                Ok(Expr::Await(Box::new(call)))
            }
        }
        ast::Expr::Try { expr: inner, span } => {
            let lowered = lower_expr(inner, None, ctx)?;
            let ty = infer_expr_type(inner, ctx.symbols, ctx.functions).ok_or_else(|| {
                CompileError::new(*span, "cannot infer type of expression for `?` operator")
            })?;
            let (val_ty, err_ty) = match ty {
                Type::Result(v, e) => (*v, *e),
                other => {
                    return Err(CompileError::new(
                        *span,
                        format!(
                            "the `?` operator can only be applied to `Result` values, found `{}`",
                            type_name(&other)
                        ),
                    ));
                }
            };
            require_expected(expected, &val_ty, *span)?;
            Ok(Expr::Try {
                expr: Box::new(lowered),
                value_type: val_ty,
                error_type: err_ty,
            })
        }
    }
}

fn lower_collection_transform(
    base: &ast::Expr,
    name: &str,
    arguments: &[ast::Expr],
    span: Span,
    expected: Option<&Type>,
    ctx: &ExprContext<'_>,
) -> Result<Expr, CompileError> {
    let operation = match name {
        "map" => CollectionTransform::Map,
        "flatMap" => CollectionTransform::FlatMap,
        "filter" => CollectionTransform::Filter,
        "reduce" => CollectionTransform::Reduce,
        "sortedBy" => CollectionTransform::SortedBy,
        "groupedBy" => CollectionTransform::GroupedBy,
        _ => {
            return Err(CompileError::new(
                span,
                format!(
                    "unknown collection method `{name}`; supported methods are `map`, `flatMap`, `filter`, `reduce`, `sortedBy`, and `groupedBy`"
                ),
            ));
        }
    };
    let Some(base_type) = infer_expr_type(base, ctx.symbols, ctx.functions) else {
        return Err(CompileError::new(
            span,
            "collection transformation requires a typed Array<T> value",
        ));
    };
    let Type::Array(element_type) = &base_type else {
        return Err(CompileError::new(
            span,
            "collection transformations currently support Array<T> values only",
        ));
    };
    let (initial, closure) = match operation {
        CollectionTransform::Map
        | CollectionTransform::FlatMap
        | CollectionTransform::Filter
        | CollectionTransform::SortedBy
        | CollectionTransform::GroupedBy => {
            if arguments.len() != 1 {
                return Err(CompileError::new(
                    span,
                    format!("`{name}` expects exactly one closure argument"),
                ));
            }
            (None, &arguments[0])
        }
        CollectionTransform::Reduce => {
            if arguments.len() != 2 {
                return Err(CompileError::new(
                    span,
                    "`reduce` expects an initial value and one closure argument",
                ));
            }
            (Some(&arguments[0]), &arguments[1])
        }
    };
    let ast::Expr::Closure {
        parameters,
        body,
        span: closure_span,
    } = closure
    else {
        return Err(CompileError::new(
            closure.span(),
            "collection transformations require an inline closure such as `{ item -> item }`",
        ));
    };
    let initial_type = initial.and_then(|value| infer_expr_type(value, ctx.symbols, ctx.functions));
    let lowered_initial = match initial {
        Some(value) => Some(Box::new(lower_expr(value, initial_type.as_ref(), ctx)?)),
        None => None,
    };
    let mut parameter_types = vec![element_type.as_ref().clone()];
    if operation == CollectionTransform::Reduce {
        let initial_value = initial
            .ok_or_else(|| CompileError::new(*closure_span, "reduce requires an initial value"))?;
        let initial_type = initial_type.clone().ok_or_else(|| {
            CompileError::new(
                initial_value.span(),
                "cannot infer the type of the reduce initial value",
            )
        })?;
        parameter_types.insert(0, initial_type);
    }
    if parameters.len() != parameter_types.len() {
        return Err(CompileError::new(
            *closure_span,
            format!(
                "`{name}` closure expects {} parameter(s), found {}",
                parameter_types.len(),
                parameters.len()
            ),
        ));
    }
    let mut scoped_symbols = ctx.symbols.clone();
    let mut names = HashSet::with_capacity(parameters.len());
    for (parameter, parameter_type) in parameters.iter().zip(parameter_types.iter()) {
        if !names.insert(parameter) {
            return Err(CompileError::new(
                *closure_span,
                format!("closure parameter `{parameter}` is declared more than once"),
            ));
        }
        scoped_symbols.insert(parameter.clone(), (parameter_type.clone(), false));
    }
    let body_expected = match operation {
        CollectionTransform::Filter => Some(Type::Bool),
        CollectionTransform::Map => expected.and_then(|ty| match ty {
            Type::Array(element) => Some(element.as_ref().clone()),
            _ => None,
        }),
        CollectionTransform::FlatMap => expected.and_then(|ty| match ty {
            Type::Array(element) => Some(Type::Array(element.clone())),
            _ => None,
        }),
        CollectionTransform::Reduce => expected.cloned(),
        CollectionTransform::SortedBy => None,
        CollectionTransform::GroupedBy => None,
    };
    let inferred_body_type = body_expected
        .clone()
        .or_else(|| infer_expr_type(body, &scoped_symbols, ctx.functions));
    let closure_context = ExprContext {
        symbols: &scoped_symbols,
        // Collection callbacks are synchronous. Preserve the remaining type
        // registries and feature flags so class statics and typed plugin calls
        // resolve the same way inside callbacks as they do in their caller.
        allow_await: false,
        ..*ctx
    };
    let lowered_body = lower_expr(
        body,
        body_expected.as_ref().or(inferred_body_type.as_ref()),
        &closure_context,
    )?;
    let Some(body_type) = inferred_body_type else {
        return Err(CompileError::new(
            *closure_span,
            "cannot infer the closure result type; add an explicit collection type",
        ));
    };
    if operation == CollectionTransform::Filter && body_type != Type::Bool {
        return Err(CompileError::new(
            *closure_span,
            "`filter` closures must return Bool",
        ));
    }
    if operation == CollectionTransform::SortedBy
        && !matches!(&body_type, Type::String | Type::Numeric(_))
    {
        return Err(CompileError::new(
            *closure_span,
            "`sortedBy` keys must be String or a numeric type",
        ));
    }
    if operation == CollectionTransform::GroupedBy
        && !matches!(&body_type, Type::String | Type::Numeric(_))
    {
        return Err(CompileError::new(
            *closure_span,
            "`groupedBy` keys must be String or a numeric type",
        ));
    }
    if operation == CollectionTransform::FlatMap && !matches!(&body_type, Type::Array(_)) {
        return Err(CompileError::new(
            *closure_span,
            "`flatMap` closures must return an Array<T>",
        ));
    }
    let result_type = match operation {
        CollectionTransform::Map => Type::Array(Box::new(body_type)),
        CollectionTransform::FlatMap => body_type,
        CollectionTransform::Filter => Type::Array(Box::new(element_type.as_ref().clone())),
        CollectionTransform::Reduce => body_type,
        CollectionTransform::SortedBy => Type::Array(Box::new(element_type.as_ref().clone())),
        CollectionTransform::GroupedBy => Type::Array(Box::new(Type::Array(Box::new(
            element_type.as_ref().clone(),
        )))),
    };
    require_expected(expected, &result_type, span)?;
    let lowered_base = lower_expr(base, Some(&base_type), ctx)?;
    Ok(Expr::CollectionTransform {
        operation,
        collection: Box::new(lowered_base),
        initial: lowered_initial,
        closure: Box::new(Expr::Closure {
            parameters: parameters.clone(),
            body: Box::new(lowered_body),
        }),
    })
}

fn lower_string_method(
    base: &ast::Expr,
    name: &str,
    arguments: &[ast::Expr],
    span: Span,
    expected: Option<&Type>,
    ctx: &ExprContext<'_>,
) -> Result<Expr, CompileError> {
    let (return_type, expected_arg_count) = match name {
        "trim" | "toLowercase" | "toUppercase" | "normalizeNFKD" => (Type::String, 0),
        "split" => (Type::Array(Box::new(Type::String)), 1),
        "contains" | "startsWith" | "endsWith" => (Type::Bool, 1),
        _ => {
            return Err(CompileError::new(
                span,
                format!("unknown String method `{name}`"),
            ));
        }
    };
    if arguments.len() != expected_arg_count {
        return Err(CompileError::new(
            span,
            format!(
                "`{name}` expects {expected_arg_count} argument(s), got {}",
                arguments.len()
            ),
        ));
    }
    require_expected(expected, &return_type, span)?;
    let receiver = lower_expr(base, Some(&Type::String), ctx)?;
    let string_type = Type::String;
    let mut lowered_args = Vec::with_capacity(arguments.len());
    for (i, arg) in arguments.iter().enumerate() {
        let lowered = lower_expr(arg, Some(&string_type), ctx)?;
        lowered_args.push((format!("arg{i}"), lowered));
    }
    Ok(Expr::NativeCall {
        receiver: Some(Box::new(receiver)),
        namespace: "__NexaString".to_owned(),
        name: name.to_owned(),
        arguments: lowered_args,
        codecs: Vec::new(),
        return_type,
        source_span: Some(span),
        is_async: false,
        is_throwing: false,
    })
}

fn lower_network_response_method_call(
    base: &ast::Expr,
    method: &str,
    call: CallArguments<'_, '_>,
    api: &super::core_api::CoreApiDefinition,
) -> Result<Expr, CompileError> {
    let CallArguments {
        type_arguments,
        arguments,
        named_arguments,
        span,
        expected,
        ctx,
        ..
    } = call;
    if !type_arguments.is_empty() {
        return Err(CompileError::new(
            span,
            "type arguments are not supported on NetworkResponse methods",
        ));
    }
    let lowered_arguments = lower_api_arguments(api, arguments, named_arguments, span, ctx)?;
    let return_type = api.result.to_ir();
    require_expected(expected, &return_type, span)?;
    let receiver = lower_expr(base, Some(&Type::NetworkResponse), ctx)?;
    Ok(Expr::NativeCall {
        receiver: Some(Box::new(receiver)),
        namespace: "__NexaNetworkResponse".to_owned(),
        name: method.to_owned(),
        arguments: lowered_arguments,
        codecs: Vec::new(),
        return_type,
        source_span: Some(span),
        is_async: api.asynchronous,
        is_throwing: api.throwing,
    })
}

#[allow(clippy::too_many_arguments)]
fn lower_map_method(
    base: &ast::Expr,
    name: &str,
    key_type: &Type,
    value_type: &Type,
    arguments: &[ast::Expr],
    span: Span,
    expected: Option<&Type>,
    ctx: &ExprContext<'_>,
) -> Result<Expr, CompileError> {
    let (return_type, expected_arg_count) = match name {
        "get" => (Type::Optional(Box::new(value_type.clone())), 1),
        "contains" => (Type::Bool, 1),
        "keys" => (Type::Array(Box::new(key_type.clone())), 0),
        "values" => (Type::Array(Box::new(value_type.clone())), 0),
        _ => {
            return Err(CompileError::new(
                span,
                format!("unknown Map method `{name}`"),
            ));
        }
    };
    if arguments.len() != expected_arg_count {
        return Err(CompileError::new(
            span,
            format!(
                "`{name}` expects {expected_arg_count} argument(s), got {}",
                arguments.len()
            ),
        ));
    }
    require_expected(expected, &return_type, span)?;
    let map_type = Type::Map(Box::new(key_type.clone()), Box::new(value_type.clone()));
    let receiver = lower_expr(base, Some(&map_type), ctx)?;
    let mut lowered_args = Vec::with_capacity(arguments.len());
    if expected_arg_count == 1 {
        let lowered = lower_expr(&arguments[0], Some(key_type), ctx)?;
        lowered_args.push(("key".to_owned(), lowered));
    }
    Ok(Expr::NativeCall {
        receiver: Some(Box::new(receiver)),
        namespace: "__NexaMap".to_owned(),
        name: name.to_owned(),
        arguments: lowered_args,
        codecs: Vec::new(),
        return_type,
        source_span: Some(span),
        is_async: false,
        is_throwing: false,
    })
}

fn is_collection_utility(name: &str) -> bool {
    matches!(
        name,
        "random" | "first" | "last" | "shuffled" | "reverse" | "slice" | "take" | "appending"
    )
}

fn lower_collection_utility(
    base: &ast::Expr,
    name: &str,
    arguments: &[ast::Expr],
    span: Span,
    expected: Option<&Type>,
    ctx: &ExprContext<'_>,
) -> Result<Expr, CompileError> {
    let operation = match name {
        "random" => CollectionUtilityKind::Random,
        "first" => CollectionUtilityKind::First,
        "last" => CollectionUtilityKind::Last,
        "shuffled" => CollectionUtilityKind::Shuffled,
        "reverse" => CollectionUtilityKind::Reverse,
        "slice" => CollectionUtilityKind::Slice,
        "take" => CollectionUtilityKind::Take,
        "appending" => CollectionUtilityKind::Appending,
        _ => {
            return Err(CompileError::new(
                span,
                format!("unknown collection method `{name}`"),
            ));
        }
    };
    let Some(Type::Array(element_type)) = infer_expr_type(base, ctx.symbols, ctx.functions) else {
        return Err(CompileError::new(
            span,
            format!("`{name}` requires an Array<T> receiver"),
        ));
    };

    let (start, end, inclusive) = match operation {
        CollectionUtilityKind::Random
        | CollectionUtilityKind::First
        | CollectionUtilityKind::Last
        | CollectionUtilityKind::Shuffled
        | CollectionUtilityKind::Reverse => {
            if !arguments.is_empty() {
                return Err(CompileError::new(
                    span,
                    format!("`{name}` does not accept arguments"),
                ));
            }
            (None, None, false)
        }
        CollectionUtilityKind::Take => {
            if arguments.len() != 1 {
                return Err(CompileError::new(span, "`take` expects one item count"));
            }
            let int32 = Type::Numeric(NumericType::Int32);
            (
                None,
                Some(Box::new(lower_expr(&arguments[0], Some(&int32), ctx)?)),
                false,
            )
        }
        CollectionUtilityKind::Appending => {
            if arguments.len() != 1 {
                return Err(CompileError::new(span, "`appending` expects one item"));
            }
            (
                None,
                Some(Box::new(lower_expr(
                    &arguments[0],
                    Some(&element_type),
                    ctx,
                )?)),
                false,
            )
        }
        CollectionUtilityKind::Slice => {
            let [
                ast::Expr::Range {
                    start,
                    end,
                    inclusive,
                    step,
                    span: range_span,
                },
            ] = arguments
            else {
                return Err(CompileError::new(
                    span,
                    "`slice` expects one range argument, such as `slice(0..3)`",
                ));
            };
            if step.is_some() {
                return Err(CompileError::new(
                    *range_span,
                    "`slice` does not support a stepped range",
                ));
            }
            let int32 = Type::Numeric(NumericType::Int32);
            (
                Some(Box::new(lower_expr(start, Some(&int32), ctx)?)),
                Some(Box::new(lower_expr(end, Some(&int32), ctx)?)),
                *inclusive,
            )
        }
    };

    let result_type = collection_utility_result_type(operation, &element_type);
    require_expected(expected, &result_type, span)?;
    let collection = lower_expr(base, Some(&Type::Array(element_type.clone())), ctx)?;
    Ok(Expr::CollectionUtility {
        operation,
        collection: Box::new(collection),
        start,
        end,
        inclusive,
        element_type: *element_type,
    })
}

fn infer_collection_utility_type(
    base: &ast::Expr,
    name: &str,
    arguments: &[ast::Expr],
    symbols: &HashMap<String, (Type, bool)>,
    functions: &FunctionSignatures,
) -> Option<Type> {
    let operation = match name {
        "random" => CollectionUtilityKind::Random,
        "first" => CollectionUtilityKind::First,
        "last" => CollectionUtilityKind::Last,
        "shuffled" => CollectionUtilityKind::Shuffled,
        "reverse" => CollectionUtilityKind::Reverse,
        "slice" => CollectionUtilityKind::Slice,
        "take" => CollectionUtilityKind::Take,
        "appending" => CollectionUtilityKind::Appending,
        _ => return None,
    };
    let Type::Array(element_type) = infer_expr_type(base, symbols, functions)? else {
        return None;
    };
    match operation {
        CollectionUtilityKind::Random
        | CollectionUtilityKind::First
        | CollectionUtilityKind::Last
            if arguments.is_empty() =>
        {
            Some(Type::Optional(element_type))
        }
        CollectionUtilityKind::Shuffled | CollectionUtilityKind::Reverse
            if arguments.is_empty() =>
        {
            Some(Type::Array(element_type))
        }
        CollectionUtilityKind::Slice
            if matches!(arguments, [ast::Expr::Range { step: None, .. }]) =>
        {
            Some(Type::Array(element_type))
        }
        CollectionUtilityKind::Take if arguments.len() == 1 => Some(Type::Array(element_type)),
        CollectionUtilityKind::Appending if arguments.len() == 1 => Some(Type::Array(element_type)),
        _ => None,
    }
}

fn collection_utility_result_type(operation: CollectionUtilityKind, element_type: &Type) -> Type {
    match operation {
        CollectionUtilityKind::Random => Type::Optional(Box::new(element_type.clone())),
        CollectionUtilityKind::First | CollectionUtilityKind::Last => {
            Type::Optional(Box::new(element_type.clone()))
        }
        CollectionUtilityKind::Shuffled
        | CollectionUtilityKind::Reverse
        | CollectionUtilityKind::Slice
        | CollectionUtilityKind::Take => Type::Array(Box::new(element_type.clone())),
        CollectionUtilityKind::Appending => Type::Array(Box::new(element_type.clone())),
    }
}

fn infer_collection_transform_type(
    base: &ast::Expr,
    name: &str,
    arguments: &[ast::Expr],
    symbols: &HashMap<String, (Type, bool)>,
    functions: &FunctionSignatures,
) -> Option<Type> {
    let operation = match name {
        "map" => CollectionTransform::Map,
        "flatMap" => CollectionTransform::FlatMap,
        "filter" => CollectionTransform::Filter,
        "reduce" => CollectionTransform::Reduce,
        "sortedBy" => CollectionTransform::SortedBy,
        "groupedBy" => CollectionTransform::GroupedBy,
        _ => return None,
    };
    let Type::Array(element_type) = infer_expr_type(base, symbols, functions)? else {
        return None;
    };
    let (initial, closure) = match operation {
        CollectionTransform::Map
        | CollectionTransform::FlatMap
        | CollectionTransform::Filter
        | CollectionTransform::SortedBy
        | CollectionTransform::GroupedBy
            if arguments.len() == 1 =>
        {
            (None, &arguments[0])
        }
        CollectionTransform::Reduce if arguments.len() == 2 => (Some(&arguments[0]), &arguments[1]),
        _ => return None,
    };
    let ast::Expr::Closure {
        parameters, body, ..
    } = closure
    else {
        return None;
    };
    let initial_type = initial.and_then(|value| infer_expr_type(value, symbols, functions));
    let mut parameter_types = vec![element_type.as_ref().clone()];
    if operation == CollectionTransform::Reduce {
        parameter_types.insert(0, initial_type?);
    }
    if parameters.len() != parameter_types.len() {
        return None;
    }
    let mut scoped_symbols = symbols.clone();
    for (parameter, parameter_type) in parameters.iter().zip(parameter_types) {
        scoped_symbols.insert(parameter.clone(), (parameter_type, false));
    }
    let body_type = infer_expr_type(body, &scoped_symbols, functions)?;
    match operation {
        CollectionTransform::Map => Some(Type::Array(Box::new(body_type))),
        CollectionTransform::FlatMap if matches!(&body_type, Type::Array(_)) => Some(body_type),
        CollectionTransform::Filter if body_type == Type::Bool => Some(Type::Array(element_type)),
        CollectionTransform::Reduce => Some(body_type),
        CollectionTransform::SortedBy if matches!(&body_type, Type::String | Type::Numeric(_)) => {
            Some(Type::Array(element_type))
        }
        CollectionTransform::GroupedBy if matches!(&body_type, Type::String | Type::Numeric(_)) => {
            Some(Type::Array(Box::new(Type::Array(element_type))))
        }
        _ => None,
    }
}

fn lower_call(
    name: &str,
    type_arguments: &[ast::TypeSyntax],
    arguments: &[ast::Expr],
    span: Span,
    expected: Option<&Type>,
    ctx: &ExprContext<'_>,
    awaited: bool,
) -> Result<Expr, CompileError> {
    if name == "Icon" {
        return lower_icon_constructor(
            type_arguments,
            arguments,
            None,
            span,
            expected,
            ctx,
            awaited,
        );
    }
    if name == "ComponentRef" {
        if awaited {
            return Err(CompileError::new(
                span,
                "ComponentRef creation is synchronous and cannot be awaited",
            ));
        }
        if !arguments.is_empty() {
            return Err(CompileError::new(
                span,
                "ComponentRef creation does not take value arguments",
            ));
        }
        if type_arguments.len() != 1 {
            return Err(CompileError::new(
                span,
                "ComponentRef expects one component type argument, such as `ComponentRef<FastList>()`",
            ));
        }
        let Some(Type::ComponentRef { namespace, name }) =
            type_arguments.first().and_then(component_ref_target)
        else {
            return Err(CompileError::new(
                type_arguments
                    .first()
                    .map(ast::TypeSyntax::span)
                    .unwrap_or(span),
                "ComponentRef target must be `FastList`, `ScrollView`, `BottomSheet`, `TextInput`, a reusable component with declared methods, or a native component such as `Media.VideoView`",
            ));
        };
        if namespace != "Nexa"
            && !ctx
                .functions
                .contains_key(&format!("{namespace}.{name}.__component_ref"))
        {
            return Err(CompileError::new(
                span,
                format!("unknown native component ref target `{namespace}.{name}`"),
            ));
        }
        if namespace == "Nexa"
            && name != "FastList"
            && name != "ScrollView"
            && name != "BottomSheet"
            && name != "TextInput"
            && !ctx
                .functions
                .contains_key(&format!("Nexa.{name}.__component_ref"))
        {
            return Err(CompileError::new(
                span,
                format!("component `{name}` does not declare ref methods"),
            ));
        }
        let return_type = Type::ComponentRef {
            namespace: namespace.clone(),
            name: name.clone(),
        };
        require_expected(expected, &return_type, span)?;
        return Ok(Expr::ComponentRefCreate {
            namespace,
            name,
            identity: format!("{}:{}", span.start, span.end),
        });
    }
    if !type_arguments.is_empty() {
        return Err(CompileError::new(
            span,
            "type arguments are only supported on plugin methods",
        ));
    }
    if name == "Regex" {
        if awaited {
            return Err(CompileError::new(
                span,
                "`Regex` construction is synchronous and cannot be awaited",
            ));
        }
        if arguments.len() != 1 {
            return Err(CompileError::new(
                span,
                "`Regex` expects exactly one pattern argument",
            ));
        }
        let return_type = regex_type();
        require_expected(expected, &return_type, span)?;
        return Ok(Expr::NativeCall {
            receiver: None,
            namespace: "Regex".to_owned(),
            name: "new".to_owned(),
            arguments: vec![(
                "pattern".to_owned(),
                lower_expr(&arguments[0], Some(&Type::String), ctx)?,
            )],
            codecs: Vec::new(),
            return_type,
            source_span: Some(span),
            is_async: false,
            is_throwing: false,
        });
    }
    if name == "Ok" {
        if arguments.len() != 1 {
            return Err(CompileError::new(span, "`Ok` expects exactly 1 argument"));
        }
        let (expected_val, expected_err) = match expected {
            Some(Type::Result(v, e)) => (Some(v.as_ref()), Some(e.as_ref())),
            _ => (None, None),
        };
        let lowered_val = lower_expr(&arguments[0], expected_val, ctx)?;
        let val_ty =
            infer_expr_type(&arguments[0], ctx.symbols, ctx.functions).unwrap_or(Type::Void);
        let err_ty = expected_err.cloned().unwrap_or(Type::String);
        let result_ty = Type::Result(Box::new(val_ty.clone()), Box::new(err_ty.clone()));
        require_expected(expected, &result_ty, span)?;
        return Ok(Expr::ResultOk {
            value: Box::new(lowered_val),
            value_type: val_ty,
            error_type: err_ty,
        });
    }
    if name == "Err" {
        if arguments.len() != 1 {
            return Err(CompileError::new(span, "`Err` expects exactly 1 argument"));
        }
        let (expected_val, expected_err) = match expected {
            Some(Type::Result(v, e)) => (Some(v.as_ref()), Some(e.as_ref())),
            _ => (None, None),
        };
        let lowered_err = lower_expr(&arguments[0], expected_err, ctx)?;
        let err_ty =
            infer_expr_type(&arguments[0], ctx.symbols, ctx.functions).unwrap_or(Type::String);
        let val_ty = expected_val.cloned().unwrap_or(Type::Void);
        let result_ty = Type::Result(Box::new(val_ty.clone()), Box::new(err_ty.clone()));
        require_expected(expected, &result_ty, span)?;
        return Ok(Expr::ResultErr {
            error: Box::new(lowered_err),
            value_type: val_ty,
            error_type: err_ty,
        });
    }
    let Some(signature) = ctx.functions.get(name) else {
        return Err(CompileError::new(
            span,
            format!("unknown function `{name}`"),
        ));
    };
    if arguments.len() != signature.parameters.len() {
        return Err(CompileError::new(
            span,
            format!(
                "function `{name}` expects {} argument(s), found {}",
                signature.parameters.len(),
                arguments.len()
            ),
        ));
    }
    if signature.is_async && !awaited {
        return Err(CompileError::new(
            span,
            format!("async function `{name}` must be awaited"),
        ));
    }
    if awaited && !signature.is_async {
        return Err(CompileError::new(
            span,
            format!("function `{name}` is not async and cannot be awaited"),
        ));
    }
    if awaited && !ctx.allow_await {
        return Err(CompileError::new(
            span,
            "`await` is only allowed in an async function or `onAppear async` block",
        ));
    }
    require_expected(expected, &signature.return_type, span)?;
    if signature.is_throwing {
        reject_unhandled_plugin_errors(name, signature, span)?;
    }
    let lowered = arguments
        .iter()
        .zip(&signature.parameters)
        .map(|(argument, (_, ty))| lower_expr(argument, Some(ty), ctx))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Expr::Call {
        name: name.to_owned(),
        arguments: lowered,
        return_type: signature.return_type.clone(),
        is_async: signature.is_async,
        is_throwing: signature.is_throwing,
        is_constructor: signature.is_constructor
            || matches!(
                &signature.return_type,
                Type::Struct {
                    name: struct_name,
                    ..
                } | Type::Class {
                    name: struct_name,
                    ..
                } if struct_name == name
            ),
    })
}

fn lower_component_ref_method_call(
    base: &ast::Expr,
    name: &str,
    arguments: &[ast::Expr],
    named_arguments: &BTreeMap<String, ast::Expr>,
    span: Span,
    expected: Option<&Type>,
    ctx: &ExprContext<'_>,
) -> Result<Expr, CompileError> {
    let Some(Type::ComponentRef {
        namespace,
        name: component,
    }) = infer_expr_type(base, ctx.symbols, ctx.functions)
    else {
        return Err(CompileError::new(
            span,
            "method receiver is not a component reference",
        ));
    };
    if namespace == "Nexa" && component == "BottomSheet" {
        if !matches!(name, "present" | "dismiss") {
            return Err(CompileError::new(
                span,
                format!("unknown BottomSheet ref method `{name}`"),
            ));
        }
        if !arguments.is_empty() || !named_arguments.is_empty() {
            return Err(CompileError::new(
                span,
                format!("BottomSheet ref method `{name}` takes no arguments"),
            ));
        }
        let error = Type::ComponentRefError(Box::new(Type::Void));
        let return_type = Type::Result(Box::new(Type::Void), Box::new(error));
        require_expected(expected, &return_type, span)?;
        let receiver = lower_expr(base, None, ctx)?;
        return Ok(Expr::NativeCall {
            receiver: Some(Box::new(receiver)),
            namespace: "NexaBottomSheetRef".to_owned(),
            name: name.to_owned(),
            arguments: Vec::new(),
            codecs: Vec::new(),
            return_type,
            source_span: Some(span),
            is_async: false,
            is_throwing: false,
        });
    }
    if namespace == "Nexa" && component == "TextInput" {
        if !matches!(name, "focus" | "blur") {
            return Err(CompileError::new(
                span,
                format!("unknown TextInput ref method `{name}`"),
            ));
        }
        if !arguments.is_empty() || !named_arguments.is_empty() {
            return Err(CompileError::new(
                span,
                format!("TextInput ref method `{name}` takes no arguments"),
            ));
        }
        let error = Type::ComponentRefError(Box::new(Type::Void));
        let return_type = Type::Result(Box::new(Type::Void), Box::new(error));
        require_expected(expected, &return_type, span)?;
        return Ok(Expr::NativeCall {
            receiver: Some(Box::new(lower_expr(base, None, ctx)?)),
            namespace: "NexaTextInputRef".to_owned(),
            name: name.to_owned(),
            arguments: Vec::new(),
            codecs: Vec::new(),
            return_type,
            source_span: Some(span),
            is_async: false,
            is_throwing: false,
        });
    }
    if namespace == "Nexa" && component == "ScrollView" {
        let signature: &[(&str, Type)] = match name {
            "scrollToTop" | "scrollToEnd" => &[("animated", Type::Bool)],
            "scrollToOffset" => &[
                ("offset", Type::Numeric(NumericType::Float64)),
                ("animated", Type::Bool),
            ],
            _ => {
                return Err(CompileError::new(
                    span,
                    format!("unknown ScrollView ref method `{name}`"),
                ));
            }
        };
        if arguments.len() > signature.len() {
            return Err(CompileError::new(
                span,
                format!(
                    "ScrollView ref method `{name}` accepts at most {} argument(s)",
                    signature.len()
                ),
            ));
        }
        let mut supplied = vec![None; signature.len()];
        for (index, argument) in arguments.iter().enumerate() {
            supplied[index] = Some(argument);
        }
        for (parameter, argument) in named_arguments {
            let Some(index) = signature.iter().position(|(name, _)| name == parameter) else {
                return Err(CompileError::new(
                    argument.span(),
                    format!("unknown argument `{parameter}` for ScrollView ref method `{name}`"),
                ));
            };
            if supplied[index].replace(argument).is_some() {
                return Err(CompileError::new(
                    argument.span(),
                    format!("argument `{parameter}` was provided more than once to `{name}`"),
                ));
            }
        }
        let mut lowered = Vec::with_capacity(signature.len());
        for ((parameter, ty), argument) in signature.iter().zip(supplied) {
            let value = if let Some(argument) = argument {
                lower_expr(argument, Some(ty), ctx)?
            } else if *parameter == "animated" {
                Expr::Bool(true)
            } else {
                return Err(CompileError::new(
                    span,
                    format!("ScrollView ref method `{name}` requires `{parameter}`"),
                ));
            };
            lowered.push(((*parameter).to_owned(), value));
        }
        let error = Type::ComponentRefError(Box::new(Type::Void));
        let return_type = Type::Result(Box::new(Type::Void), Box::new(error));
        require_expected(expected, &return_type, span)?;
        return Ok(Expr::NativeCall {
            receiver: Some(Box::new(lower_expr(base, None, ctx)?)),
            namespace: "NexaScrollViewRef".to_owned(),
            name: name.to_owned(),
            arguments: lowered,
            codecs: Vec::new(),
            return_type,
            source_span: Some(span),
            is_async: false,
            is_throwing: false,
        });
    }
    if namespace != "Nexa" || component != "FastList" {
        return lower_plugin_method_call(
            base,
            name,
            CallArguments {
                type_arguments: &[],
                arguments,
                named_arguments,
                span,
                expected,
                ctx,
                awaited: false,
            },
        );
    }
    let signature: &[(&str, Type)] = match name {
        "scrollToIndex" => &[
            ("index", Type::Numeric(NumericType::Int32)),
            ("animated", Type::Bool),
            ("viewPosition", Type::Numeric(NumericType::Float64)),
        ],
        "scrollToTop" | "scrollToEnd" => &[("animated", Type::Bool)],
        "scrollToOffset" => &[
            ("offset", Type::Numeric(NumericType::Float64)),
            ("animated", Type::Bool),
        ],
        _ => {
            return Err(CompileError::new(
                span,
                format!("unknown FastList ref method `{name}`"),
            ));
        }
    };
    if arguments.len() > signature.len() {
        return Err(CompileError::new(
            span,
            format!(
                "FastList ref method `{name}` accepts at most {} argument(s)",
                signature.len()
            ),
        ));
    }
    let mut supplied = vec![None; signature.len()];
    for (index, argument) in arguments.iter().enumerate() {
        supplied[index] = Some(argument);
    }
    for (parameter, argument) in named_arguments {
        let Some(index) = signature.iter().position(|(name, _)| name == parameter) else {
            return Err(CompileError::new(
                argument.span(),
                format!("unknown argument `{parameter}` for FastList ref method `{name}`"),
            ));
        };
        if supplied[index].replace(argument).is_some() {
            return Err(CompileError::new(
                argument.span(),
                format!("argument `{parameter}` was provided more than once to `{name}`"),
            ));
        }
    }
    let mut lowered = Vec::with_capacity(signature.len());
    for ((parameter, ty), argument) in signature.iter().zip(supplied) {
        let value = if let Some(argument) = argument {
            lower_expr(argument, Some(ty), ctx)?
        } else if *parameter == "animated" {
            Expr::Bool(true)
        } else if *parameter == "viewPosition" {
            Expr::Number {
                raw: "0.0".to_owned(),
                ty: NumericType::Float64,
            }
        } else {
            return Err(CompileError::new(
                span,
                format!("FastList ref method `{name}` requires `{parameter}`"),
            ));
        };
        lowered.push(((*parameter).to_owned(), value));
    }
    let error = Type::ComponentRefError(Box::new(Type::Void));
    let return_type = Type::Result(Box::new(Type::Void), Box::new(error));
    require_expected(expected, &return_type, span)?;
    Ok(Expr::NativeCall {
        receiver: Some(Box::new(lower_expr(base, None, ctx)?)),
        namespace: "NexaFastListRef".to_owned(),
        name: name.to_owned(),
        arguments: lowered,
        codecs: Vec::new(),
        return_type,
        source_span: Some(span),
        is_async: false,
        is_throwing: false,
    })
}

fn lower_icon_member(
    set_name: &str,
    icon_name: &str,
    span: Span,
    expected: Option<&Type>,
    ctx: &ExprContext<'_>,
) -> Result<Expr, CompileError> {
    require_expected(expected, &Type::Icon, span)?;
    if set_name == "system" {
        let icon = nexa_ir::SystemIcon::shared(icon_name).ok_or_else(|| {
            CompileError::new(
                span,
                format!(
                    "unknown system icon `Icons.system.{icon_name}`; custom icons use `Icons.<Set>.<name>`"
                ),
            )
        })?;
        return Ok(Expr::Icon(Box::new(nexa_ir::IconSpec::system(icon))));
    }
    let sets = ctx
        .custom_icons
        .map(|icons| icons.sets.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let Some(icon_set) = ctx.custom_icons.and_then(|icons| icons.sets.get(set_name)) else {
        let detail = if sets.is_empty() {
            "no custom icon sets were found".to_owned()
        } else {
            format!("available sets: {}", sets.join(", "))
        };
        return Err(CompileError::new(
            span,
            format!("unknown custom icon set `Icons.{set_name}`; {detail}"),
        ));
    };
    if !icon_set.icons.contains_key(icon_name) {
        let known = icon_set.icons.keys().cloned().collect::<Vec<_>>();
        let detail = format!("available icons in `{set_name}`: {}", known.join(", "));
        return Err(CompileError::new(
            span,
            format!("unknown custom icon `Icons.{set_name}.{icon_name}`; {detail}"),
        ));
    }
    let (font_family, font_resource, glyph, raw_layers) = ctx
        .resolve_custom_icon(set_name, icon_name)
        .ok_or_else(|| {
            CompileError::new(
                span,
                format!("custom icon `Icons.{set_name}.{icon_name}` could not be resolved"),
            )
        })?;
    let mut layers: Vec<nexa_ir::IconGlyphLayer> = raw_layers
        .into_iter()
        .map(|layer| nexa_ir::IconGlyphLayer {
            glyph: layer.glyph,
            rgba: layer.rgba,
            tintable: layer.tintable,
        })
        .collect();
    let mut final_glyph = glyph;
    let mut color = None;
    if let [layer] = layers.as_slice() {
        final_glyph = layer.glyph;
        if !layer.tintable {
            let [red, green, blue, alpha] = layer.rgba;
            color = Some(nexa_ir::ColorExpression::Static(
                nexa_ir::ColorValue::Static(nexa_ir::Color {
                    red,
                    green,
                    blue,
                    alpha,
                }),
            ));
        }
        layers.clear();
    }
    Ok(Expr::Icon(Box::new(nexa_ir::IconSpec {
        source: nexa_ir::IconSource::FontGlyph {
            font_family,
            font_resource,
            glyph: final_glyph,
            layers,
        },
        description: None,
        size: None,
        color,
        layer_colors: Vec::new(),
    })))
}

pub(super) fn lower_icon_constructor(
    type_arguments: &[ast::TypeSyntax],
    positional: &[ast::Expr],
    named_arguments: Option<&BTreeMap<String, ast::Expr>>,
    span: Span,
    expected: Option<&Type>,
    ctx: &ExprContext<'_>,
    awaited: bool,
) -> Result<Expr, CompileError> {
    if awaited {
        return Err(CompileError::new(
            span,
            "Icon is synchronous and cannot be awaited",
        ));
    }
    if !type_arguments.is_empty() {
        return Err(CompileError::new(span, "Icon does not take type arguments"));
    }
    if positional.is_empty() {
        return Err(CompileError::new(
            span,
            "Icon requires an icon value as its first argument, such as `Icons.system.search` or `Icons.Brand.heart`",
        ));
    }
    if positional.len() > 1 {
        return Err(CompileError::new(
            positional[1].span(),
            "Icon accepts only one positional icon argument",
        ));
    }
    let mut description = None;
    let mut size = None;
    let mut color = None;
    let mut layer_colors = Vec::new();
    let parse_icon_color = |expr: &ast::Expr| -> Result<nexa_ir::ColorExpression, CompileError> {
        if matches!(expr, ast::Expr::String(_, _) | ast::Expr::ThemeToken(_, _)) {
            let empty_themes = super::themes::ThemeSymbols::default();
            let themes = ctx.themes.unwrap_or(&empty_themes);
            super::styles::parse_color(expr.clone(), themes, "Icon color")
                .map(nexa_ir::ColorExpression::Static)
        } else {
            lower_expr(expr, Some(&Type::String), ctx)
                .map(|lowered| nexa_ir::ColorExpression::Dynamic(Box::new(lowered)))
        }
    };
    if let Some(arguments) = named_arguments {
        for (key, value) in arguments {
            match key.as_str() {
                "description" => {
                    let ast::Expr::String(text, _) = value else {
                        return Err(CompileError::new(
                            value.span(),
                            "Icon description must be a string literal",
                        ));
                    };
                    description = Some(text.clone());
                }
                "size" => {
                    let parsed = super::properties::lower_number_property(
                        value.clone(),
                        "Icon size",
                        false,
                        Some((
                            0.0001,
                            512.0,
                            "Icon size must be positive and no greater than 512",
                        )),
                        ctx,
                    )?;
                    size = Some(parsed);
                }
                "color" => {
                    if let ast::Expr::Array(items, array_span) = value {
                        if items.is_empty() {
                            return Err(CompileError::new(
                                *array_span,
                                "Icon color array cannot be empty",
                            ));
                        }
                        for item in items {
                            layer_colors.push(parse_icon_color(item)?);
                        }
                    } else {
                        color = Some(parse_icon_color(value)?);
                    }
                }
                _ => {
                    return Err(CompileError::new(
                        value.span(),
                        format!("Icon has no argument `{key}`; use `color:` to tint an icon"),
                    ));
                }
            }
        }
    }
    require_expected(expected, &Type::Icon, span)?;
    let base_expr = lower_expr(&positional[0], Some(&Type::Icon), ctx)?;
    if let Expr::Icon(mut spec) = base_expr {
        if let Some(description) = description {
            spec.description = Some(description);
        }
        let dynamic_size = match size {
            Some(nexa_ir::NumberExpression::Static(fixed)) => {
                spec.size = Some(fixed);
                None
            }
            dynamic => dynamic,
        };
        if let Some(color) = color {
            spec.color = Some(color);
            spec.layer_colors.clear();
        } else if !layer_colors.is_empty() {
            spec.layer_colors = layer_colors;
            spec.color = None;
        }
        if let Some(dynamic_size) = dynamic_size {
            return Ok(Expr::IconWith {
                base: Box::new(Expr::Icon(spec)),
                description: None,
                size: Some(dynamic_size),
                color: None,
                layer_colors: Vec::new(),
            });
        }
        return Ok(Expr::Icon(spec));
    }
    if description.is_none() && size.is_none() && color.is_none() && layer_colors.is_empty() {
        return Ok(base_expr);
    }
    Ok(Expr::IconWith {
        base: Box::new(base_expr),
        description,
        size,
        color,
        layer_colors,
    })
}

#[allow(clippy::too_many_arguments)]
fn lower_named_call(
    name: &str,
    type_arguments: &[ast::TypeSyntax],
    positional: &[ast::Expr],
    named_arguments: &BTreeMap<String, ast::Expr>,
    span: Span,
    expected: Option<&Type>,
    ctx: &ExprContext<'_>,
    awaited: bool,
) -> Result<Expr, CompileError> {
    if name == "Icon" {
        return lower_icon_constructor(
            type_arguments,
            positional,
            Some(named_arguments),
            span,
            expected,
            ctx,
            awaited,
        );
    }
    if !positional.is_empty() {
        return Err(CompileError::new(
            span,
            format!("`{name}` does not support mixing positional and named arguments"),
        ));
    }
    if name == "Regex" {
        if named_arguments.len() != 1 || !named_arguments.contains_key("pattern") {
            return Err(CompileError::new(
                span,
                "`Regex` requires the named argument `pattern`",
            ));
        }
        return lower_call(
            name,
            type_arguments,
            &[named_arguments["pattern"].clone()],
            span,
            expected,
            ctx,
            awaited,
        );
    }
    let Some(signature) = ctx.functions.get(name) else {
        return Err(CompileError::new(
            span,
            format!("unknown function `{name}`"),
        ));
    };
    for argument in named_arguments.keys() {
        if !signature
            .parameters
            .iter()
            .any(|(parameter, _)| parameter == argument)
        {
            return Err(CompileError::new(
                named_arguments[argument].span(),
                format!("function `{name}` has no parameter named `{argument}`"),
            ));
        }
    }
    let arguments = signature
        .parameters
        .iter()
        .map(|(parameter, _)| {
            named_arguments.get(parameter).cloned().ok_or_else(|| {
                CompileError::new(
                    span,
                    format!("function `{name}` is missing argument `{parameter}`"),
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if named_arguments.len() != signature.parameters.len() {
        return Err(CompileError::new(
            span,
            format!(
                "function `{name}` expects {} named argument(s), found {}",
                signature.parameters.len(),
                named_arguments.len()
            ),
        ));
    }
    lower_call(
        name,
        type_arguments,
        &arguments,
        span,
        expected,
        ctx,
        awaited,
    )
}

fn regex_type() -> Type {
    Type::Plugin {
        namespace: "Regex".to_owned(),
        name: "Regex".to_owned(),
    }
}

fn regex_match_type() -> Type {
    Type::Plugin {
        namespace: "Regex".to_owned(),
        name: "RegexMatch".to_owned(),
    }
}

fn regex_range_type() -> Type {
    Type::Plugin {
        namespace: "Regex".to_owned(),
        name: "Range".to_owned(),
    }
}

fn lower_regex_method_call(
    base: &ast::Expr,
    name: &str,
    arguments: &[ast::Expr],
    named_arguments: &BTreeMap<String, ast::Expr>,
    span: Span,
    expected: Option<&Type>,
    ctx: &ExprContext<'_>,
) -> Result<Expr, CompileError> {
    let signature: Vec<(&str, Type)> = match name {
        "matches" | "find" | "findAll" => vec![("text", Type::String)],
        "replace" => vec![("text", Type::String), ("with", Type::String)],
        _ => {
            return Err(CompileError::new(
                span,
                format!("Regex has no method `{name}`"),
            ));
        }
    };
    if arguments.len() + named_arguments.len() != signature.len()
        || arguments.len() > signature.len()
    {
        return Err(CompileError::new(
            span,
            format!("Regex.{name} expects {} argument(s)", signature.len()),
        ));
    }
    let mut ordered = vec![None; signature.len()];
    for (index, argument) in arguments.iter().enumerate() {
        ordered[index] = Some(argument);
    }
    for (argument_name, argument) in named_arguments {
        let Some(index) = signature
            .iter()
            .position(|(parameter, _)| parameter == argument_name)
        else {
            return Err(CompileError::new(
                argument.span(),
                format!("Regex.{name} has no parameter named `{argument_name}`"),
            ));
        };
        if ordered[index].replace(argument).is_some() {
            return Err(CompileError::new(
                argument.span(),
                format!("Regex.{name} received `{argument_name}` more than once"),
            ));
        }
    }
    let return_type = match name {
        "matches" => Type::Bool,
        "find" => Type::Optional(Box::new(regex_match_type())),
        "findAll" => Type::Array(Box::new(regex_match_type())),
        "replace" => Type::String,
        _ => Type::Void,
    };
    require_expected(expected, &return_type, span)?;
    let receiver = lower_expr(base, Some(&regex_type()), ctx)?;
    let arguments = ordered
        .into_iter()
        .zip(signature)
        .map(|(argument, (parameter, ty))| {
            let argument = argument.ok_or_else(|| {
                CompileError::new(span, format!("Regex.{name} requires `{parameter}`"))
            })?;
            Ok((parameter.to_owned(), lower_expr(argument, Some(&ty), ctx)?))
        })
        .collect::<Result<Vec<_>, CompileError>>()?;
    Ok(Expr::NativeCall {
        receiver: Some(Box::new(receiver)),
        namespace: "Regex".to_owned(),
        name: name.to_owned(),
        arguments,
        codecs: Vec::new(),
        return_type,
        source_span: Some(span),
        is_async: false,
        is_throwing: false,
    })
}

#[derive(Clone, Copy)]
struct CallArguments<'a, 'ctx> {
    type_arguments: &'a [ast::TypeSyntax],
    arguments: &'a [ast::Expr],
    named_arguments: &'a BTreeMap<String, ast::Expr>,
    span: Span,
    expected: Option<&'a Type>,
    ctx: &'a ExprContext<'ctx>,
    awaited: bool,
}

/// Lower first-party locale APIs. UI copy is normally localized directly from
/// text literals; `Locale.localized` exposes the same source-text catalog to
/// values passed to native APIs such as notifications and mail composers.
fn lower_locale_call(name: &str, call: CallArguments<'_, '_>) -> Result<Expr, CompileError> {
    let CallArguments {
        arguments,
        named_arguments,
        span,
        expected,
        ctx,
        awaited,
        ..
    } = call;
    if awaited {
        return Err(CompileError::new(span, "Locale APIs are synchronous"));
    }

    if name == "localized" {
        require_expected(expected, &Type::String, span)?;
        if !named_arguments.is_empty() || arguments.len() != 1 {
            return Err(CompileError::new(
                span,
                "Locale.localized accepts one source-text argument",
            ));
        }
        let value = lower_expr(&arguments[0], Some(&Type::String), ctx)?;
        let Some(key) = nexa_ir::localization::source_key(&value) else {
            return Err(CompileError::new(
                span,
                "Locale.localized requires source text or a source-text interpolation",
            ));
        };
        return Ok(Expr::LocalizedText {
            key,
            value: Box::new(value),
            comment: None,
        });
    }

    if name != "displayName" {
        return Err(CompileError::new(
            span,
            format!("unknown locale API `Locale.{name}`"),
        ));
    }
    require_expected(expected, &Type::Optional(Box::new(Type::String)), span)?;
    if arguments.len() > 1 {
        return Err(CompileError::new(
            span,
            "Locale.displayName accepts one language code",
        ));
    }
    if named_arguments
        .keys()
        .any(|argument| argument != "languageCode")
    {
        let unknown = named_arguments
            .keys()
            .find(|argument| argument.as_str() != "languageCode")
            .map(String::as_str)
            .unwrap_or("unknown");
        return Err(CompileError::new(
            span,
            format!("unknown option `{unknown}` for `Locale.{name}`"),
        ));
    }
    if !arguments.is_empty() && named_arguments.contains_key("languageCode") {
        return Err(CompileError::new(
            span,
            "`languageCode` was provided both positionally and by name",
        ));
    }
    let expression = arguments
        .first()
        .or_else(|| named_arguments.get("languageCode"))
        .ok_or_else(|| CompileError::new(span, "Locale.displayName requires `languageCode`"))?;
    let lowered = lower_expr(expression, Some(&Type::String), ctx)?;

    Ok(Expr::NativeCall {
        receiver: None,
        namespace: "Locale".to_owned(),
        name: name.to_owned(),
        arguments: vec![("languageCode".to_owned(), lowered)],
        codecs: Vec::new(),
        return_type: Type::Optional(Box::new(Type::String)),
        source_span: Some(span),
        is_async: false,
        is_throwing: false,
    })
}

fn lower_native_call(
    namespace: &str,
    name: &str,
    call: CallArguments<'_, '_>,
) -> Result<Expr, CompileError> {
    let CallArguments {
        arguments,
        named_arguments,
        span,
        expected,
        ctx,
        awaited,
        ..
    } = call;
    let qualified_name = format!("{namespace}.{name}");
    if matches!(ctx.structs.get(namespace), Some(Type::Class { .. }))
        && let Some(signature) = ctx.functions.get(&qualified_name)
        && signature.receiver.is_none()
        && !signature.is_constructor
    {
        return lower_user_class_static_call(&qualified_name, call, signature);
    }
    if !is_core_native_namespace(namespace) && ctx.functions.contains_key(&qualified_name) {
        return lower_plugin_call(namespace, name, call);
    }
    if namespace == "Storage" && matches!(name, "get" | "set") {
        return lower_typed_storage_call(name, call);
    }
    if namespace == "Json" {
        return lower_json_call(name, call);
    }
    if namespace == "Locale" && matches!(name, "displayName" | "localized") {
        return lower_locale_call(name, call);
    }
    if namespace == "Navigation" && name == "canGoBack" {
        if awaited {
            return Err(CompileError::new(
                span,
                "`Navigation.canGoBack()` is synchronous and cannot be awaited",
            ));
        }
        if !arguments.is_empty() || !named_arguments.is_empty() {
            return Err(CompileError::new(
                span,
                "`Navigation.canGoBack()` does not accept arguments",
            ));
        }
        if !ctx.allow_navigation_actions {
            return Err(CompileError::new(
                span,
                "Navigation.canGoBack() is only allowed inside a declared screen",
            ));
        }
        require_expected(expected, &Type::Bool, span)?;
        return Ok(Expr::NavigationCanGoBack);
    }
    // The catalog is the source of truth for the built-in signature. This
    // also makes a newly documented API compile only after it has a typed IR
    // contract here and a native_plan lowering.
    let Some(api) = super::core_api::lookup(&qualified_name) else {
        return Err(CompileError::new(
            span,
            format!("unknown native API `{qualified_name}`"),
        ));
    };
    let return_type = api.result.to_ir();
    let is_async = api.asynchronous;
    if is_async && !awaited {
        return Err(CompileError::new(
            span,
            format!("async native call `{qualified_name}` must be awaited"),
        ));
    }
    if awaited && !is_async {
        return Err(CompileError::new(
            span,
            format!("native call `{qualified_name}` is not async and cannot be awaited"),
        ));
    }
    if awaited && !ctx.allow_await {
        return Err(CompileError::new(
            span,
            "`await` is only allowed in an async function or `onAppear async` block",
        ));
    }
    require_expected(expected, &return_type, span)?;
    let lowered = lower_api_arguments(api, arguments, named_arguments, span, ctx)?;
    native_plan(api, lowered, span)
}

fn lower_api_arguments(
    api: &super::core_api::CoreApiDefinition,
    arguments: &[ast::Expr],
    named_arguments: &BTreeMap<String, ast::Expr>,
    span: Span,
    ctx: &ExprContext<'_>,
) -> Result<Vec<(String, Expr)>, CompileError> {
    let qualified_name = api.qualified_name;
    if arguments.len() > api.arguments.len() {
        return Err(CompileError::new(
            span,
            format!(
                "`{qualified_name}` accepts at most {} positional arguments",
                api.arguments.len()
            ),
        ));
    }

    // Positional values bind by catalog order; named values use the same
    // catalog labels, so both forms produce the same typed IR arguments.
    let mut supplied = vec![None; api.arguments.len()];
    for (index, argument) in arguments.iter().enumerate() {
        supplied[index] = Some(argument);
    }
    for (name, argument) in named_arguments {
        let Some(index) = api
            .arguments
            .iter()
            .position(|parameter| parameter.name == name.as_str())
        else {
            let hint = if name == "timeout" && qualified_name.starts_with("Network.") {
                "; use `timeoutSeconds` (measured in seconds)"
            } else if name == "useCache" && qualified_name.starts_with("Network.") {
                "; use `cachePolicy` with `Default`, `Reload`, or `CacheOnly`"
            } else {
                ""
            };
            return Err(CompileError::new(
                span,
                format!("unknown option `{name}` for `{qualified_name}`{hint}"),
            ));
        };
        if supplied[index].replace(argument).is_some() {
            return Err(CompileError::new(
                argument.span(),
                format!("`{name}` was provided more than once to `{qualified_name}`"),
            ));
        }
    }

    let mut lowered = Vec::with_capacity(api.arguments.len());
    for (index, contract) in api.arguments.iter().enumerate() {
        let default = contract.default.to_ast(span);
        let argument = supplied[index].or(default.as_ref()).ok_or_else(|| {
            CompileError::new(
                span,
                format!("`{qualified_name}` requires `{}`", contract.name),
            )
        })?;
        let lowered_argument = if !contract.allowed_values.is_empty() {
            let (value, value_span) = match argument {
                ast::Expr::Name(value, value_span) | ast::Expr::String(value, value_span) => {
                    (value, value_span)
                }
                _ => {
                    return Err(CompileError::new(
                        argument.span(),
                        format!(
                            "{qualified_name} {} must be one of: {}",
                            contract.name,
                            contract.allowed_values.join(", ")
                        ),
                    ));
                }
            };
            if !contract.allowed_values.contains(&value.as_str()) {
                return Err(CompileError::new(
                    *value_span,
                    format!(
                        "{qualified_name} {} must be one of: {}",
                        contract.name,
                        contract.allowed_values.join(", ")
                    ),
                ));
            }
            Expr::String(value.clone())
        } else {
            lower_expr(argument, Some(&contract.ty.to_ir()), ctx)?
        };
        lowered.push((contract.name.to_owned(), lowered_argument));
    }
    Ok(lowered)
}

fn lower_user_class_static_call(
    qualified_name: &str,
    call: CallArguments<'_, '_>,
    signature: &FunctionSignature,
) -> Result<Expr, CompileError> {
    let CallArguments {
        type_arguments,
        arguments,
        named_arguments,
        span,
        expected,
        ctx,
        awaited,
    } = call;
    if !type_arguments.is_empty() {
        return Err(CompileError::new(
            span,
            "type arguments are not supported for class static functions",
        ));
    }
    if arguments.len() > signature.parameters.len() {
        return Err(CompileError::new(
            span,
            format!(
                "class static function `{qualified_name}` accepts at most {} positional argument(s)",
                signature.parameters.len()
            ),
        ));
    }
    let mut supplied = vec![None; signature.parameters.len()];
    for (index, argument) in arguments.iter().enumerate() {
        supplied[index] = Some(argument);
    }
    for (name, argument) in named_arguments {
        let Some(index) = signature
            .parameters
            .iter()
            .position(|(parameter, _)| parameter == name)
        else {
            return Err(CompileError::new(
                argument.span(),
                format!("unknown argument `{name}` for `{qualified_name}`"),
            ));
        };
        if supplied[index].replace(argument).is_some() {
            return Err(CompileError::new(
                argument.span(),
                format!("argument `{name}` was provided more than once to `{qualified_name}`"),
            ));
        }
    }
    let ordered = supplied
        .into_iter()
        .zip(&signature.parameters)
        .map(|(argument, (name, _))| {
            argument.ok_or_else(|| {
                CompileError::new(span, format!("`{qualified_name}` requires `{name}`"))
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if awaited && !signature.is_async {
        return Err(CompileError::new(
            span,
            format!("class static function `{qualified_name}` is not async and cannot be awaited"),
        ));
    }
    if signature.is_async && !awaited {
        return Err(CompileError::new(
            span,
            format!("async class static function `{qualified_name}` must be awaited"),
        ));
    }
    if awaited && !ctx.allow_await {
        return Err(CompileError::new(
            span,
            "`await` is only allowed in an async function or `onAppear async` block",
        ));
    }
    require_expected(expected, &signature.return_type, span)?;
    let lowered_arguments = signature
        .parameters
        .iter()
        .zip(ordered)
        .map(|((_, ty), argument)| lower_expr(argument, Some(ty), ctx))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Expr::Call {
        name: qualified_name.to_owned(),
        arguments: lowered_arguments,
        return_type: signature.return_type.clone(),
        is_async: signature.is_async,
        is_throwing: signature.is_throwing,
        is_constructor: false,
    })
}

/// Builds the validated IR plan for a core native call. Every required
/// argument was just lowered above; a missing entry is a typed error, never
/// a panic, and the returned variants carry no optional bindings for
/// renderers to unwrap.
fn native_plan(
    api: &super::core_api::CoreApiDefinition,
    lowered: Vec<(String, Expr)>,
    span: Span,
) -> Result<Expr, CompileError> {
    let qualified_name = api.qualified_name;
    let take = |name: &str| {
        lowered
            .iter()
            .find(|(candidate, _)| candidate == name)
            .map(|(_, value)| value.clone())
            .ok_or_else(|| CompileError::new(span, format!("`{qualified_name}` requires `{name}`")))
    };
    let network_request = || {
        let body = match take("body")? {
            Expr::Null(_) => None,
            body => Some(Box::new(body)),
        };
        Ok::<_, CompileError>(nexa_ir::NetworkRequest {
            url: Box::new(take("url")?),
            method: Box::new(take("method")?),
            headers: Box::new(take("headers")?),
            timeout: Box::new(take("timeoutSeconds")?),
            cache_policy: Box::new(take("cachePolicy")?),
            follow_redirects: Box::new(take("followRedirects")?),
            max_response_bytes: Box::new(take("maxResponseBytes")?),
            certificate_pins: Box::new(take("certificatePins")?),
            body,
        })
    };
    let time_call = |method, arguments| Expr::TimeCall {
        method,
        arguments,
        return_type: api.result.to_ir(),
        is_async: api.asynchronous,
    };
    match qualified_name {
        "Network.fetch" => Ok(Expr::NetworkFetch(Box::new(network_request()?))),
        "Network.download" => Ok(Expr::NetworkDownload {
            destination: Box::new(take("destinationPath")?),
            request: Box::new(network_request()?),
            append_on_206: Box::new(take("appendOn206")?),
        }),
        "Path.join" => Ok(Expr::PathJoin {
            path: Box::new(take("path")?),
            component: Box::new(take("component")?),
        }),
        "File.exists" => Ok(Expr::FileExists {
            path: Box::new(take("path")?),
        }),
        "File.readText" => Ok(Expr::FileReadText {
            path: Box::new(take("path")?),
        }),
        "File.readBytes" => Ok(Expr::FileReadBytes {
            path: Box::new(take("path")?),
        }),
        "File.writeText" => Ok(Expr::FileWriteText {
            path: Box::new(take("path")?),
            contents: Box::new(take("contents")?),
        }),
        "File.writeBytes" => Ok(Expr::FileWriteBytes {
            path: Box::new(take("path")?),
            contents: Box::new(take("contents")?),
        }),
        "File.delete" => Ok(Expr::FileDelete {
            path: Box::new(take("path")?),
        }),
        "Permissions.status" => Ok(Expr::PermissionOp {
            op: nexa_ir::PermissionOpKind::Status,
            permission: Box::new(take("permission")?),
        }),
        "Permissions.request" => Ok(Expr::PermissionOp {
            op: nexa_ir::PermissionOpKind::Request,
            permission: Box::new(take("permission")?),
        }),
        "Bytes.fromText" => Ok(Expr::BytesFromText {
            text: Box::new(take("text")?),
        }),
        "Bytes.fromArray" => Ok(Expr::BytesFromArray {
            values: Box::new(take("values")?),
        }),
        "Bytes.count" => Ok(Expr::BytesCount {
            bytes: Box::new(take("bytes")?),
        }),
        "Log.info" | "Log.warning" | "Log.error" => Ok(Expr::LogCall {
            method: match qualified_name {
                "Log.info" => nexa_ir::LogMethod::Info,
                "Log.warning" => nexa_ir::LogMethod::Warning,
                _ => nexa_ir::LogMethod::Error,
            },
            message: Box::new(take("message")?),
        }),
        "Time.now" => Ok(time_call(nexa_ir::TimeMethod::Now, Vec::new())),
        "Time.monotonic" => Ok(time_call(nexa_ir::TimeMethod::Monotonic, Vec::new())),
        "Time.elapsed" => Ok(time_call(
            nexa_ir::TimeMethod::Elapsed,
            vec![take("since")?],
        )),
        "Time.elapsedSeconds" => Ok(time_call(
            nexa_ir::TimeMethod::ElapsedSeconds,
            vec![take("since")?],
        )),
        "Time.sleep" => Ok(time_call(
            nexa_ir::TimeMethod::Sleep,
            vec![take("milliseconds")?],
        )),
        "Time.iso8601" => Ok(time_call(
            nexa_ir::TimeMethod::Iso8601,
            vec![take("timestamp")?],
        )),
        "Time.iso8601ToMillis" => Ok(time_call(
            nexa_ir::TimeMethod::Iso8601ToMillis,
            vec![take("text")?],
        )),
        "Time.startOfDay" => Ok(time_call(
            nexa_ir::TimeMethod::StartOfDay,
            vec![take("timestamp")?],
        )),
        "Time.addCalendarDays" => Ok(time_call(
            nexa_ir::TimeMethod::AddCalendarDays,
            vec![take("timestamp")?, take("days")?],
        )),
        "Time.localizedDate" => Ok(time_call(
            nexa_ir::TimeMethod::LocalizedDate,
            vec![take("timestamp")?],
        )),
        "Time.localizedLongDate" => Ok(time_call(
            nexa_ir::TimeMethod::LocalizedLongDate,
            vec![take("timestamp")?, take("locale")?],
        )),
        "Time.localizedTime" => Ok(time_call(
            nexa_ir::TimeMethod::LocalizedTime,
            vec![take("timestamp")?],
        )),
        "Time.localizedDateTime" => Ok(time_call(
            nexa_ir::TimeMethod::LocalizedDateTime,
            vec![take("timestamp")?],
        )),
        "Time.format" => Ok(time_call(
            nexa_ir::TimeMethod::Format,
            vec![take("timestamp")?, take("pattern")?],
        )),
        "Time.formatDuration" => Ok(time_call(
            nexa_ir::TimeMethod::FormatDuration,
            vec![take("seconds")?],
        )),
        _ if api.receiver.is_some() => Err(CompileError::new(
            span,
            format!("native method `{qualified_name}` must be called on an instance"),
        )),
        _ => {
            let Some((namespace, name)) = qualified_name.split_once('.') else {
                return Err(CompileError::new(
                    span,
                    format!("invalid built-in API name `{qualified_name}`"),
                ));
            };
            let arguments = lowered
                .into_iter()
                .map(|(argument_name, value)| {
                    let argument_name = if qualified_name == "Network.upload"
                        && argument_name == "timeoutSeconds"
                    {
                        "timeout".to_owned()
                    } else {
                        argument_name
                    };
                    (argument_name, value)
                })
                .collect();
            Ok(Expr::NativeCall {
                receiver: None,
                namespace: namespace.to_owned(),
                name: name.to_owned(),
                arguments,
                codecs: Vec::new(),
                return_type: api.result.to_ir(),
                source_span: Some(span),
                is_async: api.asynchronous,
                is_throwing: api.throwing,
            })
        }
    }
}

fn is_core_native_namespace(namespace: &str) -> bool {
    super::core_api::is_core_namespace(namespace)
}

fn lower_json_call(name: &str, call: CallArguments<'_, '_>) -> Result<Expr, CompileError> {
    let CallArguments {
        type_arguments,
        arguments,
        named_arguments,
        span,
        expected,
        ctx,
        awaited,
    } = call;
    if awaited {
        return Err(CompileError::new(
            span,
            format!("native call `Json.{name}` is not async and cannot be awaited"),
        ));
    }
    match name {
        "parse" => {
            let raw_type = Type::String;
            let expected_value = match expected {
                Some(Type::Result(value, error)) if matches!(error.as_ref(), Type::Enum(error_name) if error_name == "JsonError") => {
                    Some(value.as_ref().clone())
                }
                Some(other) => {
                    return Err(CompileError::new(
                        span,
                        format!(
                            "`Json.parse` returns `Result<T, JsonError>`, found expected {}",
                            type_name(other)
                        ),
                    ));
                }
                None => None,
            };
            if type_arguments.len() > 1 {
                return Err(CompileError::new(
                    span,
                    "`Json.parse` accepts one type argument, for example `Json.parse<User>(raw: text)`",
                ));
            }
            let explicit_value = type_arguments
                .first()
                .map(parse_type)
                .transpose()?
                .map(|ty| resolve_struct_type(&ty, ctx.structs));
            let value_type = match (explicit_value, expected_value) {
                (Some(explicit), Some(expected)) if explicit != expected => {
                    return Err(CompileError::new(
                        span,
                        format!(
                            "`Json.parse` type argument is {}, but the expected result contains {}",
                            type_name(&explicit),
                            type_name(&expected)
                        ),
                    ));
                }
                (Some(explicit), _) => explicit,
                (None, Some(expected)) => expected,
                (None, None) => {
                    return Err(CompileError::new(
                        span,
                        "`Json.parse` needs a result type; write `Json.parse<User>(raw: text)` or annotate the result as `Result<User, JsonError>`",
                    ));
                }
            };
            validate_json_value_type(&value_type, ctx.enums, span)?;
            let return_type = Type::Result(
                Box::new(value_type.clone()),
                Box::new(Type::Enum("JsonError".to_owned())),
            );
            require_expected(expected, &return_type, span)?;
            if arguments.len() > 1 || named_arguments.contains_key("raw") && !arguments.is_empty() {
                return Err(CompileError::new(
                    span,
                    "`Json.parse` accepts one positional input or `raw:`, not both",
                ));
            }
            if named_arguments.keys().any(|key| key != "raw") {
                return Err(CompileError::new(
                    span,
                    "`Json.parse` accepts only the `raw` argument",
                ));
            }
            let raw = arguments
                .first()
                .or_else(|| named_arguments.get("raw"))
                .ok_or_else(|| {
                    CompileError::new(span, "`Json.parse` requires the `raw` argument")
                })?;
            let lowered = lower_expr(raw, Some(&raw_type), ctx)?;
            Ok(Expr::NativeCall {
                receiver: None,
                namespace: "Json".to_owned(),
                name: "parse".to_owned(),
                arguments: vec![("raw".to_owned(), lowered)],
                codecs: vec![PluginCodec {
                    ty: value_type,
                    decodes: true,
                    row_mapper: false,
                }],
                return_type,
                source_span: Some(span),
                is_async: false,
                is_throwing: false,
            })
        }
        "stringify" => {
            if type_arguments.len() > 1 {
                return Err(CompileError::new(
                    span,
                    "`Json.stringify` accepts at most one type argument",
                ));
            }
            if arguments.len() > 1 || named_arguments.contains_key("value") && !arguments.is_empty()
            {
                return Err(CompileError::new(
                    span,
                    "`Json.stringify` accepts one positional value or `value:`, not both",
                ));
            }
            if named_arguments.keys().any(|key| key != "value") {
                return Err(CompileError::new(
                    span,
                    "`Json.stringify` accepts only the `value` argument",
                ));
            }
            let value = arguments
                .first()
                .or_else(|| named_arguments.get("value"))
                .ok_or_else(|| {
                    CompileError::new(span, "`Json.stringify` requires the `value` argument")
                })?;
            let inferred = infer_expr_type(value, ctx.symbols, ctx.functions)
                .map(|ty| resolve_struct_type(&ty, ctx.structs));
            let explicit = type_arguments
                .first()
                .map(parse_type)
                .transpose()?
                .map(|ty| resolve_struct_type(&ty, ctx.structs));
            let value_type = match (explicit, inferred) {
                (Some(explicit), Some(inferred)) if explicit != inferred => {
                    return Err(CompileError::new(
                        span,
                        format!(
                            "`Json.stringify` type argument is {}, but the value has type {}",
                            type_name(&explicit),
                            type_name(&inferred)
                        ),
                    ));
                }
                (Some(explicit), _) => explicit,
                (None, Some(inferred)) => inferred,
                (None, None) => {
                    return Err(CompileError::new(
                        span,
                        "cannot infer the JSON value type; add a type argument such as `Json.stringify<User>(value: user)`",
                    ));
                }
            };
            validate_json_value_type(&value_type, ctx.enums, span)?;
            let lowered = lower_expr(value, Some(&value_type), ctx)?;
            Ok(Expr::NativeCall {
                receiver: None,
                namespace: "Json".to_owned(),
                name: "stringify".to_owned(),
                arguments: vec![("value".to_owned(), lowered)],
                codecs: vec![PluginCodec {
                    ty: value_type,
                    decodes: false,
                    row_mapper: false,
                }],
                return_type: Type::String,
                source_span: Some(span),
                is_async: false,
                is_throwing: false,
            })
        }
        _ => Err(CompileError::new(
            span,
            format!("unknown native API `Json.{name}`"),
        )),
    }
}

fn lower_typed_storage_call(name: &str, call: CallArguments<'_, '_>) -> Result<Expr, CompileError> {
    let CallArguments {
        type_arguments,
        arguments,
        named_arguments,
        span,
        expected,
        ctx,
        awaited,
    } = call;
    let resolved_expected = expected.map(|ty| resolve_struct_type(ty, ctx.structs));
    if awaited {
        return Err(CompileError::new(
            span,
            format!("native call `Storage.{name}` is not async and cannot be awaited"),
        ));
    }
    let qualified_name = format!("Storage.{name}");
    let explicit_type = match name {
        "get" if type_arguments.len() != 1 => {
            if type_arguments.is_empty() {
                None
            } else {
                return Err(CompileError::new(
                    span,
                    "`Storage.get` accepts one type argument, for example `Storage.get<Settings>(key: \"reader.settings\")`",
                ));
            }
        }
        "set" if type_arguments.len() > 1 => {
            return Err(CompileError::new(
                span,
                "`Storage.set` accepts at most one type argument",
            ));
        }
        _ => type_arguments
            .first()
            .map(parse_type)
            .transpose()?
            .map(|ty| resolve_struct_type(&ty, ctx.structs)),
    };
    let value_type = if name == "get" {
        let expected_value = match resolved_expected.as_ref() {
            Some(Type::Optional(inner)) => Some(inner.as_ref().clone()),
            Some(other) => {
                return Err(CompileError::new(
                    span,
                    format!(
                        "`Storage.get<T>` returns `T?`, found expected {}",
                        type_name(other)
                    ),
                ));
            }
            None => None,
        };
        match (explicit_type, expected_value) {
            (Some(explicit), Some(expected)) if explicit != expected => {
                return Err(CompileError::new(
                    span,
                    format!(
                        "`Storage.get` type argument is {}, but the expected value is {}",
                        type_name(&explicit),
                        type_name(&expected)
                    ),
                ));
            }
            (Some(explicit), _) => explicit,
            (None, Some(expected)) => expected,
            (None, None) => {
                return Err(CompileError::new(
                    span,
                    "`Storage.get` needs a value type; write `Storage.get<Settings>(key: \"reader.settings\")` or annotate the result as `Settings?`",
                ));
            }
        }
    } else {
        let value = storage_argument(
            arguments,
            named_arguments,
            1,
            "value",
            &qualified_name,
            span,
        )?;
        let inferred = infer_expr_type(value, ctx.symbols, ctx.functions)
            .map(|ty| resolve_struct_type(&ty, ctx.structs));
        match (explicit_type, inferred) {
            (Some(explicit), Some(inferred)) if explicit != inferred => {
                return Err(CompileError::new(
                    span,
                    format!(
                        "`Storage.set` type argument is {}, but the value has type {}",
                        type_name(&explicit),
                        type_name(&inferred)
                    ),
                ));
            }
            (Some(explicit), _) => explicit,
            (None, Some(inferred)) => inferred,
            (None, None) => {
                return Err(CompileError::new(
                    span,
                    "cannot infer the value type for `Storage.set`; add a type argument such as `Storage.set<Settings>(key: \"reader.settings\", value: settings)`",
                ));
            }
        }
    };
    validate_json_value_type(&value_type, ctx.enums, span)?;
    let result_type = if name == "get" {
        Type::Optional(Box::new(value_type.clone()))
    } else {
        Type::Void
    };
    require_expected(resolved_expected.as_ref(), &result_type, span)?;
    let key = storage_argument(arguments, named_arguments, 0, "key", &qualified_name, span)?;
    let lowered_key = lower_expr(key, Some(&Type::String), ctx)?;
    let mut lowered_arguments = vec![("key".to_owned(), lowered_key)];
    if name == "set" {
        let value = storage_argument(
            arguments,
            named_arguments,
            1,
            "value",
            &qualified_name,
            span,
        )?;
        lowered_arguments.push((
            "value".to_owned(),
            lower_expr(value, Some(&value_type), ctx)?,
        ));
    }
    Ok(Expr::NativeCall {
        receiver: None,
        namespace: "Storage".to_owned(),
        name: name.to_owned(),
        arguments: lowered_arguments,
        codecs: vec![PluginCodec {
            ty: value_type,
            decodes: name == "get",
            row_mapper: false,
        }],
        return_type: result_type,
        source_span: Some(span),
        is_async: false,
        is_throwing: false,
    })
}

fn storage_argument<'a>(
    arguments: &'a [ast::Expr],
    named_arguments: &'a BTreeMap<String, ast::Expr>,
    position: usize,
    name: &str,
    qualified_name: &str,
    span: Span,
) -> Result<&'a ast::Expr, CompileError> {
    let allowed_names: &[&str] = if qualified_name == "Storage.get" {
        &["key"]
    } else {
        &["key", "value"]
    };
    if arguments.len() > allowed_names.len() {
        return Err(CompileError::new(
            span,
            format!(
                "`{qualified_name}` accepts at most {} positional argument(s)",
                allowed_names.len()
            ),
        ));
    }
    if let Some(unknown) = named_arguments
        .keys()
        .find(|key| !allowed_names.contains(&key.as_str()))
    {
        return Err(CompileError::new(
            span,
            format!("unknown argument `{unknown}` for `{qualified_name}`"),
        ));
    }
    let named = named_arguments.get(name);
    let positional = arguments.get(position);
    if named.is_some() && positional.is_some() {
        return Err(CompileError::new(
            span,
            format!("`{name}` was provided more than once to `{qualified_name}`"),
        ));
    }
    named
        .or(positional)
        .ok_or_else(|| CompileError::new(span, format!("`{qualified_name}` requires `{name}`")))
}

fn validate_json_value_type(
    ty: &Type,
    enum_names: &HashSet<String>,
    span: Span,
) -> Result<(), CompileError> {
    let unsupported = |message: &str| CompileError::new(span, message);
    match ty {
        Type::String | Type::Bytes | Type::Bool | Type::Numeric(_) => Ok(()),
        Type::Enum(name) if enum_names.contains(name) => Ok(()),
        Type::Enum(name) => Err(CompileError::new(
            span,
            format!("unknown JSON enum type `{name}`"),
        )),
        Type::Optional(inner) | Type::Array(inner) | Type::Set(inner) => {
            validate_json_value_type(inner, enum_names, span)
        }
        Type::Map(key, value) if matches!(key.as_ref(), Type::String) => {
            validate_json_value_type(value, enum_names, span)
        }
        Type::Map(_, _) => Err(unsupported(
            "JSON maps require `String` keys because JSON object keys are strings",
        )),
        Type::Pair(first, second) => {
            validate_json_value_type(first, enum_names, span)?;
            validate_json_value_type(second, enum_names, span)
        }
        Type::Result(success, failure) => {
            if !matches!(failure.as_ref(), Type::Enum(_)) {
                return Err(unsupported("JSON Result values require an enum error type"));
            }
            validate_json_value_type(success, enum_names, span)?;
            validate_json_value_type(failure, enum_names, span)
        }
        Type::Triple(first, second, third) => {
            validate_json_value_type(first, enum_names, span)?;
            validate_json_value_type(second, enum_names, span)?;
            validate_json_value_type(third, enum_names, span)
        }
        Type::Struct { fields, .. } => fields
            .iter()
            .try_for_each(|(_, field)| validate_json_value_type(field, enum_names, span)),
        Type::Class { .. } => Err(unsupported(
            "native class instances cannot be represented as JSON values; use a `.nx` struct",
        )),
        Type::Void => Err(unsupported("`Void` is not a JSON value type")),
        Type::TypeParam(_) => Err(unsupported(
            "JSON codecs require a concrete value type at compile time",
        )),
        Type::Plugin { .. } => Err(unsupported(
            "native class instances cannot be represented as JSON values",
        )),
        Type::TaskHandle => Err(unsupported(
            "native task handles cannot be represented as JSON values",
        )),
        Type::NetworkResponse => Err(unsupported(
            "`NetworkResponse` cannot be represented directly as a JSON value; decode its body string instead",
        )),
        Type::ComponentRef { .. } | Type::ComponentRefError(_) => Err(unsupported(
            "component references and their errors cannot be represented as JSON values",
        )),
        Type::Icon => Err(unsupported(
            "`Icon` values cannot be represented as JSON values",
        )),
        Type::Signal(_) => Err(unsupported("signals cannot be represented as JSON values")),
    }
}

fn lower_plugin_call(
    namespace: &str,
    name: &str,
    call: CallArguments<'_, '_>,
) -> Result<Expr, CompileError> {
    let CallArguments {
        type_arguments,
        arguments,
        named_arguments,
        span,
        expected,
        ctx,
        awaited,
    } = call;
    let expected_type = expected.map(|ty| resolve_struct_type(ty, ctx.structs));
    let expected = expected_type.as_ref();
    let qualified_name = format!("{namespace}.{name}");
    let signature = ctx.functions.get(&qualified_name).ok_or_else(|| {
        CompileError::new(span, format!("unknown native function `{qualified_name}`"))
    })?;
    reject_unhandled_plugin_errors(&qualified_name, signature, span)?;
    if signature.is_async && !awaited {
        return Err(CompileError::new(
            span,
            format!("async plugin call `{qualified_name}` must be awaited"),
        ));
    }
    if awaited && !signature.is_async {
        return Err(CompileError::new(
            span,
            format!("plugin call `{qualified_name}` is not async and cannot be awaited"),
        ));
    }
    if awaited && !ctx.allow_await {
        return Err(CompileError::new(
            span,
            "`await` is only allowed in an async function or `onAppear async` block",
        ));
    }
    if arguments.len() > signature.parameters.len() {
        return Err(CompileError::new(
            span,
            format!(
                "plugin method `{qualified_name}` accepts at most {} positional argument(s)",
                signature.parameters.len()
            ),
        ));
    }
    let mut supplied = vec![None; signature.parameters.len()];
    for (index, argument) in arguments.iter().enumerate() {
        supplied[index] = Some(argument);
    }
    for (parameter, argument) in named_arguments {
        let Some(index) = signature
            .parameters
            .iter()
            .position(|(name, _)| name == parameter)
        else {
            return Err(CompileError::new(
                argument.span(),
                format!("unknown argument `{parameter}` for `{qualified_name}`"),
            ));
        };
        if supplied[index].replace(argument).is_some() {
            return Err(CompileError::new(
                argument.span(),
                format!("argument `{parameter}` was provided more than once to `{qualified_name}`"),
            ));
        }
    }
    let ordered_arguments = supplied
        .into_iter()
        .zip(&signature.parameters)
        .map(|(argument, (parameter, _))| {
            argument.ok_or_else(|| {
                CompileError::new(span, format!("`{qualified_name}` requires `{parameter}`"))
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let argument_types = ordered_arguments
        .iter()
        .map(|argument| infer_expr_type(argument, ctx.symbols, ctx.functions))
        .collect::<Vec<_>>();
    let resolved = super::generics::resolve(
        &qualified_name,
        signature,
        type_arguments,
        &argument_types,
        expected,
        TypeRegistries {
            structs: ctx.structs,
            enums: ctx.enums,
            nullable_generic_plugin_reads: ctx.nullable_generic_plugin_reads,
            screen_ids: ctx.screen_ids,
            allow_navigation_actions: ctx.allow_navigation_actions,
            screen_return_type: ctx.screen_return_type,
            source_file: ctx.source_file,
            custom_icons: ctx.custom_icons,
            themes: ctx.themes,
        },
        span,
    )?;
    let (parameter_types, return_type, codecs) = match resolved {
        Some(resolved) => (resolved.parameters, resolved.return_type, resolved.codecs),
        None => (
            signature.parameters.clone(),
            signature.return_type.clone(),
            Vec::new(),
        ),
    };
    if !expected.is_some_and(crate::semantic::generics::mentions_type_parameter) {
        require_expected(expected, &return_type, span)?;
    }
    let mut lowered = Vec::with_capacity(parameter_types.len());
    for ((argument_name, argument_type), argument) in
        parameter_types.iter().zip(ordered_arguments.iter())
    {
        lowered.push((
            argument_name.clone(),
            lower_expr(argument, Some(argument_type), ctx)?,
        ));
    }
    if signature.is_constructor {
        let Type::Plugin {
            name: class_name, ..
        } = &signature.return_type
        else {
            return Err(CompileError::new(
                span,
                format!("plugin constructor `{qualified_name}` has an invalid return type"),
            ));
        };
        if signature.receiver.as_ref() == Some(&signature.return_type) {
            return Ok(Expr::PluginEnumConstructor {
                namespace: namespace.to_owned(),
                enum_name: class_name.clone(),
                case_name: name.rsplit('.').next().unwrap_or(name).to_owned(),
                payload_names: lowered.iter().map(|(name, _)| name.clone()).collect(),
                arguments: lowered.into_iter().map(|(_, argument)| argument).collect(),
                return_type: signature.return_type.clone(),
            });
        }
        return Ok(Expr::Call {
            name: class_name.clone(),
            arguments: lowered.into_iter().map(|(_, argument)| argument).collect(),
            return_type: signature.return_type.clone(),
            is_async: false,
            is_throwing: false,
            is_constructor: true,
        });
    }
    Ok(Expr::NativeCall {
        receiver: None,
        namespace: namespace.to_owned(),
        name: name.to_owned(),
        arguments: lowered,
        codecs,
        return_type,
        source_span: Some(span),
        is_async: signature.is_async,
        is_throwing: signature.is_throwing,
    })
}

fn component_ref_method_result(return_type: Type, signature: &FunctionSignature) -> Type {
    let (success, declared_failure) = match return_type {
        Type::Result(success, failure) => (*success, Some(*failure)),
        value => (value, None),
    };
    let failure = signature
        .error_type
        .as_ref()
        .map(|error| Type::Plugin {
            namespace: error.namespace.clone(),
            name: error.name.clone(),
        })
        .or(declared_failure)
        .unwrap_or(Type::Void);
    Type::Result(
        Box::new(success),
        Box::new(Type::ComponentRefError(Box::new(failure))),
    )
}

fn lower_plugin_method_call(
    base: &ast::Expr,
    name: &str,
    call: CallArguments<'_, '_>,
) -> Result<Expr, CompileError> {
    let CallArguments {
        type_arguments,
        arguments,
        named_arguments,
        span,
        expected,
        ctx,
        awaited,
    } = call;
    let expected_type = expected.map(|ty| resolve_struct_type(ty, ctx.structs));
    let expected = expected_type.as_ref();
    let Some(base_type) = infer_expr_type(base, ctx.symbols, ctx.functions) else {
        return Err(CompileError::new(
            span,
            "native object method calls require a native class instance",
        ));
    };
    let (namespace, class) = match &base_type {
        Type::Plugin { namespace, name } => (namespace.clone(), name.clone()),
        Type::Class { name, .. } => (format!("__NexaUserClass:{name}"), name.clone()),
        Type::ComponentRef { namespace, name } => (namespace.clone(), name.clone()),
        _ => {
            return Err(CompileError::new(
                span,
                "native object method calls require a native class instance",
            ));
        }
    };
    let qualified_name = match &base_type {
        Type::ComponentRef {
            namespace,
            name: component,
        } => {
            format!("{namespace}.{component}.{name}")
        }
        _ => format!("{class}.{name}"),
    };
    let Some(signature) = ctx.functions.get(&qualified_name) else {
        return Err(CompileError::new(
            span,
            format!("unknown class method `{class}.{name}`"),
        ));
    };
    let is_component_ref = matches!(base_type, Type::ComponentRef { .. });
    if !is_component_ref {
        reject_unhandled_plugin_errors(&qualified_name, signature, span)?;
    }
    if signature.receiver.as_ref() != Some(&base_type) {
        return Err(CompileError::new(
            span,
            format!("method `{name}` is not available on `{class}`"),
        ));
    }
    if arguments.len() > signature.parameters.len() {
        return Err(CompileError::new(
            span,
            format!(
                "class method `{class}.{name}` accepts at most {} positional argument(s)",
                signature.parameters.len()
            ),
        ));
    }
    let mut supplied = vec![None; signature.parameters.len()];
    for (index, argument) in arguments.iter().enumerate() {
        supplied[index] = Some(argument);
    }
    for (parameter, argument) in named_arguments {
        let Some(index) = signature
            .parameters
            .iter()
            .position(|(name, _)| name == parameter)
        else {
            return Err(CompileError::new(
                argument.span(),
                format!("unknown argument `{parameter}` for `{class}.{name}`"),
            ));
        };
        if supplied[index].replace(argument).is_some() {
            return Err(CompileError::new(
                argument.span(),
                format!("argument `{parameter}` was provided more than once to `{class}.{name}`"),
            ));
        }
    }
    let ordered_arguments = supplied
        .into_iter()
        .zip(&signature.parameters)
        .map(|(argument, (parameter, _))| {
            argument.ok_or_else(|| {
                CompileError::new(span, format!("`{class}.{name}` requires `{parameter}`"))
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if signature.is_async && !awaited {
        return Err(CompileError::new(
            span,
            format!("async class method `{class}.{name}` must be awaited"),
        ));
    }
    if awaited && !signature.is_async {
        return Err(CompileError::new(
            span,
            format!("class method `{class}.{name}` is not async and cannot be awaited"),
        ));
    }
    if awaited && !ctx.allow_await {
        return Err(CompileError::new(
            span,
            "`await` is only allowed in an async function or `onAppear async` block",
        ));
    }
    let argument_types = ordered_arguments
        .iter()
        .map(|argument| infer_expr_type(argument, ctx.symbols, ctx.functions))
        .collect::<Vec<_>>();
    let resolved = super::generics::resolve(
        &qualified_name,
        signature,
        type_arguments,
        &argument_types,
        expected,
        TypeRegistries {
            structs: ctx.structs,
            enums: ctx.enums,
            nullable_generic_plugin_reads: ctx.nullable_generic_plugin_reads,
            screen_ids: ctx.screen_ids,
            allow_navigation_actions: ctx.allow_navigation_actions,
            screen_return_type: ctx.screen_return_type,
            source_file: ctx.source_file,
            custom_icons: ctx.custom_icons,
            themes: ctx.themes,
        },
        span,
    )?;
    let (parameter_types, return_type, codecs) = match resolved {
        Some(resolved) => (resolved.parameters, resolved.return_type, resolved.codecs),
        None => (
            signature.parameters.clone(),
            signature.return_type.clone(),
            Vec::new(),
        ),
    };
    let return_type = if is_component_ref {
        component_ref_method_result(return_type, signature)
    } else {
        return_type
    };
    if !expected.is_some_and(crate::semantic::generics::mentions_type_parameter) {
        require_expected(expected, &return_type, span)?;
    }
    let receiver = lower_expr(base, Some(&base_type), ctx)?;
    let lowered = parameter_types
        .iter()
        .zip(ordered_arguments)
        .map(|((_, ty), argument)| lower_expr(argument, Some(ty), ctx))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Expr::NativeCall {
        receiver: Some(Box::new(receiver)),
        namespace: namespace.clone(),
        name: name.to_owned(),
        codecs,
        return_type,
        arguments: parameter_types
            .iter()
            .map(|(name, _)| name.clone())
            .zip(lowered)
            .collect(),
        source_span: Some(span),
        is_async: signature.is_async,
        is_throwing: signature.is_throwing && !is_component_ref,
    })
}

fn reject_unhandled_plugin_errors(
    qualified_name: &str,
    signature: &FunctionSignature,
    span: Span,
) -> Result<(), CompileError> {
    if signature.is_throwing && !signature.error_handling_allowed {
        return Err(CompileError::new(
            span,
            format!(
                "plugin API `{qualified_name}` may throw; wrap the call in a `try {{ ... }} catch {{ ... }}` action to handle its failure"
            ),
        ));
    }
    Ok(())
}

pub(super) fn functions_with_error_handling(
    functions: &FunctionSignatures,
    allowed: bool,
) -> FunctionSignatures {
    let mut scoped = functions
        .iter()
        .map(|(name, signature)| {
            let mut signature = signature.clone();
            signature.error_handling_allowed = allowed && signature.is_throwing;
            (name.clone(), signature)
        })
        .collect::<FunctionSignatures>();
    if allowed {
        // Built-in throwing calls such as File.readText do not have normal
        // plugin signatures. Carry the lexical catch scope through the same
        // expression-lowering context with an impossible-to-collide key; this
        // marker is never resolved as a source-level call or emitted to IR.
        scoped.insert(
            ERROR_HANDLING_SCOPE_KEY.to_owned(),
            FunctionSignature {
                parameters: Vec::new(),
                type_parameters: Vec::new(),
                return_type: Type::Void,
                is_async: false,
                is_throwing: true,
                receiver: None,
                is_constructor: false,
                is_mutable_property: false,
                error_handling_allowed: true,
                error_type: None,
            },
        );
    }
    scoped
}

pub(super) fn plugin_error_variant(
    functions: &FunctionSignatures,
    namespace: &str,
    error_name: &str,
    variant_name: &str,
) -> Option<PluginErrorVariant> {
    functions.values().find_map(|signature| {
        let error_type = signature.error_type.as_ref()?;
        if error_type.namespace != namespace || error_type.name != error_name {
            return None;
        }
        error_type
            .variants
            .iter()
            .find(|variant| variant.name == variant_name)
            .cloned()
    })
}

fn lower_binary(
    left: &ast::Expr,
    operator: ast::BinaryOp,
    right: &ast::Expr,
    span: Span,
    expected: Option<&Type>,
    ctx: &ExprContext<'_>,
) -> Result<Expr, CompileError> {
    let ir_operator = match operator {
        ast::BinaryOp::And => BinaryOp::And,
        ast::BinaryOp::Or => BinaryOp::Or,
        ast::BinaryOp::Contains => BinaryOp::Contains,
        ast::BinaryOp::Equal => BinaryOp::Equal,
        ast::BinaryOp::NotEqual => BinaryOp::NotEqual,
        ast::BinaryOp::Less => BinaryOp::Less,
        ast::BinaryOp::LessEqual => BinaryOp::LessEqual,
        ast::BinaryOp::Greater => BinaryOp::Greater,
        ast::BinaryOp::GreaterEqual => BinaryOp::GreaterEqual,
    };
    let is_logical = matches!(operator, ast::BinaryOp::And | ast::BinaryOp::Or);
    if matches!(operator, ast::BinaryOp::Contains) {
        if expected.is_some_and(|expected| expected != &Type::Bool) {
            return Err(CompileError::new(
                span,
                "membership expressions produce Bool",
            ));
        }
        let Some(collection_type) = infer_expr_type(right, ctx.symbols, ctx.functions) else {
            return Err(CompileError::new(
                span,
                "the right side of `in` must be a String, Array<T>, Set<T>, or Map<K, V>",
            ));
        };
        if collection_type == Type::String {
            let value = lower_expr(left, Some(&Type::String), ctx)?;
            let collection = lower_expr(right, Some(&Type::String), ctx)?;
            return Ok(Expr::Contains {
                value: Box::new(value),
                collection: Box::new(collection),
                collection_type,
            });
        }
        let element_type = match &collection_type {
            Type::Array(element) | Type::Set(element) => element.as_ref(),
            Type::Map(key, _) => key.as_ref(),
            _ => {
                return Err(CompileError::new(
                    span,
                    "the right side of `in` must be a String, Array<T>, Set<T>, or Map<K, V>",
                ));
            }
        };
        if !matches!(element_type, Type::String | Type::Bool | Type::Numeric(_)) {
            return Err(CompileError::new(
                span,
                "membership currently supports scalar elements and keys only",
            ));
        }
        let left = lower_expr(left, Some(element_type), ctx)?;
        let right = lower_expr(right, Some(&collection_type), ctx)?;
        return Ok(Expr::Contains {
            value: Box::new(left),
            collection: Box::new(right),
            collection_type,
        });
    }
    let is_ordered = matches!(
        operator,
        ast::BinaryOp::Less
            | ast::BinaryOp::LessEqual
            | ast::BinaryOp::Greater
            | ast::BinaryOp::GreaterEqual
    );
    if is_logical {
        if expected.is_some_and(|expected| expected != &Type::Bool) {
            return Err(CompileError::new(span, "logical expressions produce Bool"));
        }
        let bool_type = Type::Bool;
        let left = lower_expr(left, Some(&bool_type), ctx)?;
        let right = lower_expr(right, Some(&bool_type), ctx)?;
        return Ok(Expr::Binary {
            op: ir_operator,
            left: Box::new(left),
            right: Box::new(right),
        });
    }

    if let Some(expected) = expected
        && expected != &Type::Bool
    {
        return Err(CompileError::new(
            span,
            type_mismatch_message(expected, &Type::Bool),
        ));
    }
    let left_type = infer_expr_type(left, ctx.symbols, ctx.functions);
    let right_type = infer_expr_type(right, ctx.symbols, ctx.functions);
    let common_type = match (left_type, right_type) {
        (None, Some(right_type)) if !is_ordered && matches!(left, ast::Expr::Null(_)) => right_type,
        (Some(left_type), None) if !is_ordered && matches!(right, ast::Expr::Null(_)) => left_type,
        (Some(left_type), Some(right_type)) if left_type == right_type => left_type,
        (Some(left_type @ Type::Numeric(_)), Some(Type::Numeric(_)))
            if matches!(right, ast::Expr::Number(_, _)) =>
        {
            left_type
        }
        (Some(Type::Numeric(_)), Some(right_type @ Type::Numeric(_)))
            if matches!(left, ast::Expr::Number(_, _)) =>
        {
            right_type
        }
        (Some(left_type), Some(right_type)) => {
            return Err(CompileError::new(
                span,
                format!(
                    "cannot compare {} with {} without an explicit conversion",
                    type_name(&left_type),
                    type_name(&right_type)
                ),
            ));
        }
        (Some(ty), None) | (None, Some(ty)) => ty,
        (None, None) => {
            let left = lower_expr(left, None, ctx)?;
            let right = lower_expr(right, None, ctx)?;
            let _ = (left, right);
            return Err(CompileError::new(
                span,
                "comparison requires typed scalar values",
            ));
        }
    };
    if is_ordered && !matches!(common_type, Type::Numeric(_)) {
        return Err(CompileError::new(
            span,
            "ordering comparisons are supported for numeric values only",
        ));
    }
    let is_null_check = matches!(left, ast::Expr::Null(_)) || matches!(right, ast::Expr::Null(_));
    if !is_ordered
        && !(is_null_check && matches!(common_type, Type::Optional(_)))
        && !is_equatable_type(&common_type, ctx.symbols)
    {
        return Err(CompileError::new(
            span,
            "equality is supported for scalar, enum, optional, collection, pair, triple, and value-struct types",
        ));
    }
    let left = lower_expr(left, Some(&common_type), ctx)?;
    let right = lower_expr(right, Some(&common_type), ctx)?;
    Ok(Expr::Binary {
        op: ir_operator,
        left: Box::new(left),
        right: Box::new(right),
    })
}

fn is_equatable_type(ty: &Type, symbols: &HashMap<String, (Type, bool)>) -> bool {
    match ty {
        Type::String | Type::Bool | Type::Numeric(_) | Type::Enum(_) => true,
        Type::Plugin { namespace, name } => {
            let prefix = format!("{namespace}.{name}.");
            symbols.keys().any(|symbol| symbol.starts_with(&prefix))
        }
        // A type parameter is only ever compared after it is bound, and a
        // bound value type is checked on its own.
        Type::TypeParam(_) => false,
        Type::Optional(inner) => is_equatable_type(inner, symbols),
        Type::Array(element) | Type::Set(element) => is_equatable_type(element, symbols),
        Type::Map(key, value) => {
            is_equatable_type(key, symbols) && is_equatable_type(value, symbols)
        }
        Type::Pair(first, second) | Type::Result(first, second) => {
            is_equatable_type(first, symbols) && is_equatable_type(second, symbols)
        }
        Type::Triple(first, second, third) => {
            is_equatable_type(first, symbols)
                && is_equatable_type(second, symbols)
                && is_equatable_type(third, symbols)
        }
        Type::Struct { fields, .. } => {
            !fields.is_empty()
                && fields
                    .iter()
                    .all(|(_, field)| is_equatable_type(field, symbols))
        }
        Type::Class { .. } => false,
        Type::Signal(_) => false,
        Type::Void
        | Type::Bytes
        | Type::TaskHandle
        | Type::NetworkResponse
        | Type::Icon
        | Type::ComponentRef { .. }
        | Type::ComponentRefError(_) => false,
    }
}

fn infer_call_return_type(
    signature: &FunctionSignature,
    type_arguments: &[ast::TypeSyntax],
    arguments: &[ast::Expr],
    named_arguments: &BTreeMap<String, ast::Expr>,
    symbols: &HashMap<String, (Type, bool)>,
    functions: &FunctionSignatures,
) -> Option<Type> {
    if signature.type_parameters.is_empty() {
        return Some(signature.return_type.clone());
    }
    let mut bindings: Vec<(String, Type)> = Vec::with_capacity(signature.type_parameters.len());
    if !type_arguments.is_empty() {
        for (parameter, argument) in signature.type_parameters.iter().zip(type_arguments) {
            let name = super::generics::parameter_name(parameter);
            if let Ok(ty) = parse_type(argument) {
                bindings.push((name.to_owned(), ty));
            }
        }
    }
    for ((_, declared), actual_expr) in signature.parameters.iter().zip(arguments) {
        if let Some(actual_ty) = infer_expr_type(actual_expr, symbols, functions) {
            let _ = super::generics::unify(declared, &actual_ty, &mut bindings);
        }
    }
    for (name, actual_expr) in named_arguments {
        if let Some((_, declared)) = signature
            .parameters
            .iter()
            .find(|(p_name, _)| p_name == name)
            && let Some(actual_ty) = infer_expr_type(actual_expr, symbols, functions)
        {
            let _ = super::generics::unify(declared, &actual_ty, &mut bindings);
        }
    }
    let substituted = super::generics::substitute(&signature.return_type, &bindings);
    Some(substituted)
}

pub(super) fn infer_expr_type(
    expr: &ast::Expr,
    symbols: &HashMap<String, (Type, bool)>,
    functions: &FunctionSignatures,
) -> Option<Type> {
    match expr {
        ast::Expr::String(_, _) | ast::Expr::Interpolation(_, _) => Some(Type::String),
        ast::Expr::Bool(_, _)
        | ast::Expr::IsRegularWidth(_)
        | ast::Expr::IsCompactWidth(_)
        | ast::Expr::IsRegularHeight(_)
        | ast::Expr::IsCompactHeight(_)
        | ast::Expr::Not(_, _)
        | ast::Expr::Binary(_, _, _, _) => Some(Type::Bool),
        ast::Expr::Number(raw, _) => Some(Type::Numeric(if raw.contains('.') {
            NumericType::Float64
        } else {
            NumericType::Int32
        })),
        ast::Expr::Name(name, _) => symbols.get(name).map(|(ty, _)| ty.clone()),
        ast::Expr::EnumCase {
            enum_name,
            case_name,
            ..
        } => {
            if enum_name == "PermissionStatus" && is_permission_status_case(case_name) {
                Some(Type::Enum("PermissionStatus".to_owned()))
            } else if enum_name == "Permission" && is_permission_case(case_name) {
                Some(Type::Enum("Permission".to_owned()))
            } else {
                symbols
                    .get(&format!("{enum_name}.{case_name}"))
                    .map(|(ty, _)| ty.clone())
            }
        }
        ast::Expr::Call(name, type_arguments, args, _) => {
            if name == "Regex" && args.len() == 1 {
                Some(regex_type())
            } else if name == "ComponentRef" && args.is_empty() {
                type_arguments.first().and_then(component_ref_target)
            } else if name == "Ok" && args.len() == 1 {
                infer_expr_type(&args[0], symbols, functions)
                    .map(|v| Type::Result(Box::new(v), Box::new(Type::String)))
            } else if name == "Err" && args.len() == 1 {
                infer_expr_type(&args[0], symbols, functions)
                    .map(|e| Type::Result(Box::new(Type::Void), Box::new(e)))
            } else {
                functions.get(name).and_then(|signature| {
                    infer_call_return_type(
                        signature,
                        type_arguments,
                        args,
                        &BTreeMap::new(),
                        symbols,
                        functions,
                    )
                })
            }
        }
        ast::Expr::CallNamed {
            name,
            type_arguments,
            arguments,
            ..
        } => {
            if name == "Icon" {
                Some(Type::Icon)
            } else if name == "Regex" && arguments.contains_key("pattern") && arguments.len() == 1 {
                Some(regex_type())
            } else {
                functions.get(name).and_then(|signature| {
                    infer_call_return_type(
                        signature,
                        type_arguments,
                        &[],
                        arguments,
                        symbols,
                        functions,
                    )
                })
            }
        }
        ast::Expr::QualifiedCall {
            namespace,
            name,
            type_arguments,
            arguments,
            named_arguments,
            ..
        } => {
            if namespace == "Storage" && name == "get" {
                return type_arguments
                    .first()
                    .and_then(|syntax| parse_type(syntax).ok())
                    .map(|ty| Type::Optional(Box::new(ty)));
            }
            if let Some(api) = super::core_api::lookup(&format!("{namespace}.{name}")) {
                Some(api.result.to_ir())
            } else {
                match (namespace.as_str(), name.as_str()) {
                    ("Locale", "displayName") => Some(Type::Optional(Box::new(Type::String))),
                    ("Locale", "localized") => Some(Type::String),
                    ("Navigation", "canGoBack") => Some(Type::Bool),
                    ("Regex", "isMatch") => Some(Type::Bool),
                    ("Regex", "matches") => Some(Type::Array(Box::new(Type::String))),
                    ("Regex", "replace") => Some(Type::String),
                    _ => functions
                        .get(&format!("{namespace}.{name}"))
                        .and_then(|signature| {
                            infer_call_return_type(
                                signature,
                                type_arguments,
                                arguments,
                                named_arguments,
                                symbols,
                                functions,
                            )
                        }),
                }
            }
        }
        ast::Expr::Index {
            collection,
            optional,
            ..
        } => match infer_expr_type(collection, symbols, functions) {
            Some(Type::Array(element_type)) => Some(if *optional {
                Type::Optional(element_type)
            } else {
                *element_type
            }),
            Some(Type::Map(_, value_type)) => Some(Type::Optional(value_type)),
            Some(Type::Optional(inner)) if *optional => match *inner {
                Type::Array(element_type) => Some(Type::Optional(element_type)),
                Type::Map(_, value_type) => Some(Type::Optional(value_type)),
                _ => None,
            },
            _ => None,
        },
        ast::Expr::Member {
            base,
            name,
            optional,
            ..
        } => {
            if !*optional
                && let ast::Expr::Member {
                    base: root,
                    optional: false,
                    ..
                } = base.as_ref()
                && let ast::Expr::Name(root_name, _) = root.as_ref()
                && root_name == "Icons"
            {
                return Some(Type::Icon);
            }
            if !*optional
                && let ast::Expr::Name(namespace, _) = base.as_ref()
                && matches!(
                    (namespace.as_str(), name.as_str()),
                    ("Layout", "screenWidth" | "screenHeight")
                        | ("SystemInsets", "top" | "bottom" | "leading" | "trailing")
                )
            {
                return Some(Type::Numeric(NumericType::Float64));
            }
            if !*optional
                && let ast::Expr::Name(class_name, _) = base.as_ref()
                && let Some((ty, _)) = symbols.get(&format!("{class_name}::{name}"))
            {
                return Some(ty.clone());
            }
            if !*optional
                && let Some((namespace, enum_name)) = qualified_plugin_enum_path(base)
                && let Some((ty, _)) = symbols.get(&format!("{namespace}.{enum_name}.{name}"))
            {
                return Some(ty.clone());
            }
            if !*optional
                && name == "isOnline"
                && matches!(base.as_ref(), ast::Expr::Name(namespace, _) if namespace == "Network")
            {
                return Some(Type::Bool);
            }
            if !*optional && let ast::Expr::Name(enum_name, _) = base.as_ref() {
                if enum_name == "PermissionStatus" && is_permission_status_case(name) {
                    return Some(Type::Enum("PermissionStatus".to_owned()));
                }
                if enum_name == "Permission" && is_permission_case(name) {
                    return Some(Type::Enum("Permission".to_owned()));
                }
                if let Some((ty @ Type::Enum(_), _)) = symbols.get(&format!("{enum_name}.{name}")) {
                    return Some(ty.clone());
                }
            }
            infer_expr_type(base, symbols, functions).and_then(|base_type| {
                if *optional {
                    let Type::Optional(inner) = base_type else {
                        return None;
                    };
                    member_field_type_with_plugins(&inner, name, functions).map(optional_type)
                } else {
                    member_field_type_with_plugins(&base_type, name, functions)
                }
            })
        }
        ast::Expr::MethodCall {
            base,
            name,
            type_arguments,
            arguments,
            named_arguments,
            ..
        } => {
            if matches!(
                infer_expr_type(base, symbols, functions),
                Some(Type::NetworkResponse)
            ) {
                let api = super::core_api::lookup_method(
                    super::core_api::ApiType::NetworkResponse,
                    name,
                )?;
                let supplied = arguments.len() + named_arguments.len();
                let required = api
                    .arguments
                    .iter()
                    .filter(|argument| argument.default == super::core_api::ApiDefault::None)
                    .count();
                if supplied < required || supplied > api.arguments.len() {
                    return None;
                }
                return Some(api.result.to_ir());
            }
            if matches!(
                infer_expr_type(base, symbols, functions),
                Some(Type::Plugin {
                    namespace,
                    name
                }) if namespace == "Regex" && name == "Regex"
            ) {
                return match name.as_str() {
                    "matches" if arguments.len() + named_arguments.len() == 1 => Some(Type::Bool),
                    "find" if arguments.len() + named_arguments.len() == 1 => {
                        Some(Type::Optional(Box::new(regex_match_type())))
                    }
                    "findAll" if arguments.len() + named_arguments.len() == 1 => {
                        Some(Type::Array(Box::new(regex_match_type())))
                    }
                    "replace" if arguments.len() + named_arguments.len() == 2 => Some(Type::String),
                    _ => None,
                };
            }
            if let Some((namespace, enum_name)) = qualified_plugin_enum_path(base) {
                return functions
                    .get(&format!("{namespace}.{enum_name}.{name}"))
                    .and_then(|signature| {
                        infer_call_return_type(
                            signature,
                            type_arguments,
                            arguments,
                            named_arguments,
                            symbols,
                            functions,
                        )
                    });
            }
            if let Some(receiver) = infer_expr_type(base, symbols, functions)
                && let Type::ComponentRef {
                    namespace,
                    name: component,
                } = &receiver
            {
                let signature = functions.get(&format!("{namespace}.{component}.{name}"))?;
                if signature.receiver.as_ref() != Some(&receiver) {
                    return None;
                }
                return infer_call_return_type(
                    signature,
                    type_arguments,
                    arguments,
                    named_arguments,
                    symbols,
                    functions,
                )
                .map(|result| component_ref_method_result(result, signature));
            }
            if let Some(Type::Plugin { name: class, .. } | Type::Class { name: class, .. }) =
                infer_expr_type(base, symbols, functions)
            {
                functions
                    .get(&format!("{class}.{name}"))
                    .filter(|signature| signature.receiver.is_some())
                    .and_then(|signature| {
                        infer_call_return_type(
                            signature,
                            type_arguments,
                            arguments,
                            named_arguments,
                            symbols,
                            functions,
                        )
                    })
            } else {
                if let Some(Type::String) = infer_expr_type(base, symbols, functions) {
                    return match name.as_str() {
                        "trim" | "toLowercase" | "toUppercase" | "normalizeNFKD"
                            if arguments.is_empty() =>
                        {
                            Some(Type::String)
                        }
                        "split" if arguments.len() == 1 => {
                            Some(Type::Array(Box::new(Type::String)))
                        }
                        "contains" | "startsWith" | "endsWith" if arguments.len() == 1 => {
                            Some(Type::Bool)
                        }
                        _ => None,
                    };
                }
                if let Some(Type::Map(key_type, value_type)) =
                    infer_expr_type(base, symbols, functions)
                {
                    return match name.as_str() {
                        "get" if arguments.len() == 1 => Some(Type::Optional(value_type)),
                        "contains" if arguments.len() == 1 => Some(Type::Bool),
                        "keys" if arguments.is_empty() => Some(Type::Array(key_type)),
                        "values" if arguments.is_empty() => Some(Type::Array(value_type)),
                        _ => None,
                    };
                }
                infer_collection_utility_type(base, name, arguments, symbols, functions).or_else(
                    || infer_collection_transform_type(base, name, arguments, symbols, functions),
                )
            }
        }
        ast::Expr::Range { .. } => None,
        ast::Expr::Null(_) => None,
        ast::Expr::Coalesce(left, right, _) => {
            let Some(Type::Optional(inner)) = infer_expr_type(left, symbols, functions) else {
                return None;
            };
            let right_type = infer_expr_type(right, symbols, functions)?;
            if *inner == right_type {
                Some(*inner)
            } else {
                None
            }
        }
        ast::Expr::Conditional {
            then_value,
            else_value,
            ..
        } => conditional_value_type(then_value, else_value, symbols, functions),
        ast::Expr::Await(value, _) => infer_expr_type(value, symbols, functions),
        ast::Expr::Try { expr, .. } => match infer_expr_type(expr, symbols, functions)? {
            Type::Result(value_type, _) => Some(*value_type),
            _ => None,
        },
        ast::Expr::ThemeToken(_, _) => None,
        ast::Expr::Closure { .. } => None,
        ast::Expr::Add(left_expr, right_expr, _) => {
            let left_type = infer_expr_type(left_expr, symbols, functions);
            let right_type = infer_expr_type(right_expr, symbols, functions);
            match (left_type, right_type) {
                (Some(Type::String), Some(Type::String)) => Some(Type::String),
                (Some(Type::Numeric(left)), Some(Type::Numeric(right))) if left == right => {
                    Some(Type::Numeric(left))
                }
                (Some(Type::Numeric(left)), Some(Type::Numeric(_)))
                    if matches!(right_expr.as_ref(), ast::Expr::Number(_, _)) =>
                {
                    Some(Type::Numeric(left))
                }
                (Some(Type::Numeric(_)), Some(Type::Numeric(right)))
                    if matches!(left_expr.as_ref(), ast::Expr::Number(_, _)) =>
                {
                    Some(Type::Numeric(right))
                }
                (Some(ty @ Type::Numeric(_)), None) | (None, Some(ty @ Type::Numeric(_))) => {
                    Some(ty)
                }
                _ => None,
            }
        }
        ast::Expr::Arithmetic(left_expr, _, right_expr, _) => {
            let left_type = infer_expr_type(left_expr, symbols, functions);
            let right_type = infer_expr_type(right_expr, symbols, functions);
            match (left_type, right_type) {
                (Some(Type::Numeric(left)), Some(Type::Numeric(right))) if left == right => {
                    Some(Type::Numeric(left))
                }
                (Some(Type::Numeric(left)), Some(Type::Numeric(_)))
                    if matches!(right_expr.as_ref(), ast::Expr::Number(_, _)) =>
                {
                    Some(Type::Numeric(left))
                }
                (Some(Type::Numeric(_)), Some(Type::Numeric(right)))
                    if matches!(left_expr.as_ref(), ast::Expr::Number(_, _)) =>
                {
                    Some(Type::Numeric(right))
                }
                (Some(ty @ Type::Numeric(_)), None) | (None, Some(ty @ Type::Numeric(_))) => {
                    Some(ty)
                }
                _ => None,
            }
        }
        ast::Expr::Negate(value, _) => infer_expr_type(value, symbols, functions),
        ast::Expr::Array(items, _) => items
            .first()
            .and_then(|item| infer_expr_type(item, symbols, functions))
            .map(|item_type| Type::Array(Box::new(item_type))),
        ast::Expr::Map(entries, _) => {
            let (key, value) = entries.first()?;
            Some(Type::Map(
                Box::new(infer_expr_type(key, symbols, functions)?),
                Box::new(infer_expr_type(value, symbols, functions)?),
            ))
        }
        ast::Expr::Pair(first, second, _) => Some(Type::Pair(
            Box::new(infer_expr_type(first, symbols, functions)?),
            Box::new(infer_expr_type(second, symbols, functions)?),
        )),
        ast::Expr::Triple(first, second, third, _) => Some(Type::Triple(
            Box::new(infer_expr_type(first, symbols, functions)?),
            Box::new(infer_expr_type(second, symbols, functions)?),
            Box::new(infer_expr_type(third, symbols, functions)?),
        )),
    }
}

/// Lowers the common iterable forms accepted by `for` statements. Keeping
/// range and collection validation here lets functions and UI actions share
/// identical typing and native loop code generation.
pub(super) fn lower_for_iterable(
    iterable: &ast::Expr,
    symbols: &HashMap<String, (Type, bool)>,
    functions: &FunctionSignatures,
    allow_await: bool,
    registries: TypeRegistries<'_>,
    span: Span,
) -> Result<(Expr, Type), CompileError> {
    if let ast::Expr::Range {
        start,
        end,
        inclusive,
        step,
        ..
    } = iterable
    {
        let element_type = Type::Numeric(NumericType::Int32);
        let context = registries.expr_context(symbols, functions, allow_await);
        let start = lower_expr(start, Some(&element_type), &context)?;
        let end = lower_expr(end, Some(&element_type), &context)?;
        let step = step
            .as_deref()
            .map(|step| lower_range_step(step, symbols, functions, allow_await, registries))
            .transpose()?
            .map(Box::new);
        return Ok((
            Expr::Range {
                start: Box::new(start),
                end: Box::new(end),
                inclusive: *inclusive,
                step,
            },
            element_type,
        ));
    }

    let Some(iterable_type) = infer_expr_type(iterable, symbols, functions) else {
        return Err(CompileError::new(
            span,
            "for loops require an Array<T>, Set<T>, or an Int32 range",
        ));
    };
    let element_type = match &iterable_type {
        Type::Array(element) | Type::Set(element) => element.as_ref().clone(),
        _ => {
            return Err(CompileError::new(
                span,
                "for loops require an Array<T>, Set<T>, or an Int32 range",
            ));
        }
    };
    let iterable = lower_expr(
        iterable,
        Some(&iterable_type),
        &registries.expr_context(symbols, functions, allow_await),
    )?;
    Ok((iterable, element_type))
}

pub(super) fn lower_map_iterable(
    iterable: &ast::Expr,
    symbols: &HashMap<String, (Type, bool)>,
    functions: &FunctionSignatures,
    allow_await: bool,
    registries: TypeRegistries<'_>,
    span: Span,
) -> Result<(Expr, Type, Type), CompileError> {
    let Some(Type::Map(key_type, value_type)) = infer_expr_type(iterable, symbols, functions)
    else {
        return Err(CompileError::new(
            span,
            "map destructuring loops require a Map<K, V> iterable",
        ));
    };
    let iterable_type = Type::Map(key_type.clone(), value_type.clone());
    let iterable = lower_expr(
        iterable,
        Some(&iterable_type),
        &registries.expr_context(symbols, functions, allow_await),
    )?;
    Ok((iterable, *key_type, *value_type))
}

fn lower_range_step(
    step: &ast::Expr,
    symbols: &HashMap<String, (Type, bool)>,
    functions: &FunctionSignatures,
    allow_await: bool,
    registries: TypeRegistries<'_>,
) -> Result<Expr, CompileError> {
    let ast::Expr::Number(raw, span) = step else {
        return Err(CompileError::new(
            step.span(),
            "range step must be a positive Int32 literal",
        ));
    };
    let value = raw
        .parse::<i32>()
        .map_err(|_| CompileError::new(*span, "range step must be a positive Int32 literal"))?;
    if value <= 0 {
        return Err(CompileError::new(
            *span,
            "range step must be a positive Int32 literal",
        ));
    }
    lower_expr(
        step,
        Some(&Type::Numeric(NumericType::Int32)),
        &registries.expr_context(symbols, functions, allow_await),
    )
}

fn conditional_value_type(
    then_value: &ast::Expr,
    else_value: &ast::Expr,
    symbols: &HashMap<String, (Type, bool)>,
    functions: &FunctionSignatures,
) -> Option<Type> {
    let then_type = infer_expr_type(then_value, symbols, functions);
    let else_type = infer_expr_type(else_value, symbols, functions);
    match (then_type, else_type) {
        (Some(then_type), Some(else_type)) if then_type == else_type => Some(then_type),
        (Some(Type::Optional(inner)), Some(else_type)) if *inner == else_type => {
            Some(Type::Optional(inner))
        }
        (Some(then_type), Some(Type::Optional(inner))) if then_type == *inner => {
            Some(Type::Optional(inner))
        }
        (None, Some(else_type)) if matches!(then_value, ast::Expr::Null(_)) => {
            Some(optional_type(else_type))
        }
        (Some(then_type), None) if matches!(else_value, ast::Expr::Null(_)) => {
            Some(optional_type(then_type))
        }
        _ => None,
    }
}

fn optional_type(ty: Type) -> Type {
    if matches!(ty, Type::Optional(_)) {
        ty
    } else {
        Type::Optional(Box::new(ty))
    }
}

fn as_numeric_type(ty: &Type) -> Option<NumericType> {
    match ty {
        Type::Numeric(numeric_type) => Some(*numeric_type),
        _ => None,
    }
}

fn qualified_plugin_enum_path(expression: &ast::Expr) -> Option<(&str, &str)> {
    let ast::Expr::Member {
        base,
        name: enum_name,
        optional: false,
        ..
    } = expression
    else {
        return None;
    };
    let ast::Expr::Name(namespace, _) = base.as_ref() else {
        return None;
    };
    Some((namespace, enum_name))
}

fn member_field_type(base_type: &Type, name: &str) -> Option<Type> {
    match (base_type, name) {
        (Type::Pair(first, _), "first") => Some((**first).clone()),
        (Type::Pair(_, second), "second") => Some((**second).clone()),
        (Type::Triple(first, _, _), "first") => Some((**first).clone()),
        (Type::Triple(_, second, _), "second") => Some((**second).clone()),
        (Type::Triple(_, _, third), "third") => Some((**third).clone()),
        (Type::Struct { fields, .. } | Type::Class { fields, .. }, field_name) => fields
            .iter()
            .find(|(field, _)| field == field_name)
            .map(|(_, ty)| ty.clone()),
        (Type::NetworkResponse, "statusCode") => Some(Type::Numeric(NumericType::Int32)),
        (Type::NetworkResponse, "body") => Some(Type::String),
        (Type::Map(key, _), "keys") => Some(Type::Array(key.clone())),
        (Type::Map(_, value), "values") => Some(Type::Array(value.clone())),
        (Type::Array(_) | Type::Set(_) | Type::Map(_, _), "count") => {
            Some(Type::Numeric(NumericType::Int32))
        }
        (Type::Array(_) | Type::Set(_) | Type::Map(_, _), "isEmpty") => Some(Type::Bool),
        (Type::String, "trimmed") => Some(Type::String),
        (Type::Signal(inner), "value") => Some((**inner).clone()),
        (Type::Result(_, _), "isSuccess") => Some(Type::Bool),
        (Type::Result(value, _), "value") => Some(optional_type((**value).clone())),
        (Type::Result(_, error), "error") => Some(optional_type((**error).clone())),
        _ => None,
    }
}

fn member_field_type_with_plugins(
    base_type: &Type,
    name: &str,
    functions: &FunctionSignatures,
) -> Option<Type> {
    if matches!(
        base_type,
        Type::Plugin {
            namespace,
            name: plugin_name
        } if namespace == "Regex" && plugin_name == "RegexMatch"
    ) {
        return match name {
            "value" => Some(Type::String),
            "range" => Some(regex_range_type()),
            "groups" => Some(Type::Array(Box::new(Type::Optional(Box::new(
                Type::String,
            ))))),
            _ => None,
        };
    }
    if matches!(
        base_type,
        Type::Plugin { namespace, name } if namespace == "Regex" && name == "Range"
    ) {
        return match name {
            "lowerBound" | "upperBound" => Some(Type::Numeric(NumericType::Int64)),
            _ => None,
        };
    }
    if let Type::Plugin { name: class, .. } = base_type {
        return functions
            .get(&format!("{class}.#property.{name}"))
            .filter(|signature| signature.receiver.as_ref() == Some(base_type))
            .map(|signature| signature.return_type.clone());
    }
    member_field_type(base_type, name)
}

pub(super) fn parse_type(syntax: &ast::TypeSyntax) -> Result<Type, CompileError> {
    match syntax {
        ast::TypeSyntax::Named(name, span) => parse_named_type(name, *span),
        ast::TypeSyntax::Optional(inner, _) => Ok(Type::Optional(Box::new(parse_type(inner)?))),
        ast::TypeSyntax::Generic(name, arguments, span) => {
            let expected_arity = match name.as_str() {
                "Array" | "Set" | "Signal" | "ComponentRef" | "ComponentRefError" => 1,
                "Map" | "Pair" | "Result" => 2,
                "Triple" => 3,
                _ => {
                    return Err(CompileError::new(
                        *span,
                        format!("generic type `{name}` is not supported yet"),
                    ));
                }
            };
            if arguments.len() != expected_arity {
                let example = match name.as_str() {
                    "Array" => "Array<String>",
                    "Set" => "Set<String>",
                    "Signal" => "Signal<Array<Note>>",
                    "ComponentRef" => "ComponentRef<FastList>",
                    "ComponentRefError" => "ComponentRefError<Failure>",
                    "Map" => "Map<String, Int32>",
                    "Pair" => "Pair<String, Int32>",
                    "Result" => "Result<String, String>",
                    "Triple" => "Triple<String, Int32, Bool>",
                    _ => "T",
                };
                return Err(CompileError::new(
                    *span,
                    format!(
                        "{name} expects exactly {expected_arity} type arguments, such as {example}"
                    ),
                ));
            }
            if name == "ComponentRef" {
                let Some(target) = arguments.first() else {
                    return Err(CompileError::new(
                        *span,
                        "ComponentRef expects one component type argument",
                    ));
                };
                return component_ref_target(target).ok_or_else(|| {
                    CompileError::new(
                        target.span(),
                        "ComponentRef target must be `FastList`, `ScrollView`, `TextInput`, a reusable component with declared methods, or a native component such as `Media.VideoView`",
                    )
                });
            }
            if name == "ComponentRefError" {
                let Some(error_type) = arguments.first() else {
                    return Err(CompileError::new(
                        *span,
                        "ComponentRefError expects one failure type argument",
                    ));
                };
                return Ok(Type::ComponentRefError(Box::new(parse_return_type(
                    error_type,
                )?)));
            }
            let types = arguments
                .iter()
                .map(parse_type)
                .collect::<Result<Vec<_>, _>>()?;
            let type_at = |index: usize| {
                types.get(index).cloned().ok_or_else(|| {
                    CompileError::new(
                        *span,
                        format!("{name} is missing type argument {}", index + 1),
                    )
                })
            };
            match name.as_str() {
                "Array" => Ok(Type::Array(Box::new(type_at(0)?))),
                "Set" => {
                    let element = type_at(0)?;
                    require_hashable_key(&element, *span, "Set elements")?;
                    Ok(Type::Set(Box::new(element)))
                }
                "Signal" => Ok(Type::Signal(Box::new(type_at(0)?))),
                "Map" => {
                    let key = type_at(0)?;
                    let value = type_at(1)?;
                    require_hashable_key(&key, *span, "Map keys")?;
                    Ok(Type::Map(Box::new(key), Box::new(value)))
                }
                "Pair" => Ok(Type::Pair(Box::new(type_at(0)?), Box::new(type_at(1)?))),
                "Result" => Ok(Type::Result(Box::new(type_at(0)?), Box::new(type_at(1)?))),
                "Triple" => Ok(Type::Triple(
                    Box::new(type_at(0)?),
                    Box::new(type_at(1)?),
                    Box::new(type_at(2)?),
                )),
                _ => Err(CompileError::new(
                    *span,
                    format!("generic type `{name}` is not supported yet"),
                )),
            }
        }
    }
}

fn component_ref_target(syntax: &ast::TypeSyntax) -> Option<Type> {
    let ast::TypeSyntax::Named(target, _) = syntax else {
        return None;
    };
    if matches!(
        target.as_str(),
        "FastList" | "ScrollView" | "BottomSheet" | "TextInput"
    ) {
        return Some(Type::ComponentRef {
            namespace: "Nexa".to_owned(),
            name: target.to_owned(),
        });
    }
    let (namespace, name) = match target.split_once('.') {
        Some((namespace, name)) => (namespace, name),
        None => ("Nexa", target.as_str()),
    };
    if namespace.is_empty() || name.is_empty() || name.contains('.') {
        return None;
    }
    Some(Type::ComponentRef {
        namespace: namespace.to_owned(),
        name: name.to_owned(),
    })
}

pub(super) fn parse_return_type(syntax: &ast::TypeSyntax) -> Result<Type, CompileError> {
    match syntax {
        ast::TypeSyntax::Named(name, _) if name == "Void" => Ok(Type::Void),
        _ => parse_type(syntax),
    }
}

pub(super) fn resolve_struct_type(ty: &Type, structs: &StructTypes) -> Type {
    match ty {
        Type::Enum(name) => structs.get(name).cloned().unwrap_or_else(|| ty.clone()),
        Type::Optional(inner) => Type::Optional(Box::new(resolve_struct_type(inner, structs))),
        Type::Array(element) => Type::Array(Box::new(resolve_struct_type(element, structs))),
        Type::Set(element) => Type::Set(Box::new(resolve_struct_type(element, structs))),
        Type::Signal(inner) => Type::Signal(Box::new(resolve_struct_type(inner, structs))),
        Type::Map(key, value) => Type::Map(
            Box::new(resolve_struct_type(key, structs)),
            Box::new(resolve_struct_type(value, structs)),
        ),
        Type::Pair(first, second) => Type::Pair(
            Box::new(resolve_struct_type(first, structs)),
            Box::new(resolve_struct_type(second, structs)),
        ),
        Type::Result(value, error) => Type::Result(
            Box::new(resolve_struct_type(value, structs)),
            Box::new(resolve_struct_type(error, structs)),
        ),
        Type::Triple(first, second, third) => Type::Triple(
            Box::new(resolve_struct_type(first, structs)),
            Box::new(resolve_struct_type(second, structs)),
            Box::new(resolve_struct_type(third, structs)),
        ),
        Type::ComponentRefError(failure) => {
            Type::ComponentRefError(Box::new(resolve_struct_type(failure, structs)))
        }
        Type::Void
        | Type::TypeParam(_)
        | Type::String
        | Type::Bytes
        | Type::Bool
        | Type::Numeric(_)
        | Type::Plugin { .. }
        | Type::TaskHandle
        | Type::NetworkResponse
        | Type::Icon
        | Type::Struct { .. }
        | Type::Class { .. } => ty.clone(),
        Type::ComponentRef { .. } => ty.clone(),
    }
}

pub(super) fn resolve_declaration_type(
    declaration: &ast::StateDecl,
    symbols: &HashMap<String, (Type, bool)>,
    functions: &FunctionSignatures,
    structs: &StructTypes,
) -> Result<Type, CompileError> {
    resolve_value_type(
        &declaration.name,
        declaration.ty.as_ref(),
        &declaration.initial,
        symbols,
        functions,
        structs,
    )
}

pub(super) fn validate_task_handle_state(
    ty: &Type,
    mutable: bool,
    initialized_to_null: bool,
    span: Span,
) -> Result<(), CompileError> {
    if type_contains_task_handle(ty) {
        if ty != &Type::Optional(Box::new(Type::TaskHandle)) || !mutable || !initialized_to_null {
            return Err(CompileError::new(
                span,
                "task handles must be declared as mutable `TaskHandle?` state initialized to `null`",
            ));
        }
    } else if type_contains_task_handle(ty) {
        return Err(CompileError::new(
            span,
            "task handles can only be stored directly as mutable `TaskHandle?` state",
        ));
    }
    Ok(())
}

fn type_contains_task_handle(ty: &Type) -> bool {
    match ty {
        Type::TaskHandle => true,
        Type::Optional(inner) | Type::Array(inner) | Type::Set(inner) | Type::Signal(inner) => {
            type_contains_task_handle(inner)
        }
        Type::Map(key, value) | Type::Pair(key, value) | Type::Result(key, value) => {
            type_contains_task_handle(key) || type_contains_task_handle(value)
        }
        Type::Triple(first, second, third) => {
            type_contains_task_handle(first)
                || type_contains_task_handle(second)
                || type_contains_task_handle(third)
        }
        Type::Struct { fields, .. } | Type::Class { fields, .. } => fields
            .iter()
            .any(|(_, field)| type_contains_task_handle(field)),
        Type::Void
        | Type::String
        | Type::Bytes
        | Type::Bool
        | Type::Numeric(_)
        | Type::Enum(_)
        | Type::TypeParam(_)
        | Type::Plugin { .. }
        | Type::ComponentRef { .. }
        | Type::ComponentRefError(_)
        | Type::NetworkResponse
        | Type::Icon => false,
    }
}

pub(super) fn resolve_value_type(
    name: &str,
    annotation: Option<&ast::TypeSyntax>,
    initial: &ast::Expr,
    symbols: &HashMap<String, (Type, bool)>,
    functions: &FunctionSignatures,
    structs: &StructTypes,
) -> Result<Type, CompileError> {
    let ty = match annotation {
        Some(syntax) => resolve_struct_type(&parse_type(syntax)?, structs),
        None => {
            let inferred = infer_expr_type(initial, symbols, functions).ok_or_else(|| {
                CompileError::new(
                    initial.span(),
                    format!(
                        "cannot infer the type of `{}`; add an explicit `: Type` annotation (empty collections need one)",
                        name
                    ),
                )
            })?;
            if super::generics::mentions_type_parameter(&inferred) {
                return Err(CompileError::new(
                    initial.span(),
                    format!(
                        "cannot infer the type of `{}`; add an explicit `: Type` annotation",
                        name
                    ),
                ));
            }
            resolve_struct_type(&inferred, structs)
        }
    };
    validate_type_constraints(&ty, initial.span())?;
    Ok(ty)
}

fn validate_type_constraints(ty: &Type, span: Span) -> Result<(), CompileError> {
    match ty {
        Type::TypeParam(_) => Ok(()),
        Type::Array(element) | Type::Set(element) => {
            if matches!(ty, Type::Set(_)) {
                require_hashable_key(element, span, "Set elements")?;
            }
            validate_type_constraints(element, span)
        }
        Type::Map(key, value) => {
            require_hashable_key(key, span, "Map keys")?;
            validate_type_constraints(value, span)
        }
        Type::Pair(first, second) | Type::Result(first, second) => {
            validate_type_constraints(first, span)?;
            validate_type_constraints(second, span)
        }
        Type::Triple(first, second, third) => {
            validate_type_constraints(first, span)?;
            validate_type_constraints(second, span)?;
            validate_type_constraints(third, span)
        }
        Type::Optional(inner) | Type::Signal(inner) => validate_type_constraints(inner, span),
        Type::Void
        | Type::String
        | Type::Bytes
        | Type::Bool
        | Type::Numeric(_)
        | Type::Enum(_)
        | Type::Plugin { .. }
        | Type::TaskHandle
        | Type::NetworkResponse
        | Type::Icon
        | Type::Struct { .. }
        | Type::Class { .. }
        | Type::ComponentRef { .. }
        | Type::ComponentRefError(_) => Ok(()),
    }
}

pub(super) fn require_hashable_key(
    ty: &Type,
    span: Span,
    description: &str,
) -> Result<(), CompileError> {
    if matches!(ty, Type::String | Type::Bool | Type::Numeric(_)) {
        Ok(())
    } else {
        Err(CompileError::new(
            span,
            format!(
                "{description} must use a scalar hashable type (String, Bool, or a numeric type); found {}",
                type_name(ty)
            ),
        ))
    }
}

fn parse_named_type(name: &str, _span: Span) -> Result<Type, CompileError> {
    if let Some((namespace, plugin_type)) = name.split_once('.')
        && !namespace.is_empty()
        && !plugin_type.is_empty()
        && !plugin_type.contains('.')
    {
        return Ok(Type::Plugin {
            namespace: namespace.to_owned(),
            name: plugin_type.to_owned(),
        });
    }

    let ty = match name {
        "String" => Type::String,
        "Bool" => Type::Bool,
        "Int8" => Type::Numeric(NumericType::Int8),
        "Int16" => Type::Numeric(NumericType::Int16),
        "Int32" => Type::Numeric(NumericType::Int32),
        "Int64" => Type::Numeric(NumericType::Int64),
        "UInt8" => Type::Numeric(NumericType::UInt8),
        "UInt16" => Type::Numeric(NumericType::UInt16),
        "UInt32" => Type::Numeric(NumericType::UInt32),
        "UInt64" => Type::Numeric(NumericType::UInt64),
        "Float32" => Type::Numeric(NumericType::Float32),
        "Float64" => Type::Numeric(NumericType::Float64),
        // A byte buffer is a first-class value type: it can be a state, a
        // struct field, and a plugin parameter.
        "Bytes" => Type::Bytes,
        "Regex" => regex_type(),
        "RegexMatch" => regex_match_type(),
        "Range" => regex_range_type(),
        "TaskHandle" => Type::TaskHandle,
        "Icon" => Type::Icon,
        _ => Type::Enum(name.to_owned()),
    };
    Ok(ty)
}

fn is_permission_case(name: &str) -> bool {
    matches!(
        name,
        "Camera"
            | "Microphone"
            | "Photos"
            | "Location"
            | "Notifications"
            | "Contacts"
            | "Calendar"
            | "Bluetooth"
            | "Motion"
    )
}

fn is_permission_status_case(name: &str) -> bool {
    matches!(
        name,
        "granted"
            | "limited"
            | "provisional"
            | "denied"
            | "permanentlyDenied"
            | "restricted"
            | "notDetermined"
    )
}

fn validate_number(raw: &str, ty: NumericType, span: Span) -> Result<(), CompileError> {
    let fits = match ty {
        NumericType::Int8 => integer_fits(raw, i8::MIN as i128, i8::MAX as i128),
        NumericType::Int16 => integer_fits(raw, i16::MIN as i128, i16::MAX as i128),
        NumericType::Int32 => integer_fits(raw, i32::MIN as i128, i32::MAX as i128),
        NumericType::Int64 => integer_fits(raw, i64::MIN as i128, i64::MAX as i128),
        NumericType::UInt8 => integer_fits(raw, 0, u8::MAX as i128),
        NumericType::UInt16 => integer_fits(raw, 0, u16::MAX as i128),
        NumericType::UInt32 => integer_fits(raw, 0, u32::MAX as i128),
        NumericType::UInt64 => raw.parse::<u64>().is_ok() && !raw.contains('.'),
        NumericType::Float32 => raw.parse::<f32>().is_ok_and(f32::is_finite),
        NumericType::Float64 => raw.parse::<f64>().is_ok_and(f64::is_finite),
    };
    if fits {
        Ok(())
    } else {
        Err(CompileError::new(
            span,
            format!(
                "numeric literal `{raw}` is outside the range of {}",
                numeric_name(ty)
            ),
        ))
    }
}

fn integer_fits(raw: &str, min: i128, max: i128) -> bool {
    !raw.contains('.')
        && raw
            .parse::<i128>()
            .is_ok_and(|value| value >= min && value <= max)
}
fn expr_numeric_type(expr: &Expr) -> Option<NumericType> {
    match expr {
        Expr::Number { ty, .. }
        | Expr::Add(_, _, ty)
        | Expr::Arithmetic { ty, .. }
        | Expr::Negate { ty, .. } => Some(*ty),
        Expr::State(_, Type::Numeric(ty)) => Some(*ty),
        Expr::Coalesce(_, fallback) => expr_numeric_type(fallback),
        _ => lowered_type(expr).as_ref().and_then(as_numeric_type),
    }
}
fn require_expected(
    expected: Option<&Type>,
    actual: &Type,
    span: Span,
) -> Result<(), CompileError> {
    if let Some(expected) = expected
        && expected != actual
    {
        return Err(CompileError::new(
            span,
            type_mismatch_message(expected, actual),
        ));
    }
    Ok(())
}

fn type_mismatch_message(expected: &Type, actual: &Type) -> String {
    format!(
        "expected {}, found {}; change the expression or expected type so they match",
        type_name(expected),
        type_name(actual)
    )
}
/// The type of an already-lowered expression, when the IR node carries one.
///
/// Semantic lowering resolves a generic plugin call's type parameters at the
/// call site, so the lowered node knows more than the source-level inference
/// pass can: reading the type back from the node is how a surrounding
/// expression sees the concrete value type.
pub(super) fn lowered_type(expr: &Expr) -> Option<Type> {
    match expr {
        Expr::Call { return_type, .. }
        | Expr::NativeCall { return_type, .. }
        | Expr::TimeCall { return_type, .. }
        | Expr::PluginEnumOptionalConstructor { return_type, .. } => Some(return_type.clone()),
        Expr::NavigationPushForResult { result_type, .. } => {
            Some(Type::Optional(Box::new(result_type.clone())))
        }
        Expr::Await(value) | Expr::TryAwait(value) => lowered_type(value),
        Expr::Icon(_) | Expr::IconWith { .. } => Some(Type::Icon),
        Expr::State(_, ty) => Some(ty.clone()),
        Expr::ScreenWidth | Expr::ScreenHeight | Expr::SystemInset(_) => {
            Some(Type::Numeric(NumericType::Float64))
        }
        Expr::Null(ty) => Some(ty.clone()),
        Expr::Member { field_type, .. } => Some(field_type.clone()),
        Expr::Index { element_type, .. } => Some(element_type.clone()),
        Expr::Concat(_, _) => Some(Type::String),
        Expr::CollectionUtility {
            operation,
            element_type,
            ..
        } => Some(collection_utility_result_type(*operation, element_type)),
        Expr::Conditional { value_type, .. } => Some(value_type.clone()),
        _ => None,
    }
}

pub(super) fn type_name(ty: &Type) -> String {
    match ty {
        Type::Void => "Void".to_owned(),
        Type::String => "String".to_owned(),
        Type::Bytes => "Bytes".to_owned(),
        Type::Plugin { namespace, name } if namespace == "Regex" && name == "Regex" => {
            "Regex".to_owned()
        }
        Type::Plugin { namespace, name } if namespace == "Regex" && name == "RegexMatch" => {
            "RegexMatch".to_owned()
        }
        Type::Plugin { namespace, name } if namespace == "Regex" && name == "Range" => {
            "Range".to_owned()
        }
        Type::Bool => "Bool".to_owned(),
        Type::Numeric(num) => numeric_name(*num).to_owned(),
        Type::Array(element) => format!("Array<{}>", type_name(element)),
        Type::Set(element) => format!("Set<{}>", type_name(element)),
        Type::Map(key, value) => format!("Map<{}, {}>", type_name(key), type_name(value)),
        Type::Pair(first, second) => {
            format!("Pair<{}, {}>", type_name(first), type_name(second))
        }
        Type::Triple(first, second, third) => format!(
            "Triple<{}, {}, {}>",
            type_name(first),
            type_name(second),
            type_name(third)
        ),
        Type::Enum(name) => name.clone(),
        Type::Plugin { namespace, name } => format!("{namespace}.{name}"),
        Type::TypeParam(name) => name.clone(),
        Type::NetworkResponse => "NetworkResponse".to_owned(),
        Type::TaskHandle => "TaskHandle".to_owned(),
        Type::Icon => "Icon".to_owned(),
        Type::Struct { name, .. } => name.clone(),
        Type::Class { name, .. } => name.clone(),
        Type::Result(value, error) => {
            format!("Result<{}, {}>", type_name(value), type_name(error))
        }
        Type::Optional(inner) => format!("{}?", type_name(inner)),
        Type::Signal(inner) => format!("Signal<{}>", type_name(inner)),
        Type::ComponentRef { namespace, name } => {
            format!("ComponentRef<{namespace}.{name}>")
        }
        Type::ComponentRefError(failure) => {
            format!("ComponentRefError<{}>", type_name(failure))
        }
    }
}
fn numeric_name(ty: NumericType) -> &'static str {
    match ty {
        NumericType::Int8 => "Int8",
        NumericType::Int16 => "Int16",
        NumericType::Int32 => "Int32",
        NumericType::Int64 => "Int64",
        NumericType::UInt8 => "UInt8",
        NumericType::UInt16 => "UInt16",
        NumericType::UInt32 => "UInt32",
        NumericType::UInt64 => "UInt64",
        NumericType::Float32 => "Float32",
        NumericType::Float64 => "Float64",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};

    use nexa_diagnostics::Span;
    use nexa_ir::{Expr, NumericType, Type};
    use nexa_syntax::ast;

    use super::{
        CallArguments, FunctionSignature, FunctionSignatures, collect_plugin_signatures,
        lower_expr, lower_plugin_call, lower_plugin_method_call, member_field_type_with_plugins,
    };
    use crate::semantic::context::ExprContext;

    fn throwing_signature(receiver: Option<Type>) -> FunctionSignature {
        FunctionSignature {
            type_parameters: Vec::new(),
            parameters: Vec::new(),
            return_type: Type::Void,
            is_async: true,
            is_throwing: true,
            receiver,
            is_constructor: false,
            is_mutable_property: false,
            error_handling_allowed: false,
            error_type: None,
        }
    }

    fn plugin_decl(idl: nexa_plugin_idl::PluginIdl) -> ast::PluginDecl {
        ast::PluginDecl {
            path: "sensors".to_owned(),
            package_id: None,
            package_root: None,
            compiler_analyzer: Vec::new(),
            namespace: "Sensors".to_owned(),
            span: Span::default(),
            idl: Some(idl),
            pure: false,
            assets_path: None,
            ios_sources: Vec::new(),
            ios_extension_sources: Vec::new(),
            ios_objective_cpp_sources: Vec::new(),
            android_sources: Vec::new(),
            android_cpp_sources: Vec::new(),
            android_cpp_cmake: None,
            android_jni_initialize: None,
            ios_app_resources_from: Vec::new(),
            android_app_resources_from: Vec::new(),
            cpp_sources: Vec::new(),
            cpp_headers: Vec::new(),
            cpp_standard: None,
            ios_min_version: None,
            android_min_sdk: None,
            ios_frameworks: Vec::new(),
            ios_xcframeworks: Vec::new(),
            ios_resources: Vec::new(),
            ios_privacy_manifest: None,
            swift_packages: Vec::new(),
            maven_dependencies: Vec::new(),
            android_aars: Vec::new(),
            android_resources: Vec::new(),
            android_proguard_rules: Vec::new(),
            android_maven_repositories: Vec::new(),
            ios_usage_descriptions: Vec::new(),
            ios_entitlements: Vec::new(),
            ios_application_delegate: None,
            ios_background_modes: Vec::new(),
            ios_linker_flags: Vec::new(),
            android_permissions: Vec::new(),
            android_optional_native_libraries: Vec::new(),
            android_application_metadata: Vec::new(),
            android_firebase_messaging_service: None,
            android_picture_in_picture: false,
            android_media_playback_service: None,
            requires_network: false,
        }
    }

    #[test]
    fn exposes_plugin_value_struct_fields_to_member_access() {
        let idl = nexa_plugin_idl::parse(
            "struct MotionReading { x: Float64 } native class Sensors { init() fn dispose() event sample(reading: MotionReading) }",
        )
        .expect("plugin IDL is valid");
        let functions =
            collect_plugin_signatures(&[plugin_decl(idl)]).expect("plugin signatures are valid");
        let reading_type = Type::Plugin {
            namespace: "Sensors".to_owned(),
            name: "MotionReading".to_owned(),
        };

        assert_eq!(
            member_field_type_with_plugins(&reading_type, "x", &functions),
            Some(Type::Numeric(NumericType::Float64))
        );
        assert_eq!(
            member_field_type_with_plugins(&reading_type, "missing", &functions),
            None
        );
    }

    #[test]
    fn rejects_throwing_service_calls_without_a_recovery_block() {
        let functions: FunctionSignatures =
            HashMap::from([("Camera.capture".to_owned(), throwing_signature(None))]);
        let symbols = HashMap::new();
        let context = ExprContext::new(&symbols, &functions, true);
        let error = lower_plugin_call(
            "Camera",
            "capture",
            CallArguments {
                type_arguments: &[],
                arguments: &[],
                named_arguments: &BTreeMap::new(),
                span: Span::default(),
                expected: None,
                ctx: &context,
                awaited: true,
            },
        )
        .expect_err("throwing service calls must require typed handling");
        assert!(error.to_string().contains("may throw"));
    }

    #[test]
    fn throwing_async_calls_keep_source_location_in_a_transparent_ir_wrapper() {
        let symbols = HashMap::new();
        let mut recovery_signature = throwing_signature(None);
        recovery_signature.error_handling_allowed = true;
        let functions = HashMap::from([("recovery".to_owned(), recovery_signature)]);
        let context = ExprContext::new(&symbols, &functions, true)
            .with_source_file(Some("screens/OrderDetail.nx"));
        let span = Span {
            start: 10,
            end: 25,
            line: 4,
            column: 9,
        };
        let source = ast::Expr::Await(
            Box::new(ast::Expr::QualifiedCall {
                namespace: "Network".to_owned(),
                name: "fetch".to_owned(),
                type_arguments: Vec::new(),
                arguments: Vec::new(),
                named_arguments: BTreeMap::from([(
                    "url".to_owned(),
                    ast::Expr::String("https://example.com".to_owned(), span),
                )]),
                span,
            }),
            span,
        );
        let expression = lower_expr(&source, None, &context).expect("Network.fetch lowers");
        let Expr::Located {
            source_file,
            source_span,
            expression,
        } = expression
        else {
            panic!("throwing expression carries source metadata");
        };
        assert_eq!(source_file, "screens/OrderDetail.nx");
        assert_eq!((source_span.line, source_span.column), (4, 9));
        assert!(matches!(*expression, Expr::TryAwait(_)));
    }

    #[test]
    fn rejects_throwing_native_class_methods_without_a_recovery_block() {
        let player_type = Type::Plugin {
            namespace: "Video".to_owned(),
            name: "VideoPlayer".to_owned(),
        };
        let symbols = HashMap::from([("player".to_owned(), (player_type.clone(), false))]);
        let functions = HashMap::from([(
            "VideoPlayer.prepare".to_owned(),
            throwing_signature(Some(player_type)),
        )]);
        let context = ExprContext::new(&symbols, &functions, true);
        let error = lower_plugin_method_call(
            &ast::Expr::Name("player".to_owned(), Span::default()),
            "prepare",
            CallArguments {
                type_arguments: &[],
                arguments: &[],
                named_arguments: &BTreeMap::new(),
                span: Span::default(),
                expected: None,
                ctx: &context,
                awaited: true,
            },
        )
        .expect_err("throwing object methods must require typed handling");
        assert!(error.to_string().contains("may throw"));
    }

    #[test]
    fn requires_native_class_disposal_to_be_synchronous_void_and_parameterless() {
        let idl = nexa_plugin_idl::parse("native class VideoPlayer { async fn dispose() }")
            .expect("IDL syntax is valid even when disposal semantics are not");
        let plugin = plugin_decl(idl);

        let error = match collect_plugin_signatures(&[plugin]) {
            Ok(_) => panic!("async disposal cannot provide deterministic cleanup"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("must be synchronous"));
    }

    #[test]
    fn generic_core_apis_lower_from_catalog_arguments_and_effect_metadata() {
        let api_names = [
            "Path.documents",
            "Path.caches",
            "Path.temporary",
            "Path.appSupport",
            "Keyboard.dismiss",
            "Screen.lockOrientation",
            "AppIcon.set",
            "Number.formatCurrency",
            "Locale.currentLanguageCode",
            "Locale.setLanguageOverride",
            "Locale.preferredLanguageCodes",
            "Crypto.sha1",
            "Crypto.sha256",
            "Crypto.sha512",
            "Crypto.hmacSha256",
            "Crypto.randomBytes",
            "SecureStorage.get",
            "SecureStorage.set",
            "SecureStorage.delete",
            "SecureStorage.clear",
            "Storage.getString",
            "Storage.setString",
            "Storage.getBool",
            "Storage.setBool",
            "Storage.getInt64",
            "Storage.setInt64",
            "Storage.getFloat64",
            "Storage.setFloat64",
            "Storage.delete",
            "Storage.clear",
            "Clipboard.setText",
            "Clipboard.getText",
            "Clipboard.hasText",
            "Haptics.impact",
            "Haptics.notification",
            "Haptics.selection",
            "Regex.isMatch",
            "Regex.matches",
            "Regex.replace",
        ];

        for api_name in api_names {
            let api = crate::semantic::core_api::lookup(api_name)
                .unwrap_or_else(|| panic!("{api_name} should exist in the core API catalog"));
            let lowered = api
                .arguments
                .iter()
                .map(|argument| (argument.name.to_owned(), Expr::String("value".to_owned())))
                .collect();

            let expression = super::native_plan(api, lowered, Span::default())
                .unwrap_or_else(|error| panic!("{api_name} should lower: {error}"));
            let Expr::NativeCall {
                namespace,
                name,
                arguments,
                return_type,
                is_async,
                is_throwing,
                ..
            } = expression
            else {
                panic!("{api_name} should use the generic native-call IR variant");
            };
            let (expected_namespace, expected_name) = api_name
                .split_once('.')
                .expect("core API names should be qualified");

            assert_eq!(namespace, expected_namespace, "{api_name} namespace");
            assert_eq!(name, expected_name, "{api_name} name");
            assert_eq!(return_type, api.result.to_ir(), "{api_name} result type");
            assert_eq!(is_async, api.asynchronous, "{api_name} async metadata");
            assert_eq!(is_throwing, api.throwing, "{api_name} error metadata");
            assert_eq!(
                arguments
                    .iter()
                    .map(|(name, _)| name.as_str())
                    .collect::<Vec<_>>(),
                api.arguments
                    .iter()
                    .map(|argument| argument.name)
                    .collect::<Vec<_>>(),
                "{api_name} argument order"
            );
        }
    }
}
