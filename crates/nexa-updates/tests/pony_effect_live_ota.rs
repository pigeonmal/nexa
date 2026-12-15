//! Phase 7 full-.nx OTA "pony-effect" proof (Track 2).
//!
//! One deterministic end-to-end scenario, exercised entirely through public
//! Rust APIs (the layers `nexa-runtime-ffi` and the native hosts compose):
//!
//! 1. Compile baseline v1 (`Home` screen, `counter: Int32` state, `mode:
//!    String` state) and candidate v2 at source level. V2 adds a `Details`
//!    screen, a builtin component tree (Column/Text/Image/NavigationLink)
//!    containing it, a new top-level bytecode function `greetingFor(name)`,
//!    a `NavigationLink` route Home -> Details, strings/theme content
//!    catalogs, and a PNG image resource. Portable lowering rejects custom
//!    `component` declarations today, so the "new component tree" is the
//!    builtin tree on the new screen (see `validate_module_scope`).
//! 2. Package v2 as a signed Live bundle (fixed test signing key, mirroring
//!    `ota_cold_start_gate.rs`), stage it in an `InstallStore` initialized
//!    around the v1 baseline, and re-verify it via `verified_candidate`.
//! 3. Export v1 state as an NXAH envelope (`nexa_program::AotStateHandoff`):
//!    counter = 42 (non-default), mode = "before-live-mode", navigation
//!    path = [Home declaration]. Candidate artifact digest binds the
//!    handoff to the exact v2 program bytes.
//! 4. `prepare_live` on the store, then import the NXAH bytes into the
//!    candidate through `StateSnapshotStore::prepare_aot_handoff_bytes`
//!    against the candidate program's own state schema (full
//!    `StateIdentity` + program type fingerprint per slot, initializer from
//!    the candidate constant pool). Preparation must not mutate the active
//!    store; the explicit commit does. `mode` changed type (String -> Int32)
//!    between v1 and v2, so its fingerprint differs and reconciliation must
//!    reset it to the v2 initializer (7) and report `TypeChanged`.
//! 5. Commit the Live ticket, then the prepared state transfer, and confirm
//!    health — the same ordering a native host performs around
//!    `nexa_update_store_prepare_live_v1` / `commit_live_v1`.
//! 6. Failure case: a tampered NXAH payload and a context whose candidate
//!    digest does not match leave the receiving store byte-for-byte
//!    unchanged (no preparation is produced, revision does not advance).
//!
//! Track 1 note (checked in-tree at authoring time): the native encoders
//! (`NexaAotStateHandoffEncoder` Swift / `NexaAotStateHandoff.encode` Kotlin)
//! and the FFI import (`nexa_update_store_import_aot_handoff_v1`) had not
//! landed yet, so this proof uses the Rust receiver that exists today —
//! `AotStateHandoff::encode` (producer side, same NXAH v1 wire format the
//! native encoders must emit) into `prepare_aot_handoff_bytes` (receiver).
//! The iOS/Android harnesses in this track document the exact seam where
//! the native encoder output plugs in once Track 1 lands.

use std::collections::{BTreeMap, BTreeSet};

use ed25519_dalek::SigningKey;
use nexa_compiler::{
    PortableContentKind, PortableContentResource, PortableImageResource, compile,
    compile_portable_with_declarations, lower_portable_with_declarations_and_all_resources,
    portable_content_resource_id, portable_image_resource_id,
};
use nexa_program::{
    AotStateHandoff, AotStateHandoffContext, BuiltinNodeKind, Constant, Declaration, DeclarationId,
    PortableProgram, PortableStateSnapshot, PortableStateValue, ResourceId, StateIdentity,
    StateSchemaEntry, StateSnapshotEntry, StateSnapshotStore, TypeFingerprint,
};
use nexa_updates::{
    ActivationPolicy, ArtifactDigest, BundleArtifact, BundleManifest, CapabilityRequirement,
    HostPolicy, InstallStore, LiveActivationOutcome, Platform, ResourceDigest,
    RuntimeCompatibility, SectionDigest, Sha256Digest, TrustedBundleKey, sign_bundle_manifest,
};
use nexa_vm::ContentCatalogs;

const APP: &str = "PonyEffect";
const HOST_ID: &str = "ios.pony-effect";
const CHANNEL: &str = "production";
const NON_DEFAULT_COUNTER: i32 = 42;
const MODE_BEFORE: &str = "before-live-mode";
const MODE_AFTER_RESET: i32 = 7;
const GREETING_KEY: &str = "greeting";
const GREETING_VALUE: &str = "Welcome to the pony show";
const THEME_TOKEN: &str = "color.primary";
const THEME_VALUE: &str = "#ff2d95";
const IMAGE_NAME: &str = "pony.png";
const STRINGS_CATALOG_NAME: &str = "en.strings.json";
const THEME_CATALOG_NAME: &str = "default.theme.json";

const BASELINE_SOURCE: &str = r#"
app PonyEffect {
    state counter: Int32 = 0
    state mode: String = "before"

    screen Home {
        Column {
            Text(counter)
            Text(mode)
        }
    }

    NavigationStack(root: Home)
}
"#;

// V2: new Details screen + component tree, new greetingFor function, a
// NavigationLink route to Details, and `mode` retyped String -> Int32
// (initializer 7) to exercise the fingerprint-changed reset path.
const CANDIDATE_SOURCE: &str = r#"
fn greetingFor(name: String) -> String {
    return name
}

app PonyEffect {
    state counter: Int32 = 0
    state mode: Int32 = 7
    state greeting: String = "pony"

    screen Home {
        Column {
            Text(counter)
            Text(mode)
            Button("Greet pony") { greeting = greetingFor(greeting) }
            NavigationLink(destination: Details) {
                Text("Details")
            }
        }
    }

    screen Details {
        Column {
            Text("Details screen")
            Text(counter)
            Text(greeting)
            Image(asset: "pony.png", description: "Pony image", fit: Fill)
        }
    }

    NavigationStack(root: Home)
}
"#;

fn sections(program: &PortableProgram) -> Vec<SectionDigest> {
    program
        .manifest
        .section_digests
        .iter()
        .map(|section| SectionDigest {
            kind: section.kind,
            sha256: Sha256Digest(section.sha256),
        })
        .collect()
}

/// Full stable identity for one compiled app-state slot, exactly as a native
/// AOT exporter / the portable VM snapshot keys it: app identity from the
/// program manifest, declaration owner from the slot, canonical mounted
/// instance 0, no collection item key, state declaration = slot id.
fn slot_identity(program: &PortableProgram, slot: &nexa_program::StateSlot) -> StateIdentity {
    StateIdentity {
        app: program.manifest.app_identity.clone(),
        declaration_owner: DeclarationId(slot.declaration_owner),
        mounted_instance: 0,
        collection_item_key: None,
        state_declaration: slot.id,
    }
}

fn constant_to_portable(constant: &Constant) -> PortableStateValue {
    match constant {
        Constant::Bool(value) => PortableStateValue::Bool(*value),
        Constant::I32(value) => PortableStateValue::I32(*value),
        Constant::I64(value) => PortableStateValue::I64(*value),
        Constant::F64(value) => PortableStateValue::F64(*value),
        Constant::String(value) => PortableStateValue::String(value.clone()),
        Constant::Bytes(value) => PortableStateValue::Bytes(value.clone()),
        other => panic!("fixture initializer is not a portable scalar: {other:?}"),
    }
}

/// Candidate reconciliation schema derived from the candidate program
/// itself: identity + program type fingerprint + constant-pool initializer
/// for every slot.
fn candidate_schema(program: &PortableProgram) -> Vec<StateSchemaEntry> {
    program
        .state_schema
        .slots
        .iter()
        .map(|slot| StateSchemaEntry {
            identity: slot_identity(program, slot),
            type_fingerprint: TypeFingerprint(slot.type_fingerprint),
            initializer: slot.initializer_constant.map(|index| {
                constant_to_portable(&program.types_and_constants.constants[index as usize])
            }),
        })
        .collect()
}

fn patterned_png(seed: u8, len: usize) -> Vec<u8> {
    let mut bytes: Vec<u8> = (0..len)
        .map(|index| seed.wrapping_add((index % 251) as u8))
        .collect();
    bytes[..8].copy_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    bytes
}

fn catalog_map(bytes: &[u8], field: &str) -> BTreeMap<String, String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).expect("catalog is valid JSON");
    assert_eq!(value.get("format").and_then(|v| v.as_u64()), Some(1));
    let object = value
        .get(field)
        .and_then(|v| v.as_object())
        .expect("catalog map object present");
    object
        .iter()
        .map(|(key, entry)| {
            (
                key.clone(),
                entry
                    .as_str()
                    .expect("catalog values are strings")
                    .to_owned(),
            )
        })
        .collect()
}

#[test]
fn pony_effect_live_ota_preserves_state_without_rebuilding_host() {
    // ---- Compile v1 and v2 -------------------------------------------------
    let v1 = compile_portable_with_declarations(BASELINE_SOURCE).expect("v1 compiles");
    let v1_program = v1.program.clone();
    let v1_bytes = v1_program.encode().expect("v1 encodes");
    assert_eq!(v1_program.manifest.app_identity, APP);
    assert_eq!(v1_program.state_schema.slots.len(), 2, "v1: counter + mode");

    let image_bytes = patterned_png(0x77, 4096);
    let strings_bytes = format!(
        r#"{{"format":1,"kind":"strings","locale":"en","entries":{{"{GREETING_KEY}":"{GREETING_VALUE}"}}}}"#
    )
    .into_bytes();
    let theme_bytes = format!(
        r##"{{"format":1,"kind":"theme","name":"default","tokens":{{"{THEME_TOKEN}":"{THEME_VALUE}"}}}}"##
    )
    .into_bytes();

    let image_id = portable_image_resource_id(APP, IMAGE_NAME);
    let strings_id =
        portable_content_resource_id(APP, PortableContentKind::Strings, STRINGS_CATALOG_NAME);
    let theme_id =
        portable_content_resource_id(APP, PortableContentKind::Theme, THEME_CATALOG_NAME);
    let payload_by_id: BTreeMap<ResourceId, Vec<u8>> = [
        (image_id, image_bytes.clone()),
        (strings_id, strings_bytes.clone()),
        (theme_id, theme_bytes.clone()),
    ]
    .into_iter()
    .collect();

    let image_catalog: BTreeMap<String, PortableImageResource> = [(
        IMAGE_NAME.to_owned(),
        PortableImageResource {
            byte_length: image_bytes.len() as u64,
            sha256: Sha256Digest::of(&image_bytes).0,
        },
    )]
    .into_iter()
    .collect();
    let content_catalog: BTreeMap<String, PortableContentResource> = [
        (
            STRINGS_CATALOG_NAME.to_owned(),
            PortableContentResource {
                kind: PortableContentKind::Strings,
                byte_length: strings_bytes.len() as u64,
                sha256: Sha256Digest::of(&strings_bytes).0,
            },
        ),
        (
            THEME_CATALOG_NAME.to_owned(),
            PortableContentResource {
                kind: PortableContentKind::Theme,
                byte_length: theme_bytes.len() as u64,
                sha256: Sha256Digest::of(&theme_bytes).0,
            },
        ),
    ]
    .into_iter()
    .collect();

    let module = compile(CANDIDATE_SOURCE).expect("candidate source lowers");
    let v2 = lower_portable_with_declarations_and_all_resources(
        &module,
        &image_catalog,
        &content_catalog,
    )
    .expect("candidate compiles with image and catalog descriptors");
    let v2_program = v2.program.clone();
    let v2_bytes = v2_program.encode().expect("v2 encodes");
    let decoded_v2 = PortableProgram::decode(&v2_bytes).expect("v2 decodes");
    assert_eq!(decoded_v2.manifest.app_identity, APP);
    assert_ne!(v1_bytes, v2_bytes, "candidate is a different program");

    // ---- Structural delta: new screen/template/function/route/resources ---
    let v1_templates: BTreeSet<u32> = v1_program
        .templates
        .iter()
        .map(|template| template.id.0)
        .collect();
    let v2_templates: BTreeSet<u32> = decoded_v2
        .templates
        .iter()
        .map(|template| template.id.0)
        .collect();
    let new_templates: Vec<u32> = v2_templates.difference(&v1_templates).copied().collect();
    assert_eq!(new_templates.len(), 1, "exactly one new template (Details)");
    let details_template_id = new_templates[0];
    // Home template is retained (same id) in v2.
    assert!(v2_templates.is_superset(&v1_templates));

    let v1_functions: BTreeSet<u32> = v1_program
        .functions
        .iter()
        .map(|function| function.id.0)
        .collect();
    let v2_functions: BTreeSet<u32> = decoded_v2
        .functions
        .iter()
        .map(|function| function.id.0)
        .collect();
    let new_functions: Vec<u32> = v2_functions.difference(&v1_functions).copied().collect();
    assert!(
        !new_functions.is_empty(),
        "candidate adds at least one bytecode function (greetingFor)"
    );
    // greetingFor is a declared function in v2 whose declaration has no v1
    // counterpart. (Portable bytecode has no string-concat instruction, so
    // the fixture body returns its argument; the function id is the proof.)
    assert!(
        v2.declarations
            .values()
            .any(|declaration| matches!(declaration, Declaration::Function(id) if new_functions.contains(&id.0))),
        "new function id is registered in the v2 declaration registry"
    );

    // NavigationLink route Home -> Details exists only in v2.
    let navigation_destinations: Vec<i64> = decoded_v2
        .templates
        .iter()
        .flat_map(|template| template.nodes.iter())
        .filter(|node| node.kind == BuiltinNodeKind::NavigationLink)
        .map(|node| match node.arguments.first() {
            Some(nexa_program::TypedNodeValue::I64(destination)) => *destination,
            other => panic!("NavigationLink destination argument shape: {other:?}"),
        })
        .collect();
    assert_eq!(
        navigation_destinations,
        vec![i64::from(details_template_id)],
        "NavigationLink route targets the new Details template"
    );
    assert!(
        !v1_program
            .templates
            .iter()
            .flat_map(|template| template.nodes.iter())
            .any(|node| node.kind == BuiltinNodeKind::NavigationLink),
        "v1 has no NavigationLink node"
    );

    // Declaration registry: Home declaration id is stable across versions,
    // Details template declaration is new in v2.
    let v1_home_declaration = v1
        .declarations
        .iter()
        .find(|(_, declaration)| {
            matches!(declaration, Declaration::Template(id) if !new_templates.contains(&id.0))
        })
        .map(|(id, _)| *id)
        .expect("v1 Home template declaration");
    let v2_details_declaration = v2
        .declarations
        .iter()
        .find(|(_, declaration)| {
            matches!(declaration, Declaration::Template(id) if id.0 == details_template_id)
        })
        .map(|(id, _)| *id)
        .expect("v2 Details template declaration");
    assert!(
        !v1.declarations.contains_key(&v2_details_declaration),
        "Details declaration is absent in v1"
    );
    assert!(
        v2.declarations.contains_key(&v1_home_declaration),
        "Home declaration id is stable into v2"
    );

    // ---- Sign + stage the Live bundle in InstallStore ----------------------
    let resources: BTreeMap<String, Vec<u8>> = payload_by_id
        .iter()
        .map(|(id, bytes)| (format!("resource-{}", id.0), bytes.clone()))
        .collect();
    let host = HostPolicy {
        app_id: APP.to_owned(),
        platform: Platform::Ios,
        channel: CHANNEL.to_owned(),
        runtime: RuntimeCompatibility {
            host_id: HOST_ID.to_owned(),
            platform: Platform::Ios,
            vm_abi: 6,
            render_contract: 1,
            bytecode_major: nexa_program::FORMAT_MAJOR,
            bytecode_minor: nexa_program::FORMAT_MINOR,
        },
        minimum_release_sequence: 0,
        allowed_capabilities: BTreeMap::new(),
    };
    let signing_key = SigningKey::from_bytes(&[9; 32]);
    let trusted = TrustedBundleKey {
        id: "pony-effect-key".into(),
        key: signing_key.verifying_key(),
        valid_from_sequence: 1,
        revoked_at_sequence: None,
    };
    let manifest = BundleManifest {
        schema_version: BundleManifest::SCHEMA_VERSION,
        app_id: APP.to_owned(),
        platform: Platform::Ios,
        channel: CHANNEL.to_owned(),
        runtime: host.runtime.clone(),
        release_sequence: 2,
        activation: ActivationPolicy::Live,
        program: ArtifactDigest {
            size: v2_bytes.len() as u64,
            sha256: Sha256Digest::of(&v2_bytes),
        },
        sections: sections(&decoded_v2),
        resources: resources
            .iter()
            .map(|(id, bytes)| ResourceDigest {
                id: id.clone(),
                size: bytes.len() as u64,
                sha256: Sha256Digest::of(bytes),
            })
            .collect(),
        required_capabilities: decoded_v2
            .capabilities
            .iter()
            .map(|capability| CapabilityRequirement {
                id: capability.stable_id.clone(),
                abi_version: capability.abi_version,
            })
            .collect(),
        rollout_percent: None,
        storage_schema_version: 0,
        storage_migration: nexa_updates::StorageMigration::SameOrNewerCompatible,
    };
    let bundle = BundleArtifact {
        signed_manifest: sign_bundle_manifest("pony-effect-key", manifest, &signing_key)
            .expect("manifest signs"),
        program_bytes: v2_bytes.clone(),
        resources: resources.clone(),
    }
    .encode()
    .expect("signed bundle encodes");

    let directory = nexa_testkit::TempDir::new("pony-effect-live-ota");
    let mut store = InstallStore::initialize(
        directory.path(),
        1,
        &v1_bytes,
        ActivationPolicy::Live,
        vec![trusted.clone()],
        host.clone(),
    )
    .expect("store initializes around the v1 baseline");
    store
        .stage_bundle(&bundle)
        .expect("signed Live candidate stages");
    let verified = store
        .verified_candidate()
        .expect("staged candidate re-verifies");
    assert_eq!(verified.program_bytes, v2_bytes);
    assert_eq!(verified.resources, resources);
    assert_eq!(verified.release_sequence, 2);

    // Image descriptor resolves to the staged NXRS bytes by canonical key.
    let image_descriptor = decoded_v2
        .resources
        .iter()
        .find(|resource| resource.id == image_id)
        .expect("candidate carries the pony.png descriptor");
    assert_eq!(
        image_descriptor.media_type,
        nexa_program::IMAGE_PNG_MEDIA_TYPE
    );
    let staged_image = verified
        .resources
        .get(&format!("resource-{}", image_id.0))
        .expect("staged NXRS payload present");
    assert_eq!(staged_image, &image_bytes);
    assert_eq!(image_descriptor.byte_length as usize, staged_image.len());
    assert_eq!(image_descriptor.sha256, Sha256Digest::of(staged_image).0);

    // Localized string + theme token resolve from the candidate catalogs
    // through the VM catalog seam (nexa-vm ContentCatalogs).
    let strings_payload = verified
        .resources
        .get(&format!("resource-{}", strings_id.0))
        .expect("staged strings catalog");
    let theme_payload = verified
        .resources
        .get(&format!("resource-{}", theme_id.0))
        .expect("staged theme catalog");
    let catalogs = ContentCatalogs::try_new(
        catalog_map(strings_payload, "entries"),
        catalog_map(theme_payload, "tokens"),
    )
    .expect("candidate catalogs within VM bounds");
    assert_eq!(
        catalogs.localized_text(GREETING_KEY, "compiled fallback"),
        GREETING_VALUE
    );
    assert_eq!(catalogs.theme_token(THEME_TOKEN), Some(THEME_VALUE));

    // ---- Export v1 state as NXAH -------------------------------------------
    // Slot order is declaration order: [0] counter, [1] mode (asserted via
    // their v1 initializers below).
    let v1_counter = &v1_program.state_schema.slots[0];
    let v1_mode = &v1_program.state_schema.slots[1];
    assert_eq!(
        constant_to_portable(
            &v1_program.types_and_constants.constants
                [v1_counter.initializer_constant.unwrap() as usize]
        ),
        PortableStateValue::I32(0),
        "slot 0 is counter"
    );
    assert_eq!(
        constant_to_portable(
            &v1_program.types_and_constants.constants
                [v1_mode.initializer_constant.unwrap() as usize]
        ),
        PortableStateValue::String("before".to_owned()),
        "slot 1 is mode"
    );

    let context = AotStateHandoffContext {
        app_identity: APP.to_owned(),
        host_id: HOST_ID.to_owned(),
        source_release_sequence: 1,
        source_generation: 1,
        snapshot_revision: 7,
        source_schema_digest: Sha256Digest::of(&v1_bytes).0,
        candidate_artifact_digest: Sha256Digest::of(&v2_bytes).0,
    };
    let handoff = AotStateHandoff::new(
        context.clone(),
        vec![v1_home_declaration],
        PortableStateSnapshot::new(vec![
            StateSnapshotEntry {
                identity: slot_identity(&v1_program, v1_counter),
                type_fingerprint: TypeFingerprint(v1_counter.type_fingerprint),
                value: PortableStateValue::I32(NON_DEFAULT_COUNTER),
            },
            StateSnapshotEntry {
                identity: slot_identity(&v1_program, v1_mode),
                type_fingerprint: TypeFingerprint(v1_mode.type_fingerprint),
                value: PortableStateValue::String(MODE_BEFORE.to_owned()),
            },
        ])
        .expect("v1 snapshot is valid"),
    )
    .expect("handoff binds");
    let encoded = handoff.encode().expect("NXAH encodes");
    // The exact bytes a native encoder must produce round-trip.
    assert_eq!(
        AotStateHandoff::decode(&encoded).expect("NXAH decodes"),
        handoff
    );

    let schema = candidate_schema(&decoded_v2);
    assert_eq!(schema.len(), 3, "counter + mode + new greeting slot");
    // Fingerprint relation the scenario relies on: counter's program type
    // fingerprint is identical in v1 and v2; mode's changed with its type.
    let v2_counter_fingerprint = schema[0].type_fingerprint;
    let v2_mode_fingerprint = schema[1].type_fingerprint;
    assert_eq!(
        v1_counter.type_fingerprint, v2_counter_fingerprint.0,
        "counter type fingerprint must be stable v1 -> v2 (else reconciliation cannot transfer it)"
    );
    assert_ne!(
        v1_mode.type_fingerprint, v2_mode_fingerprint.0,
        "mode type fingerprint changes String -> Int32"
    );

    // ---- Live prepare, NXAH import, commit ----------------------------------
    let ticket = match store.prepare_live(None).expect("Live prepares") {
        LiveActivationOutcome::Prepared(ticket) => ticket,
        LiveActivationOutcome::Deferred { .. } => panic!("safe boundary must prepare"),
    };

    let mut state_store =
        StateSnapshotStore::new(PortableStateSnapshot::default()).expect("empty receiving store");

    // Failure case first: tampered bytes and a wrong-candidate context must
    // produce no preparation and leave the receiver unchanged.
    let mut tampered = encoded.clone();
    tampered[20] ^= 0x01;
    assert!(
        state_store
            .prepare_aot_handoff_bytes(&tampered, &context, &schema)
            .is_err(),
        "tampered NXAH must be rejected"
    );
    let mut wrong_context = context.clone();
    wrong_context.candidate_artifact_digest[0] ^= 1;
    assert!(
        state_store
            .prepare_aot_handoff_bytes(&encoded, &wrong_context, &schema)
            .is_err(),
        "context-mismatched NXAH must be rejected"
    );
    assert_eq!(state_store.revision(), 0);
    assert_eq!(state_store.active(), &PortableStateSnapshot::default());

    let prepared = state_store
        .prepare_aot_handoff_bytes(&encoded, &context, &schema)
        .expect("verified candidate-bound NXAH prepares");
    // Preparation alone mutates nothing.
    assert_eq!(state_store.revision(), 0);
    assert_eq!(state_store.active(), &PortableStateSnapshot::default());

    let counter_identity = schema[0].identity.clone();
    let mode_identity = schema[1].identity.clone();
    assert_eq!(
        prepared.candidate().get(&counter_identity),
        Some((
            &v2_counter_fingerprint,
            &PortableStateValue::I32(NON_DEFAULT_COUNTER)
        )),
        "counter value transfers by full identity + fingerprint"
    );
    assert_eq!(
        prepared.candidate().get(&mode_identity),
        Some((
            &v2_mode_fingerprint,
            &PortableStateValue::I32(MODE_AFTER_RESET)
        )),
        "fingerprint-changed slot resets to the candidate initializer"
    );
    assert_eq!(
        prepared.report().transferred,
        vec![counter_identity.clone()]
    );
    assert!(
        prepared
            .report()
            .incompatible
            .iter()
            .any(|slot| slot.identity == mode_identity
                && slot.previous_type == TypeFingerprint(v1_mode.type_fingerprint)
                && slot.next_type == v2_mode_fingerprint),
        "mode reported incompatible with exact previous/next fingerprints"
    );
    assert!(
        prepared
            .report()
            .reset
            .iter()
            .any(|slot| slot.identity == mode_identity
                && slot.reason == nexa_program::ResetStateReason::TypeChanged),
        "mode reset reason is TypeChanged"
    );
    // The genuinely new greeting slot has no v1 entry: it initializes from
    // the candidate constant pool and is reported as a new-slot reset.
    let greeting_identity = schema[2].identity.clone();
    assert_eq!(
        prepared.candidate().get(&greeting_identity),
        Some((
            &schema[2].type_fingerprint,
            &PortableStateValue::String("pony".to_owned())
        )),
        "new greeting slot initializes from candidate initializer"
    );
    assert!(
        prepared
            .report()
            .reset
            .iter()
            .any(|slot| slot.identity == greeting_identity
                && slot.reason == nexa_program::ResetStateReason::NewSlot),
        "greeting reset reason is NewSlot"
    );

    // Commit the durable Live transition, then the prepared state, then health.
    let committed = store.commit_live(ticket).expect("Live commits");
    let report = state_store
        .commit(prepared)
        .expect("state transfer commits");
    assert_eq!(report.transferred, vec![counter_identity.clone()]);
    assert_eq!(state_store.revision(), 1);
    assert_eq!(
        state_store.active().get(&counter_identity),
        Some((
            &v2_counter_fingerprint,
            &PortableStateValue::I32(NON_DEFAULT_COUNTER)
        ))
    );
    store
        .confirm_healthy(committed.health_attempt)
        .expect("live candidate promotes healthy");

    // Post-promotion startup selection is the v2 candidate program.
    let selected = store
        .select_for_startup()
        .expect("promoted candidate selects");
    assert_eq!(selected.program_bytes, v2_bytes);
    assert_eq!(selected.release_sequence, 2);
}
