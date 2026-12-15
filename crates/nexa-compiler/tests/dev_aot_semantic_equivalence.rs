//! Semantic acceptance must not depend on AOT vs DevRuntime lowering.
//!
//! `nexa dev` compiles through `IncrementalProjectCompiler`'s cached dev
//! entry point; `nexa build` uses the normal entry point. If the two disagreed
//! on source acceptance, a green dev session could fail release builds. These
//! tests drive both real entry points for both native targets and compare
//! acceptance, diagnostics and the canonical typed IR.
//!
//! Track 4 (Nexa 2.0 Phase 1) extends this from a finite fixture set to an
//! exhaustive catalog probe: every public catalog entry (derived
//! dynamically from `nexa_syntax::catalog::COMPONENTS`, currently 65) is
//! compiled through both entry points for both targets using its catalog
//! parse probe. Accepted probes must additionally generate non-empty
//! Swift and Kotlin AOT output, lower through `nexa_dev_ir`, and either
//! lower to portable `.nxb` or fail closed with a structured
//! `PortableUnsupportedConstruct` (never a source-level divergence or a
//! panic). Rejected probes must be rejected identically in both modes);
//! the only catalogue probes allowed to be rejected are the documented
//! `CATALOG_PROBE_REJECTED_IN_BOTH_MODES` inventory (probes that need
//! context a parse probe cannot provide), asserted exactly so the
//! inventory cannot silently grow.

use std::collections::{BTreeSet, HashMap};
use std::fs;

use nexa_codegen::Backend;
use nexa_compiler::{IncrementalProjectCompiler, PortableCompileError, Target, compile_portable};
use nexa_ir::ui_semantics::{BUILTIN_COMPONENT_OWNERSHIP, NodeKind, component_contract};
use nexa_syntax::catalog::COMPONENTS;
use nexa_testkit::TestProject;

const STORE_MANIFEST: &str = "plugin { schema: 2 id: \"dev.test.store\" version: \"1.0.0\" sources { native: \"native.nxid\" } }\n";

const STORE_CONTRACT: &str = "native class Store {\n\
       init(id: String)\n\
       fn setObject<T>(key: String, value: T) -> Bool\n\
       fn getObject<T>(key: String) -> T?\n\
       fn getString(key: String) -> String?\n\
       fn dispose()\n\
     }\n";

struct Outcome {
    accepted: bool,
    diagnostics: Vec<String>,
    canonical_ir: Option<serde_json::Value>,
    warnings: Vec<String>,
}

fn project_with_plugin(name: &str, app_source: &str) -> (TestProject, std::path::PathBuf) {
    let project = TestProject::new(name);
    let plugin = project.join("store");
    fs::create_dir_all(&plugin).expect("plugin directory should be created");
    fs::write(plugin.join("plugin.config.nx"), STORE_MANIFEST)
        .expect("plugin manifest should be written");
    fs::write(plugin.join("native.nxid"), STORE_CONTRACT)
        .expect("plugin contract should be written");
    let entry = project.write_app(app_source);
    (project, entry)
}

fn compile_mode(entry: &std::path::Path, target: Target, dev_runtime: bool) -> Outcome {
    let mut compiler = IncrementalProjectCompiler::default();
    let roots: HashMap<String, std::path::PathBuf> = HashMap::new();
    let result = if dev_runtime {
        compiler.compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            entry,
            &[target],
            &roots,
        )
    } else {
        compiler.compile_file_with_warnings_for_targets_and_plugin_roots(entry, &[target], &roots)
    };
    match result {
        Ok(mut compilations) => {
            let compilation = compilations.remove(0);
            Outcome {
                accepted: true,
                diagnostics: Vec::new(),
                canonical_ir: Some(
                    serde_json::to_value(&compilation.module)
                        .expect("typed IR should serialize canonically"),
                ),
                warnings: compilation
                    .warnings
                    .iter()
                    .map(|warning| format!("{:?}:{}", warning.code, warning.message))
                    .collect(),
            }
        }
        Err(error) => Outcome {
            accepted: false,
            diagnostics: vec![format!(
                "{}:{}:{}: {}",
                error.file.as_deref().unwrap_or("<none>"),
                error.span.line,
                error.span.column,
                error.message
            )],
            canonical_ir: None,
            warnings: Vec::new(),
        },
    }
}

fn assert_mode_equivalence(name: &str, app_source: &str) -> Outcome {
    let (_project, entry) = project_with_plugin(name, app_source);
    let mut reference: Option<Outcome> = None;
    for target in [Target::Swift, Target::Kotlin] {
        let aot = compile_mode(&entry, target, false);
        let dev = compile_mode(&entry, target, true);
        assert_eq!(
            aot.accepted, dev.accepted,
            "{name} ({target:?}) acceptance diverged between AOT and DevRuntime"
        );
        assert_eq!(
            aot.diagnostics, dev.diagnostics,
            "{name} ({target:?}) diagnostics diverged between AOT and DevRuntime"
        );
        assert_eq!(
            aot.warnings, dev.warnings,
            "{name} ({target:?}) warnings diverged between AOT and DevRuntime"
        );
        assert_eq!(
            aot.canonical_ir, dev.canonical_ir,
            "{name} ({target:?}) canonical IR diverged between AOT and DevRuntime"
        );
        if reference.is_none() {
            reference = Some(aot);
        }
    }
    reference.expect("at least one target compiled")
}

#[test]
fn nullable_top_level_generic_plugin_read_is_rejected_in_both_modes() {
    let outcome = assert_mode_equivalence(
        "nexa-dev-aot-nullable-generic",
        "plugin \"store\" as Store\n\
         app Demo {\n\
           let store = Store.Store(\"id\")\n\
            Button(\"Read\") { store.getObject<String?>(\"maybe\") } \n\
         }\n",
    );
    assert!(!outcome.accepted, "the read must be rejected in both modes");
    assert!(
        outcome.diagnostics[0].contains("must not be optional at the top level"),
        "unexpected diagnostic: {:?}",
        outcome.diagnostics
    );
}

#[test]
fn nullable_compound_element_generic_plugin_read_is_accepted_in_both_modes() {
    let outcome = assert_mode_equivalence(
        "nexa-dev-aot-nullable-compound",
        "plugin \"store\" as Store\n\
         app Demo {\n\
           let store = Store.Store(\"id\")\n\
           state values: Array<String?> = [\"one\", null]\n\
            Button(\"Read\") { values = store.getObject<Array<String?>>(\"values\") ?? [] } \n\
         }\n",
    );
    assert!(
        outcome.accepted,
        "compound nullable elements stay supported"
    );
}

#[test]
fn result_with_non_enum_error_is_rejected_in_both_modes() {
    let outcome = assert_mode_equivalence(
        "nexa-dev-aot-result-error",
        "plugin \"store\" as Store\n\
         app Demo {\n\
           let store = Store.Store(\"id\")\n\
            Button(\"Read\") { store.getObject<Result<Float64, String>>(\"k\") } \n\
         }\n",
    );
    assert!(!outcome.accepted);
    assert!(
        outcome.diagnostics[0].contains("must use an enum error type"),
        "unexpected diagnostic: {:?}",
        outcome.diagnostics
    );
}

#[test]
fn screens_components_effects_and_async_calls_agree_across_modes() {
    let outcome = assert_mode_equivalence(
        "nexa-dev-aot-broad-shape",
        r#"plugin "store" as Store

struct Player {
    name: String,
    score: Int32
}

enum LoadError {
    missing,
    corrupt
}

component ScoreRow(player: Player) {
    state expanded: Bool = false

        Row {
            Text("${player.name}: ${player.score}")
            Button(expanded ? "Hide" : "Show") { expanded = !expanded }
        }

}

app Demo {
    let store = Store.Store("id")
    state players: Array<Player> = [Player(name: "Ada", score: 10)]
    state loadError: LoadError? = null

    screen Home {
        state selected: Bool = true

        onAppear {
            selected = true
        }

        Column {
            Image(url: "https://example.invalid/fixture.png", description: "Fixture image", fit: Fit, width: 120, height: 120)
            Switch(value: selected, label: "Enabled")
            FastList(players, key: .name) { player, index in
                ScoreRow(player: player)
            }
        }
    }

    screen Settings {
        state enabled: Bool = true

        Text(enabled ? "On" : "Off")
    }


        onActive {
            players = store.getObject<Array<Player>>("players") ?? []
        }
        NavigationStack(root: Home)

}
"#,
    );
    assert!(
        outcome.accepted,
        "the broad fixture must compile: {:?}",
        outcome.diagnostics
    );
}

/// Catalog probes (from `ComponentEntry::probe`, which are parse probes)
/// that are also rejected — identically — by semantic lowering in both
/// AOT and Dev modes, because they need context the standalone probe
/// cannot supply:
/// - `TextReveal`: requires a typed `segments` array declaration.
/// - `Icon`: requires a declared custom icon set (`Icons.Brand`).
/// - `NavigationLink`: declares screens without a top-level
///   `NavigationStack` root (together with the app-level hooks).
///
/// Asserted exactly: a new rejection here means a catalog probe stopped
/// being a compilable program and the probe (or this inventory, with a
/// reason) must be updated deliberately.
const CATALOG_PROBE_REJECTED_IN_BOTH_MODES: &[&str] = &["Icon", "NavigationLink", "TextReveal"];

// No catalog probe may diverge in canonical IR between the AOT and Dev
// entry points: `assert_mode_equivalence` compares the whole serialized
// module, including the `components` array, so unreachable-declaration
// pruning must agree across modes.

#[test]
fn every_catalog_probe_agrees_across_aot_dev_generation_dev_ir_and_portable() {
    assert_eq!(
        COMPONENTS.len(),
        65,
        "public catalog size changed; re-audit the Track 4 probe inventories"
    );
    assert_eq!(BUILTIN_COMPONENT_OWNERSHIP.len(), COMPONENTS.len());

    let mut rejected = BTreeSet::new();
    let mut portable_supported = BTreeSet::new();
    let mut portable_unsupported = BTreeSet::new();
    let mut generated = BTreeSet::new();

    for (index, entry) in COMPONENTS.iter().enumerate() {
        let project_name = format!("nexa-track4-catalog-{index}-{}", entry.name.to_lowercase());
        // Asserts acceptance, diagnostics, warnings and the whole
        // canonical IR (both targets) agree across entry points.
        let outcome = assert_mode_equivalence(&project_name, entry.probe);

        match compile_portable(entry.probe) {
            Ok(_) => {
                portable_supported.insert(entry.name);
            }
            Err(PortableCompileError::Unsupported(unsupported)) => {
                assert!(
                    !unsupported.construct.is_empty() && !unsupported.reason.is_empty(),
                    "{} portable exclusion must carry a structured construct and reason",
                    entry.name
                );
                portable_unsupported.insert(entry.name);
            }
            Err(PortableCompileError::Source(error)) => {
                assert!(
                    CATALOG_PROBE_REJECTED_IN_BOTH_MODES.contains(&entry.name),
                    "{} portable lowering diverged at source level ({error}) although it is not a documented both-modes-rejected probe",
                    entry.name
                );
                assert!(
                    !outcome.accepted,
                    "{} accepted in AOT/Dev but portable source compilation failed",
                    entry.name
                );
            }
            Err(PortableCompileError::InvalidProgram(message)) => {
                panic!(
                    "{} produced an invalid portable program: {message}",
                    entry.name
                );
            }
        }

        if !outcome.accepted {
            rejected.insert(entry.name);
            continue;
        }

        // Accepted in both modes and both targets: generate AOT output
        // for both backends and lower to Dev IR; the Dev program must
        // mention at least one IR owner kind of this catalog entry.
        let (_project, entry_path) =
            project_with_plugin(&format!("{project_name}-gen"), entry.probe);
        let roots: HashMap<String, std::path::PathBuf> = HashMap::new();
        let mut compiler = IncrementalProjectCompiler::default();
        let compilations = compiler
            .compile_file_with_warnings_for_targets_and_plugin_roots(
                &entry_path,
                &[Target::Swift, Target::Kotlin],
                &roots,
            )
            .unwrap_or_else(|error| {
                panic!(
                    "{} AOT compilation failed during generation probe: {}",
                    entry.name, error.message
                )
            });
        let swift_code = nexa_backend_swift::SwiftBackend
            .generate_units(&compilations[0].module)
            .units
            .iter()
            .map(|unit| unit.contents.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let kotlin_code = nexa_backend_kotlin::KotlinBackend.generate(&compilations[1].module);
        assert!(
            !swift_code.trim().is_empty(),
            "{} produced empty Swift AOT output",
            entry.name
        );
        assert!(
            !kotlin_code.trim().is_empty(),
            "{} produced empty Kotlin AOT output",
            entry.name
        );
        generated.insert(entry.name);

        let ownership = BUILTIN_COMPONENT_OWNERSHIP
            .iter()
            .find(|owner| owner.name == entry.name)
            .expect("every catalog entry has an ownership row");
        let dev_program = nexa_dev_ir::lower(&compilations[0].module, "track4-catalog-probe");
        let dev_json = serde_json::to_string(&dev_program).expect("Dev IR serializes");
        let mentions_owner = ownership.owners.iter().any(|owner| {
            let contract = component_contract(*owner);
            // Dev IR renders most kinds as nodes (wire/swift/kotlin
            // names), but hoists Lifecycle-family configuration to
            // snake_case module/screen fields (`navigation_title`,
            // `status_bar`, `on_appear`, ...), so accept that form too.
            let mut snake = String::new();
            for (index, ch) in owner.wire_name().chars().enumerate() {
                if ch.is_ascii_uppercase() && index > 0 {
                    snake.push('_');
                }
                snake.extend(ch.to_lowercase());
            }
            // `Content` is a transparent threading node (empty contract
            // arguments/slots/bindings): lowering expands it away and
            // its child (the probe's `Text`) remains in the Dev body.
            (*owner == NodeKind::Content && dev_json.contains("Text"))
                || dev_json.contains(owner.wire_name())
                || dev_json.contains(owner.swift_name())
                || dev_json.contains(owner.kotlin_name())
                || dev_json.contains(&snake)
                || contract
                    .swift_primitive
                    .is_some_and(|primitive| dev_json.contains(primitive))
                || contract
                    .kotlin_primitive
                    .is_some_and(|primitive| dev_json.contains(primitive))
        });
        assert!(
            mentions_owner,
            "{} Dev IR lowering mentions none of its owner kinds {:?}",
            entry.name, ownership.owners
        );
    }

    assert_eq!(
        rejected,
        CATALOG_PROBE_REJECTED_IN_BOTH_MODES
            .iter()
            .copied()
            .collect::<BTreeSet<_>>(),
        "catalog probes rejected in both modes must match the documented inventory exactly"
    );
    assert_eq!(
        generated.len() + rejected.len(),
        COMPONENTS.len(),
        "every catalog entry must be accounted for as generated or documented-rejected"
    );
    assert!(
        portable_supported.is_disjoint(&portable_unsupported),
        "a catalog entry cannot be both portable-supported and portable-unsupported"
    );
    let portable_accounted: BTreeSet<&str> = portable_supported
        .iter()
        .copied()
        .chain(portable_unsupported.iter().copied())
        .chain(rejected.iter().copied())
        .collect();
    assert_eq!(
        portable_accounted.len(),
        COMPONENTS.len(),
        "every catalog entry must be accounted for in the portable support matrix (supported, fail-closed Unsupported, or documented both-modes rejection)"
    );
    // The probes that use only the documented portable subset (default
    // Button / app Content threading) must lower successfully today;
    // everything else must fail closed as Unsupported above. Dropping
    // either of these means portable coverage regressed silently.
    assert!(
        portable_supported.contains("Button"),
        "default Button probe must lower portably"
    );
    assert!(
        portable_supported.contains("Content"),
        "Content probe must lower portably"
    );
    assert!(
        !portable_supported
            .iter()
            .any(|name| rejected.contains(name)),
        "a both-modes-rejected probe cannot be portable-supported"
    );
}

/// Omitted optional arguments must lower to *identical* typed IR as the
/// same arguments written with their documented default values, in both
/// AOT and Dev modes (the mode equivalence itself is asserted by
/// `assert_mode_equivalence`). Each pair was derived from the catalog
/// schema's optional arguments and the contract's encoded defaults
/// (e.g. Button `glass`/`loading`/`disabled` effective `false`,
/// layout `gap: 0`, Form `showDividers: true`).
#[test]
fn omitted_optional_arguments_equal_explicit_defaults_in_typed_ir() {
    let pairs: &[(&str, &str, &str)] = &[
        (
            "button-glass",
            "app P { Button(\"OK\") { } }",
            "app P { Button(\"OK\", glass: false) { } }",
        ),
        (
            "button-disabled",
            "app P { Button(\"OK\") { } }",
            "app P { Button(\"OK\", disabled: false) { } }",
        ),
        (
            "button-loading",
            "app P { Button(\"OK\") { } }",
            "app P { Button(\"OK\", loading: false) { } }",
        ),
        (
            "column-gap",
            "app P { Column { Text(\"a\") } }",
            "app P { Column(gap: 0) { Text(\"a\") } }",
        ),
        (
            "row-gap",
            "app P { Row { Text(\"a\") } }",
            "app P { Row(gap: 0) { Text(\"a\") } }",
        ),
        (
            "textinput-multiline",
            "app P { state q: String = \"\" TextInput(value: q, placeholder: \"p\") }",
            "app P { state q: String = \"\" TextInput(value: q, placeholder: \"p\", multiline: false) }",
        ),
        (
            "textinput-clearable",
            "app P { state q: String = \"\" TextInput(value: q, placeholder: \"p\") }",
            "app P { state q: String = \"\" TextInput(value: q, placeholder: \"p\", clearable: false) }",
        ),
        (
            "form-show-dividers",
            "app P { Form { Text(\"a\") } }",
            "app P { Form(showDividers: true) { Text(\"a\") } }",
        ),
        (
            "scrollview-axis",
            "app P { ScrollView { Text(\"a\") } }",
            "app P { ScrollView(axis: Vertical) { Text(\"a\") } }",
        ),
        (
            "slider-step",
            "app P { state v: Float64 = 0.5 Slider(value: v, min: 0.0, max: 1.0) }",
            "app P { state v: Float64 = 0.5 Slider(value: v, min: 0.0, max: 1.0, step: 0.0) }",
        ),
    ];
    for (name, omitted, explicit) in pairs {
        let omitted_outcome =
            assert_mode_equivalence(&format!("nexa-track4-{name}-omitted"), omitted);
        let explicit_outcome =
            assert_mode_equivalence(&format!("nexa-track4-{name}-explicit"), explicit);
        assert!(
            omitted_outcome.accepted,
            "{name} omitted form must compile: {:?}",
            omitted_outcome.diagnostics
        );
        assert!(
            explicit_outcome.accepted,
            "{name} explicit-default form must compile: {:?}",
            explicit_outcome.diagnostics
        );
        assert_eq!(
            omitted_outcome.canonical_ir, explicit_outcome.canonical_ir,
            "{name}: omitted optional arguments must equal explicit defaults in typed IR"
        );
    }
}

/// Dot-modifier (event binding) *source order* must not change typed IR:
/// bindings are canonicalized into the contract's typed slots, so
/// attaching `.onFocus` and `.onChange` in either order yields identical
/// canonical IR in AOT and Dev modes. This is the compile-level
/// counterpart of the canonical modifier-stage order asserted in
/// `component_primitive_parity_gate`.
#[test]
fn event_binding_source_order_does_not_change_typed_ir() {
    let focus_first = "app P { state q: String = \"\" state n: Int32 = 0 \
        TextInput(value: q, placeholder: \"p\").onFocus { n = 1 }.onChange { t -> q = t } }";
    let change_first = "app P { state q: String = \"\" state n: Int32 = 0 \
        TextInput(value: q, placeholder: \"p\").onChange { t -> q = t }.onFocus { n = 1 } }";
    let a = assert_mode_equivalence("nexa-track4-binding-order-a", focus_first);
    let b = assert_mode_equivalence("nexa-track4-binding-order-b", change_first);
    assert!(
        a.accepted && b.accepted,
        "both binding orders must compile: {:?} / {:?}",
        a.diagnostics,
        b.diagnostics
    );
    assert_eq!(
        a.canonical_ir, b.canonical_ir,
        "event binding order must canonicalize in typed IR"
    );
    assert_eq!(a.warnings, b.warnings);
}

/// Dev-mode reachability pruning must not poison the warm Dev cache: a
/// component that is unreachable (and therefore pruned from the canonical
/// IR) in one Dev compile must reappear in the next Dev compile on the
/// same `IncrementalProjectCompiler` once an edit calls it, because the
/// cached program environment retains the full declaration set.
#[test]
fn dev_pruned_component_reappears_when_later_edit_calls_it() {
    let roots: HashMap<String, std::path::PathBuf> = HashMap::new();
    for target in [Target::Swift, Target::Kotlin] {
        let project = TestProject::new(&format!(
            "nexa-dev-pruned-component-reactivation-{target:?}"
        ));
        let entry = project.write_app("component C() {  Text(\"c\")  }\napp P {  Text(\"x\")  }");
        let mut compiler = IncrementalProjectCompiler::default();
        let before = compiler
            .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
                &entry,
                &[target],
                &roots,
            )
            .expect("initial Dev compile");
        assert!(
            before[0].module.components.is_empty(),
            "{target:?}: unreachable component C must be pruned in Dev canonical IR as in AOT"
        );

        fs::write(&entry, "component C() {  Text(\"c\")  }\napp P {  C()  }")
            .expect("activate component C");
        let after = compiler
            .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
                &entry,
                &[target],
                &roots,
            )
            .expect("warm Dev compile after activation edit");
        assert_eq!(
            after[0]
                .module
                .components
                .iter()
                .map(|component| component.name.as_str())
                .collect::<Vec<_>>(),
            ["C"],
            "{target:?}: previously pruned component must be retained once called"
        );
    }
}
