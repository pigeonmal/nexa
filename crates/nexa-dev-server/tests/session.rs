use std::{
    net::TcpStream,
    thread,
    time::{Duration, Instant},
};

use nexa_dev_ir::{DevProgram, lower};
use nexa_dev_protocol::{
    ClientMessage, Diagnostic, PROTOCOL_VERSION, ServerMessage, Severity, TargetPlatform,
    decode_program_frame, decode_server, encode_client,
};
use nexa_dev_server::DevServer;
use nexa_ir::Module;
use tungstenite::{ClientRequestBuilder, Message, WebSocket, client};

fn module(revision: &str, label: &str) -> DevProgram {
    let module = Module {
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
            value: nexa_ir::Expr::String(label.to_owned()),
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
    lower(&module, revision)
}

fn connect(server: &DevServer, token: &str, target: TargetPlatform) -> WebSocket<TcpStream> {
    connect_with_formats(server, token, target, vec![])
}

fn connect_with_formats(
    server: &DevServer,
    token: &str,
    target: TargetPlatform,
    update_formats: Vec<nexa_dev_protocol::UpdateFormat>,
) -> WebSocket<TcpStream> {
    let stream = TcpStream::connect(server.address()).expect("connect to loopback dev server");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("set test client timeout");
    let uri = format!("ws://{}/", server.address())
        .parse()
        .expect("parse websocket uri");
    let request = ClientRequestBuilder::new(uri);
    let (mut websocket, _) = client(request, stream).expect("complete websocket handshake");
    let hello = ClientMessage::Hello {
        protocol_version: PROTOCOL_VERSION,
        dev_ir_format_version: Some(nexa_dev_ir::DEV_IR_FORMAT_VERSION),
        session_token: token.to_owned(),
        target,
        capabilities: None,
        update_formats,
    };
    websocket
        .send(Message::Text(
            encode_client(&hello).expect("encode hello").into(),
        ))
        .expect("send hello");
    websocket
}

fn read_server_message(websocket: &mut WebSocket<TcpStream>) -> ServerMessage {
    match websocket.read().expect("read server frame") {
        Message::Text(text) => decode_server(text.as_str()).expect("decode server frame"),
        Message::Binary(bytes) => decode_program_frame(&bytes).expect("decode program frame"),
        message => panic!("unexpected server frame: {message:?}"),
    }
}

fn assert_module_update(websocket: &mut WebSocket<TcpStream>, base_revision: &str, revision: &str) {
    match read_server_message(websocket) {
        ServerMessage::Delta { delta } => {
            assert_eq!(delta.base_revision, base_revision);
            assert_eq!(delta.revision, revision);
            assert!(
                !delta.replacements.is_empty() || !delta.removals.is_empty(),
                "the semantic change must contain a declaration update"
            );
        }
        ServerMessage::FullModule {
            revision: actual_revision,
            module,
        } => {
            assert_eq!(actual_revision, revision);
            assert_eq!(module.module.app_name, "Demo");
            assert_eq!(module.module.body.len(), 1);
        }
        message => panic!("expected a module update frame, got {message:?}"),
    }
}

#[test]
fn server_binds_only_loopback_and_authenticates_with_ephemeral_token() {
    let server = DevServer::bind([
        (TargetPlatform::Ios, module("ios-1", "first ios")),
        (
            TargetPlatform::Android,
            module("android-1", "first android"),
        ),
    ])
    .expect("bind dev server");
    assert!(server.address().ip().is_loopback());
    assert_eq!(server.session_token().len(), 32);

    for target in [TargetPlatform::Ios, TargetPlatform::Android] {
        let mut client = connect(&server, "wrong-token", target);
        assert!(
            matches!(client.read(), Ok(Message::Close(_)) | Err(_)),
            "unauthorized {target:?} runtime must be disconnected during handshake"
        );

        server
            .publish_module(target, module("unauthorized-update", "must stay private"))
            .expect("publishing to the configured target remains valid");
        client
            .get_mut()
            .set_read_timeout(Some(Duration::from_millis(150)))
            .expect("set timeout");
        thread::sleep(Duration::from_millis(200));
        assert!(
            client.read().is_err(),
            "unauthorized {target:?} runtime must not receive module updates"
        );
    }
}

#[test]
fn authenticated_client_receives_full_module_and_compiler_diagnostics_keep_last_good() {
    let server = DevServer::bind([(TargetPlatform::Android, module("good-1", "last good"))])
        .expect("bind dev server");
    let mut client = connect(&server, server.session_token(), TargetPlatform::Android);

    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::Welcome { revision, .. } if revision == "good-1"
    ));
    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::FullModule { revision, .. } if revision == "good-1"
    ));

    server
        .publish_diagnostics(
            TargetPlatform::Android,
            vec![Diagnostic {
                severity: Severity::Error,
                file: "App.nx".to_owned(),
                line: 4,
                column: 8,
                message: "unexpected token".to_owned(),
            }],
        )
        .expect("publish diagnostics");
    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::Diagnostics { diagnostics } if diagnostics.len() == 1
    ));

    client
        .send(Message::Text(
            encode_client(&ClientMessage::RequestFullModule)
                .expect("encode request")
                .into(),
        ))
        .expect("request retained module");
    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::FullModule { revision, .. } if revision == "good-1"
    ));
}

#[test]
fn typed_program_delta_requires_negotiation_and_preserves_sequence_token() {
    let server =
        DevServer::bind([(TargetPlatform::Android, module("initial", "baseline"))]).expect("bind");
    let portable = nexa_program::PortableProgram::decode(include_bytes!(
        "../../../runtime/android/portable/build-fixture/app/src/androidTest/assets/portable-counter.nxb"
    )).expect("decode portable test baseline");
    server
        .publish_portable_baseline(
            TargetPlatform::Android,
            10,
            portable.clone(),
            Default::default(),
        )
        .expect("install portable baseline");
    let required_capabilities: std::collections::BTreeSet<_> = portable
        .capabilities
        .iter()
        .map(|capability| capability.id)
        .collect();
    let mut legacy = connect(&server, server.session_token(), TargetPlatform::Android);
    let _ = read_server_message(&mut legacy);
    let _ = read_server_message(&mut legacy);
    let empty_delta = || nexa_program::ProgramDelta {
        base_revision: 10,
        next_revision: 11,
        functions: Default::default(),
        templates: Default::default(),
        declarations: Default::default(),
        state_schema: Default::default(),
        resources: Default::default(),
        required_capabilities: required_capabilities.clone(),
        types_and_constants: None,
    };
    let error = server
        .publish_program_delta(TargetPlatform::Android, empty_delta())
        .expect_err("legacy client must be protected");
    assert!(error.contains(nexa_dev_protocol::PROGRAM_DELTA_V1));
    drop(legacy);

    let mut typed = connect_with_formats(
        &server,
        server.session_token(),
        TargetPlatform::Android,
        vec![nexa_dev_protocol::UpdateFormat::ProgramDeltaV1],
    );
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::Welcome {
            revision,
            update_format: Some(nexa_dev_protocol::UpdateFormat::ProgramDeltaV1),
            ..
        } if revision == "10"
    ));
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::PortableBaseline { revision: 10, program } if program == portable.encode().expect("encode baseline")
    ));
    server
        .publish_program_delta(TargetPlatform::Android, empty_delta())
        .expect("typed publish");
    assert!(
        matches!(read_server_message(&mut typed), ServerMessage::ProgramDelta { delta } if delta.base_revision == 10 && delta.next_revision == 11)
    );
    let wrong_base = nexa_program::ProgramDelta {
        base_revision: 10,
        next_revision: 11,
        functions: Default::default(),
        templates: Default::default(),
        declarations: Default::default(),
        state_schema: Default::default(),
        resources: Default::default(),
        required_capabilities: required_capabilities.clone(),
        types_and_constants: None,
    };
    assert!(
        server
            .publish_program_delta(TargetPlatform::Android, wrong_base)
            .unwrap_err()
            .contains("BaseMismatch")
    );

    typed
        .send(Message::Text(
            encode_client(&ClientMessage::RequestFullModule)
                .expect("encode resync")
                .into(),
        ))
        .expect("request portable resync");
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::PortableBaseline { revision: 11, program } if program == portable.encode().expect("encode resync baseline")
    ));
    assert!(
        server
            .publish_module(TargetPlatform::Android, module("legacy-2", "must not mix"))
            .unwrap_err()
            .contains("ProgramDeltaV1")
    );
}

#[test]
fn failed_portable_edits_keep_retained_baseline_and_previous_generation_usable() {
    let server =
        DevServer::bind([(TargetPlatform::Android, module("initial", "baseline"))]).expect("bind");
    let portable = nexa_program::PortableProgram::decode(include_bytes!(
        "../../../runtime/android/portable/build-fixture/app/src/androidTest/assets/portable-counter.nxb"
    ))
    .expect("decode portable test baseline");
    let encoded = portable.encode().expect("encode portable baseline");
    server
        .publish_portable_baseline(
            TargetPlatform::Android,
            10,
            portable.clone(),
            Default::default(),
        )
        .expect("install portable baseline");
    // A rejected baseline replacement must not clear the retained one.
    let invalid_declarations = std::collections::BTreeMap::from([(
        nexa_program::DeclarationId(1),
        nexa_program::Declaration::Template(nexa_program::TemplateId(u32::MAX)),
    )]);
    assert!(
        server
            .publish_portable_baseline(
                TargetPlatform::Android,
                11,
                portable.clone(),
                invalid_declarations,
            )
            .is_err()
    );

    let required_capabilities: std::collections::BTreeSet<_> = portable
        .capabilities
        .iter()
        .map(|capability| capability.id)
        .collect();
    let delta = |base_revision, next_revision| nexa_program::ProgramDelta {
        base_revision,
        next_revision,
        functions: Default::default(),
        templates: Default::default(),
        declarations: Default::default(),
        state_schema: Default::default(),
        resources: Default::default(),
        required_capabilities: required_capabilities.clone(),
        types_and_constants: None,
    };
    let mut typed = connect_with_formats(
        &server,
        server.session_token(),
        TargetPlatform::Android,
        vec![nexa_dev_protocol::UpdateFormat::ProgramDeltaV1],
    );
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::Welcome { revision, .. } if revision == "10"
    ));
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::PortableBaseline { revision: 10, program } if program == encoded
    ));

    // A source edit that fails compilation only publishes a diagnostic; the
    // retained generation and baseline stay active.
    server
        .publish_diagnostics(
            TargetPlatform::Android,
            vec![Diagnostic {
                severity: Severity::Error,
                file: "App.nx".to_owned(),
                line: 3,
                column: 1,
                message: "expected `}`".to_owned(),
            }],
        )
        .expect("publish compiler error");
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::Diagnostics { diagnostics } if diagnostics.len() == 1
    ));

    // A delta against a stale base is rejected without advancing anything.
    let error = server
        .publish_program_delta(TargetPlatform::Android, delta(9, 10))
        .expect_err("stale base must be rejected");
    assert!(error.contains("BaseMismatch"), "{error}");
    typed
        .send(Message::Text(
            encode_client(&ClientMessage::RequestFullModule)
                .expect("encode resync")
                .into(),
        ))
        .expect("request retained baseline");
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::PortableBaseline { revision: 10, program } if program == encoded
    ));

    // The valid delta advances the retained baseline.
    server
        .publish_program_delta(TargetPlatform::Android, delta(10, 11))
        .expect("apply valid delta");
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::ProgramDelta { delta } if delta.base_revision == 10 && delta.next_revision == 11
    ));
    // Replaying the old base after commit is also rejected, and the committed
    // generation remains available for resync.
    let error = server
        .publish_program_delta(TargetPlatform::Android, delta(10, 11))
        .expect_err("replayed base must be rejected");
    assert!(error.contains("BaseMismatch"), "{error}");
    typed
        .send(Message::Text(
            encode_client(&ClientMessage::RequestFullModule)
                .expect("encode resync")
                .into(),
        ))
        .expect("request committed baseline");
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::PortableBaseline { revision: 11, program } if program == encoded
    ));
}

#[test]
fn typed_client_without_portable_baseline_is_rejected_before_negotiation() {
    let server =
        DevServer::bind([(TargetPlatform::Ios, module("dev-1", "Dev IR only"))]).expect("bind");
    let mut typed = connect_with_formats(
        &server,
        server.session_token(),
        TargetPlatform::Ios,
        vec![nexa_dev_protocol::UpdateFormat::ProgramDeltaV1],
    );
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::RebuildRequired { reason } if reason.contains("No portable baseline")
    ));
}

#[test]
fn server_rejects_mixed_update_formats_for_one_target() {
    let server =
        DevServer::bind([(TargetPlatform::Android, module("dev-1", "Dev IR"))]).expect("bind");
    let portable = nexa_program::PortableProgram::decode(include_bytes!(
        "../../../runtime/android/portable/build-fixture/app/src/androidTest/assets/portable-counter.nxb"
    ))
    .expect("decode portable test baseline");
    server
        .publish_portable_baseline(TargetPlatform::Android, 10, portable, Default::default())
        .expect("install portable baseline");

    let mut typed = connect_with_formats(
        &server,
        server.session_token(),
        TargetPlatform::Android,
        vec![nexa_dev_protocol::UpdateFormat::ProgramDeltaV1],
    );
    let _ = read_server_message(&mut typed);
    let _ = read_server_message(&mut typed);
    let mut legacy = connect(&server, server.session_token(), TargetPlatform::Android);
    assert!(matches!(
        read_server_message(&mut legacy),
        ServerMessage::RebuildRequired { reason } if reason.contains("Cannot mix Dev IR and ProgramDeltaV1")
    ));
}

#[test]
fn dev_ir_publication_invalidates_retained_portable_baseline() {
    let server =
        DevServer::bind([(TargetPlatform::Android, module("dev-1", "Dev IR"))]).expect("bind");
    let portable = nexa_program::PortableProgram::decode(include_bytes!(
        "../../../runtime/android/portable/build-fixture/app/src/androidTest/assets/portable-counter.nxb"
    ))
    .expect("decode portable test baseline");
    let invalid_declarations = std::collections::BTreeMap::from([(
        nexa_program::DeclarationId(1),
        nexa_program::Declaration::Template(nexa_program::TemplateId(u32::MAX)),
    )]);
    assert!(
        server
            .publish_portable_baseline(
                TargetPlatform::Android,
                10,
                portable.clone(),
                invalid_declarations,
            )
            .is_err()
    );
    server
        .publish_portable_baseline(TargetPlatform::Android, 10, portable, Default::default())
        .expect("install portable baseline");
    let mut legacy = connect(&server, server.session_token(), TargetPlatform::Android);
    let _ = read_server_message(&mut legacy);
    assert!(matches!(
        read_server_message(&mut legacy),
        ServerMessage::FullModule { revision, .. } if revision == "dev-1"
    ));
    server
        .publish_module(TargetPlatform::Android, module("dev-2", "new Dev IR"))
        .expect("publish Dev IR update");
    assert_module_update(&mut legacy, "dev-1", "dev-2");
    drop(legacy);

    let mut typed = connect_with_formats(
        &server,
        server.session_token(),
        TargetPlatform::Android,
        vec![nexa_dev_protocol::UpdateFormat::ProgramDeltaV1],
    );
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::RebuildRequired { reason } if reason.contains("No portable baseline")
    ));
}

#[test]
fn typed_rebuild_signal_closes_session_and_preserves_latest_dev_ir_for_legacy_reconnect() {
    let server =
        DevServer::bind([(TargetPlatform::Android, module("dev-1", "old source"))]).expect("bind");
    let portable = nexa_program::PortableProgram::decode(include_bytes!(
        "../../../runtime/android/portable/build-fixture/app/src/androidTest/assets/portable-counter.nxb"
    ))
    .expect("decode portable test baseline");
    let required_capabilities: std::collections::BTreeSet<_> = portable
        .capabilities
        .iter()
        .map(|capability| capability.id)
        .collect();
    server
        .publish_portable_baseline(TargetPlatform::Android, 10, portable, Default::default())
        .expect("install portable baseline");

    let mut typed = connect_with_formats(
        &server,
        server.session_token(),
        TargetPlatform::Android,
        vec![nexa_dev_protocol::UpdateFormat::ProgramDeltaV1],
    );
    let _ = read_server_message(&mut typed);
    let _ = read_server_message(&mut typed);
    assert!(
        server
            .has_program_delta_client(TargetPlatform::Android)
            .expect("query typed host")
    );

    server
        .retain_dev_module_for_reconnect(TargetPlatform::Android, module("dev-2", "latest source"))
        .expect("retain latest Dev IR without broadcasting it");
    typed
        .get_mut()
        .set_read_timeout(Some(Duration::from_millis(100)))
        .expect("set short timeout");
    assert!(
        typed.read().is_err(),
        "Dev IR must not mix into typed stream"
    );
    typed
        .get_mut()
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("restore timeout");

    server
        .publish_program_delta(
            TargetPlatform::Android,
            nexa_program::ProgramDelta {
                base_revision: 10,
                next_revision: 11,
                functions: Default::default(),
                templates: Default::default(),
                declarations: Default::default(),
                state_schema: Default::default(),
                resources: Default::default(),
                required_capabilities,
                types_and_constants: None,
            },
        )
        .expect("typed update remains in NXPD format");
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::ProgramDelta { delta } if delta.base_revision == 10 && delta.next_revision == 11
    ));

    server
        .require_program_delta_rebuild(
            TargetPlatform::Android,
            "portable subset changed; rebuild required",
        )
        .expect("request a fresh host");
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::RebuildRequired { reason }
            if reason.contains("portable subset changed")
    ));
    assert!(
        !server
            .has_program_delta_client(TargetPlatform::Android)
            .expect("query after forced disconnect")
    );
    drop(typed);

    let mut legacy = connect(&server, server.session_token(), TargetPlatform::Android);
    assert!(matches!(
        read_server_message(&mut legacy),
        ServerMessage::Welcome { revision, update_format: None, .. } if revision == "dev-2"
    ));
    assert!(matches!(
        read_server_message(&mut legacy),
        ServerMessage::FullModule { revision, module }
            if revision == "dev-2" && module.module.body.len() == 1
    ));
}

#[test]
fn initial_frame_fence_precedes_the_module_it_guards() {
    let server = DevServer::bind([(TargetPlatform::Ios, module("ios-1", "first ios"))])
        .expect("bind dev server");
    server.set_frame_fence(true);
    let mut client = connect(&server, server.session_token(), TargetPlatform::Ios);

    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::Welcome { revision, .. } if revision == "ios-1"
    ));
    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::FrameFence { enabled: true }
    ));
    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::FullModule { revision, .. } if revision == "ios-1"
    ));
}

#[test]
fn unchanged_revisions_skip_empty_patches_and_keep_runtime_base_revision() {
    let server = DevServer::bind([(TargetPlatform::Android, module("android-1", "same"))])
        .expect("bind dev server");
    let mut client = connect(&server, server.session_token(), TargetPlatform::Android);
    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::Welcome { revision, .. } if revision == "android-1"
    ));
    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::FullModule { revision, .. } if revision == "android-1"
    ));

    client
        .get_mut()
        .set_read_timeout(Some(Duration::from_millis(100)))
        .expect("set no-op timeout");
    server
        .publish_module(TargetPlatform::Android, module("android-2", "same"))
        .expect("publish semantically unchanged revision");
    assert!(
        client.read().is_err(),
        "a new revision with no module, identity, or translation changes must not reach the runtime"
    );

    client
        .get_mut()
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("restore update timeout");
    server
        .publish_module(TargetPlatform::Android, module("android-3", "updated"))
        .expect("publish next semantic change");
    assert_module_update(&mut client, "android-1", "android-3");
    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::Reload { revision } if revision == "android-3"
    ));
}

#[test]
fn authenticated_runtime_can_request_host_editor_navigation() {
    let server = DevServer::bind([(TargetPlatform::Ios, module("ios-1", "last good"))])
        .expect("bind dev server");
    let mut client = connect(&server, server.session_token(), TargetPlatform::Ios);
    let _ = read_server_message(&mut client);
    let _ = read_server_message(&mut client);

    client
        .send(Message::Text(
            encode_client(&ClientMessage::OpenInEditor {
                file: "/work/nexa/App.nx".to_owned(),
                line: 12,
                column: 7,
            })
            .expect("encode editor request")
            .into(),
        ))
        .expect("send editor request");

    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(request) = server.try_recv_editor_request() {
            assert_eq!(request.file, "/work/nexa/App.nx");
            assert_eq!(request.line, 12);
            assert_eq!(request.column, 7);
            break;
        }
        assert!(Instant::now() < deadline, "editor request should arrive");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn valid_recompilation_replaces_only_the_matching_platform_module() {
    let server = DevServer::bind([
        (TargetPlatform::Ios, module("ios-1", "ios")),
        (TargetPlatform::Android, module("android-1", "android")),
    ])
    .expect("bind dev server");
    let mut ios = connect(&server, server.session_token(), TargetPlatform::Ios);
    let mut android = connect(&server, server.session_token(), TargetPlatform::Android);
    for client in [&mut ios, &mut android] {
        let _ = read_server_message(client);
        let _ = read_server_message(client);
    }

    server
        .publish_module(TargetPlatform::Ios, module("ios-2", "updated"))
        .expect("publish iOS module");
    assert_module_update(&mut ios, "ios-1", "ios-2");
    assert!(matches!(
        read_server_message(&mut ios),
        ServerMessage::Reload { revision } if revision == "ios-2"
    ));
    ios.send(Message::Text(
        encode_client(&ClientMessage::RequestFullModule)
            .expect("encode full module request")
            .into(),
    ))
    .expect("request full module fallback");
    assert!(matches!(
        read_server_message(&mut ios),
        ServerMessage::FullModule { revision, .. } if revision == "ios-2"
    ));
    android
        .get_mut()
        .set_read_timeout(Some(Duration::from_millis(150)))
        .expect("set timeout");
    thread::sleep(Duration::from_millis(200));
    assert!(android.read().is_err());
}

#[test]
fn large_module_change_falls_back_to_full_update() {
    let server = DevServer::bind([(TargetPlatform::Ios, module("ios-1", "initial"))])
        .expect("bind dev server");
    let mut ios = connect(&server, server.session_token(), TargetPlatform::Ios);
    let _ = read_server_message(&mut ios);
    let _ = read_server_message(&mut ios);

    let large_label = "updated task description ".repeat(64);
    server
        .publish_module(TargetPlatform::Ios, module("ios-2", &large_label))
        .expect("publish large iOS update");

    assert!(matches!(
        read_server_message(&mut ios),
        ServerMessage::FullModule { revision, module }
            if revision == "ios-2" && module.module.body.len() == 1
    ));
    assert!(matches!(
        read_server_message(&mut ios),
        ServerMessage::Reload { revision } if revision == "ios-2"
    ));
}

#[test]
fn one_encoded_module_update_reaches_multiple_same_platform_runtimes() {
    let server = DevServer::bind([(TargetPlatform::Ios, module("ios-1", "initial"))])
        .expect("bind dev server");
    let mut first = connect(&server, server.session_token(), TargetPlatform::Ios);
    let mut second = connect(&server, server.session_token(), TargetPlatform::Ios);
    for client in [&mut first, &mut second] {
        let _ = read_server_message(client);
        let _ = read_server_message(client);
    }

    server
        .publish_module(TargetPlatform::Ios, module("ios-2", "updated"))
        .expect("publish iOS module");

    for client in [&mut first, &mut second] {
        assert_module_update(client, "ios-1", "ios-2");
        assert!(matches!(
            read_server_message(client),
            ServerMessage::Reload { revision } if revision == "ios-2"
        ));
    }
}

#[test]
fn publish_without_connected_runtime_skips_patch_and_keeps_latest_module() {
    let server = DevServer::bind([(TargetPlatform::Android, module("android-1", "initial"))])
        .expect("bind dev server");

    server
        .publish_module(TargetPlatform::Android, module("android-2", "latest"))
        .expect("publish without a connected runtime");

    let mut client = connect(&server, server.session_token(), TargetPlatform::Android);
    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::Welcome { revision, .. } if revision == "android-2"
    ));
    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::FullModule { revision, module }
            if revision == "android-2" && module.module.body.len() == 1
    ));
}

#[test]
fn hot_restart_reaches_each_authenticated_runtime() {
    let server = DevServer::bind([
        (TargetPlatform::Ios, module("ios-1", "ios")),
        (TargetPlatform::Android, module("android-1", "android")),
    ])
    .expect("bind dev server");
    let mut ios = connect(&server, server.session_token(), TargetPlatform::Ios);
    let mut android = connect(&server, server.session_token(), TargetPlatform::Android);
    for client in [&mut ios, &mut android] {
        let _ = read_server_message(client);
        let _ = read_server_message(client);
    }

    server.publish_restart("keyboard shortcut");

    assert!(matches!(
        read_server_message(&mut ios),
        ServerMessage::Restart { reason } if reason == "keyboard shortcut"
    ));
    assert!(matches!(
        read_server_message(&mut android),
        ServerMessage::Restart { reason } if reason == "keyboard shortcut"
    ));
}

#[test]
fn performance_overlay_toggle_reaches_each_authenticated_runtime() {
    let server = DevServer::bind([
        (TargetPlatform::Ios, module("ios-1", "ios")),
        (TargetPlatform::Android, module("android-1", "android")),
    ])
    .expect("bind dev server");
    let mut ios = connect(&server, server.session_token(), TargetPlatform::Ios);
    let mut android = connect(&server, server.session_token(), TargetPlatform::Android);
    for client in [&mut ios, &mut android] {
        let _ = read_server_message(client);
        let _ = read_server_message(client);
    }

    server.set_performance_overlay(true);

    assert!(matches!(
        read_server_message(&mut ios),
        ServerMessage::PerformanceOverlay { enabled: true }
    ));
    assert!(matches!(
        read_server_message(&mut android),
        ServerMessage::PerformanceOverlay { enabled: true }
    ));
}

#[test]
fn incompatible_host_protocol_or_dev_ir_version_fails_explicitly_with_rebuild_required() {
    let server = DevServer::bind([(TargetPlatform::Ios, module("ios-1", "initial"))])
        .expect("bind dev server");

    for (protocol_version, dev_ir_format_version) in [
        (
            PROTOCOL_VERSION.saturating_sub(1),
            Some(nexa_dev_ir::DEV_IR_FORMAT_VERSION),
        ),
        (
            PROTOCOL_VERSION,
            Some(nexa_dev_ir::DEV_IR_FORMAT_VERSION.saturating_sub(1)),
        ),
        (PROTOCOL_VERSION, None),
    ] {
        let stream = TcpStream::connect(server.address()).expect("connect to loopback dev server");
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("set test client timeout");
        let uri = format!("ws://{}/", server.address())
            .parse()
            .expect("parse websocket uri");
        let (mut websocket, _) =
            client(ClientRequestBuilder::new(uri), stream).expect("complete websocket handshake");
        let hello = ClientMessage::Hello {
            protocol_version,
            dev_ir_format_version,
            session_token: server.session_token().to_owned(),
            target: TargetPlatform::Ios,
            capabilities: None,
            update_formats: vec![],
        };
        websocket
            .send(Message::Text(
                encode_client(&hello).expect("encode hello").into(),
            ))
            .expect("send hello");

        let response = read_server_message(&mut websocket);
        assert!(
            matches!(&response, ServerMessage::RebuildRequired { reason } if reason.contains("Rebuild the dev host")),
            "expected explicit RebuildRequired error for mismatch ({protocol_version}, {dev_ir_format_version:?}), got {response:?}"
        );
    }
}

#[test]
fn runtime_trace_toggle_reaches_each_authenticated_runtime() {
    let server = DevServer::bind([
        (TargetPlatform::Ios, module("ios-1", "ios")),
        (TargetPlatform::Android, module("android-1", "android")),
    ])
    .expect("bind dev server");
    let mut ios = connect(&server, server.session_token(), TargetPlatform::Ios);
    let mut android = connect(&server, server.session_token(), TargetPlatform::Android);
    for client in [&mut ios, &mut android] {
        let _ = read_server_message(client);
        let _ = read_server_message(client);
    }

    server.set_runtime_trace(true);

    assert!(matches!(
        read_server_message(&mut ios),
        ServerMessage::RuntimeTrace { enabled: true }
    ));
    assert!(matches!(
        read_server_message(&mut android),
        ServerMessage::RuntimeTrace { enabled: true }
    ));
}
