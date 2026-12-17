//! Semantic and structural navigation tests for Navigation v2.
//!
//! Validates:
//! 1. Duplicate-screen navigation with typed payloads compile identically across AOT and Dev.
//! 2. Tab-isolated navigation stacks compile with explicit navigator scopes.
//! 3. Nested routes and deep-link payload contracts compile identically across targets.
//! 4. Screen inventory additions preserve route identity.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use nexa_codegen::Backend;
use nexa_compiler::{IncrementalProjectCompiler, Target};
use nexa_testkit::TestProject;

#[test]
fn kotlin_push_for_result_captures_result_id_with_structured_route_arguments() {
    let source = r#"
        struct Ticket {
            id: Int32,
        }
        app ResultRoutes {
            screen Home {
                state selected: String = ""
                onAppear async {
                    let picked = await Navigation.pushForResult(Picker(Ticket(42)))
                    selected = picked ?? ""
                }
                Text(selected)
            }
            screen Picker(ticket: Ticket) -> String {
                Button("Choose") { Navigation.back(result: "picked") }
            }
            NavigationStack(root: Home)
        }
    "#;
    let project = TestProject::new("kotlin-structured-route-result");
    let entry = project.write_app(source);
    let module = nexa_compiler::compile_file_for_target(&entry, Target::Kotlin)
        .expect("structured route and result should compile");
    let picker_id = module
        .screens
        .iter()
        .find(|s| s.name == "Picker")
        .unwrap()
        .id
        .0;
    let rendered = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(rendered.contains(&format!(
        "composable(route = \"nexa_screen_{picker_id}/{{__nexaArgToken}}?__nexaResultId={{__nexaResultId}}\")"
    )));
    assert!(rendered.contains(&format!(
        "navController.navigate(\"nexa_screen_{picker_id}\" + \"/\" + NexaRuntime.putRouteArg(NexaRouteArgs{picker_id}("
    )));
    assert!(rendered.contains("+ \"?__nexaResultId=\" + nexaResultId"));
    assert!(rendered.contains("NexaNavigationResultRegistry.complete(it, \"picked\")"));
}

#[test]
fn navigation_motion_and_shared_transition_contract_reaches_both_backends() {
    let project = TestProject::new("navigation_motion_contract");
    let entry = project.write_app(include_str!("../../../tests/fixtures/navigation-motion.nx"));
    let module = nexa_compiler::compile_file_for_target(&entry, Target::All)
        .expect("compile the navigation motion contract for both platforms");
    let ir = serde_json::to_value(&module).expect("serialize typed navigation options");
    let ir_text = ir.to_string();
    assert!(ir_text.contains("Fade"));
    assert!(ir_text.contains("Zoom"));
    assert!(ir_text.contains("SharedTransition"));
    assert!(ir_text.contains("Container"));
    assert!(ir_text.contains("Element"));
    assert!(ir_text.contains("\"source\":true"));
    assert!(
        ir_text.matches("\"source\":true").count() >= 3,
        "the card, image, and title pairs should all survive together"
    );

    let swift = nexa_backend_swift::SwiftBackend.generate(&module);
    assert!(swift.contains("NexaRouteTransitionModifier(routeTransition: nexaRouteTransition, stackTransition: .fade, sourceID: nexaRouteSourceID)"));
    assert!(swift.contains("UUID(), .zoom, nexaZoomSource, .spring(stiffness:"));
    assert!(swift.contains("UUID(), .slide, nil, .tween(duration: 0.22, delay: 0"));
    assert!(swift.contains(".nexaSharedZoomAnchor(key: \"Container:note-card\")"));
    assert!(swift.contains(".nexaSharedZoomAnchor(key: \"Element:note-cover\")"));
    assert!(swift.contains(".nexaSharedZoomAnchor(key: \"Element:note-title\")"));
    assert!(swift.contains("NexaRouteTransitionModifier(routeTransition: nexaRouteTransition, stackTransition: .fade, sourceID: nexaRouteSourceID)"));
    assert!(swift.contains("NexaSharedZoomLink(key: \"Container:note-card\")"));
    assert!(swift.contains("@Namespace private var namespace"));
    assert!(swift.contains("isDisclosureLabel: false, onClick:"));
    assert!(swift.contains("isDisclosureLabel: true, onClick:"));
    assert!(swift.contains("if isFormRow && isDisclosureLabel"));
    assert!(!swift.contains("matchedGeometryEffect"));
    assert!(swift.contains("UUID(), .native, nil"));
    assert!(swift.contains("UUID(), .fade, nil"));
    assert!(swift.contains("UUID(), .slide, nil"));
    assert!(swift.contains("NexaRouteAnimationModifier(routeAnimation: nil, stackAnimation: .tween(duration: 0.28, delay: 0"));
    assert!(swift.contains("NexaRouteAnimationModifier(routeAnimation: nexaRouteAnimation, stackAnimation: .tween(duration: 0.28"));

    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(kotlin.contains("androidx.compose.animation.fadeIn"));
    assert!(kotlin.contains("androidx.compose.animation.fadeOut"));
    assert!(kotlin.contains("NexaNavigationMotion(preset = \"Zoom\", spring = true"));
    assert!(kotlin.contains("NexaNavigationMotion(preset = \"Slide\", durationMillis = 220"));
    assert!(kotlin.contains("NexaNavigationMotion(preset = \"Native\")"));
    assert!(kotlin.contains("NexaNavigationMotion(preset = \"Fade\")"));
    assert!(kotlin.contains("NexaNavigationMotion(preset = \"Zoom\")"));
    assert!(kotlin.contains(
        "LocalNexaSharedTransitionStackKey provides navController.hashCode().toString()"
    ));
    assert!(kotlin.contains("Triple(LocalNexaSharedTransitionStackKey.current, false, key)"));
    assert!(kotlin.contains("motionFor(initialState)"));
    assert!(
        kotlin.contains("LocalNexaNavigationMotionRegistry provides nexaNavigationMotionRegistry")
    );
    assert!(kotlin.contains("isDisclosureLabel = false"));
    assert!(kotlin.contains("isDisclosureLabel = true"));
    assert!(kotlin.contains("if (isDisclosureLabel && LocalNexaNavigationFormRow.current)"));
    assert!(kotlin.contains("nexaSharedBoundsModifier(\"note-card\")"));
    assert!(kotlin.contains("nexaSharedElementModifier(\"note-title\")"));

    let (_, dev_ir) = compile_both_modes(
        include_str!("../../../tests/fixtures/navigation-motion.nx"),
        "navigation_motion_dev_runtime",
    );
    let dev_ir = dev_ir.to_string();
    assert!(dev_ir.contains("\"source\":true"));
    assert!(dev_ir.contains("\"transition\":\"Zoom\""));
    assert!(dev_ir.contains("\"kind\":\"Container\""));
    assert!(dev_ir.contains("\"kind\":\"Element\""));
    assert!(dev_ir.contains("\"id\":{\"String\":\"note-card\"}"));
}

#[test]
fn unmatched_and_ambiguous_shared_pairs_fall_back_to_the_route_preset() {
    let cases = [
        (
            "navigation_motion_missing_shared_target",
            r#"
            app MissingSharedTarget {
                screen Home {
                    NavigationLink(destination: Detail, transition: Zoom) {
                        Text("Open note").sharedElement(id: "note-cover")
                    }
                }
                screen Detail { Text("Note details") }
                 NavigationStack(root: Home)
            }
            "#,
            "note-cover",
        ),
        (
            "navigation_motion_ambiguous_shared_target",
            r#"
            app AmbiguousSharedTarget {
                screen Home {
                    NavigationLink(destination: Detail, transition: Zoom) {
                        Text("Open note").sharedElement(id: "note-cover")
                    }
                }
                screen Detail {
                    Column {
                        Text("First image title").sharedElement(id: "note-cover")
                        Text("Duplicate image title").sharedElement(id: "note-cover")
                    }
                }
                 NavigationStack(root: Home)
            }
            "#,
            "note-cover",
        ),
    ];

    for (name, source, shared_id) in cases {
        let project = TestProject::new(name);
        let entry = project.write_app(source);
        let module = nexa_compiler::compile_file_for_target(&entry, Target::All)
            .expect("compile routes with an unavailable shared pair");
        let json = serde_json::to_string(&module).expect("serialize normalized IR");
        assert!(
            !json.contains(shared_id),
            "the ambiguous or unmatched identifier should be removed from active shared modifiers"
        );
        let swift = nexa_backend_swift::SwiftBackend.generate(&module);
        assert!(swift.contains("UUID(), .zoom, nil"));
        let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
        assert!(!kotlin.contains(&format!("nexaSharedElementModifier(\"{shared_id}\")")));
    }
}

#[test]
fn one_unmatched_shared_pair_does_not_disable_other_matches() {
    let project = TestProject::new("navigation_motion_independent_pairs");
    let entry = project.write_app(
        r#"
        app IndependentSharedPairs {
            screen Home {
                NavigationLink(destination: Detail, transition: Zoom) {
                    Row { Text("Weekly plan") }.sharedContainer(id: "weekly-card")
                    Text("Unmatched source").sharedElement(id: "missing-title")
                }
            }
            screen Detail {
                Column { Text("Weekly plan details") }.sharedContainer(id: "weekly-card")
            }
             NavigationStack(root: Home)
        }
        "#,
    );
    let module = nexa_compiler::compile_file_for_target(&entry, Target::All)
        .expect("compile routes with one valid and one unavailable match");
    let json = serde_json::to_string(&module).expect("serialize normalized IR");
    assert!(json.contains("weekly-card"));
    assert!(!json.contains("missing-title"));
    assert_eq!(json.matches("\"source\":true").count(), 1);

    let swift = nexa_backend_swift::SwiftBackend.generate(&module);
    assert!(swift.contains(".nexaSharedZoomAnchor(key: \"Container:weekly-card\")"));
    assert!(!swift.contains("missing-title"));
    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(kotlin.contains("nexaSharedBoundsModifier(\"weekly-card\")"));
    assert!(!kotlin.contains("missing-title"));
}

#[test]
fn navigation_sheet_keeps_fractional_detents_without_a_bottom_sheet_component() {
    let project = TestProject::new("navigation_sheet_detents");
    let entry = project.write_app(
        r#"
        app SheetNavigation {
            screen Home {
                NavigationLink(destination: Detail, presentation: Sheet, detents: [0.35, 0.75]) {
                    Text("Open details")
                }
            }
            screen Detail { Text("Details") }
             NavigationStack(root: Home)
        }
    "#,
    );
    let module = nexa_compiler::compile_file_for_target(&entry, Target::Kotlin)
        .expect("compile a navigation sheet without a BottomSheet component");
    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(kotlin.contains("detents = listOf(0.35f, 0.75f)"));
    assert!(kotlin.contains("detents = detents, initialDetent = detents.first()"));
    assert!(kotlin.contains("internal fun NexaBottomSheetPrimitive("));
    assert!(kotlin.contains("import androidx.compose.foundation.gestures.anchoredDraggable"));
}

#[test]
fn navigation_sheet_in_a_screen_toolbar_enables_modal_host() {
    let project = TestProject::new("navigation_toolbar_sheet");
    let entry = project.write_app(
        r#"
        app ToolbarSheet {
            screen Home {
                NavigationTitle("Orders") {
                    Toolbar(placement: Trailing) {
                        Button("Open details") {
                            Navigation.push(Detail, presentation: Sheet, detents: [0.4, 0.8])
                        }
                    }
                }
                Text("Orders")
            }
            screen Detail { Text("Details") }
             NavigationStack(root: Home)
        }
    "#,
    );
    let module = nexa_compiler::compile_file_for_target(&entry, Target::Kotlin)
        .expect("compile a navigation sheet launched from a toolbar");
    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(kotlin.contains("nexaModalRoute.value?.let { modal ->"));
    assert!(kotlin.contains("detents = detents, initialDetent = detents.first()"));
}

#[test]
fn navigation_sheet_in_component_lifecycle_enables_modal_host() {
    let project = TestProject::new("navigation_component_lifecycle_sheet");
    let entry = project.write_app(
        r#"
        component SheetLauncher() {
             Text("Launcher")
        }

        app ComponentLifecycleSheet {
            screen Home { SheetLauncher() }
            screen Detail { Text("Details") }
             NavigationStack(root: Home)
        }
    "#,
    );
    let mut module = nexa_compiler::compile_file_for_target(&entry, Target::Kotlin)
        .expect("compile a component with a lifecycle sheet action");
    let destination = module
        .screens
        .iter()
        .find(|screen| screen.name == "Detail")
        .expect("detail screen")
        .id;
    module.components[0].on_appear = Some(vec![nexa_ir::Action::NavigationPush {
        destination,
        arguments: Vec::new(),
        presentation: nexa_ir::NavigationPresentation::Sheet,
        detents: vec![0.4, 0.8],
        transition: None,
        animation: None,
    }]);

    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(kotlin.contains("nexaModalRoute.value?.let { modal ->"));
    assert!(kotlin.contains("detents = detents, initialDetent = detents.first()"));
}

fn compile_both_modes(
    app_source: &str,
    project_name: &str,
) -> (serde_json::Value, serde_json::Value) {
    let project = TestProject::new(project_name);
    let entry = project.write_app(app_source);
    let roots: HashMap<String, std::path::PathBuf> = HashMap::new();

    let mut aot_compiler = IncrementalProjectCompiler::default();
    let aot_res = aot_compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &[Target::Swift, Target::Kotlin],
            &roots,
        )
        .expect("AOT compilation should succeed");

    let mut dev_compiler = IncrementalProjectCompiler::default();
    let dev_res = dev_compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &[Target::Swift, Target::Kotlin],
            &roots,
        )
        .expect("Dev compilation should succeed");

    let aot_ir = serde_json::to_value(&aot_res[0].module).expect("serialize AOT module");
    let dev_ir = serde_json::to_value(&dev_res[0].module).expect("serialize Dev module");

    (aot_ir, dev_ir)
}

#[test]
fn navigation_duplicate_push_fixture_compiles_identically_across_modes() {
    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("tests/fixtures/navigation-v2-duplicate-push.nx");
    let source = fs::read_to_string(&fixture_path).expect("read fixture");

    let (aot_ir, dev_ir) = compile_both_modes(&source, "nav-v2-dup-push");
    assert_eq!(
        aot_ir, dev_ir,
        "AOT and Dev canonical IR must be 100% equivalent for duplicate push"
    );
}

#[test]
fn navigation_tab_back_fixture_compiles_identically_across_modes() {
    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("tests/fixtures/navigation-v2-tab-back.nx");
    let source = fs::read_to_string(&fixture_path).expect("read fixture");

    let (aot_ir, dev_ir) = compile_both_modes(&source, "nav-v2-tab-back");
    assert_eq!(
        aot_ir, dev_ir,
        "AOT and Dev canonical IR must be 100% equivalent for tab back"
    );
}

#[test]
fn navigation_deep_link_fixture_compiles_identically_across_modes() {
    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("tests/fixtures/navigation-v2-deep-link.nx");
    let source = fs::read_to_string(&fixture_path).expect("read fixture");

    let (aot_ir, dev_ir) = compile_both_modes(&source, "nav-v2-deep-link");
    assert_eq!(
        aot_ir, dev_ir,
        "AOT and Dev canonical IR must be 100% equivalent for deep link"
    );
}

#[test]
fn navigation_graph_migration_fixture_compiles_identically_across_modes() {
    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("tests/fixtures/navigation-v2-graph-migration.nx");
    let source = fs::read_to_string(&fixture_path).expect("read fixture");

    let (aot_ir, dev_ir) = compile_both_modes(&source, "nav-v2-migration");
    assert_eq!(
        aot_ir, dev_ir,
        "AOT and Dev canonical IR must be 100% equivalent for graph migration"
    );
}

#[test]
fn navigation_graph_contains_typed_routes_and_deterministic_navigators() {
    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("tests/fixtures/navigation-v2-tab-back.nx");
    let source = fs::read_to_string(&fixture_path).expect("read fixture");

    let project = TestProject::new("nav-v2-graph-check");
    let entry = project.write_app(&source);
    let roots: HashMap<String, std::path::PathBuf> = HashMap::new();
    let mut compiler = IncrementalProjectCompiler::default();
    let res = compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(&entry, &[Target::Swift], &roots)
        .expect("compilation should succeed");

    let graph = res[0].module.navigation_graph();
    assert_eq!(graph.routes.len(), 3);
    assert!(
        graph
            .find_route(&nexa_ir::RouteKey::new("TabAHome"))
            .is_some()
    );
    assert!(
        graph
            .find_route(&nexa_ir::RouteKey::new("TabADetails"))
            .is_some()
    );
    assert!(
        graph
            .find_route(&nexa_ir::RouteKey::new("TabBHome"))
            .is_some()
    );

    assert_eq!(graph.navigators.len(), 2);
    assert_eq!(graph.navigators[0].id, nexa_ir::NavigatorId::tab(0));
    assert_eq!(
        graph.navigators[0].root_route,
        nexa_ir::RouteKey::new("TabAHome")
    );
    assert_eq!(graph.navigators[1].id, nexa_ir::NavigatorId::tab(1));
    assert_eq!(
        graph.navigators[1].root_route,
        nexa_ir::RouteKey::new("TabBHome")
    );
}

#[test]
fn nested_navigation_stacks_and_tab_stacks_produce_distinct_scoped_navigators_and_deterministic_dispatch()
 {
    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("tests/fixtures/navigation-v2-tab-back.nx");
    let source = fs::read_to_string(&fixture_path).expect("read fixture");

    let project = TestProject::new("nav-v2-scoped-coordinator");
    let entry = project.write_app(&source);
    let roots: HashMap<String, std::path::PathBuf> = HashMap::new();
    let mut compiler = IncrementalProjectCompiler::default();
    let res = compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(&entry, &[Target::Swift], &roots)
        .expect("compilation should succeed");

    let graph = res[0].module.navigation_graph();
    let mut snapshot = nexa_ir::NavigationSnapshot::from_graph(&graph);

    let tab0 = nexa_ir::NavigatorId::tab(0);
    let tab1 = nexa_ir::NavigatorId::tab(1);

    assert_eq!(snapshot.navigators.get(&tab0).unwrap().entries.len(), 1);
    assert_eq!(snapshot.navigators.get(&tab1).unwrap().entries.len(), 1);

    // Push into Tab 0:
    let mut entry_counter = 0;
    let mut next_entry_id = || {
        entry_counter += 1;
        nexa_ir::EntryId::new(format!("entry_{entry_counter}"))
    };

    let push_transition = nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Push {
            navigator: tab0.clone(),
            route: nexa_ir::RouteKey::new("TabADetails"),
            arguments: vec![],
            presentation: nexa_ir::NavigationPresentation::Card,
            detents: vec![],
        },
        &mut next_entry_id,
    )
    .expect("push to tab 0 should succeed");

    assert_eq!(push_transition.affected_navigator, tab0);
    assert_eq!(snapshot.navigators.get(&tab0).unwrap().entries.len(), 2);
    // Crucial: Tab 1 must remain untouched!
    assert_eq!(snapshot.navigators.get(&tab1).unwrap().entries.len(), 1);

    // Pop Tab 0:
    let pop_transition = nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Pop {
            navigator: tab0.clone(),
        },
        &mut next_entry_id,
    )
    .expect("pop from tab 0 should succeed");

    assert_eq!(pop_transition.affected_navigator, tab0);
    assert_eq!(snapshot.navigators.get(&tab0).unwrap().entries.len(), 1);
    assert_eq!(snapshot.navigators.get(&tab1).unwrap().entries.len(), 1);

    // Attempting to pop Tab 0 again should fail with IllegalRootPop, preserving both stacks
    let pop_err = nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Pop {
            navigator: tab0.clone(),
        },
        &mut next_entry_id,
    );
    assert_eq!(pop_err, Err(nexa_ir::NavigationError::IllegalRootPop(tab0)));
    assert_eq!(snapshot.navigators.get(&tab1).unwrap().entries.len(), 1);
}

#[test]
fn nav_t01_duplicate_push_produces_isolated_entry_identities() {
    let app = nexa_ir::NavigatorId::root();
    let mut snapshot = nexa_ir::NavigationSnapshot {
        graph_version: 1,
        active_navigator: app.clone(),
        navigators: [(
            app.clone(),
            nexa_ir::NavigatorStackState {
                id: app.clone(),
                root_route: nexa_ir::RouteKey::new("HomeScreen"),
                entries: vec![nexa_ir::NavigationEntryState {
                    entry_id: nexa_ir::EntryId::new("root_entry"),
                    route: nexa_ir::RouteKey::new("HomeScreen"),
                    arguments: vec![],
                }],
            },
        )]
        .into_iter()
        .collect(),
    };

    let mut counter = 0;
    let mut next_entry_id = || {
        counter += 1;
        nexa_ir::EntryId::new(format!("entry_{counter}"))
    };

    // First push of Details(id=7)
    let t1 = nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Push {
            navigator: app.clone(),
            route: nexa_ir::RouteKey::new("Details"),
            arguments: vec![nexa_ir::Expr::Number {
                raw: "7".to_string(),
                ty: nexa_ir::NumericType::Int32,
            }],
            presentation: nexa_ir::NavigationPresentation::Card,
            detents: vec![],
        },
        &mut next_entry_id,
    )
    .expect("first push succeeds");

    // Second push of same Details(id=7)
    let t2 = nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Push {
            navigator: app.clone(),
            route: nexa_ir::RouteKey::new("Details"),
            arguments: vec![nexa_ir::Expr::Number {
                raw: "7".to_string(),
                ty: nexa_ir::NumericType::Int32,
            }],
            presentation: nexa_ir::NavigationPresentation::Card,
            detents: vec![],
        },
        &mut next_entry_id,
    )
    .expect("second push succeeds");

    let entry1_id = snapshot.navigators.get(&app).unwrap().entries[1]
        .entry_id
        .clone();
    let entry2_id = snapshot.navigators.get(&app).unwrap().entries[2]
        .entry_id
        .clone();
    assert_eq!(snapshot.navigators.get(&app).unwrap().entries.len(), 3);
    assert_ne!(
        entry1_id, entry2_id,
        "Duplicate pushes must have distinct EntryIds"
    );
    assert_eq!(t1.affected_navigator, app);
    assert_eq!(t2.affected_navigator, app);

    // Pop once removes only top entry (entry 2)
    let pop_t = nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Pop {
            navigator: app.clone(),
        },
        &mut next_entry_id,
    )
    .expect("pop succeeds");

    let entries_after_pop = &snapshot.navigators.get(&app).unwrap().entries;
    assert_eq!(entries_after_pop.len(), 2);
    assert_eq!(entries_after_pop[1].entry_id, entry1_id);
    assert_eq!(pop_t.affected_navigator, app);
}

#[test]
fn nav_t03_tab_histories_survive_switching_and_back_only_affects_active_tab() {
    let tab0 = nexa_ir::NavigatorId::tab(0);
    let tab1 = nexa_ir::NavigatorId::tab(1);

    let mut snapshot = nexa_ir::NavigationSnapshot {
        graph_version: 1,
        active_navigator: tab0.clone(),
        navigators: [
            (
                tab0.clone(),
                nexa_ir::NavigatorStackState {
                    id: tab0.clone(),
                    root_route: nexa_ir::RouteKey::new("Tab0Home"),
                    entries: vec![nexa_ir::NavigationEntryState {
                        entry_id: nexa_ir::EntryId::new("tab0_root"),
                        route: nexa_ir::RouteKey::new("Tab0Home"),
                        arguments: vec![],
                    }],
                },
            ),
            (
                tab1.clone(),
                nexa_ir::NavigatorStackState {
                    id: tab1.clone(),
                    root_route: nexa_ir::RouteKey::new("Tab1Home"),
                    entries: vec![nexa_ir::NavigationEntryState {
                        entry_id: nexa_ir::EntryId::new("tab1_root"),
                        route: nexa_ir::RouteKey::new("Tab1Home"),
                        arguments: vec![],
                    }],
                },
            ),
        ]
        .into_iter()
        .collect(),
    };

    let mut counter = 0;
    let mut next_entry_id = || {
        counter += 1;
        nexa_ir::EntryId::new(format!("entry_{counter}"))
    };

    // Push 2 screens into Tab 0 (depth 3)
    for i in 1..=2 {
        nexa_ir::reduce_navigation_command(
            &mut snapshot,
            nexa_ir::NavigationCommand::Push {
                navigator: tab0.clone(),
                route: nexa_ir::RouteKey::new(format!("Tab0Screen{i}")),
                arguments: vec![],
                presentation: nexa_ir::NavigationPresentation::Card,
                detents: vec![],
            },
            &mut next_entry_id,
        )
        .unwrap();
    }
    assert_eq!(snapshot.navigators.get(&tab0).unwrap().entries.len(), 3);
    assert_eq!(snapshot.navigators.get(&tab1).unwrap().entries.len(), 1);

    // Switch to Tab 1
    nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::SelectTab {
            navigator: tab1.clone(),
        },
        &mut next_entry_id,
    )
    .unwrap();
    assert_eq!(snapshot.active_navigator, tab1);

    // Push 1 screen into Tab 1 (depth 2)
    nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Push {
            navigator: tab1.clone(),
            route: nexa_ir::RouteKey::new("Tab1Details"),
            arguments: vec![],
            presentation: nexa_ir::NavigationPresentation::Card,
            detents: vec![],
        },
        &mut next_entry_id,
    )
    .unwrap();
    assert_eq!(snapshot.navigators.get(&tab1).unwrap().entries.len(), 2);
    // Tab 0 must still be at depth 3!
    assert_eq!(snapshot.navigators.get(&tab0).unwrap().entries.len(), 3);

    // Pop Tab 1
    nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Pop {
            navigator: tab1.clone(),
        },
        &mut next_entry_id,
    )
    .unwrap();
    assert_eq!(snapshot.navigators.get(&tab1).unwrap().entries.len(), 1);
    assert_eq!(snapshot.navigators.get(&tab0).unwrap().entries.len(), 3);

    // Switch back to Tab 0 and verify depth 3 preserved
    nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::SelectTab {
            navigator: tab0.clone(),
        },
        &mut next_entry_id,
    )
    .unwrap();
    assert_eq!(snapshot.active_navigator, tab0);
    assert_eq!(snapshot.navigators.get(&tab0).unwrap().entries.len(), 3);

    // Pop Tab 0 -> depth becomes 2
    nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Pop {
            navigator: tab0.clone(),
        },
        &mut next_entry_id,
    )
    .unwrap();
    assert_eq!(snapshot.navigators.get(&tab0).unwrap().entries.len(), 2);
}

#[test]
fn nav_t05_mutation_test_double_pop_and_wrong_tab_dispatch_rejected() {
    let tab0 = nexa_ir::NavigatorId::tab(0);
    let mut snapshot = nexa_ir::NavigationSnapshot {
        graph_version: 1,
        active_navigator: tab0.clone(),
        navigators: [(
            tab0.clone(),
            nexa_ir::NavigatorStackState {
                id: tab0.clone(),
                root_route: nexa_ir::RouteKey::new("Tab0Home"),
                entries: vec![nexa_ir::NavigationEntryState {
                    entry_id: nexa_ir::EntryId::new("tab0_root"),
                    route: nexa_ir::RouteKey::new("Tab0Home"),
                    arguments: vec![],
                }],
            },
        )]
        .into_iter()
        .collect(),
    };

    let mut next_entry_id = || nexa_ir::EntryId::new("id");

    // Root pop mutation fails
    let err = nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Pop {
            navigator: tab0.clone(),
        },
        &mut next_entry_id,
    );
    assert_eq!(err, Err(nexa_ir::NavigationError::IllegalRootPop(tab0)));

    // Unknown navigator mutation fails
    let unknown = nexa_ir::NavigatorId::tab(99);
    let err2 = nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Pop {
            navigator: unknown.clone(),
        },
        &mut next_entry_id,
    );
    assert_eq!(
        err2,
        Err(nexa_ir::NavigationError::NavigatorNotFound(unknown))
    );
}

#[test]
fn nav_t02_home_to_details_a_details_b_back_twice_preserves_root() {
    let nav = nexa_ir::NavigatorId::root();
    let mut snapshot = nexa_ir::NavigationSnapshot {
        graph_version: 1,
        active_navigator: nav.clone(),
        navigators: [(
            nav.clone(),
            nexa_ir::NavigatorStackState {
                id: nav.clone(),
                root_route: nexa_ir::RouteKey::new("Home"),
                entries: vec![nexa_ir::NavigationEntryState {
                    entry_id: nexa_ir::EntryId::new("home_root"),
                    route: nexa_ir::RouteKey::new("Home"),
                    arguments: vec![],
                }],
            },
        )]
        .into_iter()
        .collect(),
    };

    let mut counter = 0;
    let mut next_entry_id = || {
        counter += 1;
        nexa_ir::EntryId::new(format!("entry_{counter}"))
    };

    // Home -> Details A
    nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Push {
            navigator: nav.clone(),
            route: nexa_ir::RouteKey::new("DetailsA"),
            arguments: vec![],
            presentation: nexa_ir::NavigationPresentation::Card,
            detents: vec![],
        },
        &mut next_entry_id,
    )
    .unwrap();

    // Details A -> Details B
    nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Push {
            navigator: nav.clone(),
            route: nexa_ir::RouteKey::new("DetailsB"),
            arguments: vec![],
            presentation: nexa_ir::NavigationPresentation::Card,
            detents: vec![],
        },
        &mut next_entry_id,
    )
    .unwrap();

    let stack = snapshot.navigators.get(&nav).unwrap();
    assert_eq!(stack.entries.len(), 3);
    assert_eq!(
        stack.entries.last().unwrap().route,
        nexa_ir::RouteKey::new("DetailsB")
    );

    // Back once -> Details A
    let t1 = nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Pop {
            navigator: nav.clone(),
        },
        &mut next_entry_id,
    )
    .unwrap();
    assert_eq!(t1.new_top, Some(nexa_ir::EntryId::new("entry_1")));
    assert_eq!(snapshot.navigators.get(&nav).unwrap().entries.len(), 2);

    // Back twice -> Home (Root)
    let t2 = nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Pop {
            navigator: nav.clone(),
        },
        &mut next_entry_id,
    )
    .unwrap();
    assert_eq!(t2.new_top, Some(nexa_ir::EntryId::new("home_root")));
    assert_eq!(snapshot.navigators.get(&nav).unwrap().entries.len(), 1);

    // Third pop must be rejected (cannot drop root)
    let t3_err = nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Pop {
            navigator: nav.clone(),
        },
        &mut next_entry_id,
    );
    assert_eq!(t3_err, Err(nexa_ir::NavigationError::IllegalRootPop(nav)));
}

#[test]
fn nav_t04_and_t08_reset_and_pop_to_conformance() {
    let nav = nexa_ir::NavigatorId::root();
    let mut snapshot = nexa_ir::NavigationSnapshot {
        graph_version: 1,
        active_navigator: nav.clone(),
        navigators: [(
            nav.clone(),
            nexa_ir::NavigatorStackState {
                id: nav.clone(),
                root_route: nexa_ir::RouteKey::new("Home"),
                entries: vec![nexa_ir::NavigationEntryState {
                    entry_id: nexa_ir::EntryId::new("root_entry"),
                    route: nexa_ir::RouteKey::new("Home"),
                    arguments: vec![],
                }],
            },
        )]
        .into_iter()
        .collect(),
    };

    let mut counter = 0;
    let mut next_entry_id = || {
        counter += 1;
        nexa_ir::EntryId::new(format!("e_{counter}"))
    };

    // Push 3 screens
    for name in &["Screen1", "Screen2", "Screen3"] {
        nexa_ir::reduce_navigation_command(
            &mut snapshot,
            nexa_ir::NavigationCommand::Push {
                navigator: nav.clone(),
                route: nexa_ir::RouteKey::new(*name),
                arguments: vec![],
                presentation: nexa_ir::NavigationPresentation::Card,
                detents: vec![],
            },
            &mut next_entry_id,
        )
        .unwrap();
    }
    assert_eq!(snapshot.navigators.get(&nav).unwrap().entries.len(), 4);

    // PopTo Screen1 (entry "e_1", non-inclusive) -> stack becomes [root, Screen1]
    nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::PopTo {
            navigator: nav.clone(),
            entry: nexa_ir::EntryId::new("e_1"),
            inclusive: false,
        },
        &mut next_entry_id,
    )
    .unwrap();
    assert_eq!(snapshot.navigators.get(&nav).unwrap().entries.len(), 2);
    assert_eq!(
        snapshot
            .navigators
            .get(&nav)
            .unwrap()
            .entries
            .last()
            .unwrap()
            .entry_id,
        nexa_ir::EntryId::new("e_1")
    );

    // PopTo invalid entry must fail with EntryNotFound (NAV-T16)
    let missing_entry = nexa_ir::EntryId::new("non_existent");
    let err = nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::PopTo {
            navigator: nav.clone(),
            entry: missing_entry.clone(),
            inclusive: false,
        },
        &mut next_entry_id,
    );
    assert_eq!(
        err,
        Err(nexa_ir::NavigationError::EntryNotFound(missing_entry))
    );

    // Reset stack (NAV-T08) -> replaces entire stack with single new root
    let reset_transition = nexa_ir::reduce_navigation_command(
        &mut snapshot,
        nexa_ir::NavigationCommand::Reset {
            navigator: nav.clone(),
            route: nexa_ir::RouteKey::new("NewLanding"),
            arguments: vec![],
        },
        &mut next_entry_id,
    )
    .unwrap();
    assert_eq!(snapshot.navigators.get(&nav).unwrap().entries.len(), 1);
    assert_eq!(
        snapshot.navigators.get(&nav).unwrap().entries[0].route,
        nexa_ir::RouteKey::new("NewLanding")
    );
    assert_eq!(reset_transition.affected_navigator, nav);
}

#[test]
fn navigation_commands_generate_valid_native_swift_and_compose_output() {
    let module = nexa_ir::Module {
        widgets: vec![],
        app_name: "NavCmdApp".to_owned(),
        plugins: vec![],
        plugin_assets: vec![],
        enums: vec![],
        structs: vec![],
        functions: vec![],
        background_tasks: vec![],
        globals: vec![],
        states: vec![],
        screens: vec![
            nexa_ir::Screen {
                id: nexa_ir::ScreenId(0),
                name: "Home".to_owned(),
                parameters: vec![],
                return_type: None,
                states: vec![],
                body: vec![nexa_ir::Node::Button {
                    label: nexa_ir::Expr::String("GoDetails".to_owned()),
                    icon: None,
                    loading: None,
                    disabled: None,
                    style: None,
                    size: None,
                    shape: None,
                    tint: None,
                    glass: false,
                    accessibility_label: None,
                    actions: vec![
                        nexa_ir::Action::NavigationCommand(Box::new(
                            nexa_ir::NavigationCommand::Push {
                                navigator: nexa_ir::NavigatorId::new("app"),
                                route: nexa_ir::RouteKey::new("Details"),
                                arguments: vec![nexa_ir::Expr::String("item_123".to_owned())],
                                presentation: nexa_ir::NavigationPresentation::Card,
                                detents: vec![],
                            },
                        )),
                        nexa_ir::Action::NavigationCommand(Box::new(
                            nexa_ir::NavigationCommand::Pop {
                                navigator: nexa_ir::NavigatorId::new("app"),
                            },
                        )),
                        nexa_ir::Action::NavigationCommand(Box::new(
                            nexa_ir::NavigationCommand::PopCount {
                                navigator: nexa_ir::NavigatorId::new("app"),
                                count: nexa_ir::Expr::Number {
                                    raw: "2".to_owned(),
                                    ty: nexa_ir::NumericType::Int32,
                                },
                            },
                        )),
                        nexa_ir::Action::NavigationCommand(Box::new(
                            nexa_ir::NavigationCommand::PopToRoot {
                                navigator: nexa_ir::NavigatorId::new("app"),
                            },
                        )),
                        nexa_ir::Action::NavigationCommand(Box::new(
                            nexa_ir::NavigationCommand::PopToRoute {
                                navigator: nexa_ir::NavigatorId::new("app"),
                                route: nexa_ir::RouteKey::new("Details"),
                            },
                        )),
                        nexa_ir::Action::NavigationCommand(Box::new(
                            nexa_ir::NavigationCommand::PopTo {
                                navigator: nexa_ir::NavigatorId::new("app"),
                                entry: nexa_ir::EntryId::new("entry_abc"),
                                inclusive: false,
                            },
                        )),
                        nexa_ir::Action::NavigationCommand(Box::new(
                            nexa_ir::NavigationCommand::ReplaceTop {
                                navigator: nexa_ir::NavigatorId::new("app"),
                                route: nexa_ir::RouteKey::new("Details"),
                                arguments: vec![nexa_ir::Expr::String("item_456".to_owned())],
                            },
                        )),
                        nexa_ir::Action::NavigationCommand(Box::new(
                            nexa_ir::NavigationCommand::Reset {
                                navigator: nexa_ir::NavigatorId::new("app"),
                                route: nexa_ir::RouteKey::new("Details"),
                                arguments: vec![],
                            },
                        )),
                        nexa_ir::Action::NavigationCommand(Box::new(
                            nexa_ir::NavigationCommand::SelectTab {
                                navigator: nexa_ir::NavigatorId::new("tab_profile"),
                            },
                        )),
                        nexa_ir::Action::NavigationCommand(Box::new(
                            nexa_ir::NavigationCommand::OpenExternalRoute {
                                uri: "https://example.com/item".to_owned(),
                            },
                        )),
                    ],
                }],
                status_bar: None,
                on_appear: None,
                on_appear_async: false,
                on_disappear: None,
                on_focus: None,
                on_blur: None,
                navigation_title: None,
            },
            nexa_ir::Screen {
                id: nexa_ir::ScreenId(1),
                name: "Details".to_owned(),
                parameters: vec![nexa_ir::FunctionParameter {
                    name: "itemId".to_owned(),
                    ty: nexa_ir::Type::String,
                }],
                return_type: None,
                states: vec![],
                body: vec![],
                status_bar: None,
                on_appear: None,
                on_appear_async: false,
                on_disappear: None,
                on_focus: None,
                on_blur: None,
                navigation_title: None,
            },
        ],
        components: vec![],
        body: vec![nexa_ir::Node::NavigationStack {
            root: nexa_ir::ScreenId(0),
            arguments: vec![],
            show_navigation_bar: false,
            title_mode: nexa_ir::NavigationTitleMode::Inline,
            title_alignment: nexa_ir::NavigationTitleAlignment::Automatic,
            transition: None,
            animation: None,
        }],
        status_bar: None,
        direction: None,
        on_appear: None,
        on_appear_async: false,
        on_disappear: None,
        on_active: None,
        on_inactive: None,
        on_background: None,
    };

    let swift_code = nexa_backend_swift::SwiftBackend.generate(&module);
    assert!(swift_code.contains(
        "nexaNavigationPath.wrappedValue.append(NexaNavigationRoute.screen1(UUID(), \"item_123\", nil, nil, nil))"
    ));
    assert!(swift_code.contains("if !nexaNavigationPath.wrappedValue.isEmpty { nexaNavigationPath.wrappedValue.removeLast() }"));
    assert!(swift_code.contains("let nexaPopCount = min(Int(max(0,"));
    assert!(swift_code.contains("removeLast(nexaPopCount)"));
    assert!(swift_code.contains("lastIndex(where: { $0.routeKey == \"Details\" })"));
    assert!(swift_code.contains("firstIndex(where: { \"\\($0.identity)\" == \"entry_abc\" })"));
    assert!(swift_code.contains("var identity: UUID"));
    assert!(swift_code.contains("nexaNavigationPath.wrappedValue.removeAll()"));
    assert!(swift_code.contains("NotificationCenter.default.post(name: NSNotification.Name(\"NexaSelectTab\"), object: \"tab_profile\")"));
    assert!(swift_code.contains(
        "if let url = URL(string: \"https://example.com/item\") { UIApplication.shared.open(url) }"
    ));

    let kotlin_code = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(kotlin_code.contains(
        "navController.navigate(\"nexa_screen_1\" + \"/\" + Uri.encode(\"item_123\".toString()))"
    ));
    assert!(kotlin_code.contains("navController.popBackStack()"));
    assert!(kotlin_code.contains("repeat(minOf(maxOf(0, (2).toInt())"));
    assert!(
        kotlin_code.contains(
            "val nexaTargetDestinationId = navController.currentBackStack.value.lastOrNull"
        )
    );
    assert!(kotlin_code.contains(
        "navController.navigate(\"nexa_screen_1\") { popUpTo(navController.graph.startDestinationId) { inclusive = false } }"
    ));
    assert!(kotlin_code.contains("NexaRuntime.selectTab(\"tab_profile\")"));
    assert!(kotlin_code.contains("navController.context.startActivity"));
}

#[test]
fn kotlin_emits_runtime_support_for_navigation_without_unrelated_capabilities() {
    let source = r#"
        struct Ticket {
            id: Int32,
        }

        app StandaloneRoutes {
            screen Home {
                Button("Open") {
                    Navigation.push(Details(Ticket(42)))
                }
            }

            screen Details(ticket: Ticket) {
                Text("Ticket ${ticket.id}")
            }

            NavigationStack(root: Home)
        }
    "#;
    let project = TestProject::new("navigation_runtime_unit");
    let entry = project.write_app(source);
    let module = nexa_compiler::compile_file_for_target(&entry, Target::Kotlin)
        .expect("compile route fixture");
    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(kotlin.contains("NexaRuntime.putRouteArg("));
    assert!(kotlin.contains("NexaRuntime.getRouteArg<"));
    assert!(kotlin.contains("public object NexaRuntime"));
    assert!(kotlin.contains("public fun putRouteArg("));

    let scalar_source = source
        .replace("Details(Ticket(42))", "Details(42)")
        .replace("ticket: Ticket", "ticket: Int32")
        .replace("${ticket.id}", "$ticket");
    let entry = project.write_app(&scalar_source);
    let module = nexa_compiler::compile_file_for_target(&entry, Target::Kotlin)
        .expect("compile scalar fixture");
    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(!kotlin.contains("NexaRuntime.putRouteArg("));
    assert!(!kotlin.contains("NexaRuntime.getRouteArg<"));
    assert!(!kotlin.contains("NexaRouteArgs"));
}

#[test]
fn kotlin_emits_tab_listener_runtime_without_screen_parameters_or_api_calls() {
    let source = r#"
        app StandaloneTabs {
            AppBottomBar {
                Tab(index: 0, label: "Home", icon: Icons.system.home) {
                    Text("Home")
                }
                Tab(index: 1, label: "Saved", icon: Icons.system.star) {
                    Text("Saved")
                }
            }
        }
    "#;
    let project = TestProject::new("tab_runtime_unit");
    let entry = project.write_app(source);
    let module = nexa_compiler::compile_file_for_target(&entry, Target::Kotlin)
        .expect("compile tabs fixture");
    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(kotlin.contains("NexaRuntime.registerTabListener"));
    assert!(kotlin.contains("public object NexaRuntime"));
    assert!(kotlin.contains("public fun registerTabListener("));
}

#[test]
fn phase1_navigation_optimizations_and_imperative_api_lower_across_targets() {
    let source = r#"
        struct Order {
            id: Int32,
            customer: String,
            note: String?,
        }

        app StoreApp {
            state cartCount: Int32 = 2
            state unusedCounter: Int32 = 0

            screen OrdersHome {
                Column(gap: 12) {
                    Text("Cart: $cartCount")
                    Button("Open Order") {
                        Navigation.push(OrderDetail(Order(42, "Nina", null), true))
                    }
                    Button("Jump to Cart") {
                        Navigation.selectTab(1)
                    }
                }
            }

            screen OrderDetail(order: Order, highlight: Bool) {
                Column(gap: 12) {
                    Text("Customer: ${order.customer}")
                    Button("Complete") {
                        Navigation.replace(Receipt(order.id))
                    }
                    Button("Pop Root") {
                        if Navigation.canGoBack() {
                            Navigation.popToRoot()
                        }
                    }
                }
            }

            screen Receipt(orderId: Int32) {
                Column(gap: 12) {
                    Text("Paid #$orderId")
                    Button("Pop 2") {
                        Navigation.pop(2)
                    }
                    Button("Pop To Home") {
                        Navigation.popTo(OrdersHome)
                    }
                    Button("Reset") {
                        Navigation.reset(OrdersHome)
                    }
                }
            }

            screen MainTabs {
                AppBottomBar {
                    Tab(index: 3, label: "Orders", icon: Icons.system.home) {
                        NavigationStack(root: OrdersHome)
                    }
                    Tab(
                        label: "Cart",
                        icon: Icons.system.star,
                        badge: cartCount > 0 ? "$cartCount" : null
                    ) {
                        Text("Items: $cartCount")
                    }
                }
            }


                NavigationStack(root: MainTabs)

        }
    "#;

    let project = TestProject::new("phase1_nav_test");
    let entry = project.write_app(source);
    let swift_module =
        nexa_compiler::compile_file_for_target(&entry, Target::Swift).expect("compile for Swift");
    let kotlin_module =
        nexa_compiler::compile_file_for_target(&entry, Target::Kotlin).expect("compile for Kotlin");

    let swift_code = nexa_backend_swift::SwiftBackend.generate(&swift_module);
    assert!(swift_code.contains("Order: Equatable, Hashable, Sendable"));
    assert!(swift_code.contains("NexaAutoTabHost(initialSelection: 3)"));
    assert!(swift_code.contains("var routeKey: String"));
    assert!(swift_code.contains("nexaNavigationPath.wrappedValue.removeAll()"));
    assert!(swift_code.contains("(!nexaNavigationPath.wrappedValue.isEmpty)"));
    assert!(swift_code.contains("nexaPopCount"));
    // State pruning: Receipt (NexaScreen2) does not touch cartCount or unusedCounter
    let receipt_idx = swift_code
        .find("struct NexaScreen2: View")
        .expect("NexaScreen2 must be emitted");
    let receipt_end = swift_code[receipt_idx..]
        .find("\n}\n")
        .map(|off| receipt_idx + off)
        .unwrap_or(swift_code.len());
    let receipt_struct = &swift_code[receipt_idx..receipt_end];
    assert!(
        !receipt_struct.contains("nexa_cartCount"),
        "Receipt should not receive unused app state cartCount"
    );
    assert!(
        !receipt_struct.contains("nexa_unusedCounter"),
        "Receipt should not receive unused app state unusedCounter"
    );

    let kotlin_code = nexa_backend_kotlin::KotlinBackend.generate(&kotlin_module);
    assert!(kotlin_code.contains("NexaRouteArgs1"));
    assert!(kotlin_code.contains("NexaRuntime.putRouteArg("));
    assert!(kotlin_code.contains("NexaRuntime.getRouteArg<NexaRouteArgs1>"));
    assert!(kotlin_code.contains("VisitedTabs"));
    assert!(kotlin_code.contains("mutableIntStateOf(3)"));
    assert!(kotlin_code.contains("LocalNexaTabActive provides"));
    assert!(kotlin_code.contains("navController.enableOnBackPressed(nexaTabActive)"));
    assert!(kotlin_code.contains("(navController.previousBackStackEntry != null)"));
    assert!(
        kotlin_code
            .contains("val nexaRootEntryId = navController.currentBackStack.value.firstOrNull")
    );
    assert!(kotlin_code.contains("while (navController.currentBackStack.value.lastOrNull"));
    assert!(kotlin_code.contains("NexaRuntime.selectTab("));
}

#[test]
fn deep_links_and_platform_specific_custom_tab_bar_work_in_new_navigation() {
    let source = r#"
        struct Payload {
            id: Int32,
        }

        app DeepLinkAndTabApp {
            state tab: Int32 = 0

            screen Home {
                AppBottomBar(selected: tab) {
                    Tab(label: "Home", icon: Icons.system.home) {
                        Button("Open Status") {
                            Navigation.push(OrderStatus(77, "shipped"))
                        }
                    }
                    Tab(label: "Payload", icon: Icons.system.star) {
                        Button("Open Payload") {
                            Navigation.push(PayloadDetail(Payload(9)))
                        }
                    }
                    TabBar {
                        platform android {
                            Row(gap: 12) {
                                Button("Home") { tab = 0 }
                                Button("Payload") { tab = 1 }
                            }
                        }
                    }
                }
            }

            screen OrderStatus(orderId: Int32, status: String) {
                Text("Order #$orderId: $status")
            }

            screen PayloadDetail(payload: Payload) {
                Text("Payload #${payload.id}")
            }


                NavigationStack(root: Home)

        }
    "#;

    let project = TestProject::new("deeplink_and_platform_tabbar_test");
    let entry = project.write_app(source);
    let swift_module =
        nexa_compiler::compile_file_for_target(&entry, Target::Swift).expect("compile for Swift");
    let kotlin_module =
        nexa_compiler::compile_file_for_target(&entry, Target::Kotlin).expect("compile for Kotlin");

    let swift_code = nexa_backend_swift::SwiftBackend.generate(&swift_module);
    // Deep link dispatch exists for scalar OrderStatus, and safely skips PayloadDetail
    assert!(swift_code.contains(".onOpenURL { url in"));
    assert!(swift_code.contains("case \"order-status\":"));
    assert!(!swift_code.contains("case \"payload-detail\":"));
    // iOS gets native TabView because TabBar { android { ... } } pruned to None
    assert!(swift_code.contains("adaptiveStyle: true"));
    assert!(!swift_code.contains("NexaAppBottomBarSafeAreaPrimitive()"));

    let kotlin_code = nexa_backend_kotlin::KotlinBackend.generate(&kotlin_module);
    // Android deep link dispatch handles scalar OrderStatus, skips PayloadDetail
    assert!(kotlin_code.contains("segments[0].equals(\"order-status\", ignoreCase = true)"));
    assert!(!kotlin_code.contains("segments[0].equals(\"payload-detail\", ignoreCase = true)"));
    // Android gets custom TabBar
    assert!(kotlin_code.contains("showNavigationSuite = false,"));
}

#[test]
fn navigation_title_i18n_toolbar_searchable_and_no_implicit_title() {
    let source = r##"
        app NavPhase2App {
            screen Home {
                Text("No title here")
                Button("Open Order") {
                    Navigation.push(OrderDetail("42"))
                }
            }

            screen OrderDetail(orderId: String) {
                state query: String = ""
                NavigationTitle(
                    "Order #$orderId",
                    comment: "Order screen title",
                    subtitle: "Processing",
                    mode: Inline,
                    alignment: Leading,
                    searchable: query,
                    searchPrompt: "Filter items",
                    hideBackButton: true,
                    background: "#FFFFFF",
                    tint: "#111111"
                ) {
                    Toolbar(placement: Trailing) {
                        Button("Share") { }
                    }
                }
                Text("Items for $query")
            }


                NavigationStack(root: Home)

        }
    "##;

    let project = TestProject::new("nav_phase2_title_test");
    let entry = project.write_app(source);
    let module = nexa_compiler::compile_file(&entry).expect("compile Phase 2 navigation");
    assert!(module.screens[0].navigation_title.is_none());
    let nav_title = module.screens[1]
        .navigation_title
        .as_ref()
        .expect("OrderDetail has NavigationTitle");
    assert!(matches!(
        nav_title.title.as_ref(),
        Some(nexa_ir::Expr::LocalizedText {
            comment: Some(comment),
            ..
        }) if comment == "Order screen title"
    ));
    assert_eq!(nav_title.searchable.as_deref(), Some("query"));
    assert_eq!(
        nav_title.hide_back_button,
        nexa_ir::BoolExpression::Static(true)
    );
    assert_eq!(nav_title.toolbars.len(), 1);

    let swift = nexa_backend_swift::SwiftBackend.generate(&module);
    assert!(swift.contains(".toolbar(.hidden, for: .navigationBar)"));
    assert!(swift.contains("hideBackButton: true"));
    assert!(swift.contains(".searchable(text: $nexa_query, prompt: Text("));
    assert!(swift.contains(".toolbarBackground("));
    assert!(swift.contains(".tint("));

    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(kotlin.contains("showBackButton = !nexaIsRoot && !true,"));
    assert!(kotlin.contains("searchQuery = nexa_query,"));
    assert!(kotlin.contains("onSearchQueryChange = { nexa_query = it },"));
    assert!(kotlin.contains("barBackground = "));
    assert!(kotlin.contains("barTint = "));
}

#[test]
fn navigation_title_back_title_is_rendered_on_both_native_back_controls() {
    let source = r#"
        app BackTitleApp {
            screen Home {
                NavigationTitle("Home")
                Button("Open details") { Navigation.push(Details) }
            }
            screen Details {
                NavigationTitle("Details", backTitle: "Back")
                Text("Details")
            }
             NavigationStack(root: Home)
        }
    "#;
    let project = TestProject::new("navigation_title_back_title");
    let entry = project.write_app(source);
    let module = nexa_compiler::compile_file(&entry).expect("compile back title");
    let back_title = module.screens[1]
        .navigation_title
        .as_ref()
        .and_then(|title| title.back_title.as_ref());
    assert!(matches!(
        back_title,
        Some(nexa_ir::Expr::LocalizedText { value, .. })
            if matches!(value.as_ref(), nexa_ir::Expr::String(value) if value == "Back")
    ));

    let swift = nexa_backend_swift::SwiftBackend.generate(&module);
    assert!(swift.contains("backTitle: ") && swift.contains("\"Back\""));
    assert!(swift.contains("Image(systemName: \"chevron.backward\")"));
    assert!(swift.contains("Text(backTitle)"));

    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(kotlin.contains("backTitle = "));
    assert!(kotlin.contains("val visibleBackTitle = backTitle?.takeIf(String::isNotEmpty)"));
    assert!(kotlin.contains(
        "androidx.compose.material3.Text(\n                                visibleBackTitle,"
    ));
}

#[test]
fn standalone_toolbar_outside_navigation_title_or_tab_is_rejected() {
    let source = r#"
        app BadToolbar {
            screen Home {
                Toolbar(placement: Trailing) {
                    Button("Save") { }
                }
                Text("Home")
            }

                NavigationStack(root: Home)

        }
    "#;
    let project = TestProject::new("standalone_toolbar_rejected");
    let entry = project.write_app(source);
    let err = nexa_compiler::compile_file(&entry).expect_err("standalone Toolbar must fail");
    assert!(
        err.to_string().contains(
            "Toolbar is only allowed inside `NavigationTitle` or an `AppBottomBar` `Tab`"
        ),
        "unexpected error: {err}"
    );
}

#[test]
fn on_focus_and_on_blur_lower_and_codegen_for_both_targets() {
    let source = r#"
        app FocusLifecycleApp {
            screen Home {
                state focusCount: Int32 = 0
                onFocus {
                    focusCount = focusCount + 1
                }
                onBlur {
                    focusCount = focusCount + 10
                }
                Text("Count: $focusCount")
            }

                NavigationStack(root: Home)

        }
    "#;
    let project = TestProject::new("focus_blur_lifecycle");
    let entry = project.write_app(source);
    let module = nexa_compiler::compile_file(&entry).expect("compile onFocus/onBlur");
    assert!(module.screens[0].on_focus.is_some());
    assert!(module.screens[0].on_blur.is_some());

    let swift = nexa_backend_swift::SwiftBackend.generate(&module);
    assert!(swift.contains(".onAppear {"));
    assert!(swift.contains("nexaNavigationActivity.activeRouteIdentity == nexaRouteIdentity"));
    assert!(swift.contains(".onChange(of: nexaNavigationActivity.activeRouteIdentity)"));

    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(kotlin.contains("nexaScreenFocusState"));
    assert!(kotlin.contains("LocalNexaTabActive.current"));
    assert!(kotlin.contains("currentBackStackEntryAsState().value?.id == nexaBackStackEntry.id"));
    assert!(kotlin.contains("if (nexaScreenIsActive) {"));
    assert!(!kotlin.contains("Lifecycle.Event.ON_RESUME"));
    assert!(!kotlin.contains("Lifecycle.Event.ON_PAUSE"));
}

#[test]
fn phase3_modal_presentations_inline_bottom_sheet_and_bottom_bar_behaviors() {
    let source = r#"
        app PlayerPhase3App {
            state showQuickFilter: Bool = false

            screen Library {
                NavigationTitle("Library", mode: Large) {
                    Toolbar(placement: Trailing) {
                        Button("Filter") { showQuickFilter = true }
                    }
                }

                Column(gap: 12, padding: 16) {
                    NavigationLink(destination: QueueScreen, presentation: Sheet, detents: [0.5, 0.9]) {
                        Text("Open Queue Link")
                    }
                    Button("Open Queue Sheet") {
                        Navigation.push(QueueScreen, presentation: Sheet, detents: [0.5, 0.9])
                    }
                    Button("Open Now Playing") {
                        Navigation.push(NowPlaying("t9"), presentation: FullScreen)
                    }
                }

                BottomSheet(isPresented: showQuickFilter, contentSized: true) {
                    Column(gap: 12, padding: 16) {
                        Text("Sort by")
                        Button("Done") { showQuickFilter = false }
                    }
                }
            }

            screen QueueScreen {
                NavigationTitle("Up Next") {
                    Toolbar(placement: Trailing) {
                        Button("Close") { Navigation.back() }
                    }
                }
                Text("Queued tracks")
            }

            screen NowPlaying(trackId: String) {
                Column(padding: 16) {
                    Text("Playing $trackId")
                    Button("Close") { Navigation.back() }
                }
            }


                AppBottomBar(
                    hideWhenPushed: true,
                    reselectToRoot: true,
                    minimizeOnScroll: true
                ) {
                    Tab(label: "Library", icon: Icons.system.home) {
                        NavigationStack(root: Library)
                    }
                }

        }
    "#;

    let project = TestProject::new("phase3_nav_and_sheet");
    let entry = project.write_app(source);
    let module = nexa_compiler::compile_file(&entry).expect("compile Phase 3 app");

    let swift = nexa_backend_swift::SwiftBackend.generate(&module);
    assert!(swift.contains("nexaPresentSheet.wrappedValue = NexaPresentedRoute("));
    assert!(swift.contains("nexaPresentFullScreen.wrappedValue = NexaPresentedRoute("));
    assert!(swift.contains("NexaModalPresentationModifier"));
    assert!(swift.contains("externalPresented: $nexa_showQuickFilter"));
    assert!(swift.contains("minimizeOnScroll: true"));
    assert!(swift.contains(".environment(\\.nexaHideTabBarWhenPushed, true)"));

    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(kotlin.contains("presentation = \"Sheet\""));
    assert!(kotlin.contains("presentation = \"FullScreen\""));
    assert!(kotlin.contains("NexaBottomSheetPrimitive("));
    assert!(
        kotlin.contains("onExternalPresentedChange = { if (!it) nexaModalRoute.value = null }")
    );
    assert!(kotlin.contains("externalPresented = nexa_showQuickFilter"));
    assert!(kotlin.contains("onExternalPresentedChange = { nexa_showQuickFilter = it }"));
    assert!(kotlin.contains("else nexaModalDismiss?.invoke()"));
}

#[test]
fn native_overlay_callbacks_keep_write_only_state_and_capture_screen_bindings() {
    let source = r##"
        app OverlayCallbackApp {
            state showSheet: Bool = false
            state dismissed: Bool = false
            state keyboardHeight: Float64 = 0
            state titleTint: String = "#224466"

            screen Details {
                NavigationTitle("Details", tint: titleTint)
                KeyboardAware {
                    Text("Details")
                }.onShow { event ->
                    keyboardHeight = event.height
                }
                BottomSheet(isPresented: showSheet, contentSized: true) {
                    Text("Details sheet")
                }.onDismiss {
                    dismissed = true
                }
            }


                NavigationStack(root: Details)

        }
    "##;
    let project = TestProject::new("overlay_callback_bindings");
    let entry = project.write_app(source);
    for target in [Target::Swift, Target::Kotlin] {
        let module = nexa_compiler::compile_file_for_target(&entry, target)
            .expect("compile native overlay callbacks");
        for name in ["showSheet", "dismissed", "keyboardHeight", "titleTint"] {
            assert!(module.states.iter().any(|state| state.name == name));
        }
        match target {
            Target::Swift => {
                let swift = nexa_backend_swift::SwiftBackend.generate(&module);
                assert!(swift.contains("nexa_showSheet: Binding<Bool>"));
                assert!(swift.contains("nexa_dismissed: Binding<Bool>"));
                assert!(swift.contains("nexa_keyboardHeight: Binding<Double>"));
                assert!(swift.contains("nexa_titleTint: Binding<String>"));
            }
            Target::Kotlin => {
                let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
                assert!(kotlin.contains("externalPresented = nexa_showSheet"));
                assert!(kotlin.contains("nexa_dismissed = true"));
                assert!(kotlin.contains("nexa_keyboardHeight ="));
            }
            Target::All => unreachable!("test runs each native backend separately"),
        }
    }
}

#[test]
fn phase3_validation_rejects_detents_without_sheet_and_empty_bottom_sheet() {
    let bad_detents = r#"
        app BadDetents {
            screen Home {
                Button("Open") {
                    Navigation.push(Details, presentation: Card, detents: [0.5])
                }
            }
            screen Details { Text("Details") }
             NavigationStack(root: Home)
        }
    "#;
    let project1 = TestProject::new("bad_detents");
    let entry1 = project1.write_app(bad_detents);
    let err1 = nexa_compiler::compile_file(&entry1).expect_err("detents without Sheet must fail");
    assert!(err1.to_string().contains("detents"), "{err1}");

    let empty_sheet = r#"
        app EmptySheet {

                BottomSheet(contentSized: true) {
                    Text("Missing binding")
                }

        }
    "#;
    let project2 = TestProject::new("empty_sheet");
    let entry2 = project2.write_app(empty_sheet);
    let err2 = nexa_compiler::compile_file(&entry2)
        .expect_err("BottomSheet without ref/isPresented must fail");
    assert!(
        err2.to_string()
            .contains("requires either `ref` or `isPresented`"),
        "{err2}"
    );
}

#[test]
fn phase4_derived_state_and_push_for_result_lower_and_codegen() {
    let source = r#"
        app ContactsApp {
            screen Home {
                state selectedContact: String = "None"
                state query: String = "Al"
                state contacts = ["Alice", "Bob", "Albert"]
                derived filtered = contacts.filter { item -> item.startsWith(query) }

                Column {
                    Text(selectedContact)
                    Text("Matches: \(filtered.count)")
                }
                onAppear async {
                    let picked = await Navigation.pushForResult(ContactPicker)
                    if picked != null {
                        selectedContact = picked ?? ""
                    }
                }
            }

            screen ContactPicker -> String {
                Column {
                    Button("Select Alice") {
                        Navigation.back(result: "Alice")
                    }
                    Button("Cancel") {
                        Navigation.back()
                    }
                }
            }


                NavigationStack(root: Home)

        }
    "#;
    let project = TestProject::new("phase4_derived_and_result");
    let entry = project.write_app(source);
    let module = nexa_compiler::compile_file(&entry).expect("Phase 4 app should compile");

    let home = module
        .screens
        .iter()
        .find(|screen| screen.name == "Home")
        .expect("Home screen");
    let filtered = home
        .states
        .iter()
        .find(|state| state.name == "filtered")
        .expect("filtered derived state");
    assert!(filtered.derived);
    assert!(!filtered.mutable);

    let picker = module
        .screens
        .iter()
        .find(|screen| screen.name == "ContactPicker")
        .expect("ContactPicker screen");
    assert_eq!(picker.return_type, Some(nexa_ir::Type::String));

    let swift = nexa_backend_swift::SwiftBackend.generate(&module);
    assert!(
        swift.contains("private var nexa_filtered: [String]"),
        "{swift}"
    );
    assert!(swift.contains("withCheckedContinuation"), "{swift}");
    assert!(
        swift.contains("NexaNavigationResultRegistry.shared.complete"),
        "{swift}"
    );
    assert!(
        swift.contains("NexaNavigationResultRegistry.shared.cancelIfPending"),
        "{swift}"
    );

    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(kotlin.contains("derivedStateOf"), "{kotlin}");
    assert!(
        kotlin.contains("NexaNavigationResultRegistry.register"),
        "{kotlin}"
    );
    assert!(kotlin.contains("nexaDeferred.await()"), "{kotlin}");
    assert!(
        kotlin.contains("NexaNavigationResultRegistry.complete"),
        "{kotlin}"
    );
    assert!(
        kotlin.contains("NexaNavigationResultRegistry.cancelIfPending"),
        "{kotlin}"
    );
}

#[test]
fn phase4_validation_rejects_unawaited_push_for_result_and_missing_screen_return_type() {
    let unawaited = r#"
        app UnawaitedResult {
            screen Home {
                Button("Pick") {
                    Navigation.pushForResult(Picker)
                }
            }
            screen Picker -> String {
                Button("Done") { Navigation.back(result: "ok") }
            }
             NavigationStack(root: Home)
        }
    "#;
    let project1 = TestProject::new("unawaited_result");
    let entry1 = project1.write_app(unawaited);
    let err1 = nexa_compiler::compile_file(&entry1).expect_err("unawaited pushForResult must fail");
    assert!(err1.to_string().contains("await"), "{err1}");

    let missing_return = r#"
        app MissingReturnType {
            screen Home {
                onAppear async {
                    let x = await Navigation.pushForResult(Picker)
                }
                Text("Home")
            }
            screen Picker {
                Text("No return type")
            }
             NavigationStack(root: Home)
        }
    "#;
    let project2 = TestProject::new("missing_return_type");
    let entry2 = project2.write_app(missing_return);
    let err2 = nexa_compiler::compile_file(&entry2)
        .expect_err("pushForResult on screen without return type must fail");
    assert!(err2.to_string().contains("-> Type"), "{err2}");

    let bad_back_result = r#"
        app BadBackResult {
            screen Home {
                Button("Back") {
                    Navigation.back(result: "unexpected")
                }
            }
             NavigationStack(root: Home)
        }
    "#;
    let project3 = TestProject::new("bad_back_result");
    let entry3 = project3.write_app(bad_back_result);
    let err3 = nexa_compiler::compile_file(&entry3)
        .expect_err("Navigation.back(result:) without screen return type must fail");
    assert!(err3.to_string().contains("-> Type"), "{err3}");
}

#[test]
fn tab_uses_navigation_title_and_toolbar_just_like_screen() {
    let source = r#"
        app UnifiedTabs {
            state selectedTab: Int32 = 0
            state searchQuery: String = ""
            state added: Int32 = 0


                AppBottomBar(selected: selectedTab) {
                    Tab(index: 0, label: "Inbox", icon: Icons.system.inbox) {
                        NavigationTitle("Inbox", mode: Large, searchable: searchQuery, searchPrompt: "Filter") {
                            Toolbar(placement: Trailing) {
                                Button("Add", style: Plain) {
                                    added = added + 1
                                }
                            }
                        }
                        Column(padding: 16) {
                            Text("Added: \(added)")
                        }
                    }
                    Tab(index: 1, label: "Settings", icon: Icons.system.settings) {
                        Column(padding: 16) {
                            Text("No title or toolbar")
                        }
                    }
                }

        }
    "#;
    let project = TestProject::new("unified_tabs");
    let entry = project.write_app(source);
    let module = nexa_compiler::compile_file(&entry)
        .expect("Unified Tab NavigationTitle app should compile");

    let swift = nexa_backend_swift::SwiftBackend.generate(&module);
    assert!(swift.contains(".navigationTitle("), "{swift}");
    assert!(
        swift.contains("ToolbarItemGroup(placement: .topBarTrailing)"),
        "{swift}"
    );

    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(kotlin.contains("NexaNavigationChrome("), "{kotlin}");
    assert!(kotlin.contains("largeTitle = true,"), "{kotlin}");

    let old_tab_title = r#"
        app OldTabTitle {
            state selectedTab: Int32 = 0

                AppBottomBar(selected: selectedTab) {
                    Tab(index: 0, label: "Inbox", title: "Inbox") {
                        Text("Old")
                    }
                }

        }
    "#;
    let project2 = TestProject::new("old_tab_title");
    let entry2 = project2.write_app(old_tab_title);
    assert!(
        nexa_compiler::compile_file(&entry2).is_err(),
        "Tab(title:) must be rejected"
    );

    let standalone_toolbar_in_tab = r#"
        app StandaloneToolbarInTab {
            state selectedTab: Int32 = 0

                AppBottomBar(selected: selectedTab) {
                    Tab(index: 0, label: "Inbox") {
                        Toolbar(placement: Trailing) {
                            Button("Add") {}
                        }
                        Text("Body")
                    }
                }

        }
    "#;
    let project3 = TestProject::new("standalone_toolbar_in_tab");
    let entry3 = project3.write_app(standalone_toolbar_in_tab);
    let err3 = nexa_compiler::compile_file(&entry3)
        .expect_err("standalone Toolbar in Tab must be rejected");
    assert!(err3.to_string().contains("NavigationTitle"), "{err3}");
}

#[test]
fn tab_custom_icon_renders_image_on_ios_and_compose_on_android() {
    let source = r#"
        app CustomTabIconApp {
            state selectedTab: Int32 = 0

                AppBottomBar(selected: selectedTab) {
                    Tab(index: 0, label: "Brand", icon: Icons.system.inbox) {
                        Text("Home")
                    }
                }

        }
    "#;
    let project = TestProject::new("custom_tab_icon");
    let entry = project.write_app(source);
    let mut module = nexa_compiler::compile_file(&entry).expect("CustomTabIconApp should compile");
    let nexa_ir::Node::AppBottomBar { tabs, .. } = &mut module.body[0] else {
        panic!("expected AppBottomBar");
    };
    tabs[0].icon = Some(nexa_ir::Expr::Icon(Box::new(nexa_ir::IconSpec {
        source: nexa_ir::IconSource::FontGlyph {
            font_family: "BrandIcons".to_owned(),
            font_resource: "brand_icons".to_owned(),
            glyph: 0xe001,
            layers: Vec::new(),
        },
        size: None,
        color: None,
        description: None,
        layer_colors: Vec::new(),
    })));

    let swift = nexa_backend_swift::SwiftBackend.generate(&module);
    assert!(swift.contains("NexaTabLabelPrimitive("), "{swift}");
    assert!(swift.contains("Image(uiImage: tabImage)"), "{swift}");
    assert!(swift.contains("UIGraphicsImageRenderer"), "{swift}");
    assert!(swift.contains("fontFamily: \"BrandIcons\""), "{swift}");

    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    assert!(kotlin.contains("NexaIconContent("), "{kotlin}");
    assert!(kotlin.contains("brand_icons"), "{kotlin}");
}

#[test]
fn page_pager_keeps_its_write_only_progress_binding_in_both_targets() {
    let source = r#"
app Paging {
    state selected: Int32 = 0
    state progress: Float32 = 0
    screen Content {
        PagePager(selected: selected, progress: progress) {
            Tab(index: 0) { Text("First") }
            Tab(index: 1) { Text("Second") }
        }
    }
    NavigationStack(root: Content)
}
"#;
    for target in [nexa_compiler::Target::Swift, nexa_compiler::Target::Kotlin] {
        let compilation = nexa_compiler::compile_with_warnings_for_target(source, target)
            .expect("compile pager with a write-only progress binding");
        assert!(
            compilation
                .module
                .states
                .iter()
                .any(|state| state.name == "progress"),
            "{target:?} optimization removed the pager's write target"
        );
        if target == Target::Swift {
            let swift = nexa_backend_swift::SwiftBackend.generate(&compilation.module);
            assert!(swift.contains("@Binding private var nexa_progress: Float"));
            assert!(swift.contains("nexa_progress: $nexa_progress"));
        }
    }
}
