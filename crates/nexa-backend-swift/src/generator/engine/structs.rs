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
    let conformances = if hashable {
        "Equatable, Hashable, Sendable"
    } else {
        "Equatable, Sendable"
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
