use nexa_syntax::catalog;

// Every advertised component must be accepted by the parser. If a component
// is renamed or removed from the grammar, its probe fails here first —
// before stale completions or hover docs can reach users.
#[test]
fn every_catalog_component_probe_parses() {
    for entry in catalog::COMPONENTS {
        nexa_syntax::parse_program(entry.probe).unwrap_or_else(|error| {
            panic!(
                "catalog component `{}` probe failed to parse: {error}",
                entry.name
            )
        });
    }
}

#[test]
fn formatting_preserves_every_catalog_component_probe() {
    for entry in catalog::COMPONENTS {
        let formatted = nexa_syntax::format_source(entry.probe).unwrap_or_else(|error| {
            panic!(
                "catalog component `{}` probe failed to format: {error}",
                entry.name
            )
        });
        nexa_syntax::parse_program(&formatted).unwrap_or_else(|error| {
            panic!(
                "formatting catalog component `{}` probe made it invalid: {error}\n{formatted}",
                entry.name
            )
        });
    }
}

#[test]
fn catalog_component_names_are_unique_and_identifier_shaped() {
    let mut seen = std::collections::HashSet::new();
    for entry in catalog::COMPONENTS {
        assert!(
            entry
                .name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic()),
            "component name should start with an ASCII letter: {}",
            entry.name
        );
        assert!(
            entry.name.chars().all(|c| c.is_ascii_alphanumeric()),
            "component name should be identifier-shaped: {}",
            entry.name
        );
        assert!(
            seen.insert(entry.name),
            "duplicate catalog component: {}",
            entry.name
        );
        assert!(!entry.summary.is_empty());
        assert!(!entry.snippet.is_empty());
    }
}

// Guards against the exact drift that motivated the catalog: names with no
// parser production must never be advertised by tooling. Note the parser
// accepts any `Name(...)` as a *custom* component call, so absence here is
// enforced together with semantic rejection in the `nexa-lsp` suite, which
// proves each of these names fails full compilation.
#[test]
fn catalog_advertises_no_unsupported_parser_names() {
    for rejected in [
        "TextField",
        "FastSectionedList",
        "VStack",
        "HStack",
        "ZStack",
    ] {
        assert!(
            catalog::component(rejected).is_none(),
            "{rejected} has no parser production and must stay out of the catalog"
        );
    }
    assert!(catalog::component("TextInput").is_some());
    assert!(catalog::component("Spacer").is_some());
    assert!(catalog::component("Divider").is_some());
    assert!(catalog::component("Shape").is_some());
    assert!(catalog::component("Slider").is_some());
    assert!(catalog::component("ProgressBar").is_some());
    assert!(catalog::component("ProgressRing").is_some());
    assert!(catalog::component("Dialog").is_some());
    assert!(catalog::component("SegmentedControl").is_some());
    assert!(catalog::component("Picker").is_some());
}

#[test]
fn keyword_probe_covers_every_catalog_keyword() {
    nexa_syntax::parse_program(catalog::KEYWORD_PROBE).expect("keyword probe should parse");
    let probe = catalog::KEYWORD_PROBE;
    for entry in catalog::KEYWORDS {
        assert!(
            probe.contains(entry.name),
            "keyword probe should exercise `{}`",
            entry.name
        );
    }
}

#[test]
fn type_probe_covers_every_catalog_type() {
    nexa_syntax::parse_program(catalog::TYPE_PROBE).expect("type probe should parse");
    let probe = catalog::TYPE_PROBE;
    for entry in catalog::TYPES {
        assert!(
            probe.contains(entry.name),
            "type probe should exercise `{}`",
            entry.name
        );
    }
}

#[test]
fn dot_modifiers_match_parser_accepted_names() {
    // Every listed entry is a non-style modifier accepted in a component scope.
    let mut names: Vec<&str> = catalog::DOT_MODIFIERS
        .iter()
        .map(|entry| entry.name)
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "contextMenu",
            "onChange",
            "onDismiss",
            "onDoubleTap",
            "onDrag",
            "onEditingChanged",
            "onEndReached",
            "onFocus",
            "onHide",
            "onLongPress",
            "onMove",
            "onPinch",
            "onRefresh",
            "onScroll",
            "onScrollBeginDrag",
            "onShow",
            "onTap",
            "safeAreaInset",
            "scrollHeader",
            "sectionHeader",
            "sharedContainer",
            "sharedElement",
            "stickyHeader",
            "swipeActions",
        ]
    );
}

#[test]
fn shared_view_modifier_probes_parse_and_format() {
    let probes = [
        "app InsetsProbe { body { Stack(padding: Insets(top: SystemInsets.top, leading: 12)) { Text(\"Profile\") } } }",
        r#"app AttachedProbe { body { Column { FastList(count: 24) { index in Text("Article \(index)") } }.safeAreaInset(edge: Bottom) { Button("Compose") { } } } }"#,
        r#"app HeaderProbe { body { Form { Text("Account") }.scrollHeader(behavior: Collapse, collapsedHeight: 56) { Text("Settings") } } }"#,
        r#"app SharedContainerProbe { body { Row { Text("Order #583") }.sharedContainer(id: "order-card") } }"#,
    ];
    for probe in probes {
        nexa_syntax::parse_program(probe).expect("shared view modifier probe should parse");
        let formatted = nexa_syntax::format_source(probe).expect("shared view probe should format");
        nexa_syntax::parse_program(&formatted)
            .expect("formatted shared view modifier probe should parse");
    }
    assert_eq!(catalog::SHARED_VIEW_MODIFIERS.len(), 2);
}

#[test]
fn animated_screen_geometry_and_safe_area_expressions_parse() {
    let probe = r#"app GeometryProbe { state progress: Double = 0.0 body { Stack { Column(width: screenWidthFraction(0.8), height: Layout.screenHeight, cornerRadius: (1.0 - progress) * 35.1, offsetY: SystemInsets.top) { Text("Search") } } } }"#;
    nexa_syntax::parse_program(probe).expect("animated viewport and safe-area probe should parse");
}

#[test]
fn shared_modifier_lookup_falls_back_after_component_modifiers() {
    static SHARED: [catalog::SharedViewModifierSchema; 1] = [catalog::SharedViewModifierSchema {
        modifier: catalog::ModifierSchema {
            name: "probeShared",
            arguments: &[],
            body: catalog::ModifierBody::None,
            required: false,
        },
        target: catalog::ViewModifierTarget::AnyView,
    }];
    static COMPONENT: [catalog::ModifierSchema; 1] = [catalog::ModifierSchema {
        name: "probeComponent",
        arguments: &[],
        body: catalog::ModifierBody::None,
        required: false,
    }];

    assert_eq!(
        catalog::modifier_schema_for(&COMPONENT, &SHARED, "probeShared")
            .map(|modifier| modifier.name),
        Some("probeShared")
    );
    assert_eq!(
        catalog::modifier_schema_for(&COMPONENT, &SHARED, "probeComponent")
            .map(|modifier| modifier.name),
        Some("probeComponent")
    );
    assert!(catalog::modifier_schema_for(&COMPONENT, &SHARED, "unknown").is_none());
}

// ---------------------------------------------------------------------------
// Schema parity: every vocabulary entry has exactly one component schema and
// vice versa, so the parser, semantic lowering, and IDE tooling share one
// definition of each component's shape.
// ---------------------------------------------------------------------------

#[test]
fn component_schemas_cover_every_vocabulary_entry() {
    let vocabulary: std::collections::HashSet<&str> =
        catalog::COMPONENTS.iter().map(|entry| entry.name).collect();
    let schemas: std::collections::HashSet<&str> = catalog::COMPONENT_SCHEMAS
        .iter()
        .map(|schema| schema.name)
        .collect();
    assert_eq!(vocabulary, schemas, "vocabulary and schemas diverged");
    for schema in catalog::COMPONENT_SCHEMAS {
        assert!(
            !schema.doc.is_empty(),
            "{} needs a documentation key",
            schema.name
        );
        assert!(
            !schema.features.is_empty(),
            "{} needs a feature tag",
            schema.name
        );
        let mut options = std::collections::HashSet::new();
        for arg in schema.arguments {
            assert!(
                options.insert(arg.name),
                "duplicate option `{}` on {}",
                arg.name,
                schema.name
            );
        }
        for group in schema.exclusive {
            for option in group.options {
                assert!(
                    options.contains(option),
                    "exclusive option `{option}` is not a declared argument of {}",
                    schema.name
                );
            }
        }
        let mut modifiers = std::collections::HashSet::new();
        for modifier in schema.modifiers {
            assert!(
                modifiers.insert(modifier.name),
                "duplicate modifier `{}` on {}",
                modifier.name,
                schema.name
            );
            assert!(
                catalog::DOT_MODIFIERS
                    .iter()
                    .any(|entry| entry.name == modifier.name),
                "modifier `{}` of {} has no DOT_MODIFIERS vocabulary entry",
                modifier.name,
                schema.name
            );
        }
    }
    for entry in catalog::DOT_MODIFIERS {
        assert!(
            catalog::COMPONENT_SCHEMAS.iter().any(|schema| schema
                .modifiers
                .iter()
                .any(|modifier| modifier.name == entry.name))
                || catalog::SHARED_VIEW_MODIFIERS
                    .iter()
                    .any(|modifier| modifier.modifier.name == entry.name),
            "dot-modifier `{}` is accepted by no component schema",
            entry.name
        );
    }
}

#[test]
fn segmented_control_parameter_table_matches_the_catalog() {
    let schema = catalog::component_schema("SegmentedControl").expect("SegmentedControl schema");
    let catalog_names: Vec<&str> = schema
        .arguments
        .iter()
        .map(|argument| argument.name)
        .collect();
    let documented_names: Vec<&str> = catalog::SEGMENTED_CONTROL_PARAMETER_DOCS
        .iter()
        .map(|parameter| parameter.name)
        .filter(|name| *name != "accessibilityLabel")
        .collect();
    assert_eq!(catalog_names, documented_names);

    nexa_testkit::assert_region(
        &workspace_path("../../docs/components.md"),
        "SEGMENTED_CONTROL_PARAMETERS",
        &catalog::render_segmented_control_parameter_table(),
        "docs/components.md",
    );
}

#[test]
fn canvas_parameter_table_matches_the_catalog() {
    let expected_components = [
        "Canvas",
        "Circle",
        "Rectangle",
        "Line",
        "Path",
        "MoveTo",
        "LineTo",
        "QuadraticTo",
        "CubicTo",
        "ClosePath",
    ];
    let documented_components = catalog::CANVAS_PARAMETER_DOCS
        .iter()
        .map(|(component, _, _, _, _)| *component)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        documented_components,
        expected_components.into_iter().collect()
    );

    for component in expected_components {
        let schema = catalog::component_schema(component).expect("Canvas DSL component schema");
        let documented_arguments = catalog::CANVAS_PARAMETER_DOCS
            .iter()
            .filter(|(name, argument, _, _, _)| *name == component && *argument != "—")
            .map(|(_, argument, _, _, _)| *argument)
            .collect::<Vec<_>>();
        if component == "Canvas" {
            let accepted = catalog::schema_option_names(schema);
            assert_eq!(accepted, documented_arguments);
        } else {
            assert_eq!(
                schema
                    .arguments
                    .iter()
                    .map(|argument| argument.name)
                    .collect::<Vec<_>>(),
                documented_arguments,
                "Canvas argument docs differ from `{component}` schema"
            );
        }
    }

    nexa_testkit::assert_region(
        &workspace_path("../../docs/components.md"),
        "CANVAS_PARAMETERS",
        &catalog::render_canvas_parameter_table(),
        "docs/components.md",
    );
}

#[test]
fn slider_parameter_and_event_tables_match_the_catalog() {
    let schema = catalog::component_schema("Slider").expect("Slider schema");
    let argument_names: Vec<&str> = schema
        .arguments
        .iter()
        .map(|argument| argument.name)
        .collect();
    let documented_names: Vec<&str> = catalog::SLIDER_PARAMETER_DOCS
        .iter()
        .map(|parameter| parameter.name)
        .collect();
    assert_eq!(argument_names, documented_names);

    let modifier_names: Vec<String> = schema
        .modifiers
        .iter()
        .map(|modifier| format!(".{}", modifier.name))
        .collect();
    let documented_modifiers: Vec<&str> = catalog::SLIDER_EVENT_DOCS
        .iter()
        .map(|event| event.name)
        .collect();
    assert_eq!(
        modifier_names,
        documented_modifiers
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>()
    );

    nexa_testkit::assert_region(
        &workspace_path("../../docs/components.md"),
        "SLIDER_PARAMETERS",
        &catalog::render_slider_parameter_table(),
        "docs/components.md",
    );
    nexa_testkit::assert_region(
        &workspace_path("../../docs/components.md"),
        "SLIDER_EVENTS",
        &catalog::render_slider_event_table(),
        "docs/components.md",
    );
}

#[test]
fn text_input_parameter_and_event_tables_match_the_catalog() {
    let schema = catalog::component_schema("TextInput").expect("TextInput schema");
    let catalog_names: Vec<&str> = schema
        .arguments
        .iter()
        .map(|argument| argument.name)
        .collect();
    let documented_names: Vec<&str> = catalog::TEXT_INPUT_PARAMETER_DOCS
        .iter()
        .map(|parameter| parameter.name)
        .collect();
    assert_eq!(catalog_names, documented_names);
    assert_eq!(schema.children, catalog::ChildModel::OptionalActions);
    assert_eq!(
        schema
            .modifiers
            .iter()
            .map(|modifier| format!(".{}", modifier.name))
            .collect::<Vec<_>>(),
        [".onChange", ".onFocus"]
    );
    assert_eq!(
        catalog::TEXT_INPUT_EVENT_DOCS
            .iter()
            .map(|event| event.name)
            .collect::<Vec<_>>(),
        ["action block", ".onChange", ".onFocus"]
    );

    nexa_testkit::assert_region(
        &workspace_path("../../docs/components.md"),
        "TEXT_INPUT_PARAMETERS",
        &catalog::render_text_input_parameter_table(),
        "docs/components.md#textinput-parameters",
    );
    nexa_testkit::assert_region(
        &workspace_path("../../docs/components.md"),
        "TEXT_INPUT_EVENTS",
        &catalog::render_text_input_event_table(),
        "docs/components.md#textinput-events",
    );
}

#[test]
fn bottom_sheet_parameter_table_matches_the_catalog() {
    let schema = catalog::component_schema("BottomSheet").expect("BottomSheet schema");
    let catalog_names: Vec<&str> = schema
        .arguments
        .iter()
        .map(|argument| argument.name)
        .collect();
    let documented_names: Vec<&str> = catalog::BOTTOM_SHEET_PARAMETER_DOCS
        .iter()
        .map(|parameter| parameter.name)
        .collect();
    assert_eq!(catalog_names, documented_names);

    nexa_testkit::assert_region(
        &workspace_path("../../docs/components.md"),
        "BOTTOM_SHEET_PARAMETERS",
        &catalog::render_bottom_sheet_parameter_table(),
        "docs/components.md",
    );
}

#[test]
fn fast_list_source_grammar_is_catalogued() {
    let schema = catalog::component_schema("FastList").expect("FastList schema");
    let options: Vec<&str> = schema.arguments.iter().map(|arg| arg.name).collect();
    assert_eq!(
        options,
        [
            "axis",
            "rowHeight",
            "gap",
            "scrollPosition",
            "scrollEnabled",
            "reverseLayout",
            "pageSnap",
            "showDividers",
            "hideHorizontalScrollbar",
            "hideVerticalScrollbar",
            "ref"
        ]
    );
    assert_eq!(catalog::FASTLIST_SOURCE_KEYS, ["count", "sections"]);
    assert_eq!(catalog::FASTLIST_KEY_OPTION, "key");
    assert!(schema.modifiers.iter().all(|modifier| !matches!(
        modifier.name,
        "scrollToIndex" | "scrollToTop" | "scrollToEnd" | "scrollToOffset"
    )));

    for removed_modifier in [
        ".scrollToIndex(index: 1)",
        ".scrollToTop(trigger: command)",
        ".scrollToEnd(trigger: command)",
        ".scrollToOffset(offset: 24)",
    ] {
        let source = format!(
            "app P {{ state command: Int32 = 0 body {{ FastList(count: 3) {{ index in Text(index) }}{removed_modifier} }} }}"
        );
        assert!(
            nexa_syntax::parse_program(&source).is_err(),
            "removed FastList scroll modifier `{removed_modifier}` must be rejected"
        );
    }
}

#[test]
fn stack_does_not_advertise_the_linear_layout_spacing_option() {
    let source = "app P { body { Stack(gap: 8) { Text(\"overlapping\") } } }";
    assert!(
        nexa_syntax::parse_program(source).is_err(),
        "Stack spacing is rejected by semantic lowering and must not be accepted by the catalog parser"
    );
}

#[test]
fn horizontal_arrangement_belongs_to_row_only() {
    let row = catalog::component_schema("Row").expect("Row schema");
    let row_options = catalog::schema_option_names(row);
    assert!(row_options.contains(&"horizontalArrangement"));

    for component in ["Column", "Stack"] {
        let schema = catalog::component_schema(component).expect("layout schema");
        let options = catalog::schema_option_names(schema);
        assert!(
            !options.contains(&"horizontalArrangement"),
            "{component} does not use Row's horizontal main axis"
        );
    }
}

#[test]
fn accessibility_options_are_component_arguments_not_a_standalone_component() {
    assert!(catalog::component_schema("Accessibility").is_none());
    for name in ["Text", "Image", "Button"] {
        let schema = catalog::component_schema(name).expect("visual component schema");
        let options = catalog::schema_option_names(schema);
        for option in catalog::ACCESSIBILITY_ARGUMENTS {
            assert!(options.contains(option), "{name} should accept `{option}`");
        }
    }
    let status_bar = catalog::component_schema("StatusBar").expect("StatusBar schema");
    let status_bar_options = catalog::schema_option_names(status_bar);
    assert!(
        catalog::ACCESSIBILITY_ARGUMENTS
            .iter()
            .all(|option| !status_bar_options.contains(option))
    );
}

// ---------------------------------------------------------------------------
// Generated snapshots: the VSCode TextMate grammar alternations and the
// syntax audit are rendered from the catalog. Tests assert byte equality;
// run with NEXA_UPDATE_SNAPSHOTS=1 to rewrite the checked-in files.
// ---------------------------------------------------------------------------

fn workspace_path(relative: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relative)
}

fn maybe_rewrite(path: &std::path::Path, current: &str, generated: &str, what: &str) {
    // The grammar is rewritten in place rather than regenerated wholesale, so
    // this keeps its own compare-then-write shape; the whole-file audit below
    // goes through the shared `nexa_testkit::docs` gate instead.
    if current == generated {
        return;
    }
    if std::env::var_os("NEXA_UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(path, generated).expect("rewrite snapshot");
    } else {
        panic!("{what} drifted from the catalog; run with NEXA_UPDATE_SNAPSHOTS=1 to regenerate");
    }
}

/// Locate the `(a|b|c)` alternation group of a grammar rule's `match` line.
/// Returns the byte range of the group contents.
fn grammar_group_range(text: &str, rule: &str) -> (usize, usize) {
    let name_marker = format!("\"name\": \"{rule}\"");
    let name_at = text.find(&name_marker).expect("grammar rule name");
    let after = &text[name_at..];
    let match_marker = "\"match\": \"\\\\b(";
    let group_start =
        name_at + after.find(match_marker).expect("grammar rule match") + match_marker.len();
    let group_end = group_start
        + text[group_start..]
            .find(")\\\\b\"")
            .expect("alternation group end");
    (group_start, group_end)
}

fn grammar_rule_words(text: &str, rule: &str) -> Vec<String> {
    let (start, end) = grammar_group_range(text, rule);
    text[start..end].split('|').map(str::to_owned).collect()
}

#[test]
fn vscode_grammar_matches_catalog_vocabulary() {
    let path = workspace_path("../../editors/vscode/syntaxes/nexa.tmLanguage.json");
    let text = std::fs::read_to_string(&path).expect("read vscode grammar");
    let expected: Vec<(&str, Vec<&str>)> = vec![
        ("keyword.control.nexa", catalog::grammar_control_keywords()),
        (
            "keyword.declaration.nexa",
            catalog::grammar_declaration_keywords(),
        ),
        (
            "entity.name.type.primitive.nexa",
            catalog::grammar_type_names(),
        ),
        (
            "support.class.component.nexa",
            catalog::grammar_component_names(),
        ),
    ];
    let mut regenerated = text.clone();
    let mut dirty = false;
    for (rule, names) in &expected {
        let actual = grammar_rule_words(&regenerated, rule);
        let expected_words: Vec<String> = names.iter().map(|name| name.to_string()).collect();
        if actual != expected_words {
            let (start, end) = grammar_group_range(&regenerated, rule);
            regenerated.replace_range(start..end, &expected_words.join("|"));
            dirty = true;
        }
    }
    if dirty {
        maybe_rewrite(
            &path,
            &text,
            &regenerated,
            "editors/vscode/syntaxes/nexa.tmLanguage.json",
        );
    }
}

#[test]
fn syntax_audit_matches_catalog() {
    nexa_testkit::assert_snapshot(
        &workspace_path("../../docs/syntax-audit.md"),
        &catalog::render_syntax_audit(),
        "docs/syntax-audit.md",
    );
}

#[test]
fn marquee_parameter_documentation_matches_catalog() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    nexa_testkit::assert_region(
        &root.join("docs/animations.md"),
        "MARQUEE_PARAMETERS",
        &nexa_syntax::catalog::render_marquee_parameter_table(),
        "marquee parameter documentation",
    );
}
