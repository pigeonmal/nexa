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
    };

    let frame = encode_client(&message).expect("client message should serialize");
    let decoded = decode_client(&frame).expect("client message should deserialize");

    assert_eq!(decoded, message);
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
fn server_patch_round_trips_path_level_operations() {
    let module = nexa_ir::Module {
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
    let patch = nexa_dev_ir::diff(&previous, &nexa_dev_ir::lower(&next_module, "r2"))
        .expect("changed module should produce a patch");
    let message = ServerMessage::Patch {
        patch: Box::new(patch),
    };

    let frame = encode_program_frame(&message)
        .expect("encode delta")
        .expect("program frame");
    let decoded = decode_program_frame(&frame).expect("decode delta");

    assert_eq!(
        encode_program_frame(&decoded).expect("re-encode delta"),
        Some(frame)
    );
}

#[test]
fn binary_patch_distinguishes_setting_null_from_removing_a_field() {
    let patch = nexa_dev_ir::DevDelta {
        protocol_version: nexa_dev_ir::DEV_IR_FORMAT_VERSION,
        base_revision: "before".to_owned(),
        revision: "after".to_owned(),
        operations: vec![
            nexa_dev_ir::DevDeltaOperation {
                op: nexa_dev_ir::DevDeltaOperationKind::Set,
                path: vec!["body".to_owned(), "0".to_owned(), "new".to_owned()],
                value: Some(serde_json::Value::Null),
            },
            nexa_dev_ir::DevDeltaOperation {
                op: nexa_dev_ir::DevDeltaOperationKind::Remove,
                path: vec!["body".to_owned(), "0".to_owned(), "old".to_owned()],
                value: None,
            },
        ],
        identities: None,
        translations: None,
        font_assets: None,
    };
    let frame = encode_program_frame(&ServerMessage::Patch {
        patch: Box::new(patch.clone()),
    })
    .expect("encode delta")
    .expect("binary delta");
    let ServerMessage::Patch { patch: decoded } =
        decode_program_frame(&frame).expect("decode delta")
    else {
        panic!("expected delta");
    };
    assert_eq!(*decoded, patch);
    let mut previous = serde_json::json!({"body": [{"old": "remove me"}]});
    nexa_dev_ir::apply_patch(&mut previous, &decoded).expect("apply decoded delta");
    assert_eq!(previous, serde_json::json!({"body": [{"new": null}]}));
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
