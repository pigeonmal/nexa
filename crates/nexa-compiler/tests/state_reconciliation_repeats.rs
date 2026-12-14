//! Phase 5 repeated state-reconciliation gate.
//!
//! Exercises `VerifiedProgram::reconcile_state` across five successive
//! template-only edits and then across a state type change. Composite
//! (record/enum/list) canonical values must survive every edit that keeps the
//! slot identity and type fingerprint, and a type-changed slot must reset to
//! the new program's initializer. Per-instance identities are also probed so
//! the current schema contract is measured rather than assumed.
//!
//! Release command:
//! `python3 scripts/cargo-safe.py test --locked --release -p nexa-compiler --test state_reconciliation_repeats`

use nexa_compiler::compile_portable;
use nexa_program::{CollectionItemKey, PortableProgram, StateSchemaEntry};
use nexa_vm::{Value, VerifiedProgram, VmLimits, decode_state_snapshot, encode_state_snapshot};

fn source(order: &[usize], counter_type: &str, counter_initial: &str) -> String {
    let mut render = String::new();
    for index in order {
        render.push_str(match index {
            0 => "        Text(counter)\n",
            1 => "        Text(pt.x)\n",
            2 => "        Text(values[0])\n",
            _ => "        Text(\"static\")\n",
        });
    }
    format!(
        r#"
struct Point {{ x: Int32, y: Int32 }}
enum Color {{ red, green, blue }}

app ReconcileGate {{
    state counter: {counter_type} = {counter_initial}
    state pt: Point = Point(x: 3, y: 4)
    state color: Color = Color.green
    state values: Array<Int32> = [1, 2, 3]
    state flag: Int32 = 0

    Column {{
{render}        Button("Go") {{ if color == Color.green {{ flag = 1 }} }}
    }}
}}
"#
    )
}

fn compile_verified(source: &str) -> (PortableProgram, VerifiedProgram) {
    let program = compile_portable(source).expect("reconciliation fixture compiles");
    let encoded = program.encode().expect("fixture encodes");
    let decoded = PortableProgram::decode(&encoded).expect("fixture decodes");
    let vm =
        VerifiedProgram::verify(decoded.clone(), VmLimits::default()).expect("fixture verifies");
    (decoded, vm)
}

#[test]
fn repeated_reconciliation_preserves_composites_and_resets_type_changes() {
    let (program_v1, vm_v1) = compile_verified(&source(&[0, 1, 2, 3], "Int32", "0"));
    let counter_slot = &program_v1.state_schema.slots[0];
    let point_slot = &program_v1.state_schema.slots[1];
    let color_slot = &program_v1.state_schema.slots[2];
    let values_slot = &program_v1.state_schema.slots[3];
    let counter = vm_v1.state_identity(counter_slot.id).unwrap().clone();
    let point = vm_v1.state_identity(point_slot.id).unwrap().clone();
    let color = vm_v1.state_identity(color_slot.id).unwrap().clone();
    let values = vm_v1.state_identity(values_slot.id).unwrap().clone();

    // Mutable live state: scalars plus every composite shape.
    let mut state = VerifiedProgram::initial_state(&program_v1);
    let point_id = match vm_v1.state_type(point_slot.id).expect("point type") {
        nexa_bytecode::RegisterType::ValueType(id) => *id,
        other => panic!("expected a record type, got {other:?}"),
    };
    let color_id = match vm_v1.state_type(color_slot.id).expect("color type") {
        nexa_bytecode::RegisterType::ValueType(id) => *id,
        other => panic!("expected an enum type, got {other:?}"),
    };
    let mutated_point = Value::Record {
        type_id: point_id,
        fields: vec![Value::I32(30), Value::I32(40)],
    };
    let mutated_enum = Value::Enum {
        type_id: color_id,
        variant: 2,
        payload: None,
    };
    let mutated_list = Value::List(vec![Value::I32(9), Value::I32(8)]);
    state.set(counter.clone(), Value::I32(42));
    state.set(point.clone(), mutated_point.clone());
    state.set(color.clone(), mutated_enum.clone());
    state.set(values.clone(), mutated_list.clone());

    // Runtime instances of the same declaration coexist with the canonical
    // entry. The raw canonical-only schema primitive drops them; the
    // VerifiedProgram::reconcile_state wrapper carries them through when the
    // declaration survives with an unchanged fingerprint.
    let mut mounted = counter.clone();
    mounted.mounted_instance = 7;
    let mut collection_item = counter.clone();
    collection_item.collection_item_key = Some(CollectionItemKey::String("row-a".into()));
    state.set(mounted.clone(), Value::I32(7));
    state.set(collection_item.clone(), Value::I32(8));

    let mut vm = vm_v1;
    for revision in 0..5 {
        let order: &[usize] = match revision {
            0 => &[1, 0, 2, 3],
            1 => &[1, 2, 0, 3],
            2 => &[2, 1, 0, 3],
            3 => &[2, 0, 1, 3],
            _ => &[0, 2, 1, 3],
        };
        let (_, next_vm) = compile_verified(&source(order, "Int32", "0"));

        // Inspect the reconciliation report through the same public primitive
        // `reconcile_state` uses.
        let schema: Vec<StateSchemaEntry> = next_vm
            .state_schema_identities()
            .map(|(identity, type_fingerprint)| StateSchemaEntry {
                identity: identity.clone(),
                type_fingerprint,
                initializer: None,
            })
            .collect();
        let prepared = vm
            .portable_snapshot(&state)
            .expect("active state projects to a portable snapshot")
            .prepare_reconciliation(&schema)
            .expect("reconciliation prepares");
        assert!(
            prepared.report().transferred.contains(&counter)
                && prepared.report().transferred.contains(&point)
                && prepared.report().transferred.contains(&color)
                && prepared.report().transferred.contains(&values),
            "all canonical identity+fingerprint matches transfer"
        );
        assert!(
            prepared.report().removed.contains(&mounted)
                && prepared.report().removed.contains(&collection_item),
            "the raw canonical-only schema primitive drops non-canonical instances: removed={:?}",
            prepared.report().removed
        );

        state = next_vm
            .reconcile_state(&vm, &state)
            .expect("reconciliation succeeds");
        assert_eq!(state.get(&counter), Some(&Value::I32(42)));
        assert_eq!(state.get(&point), Some(&mutated_point));
        assert_eq!(state.get(&color), Some(&mutated_enum));
        assert_eq!(state.get(&values), Some(&mutated_list));
        assert_eq!(
            state.get(&mounted),
            Some(&Value::I32(7)),
            "per-instance mounted state survives reconciliation"
        );
        assert_eq!(
            state.get(&collection_item),
            Some(&Value::I32(8)),
            "collection-item state survives reconciliation"
        );
        assert_eq!(
            state.iter_declaration(counter_slot.id).count(),
            3,
            "canonical plus per-instance entries of one declaration are preserved"
        );
        vm = next_vm;
    }

    // Snapshot round-trips stay byte-stable across repeated encodes.
    let snapshot = encode_state_snapshot(&state, &vm, 9, 4).expect("NXVS v2 encodes");
    let decoded = decode_state_snapshot(&snapshot, &counter.app).expect("NXVS v2 decodes");
    assert_eq!(decoded.state, state);
    assert_eq!(
        encode_state_snapshot(&decoded.state, &vm, 9, 4).expect("re-encode"),
        snapshot
    );

    // Type change on the same declaration (same stable StateId, new
    // fingerprint): the slot resets to the new initializer while unrelated
    // composite slots still transfer.
    let (_, typed_vm) = compile_verified(&source(&[0, 1, 2, 3], "String", "\"reset\""));
    let schema: Vec<StateSchemaEntry> = typed_vm
        .state_schema_identities()
        .map(|(identity, type_fingerprint)| StateSchemaEntry {
            identity: identity.clone(),
            type_fingerprint,
            initializer: None,
        })
        .collect();
    let prepared = vm
        .portable_snapshot(&state)
        .expect("state projects before the type change")
        .prepare_reconciliation(&schema)
        .expect("type-change reconciliation prepares");
    let counter_reset = prepared
        .report()
        .reset
        .iter()
        .find(|slot| slot.identity == counter)
        .expect("counter is scheduled for reset");
    assert_eq!(
        counter_reset.reason,
        nexa_program::ResetStateReason::TypeChanged
    );
    assert!(prepared.report().transferred.contains(&point));
    assert!(prepared.report().transferred.contains(&values));

    let reconciled = typed_vm
        .reconcile_state(&vm, &state)
        .expect("type-change reconciliation succeeds");
    assert_eq!(
        reconciled.get(&counter),
        Some(&Value::String("reset".into())),
        "type-changed slot resets to the new initializer"
    );
    assert_eq!(reconciled.get(&point), Some(&mutated_point));
    assert_eq!(reconciled.get(&values), Some(&mutated_list));
}
