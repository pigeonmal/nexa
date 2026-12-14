use std::collections::HashMap;
use std::fs;

use nexa_compiler::{IncrementalProjectCompiler, Target};
use nexa_testkit::TestProject;

#[test]
fn watcher_forced_import_read_updates_same_size_source() {
    let project = TestProject::new("nexa-dev-forced-import-read");
    let entry = project.write_app("import \"Caption.nx\"\napp Demo {  Caption()  }\n");
    let imported = project.write("Caption.nx", "component Caption() {  Text(\"Hello\")  }\n");
    let original_size = fs::metadata(&imported)
        .expect("initial imported source metadata")
        .len();
    let mut compiler = IncrementalProjectCompiler::default();
    let targets = [Target::Swift];
    let before = compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("initial dev compilation");

    fs::write(&imported, "component Caption() {  Text(\"World\")  }\n")
        .expect("replace imported source with same-sized text");
    assert_eq!(fs::metadata(&imported).unwrap().len(), original_size);
    compiler.mark_source_changed(&imported);
    let after = compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("incremental dev compilation after imported edit");

    assert_ne!(
        before[0].module.components[0].body,
        after[0].module.components[0].body
    );
}

#[test]
fn dev_program_environment_cache_key_is_stable_with_multiple_components() {
    let project = TestProject::new("nexa-dev-component-cache-key");
    let entry = project.write_app(
        "component First() {  Text(\"First\")  }\ncomponent Second() {  Text(\"Second\")  }\napp Demo {  Text(\"ready\")  }\n",
    );
    let mut compiler = IncrementalProjectCompiler::default();
    let targets = [Target::Swift];
    for _ in 0..2 {
        compiler
            .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
                &entry,
                &targets,
                &HashMap::new(),
            )
            .expect("dev compilation");
    }
    assert_eq!(compiler.last_compile_stats().reused_program_environments, 1);
}

#[test]
fn dev_semantic_cache_relowers_only_changed_function_bodies() {
    let project = TestProject::new("nexa-dev-function-dependency-cache");
    let entry = project.write_app(
        "app Demo {\n    fn changed(value: Int32) -> Int32 {\n        return value + 1\n    }\n    fn stable(value: Int32) -> Int32 {\n        return value * 2\n    }\n     Text(\"ready\") \n}\n",
    );
    let mut compiler = IncrementalProjectCompiler::default();
    let targets = [Target::Swift];
    compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("initial dev compilation");
    assert_eq!(compiler.last_compile_stats().lowered_functions, 2);

    project.write(
        "App.nx",
        "app Demo {\n    fn changed(value: Int32) -> Int32 {\n        return value + 3\n    }\n    fn stable(value: Int32) -> Int32 {\n        return value * 2\n    }\n     Text(\"ready\") \n}\n",
    );
    compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("incremental dev compilation");
    let stats = compiler.last_compile_stats();
    assert_eq!(stats.reused_functions, 1);
    assert_eq!(stats.lowered_functions, 1);
}

#[test]
fn dev_semantic_cache_invalidates_callers_when_a_signature_changes() {
    let project = TestProject::new("nexa-dev-function-signature-dependencies");
    let source = |return_type: &str| {
        format!(
            "app Demo {{\n    fn target(value: Int32) -> {return_type} {{\n        return 1\n    }}\n    fn caller(value: Int32) -> Void {{\n        target(value)\n    }}\n    fn stable(value: Int32) -> Int32 {{\n        return value * 2\n    }}\n     Text(\"ready\") \n}}\n"
        )
    };
    let entry = project.write_app(&source("Int32"));
    let mut compiler = IncrementalProjectCompiler::default();
    let targets = [Target::Swift];
    compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("initial dev compilation");

    project.write("App.nx", source("Int64"));
    compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("compile after callee signature change");
    let stats = compiler.last_compile_stats();
    assert_eq!(stats.reused_functions, 1);
    assert_eq!(stats.lowered_functions, 2);
}

#[test]
fn dev_semantic_cache_matches_dependency_identifier_boundaries() {
    let project = TestProject::new("nexa-dev-function-dependency-identifiers");
    let source = |return_type: &str| {
        let return_value = if return_type == "Bool" { "true" } else { "1" };
        format!(
            "app Demo {{\n    fn add(value: Int32) -> {return_type} {{\n        return {return_value}\n    }}\n    fn caller(value: Int32) -> Void {{\n        add(value)\n    }}\n    fn address(value: Int32) -> Int32 {{\n        return value + 2\n    }}\n     Text(\"ready\") \n}}\n"
        )
    };
    let entry = project.write_app(&source("Int32"));
    let mut compiler = IncrementalProjectCompiler::default();
    let targets = [Target::Swift];
    compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("initial dev compilation");

    project.write("App.nx", source("Bool"));
    compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("compile after callee signature change");
    let stats = compiler.last_compile_stats();
    assert_eq!(stats.reused_functions, 1);
    assert_eq!(stats.lowered_functions, 2);
}

#[test]
fn dev_screen_cache_reuses_screens_when_only_unreferenced_implementations_change() {
    let project = TestProject::new("nexa-dev-screen-declaration-cache");
    let source = |title: &str, component_text: &str| {
        format!(
            "component Badge(label: String) {{  Text(label, fontSize: {component_text})  }}\nscreen Home {{ Column {{ Text(title); Badge(label: \"Ready\") }} }}\napp Demo {{ state title: String = \"{title}\"  NavigationStack(root: Home)  }}\n"
        )
    };
    let entry = project.write_app(&source("Welcome", "18"));
    let mut compiler = IncrementalProjectCompiler::default();
    let targets = [Target::Swift];
    compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("initial dev compilation");

    project.write("App.nx", source("Hello", "22"));
    compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("compile after app-state value and component-body changes");
    let stats = compiler.last_compile_stats();
    assert_eq!(stats.reused_screens, 1);
    assert_eq!(stats.lowered_screens, 0);
}

#[test]
fn dev_folded_screen_cache_matches_clean_ir_across_screen_and_animation_edits() {
    let project = TestProject::new("nexa-dev-folded-screen-cache");
    let entry = project.write(
        "App.nx",
        "import \"screens/Home.nx\"\nimport \"screens/Details.nx\"\napp ScreenCache { state count: Float64 = 0.0  NavigationStack(root: Home) }\n",
    );
    let home = project.write(
        "screens/Home.nx",
        "screen Home { Column { Text(\"Home 1\") Text(count) Button(\"Increment\") { count = count + 1.0 } } }\n",
    );
    let details = project.write(
        "screens/Details.nx",
        "screen Details { Column { Text(\"Details\") Text(count) } }\n",
    );
    let targets = [Target::Swift];
    let mut warm = IncrementalProjectCompiler::default();
    warm.use_native_source_watcher(entry.parent().expect("project root"))
        .expect("watch source root");

    let assert_clean_match = |warm_module: &nexa_ir::Module| {
        let cold = nexa_compiler::compile_file_for_target(&entry, Target::Swift)
            .expect("compile clean AOT IR");
        assert_eq!(
            serde_json::to_value(warm_module).expect("serialize warm IR"),
            serde_json::to_value(cold).expect("serialize clean IR"),
        );
    };

    let initial = warm
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("initial DevRuntime compile");
    assert_clean_match(&initial[0].module);

    project.write(
        "screens/Home.nx",
        "screen Home { Column { Text(\"Home 2\") Text(count) Button(\"Increment\") { count = count + 1.0 } } }\n",
    );
    warm.mark_source_changed(&home);
    let after_screen_edit = warm
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("incremental compile after screen edit");
    assert_eq!(warm.last_compile_stats().reused_screens, 1);
    assert_clean_match(&after_screen_edit[0].module);

    project.write(
        "screens/Details.nx",
        "screen Details { Column { Text(\"Details\") Text(count) Button(\"Animated increment\") { withAnimation(EaseIn) { count = count + 1.0 } } } }\n",
    );
    warm.mark_source_changed(&details);
    let with_animation = warm
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("compile animation edit");
    assert_eq!(warm.last_compile_stats().reused_screens, 1);
    assert_clean_match(&with_animation[0].module);

    project.write(
        "screens/Home.nx",
        "screen Home { Column { Text(\"Home 3\") Text(count) Button(\"Increment\") { count = count + 1.0 } } }\n",
    );
    warm.mark_source_changed(&home);
    let after_animation_screen_edit = warm
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("compile screen edit with animation enabled");
    assert_clean_match(&after_animation_screen_edit[0].module);
}

#[test]
fn dev_screen_cache_invalidates_when_a_component_parameter_type_changes() {
    let project = TestProject::new("nexa-dev-screen-component-signature-cache");
    let source = |parameter_type: &str| {
        format!(
            "component Badge(label: {parameter_type}) {{  Spacer()  }}\nscreen Home {{ Badge(label: \"Ready\") }}\napp Demo {{  NavigationStack(root: Home)  }}\n"
        )
    };
    let entry = project.write_app(&source("String"));
    let mut compiler = IncrementalProjectCompiler::default();
    let targets = [Target::Swift];
    compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("initial dev compilation");

    project.write("App.nx", source("Int32"));
    assert!(
        compiler
            .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
                &entry,
                &targets,
                &HashMap::new(),
            )
            .is_err(),
        "cached screen IR must be revalidated against changed component parameters"
    );
}

#[test]
fn dev_screen_cache_invalidates_when_only_text_font_size_changes() {
    let project = TestProject::new("nexa-dev-screen-font-size");
    let source = |size| {
        format!(
            "app Demo {{ screen Home {{ Text(\"Text\", fontSize: {size}, fontWeight: Bold) }}  NavigationStack(root: Home)  }}"
        )
    };
    let entry = project.write_app(&source(30));
    let targets = [Target::Swift, Target::Kotlin];
    let mut compiler = IncrementalProjectCompiler::default();
    let first = compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("initial compilation");
    project.write_app(&source(60));
    let second = compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &HashMap::new(),
        )
        .expect("updated compilation");
    for (before, after) in first.iter().zip(&second) {
        let nexa_ir::Node::Text { style: before, .. } = &before.module.screens[0].body[0] else {
            panic!("expected text")
        };
        let nexa_ir::Node::Text { style: after, .. } = &after.module.screens[0].body[0] else {
            panic!("expected text")
        };
        assert_eq!(
            before.font_size.as_ref(),
            Some(&nexa_ir::NumberExpression::Static(30.0))
        );
        assert_eq!(
            after.font_size.as_ref(),
            Some(&nexa_ir::NumberExpression::Static(60.0))
        );
    }
}

#[test]
fn named_icon_sets_resolve_in_standalone_and_component_icon_slots_on_both_targets() {
    let project = TestProject::new("nexa-project-custom-icon-font");
    project.write(
        "assets/fonts/mazicon.ttf",
        include_bytes!("../../../examples/component-parity/assets/fonts/mazicon.ttf"),
    );
    project.write(
        "assets/fonts/mazicon.icons.json",
        include_bytes!("../../../examples/component-parity/assets/fonts/mazicon.icons.json"),
    );
    project.write(
        "assets/icons/Brand/heart.svg",
        br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#E11D48" d="M12 21 3.7 13a5.1 5.1 0 0 1 0-7.2 5.2 5.2 0 0 1 7.3 0L12 6.8l1-1a5.2 5.2 0 0 1 7.3 0 5.1 5.1 0 0 1 0 7.2z"/></svg>"##,
    );
    let entry = project.write_app(
        r##"component PlayButton() {

                Button("Play", icon: Icon(Icons.mazicon.play)) {}
                Button("Save", icon: Icon(Icons.Brand.heart)) {}

        }
        app Demo {
            state selected: String = "First"
            state selectedTab: Int32 = 0

                PlayButton()
                Button("Search", icon: Icon(Icons.system.search)) {}
                Button("Save", icon: Icon(Icons.Brand.heart)) {}
                Picker(items: ["First", "Play", "Saved"], selected: selected, icon: Icon(Icons.system.search), itemIcons: [Icon(Icons.system.search), Icon(Icons.mazicon.play), Icon(Icons.Brand.heart)])
                ContentUnavailable(title: "Empty", icon: Icon(Icons.Brand.heart))
                Icon(Icons.system.search, description: "Search", size: 24)
                Icon(Icons.mazicon.play, description: "Play", size: 24, color: "#FFFFFF")
                Icon(Icons.Brand.heart, description: "Heart", size: 24)
                Pressable() { Text("Row") }
                    .onTap { }
                    .contextMenu { Button("Play", icon: Icon(Icons.mazicon.play)) {} }
                AppBottomBar(selected: selectedTab) {
                    Tab(index: 0, label: "Saved", icon: Icon(Icons.Brand.heart)) { Text("Main") }
                }

        }"##,
    );

    for target in [Target::Swift, Target::Kotlin] {
        let module = nexa_compiler::compile_file_for_target(&entry, target)
            .expect("project icon sets should resolve during semantic lowering");
        let expected = nexa_ir::IconSpec::font_glyph("Mazicon", "mazicon", 0xF100);
        let brand_icon = module
            .body
            .iter()
            .find_map(|node| match node {
                nexa_ir::Node::FontIcon {
                    font_family,
                    font_resource,
                    glyph: nexa_ir::Expr::Number { raw, .. },
                    layers,
                    tint,
                    ..
                } if font_family.starts_with("Brand_") => {
                    assert!(layers.is_empty(), "a single layer renders directly");
                    assert_eq!(
                        tint,
                        &Some(nexa_ir::ColorExpression::Static(
                            nexa_ir::ColorValue::Static(nexa_ir::Color {
                                red: 225,
                                green: 29,
                                blue: 72,
                                alpha: 255
                            },)
                        ))
                    );
                    Some((font_family.clone(), font_resource.clone(), raw.clone()))
                }
                _ => None,
            })
            .expect("SVG icon should resolve to a content-versioned generated font");
        let is_brand_icon = |expr: &nexa_ir::Expr| {
            matches!(
                expr,
                nexa_ir::Expr::Icon(icon) if matches!(
                    &icon.source,
                    nexa_ir::IconSource::FontGlyph { font_family, layers, .. }
                        if font_family.starts_with("Brand_") && layers.is_empty()
                )
            )
        };
        let is_mazicon = |expr: &nexa_ir::Expr| matches!(expr, nexa_ir::Expr::Icon(icon) if icon.as_ref() == &expected);
        let is_system_search = |expr: &nexa_ir::Expr| {
            matches!(
                expr,
                nexa_ir::Expr::Icon(icon) if matches!(
                    &icon.source,
                    nexa_ir::IconSource::System(nexa_ir::SystemIcon::Shared(name))
                        if name == "search"
                )
            )
        };
        let play_button = module
            .components
            .iter()
            .find(|component| component.name == "PlayButton")
            .expect("component lowered");
        assert!(play_button.body.iter().any(|node| matches!(
            node,
            nexa_ir::Node::Button { icon: Some(icon), .. } if is_mazicon(icon)
        )));
        assert!(play_button.body.iter().any(|node| matches!(
            node,
            nexa_ir::Node::Button { icon: Some(icon), .. } if is_brand_icon(icon)
        )));
        assert!(module.body.iter().any(|node| matches!(
            node,
            nexa_ir::Node::Button { icon: Some(icon), .. } if is_system_search(icon)
        )));
        assert!(module.body.iter().any(|node| matches!(
            node,
            nexa_ir::Node::Button { icon: Some(icon), .. } if is_brand_icon(icon)
        )));
        assert!(module.body.iter().any(|node| matches!(
            node,
            nexa_ir::Node::Picker {
                icon: Some(icon),
                item_icons,
                ..
            } if is_system_search(icon) && matches!(item_icons.as_ref(), Some(nexa_ir::Expr::Array(items)) if matches!(items.as_slice(), [
                system, font, svg,
            ] if is_system_search(system) && is_mazicon(font) && is_brand_icon(svg)))
        )));
        assert!(module.body.iter().any(|node| matches!(
            node,
            nexa_ir::Node::ContentUnavailable { icon, .. } if is_brand_icon(icon)
        )));
        assert!(module.body.iter().any(|node| matches!(
            node,
            nexa_ir::Node::FontIcon { font_family, .. } if font_family == "Mazicon"
        )));
        assert!(module.body.iter().any(|node| matches!(
            node,
            nexa_ir::Node::SystemIcon {
                icon: nexa_ir::SystemIcon::Shared(name),
                ..
            } if name == "search"
        )));
        assert!(module.body.iter().any(|node| matches!(
            node,
            nexa_ir::Node::Button { icon: Some(icon), .. } if is_brand_icon(icon)
        )));
        assert!(module.body.iter().any(|node| matches!(
            node,
            nexa_ir::Node::Pressable { context_menu, .. }
                if matches!(context_menu.as_slice(), [nexa_ir::Node::Button { icon: Some(icon), .. }] if is_mazicon(icon))
        )));
        assert!(matches!(
            module.body.iter().find(|node| matches!(node, nexa_ir::Node::AppBottomBar { .. })),
            Some(nexa_ir::Node::AppBottomBar { tabs, .. })
                if matches!(tabs.as_slice(), [tab] if tab.icon.as_ref().is_some_and(is_brand_icon))
        ));
        match target {
            Target::Swift => {
                let generated = nexa_backend_swift::SwiftBackend.generate_units(&module);
                assert!(generated.units.iter().any(|unit| {
                    unit.contents
                        .contains("NexaIconSpec(glyph: Int32(61696), fontFamily: \"Mazicon\", preservesColor: true)")
                }));
                assert!(generated.units.iter().any(|unit| {
                    unit.contents
                        .contains(&format!("fontFamily: \"{}\"", brand_icon.0))
                }));
                assert!(generated.units.iter().any(|unit| {
                    unit.contents
                        .contains(&format!("glyph: Int32({})", brand_icon.2))
                }));
            }
            Target::Kotlin => {
                let generated =
                    nexa_codegen::Backend::generate(&nexa_backend_kotlin::KotlinBackend, &module);
                assert!(
                    generated
                        .contains("NexaIconSpec(glyph = 61696, fontResource = R.font.mazicon, preservesColor = true)")
                );
                assert!(generated.contains(&format!(
                    "fontResource = R.font.{}",
                    nexa_codegen::names::font_resource_name(&brand_icon.1)
                )));
                assert!(generated.contains(&format!("glyph = {}", brand_icon.2)));
            }
            Target::All => unreachable!("test compiles one target at a time"),
        }
    }
}

#[test]
fn unknown_custom_icon_sets_and_names_report_available_choices_without_system_fallback() {
    let project = TestProject::new("nexa-project-custom-icon-diagnostics");
    project.write(
        "assets/icons/Brand/heart.svg",
        br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#e11d48" d="M12 21 3 12a5 5 0 0 1 9-5 5 5 0 0 1 9 5z"/></svg>"##,
    );
    let entry = project.write_app(r#"app Demo {  Icon(Icons.Missing.heart)  }"#);

    let unknown_set = nexa_compiler::compile_file_for_target(&entry, Target::Swift)
        .expect_err("unknown custom sets fail during compilation")
        .to_string();
    assert!(unknown_set.contains("unknown custom icon set `Icons.Missing`"));
    assert!(unknown_set.contains("available sets: Brand"));

    project.write_app(r#"app Demo {  Icon(Icons.Brand.ghost)  }"#);
    let unknown_icon = nexa_compiler::compile_file_for_target(&entry, Target::Swift)
        .expect_err("unknown custom icon names fail during compilation")
        .to_string();
    assert!(unknown_icon.contains("unknown custom icon `Icons.Brand.ghost`"));
    assert!(unknown_icon.contains("available icons in `Brand`: heart"));

    project.write_app(r#"app Demo {  Icon(Icons.system.brand_heart)  }"#);
    let system_only = nexa_compiler::compile_file_for_target(&entry, Target::Swift)
        .expect_err("system selectors never resolve through project icon sets")
        .to_string();
    assert!(system_only.contains("custom icons use `Icons.<Set>.<name>`"));
}

#[test]
fn imported_file_scope_values_are_shared_with_persistence_functions_on_both_targets() {
    let project = TestProject::new("nexa-imported-file-scope-values");
    let entry = project.join("App.nx");
    project.write(
        "App.nx",
        "import \"storage/Comments.nx\"\napp Demo {  Text(loadCommentCount())  }\n",
    );
    project.write(
        "storage/Comments.nx",
        "let commentCount: Int32 = 1\nfn loadCommentCount() -> Int32 { return commentCount }\n",
    );

    for target in [Target::Swift, Target::Kotlin] {
        let module = nexa_compiler::compile_file_for_target(&entry, target)
            .expect("compile imported persistence module");
        assert_eq!(module.globals.len(), 1);
        assert_eq!(module.globals[0].name, "commentCount");
        assert!(!module.globals[0].mutable);
        let function = module
            .functions
            .iter()
            .find(|function| function.name == "loadCommentCount")
            .expect("imported persistence helper is available");
        assert!(matches!(
            function.body,
            nexa_ir::Expr::State(ref name, nexa_ir::Type::Numeric(nexa_ir::NumericType::Int32))
                if name == "commentCount"
        ));
    }
}

#[test]
fn unchanged_project_reuses_parsed_imports_and_reparses_only_changed_source() {
    let project = TestProject::new("nexa-incremental-project");
    let entry = project.join("App.nx");
    project.write("App.nx", "import \"Card.nx\"\napp Demo {  Card()  }\n");
    project.write("Card.nx", "component Card() {  Text(\"First\")  }\n");
    let mut compiler = IncrementalProjectCompiler::default();
    let plugins = HashMap::new();

    compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(&entry, &[Target::Swift], &plugins)
        .expect("compile initial project");
    assert_eq!(
        compiler.last_compile_stats(),
        nexa_compiler::ProjectCompileStats {
            parsed_source_files: 2,
            reused_source_files: 0,
            ..Default::default()
        }
    );

    compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(&entry, &[Target::Swift], &plugins)
        .expect("compile unchanged project");
    assert_eq!(
        compiler.last_compile_stats(),
        nexa_compiler::ProjectCompileStats {
            parsed_source_files: 0,
            reused_source_files: 2,
            ..Default::default()
        }
    );

    project.write("Card.nx", "component Card() {  Text(\"Updated\")  }\n");
    compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(&entry, &[Target::Swift], &plugins)
        .expect("compile changed imported component");
    assert_eq!(
        compiler.last_compile_stats(),
        nexa_compiler::ProjectCompileStats {
            parsed_source_files: 1,
            reused_source_files: 1,
            ..Default::default()
        }
    );
}

#[test]
fn removed_imports_are_pruned_from_incremental_source_cache() {
    let project = TestProject::new("nexa-incremental-project-prune");
    let entry = project.join("App.nx");
    project.write("App.nx", "import \"Card.nx\"\napp Demo {  Card()  }\n");
    project.write("Card.nx", "component Card() {  Text(\"Card\")  }\n");
    let mut compiler = IncrementalProjectCompiler::default();
    let plugins = HashMap::new();
    compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(&entry, &[Target::Swift], &plugins)
        .expect("compile imported project");

    project.write("App.nx", "app Demo {  Text(\"No import\")  }\n");
    compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(&entry, &[Target::Swift], &plugins)
        .expect("compile project after removing import");
    assert_eq!(compiler.last_compile_stats().parsed_source_files, 1);

    project.write("App.nx", "import \"Card.nx\"\napp Demo {  Card()  }\n");
    compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(&entry, &[Target::Swift], &plugins)
        .expect("compile project after restoring import");
    assert_eq!(
        compiler.last_compile_stats(),
        nexa_compiler::ProjectCompileStats {
            parsed_source_files: 2,
            reused_source_files: 0,
            ..Default::default()
        }
    );
}

#[test]
fn imported_screen_modules_join_the_app_navigation_graph() {
    let project = TestProject::new("nexa-imported-screens");
    let entry = project.join("App.nx");
    project.write(
        "App.nx",
        "import \"screens/Home.nx\"\nimport \"screens/Details.nx\"\napp Demo {  NavigationStack(root: Home)  }\n",
    );
    project.write(
        "screens/Home.nx",
        "screen Home { Column { Text(\"Home\") NavigationLink(destination: Details(42)) { Text(\"Open details\") } Button(\"Open with action\") { Navigation.push(Details(42)) } } }\n",
    );
    project.write(
        "screens/Details.nx",
        "screen Details(orderID: Int32) { Column { Text(orderID) Button(\"Return\") { Navigation.back() } } }\n",
    );

    let module = nexa_compiler::compile_file_for_target(&entry, Target::Swift)
        .expect("compile app with imported screens and typed push arguments");

    assert_eq!(
        module
            .screens
            .iter()
            .map(|screen| screen.name.as_str())
            .collect::<Vec<_>>(),
        ["Home", "Details"]
    );
    assert!(matches!(
        module.screens[0].body.first(),
        Some(nexa_ir::Node::Layout { children, .. })
            if children.iter().any(|node| matches!(
                node,
                nexa_ir::Node::NavigationLink {
                    destination: nexa_ir::ScreenId(1),
                    ..
                }
            ))
    ));
    assert!(matches!(
        module.screens[0].body.first(),
        Some(nexa_ir::Node::Layout { children, .. })
            if children.iter().any(|node| matches!(node, nexa_ir::Node::Button { actions, .. }
                if matches!(actions.as_slice(), [nexa_ir::Action::NavigationPush { destination: nexa_ir::ScreenId(1), arguments, .. }]
                    if matches!(arguments.as_slice(), [nexa_ir::Expr::Number { raw, .. }] if raw == "42"))))
    ));
    assert!(matches!(
        module.screens[1].body.first(),
        Some(nexa_ir::Node::Layout { children, .. })
            if children.iter().any(|node| matches!(node, nexa_ir::Node::Button { actions, .. }
                if matches!(actions.as_slice(), [nexa_ir::Action::NavigationBack])))
    ));
}

#[test]
fn imported_network_failures_keep_their_nexa_source_location() {
    let project = TestProject::new("nexa-imported-network-source-location");
    let entry = project.join("App.nx");
    project.write(
        "App.nx",
        "import \"screens/Details.nx\"\napp Demo {  NavigationStack(root: Details)  }\n",
    );
    project.write(
        "screens/Details.nx",
        "screen Details { state statusCode: Int32 = 0 onAppear async { try { statusCode = (await Network.fetch(url: \"https://example.com\")).statusCode } catch { statusCode = 599 } } Text(statusCode) }\n",
    );

    let module = nexa_compiler::compile_file_for_target(&entry, Target::Swift)
        .expect("compile imported screen with an async request");
    let details = module
        .screens
        .iter()
        .find(|screen| screen.name == "Details")
        .expect("imported screen is available");
    let actions = details
        .on_appear
        .as_ref()
        .expect("screen keeps its async appear action");
    let mut location = None;
    nexa_ir::walk::walk_actions(actions, &mut |expression| {
        if let nexa_ir::Expr::Located {
            source_file,
            source_span,
            expression,
        } = expression
        {
            let mut contains_network_fetch = false;
            nexa_ir::walk::walk_expression(expression, &mut |nested| {
                contains_network_fetch |= matches!(nested, nexa_ir::Expr::NetworkFetch(_));
            });
            if contains_network_fetch {
                location = Some((source_file.clone(), (source_span.line, source_span.column)));
            }
        }
    });
    let (source_file, source_span) = location.expect("request is present in typed IR");
    assert!(source_file.ends_with("screens/Details.nx"));
    assert!(source_span.0 == 1 && source_span.1 > 1);
}

#[test]
fn hot_reload_can_add_imported_screens_and_tab_components() {
    let project = TestProject::new("nexa-hot-reload-modular-screens-tabs");
    let entry = project.join("App.nx");
    project.write("App.nx", "app Demo {  Text(\"Initial\")  }\n");
    let mut compiler = IncrementalProjectCompiler::default();
    let targets = [Target::Swift, Target::Kotlin];
    let plugins = HashMap::new();

    compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(&entry, &targets, &plugins)
        .expect("compile initial app before adding modular sources");
    assert_eq!(compiler.last_compile_stats().parsed_source_files, 1);

    project.write(
        "App.nx",
        "import \"screens/Home.nx\"\nimport \"screens/Details.nx\"\nimport \"tabs/HomeTab.nx\"\nimport \"tabs/ProfileTab.nx\"\napp Demo { state selectedTab: Int32 = 0 state visits: Int32 = 0  NavigationStack(root: Home)  }\n",
    );
    project.write(
        "screens/Home.nx",
        "screen Home { Column { AppBottomBar(selected: selectedTab) { Tab(index: 0, label: \"Home\") { HomeTab() } Tab(index: 1, label: \"Profile\") { ProfileTab() } } NavigationLink(destination: Details) { Text(\"Open details\") } } }\n",
    );
    project.write(
        "screens/Details.nx",
        "screen Details { Column { Text(\"Visits\") Text(visits) } }\n",
    );
    project.write(
        "tabs/HomeTab.nx",
        "component HomeTab() {  Text(\"Home tab from another file\")  }\n",
    );
    project.write(
        "tabs/ProfileTab.nx",
        "component ProfileTab() {  Text(\"Profile tab from another file\")  }\n",
    );

    let compilations = compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(&entry, &targets, &plugins)
        .expect("hot reload app after adding imported screen and tab files");
    assert_eq!(compiler.last_compile_stats().parsed_source_files, 5);
    assert_eq!(compiler.last_compile_stats().reused_source_files, 0);
    assert_eq!(compilations.len(), 2);

    for compilation in compilations {
        let module = compilation.module;
        assert_eq!(
            module
                .screens
                .iter()
                .map(|screen| screen.name.as_str())
                .collect::<Vec<_>>(),
            ["Home", "Details"]
        );
        assert_eq!(
            module
                .components
                .iter()
                .map(|component| component.name.as_str())
                .collect::<Vec<_>>(),
            ["HomeTab", "ProfileTab"]
        );
        assert!(nexa_ir::walk::any_node(
            &module.screens[0].body,
            |node| matches!(
                node,
                nexa_ir::Node::AppBottomBar { tabs, .. }
                    if tabs.iter().flat_map(|tab| &tab.children).any(|child| matches!(
                        child,
                        nexa_ir::Node::ComponentCall { name, .. }
                            if name == "HomeTab" || name == "ProfileTab"
                    ))
            )
        ));
        assert!(nexa_ir::walk::any_node(
            &module.screens[0].body,
            |node| matches!(
                node,
                nexa_ir::Node::NavigationLink {
                    destination: nexa_ir::ScreenId(1),
                    ..
                }
            )
        ));
    }
}

#[test]
fn imported_screen_diagnostics_keep_their_source_file() {
    let project = TestProject::new("nexa-imported-screen-diagnostics");
    let entry = project.join("App.nx");
    project.write(
        "App.nx",
        "import \"screens/Home.nx\"\napp Demo {  NavigationStack(root: Home)  }\n",
    );
    project.write("screens/Home.nx", "screen Home { Text(missingValue) }\n");

    let error = nexa_compiler::compile_file_for_target(&entry, Target::Swift)
        .expect_err("unknown screen value should fail semantic analysis");

    assert!(
        error
            .file
            .as_deref()
            .is_some_and(|file| file.ends_with("screens/Home.nx")),
        "unexpected diagnostic source: {:?}",
        error.file
    );
}

#[test]
fn watched_compile_keeps_an_invalid_edit_dirty_until_it_is_repaired() {
    let project = TestProject::new("watched-compile-recovery");
    let entry = project.write_app("import \"Text.nx\"\napp Demo { Body() }");
    let body = project.write("Text.nx", "component Body() { Text(\"Ready\") }");
    let mut compiler = IncrementalProjectCompiler::default();
    compiler
        .use_native_source_watcher(entry.parent().expect("project root"))
        .expect("initialize watched compiler");
    let targets = [Target::Swift, Target::Kotlin];
    let plugin_roots = HashMap::new();
    compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &plugin_roots,
        )
        .expect("preload watched project");

    project.write("Text.nx", "component Body() {");
    compiler.mark_source_changed(&body);
    for _ in 0..2 {
        assert!(
            compiler
                .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
                    &entry,
                    &targets,
                    &plugin_roots,
                )
                .is_err(),
            "a retry must still diagnose the broken file"
        );
    }

    project.write("Text.nx", "component Body() { Text(\"Recovered\") }");
    compiler.mark_source_changed(&body);
    compiler
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &plugin_roots,
        )
        .expect("valid edit replaces the broken source");
    assert_eq!(compiler.last_compile_stats().parsed_source_files, 1);
}
