use nexa_syntax::ast::{ArithmeticOp, BinaryOp, ChildBody, Expr, Node, Stmt};

#[test]
fn parses_plugin_import_alias_before_app_declaration() {
    let app = nexa_syntax::parse(
        r#"plugin "./video-player" as Video
        app Demo {
             Text("ready")
        }"#,
    )
    .expect("valid plugin import and app syntax");

    assert_eq!(app.plugins.len(), 1);
    assert_eq!(app.plugins[0].path, "./video-player");
    assert_eq!(app.plugins[0].namespace, "Video");
}

#[test]
fn parses_top_level_async_function_declaration() {
    let program = nexa_syntax::parse_program(
        r#"async fn readReceipt() -> Int32 { return 1 }
        app Demo {  Text("ready")  }"#,
    )
    .expect("top-level async functions should parse");

    assert_eq!(program.functions.len(), 1);
    assert!(program.functions[0].is_async);
}

#[test]
fn tuple_constructor_arity_mismatches_return_parser_diagnostics() {
    for (expression, expected) in [
        ("Pair(\"receipt\")", "Pair requires exactly 2 values"),
        ("Triple(\"receipt\", 7)", "Triple requires exactly 3 values"),
    ] {
        let source = format!(
            "app ReceiptSummary {{ state value: String = {expression}  Text(\"Ready\")  }}"
        );
        let error = nexa_syntax::parse(&source)
            .expect_err("invalid tuple constructor arity should be a source diagnostic");
        assert!(error.message.contains(expected), "{}", error.message);
    }
}

#[test]
fn database_declarations_are_not_part_of_core_language_syntax() {
    let error = nexa_syntax::parse(
        r#"database TodoDatabase("todo") { migration 1 { "CREATE TABLE tasks(id INTEGER)" } }
        app Todo {  Text("ready")  }"#,
    )
    .expect_err("database-specific declarations belong to plugins, not core grammar");
    assert!(error.message.contains("expected an `import`, `plugin`"));
}

#[test]
fn ordinary_strings_keep_escape_processing_with_raw_strings_available() {
    let app = nexa_syntax::parse(r#"app Demo {  Text("line\\nnext")  }"#)
        .expect("ordinary and raw string forms should parse");

    let nexa_syntax::ast::Node::ComponentInvocation(invocation) = &app.body[0] else {
        panic!("expected Text invocation");
    };
    let nexa_syntax::ast::Expr::String(text, _) = &invocation.positional[0] else {
        panic!("expected ordinary string argument");
    };
    assert_eq!(text, "line\\nnext");
}

#[test]
fn raw_strings_keep_interpolation_markers_literal() {
    let app = nexa_syntax::parse(
        r#"app Demo {
            Text("""$HOME and \(verbatim)
next""")
            Text("Hello $name, \(1 + 2)")
        }"#,
    )
    .expect("raw and ordinary strings parse side by side");

    let [
        Node::ComponentInvocation(raw),
        Node::ComponentInvocation(ordinary),
    ] = app.body.as_slice()
    else {
        panic!("expected two Text invocations");
    };
    assert!(matches!(
        &raw.positional[0],
        Expr::String(value, _) if value == "$HOME and \\(verbatim)\nnext"
    ));
    assert!(matches!(
        &ordinary.positional[0],
        Expr::Interpolation(parts, _) if parts.iter().any(|part| matches!(
            part, nexa_syntax::ast::StringPart::Name(name) if name == "name"
        )) && parts.iter().any(|part| matches!(part, nexa_syntax::ast::StringPart::Expression(_)))
    ));
}

#[test]
fn parses_regex_literals_with_portable_flags_and_keeps_division() {
    let app = nexa_syntax::parse(
        r#"app RegexApp {
            state matcher: Regex = /foo\/bar[0-9/]+/ims
            state ratio: Float64 = 8 / 2
             Text("ready")
        }"#,
    )
    .expect("regex literals and division should parse in their expression positions");

    assert!(matches!(
        &app.states[0].initial,
        Expr::CallNamed { name, arguments, .. }
            if name == "Regex"
                && matches!(arguments.get("pattern"), Some(Expr::String(pattern, _))
                    if pattern == "(?ims)foo\\/bar[0-9/]+")
    ));
    assert!(matches!(
        &app.states[1].initial,
        Expr::Arithmetic(_, ArithmeticOp::Divide, _, _)
    ));
}

#[test]
fn regex_literals_reject_unsupported_and_repeated_flags() {
    let unsupported =
        nexa_syntax::parse(r#"app RegexApp { state matcher: Regex = /item/x  Text("ready")  }"#)
            .expect_err("unsupported regex flags should be diagnosed");
    assert!(
        unsupported
            .message
            .contains("unsupported regular expression flag `x`")
    );

    let repeated =
        nexa_syntax::parse(r#"app RegexApp { state matcher: Regex = /item/ii  Text("ready")  }"#)
            .expect_err("repeated regex flags should be diagnosed");
    assert!(
        repeated
            .message
            .contains("regular expression flag `i` is repeated")
    );
}

#[test]
fn parses_app_scoped_periodic_background_task() {
    let app = nexa_syntax::parse(
        r#"app Demo {
            background task Refresh(identifier: "dev.example.refresh", everyMinutes: 60) {
                Storage.setString(key: "last-run", value: "ok")
            }
             Text("ready")
        }"#,
    )
    .expect("background task declaration should parse");

    assert_eq!(app.background_tasks.len(), 1);
    assert_eq!(app.background_tasks[0].name, "Refresh");
    assert_eq!(app.background_tasks[0].identifier, "dev.example.refresh");
    assert_eq!(app.background_tasks[0].interval_minutes, 60);
    assert_eq!(app.background_tasks[0].body.len(), 1);
}

#[test]
fn parses_theme_font_style_overrides() {
    let app = nexa_syntax::parse(
        r#"app Typography {
            theme {
                fontStyle Headline(size: 21, weight: Semibold, family: "Inter")
                fontStyle Caption(weight: Medium)
            }
             Text("Typography", fontStyle: Headline)
        }"#,
    )
    .expect("theme font styles should accept optional size and weight overrides");

    let theme = app.theme.expect("theme declaration");
    assert_eq!(theme.tokens.len(), 2);
    assert!(matches!(
        &theme.tokens[0].value,
        nexa_syntax::ast::ThemeTokenValue::FontStyle {
            size: Some(_),
            weight: Some(_),
            family: Some(_)
        }
    ));
    assert!(matches!(
        &theme.tokens[1].value,
        nexa_syntax::ast::ThemeTokenValue::FontStyle {
            size: None,
            weight: Some(_),
            family: None
        }
    ));

    let invalid_option = nexa_syntax::parse(
        r#"app Typography {
            theme { fontStyle Body(fontSize: 18) }
             Text("Typography")
        }"#,
    )
    .expect_err("fontStyle theme tokens must reject unsupported option names");
    assert!(invalid_option.message.contains("unknown option `fontSize`"));
}

#[test]
fn rejects_duplicate_background_task_identifiers() {
    let error = nexa_syntax::parse(
        r#"app Demo {
            background task First(identifier: "dev.example.refresh", everyMinutes: 60) {}
            background task Second(identifier: "dev.example.refresh", everyMinutes: 90) {}
             Text("ready")
        }"#,
    )
    .expect_err("two task declarations cannot register one operating-system identifier");

    assert!(error.to_string().contains("declared more than once"));
}

#[test]
fn parses_qualified_native_class_component_parameter_types() {
    let app = nexa_syntax::parse(
        r#"
        component PlayerSurface(player: Video.VideoPlayer) {
             Text("player")
        }
        app Demo {
             PlayerSurface(player: player)
        }
        "#,
    )
    .expect("qualified native class types should parse in component parameters");

    assert!(matches!(
        &app.components[0].parameters[0].ty,
        nexa_syntax::ast::TypeSyntax::Named(name, _) if name == "Video.VideoPlayer"
    ));
}

#[test]
fn parses_native_property_assignment_in_action() {
    let app = nexa_syntax::parse(
        r#"app Demo {
            let player = Player()

                Button("Set volume") {
                    player.volume = 0.5
                }

        }"#,
    )
    .expect("valid app syntax");

    let Node::ComponentInvocation(invocation) = &app.body[0] else {
        panic!("expected a button node");
    };
    assert_eq!(invocation.name, "Button");
    let ChildBody::Actions(actions) = &invocation.children else {
        panic!("expected button actions");
    };
    assert!(matches!(
        &actions[0],
        Stmt::NativePropertyAssign {
            receiver: Expr::Name(receiver, _),
            property,
            value: Expr::Number(raw, _),
            ..
        } if receiver == "player" && property == "volume" && raw == "0.5"
    ));
}

#[test]
fn parses_try_catch_action_blocks() {
    let app = nexa_syntax::parse(
        r#"
        app Demo {
            state failed = false

                Button("Load") {
                    try {
                        Download.fetch()
                    } catch {
                        failed = true
                    }
                }

        }
        "#,
    )
    .expect("try/catch action blocks should parse");

    let Node::ComponentInvocation(invocation) = &app.body[0] else {
        panic!("expected a button node");
    };
    assert_eq!(invocation.name, "Button");
    let ChildBody::Actions(actions) = &invocation.children else {
        panic!("expected button actions");
    };
    assert!(
        matches!(actions.as_slice(), [Stmt::TryCatch { body, error_catches, catch_body, .. }]
        if matches!(body.as_slice(), [Stmt::Expression { .. }])
            && error_catches.is_empty()
            && matches!(catch_body.as_deref(), Some([Stmt::Assign { name, .. }]) if name == "failed"))
    );
}

#[test]
fn parses_typed_error_catch_variants_and_payload_bindings() {
    let app = nexa_syntax::parse(
        r#"
        app Demo {
            state failed = false
            state message = ""

                Button("Load") {
                    try {
                        await Video.prepare()
                    } catch {
                        case Video.PlayerError.invalidUrl {
                            failed = true
                        }
                        case Video.PlayerError.decodingFailed(message) {
                            message = message
                        }
                    }
                }

        }
        "#,
    )
    .expect("typed error catch cases should parse");

    let Node::ComponentInvocation(invocation) = &app.body[0] else {
        panic!("expected a button node");
    };
    assert_eq!(invocation.name, "Button");
    let ChildBody::Actions(actions) = &invocation.children else {
        panic!("expected button actions");
    };
    let [
        Stmt::TryCatch {
            error_catches,
            catch_body,
            ..
        },
    ] = actions.as_slice()
    else {
        panic!("expected a typed try/catch action");
    };
    assert_eq!(error_catches.len(), 2);
    assert_eq!(error_catches[0].namespace, "Video");
    assert_eq!(error_catches[0].error_name, "PlayerError");
    assert_eq!(error_catches[0].variant, "invalidUrl");
    assert!(error_catches[0].bindings.is_empty());
    assert_eq!(error_catches[1].variant, "decodingFailed");
    assert_eq!(error_catches[1].bindings, ["message"]);
    assert!(catch_body.is_none());
}

#[test]
fn parses_chained_and_flat_catch_clauses() {
    let app = nexa_syntax::parse(
        r#"
        app Demo {

                Button("Run") {
                    try {
                        let res = Database.query()
                    } catch (e: SQLite.Error.QueryFailed(msg)) {
                        let err = msg
                    } catch (SQLite.Error.ConnectionClosed) {
                        let disconnected = true
                    } catch (err) {
                        let fallback = true
                    }
                }

        }
        "#,
    )
    .expect("chained catch clauses should parse successfully");

    let Node::ComponentInvocation(invocation) = &app.body[0] else {
        panic!("expected a button node");
    };
    let ChildBody::Actions(actions) = &invocation.children else {
        panic!("expected button actions");
    };
    let [
        Stmt::TryCatch {
            error_catches,
            catch_body,
            ..
        },
    ] = actions.as_slice()
    else {
        panic!("expected a try/catch action");
    };
    assert_eq!(error_catches.len(), 2);
    assert_eq!(error_catches[0].namespace, "SQLite");
    assert_eq!(error_catches[0].error_name, "Error");
    assert_eq!(error_catches[0].variant, "QueryFailed");
    assert_eq!(error_catches[0].bindings, ["msg"]);

    assert_eq!(error_catches[1].namespace, "SQLite");
    assert_eq!(error_catches[1].error_name, "Error");
    assert_eq!(error_catches[1].variant, "ConnectionClosed");
    assert!(error_catches[1].bindings.is_empty());

    assert!(catch_body.is_some());
}

#[test]
fn parses_returns_inside_if_and_catch_all_function_blocks() {
    let program = nexa_syntax::parse_program(
        r#"
        async fn readValue() -> Bool {
            if true {
                return true
            } else {
                try {
                    await Database.read()
                    return true
                } catch {
                    else { return false }
                }
            }
        }
        app Demo {  Text("ready")  }
        "#,
    )
    .expect("function returns should be accepted inside nested recovery blocks");

    assert_eq!(program.functions.len(), 1);
    assert!(matches!(
        program.functions[0].body.as_slice(),
        [Stmt::If {
            then_branch,
            else_branch: Some(else_branch),
            ..
        }] if matches!(then_branch.as_slice(), [Stmt::Return { .. }])
            && matches!(else_branch.as_slice(), [Stmt::TryCatch {
                catch_body: Some(catch_body), ..
            }] if matches!(catch_body.as_slice(), [Stmt::Return { .. }]))
    ));
}

#[test]
fn parses_qualified_service_calls_in_action_blocks() {
    let app = nexa_syntax::parse(
        r#"app Demo {

                Button("Register") {
                    Push.register()
                }

        }"#,
    )
    .expect("valid qualified service call");
    let Node::ComponentInvocation(invocation) = &app.body[0] else {
        panic!("expected a button node");
    };
    assert_eq!(invocation.name, "Button");
    let ChildBody::Actions(actions) = &invocation.children else {
        panic!("expected button actions");
    };
    assert!(matches!(
        &actions[0],
        Stmt::Expression {
            expression: Expr::QualifiedCall { namespace, name, .. },
            ..
        } if namespace == "Push" && name == "register"
    ));
}

#[test]
fn parses_generic_qualified_service_calls_in_action_blocks() {
    let app = nexa_syntax::parse(
        r#"app Demo {

                Button("Store") {
                    Storage.write<Array<String?>>(values)
                }

        }"#,
    )
    .expect("generic qualified service calls should parse");
    let Node::ComponentInvocation(invocation) = &app.body[0] else {
        panic!("expected a button node");
    };
    let ChildBody::Actions(actions) = &invocation.children else {
        panic!("expected button actions");
    };
    assert!(
        matches!(
            &actions[0],
            Stmt::Expression {
                expression: Expr::QualifiedCall {
                    namespace,
                    name,
                    type_arguments,
                    ..
                },
                ..
            } if namespace == "Storage"
                && name == "write"
                && type_arguments.len() == 1
        ),
        "unexpected generic qualified call AST: {:#?}",
        actions[0]
    );
}

#[test]
fn parses_instance_event_handlers_with_and_without_payload_bindings() {
    let app = nexa_syntax::parse(
        r#"app Demo {
            let player = Player()
            state finished = false

                onAppear {
                    player.ended { finished = true }
                    player.progressChanged { position, duration ->
                        finished = position > 0.0 && duration > 0.0
                    }
                }

        }"#,
    )
    .expect("valid event handler syntax");

    let Node::ComponentInvocation(invocation) = &app.body[0] else {
        panic!("expected an onAppear node");
    };
    assert_eq!(invocation.name, "onAppear");
    let ChildBody::Actions(actions) = &invocation.children else {
        panic!("expected onAppear actions");
    };
    assert!(matches!(
        &actions[0],
        Stmt::NativeEventSubscribe {
            receiver: Expr::Name(receiver, _),
            event,
            parameters,
            actions: handler,
            ..
        } if receiver == "player" && event == "ended" && parameters.is_empty()
            && matches!(&handler[0], Stmt::Assign { name, .. } if name == "finished")
    ));
    assert!(matches!(
        &actions[1],
        Stmt::NativeEventSubscribe {
            event,
            parameters,
            actions: handler,
            ..
        } if event == "progressChanged" && parameters == &["position", "duration"]
            && matches!(&handler[0], Stmt::Assign { name, .. } if name == "finished")
    ));
}

#[test]
fn parses_native_component_event_modifiers() {
    let app = nexa_syntax::parse(
        r#"app Demo {
            state tapped = false

                Video.VideoView(player: player, controls: true).onTapped {
                    tapped = true
                }

        }"#,
    )
    .expect("valid native component event modifier");

    let Node::NativeComponentCall {
        namespace,
        name,
        event_handlers,
        ..
    } = &app.body[0]
    else {
        panic!("expected a native component call");
    };
    assert_eq!(namespace, "Video");
    assert_eq!(name, "VideoView");
    assert_eq!(event_handlers.len(), 1);
    assert_eq!(event_handlers[0].property, "onTapped");
    assert!(event_handlers[0].parameters.is_empty());
    assert!(matches!(
        &event_handlers[0].actions[0],
        Stmt::Assign { name, .. } if name == "tapped"
    ));
}

#[test]
fn parses_postfix_try_propagation_operator() {
    let app = nexa_syntax::parse(
        r#"app Demo {
            fn fetch_user() -> Result<String, String> {
                let user = fetch_data()?
                return Ok(user)
            }

                Text("OK")

        }"#,
    )
    .expect("valid result and try expression");

    assert_eq!(app.functions.len(), 1);
    let function = &app.functions[0];
    assert_eq!(function.body.len(), 2);
    assert!(matches!(
        &function.body[0],
        Stmt::Let {
            initial: Expr::Try { .. },
            ..
        }
    ));
}

#[test]
fn parses_arithmetic_precedence_unary_negation_and_compound_assignment() {
    let app = nexa_syntax::parse(
        r#"app Demo {
            state value: Int32 = 0

                Button("Arithmetic") {
                    value += 2 + 3 * 4 - 5 / 1 % 2
                    value -= 1
                    value *= 2
                    value /= 3
                    value %= 4
                    value = -value
                }

        }"#,
    )
    .expect("arithmetic expressions and compound assignments should parse");

    let Node::ComponentInvocation(button) = &app.body[0] else {
        panic!("expected a button node");
    };
    let ChildBody::Actions(actions) = &button.children else {
        panic!("expected button actions");
    };
    assert_eq!(actions.len(), 6);
    let Stmt::Assign {
        value: Expr::Add(left, right, _),
        ..
    } = &actions[0]
    else {
        panic!("expected `+=` to lower to an addition assignment");
    };
    assert!(matches!(left.as_ref(), Expr::Name(name, _) if name == "value"));
    assert!(matches!(
        right.as_ref(),
        Expr::Arithmetic(
            add,
            ArithmeticOp::Subtract,
            modulo,
            _
        ) if matches!(add.as_ref(), Expr::Add(_, product, _) if matches!(product.as_ref(), Expr::Arithmetic(_, ArithmeticOp::Multiply, _, _)))
            && matches!(modulo.as_ref(), Expr::Arithmetic(divide, ArithmeticOp::Remainder, _, _) if matches!(divide.as_ref(), Expr::Arithmetic(_, ArithmeticOp::Divide, _, _)))
    ));
    assert!(matches!(
        &actions[1],
        Stmt::Assign {
            value: Expr::Arithmetic(_, ArithmeticOp::Subtract, _, _),
            ..
        }
    ));
    assert!(matches!(
        &actions[2],
        Stmt::Assign {
            value: Expr::Arithmetic(_, ArithmeticOp::Multiply, _, _),
            ..
        }
    ));
    assert!(matches!(
        &actions[3],
        Stmt::Assign {
            value: Expr::Arithmetic(_, ArithmeticOp::Divide, _, _),
            ..
        }
    ));
    assert!(matches!(
        &actions[4],
        Stmt::Assign {
            value: Expr::Arithmetic(_, ArithmeticOp::Remainder, _, _),
            ..
        }
    ));
    assert!(matches!(
        &actions[5],
        Stmt::Assign { value: Expr::Negate(value, _), .. }
            if matches!(value.as_ref(), Expr::Name(name, _) if name == "value")
    ));
}

#[test]
fn parses_ranges_as_collection_method_arguments() {
    let app = nexa_syntax::parse(
        r#"app Demo {
            state values: Array<Int32> = [1, 2, 3]

                Text(values.slice(1..3))

        }"#,
    )
    .expect("slice range arguments should parse");

    let Node::ComponentInvocation(text) = &app.body[0] else {
        panic!("expected a text node");
    };
    let [Expr::MethodCall { arguments, .. }] = text.positional.as_slice() else {
        panic!("expected a collection method call");
    };
    assert!(matches!(
        arguments.as_slice(),
        [Expr::Range {
            start,
            end,
            inclusive: true,
            step: None,
            ..
        }] if matches!(start.as_ref(), Expr::Number(value, _) if value == "1")
            && matches!(end.as_ref(), Expr::Number(value, _) if value == "3")
    ));
}

#[test]
fn parses_closed_transition_modifiers_on_if_and_when_blocks() {
    let app = nexa_syntax::parse(
        r#"app Demo {
            state visible = false

                if visible { Text("shown") }.transition(.fade, animation: Tween(duration: 0.24, easing: EaseOut))
                when visible {
                    true: { Text("yes") }
                    else: { Text("no") }
                }.transition(.slide(from: .bottom))

        }"#,
    )
    .expect("conditional transition syntax should parse");

    assert!(matches!(
        &app.body[0],
        Node::If {
            transition: Some(nexa_syntax::ast::ViewTransition::Fade),
            transition_animation: Some(_),
            ..
        }
    ));
    assert!(matches!(
        &app.body[1],
        Node::When {
            transition: Some(nexa_syntax::ast::ViewTransition::SlideFromBottom),
            ..
        }
    ));
}

#[test]
fn parses_when_without_else_for_semantic_exhaustiveness_check() {
    let app = nexa_syntax::parse(
        r#"app ExhaustiveWhen {
            state ready = false

                when ready {
                    true: { Text("ready") }
                    false: { Text("waiting") }
                }

        }"#,
    )
    .expect("the parser should leave exhaustiveness checking to the compiler");

    assert!(matches!(
        app.body.first(),
        Some(Node::When {
            has_else: false,
            cases,
            ..
        }) if cases.len() == 2
    ));
}

#[test]
fn conditional_transitions_reject_unknown_edges() {
    let error = nexa_syntax::parse(
        r#"app Demo {
            state visible = false
             if visible { Text("shown") }.transition(.slide(from: .top))
        }"#,
    )
    .expect_err("unsupported transition edges should be rejected");

    assert!(
        error
            .message
            .contains("support `.bottom`, `.left`, and `.right`")
    );
}

#[test]
fn parses_if_expressions_as_typed_value_branches() {
    let app = nexa_syntax::parse(
        r#"app Demo {

                Text(if true { "enabled" } else { "disabled" })

        }"#,
    )
    .expect("value-producing if expressions should parse");

    let Node::ComponentInvocation(text) = &app.body[0] else {
        panic!("expected a text component");
    };
    assert!(matches!(
        text.positional.as_slice(),
        [Expr::Conditional {
            condition,
            then_value,
            else_value,
            ..
        }] if matches!(condition.as_ref(), Expr::Bool(true, _))
            && matches!(then_value.as_ref(), Expr::String(value, _) if value == "enabled")
            && matches!(else_value.as_ref(), Expr::String(value, _) if value == "disabled")
    ));
}

#[test]
fn interpolation_syntax_errors_point_to_the_enclosing_source_literal() {
    for (expression, message) in [("`", "unexpected character"), ("1 +", "expected a string")] {
        let literal = format!(r#""Préambule \t \({expression})""#);
        let source = format!("app Broken {{\n\n  Text({literal})\n}}");
        let error = nexa_syntax::parse(&source).expect_err("invalid interpolation expression");
        assert!(error.message.contains(message), "{error}");
        assert_eq!((error.span.line, error.span.column), (3, 8));
        assert_eq!(
            source.get(error.span.start..error.span.end),
            Some(literal.as_str())
        );
    }
}

#[test]
fn parses_ternary_expressions_with_comparison_precedence() {
    let app = nexa_syntax::parse(
        r#"app Demo {
            state count: Int32 = 1
            state enabled: Bool? = null

                Text(count > 0 ? "positive" : "zero")
                Text(enabled ?? false ? "enabled" : "disabled")

        }"#,
    )
    .expect("ternary value expressions should parse");

    let Node::ComponentInvocation(text) = &app.body[0] else {
        panic!("expected a text component");
    };
    assert!(matches!(
        text.positional.as_slice(),
        [Expr::Conditional {
            condition,
            then_value,
            else_value,
            ..
        }] if matches!(condition.as_ref(), Expr::Binary(_, BinaryOp::Greater, _, _))
            && matches!(then_value.as_ref(), Expr::String(value, _) if value == "positive")
            && matches!(else_value.as_ref(), Expr::String(value, _) if value == "zero")
    ));

    let Node::ComponentInvocation(text) = &app.body[1] else {
        panic!("expected a second text component");
    };
    assert!(matches!(
        text.positional.as_slice(),
        [Expr::Conditional {
            condition,
            ..
        }] if matches!(condition.as_ref(), Expr::Coalesce(_, _, _))
    ));
}

#[test]
fn parses_component_style_arguments_and_callback_modifiers() {
    let app = nexa_syntax::parse(
        r##"app Demo {

                Text("Hi", fontSize: 18, fontWeight: Bold, padding: 12)
                Column(
                    padding: 12,
                    opacity: 0.8,
                    scale: 1.1,
                    rotation: -6,
                    shadow: Shadow(4, 1, -2, "#00000080"),
                    blur: 2,
                    clip: Rounded(12),
                    zIndex: -3
                ) {
                    Text("Tap")
                }
                Pressable() { Text("Tap") }.onTap { }

        }"##,
    )
    .expect("style arguments and callback modifiers should parse");

    let Node::ComponentInvocation(text) = &app.body[0] else {
        panic!("expected a text component");
    };
    assert_eq!(text.arguments.len(), 3);
    assert!(matches!(
        text.arguments.get("fontSize"),
        Some(Expr::Number(value, _)) if value == "18"
    ));
    assert!(matches!(
        text.arguments.get("fontWeight"),
        Some(Expr::Name(value, _)) if value == "Bold"
    ));
    assert!(matches!(
        text.arguments.get("padding"),
        Some(Expr::Number(value, _)) if value == "12"
    ));
    let Node::ComponentInvocation(layout) = &app.body[1] else {
        panic!("expected a layout component");
    };
    for style in [
        "padding", "opacity", "scale", "rotation", "shadow", "blur", "clip", "zIndex",
    ] {
        assert!(
            layout.arguments.contains_key(style),
            "missing `{style}` style argument"
        );
    }
    let Node::ComponentInvocation(pressable) = &app.body[2] else {
        panic!("expected a pressable component");
    };
    assert_eq!(pressable.modifiers[0].name, "onTap");
}

#[test]
fn pressable_requires_tap_modifier_in_catalog_grammar() {
    let error = nexa_syntax::parse(
        r#"app Demo {
             Pressable() { Text("Tap") }
        }"#,
    )
    .expect_err("Pressable without its required tap handler should fail parsing");

    assert!(
        error
            .message
            .contains("Pressable requires an `.onTap { ... }` action block"),
        "{error}"
    );
}

#[test]
fn rejects_visual_styles_as_dot_modifiers() {
    for (component, modifier) in [
        ("Text(\"Hi\")", ".fontSize(18)"),
        ("Text(\"Hi\")", ".bold()"),
        ("Text(\"Hi\")", ".padding(12)"),
        ("Column { Text(\"Hi\") }", ".opacity(0.8)"),
        ("Column { Text(\"Hi\") }", ".scale(1.1)"),
        ("Column { Text(\"Hi\") }", ".rotation(15)"),
        (
            "Column { Text(\"Hi\") }",
            ".shadow(radius: 4, x: 0, y: 2, color: \"#00000040\")",
        ),
        ("Column { Text(\"Hi\") }", ".blur(2)"),
        ("Column { Text(\"Hi\") }", ".clip(shape: Rounded(12))"),
        ("Column { Text(\"Hi\") }", ".zIndex(1)"),
    ] {
        let source = format!("app Demo {{  {component}{modifier}  }}");
        let error = nexa_syntax::parse(&source)
            .expect_err("visual styling should be expressed with component arguments");
        assert!(error.to_string().contains("unknown"), "{error}");
    }
}

#[test]
fn parses_named_spring_response_and_damping_options() {
    let app = nexa_syntax::parse(
        r#"app Demo {
             Column(animation: Spring(response: 0.35, damping: 0.8)) { Text("animated") }
        }"#,
    )
    .expect("named spring parameters should parse");
    let nexa_syntax::ast::Node::ComponentInvocation(column) = &app.body[0] else {
        panic!("expected Column invocation");
    };
    let Some(nexa_syntax::ast::Expr::Call(name, type_arguments, arguments, _)) =
        column.arguments.get("animation")
    else {
        panic!("expected Spring animation expression");
    };
    assert_eq!(name, "Spring");
    assert!(type_arguments.is_empty());
    assert!(matches!(&arguments[0], nexa_syntax::ast::Expr::Number(raw, _) if raw == "0.35"));
    assert!(matches!(&arguments[1], nexa_syntax::ast::Expr::Number(raw, _) if raw == "0.8"));
}

#[test]
fn declaration_blocks_are_the_only_ui_body_syntax() {
    let program = nexa_syntax::parse_program(
        r#"component Greeting() { Text("Hello") }
           screen Home { Text("Home") }
           app Demo { Text("App") }"#,
    )
    .expect("declarations accept direct UI nodes");
    assert_eq!(program.components[0].body.len(), 1);
    assert_eq!(program.screens[0].body.len(), 1);
    assert_eq!(program.app.expect("app declaration").body.len(), 1);
}

#[test]
fn rejects_removed_body_wrappers_in_app_screen_and_component() {
    for source in [
        "app Demo { body { Text(\"App\") } }",
        "screen Home { body { Text(\"Home\") } }",
        "component Greeting() { body { Text(\"Greeting\") } }",
    ] {
        let error = nexa_syntax::parse_program(source).expect_err("body wrapper was removed");
        assert!(
            error.message.contains("`body {}` has been removed"),
            "unexpected diagnostic: {}",
            error.message
        );
    }
}

#[test]
fn lifecycle_hooks_require_lower_camel_case() {
    let error = nexa_syntax::parse("app Demo { OnAppear { } }")
        .expect_err("legacy lifecycle spelling was removed");
    assert!(error.message.contains("use lower camel case (`onAppear`)"));
}
