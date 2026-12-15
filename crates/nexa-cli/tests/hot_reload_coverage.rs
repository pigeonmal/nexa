use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

use nexa_backend_kotlin::KotlinBackend;
use nexa_backend_swift::SwiftBackend;
use nexa_codegen::Backend;
use nexa_ir::{Expr, ListAxis, ListCommon, ListPlan, Module, Node, PropertyValue};
use nexa_syntax::catalog;
use serde_json::Value;

fn variants(source: &str, enum_name: &str) -> BTreeSet<String> {
    let marker = format!("pub enum {enum_name} {{");
    let body = source
        .split_once(&marker)
        .unwrap_or_else(|| panic!("IR enum {enum_name} was not found"))
        .1
        .split_once("\n}")
        .unwrap_or_else(|| panic!("IR enum {enum_name} has no closing brace"))
        .0;
    body.lines()
        .filter_map(|line| {
            let line = line.strip_prefix("    ")?;
            if line.starts_with(' ') {
                return None;
            }
            let name = line
                .chars()
                .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
                .collect::<String>();
            (!name.is_empty()).then_some(name)
        })
        .collect()
}

fn public_enums(source: &str) -> BTreeSet<String> {
    source
        .lines()
        .filter_map(|line| line.strip_prefix("pub enum "))
        .filter_map(|declaration| declaration.split_once(' ').map(|(name, _)| name))
        .map(str::to_owned)
        .collect()
}

/// Returns documented cases that remain outside DevRuntime's compiled host.
fn dev_boundary(enum_name: &str, variant_name: &str) -> Option<&'static str> {
    match (enum_name, variant_name) {
        // Plugin class values can refer only to native types compiled into
        // the host; hot reload cannot load a new native plugin implementation.
        ("Type", "Plugin") => Some("partial"),
        // Interpreted user classes support constructors, methods and fields,
        // but IR does not yet carry stored-property initializers for classes
        // with no instance methods.
        ("Type", "Class") | ("MemberKind", "ClassField") => Some("partial"),
        _ => None,
    }
}

fn fixture() -> (PathBuf, Value) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fixture_path = root.join("tests/fixtures/hot_reload_coverage.json");
    let fixture: Value = serde_json::from_str(
        &fs::read_to_string(&fixture_path).expect("read hot-reload coverage inventory"),
    )
    .expect("parse hot-reload coverage inventory");
    (root, fixture)
}

fn collect_parity_components(
    nodes: &[nexa_syntax::ast::Node],
    found: &mut BTreeSet<String>,
    arguments: &mut BTreeMap<String, BTreeSet<String>>,
    enum_arguments: &mut BTreeMap<String, BTreeSet<String>>,
) {
    use nexa_syntax::ast::{ChildBody, Expr, ModifierBody, Node};

    for node in nodes {
        match node {
            Node::Platform { children, .. } => {
                collect_parity_components(children, found, arguments, enum_arguments)
            }
            Node::ComponentInvocation(invocation) => {
                found.insert(invocation.name.clone());
                arguments
                    .entry(invocation.name.clone())
                    .or_default()
                    .extend(invocation.arguments.keys().cloned());
                for (name, value) in &invocation.arguments {
                    if invocation.name == "Text"
                        || (invocation.name == "PickerDate"
                            && ["type", "style", "selection"].contains(&name.as_str()))
                        || (invocation.name == "TextInput"
                            && [
                                "keyboardType",
                                "autofill",
                                "returnKeyType",
                                "capitalization",
                                "font",
                            ]
                            .contains(&name.as_str()))
                        || (invocation.name == "Button"
                            && ["style", "size", "shape"].contains(&name.as_str()))
                        || (invocation.name == "Toolbar" && name == "placement")
                        || (invocation.name == "LinearGradient" && name == "direction")
                        || (invocation.name == "Image" && name == "fit")
                        || (invocation.name == "StatusBar" && name == "style")
                        || (invocation.name == "KeyboardAware"
                            && ["dismiss", "behavior"].contains(&name.as_str()))
                    {
                        let literal_name = match value {
                            Expr::EnumCase { case_name, .. } => Some(case_name.as_str()),
                            // Bare enum constants remain syntactic names until
                            // semantic lowering resolves them using the argument schema.
                            Expr::Name(name, _) => Some(name.as_str()),
                            _ => None,
                        };
                        if let Some(literal_name) = literal_name {
                            enum_arguments
                                .entry(name.clone())
                                .or_default()
                                .insert(literal_name.to_owned());
                        }
                    }
                }
                match &invocation.children {
                    ChildBody::Nodes(children) => {
                        collect_parity_components(children, found, arguments, enum_arguments)
                    }
                    ChildBody::Tabs(tabs) => {
                        found.insert("Tab".to_owned());
                        for tab in tabs {
                            collect_parity_components(
                                &tab.children,
                                found,
                                arguments,
                                enum_arguments,
                            );
                        }
                    }
                    ChildBody::AppBottomBar { tabs, custom_bar } => {
                        found.insert("Tab".to_owned());
                        for tab in tabs {
                            collect_parity_components(
                                &tab.children,
                                found,
                                arguments,
                                enum_arguments,
                            );
                        }
                        if let Some(custom_bar) = custom_bar {
                            found.insert("TabBar".to_owned());
                            collect_parity_components(custom_bar, found, arguments, enum_arguments);
                        }
                    }
                    ChildBody::SplitPanes { sidebar, detail } => {
                        collect_parity_components(sidebar, found, arguments, enum_arguments);
                        collect_parity_components(detail, found, arguments, enum_arguments);
                    }
                    ChildBody::Rows(rows) | ChildBody::ForEachRows(rows) => {
                        collect_parity_components(&rows.children, found, arguments, enum_arguments)
                    }
                    ChildBody::None | ChildBody::Actions(_) => {}
                }
                for modifier in &invocation.modifiers {
                    match &modifier.body {
                        ModifierBody::Nodes(children)
                        | ModifierBody::BoundNodes {
                            nodes: children, ..
                        } => {
                            collect_parity_components(children, found, arguments, enum_arguments);
                        }
                        _ => {}
                    }
                }
            }
            Node::If {
                then_body,
                else_body,
                ..
            } => {
                collect_parity_components(then_body, found, arguments, enum_arguments);
                if let Some(else_body) = else_body {
                    collect_parity_components(else_body, found, arguments, enum_arguments);
                }
            }
            Node::When {
                cases, else_body, ..
            } => {
                for case in cases {
                    collect_parity_components(&case.body, found, arguments, enum_arguments);
                }
                collect_parity_components(else_body, found, arguments, enum_arguments);
            }
            Node::ComponentCall { children, .. } | Node::NativeComponentCall { children, .. } => {
                if let Some(children) = children {
                    collect_parity_components(children, found, arguments, enum_arguments);
                }
            }
        }
    }
}

#[test]
fn render_parity_fixture_exercises_every_catalog_component_and_modifier() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = fs::read_to_string(root.join("../../tests/fixtures/render_parity.nx"))
        .expect("read render parity fixture");
    let app = nexa_syntax::parse(&source).expect("parse render parity fixture");
    let mut found = BTreeSet::new();
    let mut arguments = BTreeMap::new();
    let mut enum_arguments = BTreeMap::new();
    collect_parity_components(&app.body, &mut found, &mut arguments, &mut enum_arguments);
    for screen in &app.screens {
        collect_parity_components(
            &screen.body,
            &mut found,
            &mut arguments,
            &mut enum_arguments,
        );
    }
    for component in &app.components {
        collect_parity_components(
            &component.body,
            &mut found,
            &mut arguments,
            &mut enum_arguments,
        );
    }
    for widget in &app.widgets {
        collect_parity_components(
            &widget.body,
            &mut found,
            &mut arguments,
            &mut enum_arguments,
        );
    }
    for component in catalog::COMPONENTS {
        assert!(
            found.contains(component.name),
            "render parity fixture is missing catalog component {}",
            component.name
        );
    }
    let mut missing_arguments = Vec::new();
    for schema in catalog::COMPONENT_SCHEMAS {
        let covered = arguments.get(schema.name);
        for argument in schema.arguments {
            if !covered.is_some_and(|covered| covered.contains(argument.name)) {
                missing_arguments.push(format!("{}({})", schema.name, argument.name));
            }
        }
    }
    assert!(
        missing_arguments.is_empty(),
        "render parity fixture is missing component parameters: {}",
        missing_arguments.join(", ")
    );
    let accessibility_arguments = catalog::ACCESSIBILITY_ARGUMENTS
        .iter()
        .filter(|argument| {
            !arguments
                .values()
                .any(|covered| covered.contains(**argument))
        })
        .copied()
        .collect::<Vec<_>>();
    assert!(
        accessibility_arguments.is_empty(),
        "render parity fixture is missing shared accessibility parameters: {}",
        accessibility_arguments.join(", ")
    );
    for modifier in catalog::DOT_MODIFIERS {
        assert!(
            source.contains(&format!(".{}(", modifier.name))
                || source.contains(&format!(".{} {{", modifier.name)),
            "render parity fixture is missing catalog behavior modifier .{}",
            modifier.name
        );
    }
}

#[test]
fn component_parity_app_exercises_every_catalog_component() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = fs::read_to_string(root.join("../../examples/component-parity/App.nx"))
        .expect("read component parity app");
    let app = nexa_syntax::parse(&source).expect("parse component parity app");
    let text_route = source
        .split_once("screen TextCases {")
        .and_then(|(_, route)| {
            route
                .split_once("\n    screen TextInputCases {")
                .map(|(route, _)| route)
        })
        .expect("find the TextCases route source");
    assert!(text_route.contains("Gilroy Regular · Normal"));
    assert!(text_route.contains("Gilroy Medium request · Regular fallback"));
    assert!(text_route.contains("Gilroy Semibold · exact face"));
    assert!(text_route.contains("Gilroy Bold request · Semibold fallback"));
    for weight in ["Normal", "Medium", "Semibold", "Bold"] {
        assert!(
            text_route.contains(&format!("fontFamily: \"Gilroy\", fontWeight: {weight}")),
            "TextCases must show the discovered Gilroy face decision for {weight}"
        );
    }

    let icon_route = source
        .split_once("screen IconCases {")
        .and_then(|(_, route)| {
            route
                .split_once("\n    screen ImageCases {")
                .map(|(route, _)| route)
        })
        .expect("find the IconCases route source");
    assert!(icon_route.contains("Icon(Icons.system.search"));
    assert!(icon_route.contains("Icon(Icons.mazicon.play"));
    assert!(icon_route.contains("Icon(Icons.Brand.heart"));
    assert!(icon_route.contains("Button(\"Search\", icon: Icons.system.search)"));
    assert!(icon_route.contains("Button(\"Play audio\", icon: Icons.mazicon.play)"));
    assert!(icon_route.contains("Button(\"Save favorite\", icon: Icon(Icons.Brand.heart"));
    assert!(
        icon_route
            .contains("itemIcons: [Icons.system.search, Icons.mazicon.play, Icons.Brand.heart]")
    );
    assert!(icon_route.contains("ContentUnavailable("));
    assert!(icon_route.contains("title: \"No saved favorites\""));
    assert!(
        root.join("../../examples/component-parity/assets/icons/Brand/heart.svg")
            .is_file()
    );
    assert!(
        root.join("../../examples/component-parity/assets/fonts/mazicon.icons.json")
            .is_file()
    );
    let mut found = BTreeSet::new();
    let mut arguments = BTreeMap::new();
    let mut enum_arguments = BTreeMap::new();
    collect_parity_components(&app.body, &mut found, &mut arguments, &mut enum_arguments);
    for screen in &app.screens {
        collect_parity_components(
            &screen.body,
            &mut found,
            &mut arguments,
            &mut enum_arguments,
        );
    }
    for component in &app.components {
        collect_parity_components(
            &component.body,
            &mut found,
            &mut arguments,
            &mut enum_arguments,
        );
    }
    for widget in &app.widgets {
        collect_parity_components(
            &widget.body,
            &mut found,
            &mut arguments,
            &mut enum_arguments,
        );
    }

    for (argument, expected) in [
        ("alignment", ["Leading", "Center", "Trailing"].as_slice()),
        (
            "fontDesign",
            ["Default", "Serif", "Rounded", "Monospaced"].as_slice(),
        ),
        (
            "fontWeight",
            ["Normal", "Medium", "Semibold", "Bold"].as_slice(),
        ),
        (
            "fontStyle",
            [
                "LargeTitle",
                "Title",
                "Title2",
                "Title3",
                "Headline",
                "Subheadline",
                "Body",
                "Callout",
                "Footnote",
                "Caption",
                "Caption2",
            ]
            .as_slice(),
        ),
    ] {
        for value in expected {
            assert!(
                enum_arguments
                    .get(argument)
                    .is_some_and(|values| values.contains(*value)),
                "TextCases is missing Text {argument} enum value {value}"
            );
        }
    }

    for (argument, expected) in [
        ("type", ["Date", "Time", "DateTime"].as_slice()),
        (
            "style",
            ["Automatic", "Graphical", "Compact", "Input", "Wheel"].as_slice(),
        ),
        ("selection", ["Single", "Range"].as_slice()),
    ] {
        for value in expected {
            assert!(
                enum_arguments
                    .get(argument)
                    .is_some_and(|values| values.contains(*value)),
                "PickerDateCases is missing PickerDate {argument} enum value {value}"
            );
        }
    }

    for (argument, expected) in [
        (
            "style",
            ["BorderedProminent", "Bordered", "Borderless", "Plain"].as_slice(),
        ),
        ("size", ["Small", "Regular", "Large"].as_slice()),
        ("shape", ["Circle", "Capsule"].as_slice()),
        ("placement", ["Leading", "Trailing"].as_slice()),
        (
            "direction",
            [
                "LeadingToTrailing",
                "TrailingToLeading",
                "TopToBottom",
                "BottomToTop",
            ]
            .as_slice(),
        ),
        ("fit", ["Fit", "Fill"].as_slice()),
        ("dismiss", ["Interactive", "Never"].as_slice()),
        ("behavior", ["Stay", "Avoid"].as_slice()),
    ] {
        for value in expected {
            assert!(
                enum_arguments
                    .get(argument)
                    .is_some_and(|values| values.contains(*value)),
                "component parity app is missing {argument} enum value {value}"
            );
        }
    }

    for component in catalog::COMPONENTS {
        assert!(
            found.contains(component.name),
            "component parity app is missing catalog component {}",
            component.name
        );
    }

    let mut missing_arguments = Vec::new();
    for schema in catalog::COMPONENT_SCHEMAS {
        let covered = arguments.get(schema.name);
        for argument in schema.arguments {
            if !covered.is_some_and(|covered| covered.contains(argument.name)) {
                missing_arguments.push(format!("{}({})", schema.name, argument.name));
            }
        }
    }
    assert!(
        missing_arguments.is_empty(),
        "component parity app is missing catalog parameters: {}",
        missing_arguments.join(", ")
    );

    let missing_accessibility = catalog::ACCESSIBILITY_ARGUMENTS
        .iter()
        .filter(|argument| {
            !arguments
                .values()
                .any(|covered| covered.contains(**argument))
        })
        .copied()
        .collect::<Vec<_>>();
    assert!(
        missing_accessibility.is_empty(),
        "component parity app is missing shared accessibility parameters: {}",
        missing_accessibility.join(", ")
    );
    assert!(
        source.contains("axis: Grid(2)"),
        "FastList parity route must retain a fixed-grid case"
    );
    assert!(
        source.contains("axis: AutoGrid(160)"),
        "FastList parity route must retain an adaptive-grid case"
    );
    assert!(
        source.contains("scrollEnabled: allowGridScroll"),
        "FastList parity route must exercise reactive scroll enablement"
    );
    assert!(
        source.contains("shape: Rounded(12)"),
        "ButtonCases must cover a parameterized rounded shape"
    );
    assert!(
        source.contains("Appearance(mode: \"system\")")
            && source.contains("Appearance(mode: \"light\")")
            && source.contains("Appearance(mode: \"dark\")"),
        "AppearanceCases must cover system, light, and dark modes"
    );
    assert!(
        source.contains("StatusBar(style: Default, hidden: false"),
        "StatusBarCases must exercise the visible default configuration"
    );
}

#[test]
fn picker_date_range_parity_sample_allows_adjacent_month_navigation() {
    use nexa_syntax::ast::Expr;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = fs::read_to_string(root.join("../../examples/component-parity/App.nx"))
        .expect("read component parity app");
    let app = nexa_syntax::parse(&source).expect("parse component parity app");
    let screen = app
        .screens
        .iter()
        .find(|screen| screen.name == "PickerDateCases")
        .expect("find PickerDateCases screen");
    let timestamp = |name: &str| {
        screen
            .states
            .iter()
            .find(|state| state.name == name)
            .and_then(|state| match &state.initial {
                Expr::Number(value, _) => value.parse::<i64>().ok(),
                _ => None,
            })
            .unwrap_or_else(|| panic!("PickerDateCases state {name} must be an integer timestamp"))
    };
    let selected_start = timestamp("rangeStart");
    let selected_end = timestamp("rangeEnd");
    let earliest = timestamp("rangeEarliestDate");
    let latest = timestamp("rangeLatestDate");
    let thirty_days_millis = 30 * 24 * 60 * 60 * 1_000;

    assert!(
        selected_start - earliest >= thirty_days_millis,
        "range sample must leave at least one selectable month before its initial month"
    );
    assert!(
        latest - selected_end >= thirty_days_millis,
        "range sample must leave at least one selectable month after its initial month"
    );
    assert_eq!(
        source
            .matches("minimum: rangeEarliestDate, maximum: rangeLatestDate")
            .count(),
        2,
        "compact and inline range examples must use the multi-month date bounds"
    );
}

#[test]
fn component_parity_report_is_current() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let script = root.join("../../tests/render_component_parity_report.py");
    let status = std::process::Command::new("python3")
        .arg(script)
        .arg("--check")
        .status()
        .expect("run the PARITY.md consistency check");
    assert!(
        status.success(),
        "PARITY.md is stale; regenerate it from the status fixture"
    );
}

#[test]
fn component_parity_app_generates_release_code_for_both_targets() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = root.join("../../examples/component-parity/App.nx");
    // This integration fixture compiles the entire component catalog. Give its
    // recursive parser / IR walk enough stack independently of the test runner's
    // small default test-thread stack.
    let (swift, kotlin) = std::thread::Builder::new()
        .name("component-parity-codegen".to_owned())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let compilations = nexa_compiler::compile_file_with_warnings_for_targets(
                &entry,
                &[nexa_compiler::Target::Swift, nexa_compiler::Target::Kotlin],
            )
            .expect("compile the component parity app for both AOT targets");
            assert_eq!(compilations.len(), 2);

            (
                SwiftBackend.generate(&compilations[0].module),
                KotlinBackend.generate(&compilations[1].module),
            )
        })
        .expect("spawn the parity codegen thread")
        .join()
        .expect("compile the component parity app without overflowing the test runner stack");
    assert!(
        kotlin.contains("decorFitsSystemWindows = false"),
        "Android AOT date picker must use edge-to-edge dialog insets"
    );
    assert!(kotlin.contains("fun NexaDatePickerCompactTrigger("));
    assert!(kotlin.contains("Color(0xFF767680).copy(alpha = 0.12f).compositeOver(surface)"));
    assert!(kotlin.contains(".height(34.dp)"));
    assert!(kotlin.contains("MaterialTheme.typography.bodyLarge"));
    assert!(kotlin.contains("PaddingValues(horizontal = 16.dp, vertical = 6.dp)"));
    assert!(kotlin.contains("m3c_time_picker_hour)"));
    assert!(kotlin.contains("NexaDatePickerSingleMonthRangeCalendar("));
    assert!(!kotlin.contains("androidx.compose.material3.DateRangePicker("));
    assert!(kotlin.contains("dateStyle = java.text.DateFormat.SHORT"));
    assert!(swift.contains(".datePickerStyle(.automatic)"));
    assert!(swift.contains(".datePickerStyle(.compact)"));
    assert!(swift.contains(".frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)"));
    assert!(swift.contains("fontFamily: \"Mazicon\""));
    assert!(swift.contains("fontFamily: \"Brand_"));
    assert!(kotlin.contains("R.font.mazicon"));
    assert!(kotlin.contains("R.font.brand_"));
    let bounds = swift
        .find(".frame(minWidth: 220, maxWidth: 260, minHeight: 64, maxHeight: 80, alignment: .top)")
        .expect("ColumnCases should exercise bounded dimensions");
    let fixed = swift
        .find(".frame(width: 240, height: 72, alignment: .top)")
        .expect("ColumnCases should exercise fixed dimensions");
    assert!(bounds < fixed, "SwiftUI fixed dimensions must wrap bounds");
    assert!(swift.contains(".frame(width: 280, alignment: .topLeading)"));
    assert!(swift.contains(".frame(width: 280, alignment: .top)"));
    assert!(swift.contains(".frame(width: 280, alignment: .topTrailing)"));
    for arrangement in [".start", ".center", ".end"] {
        assert!(
            swift.contains(&format!("horizontalArrangement: {arrangement}")),
            "RowCases should exercise SwiftUI horizontal arrangement {arrangement}"
        );
    }
    for arrangement in ["Start", "Center", "End"] {
        assert!(
            kotlin.contains(&format!(
                "horizontalArrangement = androidx.compose.foundation.layout.Arrangement.{arrangement}"
            )),
            "RowCases should exercise Compose horizontal arrangement {arrangement}"
        );
    }
    assert!(
        swift.contains(".clipped()"),
        "bounded Column children must remain in their height"
    );
    assert!(swift.contains("EaseInOut content"));
    assert!(!swift.contains("Collapsed · EaseInOut"));
    assert!(kotlin.contains("nexa_easeinout_content"));
    assert!(!kotlin.contains("nexa_collapsed_easeinout"));

    for (parameter, swift_fragment, kotlin_fragment) in [
        (
            "spacing",
            "NexaColumnPrimitive(alignment: .leading, textAlignment: .leading, spacing: 0)",
            "spacing = 0f",
        ),
        (
            "alignment Start",
            "NexaColumnPrimitive(alignment: .leading, textAlignment: .leading, spacing: 0)",
            "horizontalAlignment = Alignment.Start",
        ),
        (
            "alignment Center",
            "NexaColumnPrimitive(alignment: .center, textAlignment: .center, spacing: 8)",
            "horizontalAlignment = Alignment.CenterHorizontally",
        ),
        (
            "alignment End",
            "NexaColumnPrimitive(alignment: .trailing, textAlignment: .trailing, spacing: 20)",
            "horizontalAlignment = Alignment.End",
        ),
        (
            "padding",
            "NexaViewInsetsPrimitive(padding: EdgeInsets(top: 12, leading: 12, bottom: 12, trailing: 12)",
            "NexaViewInsetsPrimitive(paddingTop = ",
        ),
        (
            "width",
            ".frame(width: 220, alignment: .top)",
            ".width(220.dp)",
        ),
        (
            "height",
            ".frame(height: 56, alignment: .top)",
            ".height(56.dp)",
        ),
        (
            "min/max width",
            ".frame(minWidth: 210, maxWidth: 260",
            ".widthIn(min = 210.dp, max = 260.dp)",
        ),
        (
            "min/max height",
            ".frame(minWidth: 210, maxWidth: 260, minHeight: 64, maxHeight: 84, alignment: .top)",
            ".heightIn(min = 64.dp, max = 84.dp)",
        ),
        ("background", ".background(", ".background("),
        (
            "corner radius",
            ".clipShape(RoundedRectangle(cornerRadius: 14))",
            ".clip(RoundedCornerShape(14.dp))",
        ),
        ("border", ".stroke(", ".border(width = 2.dp,"),
        (
            "opacity",
            ".compositingGroup().opacity(0.45)",
            ".graphicsLayer(alpha = 0.45f, compositingStrategy = CompositingStrategy.Offscreen)",
        ),
        ("scale", ".scaleEffect(1.2)", "scaleX = 1.2f"),
        (
            "rotation",
            ".rotationEffect(.degrees(12))",
            "rotationZ = 12f",
        ),
        ("shadow", "radius: 8, x: 4, y: 6)", "Shadow(radius = 8.dp"),
        (
            "blur",
            ".blur(radius: 2)",
            ".blur(2.dp, edgeTreatment = androidx.compose.ui.draw.BlurredEdgeTreatment.Unbounded)",
        ),
        (
            "clip",
            ".clipShape(RoundedRectangle(cornerRadius: 14))",
            ".clip(RoundedCornerShape(14.dp))",
        ),
        ("zIndex", ".zIndex(2)", ".zIndex(2f)"),
        (
            "glass circle",
            ".nexaGlass(shape: .circle)",
            "val surfaceShape: Shape = CircleShape",
        ),
        (
            "glass capsule",
            ".nexaGlass(shape: .capsule)",
            "val surfaceShape: Shape = RoundedCornerShape(percent = 50)",
        ),
        (
            "glass rounded",
            ".nexaGlass(shape: .rounded(12))",
            "val surfaceShape: Shape = RoundedCornerShape(12.dp)",
        ),
        (
            "EaseIn",
            ".modifier(NexaAnimateContentSizeModifier(animation: .timingCurve(0.4, 0.0, 1.0, 1.0, duration: 0.3)))",
            "animateContentSize(animationSpec = tween(durationMillis = 300, easing = FastOutLinearInEasing))",
        ),
        (
            "EaseOut",
            ".modifier(NexaAnimateContentSizeModifier(animation: .timingCurve(0.0, 0.0, 0.2, 1.0, duration: 0.3)))",
            "animateContentSize(animationSpec = tween(durationMillis = 300, easing = LinearOutSlowInEasing))",
        ),
        (
            "EaseInOut",
            ".modifier(NexaAnimateContentSizeModifier(animation: .timingCurve(0.4, 0.0, 0.2, 1.0, duration: 0.3)))",
            "animateContentSize(animationSpec = tween(durationMillis = 300, easing = FastOutSlowInEasing))",
        ),
        (
            "Linear",
            ".modifier(NexaAnimateContentSizeModifier(animation: .linear(duration: 0.3)))",
            "animateContentSize(animationSpec = tween(durationMillis = 300, easing = LinearEasing))",
        ),
        (
            "Spring",
            ".interpolatingSpring(mass: 1, stiffness: 816.32654, damping: 45.714287, initialVelocity: 0)",
            "animateContentSize(animationSpec = spring(dampingRatio = 0.8f, stiffness = ",
        ),
        (
            "accessibility label, hint, value, and heading role",
            "label: Text(\"Column accessibility sample\")",
            "NexaAccessibilityPrimitive(",
        ),
    ] {
        assert!(
            swift.contains(swift_fragment),
            "iOS AOT omitted Column {parameter} mapping: {swift_fragment}"
        );
        assert!(
            kotlin.contains(kotlin_fragment),
            "Android AOT omitted Column {parameter} mapping: {kotlin_fragment}"
        );
    }
    assert!(swift.contains("hint: Text(\"Demonstrates Column semantics\")"));
    assert!(swift.contains("value: Text(\"Ready\")"));
    assert!(swift.contains("role: \"Header\""));
    assert!(kotlin.contains("label = NexaLocale.string(R.string."));
    assert!(kotlin.contains("hint = NexaLocale.string(R.string."));
    assert!(kotlin.contains("value = NexaLocale.string(R.string."));
    assert!(kotlin.contains("role = null,"));
    assert!(kotlin.contains("isHeading = true,"));
    assert!(swift.contains("role: \"Button\""));
    assert!(swift.contains("role: \"Link\""));
    assert!(swift.contains("role: \"Image\""));
    assert!(swift.contains("role: \"None\""));
    for label in [
        "Button role sample",
        "Link role sample",
        "Image role sample",
        "None role sample",
    ] {
        let resource = nexa_codegen::names::localization_resource_name(label);
        assert!(kotlin.contains(&format!("R.string.{resource}")));
    }
    assert!(kotlin.contains("role = \"Button\","));
    assert!(kotlin.contains("role = \"Image\","));
    assert!(swift.contains(
        ".nexaGlass(tint: Color(red: 0.882353, green: 0.113725, blue: 0.282353, opacity: 1.000000), shape: .capsule)"
    ));
    assert!(kotlin.contains("Color(0xFFE11D48).copy(alpha = 1f)"));
    assert!(kotlin.contains("val surfaceColor = MaterialTheme.colorScheme.surface"));
    assert!(kotlin.contains("it.clip(surfaceShape).background(surfaceColor, surfaceShape)"));
    assert!(kotlin.contains(".background(surfaceColor, surfaceShape)"));
    assert!(
        !kotlin.contains(".border(1.dp, MaterialTheme.colorScheme.outlineVariant, surfaceShape)")
    );
    assert!(!kotlin.contains("glassTintAlpha"));
    assert!(!kotlin.contains("Color.White.copy(alpha = 0.16f)"));

    assert!(swift.contains("minCellWidth: 160"));
    assert!(kotlin.contains("GridCells.Adaptive(minSize = 160.dp)"));
    assert!(swift.contains("NexaFastGridListPrimitive(rowCount:"));
    assert!(swift.contains("group.interItemSpacing = .fixed(spacing)"));
    assert!(swift.contains("environment.container.effectiveContentSize.width"));
    assert!(swift.contains("spacing * CGFloat(columnCount - 1)"));
    assert!(swift.contains("widthDimension: .absolute(cellWidth)"));
    assert!(swift.contains("collectionView.setCollectionViewLayout("));
    assert!(kotlin.contains("GridCells.Adaptive(minSize = 160.dp)"));
    assert!(kotlin.contains("horizontalArrangement = Arrangement.spacedBy(4.dp)"));
    assert!(kotlin.contains("verticalArrangement = Arrangement.spacedBy(4.dp)"));
    for primitive in [
        "NexaBottomSheetPrimitive(",
        "NexaContentUnavailablePrimitive(",
        "NexaNavigationSplitViewPrimitive(",
    ] {
        assert!(swift.contains(primitive), "iOS AOT omitted {primitive}");
        assert!(
            kotlin.contains(primitive),
            "Android AOT omitted {primitive}"
        );
    }
}

fn empty_module(body: Vec<Node>) -> Module {
    Module {
        app_name: "RenderParity".to_owned(),
        plugins: Vec::new(),
        plugin_assets: Vec::new(),
        enums: Vec::new(),
        structs: Vec::new(),
        functions: Vec::new(),
        background_tasks: Vec::new(),
        states: Vec::new(),
        globals: Vec::new(),
        screens: Vec::new(),
        widgets: Vec::new(),
        components: Vec::new(),
        body,
        status_bar: None,
        direction: None,
        on_appear: None,
        on_appear_async: false,
        on_disappear: None,
        on_active: None,
        on_inactive: None,
        on_background: None,
    }
}

fn keyed_fast_list_module(with_reordering: bool) -> Module {
    let item_type = nexa_ir::Type::String;
    empty_module(vec![Node::FastList {
        plan: Box::new(ListPlan::Items {
            collection: Expr::Array(vec![Expr::String("task-a".to_owned())]),
            element_type: item_type.clone(),
            item: "task".to_owned(),
            common: ListCommon {
                axis: ListAxis::Vertical,
                show_dividers: true,
                hide_horizontal_scrollbar: false,
                hide_vertical_scrollbar: false,
                reverse_layout: false,
                page_snap: false,
                item_extent: None,
                index: "index".to_owned(),
                key: Some(Expr::State("task".to_owned(), item_type.clone())),
                scroll_enabled: None,
                children: vec![Node::Text {
                    value: Expr::State("task".to_owned(), item_type),
                    style: nexa_ir::TextStyle::default(),
                }],
                on_end_reached: None,
                on_scroll: None,
                on_scroll_begin_drag: None,
                on_move: with_reordering.then(|| nexa_ir::FastListMove {
                    from: "from".to_owned(),
                    to: "to".to_owned(),
                    enabled: PropertyValue::Static(true),
                    actions: Vec::new(),
                }),
                swipe_actions: None,
                sticky_header: None,
                refresh: None,
                scroll_position: None,
                component_ref: None,
                gap: PropertyValue::Static(0.0),
            },
        }),
    }])
}

#[test]
fn shared_node_dispatch_catalog_covers_every_ir_node() {
    let (root, _) = fixture();
    let ir_source =
        fs::read_to_string(root.join("../nexa-ir/src/lib.rs")).expect("read IR declarations");
    let expected = variants(&ir_source, "Node");
    // Identity paths distinguish layout axes. The native dispatchers receive
    // the Layout variant and read its axis from the payload.
    let actual = nexa_ir::ui_semantics::NodeKind::ALL
        .iter()
        .filter(|kind| {
            !matches!(
                kind,
                nexa_ir::NodeKind::Column | nexa_ir::NodeKind::Row | nexa_ir::NodeKind::Stack
            )
        })
        .map(|kind| kind.wire_name().to_owned())
        .collect::<BTreeSet<_>>();
    assert_eq!(actual, expected);
}

#[test]
fn inventory_tracks_every_public_ir_node_and_interpreter_variant() {
    let (root, fixture) = fixture();
    let source_path = root.join(fixture["source"].as_str().expect("source path"));
    let source = fs::read_to_string(source_path).expect("read typed IR declarations");
    let inventory = fixture["ir_variants"]
        .as_object()
        .expect("IR inventory object");
    let require_coverage = std::env::var_os("NEXA_REQUIRE_HOT_RELOAD_COVERAGE").is_some();

    let inventoried_enums = inventory.keys().cloned().collect::<BTreeSet<_>>();
    assert_eq!(inventoried_enums, public_enums(&source));

    for (enum_name, entries) in inventory {
        let expected = variants(&source, enum_name);
        let entries = entries
            .as_array()
            .unwrap_or_else(|| panic!("invalid {enum_name} coverage entries"));
        let actual = entries
            .iter()
            .map(|entry| {
                for platform in ["ios", "android"] {
                    let status = entry[platform].as_str();
                    assert!(
                        matches!(
                            status,
                            Some("pending" | "covered" | "partial" | "native_rebuild" | "aot_only")
                        ),
                        "{enum_name}::{} needs an explicit {platform} coverage status",
                        entry["name"]
                    );
                    let name = entry["name"].as_str().expect("variant name");
                    if let Some(boundary) = dev_boundary(enum_name, name) {
                        assert_eq!(
                            status,
                            Some(boundary),
                            "{enum_name}::{name} has the wrong Dev boundary for {platform}"
                        );
                    } else if status == Some("native_rebuild") || status == Some("aot_only") {
                        panic!(
                            "{enum_name}::{name} has an undocumented Dev boundary for {platform}"
                        );
                    }
                    if require_coverage {
                        assert_ne!(
                            status,
                            Some("pending"),
                            "{enum_name}::{} has no {platform} coverage evidence",
                            entry["name"]
                        );
                    }
                }
                entry["name"].as_str().expect("variant name").to_owned()
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(actual, expected, "{enum_name} coverage inventory is stale");
    }
}

#[test]
fn async_expression_coverage_requires_log_only_semantic_device_evidence() {
    let (root, fixture) = fixture();
    let feature = &fixture["runtime_features"]["async_expression_evaluation"];
    let script =
        fs::read_to_string(root.join("../../scripts/test-dev-runtime-plugin-hot-reload.sh"))
            .expect("read log-only DevRuntime probe");
    let app = fs::read_to_string(root.join("tests/fixtures/dev_runtime_plugin_probe_app/App.nx"))
        .expect("read initial probe app");
    let template = fs::read_to_string(
        root.join("tests/fixtures/dev_runtime_plugin_probe_app/App.after.template"),
    )
    .expect("read hot-reload probe app");

    for platform in ["ios", "android"] {
        assert_eq!(
            feature[platform].as_str(),
            Some("covered"),
            "async expression evaluation lacks {platform} device evidence"
        );
    }
    for marker in feature["semantic_probe_markers"]
        .as_array()
        .expect("async expression semantic markers")
    {
        let marker = marker.as_str().expect("string semantic marker");
        assert!(
            script.contains(marker),
            "device probe does not wait for {marker}"
        );
        assert!(app.contains(marker), "initial app does not emit {marker}");
        assert!(
            template.contains(marker),
            "hot-reload app does not emit {marker}"
        );
    }
    assert!(script.contains("DEVRT_ASYNC_NESTED_EXPRESSION_FAIL"));
    assert!(app.contains("DEVRT_ASYNC_NESTED_EXPRESSION_FAIL"));
    assert!(template.contains("DEVRT_ASYNC_NESTED_EXPRESSION_FAIL"));
}

#[test]
fn scoped_imperative_animation_has_log_only_device_evidence() {
    let (root, fixture) = fixture();
    let feature = &fixture["runtime_features"]["scoped_imperative_animation"];
    let script =
        fs::read_to_string(root.join("../../scripts/test-dev-runtime-plugin-hot-reload.sh"))
            .expect("read log-only DevRuntime probe");
    let app = fs::read_to_string(root.join("tests/fixtures/dev_runtime_plugin_probe_app/App.nx"))
        .expect("read initial animation probe app");
    let template = fs::read_to_string(
        root.join("tests/fixtures/dev_runtime_plugin_probe_app/App.after.template"),
    )
    .expect("read hot-reload animation probe app");

    for platform in ["ios", "android"] {
        assert_eq!(
            feature[platform].as_str(),
            Some("covered"),
            "scoped imperative animation lacks {platform} device-log evidence"
        );
    }
    for marker in feature["semantic_probe_markers"]
        .as_array()
        .expect("animation semantic markers")
    {
        let marker = marker.as_str().expect("string semantic marker");
        assert!(
            script.contains(marker),
            "device probe does not wait for {marker}"
        );
        assert!(app.contains(marker), "initial app does not emit {marker}");
        assert!(
            template.contains(marker),
            "hot-reload app does not emit {marker}"
        );
    }
}

#[test]
/// Scenario labels are maintainer inventory metadata; this test does not run
/// each listed scenario on a simulator or emulator.
fn runtime_acceptance_scenarios_have_explicit_dual_platform_status() {
    let (_, fixture) = fixture();
    let scenarios = fixture["runtime_scenarios"]
        .as_object()
        .expect("runtime scenario inventory");
    let require_coverage = std::env::var_os("NEXA_REQUIRE_HOT_RELOAD_COVERAGE").is_some();
    for (name, status) in scenarios {
        for platform in ["ios", "android"] {
            let value = status[platform].as_str();
            assert!(
                matches!(value, Some("pending" | "covered")),
                "scenario {name} needs an explicit {platform} test status"
            );
            if require_coverage {
                assert_eq!(
                    value,
                    Some("covered"),
                    "scenario {name} is not covered on {platform}"
                );
            }
        }
    }
}

#[test]
/// Feature labels describe current boundaries and are not runtime test results.
fn runtime_feature_gaps_have_explicit_dual_platform_status() {
    let (_, fixture) = fixture();
    let features = fixture["runtime_features"]
        .as_object()
        .expect("runtime feature inventory");
    let require_coverage = std::env::var_os("NEXA_REQUIRE_HOT_RELOAD_COVERAGE").is_some();
    for (name, status) in features {
        for platform in ["ios", "android"] {
            let value = status[platform].as_str();
            assert!(
                matches!(
                    value,
                    Some("pending" | "covered" | "partial" | "native_rebuild" | "aot_only")
                ),
                "runtime feature {name} needs an explicit {platform} test status"
            );
            if require_coverage {
                assert_ne!(
                    value,
                    Some("pending"),
                    "runtime feature {name} has no audited boundary for {platform}"
                );
            }
        }
    }
}

#[test]
fn plugin_hot_reload_coverage_uses_log_only_semantic_device_evidence() {
    let (root, fixture) = fixture();
    let script =
        fs::read_to_string(root.join("../../scripts/test-dev-runtime-plugin-hot-reload.sh"))
            .expect("read log-only plugin hot-reload probe");
    let probe_sources = [
        root.join("tests/fixtures/dev_runtime_plugin_probe_app/App.nx"),
        root.join("tests/fixtures/dev_runtime_plugin_probe_app/ProbePanel.nx"),
    ]
    .map(|path| fs::read_to_string(path).expect("read plugin probe source"))
    .join("\n");
    let features = fixture["runtime_features"]
        .as_object()
        .expect("runtime feature inventory");
    let expected = [
        "plugin_service_call_shapes",
        "typed_plugin_error_catches",
        "plugin_native_class_scalar_constructors_and_methods",
        "native_plugin_properties_events_and_components",
    ];

    assert!(script.contains("logcat"));
    assert!(script.contains("log stream"));
    assert!(script.contains("cp \"$app_fixture/ProbePanel.nx\" \"$tmp_root/ProbePanel.nx\""));
    assert!(script.contains("wait_for_marker \"$native_log\" DEVRT_IMPORTED_COMPONENT_PASS"));
    assert!(script.contains("Rebuilding native app"));

    for feature_name in expected {
        let feature = &features[feature_name];
        for platform in ["ios", "android"] {
            assert_eq!(
                feature[platform].as_str(),
                Some("covered"),
                "{feature_name} requires successful semantic device evidence on {platform}"
            );
        }
        let markers = feature["semantic_probe_markers"]
            .as_array()
            .unwrap_or_else(|| panic!("{feature_name} has no semantic probe markers"));
        assert!(
            !markers.is_empty(),
            "{feature_name} has no probe assertions"
        );
        for marker in markers {
            let marker = marker.as_str().expect("probe marker string");
            assert!(script.contains(marker), "probe does not wait for {marker}");
            assert!(
                probe_sources.contains(marker),
                "plugin probe source does not assert {marker}"
            );
        }
    }
}

#[test]
fn hot_reload_latency_gate_checks_end_to_end_apply_on_both_platforms() {
    let (root, _) = fixture();
    let script = fs::read_to_string(root.join("../../tests/hot-reload-latency.sh"))
        .expect("read end-to-end hot-reload latency gate");

    for marker in [
        "time.monotonic_ns()",
        "os.replace(temporary, path)",
        "hr_get_patch_count",
        "Nexa %s hot reload %s applied in %s ms (budget: 1000 ms)",
        "hr_wait_for_visible_text \"Reload 3\"",
    ] {
        assert!(script.contains(marker), "latency gate omitted {marker}");
    }
    assert!(
        script.contains("for revision in 1 2 3"),
        "latency gate must sample 3 edits"
    );
}

#[test]
fn local_hot_reload_scripts_cover_components_and_fast_list() {
    let (root, _) = fixture();
    let components = fs::read_to_string(root.join("../../tests/hot-reload-components.sh"))
        .expect("read cross-platform component smoke gate");

    let fast_list = fs::read_to_string(root.join("../../tests/hot-reload-fast-list.sh"))
        .expect("read cross-platform FastList smoke gate");
    assert!(fast_list.contains("xcodebuild test"));
    assert!(fast_list.contains("wait_for_visible_text \"Reloaded 15\""));
    assert!(components.contains("Nexa app state restarted in the running app."));
    assert!(components.contains("Android Button action did not update state"));
    assert!(components.contains("Android If branch did not update after Button interaction"));
    assert!(components.contains("text=\"Size classes: "));
    assert!(
        !components.contains("input swipe 360"),
        "Android smoke interactions must use device-derived coordinates"
    );
}

#[test]
fn action_enabled_fast_list_container_keeps_full_width_and_row_insets() {
    let action_list = keyed_fast_list_module(true);
    let android_aot = KotlinBackend.generate(&action_list);
    let android_dev = KotlinBackend
        .generate_for_dev_with_project_features(&empty_module(Vec::new()))
        .0;
    let ios_aot = SwiftBackend.generate(&action_list);
    let ios_dev = SwiftBackend.generate_for_dev(&empty_module(Vec::new()));

    for (label, source) in [
        ("Android AOT", android_aot.as_str()),
        ("Android DevRuntime", android_dev.as_str()),
    ] {
        assert!(
            source.contains("horizontal = androidx.compose.ui.unit.Dp(0.toFloat())"),
            "{label} must keep the native list container horizontally edge-to-edge"
        );
        assert!(
            source.contains("horizontal = androidx.compose.ui.unit.Dp(16.toFloat())"),
            "{label} must retain the native row's content inset"
        );
    }

    for (label, source) in [
        ("iOS AOT", ios_aot.as_str()),
        ("iOS DevRuntime", ios_dev.as_str()),
    ] {
        assert!(
            source.contains("CGFloat(0),\n                for: .scrollContent"),
            "{label} must remove horizontal inset from the native list container"
        );
        assert!(
            source.contains("leading: CGFloat(16)") && source.contains("trailing: CGFloat(16)"),
            "{label} must retain the native row's content inset"
        );
    }
}

#[test]
fn fast_list_parity_sample_keeps_reverse_and_callback_positions_independent() {
    use nexa_syntax::ast::{ChildBody, Expr, Node};

    fn find_fast_list(nodes: &[Node]) -> Option<&nexa_syntax::ast::ComponentInvocation> {
        for node in nodes {
            let Node::ComponentInvocation(invocation) = node else {
                continue;
            };
            if invocation.name == "FastList" {
                return Some(invocation);
            }
            if let ChildBody::Nodes(children) = &invocation.children
                && let Some(list) = find_fast_list(children)
            {
                return Some(list);
            }
        }
        None
    }

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = fs::read_to_string(root.join("../../examples/component-parity/App.nx"))
        .expect("read component parity app");
    let app = nexa_syntax::parse(&source).expect("parse component parity app");
    let screen = app
        .screens
        .iter()
        .find(|screen| screen.name == "FastListCases")
        .expect("find FastListCases screen");
    let pager = screen
        .body
        .iter()
        .find_map(|node| match node {
            Node::ComponentInvocation(invocation) if invocation.name == "PagePager" => {
                Some(invocation)
            }
            _ => None,
        })
        .expect("find FastList cases pager");
    let tabs = match &pager.children {
        ChildBody::Tabs(tabs) => tabs,
        _ => panic!("FastList cases pager must contain tabs"),
    };
    let scroll_position_for_tab = |tab_index: i32| {
        let tab = tabs
            .iter()
            .find(|tab| matches!(&tab.index, Expr::Number(value, _) if value == &tab_index.to_string()))
            .unwrap_or_else(|| panic!("find FastList parity tab {tab_index}"));
        let list = find_fast_list(&tab.children)
            .unwrap_or_else(|| panic!("tab {tab_index} must contain a FastList"));
        let position = list.arguments.get("scrollPosition");
        match position {
            Some(Expr::Name(state, _)) => state.as_str(),
            _ => panic!("tab {tab_index} FastList must use a named scroll-position state"),
        }
    };

    assert_eq!(scroll_position_for_tab(1), "reverseListPosition");
    assert_eq!(scroll_position_for_tab(7), "listPosition");
}
