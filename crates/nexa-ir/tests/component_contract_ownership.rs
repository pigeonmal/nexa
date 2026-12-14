//! Drift gate between the public component catalog and typed IR contracts.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use nexa_ir::LayoutKind;
use nexa_ir::ui_semantics::{
    BUILTIN_COMPONENT_OWNERSHIP, BuiltinComponentLowering, BuiltinComponentOwnership,
    COMPONENT_CONTRACT_VERSION, ComponentAxisParameters, ComponentContract, ComponentLayout,
    ContractValueType, NodeKind, NodeRenderFamily, PropertyDefault, PropertyStability,
    PropertyValueType, builtin_property_contract, component_contract,
};
use nexa_syntax::catalog::{COMPONENT_SCHEMAS, COMPONENTS, ChildModel};

fn ownership_by_name() -> BTreeMap<&'static str, &'static BuiltinComponentOwnership> {
    let mut ownership = BTreeMap::new();
    for entry in BUILTIN_COMPONENT_OWNERSHIP {
        assert!(
            !entry.name.is_empty(),
            "component ownership has an empty name"
        );
        assert!(
            ownership.insert(entry.name, entry).is_none(),
            "public component `{}` is assigned more than once",
            entry.name
        );
    }
    ownership
}

fn assert_contract_metadata_is_populated(contract: ComponentContract, component: &str) {
    assert!(NodeKind::ALL.contains(&contract.kind));
    assert!(nexa_ir::ui_semantics::NodeRenderFamily::ALL.contains(&contract.family));
    assert!(
        !contract.arguments.is_empty()
            || !contract.child_slots.is_empty()
            || !contract.bindings.is_empty()
            || !contract.modifier_order.is_empty(),
        "{component} is assigned to {} without native contract metadata",
        contract.kind.wire_name()
    );

    let mut arguments = BTreeSet::new();
    for argument in contract.arguments {
        assert!(
            !argument.name.is_empty(),
            "{component} has an unnamed IR argument"
        );
        assert!(
            arguments.insert(argument.name),
            "{} has duplicate native argument `{}`",
            contract.kind.wire_name(),
            argument.name
        );
        assert!(PropertyValueType::ALL.contains(&argument.value_type));
        assert!(!argument.value_type.name().is_empty());
    }

    let mut child_slots = BTreeSet::new();
    for slot in contract.child_slots {
        assert!(
            !slot.name.is_empty(),
            "{component} has an unnamed child slot"
        );
        assert!(
            child_slots.insert(slot.name),
            "{} has duplicate child slot `{}`",
            contract.kind.wire_name(),
            slot.name
        );
    }

    let mut bindings = BTreeSet::new();
    for binding in contract.bindings {
        assert!(
            !binding.property.is_empty(),
            "{component} has an unnamed binding"
        );
        assert!(
            bindings.insert(binding.property),
            "{} has duplicate event binding `{}`",
            contract.kind.wire_name(),
            binding.property
        );
    }
}

fn assert_has_argument(contract: ComponentContract, name: &str, component: &str) {
    assert!(
        contract
            .arguments
            .iter()
            .any(|argument| argument.name == name),
        "{component} lowering requires `{}` contract metadata on {}",
        name,
        contract.kind.wire_name()
    );
}

fn assert_property_contract_is_complete(
    property: &nexa_ir::ui_semantics::BuiltinPropertyContract,
    component: &str,
    argument: &str,
) {
    assert_eq!(property.component, component);
    assert_eq!(property.name, argument);
    let support = property.support;
    assert!(
        support.swift_aot || support.kotlin_aot || support.ios_dev || support.android_dev,
        "{component}.{argument} has no declared backend/runtime support"
    );
    // Both are closed enums and the fields are non-optional. The exhaustive
    // matches make the metadata requirement explicit without pretending that
    // ArgSchema contains a source value type to compare against.
    let _expected_type = match property.expected_type {
        ContractValueType::Float32
        | ContractValueType::Float64
        | ContractValueType::Number
        | ContractValueType::Integer
        | ContractValueType::Int32
        | ContractValueType::Int64
        | ContractValueType::Bool
        | ContractValueType::String
        | ContractValueType::OptionalString
        | ContractValueType::DisplayValue
        | ContractValueType::Color
        | ContractValueType::Dimension
        | ContractValueType::EdgeInsets
        | ContractValueType::Shadow
        | ContractValueType::Glass
        | ContractValueType::Animation
        | ContractValueType::EnumOption
        | ContractValueType::Collection
        | ContractValueType::Icon
        | ContractValueType::ImageSource
        | ContractValueType::Ref
        | ContractValueType::Destination
        | ContractValueType::Detents
        | ContractValueType::Action
        | ContractValueType::TextStyle
        | ContractValueType::LocaleOrTimeZone
        | ContractValueType::Timestamp => property.expected_type,
    };
    let _stability = match property.stability {
        PropertyStability::StableValue
        | PropertyStability::MutableBinding
        | PropertyStability::OutputBinding
        | PropertyStability::Structural
        | PropertyStability::CompileTime => property.stability,
    };
}

fn assert_child_model_has_ir_owner(
    schema: &nexa_syntax::catalog::ComponentSchema,
    entry: &BuiltinComponentOwnership,
) {
    let contracts = entry
        .owners
        .iter()
        .map(|owner| component_contract(*owner))
        .collect::<Vec<_>>();
    let has_slot = |name: &str| {
        contracts
            .iter()
            .any(|contract| contract.child_slots.iter().any(|slot| slot.name == name))
    };
    let has_argument = |name: &str| {
        contracts.iter().any(|contract| {
            contract
                .arguments
                .iter()
                .any(|argument| argument.name == name)
        })
    };

    let is_owned = match schema.children {
        ChildModel::None => true,
        ChildModel::Nodes => {
            has_slot("children")
                || has_slot("content")
                || has_slot("header")
                || has_argument("actions")
                || has_argument("draws")
                || has_argument("tabs")
        }
        ChildModel::OptionalNodes => contracts
            .iter()
            .any(|contract| !contract.child_slots.is_empty()),
        ChildModel::OptionalActions | ChildModel::RequiredActions => has_argument("actions"),
        ChildModel::Tabs => has_slot("tabs") || has_slot("pages") || has_argument("tabs"),
        ChildModel::SplitPanes => has_slot("sidebar") && has_slot("detail"),
        ChildModel::ListRows => has_argument("plan"),
        ChildModel::ForEachRows => has_slot("children") || has_argument("children"),
    };

    assert!(
        is_owned,
        "{} child model {:?} has no corresponding IR child slot or typed payload",
        schema.name, schema.children
    );
}

#[test]
fn every_public_builtin_has_one_current_typed_ir_owner() {
    let ownership = ownership_by_name();
    let catalog_names = COMPONENTS
        .iter()
        .map(|component| component.name)
        .collect::<BTreeSet<_>>();
    let schema_names = COMPONENT_SCHEMAS
        .iter()
        .map(|schema| schema.name)
        .collect::<BTreeSet<_>>();

    assert_eq!(catalog_names, schema_names, "catalog and schemas drifted");
    assert_eq!(
        catalog_names.len(),
        COMPONENTS.len(),
        "public component catalog contains duplicate names"
    );
    assert_eq!(
        schema_names.len(),
        COMPONENT_SCHEMAS.len(),
        "component schema catalog contains duplicate names"
    );
    assert_eq!(
        ownership.keys().copied().collect::<BTreeSet<_>>(),
        catalog_names,
        "every public built-in must have exactly one IR ownership entry"
    );
    assert_eq!(BUILTIN_COMPONENT_OWNERSHIP.len(), catalog_names.len());

    let mut unrepresented_arguments = Vec::new();
    let mut property_type_comparison_gaps = 0usize;
    let mut normalized_requiredness_gaps = Vec::new();
    for schema in COMPONENT_SCHEMAS {
        assert!(
            !schema.doc.is_empty(),
            "{} has no schema documentation key",
            schema.name
        );
        assert!(
            !schema.features.is_empty(),
            "{} has no schema feature owner",
            schema.name
        );

        let entry = ownership[schema.name];
        assert!(
            !entry.owners.is_empty(),
            "{} has no IR contract owner",
            schema.name
        );
        let mut owners = HashSet::new();
        for owner in entry.owners {
            assert!(
                NodeKind::ALL.contains(owner),
                "{} has an unknown IR owner",
                schema.name
            );
            assert!(owners.insert(*owner), "{} repeats an IR owner", schema.name);
            let contract = component_contract(*owner);
            assert_eq!(
                contract.kind, *owner,
                "{} contract kind drifted",
                schema.name
            );
            for primitive in [contract.swift_primitive, contract.kotlin_primitive]
                .into_iter()
                .flatten()
            {
                assert!(
                    !primitive.is_empty(),
                    "{} declares an empty primitive name",
                    schema.name
                );
            }
            assert_contract_metadata_is_populated(contract, schema.name);
        }

        let mut argument_names = BTreeSet::new();
        for argument in schema.arguments {
            assert!(
                !argument.name.is_empty(),
                "{} has an unnamed schema argument",
                schema.name
            );
            assert!(
                argument_names.insert(argument.name),
                "{} repeats schema argument `{}`",
                schema.name,
                argument.name
            );
        }
        if !schema.arguments.is_empty() {
            assert!(
                entry
                    .owners
                    .iter()
                    .any(|owner| !component_contract(*owner).arguments.is_empty()),
                "{} has public arguments but none of its IR owners declares native argument metadata",
                schema.name
            );
        }
        for argument in schema.arguments {
            let native_arguments = entry
                .owners
                .iter()
                .flat_map(|owner| component_contract(*owner).arguments.iter())
                .filter(|native| native.name == argument.name)
                .collect::<Vec<_>>();
            let has_native_argument = !native_arguments.is_empty();
            let mut requiredness_discrepancies = Vec::new();
            if !native_arguments.is_empty() {
                for native in native_arguments {
                    let native_required = native.default == PropertyDefault::Required;
                    if native_required != argument.required {
                        requiredness_discrepancies.push(native.default);
                    }
                }
            }
            let property = builtin_property_contract(schema.name, argument.name);
            if let Some(property) = property {
                assert_property_contract_is_complete(property, schema.name, argument.name);
                property_type_comparison_gaps += 1;
            }
            if !requiredness_discrepancies.is_empty() {
                // These are optional source arguments that are normalized to
                // required typed IR fields by the compiler. ArgSchema does
                // not encode the literal default needed for an exact match.
                assert!(
                    !argument.required
                        && property.is_some()
                        && requiredness_discrepancies
                            .iter()
                            .all(|default| *default == PropertyDefault::Required),
                    "{}.{} has a requiredness mismatch without a typed normalized property contract",
                    schema.name,
                    argument.name
                );
                normalized_requiredness_gaps.push((schema.name, argument.name));
            }
            let typed_property = property.is_some();
            if !has_native_argument && !typed_property {
                unrepresented_arguments.push(format!("{}.{}", schema.name, argument.name));
            }
        }
        assert_child_model_has_ir_owner(schema, entry);

        match entry.lowering {
            BuiltinComponentLowering::IrNode => {
                assert_eq!(
                    entry.owners.len(),
                    1,
                    "{} must have one direct node owner",
                    schema.name
                );
                let expected_wire_name = {
                    let mut chars = schema.name.chars();
                    chars
                        .next()
                        .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                        .unwrap_or_default()
                };
                assert_eq!(
                    entry.owners[0].wire_name(),
                    expected_wire_name,
                    "{} direct owner does not match the IR wire tag",
                    schema.name
                );
            }
            BuiltinComponentLowering::LayoutVariant(layout_kind) => {
                assert_eq!(entry.owners, &[NodeKind::Layout]);
                assert_eq!(schema.children, ChildModel::Nodes);
                let contract = component_contract(NodeKind::Layout);
                assert_has_argument(contract, "kind", schema.name);
                assert_has_argument(contract, "gap", schema.name);
                assert_has_argument(contract, "style", schema.name);
                assert!(matches!(
                    (schema.name, layout_kind),
                    ("Column", LayoutKind::Column)
                        | ("Row", LayoutKind::Row)
                        | ("Stack", LayoutKind::Stack)
                ));
            }
            BuiltinComponentLowering::FormSection => {
                assert_eq!(entry.owners, &[NodeKind::FormSection]);
                assert_eq!(schema.children, ChildModel::Nodes);
                let contract = component_contract(NodeKind::FormSection);
                assert_has_argument(contract, "title", schema.name);
                assert_has_argument(contract, "footer", schema.name);
                assert_has_argument(contract, "show_dividers", schema.name);
                assert_has_argument(contract, "background", schema.name);
            }
            BuiltinComponentLowering::CanvasDraw | BuiltinComponentLowering::CanvasPathCommand => {
                assert_eq!(entry.owners, &[NodeKind::Canvas]);
                let contract = component_contract(NodeKind::Canvas);
                assert_has_argument(contract, "draws", schema.name);
            }
            BuiltinComponentLowering::TextReveal | BuiltinComponentLowering::NumberFlow => {
                assert_eq!(entry.owners, &[NodeKind::Text]);
                let contract = component_contract(NodeKind::Text);
                assert!(contract.arguments.iter().any(|argument| {
                    argument.name == "style" && argument.value_type == PropertyValueType::TextStyle
                }));
                assert!(matches!(
                    (schema.name, entry.lowering),
                    ("TextReveal", BuiltinComponentLowering::TextReveal)
                        | ("NumberFlow", BuiltinComponentLowering::NumberFlow)
                ));
            }
            BuiltinComponentLowering::KeyboardToolbarSlot => {
                assert_eq!(entry.owners, &[NodeKind::KeyboardAware]);
                assert_eq!(schema.children, ChildModel::Nodes);
                assert!(
                    component_contract(NodeKind::KeyboardAware)
                        .child_slots
                        .iter()
                        .any(|slot| slot.name == "toolbar" && slot.optional)
                );
            }
            BuiltinComponentLowering::IconResolution => {
                assert_eq!(
                    entry.owners,
                    &[NodeKind::Icon, NodeKind::SystemIcon, NodeKind::FontIcon]
                );
                assert!(schema.positional != nexa_syntax::catalog::PositionalModel::None);
            }
        }
    }
    assert!(
        unrepresented_arguments.is_empty(),
        "public arguments must be owned by a native component contract or typed property contract: {}",
        unrepresented_arguments.join(", ")
    );
    const NORMALIZED_OPTIONAL_ARGUMENTS: &[(&str, &str)] = &[
        ("Column", "gap"),
        ("ScrollView", "axis"),
        ("Row", "gap"),
        ("Button", "glass"),
        ("TextInput", "multiline"),
        ("TextInput", "clearable"),
        ("TextInput", "searchable"),
        ("Slider", "step"),
        ("Image", "description"),
        ("Image", "fit"),
        ("LinearGradient", "direction"),
        ("LinearGradient", "height"),
        ("Pressable", "disabled"),
        ("NavigationLink", "presentation"),
        ("NavigationLink", "detents"),
        ("KeyboardAware", "dismiss"),
        ("KeyboardAware", "behavior"),
        ("BottomSheet", "detents"),
        ("Toolbar", "placement"),
    ];
    assert_eq!(
        normalized_requiredness_gaps, NORMALIZED_OPTIONAL_ARGUMENTS,
        "update this inventory only when source-optional arguments have an explicit typed-IR default contract"
    );
    assert!(property_type_comparison_gaps > 0);
}

#[test]
fn fast_list_v2_contract_covers_every_supported_plan_and_axis() {
    let contract = component_contract(NodeKind::FastList);
    assert_eq!(contract.family, NodeRenderFamily::List);
    assert_eq!(contract.layout, ComponentLayout::Virtualized);
    assert_eq!(COMPONENT_CONTRACT_VERSION, 2);
    assert_eq!(contract.swift_primitive, Some("NexaFastListPrimitive"));
    assert_eq!(contract.kotlin_primitive, None); // v2 dispatches through strategies.
    let strategies = contract.strategies;
    assert_eq!(
        strategies.len(),
        11,
        "update only with audited renderer routes"
    );
    let mut strategy_keys = BTreeSet::new();
    for (plan, axis) in [
        ("Count", "Vertical"),
        ("Count", "Horizontal"),
        ("Count", "Grid"),
        ("Count", "AutoGrid"),
        ("Count", "Masonry"),
        ("Items", "Vertical"),
        ("Items", "Horizontal"),
        ("Items", "Grid"),
        ("Items", "AutoGrid"),
        ("Items", "Masonry"),
        ("Sections", "Vertical"),
    ] {
        let strategy = strategies
            .iter()
            .find(|strategy| {
                format!("{:?}", strategy.plan) == plan && format!("{:?}", strategy.axis) == axis
            })
            .unwrap_or_else(|| panic!("missing FastList strategy for {plan}/{axis}"));
        assert!(!strategy.swift_aot.is_empty());
        assert!(!strategy.ios_dev.is_empty());
        assert!(!strategy.kotlin_aot.is_empty());
        assert!(!strategy.android_dev.is_empty());
        assert_eq!(strategy.swift_aot, strategy.ios_dev);
        assert_eq!(strategy.kotlin_aot, strategy.android_dev);
        assert_eq!(
            strategy.kotlin_page_snap.is_some(),
            axis == "Vertical" && plan != "Sections",
            "page snap is currently supported only for flat vertical lists"
        );
        assert_eq!(strategy.swift_platform_row, "NexaNativeListRowPrimitive");
        assert_eq!(strategy.kotlin_platform_row, "NexaNativeListRowPrimitive");
        assert!(
            strategy_keys.insert((strategy.plan, strategy.axis)),
            "duplicate FastList strategy key"
        );
        let expected_parameters = match axis {
            "Vertical" | "Horizontal" => ComponentAxisParameters::Linear,
            "Grid" => ComponentAxisParameters::FixedColumns,
            "AutoGrid" => ComponentAxisParameters::MinimumCellWidth,
            "Masonry" => ComponentAxisParameters::FixedColumnsVariableHeight,
            _ => unreachable!(),
        };
        assert_eq!(strategy.axis_parameters, expected_parameters);
        assert_eq!(
            strategy.swift_platform_list,
            (axis == "Vertical").then_some("List")
        );
        assert_eq!(strategy.ios_dev_platform_list, strategy.swift_platform_list);
        assert_eq!(
            strategy.kotlin_platform_list,
            (axis == "Vertical").then_some("LazyColumn")
        );
        assert_eq!(
            strategy.android_dev_platform_list,
            strategy.kotlin_platform_list
        );
    }
}
