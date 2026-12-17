use std::collections::{BTreeMap, BTreeSet};

use nexa_compiler::{
    compile, lower_portable_with_declarations, lower_portable_with_route_catalog_v1,
};
use nexa_program::{Constant, Declaration, TypeFingerprint};

#[test]
fn catalog_binds_source_parameter_order_and_lowered_edges_without_changing_program_bytes() {
    let module = compile(
        r#"app RouteCatalog {
            screen Home { NavigationLink(destination: Detail(7, "Ada")) { Text("Open") } }
            screen Detail(orderId: Int32, owner: String) {
                Column { Text(orderId) Text(owner) }
            }
            NavigationStack(root: Home)
        }"#,
    )
    .expect("valid typed route source");
    let (compilation, catalog) =
        lower_portable_with_route_catalog_v1(&module, &BTreeMap::new(), &BTreeMap::new())
            .expect("catalog projection");
    let legacy = lower_portable_with_declarations(&module).expect("ordinary lowering");
    assert_eq!(
        compilation.program.encode().unwrap(),
        legacy.program.encode().unwrap()
    );
    assert_eq!(compilation.declarations, legacy.declarations);

    let catalog = catalog.expect("screen module has a route catalog");
    let root = catalog.screens.get(&catalog.root).expect("root metadata");
    assert_eq!(root.template, compilation.program.templates[0].id);
    assert!(root.parameters.is_empty());
    let (&detail, metadata) = catalog
        .screens
        .iter()
        .find(|(screen, _)| **screen != catalog.root)
        .unwrap();
    assert_eq!(
        compilation.declarations.get(&detail),
        Some(&Declaration::Template(metadata.template))
    );
    assert_eq!(
        catalog.allowed_edges,
        BTreeSet::from([(catalog.root, detail)])
    );

    let [order, owner] = metadata.parameters.as_slice() else {
        panic!("expected ordered route parameters")
    };
    for (parameter, initial) in [
        (order, Constant::I32(0)),
        (owner, Constant::String(String::new())),
    ] {
        let slot = compilation
            .program
            .state_schema
            .slots
            .iter()
            .find(|slot| slot.id == parameter.declaration)
            .unwrap();
        assert_eq!(parameter.owner.0, slot.declaration_owner);
        assert_eq!(
            parameter.fingerprint,
            TypeFingerprint(slot.type_fingerprint)
        );
        assert_eq!(
            compilation.program.types_and_constants.constants
                [slot.initializer_constant.unwrap() as usize],
            initial
        );
    }
}

#[test]
fn no_screen_module_uses_ordinary_lowering_without_route_metadata() {
    let module = compile(r#"app NoRoute { Text("Ready") }"#).expect("valid source");
    let (compiled, catalog) =
        lower_portable_with_route_catalog_v1(&module, &BTreeMap::new(), &BTreeMap::new())
            .expect("catalog projection");
    assert!(catalog.is_none());
    assert_eq!(compiled, lower_portable_with_declarations(&module).unwrap());
}
