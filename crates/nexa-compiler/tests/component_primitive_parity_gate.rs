//! Parity exhaustiveness gate for Shared Native Component Primitives.
//!
//! Two layers:
//! 1. Legacy smoke check: every core visual primitive (listed below) is
//!    actively invoked by the Swift/Kotlin AOT backends and both
//!    DevRenderers. Source presence only.
//! 2. Exhaustive catalog probe (Track 4, Nexa 2.0 Phase 1): every public
//!    catalog entry is derived dynamically from
//!    `nexa_syntax::catalog::COMPONENTS` (cross-checked against
//!    `COMPONENT_SCHEMAS` and `BUILTIN_COMPONENT_OWNERSHIP`), and for each
//!    entry's IR owner contract this gate proves, at the contract/source
//!    layer, parity-relevant completeness across AOT and Dev:
//!    - named Swift/Kotlin primitives occur in the matching AOT backend
//!      sources; FastList strategy entries (the only contract-only Dev
//!      primitive names) occur in the matching DevRenderers;
//!    - modifier order is either the canonical view order or empty only
//!      for Lifecycle-family kinds (no view stage to order);
//!    - every contract event binding names a typed contract argument
//!      (the plugin `*` wildcard is the sole documented exception);
//!    - every effective default names an optional (`Null`-default)
//!      contract argument;
//!    - identity/accessibility classifications are not silently
//!      mis-assigned (explicit semantics only for `Accessibility`).
//!
//! Owners with no named primitive on a side are *documented exclusions*,
//! never silent skips: each one must be explained by contract metadata —
//! a non-`IrNode` catalog lowering (parent/variant owner), a Lifecycle
//! family, a multi-strategy contract (FastList), or membership in
//! `INLINE_LOWERED_KINDS` below (kinds the backends lower inline by
//! family instead of through one named primitive). The gate asserts the
//! collected exclusion inventory equals the documented set exactly, so a
//! new unexamined owner, or a kind gaining/losing a primitive, fails
//! closed and forces an explicit inventory update.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use nexa_ir::ui_semantics::{
    BUILTIN_COMPONENT_OWNERSHIP, BuiltinComponentLowering, ComponentAccessibility,
    ComponentIdentity, NativeModifierStage, NodeKind, NodeRenderFamily, PropertyDefault,
    component_contract,
};
use nexa_syntax::catalog::{COMPONENT_SCHEMAS, COMPONENTS};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn collect_rs_files(dir: &Path, out: &mut String) {
    // Backend crates keep some native primitive templates as `.kt`/`.swift`
    // files next to the Rust generators (e.g. Kotlin's
    // `components/scroll_view.kt` defines `NexaScrollViewPrimitive`), so
    // source-presence probes scan those extensions too.
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path
                .extension()
                .is_some_and(|ext| matches!(ext.to_str(), Some("rs" | "kt" | "swift")))
                && let Ok(content) = fs::read_to_string(&path)
            {
                out.push_str(&content);
                out.push('\n');
            }
        }
    }
}

const SHARED_PRIMITIVES: &[&str] = &[
    "NexaButtonPrimitive",
    "NexaTextInputPrimitive",
    "NexaFastList",
    "NexaSwitchPrimitive",
    "NexaSliderPrimitive",
    "NexaProgressBarPrimitive",
    "NexaProgressRingPrimitive",
    "NexaSegmentedControlPrimitive",
    "NexaContentUnavailablePrimitive",
    "NexaColumnPrimitive",
    "NexaRowPrimitive",
    "NexaStackPrimitive",
];

#[test]
fn primitive_names_are_present_in_aot_and_dev_runtime_sources() {
    let root = workspace_root();

    // Read Swift AOT
    let mut swift_aot = String::new();
    collect_rs_files(&root.join("crates/nexa-backend-swift/src"), &mut swift_aot);

    // Read Kotlin AOT
    let mut kotlin_aot = String::new();
    collect_rs_files(
        &root.join("crates/nexa-backend-kotlin/src"),
        &mut kotlin_aot,
    );

    // Read DevRuntimes
    let ios_renderer = fs::read_to_string(root.join("runtime/ios/NexaDevRenderer.swift"))
        .expect("read NexaDevRenderer.swift");
    let android_renderer = fs::read_to_string(root.join("runtime/android/NexaDevRenderer.kt"))
        .expect("read NexaDevRenderer.kt");

    let mut missing_swift_aot = Vec::new();
    let mut missing_kotlin_aot = Vec::new();
    let mut missing_ios_dev = Vec::new();
    let mut missing_android_dev = Vec::new();

    for primitive in SHARED_PRIMITIVES {
        if !swift_aot.contains(primitive) {
            missing_swift_aot.push(primitive.to_string());
        }
        if !kotlin_aot.contains(primitive) {
            missing_kotlin_aot.push(primitive.to_string());
        }
        if !ios_renderer.contains(primitive) {
            missing_ios_dev.push(primitive.to_string());
        }
        if !android_renderer.contains(primitive) {
            missing_android_dev.push(primitive.to_string());
        }
    }

    assert!(
        missing_swift_aot.is_empty(),
        "Swift AOT backend is missing invocation for primitives: {:#?}",
        missing_swift_aot
    );
    assert!(
        missing_kotlin_aot.is_empty(),
        "Kotlin AOT backend is missing invocation for primitives: {:#?}",
        missing_kotlin_aot
    );
    assert!(
        missing_ios_dev.is_empty(),
        "iOS DevRuntime is missing invocation for primitives: {:#?}",
        missing_ios_dev
    );
    assert!(
        missing_android_dev.is_empty(),
        "Android DevRuntime is missing invocation for primitives: {:#?}",
        missing_android_dev
    );
}

#[test]
fn representative_components_keep_contract_defaults_modifiers_and_event_shapes() {
    let button = component_contract(NodeKind::Button);
    let button_defaults = button
        .arguments
        .iter()
        .map(|argument| (argument.name, argument.default))
        .collect::<Vec<_>>();
    assert!(button_defaults.contains(&("label", PropertyDefault::Required)));
    assert!(button_defaults.contains(&("disabled", PropertyDefault::Null)));
    assert!(button_defaults.contains(&("style", PropertyDefault::Null)));
    assert_eq!(button.bindings.len(), 1);
    assert_eq!(button.bindings[0].property, "actions");
    assert!(button.bindings[0].parameters.is_empty());

    let text = component_contract(NodeKind::Text);
    assert!(
        text.arguments
            .iter()
            .any(|argument| argument.name == "value"
                && argument.default == PropertyDefault::Required)
    );

    let layout = component_contract(NodeKind::Layout);
    assert_eq!(
        layout.modifier_order,
        &[
            NativeModifierStage::Layout,
            NativeModifierStage::Background,
            NativeModifierStage::Border,
            NativeModifierStage::Shadow,
            NativeModifierStage::Effects,
            NativeModifierStage::Accessibility,
            NativeModifierStage::Animation,
        ]
    );
    for kind in [
        NodeKind::Button,
        NodeKind::Text,
        NodeKind::Image,
        NodeKind::FastList,
    ] {
        assert_eq!(
            component_contract(kind).modifier_order,
            layout.modifier_order,
            "{} modifier order diverged from the view contract",
            kind.wire_name()
        );
    }
    for kind in [NodeKind::Column, NodeKind::Row] {
        assert!(
            component_contract(kind).modifier_order.is_empty(),
            "{} is a structural node lowered through its parent layout",
            kind.wire_name()
        );
    }

    let image = component_contract(NodeKind::Image);
    for name in ["source", "description", "fit", "style"] {
        assert!(
            image
                .arguments
                .iter()
                .any(|argument| argument.name == name
                    && argument.default == PropertyDefault::Required)
        );
    }
    let fast_list = component_contract(NodeKind::FastList);
    assert!(
        fast_list.arguments.iter().any(
            |argument| argument.name == "plan" && argument.default == PropertyDefault::Required
        )
    );

    let text_input = component_contract(NodeKind::TextInput);
    let change = text_input
        .bindings
        .iter()
        .find(|binding| binding.property == "on_change")
        .expect("TextInput on_change payload is part of the shared contract");
    assert_eq!(change.parameters, &["parameter"]);
}

/// Kinds whose catalog lowering is `IrNode` but which intentionally have
/// no single named native primitive in `ComponentContract`: both AOT
/// backends (and the DevRenderers) lower them inline by render family.
/// This inventory is asserted exactly below; adding a kind here requires
/// documenting why no named primitive exists.
const INLINE_LOWERED_KINDS: &[NodeKind] = &[
    NodeKind::Shape,
    NodeKind::Spacer,
    NodeKind::Canvas,
    NodeKind::Image,
    NodeKind::Pressable,
    NodeKind::NavigationStack,
    NodeKind::KeyboardAware,
    NodeKind::Dialog,
    NodeKind::ConfirmationDialog,
    NodeKind::Toolbar,
    NodeKind::ForEach,
    NodeKind::Content,
    NodeKind::Icon,
    NodeKind::SystemIcon,
];

const VIEW_MODIFIER_ORDER: &[NativeModifierStage] = &[
    NativeModifierStage::Layout,
    NativeModifierStage::Background,
    NativeModifierStage::Border,
    NativeModifierStage::Shadow,
    NativeModifierStage::Effects,
    NativeModifierStage::Accessibility,
    NativeModifierStage::Animation,
];

#[test]
fn exhaustive_catalog_contract_coverage_across_aot_and_dev_sources() {
    let root = workspace_root();
    let mut swift_aot = String::new();
    collect_rs_files(&root.join("crates/nexa-backend-swift/src"), &mut swift_aot);
    let mut kotlin_aot = String::new();
    collect_rs_files(
        &root.join("crates/nexa-backend-kotlin/src"),
        &mut kotlin_aot,
    );
    let ios_renderer = fs::read_to_string(root.join("runtime/ios/NexaDevRenderer.swift"))
        .expect("read NexaDevRenderer.swift");
    let android_renderer = fs::read_to_string(root.join("runtime/android/NexaDevRenderer.kt"))
        .expect("read NexaDevRenderer.kt");

    // Dynamic catalog derivation, fail-closed count pin: a catalog change
    // must update the count (and the exclusion inventories) deliberately.
    assert_eq!(
        COMPONENTS.len(),
        65,
        "public catalog size changed; re-audit parity coverage inventories"
    );
    assert_eq!(COMPONENT_SCHEMAS.len(), COMPONENTS.len());
    assert_eq!(BUILTIN_COMPONENT_OWNERSHIP.len(), COMPONENTS.len());
    let catalog_names: BTreeSet<&str> = COMPONENTS.iter().map(|entry| entry.name).collect();
    assert_eq!(
        catalog_names.len(),
        COMPONENTS.len(),
        "catalog names must be unique"
    );
    assert_eq!(
        BUILTIN_COMPONENT_OWNERSHIP
            .iter()
            .map(|entry| entry.name)
            .collect::<BTreeSet<_>>(),
        catalog_names,
        "ownership table must cover exactly the public catalog"
    );
    assert_eq!(
        COMPONENT_SCHEMAS
            .iter()
            .map(|schema| schema.name)
            .collect::<BTreeSet<_>>(),
        catalog_names,
        "schemas must cover exactly the public catalog"
    );

    // Modifier-order invariant over *every* IR kind, not only catalog
    // owners: canonical view order, or empty iff Lifecycle family.
    for kind in NodeKind::ALL {
        let contract = component_contract(*kind);
        assert_eq!(contract.kind, *kind);
        if contract.modifier_order.is_empty() {
            assert_eq!(
                contract.family,
                NodeRenderFamily::Lifecycle,
                "{} has no modifier order but family {:?} is not Lifecycle",
                kind.wire_name(),
                contract.family
            );
        } else {
            assert_eq!(
                contract.modifier_order,
                VIEW_MODIFIER_ORDER,
                "{} modifier order diverged from the canonical view order",
                kind.wire_name()
            );
        }
        // Identity/accessibility classification pins.
        match contract.identity {
            ComponentIdentity::Declaration => assert_eq!(*kind, NodeKind::ComponentCall),
            ComponentIdentity::KeyedItem => assert!(
                matches!(*kind, NodeKind::ForEach | NodeKind::FastList),
                "{} claims KeyedItem identity",
                kind.wire_name()
            ),
            ComponentIdentity::NavigationRoute => assert!(
                matches!(
                    *kind,
                    NodeKind::NavigationStack
                        | NodeKind::NavigationSplitView
                        | NodeKind::NavigationLink
                ),
                "{} claims NavigationRoute identity",
                kind.wire_name()
            ),
            ComponentIdentity::MountedNode => {}
        }
        if contract.accessibility == ComponentAccessibility::ExplicitSemantics {
            assert_eq!(*kind, NodeKind::Accessibility);
        }
        if contract.accessibility == ComponentAccessibility::Decorative {
            assert_eq!(
                contract.swift_primitive.is_some(),
                contract.kotlin_primitive.is_some(),
                "{} is Decorative but primitive naming differs across AOT backends",
                kind.wire_name()
            );
        }
        // Event bindings must name typed contract arguments, except the
        // plugin wildcard (NativeComponentCall), which is documented.
        for binding in contract.bindings {
            if binding.property == "*" {
                assert_eq!(*kind, NodeKind::NativeComponentCall);
                continue;
            }
            assert!(
                contract
                    .arguments
                    .iter()
                    .any(|argument| argument.name == binding.property),
                "{}.{} binding has no matching contract argument on {}",
                kind.wire_name(),
                binding.property,
                kind.wire_name()
            );
        }
        // Effective defaults only fill optional arguments.
        for effective in contract.effective_defaults {
            assert!(
                contract.arguments.iter().any(|argument| {
                    argument.name == effective.argument && argument.default == PropertyDefault::Null
                }),
                "{}.{} effective default does not fill an optional argument",
                kind.wire_name(),
                effective.argument
            );
        }
    }

    let mut missing_sources = BTreeSet::new();
    let mut inline_exclusions = BTreeSet::new();
    let mut lifecycle_exclusions = BTreeSet::new();
    let mut variant_exclusions = BTreeSet::new();
    let mut strategy_covered = BTreeSet::new();
    let mut owners_checked = 0usize;

    for entry in BUILTIN_COMPONENT_OWNERSHIP {
        let catalog_name = entry.name;
        assert!(catalog_names.contains(catalog_name));
        for owner in entry.owners {
            owners_checked += 1;
            let contract = component_contract(*owner);

            if let Some(primitive) = contract.swift_primitive
                && !swift_aot.contains(primitive)
            {
                missing_sources.insert(format!("{catalog_name}:swift-aot:{primitive}"));
            }
            if let Some(primitive) = contract.kotlin_primitive
                && !kotlin_aot.contains(primitive)
            {
                missing_sources.insert(format!("{catalog_name}:kotlin-aot:{primitive}"));
            }
            for strategy in contract.strategies {
                strategy_covered.insert(catalog_name);
                if !swift_aot.contains(strategy.swift_aot) {
                    missing_sources.insert(format!(
                        "{catalog_name}:swift-aot:{strategy}",
                        strategy = strategy.swift_aot
                    ));
                }
                if !ios_renderer.contains(strategy.ios_dev) {
                    missing_sources.insert(format!(
                        "{catalog_name}:ios-dev:{strategy}",
                        strategy = strategy.ios_dev
                    ));
                }
                if !kotlin_aot.contains(strategy.kotlin_aot) {
                    missing_sources.insert(format!(
                        "{catalog_name}:kotlin-aot:{strategy}",
                        strategy = strategy.kotlin_aot
                    ));
                }
                if !android_renderer.contains(strategy.android_dev) {
                    missing_sources.insert(format!(
                        "{catalog_name}:android-dev:{strategy}",
                        strategy = strategy.android_dev
                    ));
                }
                if !swift_aot.contains(strategy.swift_platform_row) {
                    missing_sources.insert(format!(
                        "{catalog_name}:swift-aot:{strategy}",
                        strategy = strategy.swift_platform_row
                    ));
                }
                if !kotlin_aot.contains(strategy.kotlin_platform_row) {
                    missing_sources.insert(format!(
                        "{catalog_name}:kotlin-aot:{strategy}",
                        strategy = strategy.kotlin_platform_row
                    ));
                }
            }

            let unnamed_swift =
                contract.swift_primitive.is_none() && contract.strategies.is_empty();
            let unnamed_kotlin =
                contract.kotlin_primitive.is_none() && contract.strategies.is_empty();
            if unnamed_swift || unnamed_kotlin {
                match entry.lowering {
                    BuiltinComponentLowering::IrNode => {
                        if contract.family == NodeRenderFamily::Lifecycle {
                            lifecycle_exclusions.insert(catalog_name);
                        } else {
                            assert!(
                                INLINE_LOWERED_KINDS.contains(owner),
                                "{catalog_name}: owner {} has no named primitive and is not in the documented inline-lowered inventory",
                                owner.wire_name()
                            );
                            inline_exclusions.insert(catalog_name);
                        }
                    }
                    _ => {
                        variant_exclusions.insert(catalog_name);
                    }
                }
            }
        }
    }

    assert_eq!(
        owners_checked,
        BUILTIN_COMPONENT_OWNERSHIP
            .iter()
            .map(|e| e.owners.len())
            .sum::<usize>()
    );
    assert_eq!(
        inline_exclusions,
        [
            "Canvas",
            "ConfirmationDialog",
            "Content",
            "Dialog",
            "ForEach",
            "Image",
            "KeyboardAware",
            "NavigationStack",
            "Pressable",
            "Shape",
            "Spacer",
            "Toolbar",
        ]
        .into_iter()
        .collect::<BTreeSet<_>>(),
        "inline-lowered catalog inventory changed; update INLINE_LOWERED_KINDS with a documented reason"
    );
    // The inline inventory itself must not rot: every listed kind is
    // genuinely primitive-less on both sides with no strategies.
    for kind in INLINE_LOWERED_KINDS {
        let contract = component_contract(*kind);
        assert!(
            contract.swift_primitive.is_none()
                && contract.kotlin_primitive.is_none()
                && contract.strategies.is_empty(),
            "{} is in INLINE_LOWERED_KINDS but now declares a named primitive/strategy",
            kind.wire_name()
        );
    }
    assert_eq!(
        lifecycle_exclusions,
        [
            "Direction",
            "NavigationTitle",
            "StatusBar",
            "onActive",
            "onBackground",
            "onBlur",
            "onDisappear",
            "onFocus",
            "onInactive",
            "onAppear",
        ]
        .into_iter()
        .collect::<BTreeSet<_>>()
    );
    assert_eq!(
        variant_exclusions,
        [
            "CanvasImage",
            "CanvasText",
            "Circle",
            "ClosePath",
            "Column",
            "CubicTo",
            "Icon",
            "KeyboardToolbar",
            "Line",
            "LineTo",
            "MoveTo",
            "Path",
            "QuadraticTo",
            "Rectangle",
            "Row",
            "Stack",
        ]
        .into_iter()
        .collect::<BTreeSet<_>>()
    );
    assert_eq!(strategy_covered, BTreeSet::from(["FastList"]));

    // Known contract-vs-source gaps (Track 1-3 owned): primitives the
    // contract names but the corresponding backend/Dev source never
    // mentions. Pinned exactly (empty for now — see inventory below);
    // fixing a gap in the owning track must remove its row here, and any
    // new gap fails this gate instead of passing silently.
    const KNOWN_MISSING_PRIMITIVE_SOURCES: &[&str] = &[];
    assert_eq!(
        missing_sources,
        KNOWN_MISSING_PRIMITIVE_SOURCES
            .iter()
            .map(|s| (*s).to_string())
            .collect::<BTreeSet<_>>(),
        "contract-claimed primitives missing from backend/Dev sources changed; fix the owning backend or update the documented gap inventory"
    );
}
