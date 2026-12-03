//! Generic plugin methods: binding a value type per call site.
//!
//! A plugin method may declare value type parameters. Every call site has to
//! bind all of them, and the bound type decides which generated value codec
//! the call carries, so these tests pin the binding, the substitution, and the
//! diagnostics for the ways a binding can go wrong.

use std::fs;

use nexa_ir::{Expr, PluginCodec, Type};
use nexa_testkit::TestProject;

use nexa_compiler::{Target, compile_file_with_warnings_for_target};

/// Writes a plugin with `contract` plus an app with `body` and compiles it for
/// every target.
fn compile_with_plugin(name: &str, contract: &str, body: &str) -> Result<nexa_ir::Module, String> {
    compile_with_plugin_for_target(name, contract, body, Target::Swift)
}

fn compile_with_plugin_for_target(
    name: &str,
    contract: &str,
    body: &str,
    target: Target,
) -> Result<nexa_ir::Module, String> {
    let project = TestProject::new(name);
    let plugin = project.join("store");
    fs::create_dir_all(&plugin).expect("plugin directory should be created");
    fs::write(
        plugin.join("plugin.config.nx"),
        "plugin { schema: 2 id: \"dev.test.store\" version: \"1.0.0\" sources { native: \"native.nxid\" } }\n",
    )
    .expect("plugin manifest should be written");
    fs::write(plugin.join("native.nxid"), contract).expect("plugin contract should be written");
    let entry = project.join("App.nx");
    fs::write(&entry, body).expect("app source should be written");
    compile_file_with_warnings_for_target(&entry, target)
        .map(|compiled| compiled.module)
        .map_err(|error| error.to_string())
}

/// A contract with the generic method shapes a storage plugin needs.
fn storage_contract() -> String {
    "native class Store {\n\
       init(id: String)\n\
       fn setObject<T>(key: String, value: T) -> Bool\n\
       fn getObject<T>(key: String) -> T?\n\
       fn getString(key: String) -> String?\n\
       fn setMap<K, V>(key: String, values: Map<K, V>) -> Bool\n\
       fn getMap<K, V>(key: String) -> Map<K, V>?\n\
       fn dispose()\n\
     }\n"
    .to_owned()
}

#[test]
fn plugin_methods_accept_positional_named_and_mixed_arguments() {
    let contract = r#"
native class Store {
    init(id: String)
    fn writeValue(key: String, value: String) -> Bool
    fn dispose()
}
"#;
    let source = r#"
plugin "store" as Store
app Demo {
    let store = Store.Store("id")
    state positional: Bool = store.writeValue("theme", value: "dark")
    state named: Bool = store.writeValue(key: "name", value: "Ada")
    body {
        Text(positional)
        Text(named)
    }
}
"#;
    let module = compile_with_plugin("nexa-plugin-named-arguments", contract, source)
        .expect("plugin methods should accept positional and named parameters");

    let calls = module
        .states
        .iter()
        .filter_map(|state| match &state.initial {
            Expr::NativeCall {
                name,
                arguments,
                source_span: Some(span),
                ..
            } if name == "writeValue" => Some((arguments, *span)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0[0].0, "key");
    assert_eq!(calls[0].0[1].0, "value");
    assert_eq!(calls[1].0[0].0, "key");
    assert_eq!(calls[1].0[1].0, "value");
    for (_, span) in calls {
        let source_call = source
            .get(span.start..span.end)
            .expect("plugin call span should point into the source file");
        assert!(source_call.contains("writeValue"));
    }
}

#[test]
fn explicit_generic_struct_type_agrees_with_the_contextual_result_type() {
    let contract = r#"
native class Store {
    init(id: String)
    fn getList<T>(key: String) -> Array<T>?
    fn dispose()
}
"#;
    let module = compile_with_plugin(
        "nexa-plugin-explicit-generic-context",
        contract,
        r#"
plugin "store" as Store
struct Chapter { title: String, seconds: Int64 }
app Demo {
    let store = Store.Store("id")
    state chapters: Array<Chapter> = []
    body {
        Button("Load chapters") {
            chapters = store.getList<Chapter>("chapters") ?? []
        }
    }
}
"#,
    )
    .expect("an explicit generic type should agree with the assignment context");

    assert!(module.states.iter().any(|state| state.name == "chapters"));
}

#[test]
fn borrowed_plugin_buffer_parameter_accepts_owned_nexa_bytes_on_both_targets() {
    let module = compile_with_plugin_for_target(
        "nexa-plugin-buffer-view",
        "service Decoder { fn checksum(frame: BufferView) -> Int32 }",
        r#"
plugin "store" as Decoder
app Demo {
    let frame: Bytes = Bytes.fromArray([1, 2, 3, 4])
    state checksum: Int32 = Decoder.checksum(frame)
    body { Text(checksum) }
}
"#,
        Target::Swift,
    )
    .expect("BufferView should accept the owned Nexa Bytes value");

    let (name, arguments) = module
        .states
        .iter()
        .find_map(|state| match &state.initial {
            Expr::NativeCall {
                name, arguments, ..
            } if name == "checksum" => Some((name, arguments)),
            _ => None,
        })
        .expect("service call should lower into typed native IR");
    assert_eq!(name, "checksum");
    assert_eq!(arguments[0].0, "frame");

    for target in [Target::Swift, Target::Kotlin] {
        compile_with_plugin_for_target(
            &format!("nexa-plugin-buffer-view-{target:?}"),
            "service Decoder { fn checksum(frame: BufferView) -> Int32 }",
            r#"
plugin "store" as Decoder
app Demo {
    let frame: Bytes = Bytes.fromArray([1, 2, 3, 4])
    state checksum: Int32 = Decoder.checksum(frame)
    body { Text(checksum) }
}
"#,
            target,
        )
        .expect("borrowed plugin input should type-check on both native targets");
    }
}

/// Every `NativeCall` in the module, so a test can assert on the codec each
/// call carries.
fn native_calls(module: &nexa_ir::Module) -> Vec<(String, Vec<PluginCodec>)> {
    let mut calls = Vec::new();
    let mut visit = |expr: &Expr| {
        if let Expr::NativeCall { name, codecs, .. } = expr {
            calls.push((name.clone(), codecs.clone()));
        }
    };
    let mut noop = |_: &nexa_ir::Node| {};
    for node in &module.body {
        walk(module, std::slice::from_ref(node), &mut noop, &mut visit);
    }
    for screen in &module.screens {
        walk(module, &screen.body, &mut noop, &mut visit);
    }
    for component in &module.components {
        walk(module, &component.body, &mut noop, &mut visit);
    }
    calls
}

fn walk(
    _module: &nexa_ir::Module,
    nodes: &[nexa_ir::Node],
    visit_node: &mut impl FnMut(&nexa_ir::Node),
    visit_expr: &mut impl FnMut(&Expr),
) {
    nexa_ir::walk::walk_ir(nodes, visit_node, visit_expr);
}

fn struct_body(action: &str) -> String {
    format!(
        "plugin \"store\" as Store\n\
         struct Options {{\n    autoplay: Bool,\n    volume: Float64,\n    tags: Array<String>,\n}}\n\
         app Demo {{\n    let store = Store.Store(\"id\")\n    state saved: Options? = null\n    body {{ Button(\"Save\") {{ {action} }} }}\n}}\n"
    )
}

#[test]
fn plugin_value_structs_have_typed_positional_constructors_on_both_targets() {
    let contract = r#"
struct Entry {
    id: Int64
    title: String
}

native class Store {
    init(id: String)
    fn save(entry: Entry) -> Bool
    fn dispose()
}
"#;
    let body = r#"
plugin "store" as Store
app Demo {
    let store = Store.Store("id")
    body { Button("Save") { store.save(Store.Entry(42, "note")) } }
}
"#;

    for (target, target_name) in [(Target::Swift, "Swift"), (Target::Kotlin, "Kotlin")] {
        let module = compile_with_plugin_for_target(
            &format!("nexa-plugin-struct-constructor-{target_name}"),
            contract,
            body,
            target,
        )
        .unwrap_or_else(|error| {
            panic!("{target_name} should compile the plugin value constructor: {error}")
        });

        let mut constructors = Vec::new();
        let mut visit_expr = |expr: &Expr| {
            if let Expr::Call {
                name,
                return_type,
                is_constructor: true,
                ..
            } = expr
            {
                constructors.push((name.clone(), return_type.clone()));
            }
        };
        let mut visit_node = |_: &nexa_ir::Node| {};
        for node in &module.body {
            walk(
                &module,
                std::slice::from_ref(node),
                &mut visit_node,
                &mut visit_expr,
            );
        }

        assert!(
            constructors.iter().any(|(name, ty)| {
                name == "Entry"
                    && matches!(ty, Type::Plugin { namespace, name }
                        if namespace == "Store" && name == "Entry")
            }),
            "{target_name} should lower Store.Entry directly as an Entry constructor: {constructors:?}"
        );
    }
}

#[test]
fn plugin_enum_values_support_equality_on_both_targets() {
    let contract = r#"
enum State {
    idle
    ready
}

native class Store {
    init(id: String)
    fn dispose()
}
"#;
    let body = r#"
plugin "store" as Store
app Demo {
    state current = Store.State.idle
    body {
        Button("Check") {
            if current == Store.State.ready { current = Store.State.idle }
        }
    }
}
"#;

    for (target, target_name) in [(Target::Swift, "Swift"), (Target::Kotlin, "Kotlin")] {
        compile_with_plugin_for_target(
            &format!("nexa-plugin-enum-equality-{target_name}"),
            contract,
            body,
            target,
        )
        .unwrap_or_else(|error| panic!("{target_name} should compare plugin enum values: {error}"));
    }
}

#[test]
fn a_setter_binds_its_value_type_from_the_argument() {
    let module = compile_with_plugin(
        "nexa-generic-setter",
        &storage_contract(),
        &struct_body("store.setObject(\"options\", Options(true, 0.5, [\"a\"]))"),
    )
    .expect("an app struct should bind as a value type");

    let calls = native_calls(&module);
    let codec = calls
        .iter()
        .find(|(name, _)| name == "setObject")
        .and_then(|(_, codecs)| codecs.first())
        .expect("the setter should carry one value codec");
    assert!(!codec.decodes, "a setter encodes its value");
    assert!(
        matches!(&codec.ty, Type::Struct { name, .. } if name == "Options"),
        "the codec should carry the bound struct type, found {:?}",
        codec.ty
    );
}

#[test]
fn a_getter_binds_its_value_type_from_the_binding() {
    let module = compile_with_plugin(
        "nexa-generic-getter-inferred",
        &storage_contract(),
        &struct_body("saved = store.getObject(\"options\")"),
    )
    .expect("an optional binding should bind the getter's value type");

    let calls = native_calls(&module);
    let codec = calls
        .iter()
        .find(|(name, _)| name == "getObject")
        .and_then(|(_, codecs)| codecs.first())
        .expect("the getter should carry one value codec");
    assert!(codec.decodes, "a getter decodes its value");
    assert!(
        matches!(&codec.ty, Type::Struct { name, .. } if name == "Options"),
        "the codec should carry the bound struct type, found {:?}",
        codec.ty
    );
}

#[test]
fn an_explicit_type_argument_binds_a_getter() {
    let module = compile_with_plugin(
        "nexa-generic-getter-explicit",
        &storage_contract(),
        "plugin \"store\" as Store\n\
         struct Options {\n    autoplay: Bool,\n    volume: Float64,\n    tags: Array<String>,\n}\n\
         app Demo {\n    let store = Store.Store(\"id\")\n    state saved: Options? = null\n    state volume: Float64 = 0\n\
         body { Button(\"Save\") { volume = store.getObject<Float64>(\"volume\") ?? 0\n saved = store.getObject(\"options\") } }\n}\n",
    )
    .expect("an explicit type argument should bind a getter");

    let codecs = native_calls(&module)
        .into_iter()
        .filter(|(name, _)| name == "getObject")
        .flat_map(|(_, codecs)| codecs)
        .collect::<Vec<_>>();
    assert_eq!(codecs.len(), 2, "both reads should carry a codec");
    assert!(
        codecs
            .iter()
            .any(|codec| matches!(&codec.ty, Type::Numeric(_))),
        "the explicit argument should bind Float64, found {:?}",
        codecs.iter().map(|codec| &codec.ty).collect::<Vec<_>>()
    );
}

#[test]
fn a_struct_constrained_getter_rejects_primitive_values() {
    let contract = storage_contract().replace("getObject<T>", "getObject<T: Struct>");
    let error = compile_with_plugin(
        "nexa-generic-struct-only-getter",
        &contract,
        "plugin \"store\" as Store\n\
         app Demo {\n    let store = Store.Store(\"id\")\n    state volume: Float64 = 0\n\
         body { Button(\"Read\") { volume = store.getObject<Float64>(\"volume\") ?? 0 } }\n}\n",
    )
    .expect_err("a struct-constrained getter must reject a primitive type");
    assert!(
        error.contains("requires `T` to be an app struct"),
        "{error}"
    );
}

#[test]
fn a_map_binds_both_of_its_type_parameters() {
    let module = compile_with_plugin(
        "nexa-generic-map",
        &storage_contract(),
        "plugin \"store\" as Store\n\
         app Demo {\n    let store = Store.Store(\"id\")\n    state scores: Map<String, Int32> = [\"a\": 1]\n    body { Button(\"Save\") { store.setMap(\"scores\", scores) } }\n}\n",
    )
    .expect("a map state should bind as a value type");

    let codec = native_calls(&module)
        .into_iter()
        .find(|(name, _)| name == "setMap")
        .and_then(|(_, codecs)| codecs.into_iter().next())
        .expect("a map setter should carry one codec for the whole map");
    assert!(
        matches!(&codec.ty, Type::Map(key, value)
            if matches!(key.as_ref(), Type::String)
                && matches!(value.as_ref(), Type::Numeric(_))),
        "the codec should carry the bound map type, found {:?}",
        codec.ty
    );
}

#[test]
fn pair_and_triple_values_bind_generic_plugin_methods() {
    let module = compile_with_plugin(
        "nexa-generic-tuples",
        &storage_contract(),
        "plugin \"store\" as Store\n\
         app Demo {\n    let store = Store.Store(\"id\")\n\
             state pair: Pair<String, Int32> = Pair(\"key\", 7)\n\
             state triple: Triple<String, Int32, Bool> = Triple(\"key\", 7, true)\n\
             body { Button(\"Save\") { store.setObject(\"pair\", pair)\n store.setObject(\"triple\", triple) } }\n}\n",
    )
    .expect("pair and triple values should have generic plugin codecs");

    let codecs = native_calls(&module)
        .into_iter()
        .filter(|(name, _)| name == "setObject")
        .flat_map(|(_, codecs)| codecs.into_iter())
        .map(|codec| codec.ty)
        .collect::<Vec<_>>();
    assert!(
        codecs.iter().any(|ty| matches!(ty, Type::Pair(_, _))),
        "the generic pair call should carry a Pair codec: {codecs:?}"
    );
    assert!(
        codecs.iter().any(|ty| matches!(ty, Type::Triple(_, _, _))),
        "the generic triple call should carry a Triple codec: {codecs:?}"
    );
}

#[test]
fn an_unbound_value_type_is_reported_with_its_binding_syntax() {
    let error = compile_with_plugin(
        "nexa-generic-unbound",
        &storage_contract(),
        "plugin \"store\" as Store\n\
         app Demo {\n    let store = Store.Store(\"id\")\n    state volume: Float64 = 0\n    body { Button(\"Read\") { store.getObject(\"volume\") } }\n}\n",
    )
    .expect_err("a read with no expected type and no explicit argument cannot bind");
    assert!(
        error.contains("cannot infer value type `T`"),
        "unexpected diagnostic: {error}"
    );
    assert!(
        error.contains("getObject<T>"),
        "the diagnostic should show how to bind it: {error}"
    );
}

#[test]
fn a_wrong_type_argument_count_is_reported() {
    let error = compile_with_plugin(
        "nexa-generic-arity",
        &storage_contract(),
        "plugin \"store\" as Store\n\
         app Demo {\n    let store = Store.Store(\"id\")\n    state volume: Float64 = 0\n    body { Button(\"Read\") { volume = store.getObject<String, Int32>(\"volume\") ?? 0 } }\n}\n",
    )
    .expect_err("a method with one type parameter cannot take two");
    assert!(
        error.contains("expects 1 value type argument(s), found 2"),
        "unexpected diagnostic: {error}"
    );
}

#[test]
fn an_unknown_value_type_is_reported() {
    let error = compile_with_plugin(
        "nexa-generic-unknown",
        &storage_contract(),
        "plugin \"store\" as Store\n\
         app Demo {\n    let store = Store.Store(\"id\")\n    state volume: Float64 = 0\n    body { Button(\"Read\") { volume = store.getObject<Missing>(\"volume\") ?? 0 } }\n}\n",
    )
    .expect_err("a value type that is neither a struct nor an enum cannot be stored");
    assert!(
        error.contains("Missing"),
        "the diagnostic should name the unknown type: {error}"
    );
}

#[test]
fn a_result_with_an_enum_error_binds_generic_plugin_methods() {
    let module = compile_with_plugin(
        "nexa-generic-result",
        &storage_contract(),
        "plugin \"store\" as Store\n\
         app Demo {\n    enum StoreError { Missing }\n    let store = Store.Store(\"id\")\n    state saved: Result<Float64, StoreError> = Ok(1.0)\n    body { Button(\"Save\") { store.setObject(\"result\", saved)\n store.getObject<Result<Float64, StoreError>>(\"result\") } }\n}\n",
    )
    .expect("a Result with an enum failure should be a storable plugin value");

    let calls = native_calls(&module);
    assert!(
        calls.iter().any(|(name, codecs)| name == "setObject"
            && codecs
                .iter()
                .any(|codec| matches!(&codec.ty, Type::Result(_, _)) && !codec.decodes)),
        "the setter should carry a Result writer codec: {calls:?}"
    );
    assert!(
        calls.iter().any(|(name, codecs)| name == "getObject"
            && codecs
                .iter()
                .any(|codec| matches!(&codec.ty, Type::Result(_, _)) && codec.decodes)),
        "the getter should carry a Result reader codec: {calls:?}"
    );
}

#[test]
fn optional_generic_plugin_arguments_bind_writer_codecs() {
    let module = compile_with_plugin(
        "nexa-generic-optional-writer",
        &storage_contract(),
        "plugin \"store\" as Store\n\
         app Demo {\n    let store = Store.Store(\"id\")\n    state maybe: String? = null\n    state values: Array<String?> = [\"one\", null]\n    body { Button(\"Save\") { store.setObject<String?>(\"maybe\", maybe)\n store.setObject<Array<String?>>(\"values\", values) } }\n}\n",
    )
    .expect("optional generic values should be writable by a plugin codec");

    let codecs = native_calls(&module)
        .into_iter()
        .filter(|(name, _)| name == "setObject")
        .flat_map(|(_, codecs)| codecs)
        .collect::<Vec<_>>();
    assert!(
        codecs
            .iter()
            .any(|codec| matches!(&codec.ty, Type::Optional(inner) if matches!(inner.as_ref(), Type::String)) && !codec.decodes),
        "a nullable generic argument should carry an optional writer codec: {codecs:?}"
    );
    assert!(
        codecs.iter().any(|codec| matches!(
            &codec.ty,
            Type::Array(inner) if matches!(inner.as_ref(), Type::Optional(value) if matches!(value.as_ref(), Type::String))
        ) && !codec.decodes),
        "collections of nullable generic values should carry a writer codec: {codecs:?}"
    );
}

#[test]
fn a_string_getter_uses_its_typed_method_without_a_generic_codec() {
    let module = compile_with_plugin(
        "nexa-typed-string-reader",
        &storage_contract(),
        "plugin \"store\" as Store\n\
         app Demo {\n    let store = Store.Store(\"id\")\n    state value: String = \"missing\"\n    body {\n        Button(\"Read\") { value = store.getString(\"maybe\") ?? \"missing\" }\n        Text(value)\n    }\n}\n",
    )
    .expect("string reads should use the typed native method");

    let calls = native_calls(&module);
    let (_, codecs) = calls
        .iter()
        .find(|(name, _)| name == "getString")
        .expect("the app should call getString");
    assert!(
        codecs.is_empty(),
        "getString should not carry a generic codec"
    );
}

#[test]
fn optional_values_inside_compound_generic_reads_bind_read_codecs() {
    let module = compile_with_plugin(
        "nexa-generic-optional-compound-reader",
        &storage_contract(),
        "plugin \"store\" as Store\n\
         app Demo {\n    let store = Store.Store(\"id\")\n    state values: Array<String?> = [\"one\", null]\n    body { Button(\"Read\") { values = store.getObject<Array<String?>>(\"values\") ?? [] } }\n}\n",
    )
    .expect("nullable elements should be readable inside a non-null compound value");

    let calls = native_calls(&module);
    assert!(
        calls.iter().any(|(name, codecs)| {
            name == "getObject"
                && codecs.iter().any(|codec| {
                    codec.decodes
                        && matches!(
                            &codec.ty,
                            Type::Array(element)
                                if matches!(element.as_ref(), Type::Optional(value)
                                    if matches!(value.as_ref(), Type::String))
                        )
                })
        }),
        "the getter should carry a decoder for nullable compound elements: {calls:?}"
    );
}

#[test]
fn nullable_generic_plugin_read_arguments_are_rejected_explicitly() {
    let error = compile_with_plugin(
        "nexa-generic-nullable-reader",
        &storage_contract(),
        "plugin \"store\" as Store\n\
         app Demo {\n    let store = Store.Store(\"id\")\n    body { Button(\"Read\") { store.getObject<String?>(\"maybe\") } }\n}\n",
    )
    .expect_err("a nullable generic read type cannot distinguish null from decode failure");
    assert!(
        error.contains("must not be optional at the top level"),
        "unexpected diagnostic: {error}"
    );
}

#[test]
fn a_result_plugin_value_requires_an_enum_error_type() {
    let error = compile_with_plugin(
        "nexa-generic-result-error",
        &storage_contract(),
        "plugin \"store\" as Store\n\
         app Demo {\n    let store = Store.Store(\"id\")\n    body { Button(\"Read\") { store.getObject<Result<Float64, String>>(\"k\") } }\n}\n",
    )
    .expect_err("Swift Result failures must be enums that conform to Error");
    assert!(
        error.contains("must use an enum error type"),
        "unexpected diagnostic: {error}"
    );
}

#[test]
fn a_type_argument_on_a_plain_method_is_reported() {
    let error = compile_with_plugin(
        "nexa-generic-plain",
        "native class Store {\n    init(id: String)\n    fn setString(key: String, value: String) -> Bool\n    fn dispose()\n}\n",
        "plugin \"store\" as Store\n\
         app Demo {\n    let store = Store.Store(\"id\")\n    body { Button(\"Save\") { store.setString<Int32>(\"k\", \"v\") } }\n}\n",
    )
    .expect_err("a method without type parameters cannot take one");
    assert!(
        error.contains("does not declare value type parameters"),
        "unexpected diagnostic: {error}"
    );
}

#[test]
fn native_plugin_class_values_are_rejected_from_generic_codecs_on_both_targets() {
    let contract = r#"
native class Store {
    init(id: String)
    fn setObject<T>(key: String, value: T) -> Bool
    fn getObject<T>(key: String) -> T?
    fn dispose()
}
native class Handle {
    init(id: String)
    fn dispose()
}
"#;
    let cases = [
        (
            "direct native class writer",
            r#"
plugin "store" as Store
app Demo {
    let store = Store.Store("id")
    let handle = Store.Handle("one")
    body { Button("Save") { store.setObject("handle", handle) } }
}
"#,
            "must be a scalar",
        ),
        (
            "native class nested in a compound writer",
            r#"
plugin "store" as Store
app Demo {
    let store = Store.Store("id")
    let handles = [Store.Handle("one")]
    body { Button("Save") { store.setObject("handles", handles) } }
}
"#,
            "must be a scalar",
        ),
        (
            "direct native class reader",
            r#"
plugin "store" as Store
app Demo {
    let store = Store.Store("id")
    state handle = Store.Handle("initial")
    body { Button("Read") { handle = store.getObject("handle") ?? Store.Handle("fallback") } }
}
"#,
            "cannot infer value type",
        ),
        (
            "native class nested in a compound reader",
            r#"
plugin "store" as Store
app Demo {
    let store = Store.Store("id")
    state handles = [Store.Handle("initial")]
    body { Button("Read") { handles = store.getObject("handles") ?? [] } }
}
"#,
            "cannot infer value type",
        ),
    ];

    for (case_name, body, expected_diagnostic) in cases {
        for (target, target_name) in [(Target::Swift, "Swift"), (Target::Kotlin, "Kotlin")] {
            let error = compile_with_plugin_for_target(
                &format!("nexa-generic-plugin-class-{target_name}-{case_name}"),
                contract,
                body,
                target,
            )
            .expect_err("native plugin objects do not have generic value codecs");
            assert!(
                error.contains(expected_diagnostic),
                "{target_name} should reject {case_name} during compilation, found: {error}"
            );
            if expected_diagnostic == "must be a scalar" {
                assert!(
                    error.contains("Handle"),
                    "{target_name} should identify the unsupported plugin class, found: {error}"
                );
            }
        }
    }
}

#[test]
fn class_field_initializers_support_generic_plugin_calls_and_app_signal_storage() {
    let contract = r#"
native class Database {
    init(path: String)
    fn observeQuery<T: Row>(sql: String) -> Signal<Array<T>>
    fn dispose()
}
"#;
    let body = r#"
plugin "store" as Store

struct Note {
    id: Int64,
    title: String,
}

class NoteStore(val db: Store.Database) {
    let notes = db.observeQuery<Note>("SELECT id, title FROM notes")
}

app Demo {
    let store = NoteStore(db: Store.Database(":memory:"))
    state notes: Signal<Array<Note>> = store.notes

    body {
        FastList(notes.value, key: .id) { note, index in
            Text(note.title)
        }
    }
}
"#;

    for (target, target_name) in [(Target::Swift, "Swift"), (Target::Kotlin, "Kotlin")] {
        let module = compile_with_plugin_for_target(
            &format!("nexa-class-generic-query-{target_name}"),
            contract,
            body,
            target,
        )
        .expect("class property generic calls and signal states should compile");

        let store_state = module
            .states
            .iter()
            .find(|state| state.name == "store")
            .expect("app should declare `store` state");
        assert!(
            store_state.is_native_class_instance_binding(),
            "{target_name} should treat user class constructor as a native class instance binding"
        );
        let Type::Class { name, fields, .. } = &store_state.ty else {
            panic!("store state should have Class type");
        };
        assert_eq!(name, "NoteStore");
        let notes_field = fields
            .iter()
            .find(|(field_name, _)| field_name == "notes")
            .expect("NoteStore should have a `notes` field");
        assert!(
            matches!(&notes_field.1, Type::Signal(inner) if matches!(inner.as_ref(), Type::Array(elem) if matches!(elem.as_ref(), Type::Struct { name, .. } if name == "Note"))),
            "{target_name} notes field should have type Signal<Array<Note>>, found: {:?}",
            notes_field.1
        );
    }
}
