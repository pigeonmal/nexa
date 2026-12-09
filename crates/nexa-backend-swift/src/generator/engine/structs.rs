use crate::generator::engine::types::swift_type;
use nexa_codegen::SourceWriter;
use nexa_ir::{Module, StructDecl};

pub(crate) fn render(module: &Module, out: &mut SourceWriter) {
    for declaration in &module.structs {
        render_struct(declaration, out);
    }
    if !module.structs.is_empty() {
        out.push('\n');
    }
}

fn render_struct(declaration: &StructDecl, out: &mut SourceWriter) {
    let native_name = nexa_codegen::names::struct_name(&declaration.name);
    let hashable = declaration
        .fields
        .iter()
        .all(|field| is_swift_hashable(&field.ty));
    let equatable = declaration
        .fields
        .iter()
        .all(|field| is_swift_equatable(&field.ty));
    let conformances = match (equatable, hashable) {
        (true, true) => "Equatable, Hashable, Sendable",
        (true, false) => "Equatable, Sendable",
        (false, _) => "Sendable",
    };
    out.push_str(&format!("struct {native_name}: {conformances} {{\n"));
    for field in &declaration.fields {
        out.push_str("    ");
        out.push_str(&format!(
            "let {}: {}\n",
            nexa_codegen::names::struct_field_name(&field.name),
            swift_type(&field.ty)
        ));
    }
    out.push_str("}\n\n");
}

fn is_swift_hashable(ty: &nexa_ir::Type) -> bool {
    match ty {
        nexa_ir::Type::String
        | nexa_ir::Type::Bytes
        | nexa_ir::Type::Bool
        | nexa_ir::Type::Numeric(_)
        | nexa_ir::Type::Enum(_)
        | nexa_ir::Type::Icon => true,
        nexa_ir::Type::Optional(inner)
        | nexa_ir::Type::Array(inner)
        | nexa_ir::Type::Set(inner) => is_swift_hashable(inner),
        nexa_ir::Type::Map(key, value) => is_swift_hashable(key) && is_swift_hashable(value),
        nexa_ir::Type::Struct { fields, .. } => fields
            .iter()
            .all(|(_, field_ty)| is_swift_hashable(field_ty)),
        _ => false,
    }
}

fn is_swift_equatable(ty: &nexa_ir::Type) -> bool {
    match ty {
        nexa_ir::Type::String
        | nexa_ir::Type::Bytes
        | nexa_ir::Type::Bool
        | nexa_ir::Type::Numeric(_)
        | nexa_ir::Type::Enum(_)
        | nexa_ir::Type::Icon => true,
        nexa_ir::Type::Optional(inner) | nexa_ir::Type::Array(inner) => {
            is_swift_equatable(inner)
        }
        nexa_ir::Type::Set(inner) => is_swift_hashable(inner),
        nexa_ir::Type::Map(key, value) => {
            is_swift_hashable(key) && is_swift_equatable(value)
        }
        nexa_ir::Type::Pair(first, second) => {
            is_swift_equatable(first) && is_swift_equatable(second)
        }
        nexa_ir::Type::Triple(first, second, third) => {
            is_swift_equatable(first)
                && is_swift_equatable(second)
                && is_swift_equatable(third)
        }
        nexa_ir::Type::Result(success, failure) => {
            is_swift_equatable(success) && is_swift_equatable(failure)
        }
        nexa_ir::Type::Struct { fields, .. } => fields
            .iter()
            .all(|(_, field_ty)| is_swift_equatable(field_ty)),
        _ => false,
    }
}
