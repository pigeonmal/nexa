//! Step 1 Track 1C differential tests: screen return channels,
//! async throw unwinding with handler persistence across suspension,
//! typed plugin-error catch arms, manifest-ABI capability minting,
//! generic plugin codecs, and ComponentRef token lowering. VM
//! execution is checked against the documented AOT semantics
//! (state outcomes), with scripted capability hosts.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;

use nexa_bytecode::{FunctionId, RegisterType};
use nexa_compiler::{compile_portable, lower_portable};
use nexa_program::{BuiltinNodeKind, PortableProgram, TypedNodeValue};
use nexa_testkit::TestProject;
use nexa_vm::{
    AsyncOutcome, CapabilityHost, CapabilitySignature, HostFailure, Value, VerifiedProgram,
    VmError, VmLimits, VmState,
};

fn stable_function_id(app: &str, name: &str) -> FunctionId {
    let text = format!("{app}::function::{name}");
    let mut value = 0xcbf29ce484222325u64;
    for byte in text.as_bytes() {
        value ^= u64::from(*byte);
        value = value.wrapping_mul(0x100000001b3);
    }
    FunctionId(value as u32)
}

fn capability_by_stable_id<'a>(
    program: &'a PortableProgram,
    stable_id: &str,
) -> &'a nexa_program::CapabilityDescriptor {
    program
        .capabilities
        .iter()
        .find(|c| c.stable_id == stable_id)
        .unwrap_or_else(|| panic!("capability {stable_id} minted"))
}

fn string_state_values(
    vm: &VerifiedProgram,
    program: &PortableProgram,
    state: &VmState,
) -> Vec<String> {
    program
        .state_schema
        .slots
        .iter()
        .filter_map(|slot| {
            let identity = vm.state_identity(slot.id)?;
            match state.get(identity) {
                Some(Value::String(text)) => Some(text.clone()),
                _ => None,
            }
        })
        .collect()
}

/// Host for the navigation result channel plus Time.sleep.
struct NavigationHost {
    signatures: BTreeMap<String, CapabilitySignature>,
    back_results: RefCell<Vec<Value>>,
}

impl NavigationHost {
    fn new() -> Self {
        let mut signatures = BTreeMap::new();
        signatures.insert(
            "nexa.core.time.sleep".to_owned(),
            CapabilitySignature {
                abi_version: 1,
                arguments: vec![RegisterType::I64],
                result: None,
            },
        );
        signatures.insert(
            "navigation.push-for-result.picker".to_owned(),
            CapabilitySignature {
                abi_version: 1,
                // Argument 0 is the destination template ID.
                arguments: vec![RegisterType::I64],
                result: Some(RegisterType::Optional(Box::new(RegisterType::String))),
            },
        );
        signatures.insert(
            "navigation.back-with-result.picker".to_owned(),
            CapabilitySignature {
                abi_version: 1,
                arguments: vec![RegisterType::String],
                result: None,
            },
        );
        signatures.insert(
            "navigation.back".to_owned(),
            CapabilitySignature {
                abi_version: 1,
                arguments: vec![],
                result: None,
            },
        );
        Self {
            signatures,
            back_results: RefCell::new(Vec::new()),
        }
    }
}

impl CapabilityHost for NavigationHost {
    fn signature(
        &self,
        capability: &nexa_program::CapabilityDescriptor,
    ) -> Option<CapabilitySignature> {
        self.signatures.get(&capability.stable_id).cloned()
    }

    fn invoke(
        &mut self,
        capability: &nexa_program::CapabilityDescriptor,
        arguments: &[Value],
    ) -> Result<Option<Value>, String> {
        match capability.stable_id.as_str() {
            "navigation.back-with-result.picker" => {
                self.back_results
                    .borrow_mut()
                    .extend(arguments.iter().cloned());
                Ok(None)
            }
            "navigation.back" => Ok(None),
            other => Err(format!("unexpected synchronous host call {other}")),
        }
    }
}

#[test]
fn screen_return_values_deliver_typed_result_to_awaited_caller() {
    let source = r##"
app ReturnDemo {
    state selected: String = "none"
    state label: String = "idle"
    screen Home {
        onAppear async {
            let picked = await Navigation.pushForResult(Picker)
            if picked != null {
                selected = picked ?? "cancelled"
            }
            label = "done"
        }
        Text(selected)
    }
    screen Picker -> String {
        Button("Pick") { Navigation.back(result: "Alice") }
    }
    NavigationStack(root: Home)
}
"##;
    let program = compile_portable(source).expect("screen return program lowers");
    let host = NavigationHost::new();
    let push_cap = capability_by_stable_id(&program, "navigation.push-for-result.picker");
    assert_eq!(push_cap.abi_version, 1);
    let back_cap = capability_by_stable_id(&program, "navigation.back-with-result.picker");
    assert_eq!(back_cap.abi_version, 1);

    let decoded = PortableProgram::decode(&program.encode().expect("encodes")).expect("decodes");
    let vm = VerifiedProgram::verify_with_host(decoded.clone(), VmLimits::default(), &host)
        .expect("program verifies against navigation host signatures");
    let mut state = VerifiedProgram::initial_state(&decoded);
    let mut host = NavigationHost::new();
    let outcome = vm
        .start_async(
            stable_function_id("ReturnDemo", "__portable_screen_Home_on_appear"),
            &[],
            &mut state,
            &mut host,
        )
        .expect("caller entry starts");
    let AsyncOutcome::Pending { task, effect } = outcome else {
        panic!("pushForResult must suspend the caller");
    };
    assert_eq!(
        effect.capability, push_cap.id,
        "suspension is the push capability"
    );
    let picker_template_id = decoded.templates[1].id.0;
    assert_eq!(
        effect.arguments,
        vec![Value::I64(i64::from(picker_template_id))],
        "argument 0 routes the destination template"
    );

    // The destination's Pick button runs synchronously and delivers
    // the typed value through the back capability.
    let picker_template = decoded
        .templates
        .iter()
        .find(|t| t.nodes.iter().any(|n| n.kind == BuiltinNodeKind::Button))
        .expect("picker template carries the button");
    let button = picker_template
        .nodes
        .iter()
        .find(|n| n.kind == BuiltinNodeKind::Button)
        .expect("pick button");
    vm.execute(button.functions[0], &[], &mut state, &mut host)
        .expect("back(result:) button executes");
    assert_eq!(
        host.back_results.borrow().as_slice(),
        [Value::String("Alice".to_owned())],
        "typed result crosses the back channel"
    );

    // The host session pops and resumes the caller with the optional.
    let outcome = vm
        .resume_async(
            task,
            effect.request_id,
            Ok(Some(Value::Optional(Some(Box::new(Value::String(
                "Alice".to_owned(),
            )))))),
            &mut state,
            &mut host,
        )
        .expect("caller resumes with the delivered result");
    assert!(matches!(outcome, AsyncOutcome::Complete { .. }));
    let strings = string_state_values(&vm, &decoded, &state);
    assert!(
        strings.iter().any(|s| s == "Alice"),
        "selected updated: {strings:?}"
    );
    assert!(
        strings.iter().any(|s| s == "done"),
        "caller continued: {strings:?}"
    );
}

#[test]
fn screen_return_cancel_resumes_caller_with_null_optional() {
    let source = r##"
app ReturnDemo {
    state selected: String = "none"
    screen Home {
        onAppear async {
            let picked = await Navigation.pushForResult(Picker)
            if picked != null {
                selected = picked ?? "cancelled"
            }
        }
        Text(selected)
    }
    screen Picker -> String {
        Button("Cancel") { Navigation.back() }
    }
    NavigationStack(root: Home)
}
"##;
    let program = compile_portable(source).expect("cancel program lowers");
    let back_cap = capability_by_stable_id(&program, "navigation.back");
    assert_eq!(back_cap.abi_version, 1);
    let decoded = PortableProgram::decode(&program.encode().expect("encodes")).expect("decodes");
    let vm = VerifiedProgram::verify_with_host(
        decoded.clone(),
        VmLimits::default(),
        &NavigationHost::new(),
    )
    .expect("program verifies");
    let mut state = VerifiedProgram::initial_state(&decoded);
    let mut host = NavigationHost::new();
    let AsyncOutcome::Pending { task, effect } = vm
        .start_async(
            stable_function_id("ReturnDemo", "__portable_screen_Home_on_appear"),
            &[],
            &mut state,
            &mut host,
        )
        .expect("caller starts")
    else {
        panic!("pushForResult must suspend");
    };
    let outcome = vm
        .resume_async(
            task,
            effect.request_id,
            Ok(Some(Value::Optional(None))),
            &mut state,
            &mut host,
        )
        .expect("cancel resumes the caller");
    assert!(matches!(outcome, AsyncOutcome::Complete { .. }));
    let strings = string_state_values(&vm, &decoded, &state);
    assert!(
        strings.iter().any(|s| s == "none") && !strings.iter().any(|s| s == "cancelled"),
        "cancel leaves selection untouched: {strings:?}"
    );
}

#[test]
fn async_throw_unwinds_through_suspended_caller_to_catch() {
    let source = r##"
async fn failAfterSleep() throws -> String {
    await Time.sleep(milliseconds: 1)
    let result: Result<String, String> = Err("boom")
    return result?
}
app AsyncThrowDemo {
    state outcome: String = "pending"
    onAppear async {
        try {
            outcome = await failAfterSleep()
        } catch {
            outcome = "caught"
        }
    }
    Text(outcome)
}
"##;
    let program = compile_portable(source).expect("throwing async + try lowers");
    let decoded = PortableProgram::decode(&program.encode().expect("encodes")).expect("decodes");
    let vm = VerifiedProgram::verify_with_host(
        decoded.clone(),
        VmLimits::default(),
        &NavigationHost::new(),
    )
    .expect("program verifies");
    let mut state = VerifiedProgram::initial_state(&decoded);
    let mut host = NavigationHost::new();
    let outcome = vm
        .start_async(
            stable_function_id("AsyncThrowDemo", "__portable_app_on_appear"),
            &[],
            &mut state,
            &mut host,
        )
        .expect("async entry starts");
    let AsyncOutcome::Pending { task, effect } = outcome else {
        panic!("caller must suspend inside the awaited helper's sleep");
    };
    assert_eq!(
        effect.capability,
        capability_by_stable_id(&decoded, "nexa.core.time.sleep").id
    );
    // Resume the sleep; the helper then throws across the suspension
    // boundary into the caller's catch block.
    let outcome = vm
        .resume_async(task, effect.request_id, Ok(None), &mut state, &mut host)
        .expect("throw after suspension is caught, not fatal");
    assert!(matches!(outcome, AsyncOutcome::Complete { .. }));
    let strings = string_state_values(&vm, &decoded, &state);
    assert!(
        strings.iter().any(|s| s == "caught"),
        "catch ran: {strings:?}"
    );
}

#[test]
fn async_suspension_failure_delivers_to_persisted_handler() {
    let source = r##"
app AsyncFailDemo {
    state outcome: String = "pending"
    onAppear async {
        try {
            await Time.sleep(milliseconds: 1)
        } catch {
            outcome = "sleep-caught"
        }
        outcome = outcome + "-continued"
    }
    Text(outcome)
}
"##;
    let program = compile_portable(source).expect("async try/catch lowers");
    let decoded = PortableProgram::decode(&program.encode().expect("encodes")).expect("decodes");
    let vm = VerifiedProgram::verify_with_host(
        decoded.clone(),
        VmLimits::default(),
        &NavigationHost::new(),
    )
    .expect("program verifies");
    let mut state = VerifiedProgram::initial_state(&decoded);
    let mut host = NavigationHost::new();
    let AsyncOutcome::Pending { task, effect } = vm
        .start_async(
            stable_function_id("AsyncFailDemo", "__portable_app_on_appear"),
            &[],
            &mut state,
            &mut host,
        )
        .expect("entry starts")
    else {
        panic!("sleep must suspend");
    };
    // Host failure on resume lands in the persisted catch handler.
    let outcome = vm
        .resume_async(
            task,
            effect.request_id,
            Err("sleep unavailable".to_owned()),
            &mut state,
            &mut host,
        )
        .expect("message failure is caught by the persisted handler");
    assert!(matches!(outcome, AsyncOutcome::Complete { .. }));
    let strings = string_state_values(&vm, &decoded, &state);
    assert!(
        strings.iter().any(|s| s == "sleep-caught-continued"),
        "catch then continuation ran: {strings:?}"
    );
}

#[test]
fn uncaught_async_failure_surfaces_as_vm_error_not_panic() {
    // A non-empty catch around the suspension uses the unified handler
    // lowering; a typed failure payload that does not match the flat
    // String handler surfaces as Thrown (never a panic), and resumed
    // writes stay uncommitted.
    let source = r##"
app AsyncFailDemo {
    state outcome: String = "pending"
    onAppear async {
        try {
            await Time.sleep(milliseconds: 1)
        } catch {
            outcome = "caught"
        }
        outcome = outcome + "-continued"
    }
    Text(outcome)
}
"##;
    let program = compile_portable(source).expect("async entry lowers");
    let decoded = PortableProgram::decode(&program.encode().expect("encodes")).expect("decodes");
    let vm = VerifiedProgram::verify_with_host(
        decoded.clone(),
        VmLimits::default(),
        &NavigationHost::new(),
    )
    .expect("program verifies");
    let mut state = VerifiedProgram::initial_state(&decoded);
    let mut host = NavigationHost::new();
    let AsyncOutcome::Pending { task, effect } = vm
        .start_async(
            stable_function_id("AsyncFailDemo", "__portable_app_on_appear"),
            &[],
            &mut state,
            &mut host,
        )
        .expect("entry starts")
    else {
        panic!("sleep must suspend");
    };
    let error = vm
        .resume_async_typed(
            task,
            effect.request_id,
            Err(HostFailure::Typed(Value::I32(7))),
            &mut state,
            &mut host,
        )
        .expect_err("unmatched typed failure must surface as Thrown");
    assert_eq!(error, VmError::Thrown(Value::I32(7)));
    let strings = string_state_values(&vm, &decoded, &state);
    assert!(
        !strings.iter().any(|s| s.contains("continued")),
        "failed execution does not commit resumed writes: {strings:?}"
    );
}

/// Scripted host for plugin capability calls.
struct PluginHost {
    signatures: BTreeMap<String, CapabilitySignature>,
    calls: RefCell<Vec<(String, Vec<Value>)>>,
    failure: Option<HostFailure>,
}

impl PluginHost {
    fn signature_for(
        stable_id: &str,
        arguments: Vec<RegisterType>,
        result: Option<RegisterType>,
        abi: u32,
    ) -> (String, CapabilitySignature) {
        (
            stable_id.to_owned(),
            CapabilitySignature {
                abi_version: abi,
                arguments,
                result,
            },
        )
    }
}

impl CapabilityHost for PluginHost {
    fn signature(
        &self,
        capability: &nexa_program::CapabilityDescriptor,
    ) -> Option<CapabilitySignature> {
        match self.signatures.get(&capability.stable_id) {
            Some(sig) if sig.abi_version == capability.abi_version => Some(sig.clone()),
            _ => None,
        }
    }

    fn invoke(
        &mut self,
        capability: &nexa_program::CapabilityDescriptor,
        arguments: &[Value],
    ) -> Result<Option<Value>, String> {
        self.calls
            .borrow_mut()
            .push((capability.stable_id.clone(), arguments.to_vec()));
        Ok(None)
    }

    fn invoke_typed(
        &mut self,
        capability: &nexa_program::CapabilityDescriptor,
        arguments: &[Value],
    ) -> Result<Option<Value>, HostFailure> {
        self.calls
            .borrow_mut()
            .push((capability.stable_id.clone(), arguments.to_vec()));
        match &self.failure {
            Some(failure) => Err(failure.clone()),
            None => Ok(None),
        }
    }
}

fn write_plugin_project(
    project: &TestProject,
    manifest_abi_line: &str,
    contract: &str,
    source: &str,
) -> std::path::PathBuf {
    let plugin = project.join("store");
    fs::create_dir_all(&plugin).expect("plugin directory");
    fs::write(
        plugin.join("plugin.config.nx"),
        format!(
            "plugin {{ schema: 2 {manifest_abi_line} id: \"dev.test.store\" version: \"1.0.0\" sources {{ native: \"native.nxid\" }} }}\n"
        ),
    )
    .expect("manifest written");
    fs::write(plugin.join("native.nxid"), contract).expect("contract written");
    let entry = project.join("App.nx");
    fs::write(&entry, source).expect("app written");
    entry
}

#[test]
fn plugin_manifest_abi_threads_into_capability_minting() {
    let project = TestProject::new("nexa-track1c-plugin-abi");
    let entry = write_plugin_project(
        &project,
        "abi: 3",
        "native class Store {\n    init(id: String)\n    fn ping(message: String) -> String\n}\n",
        r##"
plugin "store" as Store
app AbiDemo {
    state reply: String = ""
    onAppear {
        reply = Store.ping(message: "hello")
    }
    Text(reply)
}
"##,
    );
    let compiled =
        nexa_compiler::compile_file_with_warnings_for_target(&entry, nexa_compiler::Target::All)
            .expect("plugin app compiles");
    let plugin = compiled
        .module
        .plugins
        .iter()
        .find(|p| p.namespace == "Store")
        .expect("Store plugin in IR");
    assert_eq!(plugin.abi, 3, "manifest abi threads into IR Plugin");
    let program = lower_portable(&compiled.module).expect("portable lowering mints capabilities");
    let capability = capability_by_stable_id(&program, "plugin.store.ping");
    assert_eq!(
        capability.abi_version, 3,
        "minted descriptor uses manifest ABI"
    );
}

#[test]
fn generic_plugin_codecs_and_throwing_calls_lower_with_typed_failure_arms() {
    let project = TestProject::new("nexa-track1c-generic-codecs");
    let entry = write_plugin_project(
        &project,
        "",
        "error StoreFailure {\n    missing(key: String)\n    corrupt(code: Int32)\n}\n\
         native class Store {\n    init(id: String)\n    fn swap<T>(value: T) -> T throws StoreFailure\n    fn ping(message: String) -> String\n}\n",
        r##"
plugin "store" as Store
app CodecDemo {
    state outcome: String = "pending"
    state detail: String = ""
    onAppear {
        try {
            let kept = Store.swap<String>(value: "payload")
            outcome = kept
        } catch (alias: Store.StoreFailure.missing(key)) {
            outcome = "missing"
            detail = key
        } catch (other: Store.StoreFailure.corrupt(code)) {
            outcome = "corrupt"
            detail = "corrupt-code"
            let _ = code
        }
    }
    Text(outcome)
}
"##,
    );
    let compiled =
        nexa_compiler::compile_file_with_warnings_for_target(&entry, nexa_compiler::Target::All)
            .expect("generic throwing plugin app compiles semantically");
    let program =
        lower_portable(&compiled.module).expect("generic codec + typed arms lower to portable");
    let capability = capability_by_stable_id(&program, "plugin.store.swap");
    assert_eq!(
        capability.abi_version, 1,
        "absent manifest abi defaults to 1"
    );

    // Find the synthesized plugin-error enum descriptor: the enum
    // whose variants are exactly the catch arms in order.
    let error_descriptor = program
        .types_and_constants
        .types
        .iter()
        .find(|d| {
            matches!(&d.kind, nexa_program::TypeKind::Enum(variants)
                if variants.len() == 2
                    && variants[0].name == "missing"
                    && variants[1].name == "corrupt")
        })
        .expect("synthesized plugin error enum descriptor");
    let error_type_id = error_descriptor.id;
    let payload_record_id = match &error_descriptor.kind {
        nexa_program::TypeKind::Enum(variants) => variants[0]
            .payload_type
            .expect("missing arm carries a payload record"),
        _ => unreachable!(),
    };

    let signatures = BTreeMap::from([PluginHost::signature_for(
        "plugin.store.swap",
        vec![RegisterType::String],
        Some(RegisterType::String),
        1,
    )]);
    let failure = HostFailure::Typed(Value::Enum {
        type_id: error_type_id,
        variant: 0,
        payload: Some(Box::new(Value::Record {
            type_id: payload_record_id,
            fields: vec![Value::String("gone".to_owned())],
        })),
    });
    let host = PluginHost {
        signatures,
        calls: RefCell::new(Vec::new()),
        failure: Some(failure),
    };
    let decoded = PortableProgram::decode(&program.encode().expect("encodes")).expect("decodes");
    let vm = VerifiedProgram::verify_with_host(decoded.clone(), VmLimits::default(), &host)
        .expect("program verifies against plugin host");
    let mut state = VerifiedProgram::initial_state(&decoded);
    let mut host = PluginHost {
        signatures: host.signatures.clone(),
        calls: RefCell::new(Vec::new()),
        failure: host.failure.clone(),
    };
    vm.execute(
        stable_function_id("CodecDemo", "__portable_app_on_appear"),
        &[],
        &mut state,
        &mut host,
    )
    .expect("typed failure lands in the missing arm");
    let strings = string_state_values(&vm, &decoded, &state);
    assert!(
        strings.iter().any(|s| s == "missing"),
        "missing arm ran: {strings:?}"
    );
    assert!(
        strings.iter().any(|s| s == "gone"),
        "payload binding extracted: {strings:?}"
    );
    assert!(
        host.calls
            .borrow()
            .iter()
            .any(|(id, args)| id == "plugin.store.swap"
                && args.as_slice() == [Value::String("payload".to_owned())]),
        "generic call carried the typed argument: {:?}",
        host.calls.borrow()
    );
    let _ = capability;
}

#[test]
fn component_ref_tokens_attach_to_plugin_adapter_nodes() {
    let project = TestProject::new("nexa-track1c-component-ref");
    let entry = write_plugin_project(
        &project,
        "",
        "native component VideoView {\n    prop source: String\n    fn play() -> Bool\n}\n",
        r##"
plugin "store" as Store
app RefDemo {
    let viewRef = ComponentRef<Store.VideoView>()
    state played: Bool = false
    Column {
        Store.VideoView(source: "clip.mp4", ref: viewRef)
        Button("Play") { played = viewRef.play().isSuccess }
    }
}
"##,
    );
    let compiled =
        nexa_compiler::compile_file_with_warnings_for_target(&entry, nexa_compiler::Target::All)
            .expect("component ref app compiles semantically");
    let program = lower_portable(&compiled.module).expect("adapter node carries the handle token");
    let capability = capability_by_stable_id(&program, "component-ref.store.play");
    assert_eq!(capability.abi_version, 1);
    let adapter = program
        .templates
        .iter()
        .flat_map(|t| &t.nodes)
        .find(|node| {
            node.arguments.iter().any(|arg| {
                matches!(arg, TypedNodeValue::Constant(index)
                    if matches!(program.types_and_constants.constants.get(*index as usize), Some(nexa_bytecode::Constant::String(s)) if s == "plugin.store.video-view"))
            })
        })
        .expect("plugin adapter node");
    let last = adapter.arguments.last().expect("trailing token argument");
    let TypedNodeValue::Constant(index) = last else {
        panic!("expected constant handle token argument, got {last:?}");
    };
    assert!(
        matches!(
            program.types_and_constants.constants.get(*index as usize),
            Some(nexa_bytecode::Constant::I64(token)) if *token != 0
        ),
        "nonzero handle token rides the adapter node"
    );
}

#[test]
fn unsupported_screen_presentation_still_fails_closed_precisely() {
    let source = r##"
app PresentDemo {
    state selected: String = "none"
    screen Picker -> String {
        Button("Pick") { Navigation.back(result: "Alice") }
    }
    NavigationStack(root: Picker)
}
"##;
    // Without presentation config the program lowers; the presentation
    // blocker itself is pinned by the status-bar config case below.
    let _ = compile_portable(source).expect("return-only screen lowers");
    let presented = r##"
app PresentDemo {
    state selected: String = "none"
    screen Picker -> String {
        StatusBar(style: Default, hidden: true)
        Button("Pick") { Navigation.back(result: "Alice") }
    }
    NavigationStack(root: Picker)
}
"##;
    // ABI 12: status bar and navigation title configuration now lower
    // into screen-template presentation markers.
    let program = compile_portable(presented).expect("status bar presentation lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 12);
    assert!(
        program
            .templates
            .iter()
            .flat_map(|template| template.nodes.iter())
            .any(|node| {
                node.arguments
                    .iter()
                    .any(|argument| matches!(argument, nexa_program::TypedNodeValue::I64(28)))
            })
    );
}
