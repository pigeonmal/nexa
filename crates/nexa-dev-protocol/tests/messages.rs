use nexa_dev_protocol::{
    ClientMessage, Diagnostic, PROTOCOL_VERSION, ServerMessage, Severity, TargetPlatform,
    decode_client, decode_program_frame, decode_server, encode_client, encode_program_frame,
    encode_server,
};

#[test]
fn client_hello_round_trips_with_the_session_token() {
    let message = ClientMessage::Hello {
        protocol_version: PROTOCOL_VERSION,
        dev_ir_format_version: Some(nexa_dev_ir::DEV_IR_FORMAT_VERSION),
        session_token: "ephemeral-session-secret".to_owned(),
        target: TargetPlatform::Ios,
        capabilities: None,
        update_formats: vec![],
    };

    let frame = encode_client(&message).expect("client message should serialize");
    let decoded = decode_client(&frame).expect("client message should deserialize");

    assert_eq!(decoded, message);
}

#[test]
fn client_hello_with_host_capabilities_round_trips() {
    let message = ClientMessage::Hello {
        protocol_version: PROTOCOL_VERSION,
        dev_ir_format_version: Some(nexa_dev_ir::DEV_IR_FORMAT_VERSION),
        session_token: "ephemeral-session-secret".to_owned(),
        target: TargetPlatform::Android,
        capabilities: Some(nexa_dev_protocol::NativeHostCapabilities {
            protocol_version: PROTOCOL_VERSION,
            target: TargetPlatform::Android,
            plugins: vec!["dev.nexa.storage".to_owned()],
            background_tasks: vec!["sync".to_owned()],
            assets_hash: "hash123".to_owned(),
            rebuild_required: false,
        }),
        update_formats: vec![nexa_dev_protocol::UpdateFormat::ProgramDeltaV1],
    };

    let frame = encode_client(&message).expect("client message should serialize");
    let decoded = decode_client(&frame).expect("client message should deserialize");

    assert_eq!(decoded, message);
}

#[test]
fn legacy_hello_without_update_formats_remains_decodable() {
    let legacy = format!(
        r#"{{"type":"hello","payload":{{"protocol_version":{PROTOCOL_VERSION},"dev_ir_format_version":{},"session_token":"token","target":"ios"}}}}"#,
        nexa_dev_ir::DEV_IR_FORMAT_VERSION
    );
    let decoded = decode_client(&legacy).expect("legacy hello decodes");
    assert!(
        matches!(decoded, ClientMessage::Hello { update_formats, .. } if update_formats.is_empty())
    );
}

#[test]
fn program_delta_wire_frame_round_trips_and_rejects_malformed_payload() {
    let delta = nexa_program::ProgramDelta {
        base_revision: 4,
        next_revision: 5,
        functions: Default::default(),
        templates: Default::default(),
        declarations: Default::default(),
        state_schema: Default::default(),
        resources: Default::default(),
        required_capabilities: Default::default(),
        types_and_constants: None,
    };
    let message = ServerMessage::ProgramDelta {
        delta: Box::new(delta.clone()),
    };
    let frame = encode_program_frame(&message)
        .expect("encode")
        .expect("binary frame");
    assert!(frame.starts_with(b"NXPD"));
    assert!(
        matches!(decode_program_frame(&frame).expect("decode"), ServerMessage::ProgramDelta { delta: got } if *got == delta)
    );
    let mut malformed = frame;
    malformed[4] = 99;
    assert!(decode_program_frame(&malformed).is_err());
}

#[test]
fn portable_baseline_frame_round_trips_and_checks_length() {
    let message = ServerMessage::PortableBaseline {
        revision: 42,
        program: vec![1, 2, 3, 4],
    };
    let frame = encode_program_frame(&message)
        .expect("encode portable baseline")
        .expect("binary baseline frame");
    assert!(frame.starts_with(b"NXPF"));
    assert!(matches!(
        decode_program_frame(&frame).expect("decode portable baseline"),
        ServerMessage::PortableBaseline { revision: 42, program } if program == [1, 2, 3, 4]
    ));
    let mut malformed = frame;
    malformed[12] = 5;
    assert!(
        decode_program_frame(&malformed)
            .expect_err("length mismatch rejected")
            .contains("length does not match")
    );

    let mut overflowing_length = b"NXPF".to_vec();
    overflowing_length.extend_from_slice(&0u64.to_le_bytes());
    overflowing_length.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_program_frame(&overflowing_length).is_err());
}

#[test]
fn server_full_module_round_trips_binary_payload() {
    let typed_module = nexa_ir::Module {
        widgets: Vec::new(),
        app_name: "Demo".to_owned(),
        plugins: Vec::new(),
        plugin_assets: Vec::new(),
        enums: Vec::new(),
        structs: Vec::new(),
        functions: Vec::new(),
        background_tasks: Vec::new(),
        globals: Vec::new(),
        states: Vec::new(),
        screens: Vec::new(),
        components: Vec::new(),
        body: vec![nexa_ir::Node::Text {
            value: nexa_ir::Expr::String("Hello".to_owned()),
            style: nexa_ir::TextStyle::default(),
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
    let message = ServerMessage::FullModule {
        revision: "sha256:abc123".to_owned(),
        module: Box::new(nexa_dev_ir::lower(&typed_module, "sha256:abc123")),
    };

    assert!(encode_server(&message).is_err());
    let frame = encode_program_frame(&message)
        .expect("encode snapshot")
        .expect("program frame");
    let decoded = decode_program_frame(&frame).expect("decode snapshot");

    assert_eq!(
        encode_program_frame(&decoded).expect("re-encode snapshot"),
        Some(frame.clone())
    );
    assert!(decode_program_frame(&frame[..frame.len() - 1]).is_err());
    let mut trailing = frame;
    trailing.push(0xc0);
    assert!(decode_program_frame(&trailing).is_err());
}

#[test]
fn server_delta_round_trips_function_bodies_and_typed_declarations() {
    let module = nexa_ir::Module {
        widgets: Vec::new(),
        app_name: "Demo".to_owned(),
        plugins: Vec::new(),
        plugin_assets: Vec::new(),
        enums: Vec::new(),
        structs: Vec::new(),
        functions: vec![nexa_ir::Function {
            name: "heading".to_owned(),
            receiver: None,
            class_initializers: Vec::new(),
            is_async: false,
            is_throwing: false,
            failure_type: None,
            parameters: Vec::new(),
            locals: Vec::new(),
            return_type: nexa_ir::Type::String,
            body: nexa_ir::Expr::String("before".to_owned()),
            body_actions: Some(vec![nexa_ir::Action::Return {
                value: nexa_ir::Expr::String("before".to_owned()),
            }]),
        }],
        background_tasks: Vec::new(),
        globals: Vec::new(),
        states: Vec::new(),
        screens: Vec::new(),
        components: Vec::new(),
        body: vec![nexa_ir::Node::Text {
            value: nexa_ir::Expr::String("Before".to_owned()),
            style: nexa_ir::TextStyle::default(),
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
    let previous = nexa_dev_ir::lower(&module, "r1");
    let mut next_module = module;
    next_module.body = vec![nexa_ir::Node::Text {
        value: nexa_ir::Expr::String("After".to_owned()),
        style: nexa_ir::TextStyle::default(),
    }];
    next_module.functions[0].body = nexa_ir::Expr::String("after".to_owned());
    next_module.functions[0].body_actions = None;
    let next = nexa_dev_ir::lower(&next_module, "r2");
    let patch = nexa_dev_ir::diff(&previous, &next).expect("changed module should produce a patch");
    assert!(patch.function_bodies.contains_key("heading"));
    assert!(
        patch
            .replacements
            .iter()
            .all(|change| { change.id.kind != nexa_dev_ir::DevDeclarationKind::Function })
    );
    assert!(
        patch
            .replacements
            .iter()
            .any(|change| { change.id.kind == nexa_dev_ir::DevDeclarationKind::AppBody })
    );
    let message = ServerMessage::Delta {
        delta: Box::new(patch),
    };

    let frame = encode_program_frame(&message)
        .expect("encode delta")
        .expect("program frame");
    let decoded = decode_program_frame(&frame).expect("decode delta");

    assert_eq!(
        encode_program_frame(&decoded).expect("re-encode delta"),
        Some(frame)
    );
    let ServerMessage::Delta { delta: patch } = decoded else {
        panic!("expected delta");
    };
    let mut installed = previous.clone();
    nexa_dev_ir::apply_delta(&mut installed, &patch).expect("apply decoded delta");
    assert_eq!(
        serde_json::to_value(installed.module).expect("serialize installed module"),
        serde_json::to_value(next.module).expect("serialize snapshot"),
    );
}

#[test]
fn binary_delta_round_trips_typed_replacements_and_optional_module_values() {
    let node = nexa_ir::Node::Text {
        value: nexa_ir::Expr::String("After".to_owned()),
        style: nexa_ir::TextStyle::default(),
    };
    let patch = nexa_dev_ir::DevDelta {
        protocol_version: nexa_dev_ir::DEV_IR_FORMAT_VERSION,
        base_revision: "before".to_owned(),
        revision: "after".to_owned(),
        replacements: vec![nexa_dev_ir::DevDeclarationReplacement {
            id: nexa_dev_ir::DevDeclarationId {
                kind: nexa_dev_ir::DevDeclarationKind::AppBody,
                name: "app".to_owned(),
            },
            declaration: nexa_dev_ir::DevDeclaration::AppBody(vec![node]),
        }],
        removals: Vec::new(),
        orderings: Vec::new(),
        module_updates: vec![nexa_dev_ir::DevModuleUpdate::StatusBar(None)],
        resource_replacements: vec![nexa_dev_ir::DevResourceReplacement {
            id: nexa_dev_ir::DevResourceId {
                kind: nexa_dev_ir::DevResourceKind::Translation,
                namespace: "fr".to_owned(),
                name: "After".to_owned(),
            },
            value: nexa_dev_ir::DevResourceValue::Translation(serde_json::json!("Après")),
        }],
        resource_removals: vec![nexa_dev_ir::DevResourceId {
            kind: nexa_dev_ir::DevResourceKind::FontAsset,
            namespace: String::new(),
            name: "NexaIcons".to_owned(),
        }],
        identities: None,
        function_bodies: Default::default(),
    };
    let frame = encode_program_frame(&ServerMessage::Delta {
        delta: Box::new(patch.clone()),
    })
    .expect("encode delta")
    .expect("binary delta");
    let ServerMessage::Delta { delta: decoded } =
        decode_program_frame(&frame).expect("decode delta")
    else {
        panic!("expected delta");
    };
    assert_eq!(*decoded, patch);
    assert!(matches!(
        decoded.module_updates.as_slice(),
        [nexa_dev_ir::DevModuleUpdate::StatusBar(None)]
    ));
    assert!(matches!(
        &decoded.replacements[0].declaration,
        nexa_dev_ir::DevDeclaration::AppBody(_)
    ));
}

#[test]
fn diagnostics_preserve_file_position_and_severity() {
    let message = ServerMessage::Diagnostics {
        diagnostics: vec![Diagnostic {
            severity: Severity::Error,
            file: "App.nx".to_owned(),
            line: 12,
            column: 7,
            message: "unknown state `count`".to_owned(),
        }],
    };

    let frame = encode_server(&message).expect("diagnostics should serialize");
    let decoded = decode_server(&frame).expect("diagnostics should deserialize");

    assert_eq!(encode_server(&decoded).expect("re-encode message"), frame);
}

#[test]
fn editor_open_requests_preserve_source_position() {
    let message = ClientMessage::OpenInEditor {
        file: "/work/nexa/App.nx".to_owned(),
        line: 12,
        column: 7,
    };

    let frame = encode_client(&message).expect("editor request should serialize");
    let decoded = decode_client(&frame).expect("editor request should deserialize");

    assert_eq!(decoded, message);
}

#[test]
fn performance_overlay_toggle_round_trips() {
    let message = ServerMessage::PerformanceOverlay { enabled: true };
    let frame = encode_server(&message).expect("performance overlay should serialize");
    let decoded = decode_server(&frame).expect("performance overlay should deserialize");
    assert_eq!(
        encode_server(&decoded).expect("re-encode performance overlay"),
        frame
    );
}

#[test]
fn runtime_trace_toggle_round_trips() {
    let message = ServerMessage::RuntimeTrace { enabled: true };
    let frame = encode_server(&message).expect("runtime trace should serialize");
    let decoded = decode_server(&frame).expect("runtime trace should deserialize");
    assert_eq!(
        encode_server(&decoded).expect("re-encode runtime trace"),
        frame
    );
}

#[test]
fn frame_fence_and_presented_messages_round_trip() {
    let fence_msg = ServerMessage::FrameFence { enabled: true };
    let fence_frame = encode_server(&fence_msg).expect("frame fence should serialize");
    let decoded_fence = decode_server(&fence_frame).expect("frame fence should deserialize");
    assert_eq!(
        encode_server(&decoded_fence).expect("re-encode frame fence"),
        fence_frame
    );

    let presented_msg = ClientMessage::FramePresented {
        revision: "rev-42".to_owned(),
        frame_id: 1001,
    };
    let presented_frame = encode_client(&presented_msg).expect("frame presented should serialize");
    let decoded_presented =
        decode_client(&presented_frame).expect("frame presented should deserialize");
    assert_eq!(decoded_presented, presented_msg);
}

#[test]
fn unknown_or_malformed_messages_are_rejected() {
    assert!(decode_client(r#"{"type":"patch","payload":{}}"#).is_err());
    assert!(decode_server(r#"{"type":"full_module","payload":{"revision":1}}"#).is_err());
}
