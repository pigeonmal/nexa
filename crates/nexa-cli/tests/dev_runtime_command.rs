use std::{collections::HashMap, fs, path::Path, process::Command};

fn temporary_project() -> nexa_testkit::VacantDir {
    // `nexa create` refuses to scaffold into a directory that already exists,
    // so the path has to be vacant. The name is still claimed, and the test
    // removes the project when it finishes.
    let root = nexa_testkit::VacantDir::new("nexa-dev-runtime-command");
    let output = Command::new(env!("CARGO_BIN_EXE_nexa"))
        .args(["create", "RuntimeSmoke", "--directory"])
        .arg(root.path())
        .output()
        .expect("run create");
    assert!(output.status.success(), "{output:?}");
    let config_path = root.path().join("nexa.config.nx");
    let config = fs::read_to_string(&config_path).expect("read scaffolded project config");
    assert!(config.contains("minSdk: 24"), "{config}");
    root
}

#[test]
fn created_project_supports_the_android_dev_runtime_minimum_sdk() {
    let root = temporary_project();
    let config = fs::read_to_string(root.path().join("nexa.config.nx"))
        .expect("read scaffolded project config");
    assert!(config.contains("minSdk: 24"), "{config}");
}

#[test]
fn dev_help_describes_debug_runtime_compile_mode() {
    let output = Command::new(env!("CARGO_BIN_EXE_nexa"))
        .args(["dev", "--help"])
        .output()
        .expect("run dev help");

    assert!(output.status.success(), "{output:?}");
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(help.contains("--compile-only"), "{help}");
    assert!(help.contains("--once"), "{help}");
    assert!(help.contains("--dry-run"), "{help}");
    assert!(help.contains("`r` hot reloads"), "{help}");
    assert!(help.contains("`Shift+R` hot restarts"), "{help}");
    assert!(help.contains("`b` rebuilds and relaunches"), "{help}");
    assert!(
        help.contains("`p` toggles live frame, CPU, memory, and allocation metrics"),
        "{help}"
    );
    assert!(
        help.contains("`t` toggles redacted runtime trace events"),
        "{help}"
    );
}

#[test]
fn dry_run_prints_platform_build_steps_without_generating_native_projects() {
    let root = temporary_project();
    let dev_output = root.path().join("preview-dev");
    let output = Command::new(env!("CARGO_BIN_EXE_nexa"))
        .args(["dev", "--all", "--dry-run", "--out"])
        .arg(&dev_output)
        .current_dir(&root)
        .output()
        .expect("run dev dry run");

    assert!(output.status.success(), "{output:?}");
    let plan = String::from_utf8_lossy(&output.stdout);
    assert!(plan.contains("Dry-run build plan"), "{plan}");
    assert!(plan.contains("iOS app with Xcode"), "{plan}");
    assert!(plan.contains("Android app with Gradle"), "{plan}");
    assert!(plan.contains("Watch `.nx` files"), "{plan}");
    assert!(
        !dev_output.exists(),
        "dry run generated {}",
        dev_output.display()
    );

    let release_output = root.path().join("preview-release");
    let output = Command::new(env!("CARGO_BIN_EXE_nexa"))
        .args(["release", "--android", "--dry-run", "--out"])
        .arg(&release_output)
        .current_dir(&root)
        .output()
        .expect("run unsigned release dry run");

    assert!(output.status.success(), "{output:?}");
    let plan = String::from_utf8_lossy(&output.stdout);
    assert!(plan.contains("signed Android AAB"), "{plan}");
    assert!(
        !release_output.exists(),
        "dry run generated {}",
        release_output.display()
    );
}

#[test]
fn build_help_documents_the_explicit_aot_and_ota_modes() {
    let output = Command::new(env!("CARGO_BIN_EXE_nexa"))
        .args(["build", "--help"])
        .output()
        .expect("run build help");

    assert!(output.status.success(), "{output:?}");
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(
        help.contains("nexa build --release --mode <aot|ota>"),
        "{help}"
    );
    assert!(help.contains("`aot` creates a pure native app"), "{help}");
    assert!(
        help.contains("OTA-enabled native host with an embedded portable baseline"),
        "{help}"
    );
    assert!(
        help.contains("creates signed portable update bundles"),
        "{help}"
    );
    assert!(help.contains("`nexa release`"), "{help}");
    assert!(!help.contains("--ipa"), "{help}");
    assert!(!help.contains("--aab"), "{help}");
}

#[test]
fn ios_dev_virtualized_lists_keep_specialized_row_views() {
    let runtime = include_str!("../../../runtime/ios/NexaDevRenderer.swift");
    let list_start = runtime
        .find("struct NexaDevFastList<")
        .expect("find the development fast list")
        - "@MainActor\n".len();
    let list_end = runtime
        .find("struct NexaDevNodeList: View")
        .expect("find the dynamic node renderer");
    let list_runtime = &runtime[list_start..list_end];

    assert!(list_runtime.contains("RowContent: View"));
    assert!(list_runtime.contains("StickyHeaderContent: View"));
    assert!(list_runtime.contains("SectionHeaderContent: View"));
    assert!(!list_runtime.contains("NexaDevPageSnapList"));
    assert!(list_runtime.contains("pageSnap: pageSnap"));
    assert!(list_runtime.contains("some RandomAccessCollection<NexaDevFastListRow>"));
    assert!(list_runtime.contains("(0..<max(0, count)).lazy.map"));
    assert!(runtime.contains("offsets.append(total)"));
    assert!(runtime.contains("return (counts: counts, offsets: offsets, total: total)"));
    assert!(!runtime.contains("sectionCounts.prefix(sectionIndex).reduce(0, +)"));
    assert!(!runtime.contains("let visibleRows = offsets.filter"));
    assert!(
        !list_runtime.contains("AnyView"),
        "virtualized list row and header paths should retain concrete view types"
    );
}

#[test]
fn android_dev_virtualized_grids_do_not_materialize_all_row_indices() {
    let runtime = include_str!("../../../runtime/android/NexaDevRenderer.kt");

    assert_eq!(
        runtime
            .matches("items(count = count, key = { itemIndex -> stableRowKey(itemIndex) })")
            .count()
            + runtime.matches("count = count,\n                                    key = { itemPosition ->\n                                        stableRowKey(itemPosition)").count(),
        3,
        "flat lists, masonry, and grids should use the count-based lazy API"
    );
    assert!(
        !runtime.contains("remember(count) { List(count) { it } }"),
        "grid and masonry rows should be described lazily by count, not a full index list"
    );
}

#[test]
fn android_dev_scroll_tracking_does_not_allocate_filtered_visible_rows() {
    let runtime = include_str!("../../../runtime/android/NexaDevRenderer.kt");
    let helper_start = runtime
        .find("private fun nexaDevLeadingVisibleDataItemIndex(")
        .expect("find visible-item scroll helper");
    let helper_end = runtime[helper_start..]
        .find("private fun nexaDevSharedMaterialIcon(")
        .map(|offset| helper_start + offset)
        .expect("find next scroll helper");
    let helper = &runtime[helper_start..helper_end];

    assert!(!helper.contains("visibleItems.filter"));
    assert!(helper.contains("return nexaLeadingVisibleDataItemIndex("));
    let shared_helper =
        include_str!("../../nexa-backend-kotlin/src/generator/components/list_observation.kt");
    assert!(!shared_helper.contains(".filter"));
    assert!(!shared_helper.contains("Int?"));
    assert!(shared_helper.contains("while (position < visibleItems.size)"));
    assert!(!runtime.contains("NexaDevScrollSnapshot"));
    assert!(!runtime.contains("visibleItemCount"));
    assert_eq!(runtime.matches("NexaDevObserveFastList(").count(), 5);
    assert!(runtime.contains("if (onPosition != null) {"));
    assert!(runtime.contains("if (onEndReached != null && count > 0) {"));
    assert!(!runtime.contains("isScrollInProgress to Triple("));
    assert!(!runtime.contains("listState.layoutInfo.viewportStartOffset"));
    assert!(!runtime.contains("listState.layoutInfo.viewportEndOffset"));
}

#[test]
fn dev_rejects_conflicting_once_and_compile_only_modes() {
    let root = temporary_project();
    let output = Command::new(env!("CARGO_BIN_EXE_nexa"))
        .args(["dev", "--once", "--compile-only"])
        .current_dir(&root)
        .output()
        .expect("run conflicting dev options");

    assert!(!output.status.success(), "conflicting modes should fail");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("choose only one"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn pagination_tasks_are_cancelled_with_their_dev_runtime_list() {
    let ios_actions = include_str!("../../../runtime/ios/NexaDevActions.swift");
    let ios_renderer = include_str!("../../../runtime/ios/NexaDevRenderer.swift");
    let ios_state = include_str!("../../../runtime/ios/NexaDevState.swift");
    assert!(ios_actions.contains("owner: actionLocals[nexaDevTaskOwnerLocal] as? String"));
    assert!(ios_actions.contains("func clearNativeTasks(owner: String)"));
    assert!(ios_actions.contains("func finishNativeTask(key: String, id: String)"));
    assert!(ios_actions.contains(
        "foregroundTasks[key] = NexaDevForegroundTask(id: taskID, task: task, owner: owner)"
    ));
    assert!(ios_renderer.contains("callbackLocals[nexaDevTaskOwnerLocal] = taskOwner"));
    assert!(ios_renderer.contains("store.clearNativeTasks(owner: taskOwner)"));
    assert!(ios_state.contains("var foregroundTasks: [String: NexaDevForegroundTask] = [:]"));
    assert!(!ios_state.contains("foregroundTaskOwners"));

    let android_actions = include_str!("../../../runtime/android/NexaDevActions.kt");
    let android_renderer = include_str!("../../../runtime/android/NexaDevRenderer.kt");
    let android_state = include_str!("../../../runtime/android/NexaDevState.kt");
    assert!(android_actions.contains("locals[NEXA_DEV_TASK_OWNER_LOCAL] as? String"));
    assert!(android_actions.contains("clearNativeTasksOwnedBy(owner: String)"));
    assert!(android_actions.contains("store.finishNativeTask(key, taskId)"));
    assert!(android_renderer.contains("taskOwnedLocals[NEXA_DEV_TASK_OWNER_LOCAL] = it"));
    assert!(android_renderer.contains("store.clearNativeTasksOwnedBy(listTaskOwner)"));
    assert!(
        android_state
            .contains("foregroundTasks = ConcurrentHashMap<String, NexaDevForegroundTask>()")
    );
    assert!(!android_state.contains("foregroundTaskOwners"));
}

#[test]
fn dev_runtime_removes_completed_task_records_without_removing_replacements() {
    let ios_actions = include_str!("../../../runtime/ios/NexaDevActions.swift");
    assert!(ios_actions.contains("guard foregroundTasks[key]?.id == id else { return }"));
    assert!(ios_actions.contains("await self.finishNativeTask(key: key, id: taskID)"));

    let android_actions = include_str!("../../../runtime/android/NexaDevActions.kt");
    assert!(android_actions.contains("if (task.id == id) foregroundTasks.remove(key, task)"));
    assert!(android_actions.contains("finally {"));
}

#[test]
fn android_dev_navigation_keeps_root_route_stable_across_recomposition() {
    let navigation = include_str!("../../../runtime/android/NexaDevNavigation.kt");

    assert!(navigation.contains("remember(stackIdentity, rootScreenName, store.navigationEpoch)"));
    assert!(navigation.contains(
        "val (rootEntryId, route) = remember(stackIdentity, rootScreenName, store.navigationEpoch) {"
    ));
    assert!(navigation.contains("entryId to encodedRoute"));
    assert!(navigation.contains("val rootRouteData = route.removePrefix(\"nexa/\")"));
    assert!(
        !navigation.contains("store.decodeScreenRoute(route)"),
        "root identity must come from the same value encoded into the start route"
    );
    assert!(navigation.contains("entryId == rootEntryId"));
    assert!(
        !navigation.contains("navController.previousBackStackEntry == null"),
        "root identity must not depend on the active back stack during transitions"
    );
    assert!(navigation.contains("entryId = \"root_${java.util.UUID.randomUUID()}\""));
    assert!(navigation.contains(
        "val id = entryId ?: (\"entry_\" + java.util.UUID.randomUUID().toString().take(8))"
    ));
}

#[test]
fn dev_runtime_reserves_safe_area_endpoints_for_navigation_hosts() {
    let ios_renderer = include_str!("../../../runtime/ios/NexaDevRenderer.swift");
    assert!(ios_renderer.contains(
        "let accommodatesEndpoint = isUniqueOwner || (scrollOwner as? String) == \"RouteHost\""
    ));

    let android_renderer = include_str!("../../../runtime/android/NexaDevRenderer.kt");
    assert!(
        android_renderer
            .contains("(owner is JSONObject && owner.has(\"Unique\")) || owner == \"RouteHost\"")
    );
}

#[test]
fn ios_dev_single_root_preserves_native_text_alignment() {
    let runtime = include_str!("../../../runtime/ios/NexaDevRuntime.swift");
    let renderer = include_str!("../../../runtime/ios/NexaDevRenderer.swift");

    assert!(runtime.contains("let rootNodes = runtime.module?[\"body\"] as? [Any] ?? []"));
    assert!(runtime.contains("NexaDevNodeList(\n                    nodes: rootNodes,"));
    assert!(
        !runtime.contains("NexaColumnPrimitive(alignment: .center, textAlignment: .center"),
        "the DevRuntime host must not force centered text alignment on native root components"
    );

    let screen_start = renderer
        .find("private struct NexaDevScreenContentView: View {")
        .expect("find the DevRuntime screen renderer");
    let screen_end = renderer[screen_start..]
        .find("\n    private struct ")
        .map(|offset| screen_start + offset)
        .expect("find the end of the DevRuntime screen renderer");
    let screen_renderer = &renderer[screen_start..screen_end];
    assert!(screen_renderer.contains("NexaDevNodeList("));
    assert!(
        !screen_renderer.contains("textAlignment: .center"),
        "a screen with one native root component must inherit that component's text alignment"
    );

    assert!(
        renderer.contains(
            "NexaColumnPrimitive(alignment: .center, textAlignment: .center, spacing: 0) {"
        )
    );
}

const IOS_DEV_RUNTIME_MODULES: &[&str] = &[
    "NexaDevValueCodec.swift",
    "NexaDevSchema.swift",
    "NexaDevProtocol.swift",
    "NexaDevState.swift",
    "NexaDevClasses.swift",
    "NexaDevActions.swift",
    "NexaDevNavigation.swift",
    "NexaDevNativeApis.swift",
    "NexaDevOverlay.swift",
    "NexaDevRenderer.swift",
    "NexaDevRuntime.swift",
];

const ANDROID_DEV_RUNTIME_MODULES: &[&str] = &[
    "NexaDevValueCodec.kt",
    "NexaDevSchema.kt",
    "NexaDevProtocol.kt",
    "NexaDevPatch.kt",
    "NexaDevState.kt",
    "NexaDevActions.kt",
    "NexaDevNavigation.kt",
    "NexaDevNativeApis.kt",
    "NexaDevOverlay.kt",
    "NexaDevRenderer.kt",
    "NexaDevRuntime.kt",
];

fn read_ios_dev_runtime(output: &Path) -> String {
    let base = output.join("ios/RuntimeSmoke");
    IOS_DEV_RUNTIME_MODULES
        .iter()
        .map(|name| {
            let path = base.join(name);
            fs::read_to_string(&path).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn read_android_dev_runtime(output: &Path) -> String {
    let base = output.join("android/app/src/main/java/dev/nexa/runtimesmoke");
    ANDROID_DEV_RUNTIME_MODULES
        .iter()
        .map(|name| {
            let path = base.join(name);
            fs::read_to_string(&path).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn verify_pure_aot_output(path: &Path) -> std::process::Output {
    let verifier =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/verify-release-artifacts.py");
    Command::new("python3")
        .arg(verifier)
        .arg(path)
        .output()
        .expect("run pure AOT artifact verifier")
}

#[test]
fn aot_cli_dependency_graph_excludes_execution_and_update_runtimes() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cli_graph = Command::new("cargo")
        .args([
            "tree",
            "--manifest-path",
            workspace
                .join("Cargo.toml")
                .to_str()
                .expect("workspace path UTF-8"),
            "-p",
            "nexa-cli",
            "--edges",
            "normal",
            "--prefix",
            "none",
        ])
        .output()
        .expect("inspect AOT CLI dependency graph");
    assert!(
        cli_graph.status.success(),
        "{}",
        String::from_utf8_lossy(&cli_graph.stderr)
    );
    let cli_graph = String::from_utf8_lossy(&cli_graph.stdout);
    for excluded in ["nexa-vm", "nexa-runtime-ffi"] {
        assert!(
            !cli_graph
                .lines()
                .any(|line| line.starts_with(&format!("{excluded} "))),
            "pure AOT CLI dependency graph unexpectedly includes {excluded}:\n{cli_graph}"
        );
    }

    let ffi_features = Command::new("cargo")
        .args([
            "tree",
            "--manifest-path",
            workspace
                .join("Cargo.toml")
                .to_str()
                .expect("workspace path UTF-8"),
            "-p",
            "nexa-runtime-ffi",
            "-e",
            "features",
        ])
        .output()
        .expect("inspect runtime FFI default features");
    assert!(
        ffi_features.status.success(),
        "{}",
        String::from_utf8_lossy(&ffi_features.stderr)
    );
    let ffi_features = String::from_utf8_lossy(&ffi_features.stdout);
    assert!(
        !ffi_features.contains("feature \"ota-store\""),
        "runtime FFI defaults unexpectedly enable OTA storage:\n{ffi_features}"
    );
}

#[test]
fn development_runtime_is_debug_only_and_removed_by_aot_regeneration() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    let output = root.join("build");

    nexa_cli::generate_project(&entry, "all", &output, "RuntimeSmoke").expect("generate AOT hosts");
    for platform in [output.join("ios"), output.join("android")] {
        let audit = verify_pure_aot_output(&platform);
        assert!(
            audit.status.success(),
            "pure AOT output audit failed for {}: {}{}",
            platform.display(),
            String::from_utf8_lossy(&audit.stdout),
            String::from_utf8_lossy(&audit.stderr),
        );
    }
    let android_dev_source =
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/NexaDevRuntime.kt");
    fs::write(&android_dev_source, "").expect("write empty DevRuntime source probe");
    assert!(
        !verify_pure_aot_output(&output.join("android"))
            .status
            .success(),
        "an empty DevRuntime source file must fail the AOT gate by its package path"
    );
    fs::remove_file(android_dev_source).expect("remove empty DevRuntime source probe");

    let android_portable_package =
        output.join("android/app/src/main/java/dev/nexa/runtime/portable/FutureEngine.kt");
    fs::create_dir_all(
        android_portable_package
            .parent()
            .expect("portable package parent"),
    )
    .expect("create portable runtime package probe");
    fs::write(&android_portable_package, "").expect("write empty portable runtime probe");
    let rejected = verify_pure_aot_output(&output.join("android"));
    assert!(
        !rejected.status.success(),
        "unknown or empty sources under the portable runtime package must fail the AOT gate"
    );
    fs::remove_dir_all(
        android_portable_package
            .parent()
            .expect("portable package parent"),
    )
    .expect("remove portable runtime package probe");

    let packaged_portable_runtime = output.join("ios/RuntimeSmoke/PortableRuntimePackageProbe.ipa");
    let archived_runtime = Command::new("python3")
        .arg("-c")
        .arg(
            "import sys, zipfile\nwith zipfile.ZipFile(sys.argv[1], 'w') as archive:\n archive.writestr('Payload/RuntimeSmoke.app/Frameworks/FutureEngine', b'dev/nexa/runtime/portable/FutureEngine')",
        )
        .arg(&packaged_portable_runtime)
        .output()
        .expect("create packaged portable runtime probe");
    assert!(archived_runtime.status.success(), "{archived_runtime:?}");
    assert!(
        !verify_pure_aot_output(&packaged_portable_runtime)
            .status
            .success(),
        "portable runtime package markers in a release archive must fail the AOT gate"
    );

    let android_runtime_library =
        output.join("android/app/src/main/jniLibs/arm64-v8a/libnexa_runtime_ffi.so");
    fs::create_dir_all(
        android_runtime_library
            .parent()
            .expect("runtime library parent"),
    )
    .expect("create runtime library directory");
    fs::write(&android_runtime_library, "").expect("write empty VM library probe");
    assert!(
        !verify_pure_aot_output(&output.join("android"))
            .status
            .success(),
        "an empty Rust runtime library must fail the AOT gate by its package path"
    );
    fs::remove_file(android_runtime_library).expect("remove empty VM library probe");

    let portable_probe = output.join("ios/RuntimeSmoke/NexaPortableRuntime.swift");
    fs::write(&portable_probe, "nexa_runtime_load_program_v1")
        .expect("write portable runtime probe");
    let rejected = verify_pure_aot_output(&output.join("ios"));
    assert!(
        !rejected.status.success(),
        "portable FFI must fail the AOT gate"
    );
    fs::remove_file(portable_probe).expect("remove portable runtime probe");
    let type_erasure_probe = output.join("ios/RuntimeSmoke/AnyViewProbe.swift");
    fs::write(&type_erasure_probe, "let erased = AnyView(EmptyView())")
        .expect("write Swift type erasure probe");
    let rejected = verify_pure_aot_output(&output.join("ios"));
    assert!(
        !rejected.status.success(),
        "SwiftUI type erasure must fail the AOT gate"
    );
    fs::remove_file(type_erasure_probe).expect("remove Swift type erasure probe");

    let package_probe = output.join("ios/RuntimeSmoke/PortableRuntimeProbe.ipa");
    let archived_probe = Command::new("python3")
        .arg("-c")
        .arg(
            "import sys, zipfile\nwith zipfile.ZipFile(sys.argv[1], 'w') as archive:\n archive.writestr('Payload/RuntimeSmoke.app/Resources/App.nxb', b'NXB\\0')",
        )
        .arg(&package_probe)
        .output()
        .expect("create zipped AOT artifact probe");
    assert!(archived_probe.status.success(), "{archived_probe:?}");
    let rejected = verify_pure_aot_output(&package_probe);
    assert!(
        !rejected.status.success(),
        "a portable program inside a zipped release package must fail the AOT gate"
    );

    let empty_bundle_probe = output.join("ios/RuntimeSmoke/EmptyPortableBundle.ipa");
    let archived_empty_bundle = Command::new("python3")
        .arg("-c")
        .arg(
            "import sys, zipfile\nwith zipfile.ZipFile(sys.argv[1], 'w') as archive:\n archive.writestr('Payload/RuntimeSmoke.app/Resources/Empty.nxota', b'')\n archive.writestr('Payload/RuntimeSmoke.app/Resources/Empty.nxb', b'')",
        )
        .arg(&empty_bundle_probe)
        .output()
        .expect("create empty update bundle probe");
    assert!(
        archived_empty_bundle.status.success(),
        "{archived_empty_bundle:?}"
    );
    assert!(
        !verify_pure_aot_output(&empty_bundle_probe).status.success(),
        "an empty OTA asset must fail the AOT gate based on its package path"
    );

    let allowed_text_probe = output.join("ios/RuntimeSmoke/AllowedAppText.aab");
    let archived_text = Command::new("python3")
        .arg("-c")
        .arg(
            "import sys, zipfile\nwith zipfile.ZipFile(sys.argv[1], 'w') as archive:\n archive.writestr('base/assets/labels.txt', 'AnyView')",
        )
        .arg(&allowed_text_probe)
        .output()
        .expect("create allowed app text probe");
    assert!(archived_text.status.success(), "{archived_text:?}");
    assert!(
        verify_pure_aot_output(&allowed_text_probe).status.success(),
        "ordinary app text must not be mistaken for bundled SwiftUI type erasure"
    );

    let allowed_swift_text = root.join("allowed-swift-text");
    fs::create_dir_all(&allowed_swift_text).expect("create allowed Swift source directory");
    fs::write(
        allowed_swift_text.join("App.swift"),
        "let title = \"AnyView\"",
    )
    .expect("write app text containing AnyView");
    assert!(
        verify_pure_aot_output(&allowed_swift_text).status.success(),
        "the AnyView word in an app string literal must not be treated as SwiftUI type erasure"
    );

    let ios_app = output.join("ios/RuntimeSmoke/RuntimeSmokeApp.swift");
    let ios_plugin_bridge = output.join("ios/RuntimeSmoke/NexaDevPluginBridge.swift");
    let android_root =
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/MainActivity.kt");
    let android_plugin_bridge =
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/NexaDevPluginBridge.kt");
    assert!(ios_app.is_file());
    assert!(
        !fs::read_to_string(&ios_app)
            .expect("read AOT iOS app entry")
            .contains("NexaDevRuntime")
    );
    for file in IOS_DEV_RUNTIME_MODULES {
        assert!(
            !output.join("ios/RuntimeSmoke").join(file).exists(),
            "AOT build should not have {file}"
        );
    }
    for file in ANDROID_DEV_RUNTIME_MODULES {
        assert!(
            !output
                .join("android/app/src/main/java/dev/nexa/runtimesmoke")
                .join(file)
                .exists(),
            "AOT build should not have {file}"
        );
    }

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate dev hosts");
    for file in IOS_DEV_RUNTIME_MODULES {
        assert!(
            output.join("ios/RuntimeSmoke").join(file).is_file(),
            "Dev build should produce {file}"
        );
    }
    for file in ANDROID_DEV_RUNTIME_MODULES {
        assert!(
            output
                .join("android/app/src/main/java/dev/nexa/runtimesmoke")
                .join(file)
                .is_file(),
            "Dev build should produce {file}"
        );
    }
    assert!(
        fs::read_to_string(&ios_app)
            .expect("read iOS app entry")
            .contains("NexaPortableDevRuntimeRoot")
    );
    assert!(
        fs::read_to_string(&android_root)
            .expect("read Android activity")
            .contains("NexaPortableDevRuntimeRoot")
    );
    let android_runtime = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/NexaDevRuntime.kt"),
    )
    .expect("read Android DevRuntime");
    assert!(android_runtime.contains("AndroidViewModel(application)"));
    assert!(android_runtime.contains("ViewModelProvider(viewModelStoreOwner)"));
    assert!(android_runtime.contains("override fun onCleared()"));
    assert!(android_runtime.contains("store.dispose()"));
    let android_gradle = fs::read_to_string(output.join("android/app/build.gradle.kts"))
        .expect("read Android Gradle dependencies");
    assert!(android_gradle.contains("androidx.lifecycle:lifecycle-viewmodel-ktx:2.11.0"));
    assert!(
        ios_plugin_bridge.is_file(),
        "Dev build should generate its iOS plugin bridge"
    );
    assert!(
        android_plugin_bridge.is_file(),
        "Dev build should generate its Android plugin bridge"
    );

    nexa_cli::generate_project(&entry, "all", &output, "RuntimeSmoke")
        .expect("regenerate AOT hosts");
    for file in IOS_DEV_RUNTIME_MODULES {
        assert!(
            !output.join("ios/RuntimeSmoke").join(file).exists(),
            "Regenerated AOT build should remove {file}"
        );
    }
    for file in ANDROID_DEV_RUNTIME_MODULES {
        assert!(
            !output
                .join("android/app/src/main/java/dev/nexa/runtimesmoke")
                .join(file)
                .exists(),
            "Regenerated AOT build should remove {file}"
        );
    }
    assert!(
        !fs::read_to_string(ios_app)
            .expect("read regenerated iOS app entry")
            .contains("NexaDevRuntime")
    );
    assert!(
        !ios_plugin_bridge.exists(),
        "AOT regeneration should remove the iOS Dev plugin bridge"
    );
    assert!(
        !android_plugin_bridge.exists(),
        "AOT regeneration should remove the Android Dev plugin bridge"
    );
}

#[test]
fn development_runtime_generates_typed_bridges_for_declared_plugin_services() {
    let project = nexa_testkit::TestProject::new("nexa-dev-plugin-bridge");
    let plugin = nexa_testkit::example_path("plugins/fast-math");
    let plugin_path = plugin
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    project.write(
        "nexa.config.nx",
        format!(
            "config {{ android {{ minSdk: 24 }} dependencies {{ FastMath {{ id: \"dev.nexa.fast-math\", path: \"{plugin_path}\" }} }} permissions {{}} }}\n"
        ),
    );
    project.write(
        "App.nx",
        "plugin \"dev.nexa.fast-math\" as FastMath\napp PluginBridge { state result: Int64 = 0 state sum: Int32 = 0  onAppear async { result = await FastMath.heavyCalculation(7) } Button(\"Compute\") { sum = FastMath.add(10, 20) }  }\n",
    );

    let entry = project.path().join("App.nx");
    let output = project.path().join("build");
    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "PluginBridge",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate Dev hosts with a local service plugin");

    let ios_bridge = fs::read_to_string(output.join("ios/PluginBridge/NexaDevPluginBridge.swift"))
        .expect("read generated Swift service bridge");
    let android_bridge = fs::read_to_string(
        output.join("android/app/src/main/java/com/nexa/pluginbridge/NexaDevPluginBridge.kt"),
    )
    .expect("read generated Kotlin service bridge");
    let ios_native_apis =
        fs::read_to_string(output.join("ios/PluginBridge/NexaDevNativeApis.swift"))
            .expect("read iOS native API adapter");
    let android_native_apis = fs::read_to_string(
        output.join("android/app/src/main/java/com/nexa/pluginbridge/NexaDevNativeApis.kt"),
    )
    .expect("read Android native API adapter");
    assert!(ios_bridge.contains("FastMathPlugin.shared.add(nexaArg0, nexaArg1)"));
    assert!(ios_bridge.contains("await FastMathPlugin.shared.heavyCalculation(nexaArg0)"));
    assert!(android_bridge.contains("FastMathPlugin.instance.add(nexaArg0, nexaArg1)"));
    assert!(android_bridge.contains("FastMathPlugin.instance.heavyCalculation(nexaArg0)"));
    assert!(ios_native_apis.contains("NexaDevPluginBridge.invokeSync"));
    assert!(android_native_apis.contains("NexaDevPluginBridge.invokeSync"));
}

#[test]
fn optional_generic_compound_values_generate_aot_and_dev_codecs() {
    let project = nexa_testkit::TestProject::new("nexa-dev-optional-generic-codec");
    project.write(
        "plugins/codec-probe/native.nxid",
        "service CodecProbe {\n    fn store<T>(value: T) -> Bool\n    fn load<T>(key: String) -> T?\n}\n",
    );
    project.write(
        "plugins/codec-probe/plugin.config.nx",
        "plugin { schema: 2 id: \"dev.nexa.codec-probe\" version: \"0.1.0\" sources { native: \"native.nxid\" } ios { sources: [\"ios/CodecProbeImpl.swift\"] } android { sources: [\"android/src/main/kotlin/dev/nexa/codeprobe/CodecProbeImpl.kt\"] } }\n",
    );
    project.write(
        "plugins/codec-probe/ios/CodecProbeImpl.swift",
        "import Foundation\n",
    );
    project.write(
        "plugins/codec-probe/android/src/main/kotlin/dev/nexa/codeprobe/CodecProbeImpl.kt",
        "package dev.nexa.codeprobe\n",
    );
    let plugin_path = project
        .path()
        .join("plugins/codec-probe")
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    project.write(
        "nexa.config.nx",
        format!(
            "config {{ android {{ minSdk: 24 }} dependencies {{ CodecProbe {{ id: \"dev.nexa.codec-probe\", path: \"{plugin_path}\" }} }} permissions {{}} }}\n"
        ),
    );
    project.write(
        "App.nx",
        "plugin \"dev.nexa.codec-probe\" as CodecProbe\napp OptionalCodec { enum CodecError { Missing } state maybe: String? = null state values: Array<String?> = [\"one\", null] state outcome: Result<String?, CodecError> = Ok(if true { \"present\" } else { null })  Button(\"Save\") { CodecProbe.store<String?>(maybe)\n values = CodecProbe.load<Array<String?>>(\"values\") ?? []\n CodecProbe.store<Result<String?, CodecError>>(outcome)\n CodecProbe.load<Result<String?, CodecError>>(\"outcome\") }  }\n",
    );

    let entry = project.path().join("App.nx");
    let output = project.path().join("build");
    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "OptionalCodec",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate both Dev hosts for a nullable generic plugin argument");

    let aot_output = project.path().join("aot");
    nexa_cli::generate_project(&entry, "all", &aot_output, "OptionalCodec")
        .expect("generate matching Swift and Compose AOT hosts");

    let swift = nexa_testkit::TestProject::collect_sources_in(
        &aot_output.join("ios/OptionalCodec"),
        "swift",
    )
    .into_iter()
    .map(|path| fs::read_to_string(path).expect("read generated Swift source"))
    .collect::<Vec<_>>()
    .join("\n");
    let kotlin = nexa_testkit::TestProject::collect_sources_in(
        &aot_output.join("android/app/src/main/java"),
        "kt",
    )
    .into_iter()
    .map(|path| fs::read_to_string(path).expect("read generated Kotlin source"))
    .collect::<Vec<_>>()
    .join("\n");
    let swift_bridge =
        fs::read_to_string(output.join("ios/OptionalCodec/NexaDevPluginBridge.swift"))
            .expect("read generated Swift Dev plugin bridge");
    let kotlin_bridge_path = nexa_testkit::TestProject::collect_sources_in(
        &output.join("android/app/src/main/java"),
        "kt",
    )
    .into_iter()
    .find(|path| {
        path.file_name()
            .is_some_and(|name| name == "NexaDevPluginBridge.kt")
    })
    .expect("find generated Kotlin Dev plugin bridge");
    let kotlin_bridge =
        fs::read_to_string(kotlin_bridge_path).expect("read generated Kotlin Dev plugin bridge");

    assert!(swift.contains("func nexaWriteoptional_string(_ value: String?"));
    assert!(swift.contains("nexaWriteoptional_string(item, into: writer)"));
    assert!(swift.contains("func nexaReadoptional_string(_ reader: NexaValueReader) -> String??"));
    assert!(
        swift.contains(
            "func nexaReadarray_optional_string(_ reader: NexaValueReader) -> [String?]?"
        )
    );
    assert!(kotlin.contains("fun nexaWriteoptional_string(value: String?"));
    assert!(kotlin.contains("nexaWriteoptional_string(item, writer)"));
    assert!(kotlin.contains("dev.nexa.core.NexaValueReadResult<String?>"));
    assert!(
        nexa_codegen::value::kotlin_runtime_source()
            .contains("public sealed class NexaValueReadResult<out T>")
    );
    assert!(kotlin.contains(
        "fun nexaReadarray_optional_string(reader: dev.nexa.core.NexaValueReader): List<String?>?"
    ));
    assert!(kotlin.contains("val payload = nexaDecoded_payload.value as String?"));
    assert!(kotlin.contains("return dev.nexa.core.NexaResult.Success(payload)"));
    assert!(
        swift.contains("guard let payload = nexaReadoptional_string(reader) else { return nil }")
    );
    assert!(swift.contains("return .success(payload)"));
    assert!(swift_bridge.contains("NexaDevValueCodec.write(nexaItem0, type: nexaCodec0"));
    assert!(kotlin_bridge.contains("NexaDevValueCodec.write(nexaItem0, nexaCodec0"));
    assert!(kotlin_bridge.contains(
        "NexaDevValueCodec.readResult<Any?>(NexaDevValueCodec.read(nexaCodec0, nexaReader0, enumCases))"
    ));
    let kotlin_dev_codec = nexa_testkit::TestProject::collect_sources_in(
        &output.join("android/app/src/main/java"),
        "kt",
    )
    .into_iter()
    .find(|path| {
        path.file_name()
            .is_some_and(|name| name == "NexaDevValueCodec.kt")
    })
    .expect("find generated Kotlin Dev value codec");
    let kotlin_dev_codec =
        fs::read_to_string(kotlin_dev_codec).expect("read Kotlin Dev value codec");
    assert!(
        kotlin_dev_codec.contains(
            "fun <Value> readResult(raw: Any?): dev.nexa.core.NexaValueReadResult<Value>"
        )
    );
    assert!(kotlin_dev_codec.contains("JSONObject.NULL -> null"));
}

#[test]
fn development_runtime_generates_video_plugin_class_event_and_component_bridges() {
    std::thread::Builder::new()
        .name("development_runtime_video_plugin_bridges".to_owned())
        .stack_size(4 * 1024 * 1024)
        .spawn(development_runtime_generates_video_plugin_class_event_and_component_bridges_inner)
        .expect("video-plugin bridge test thread should start")
        .join()
        .expect("video-plugin bridge generation should not overflow the test runner stack");
}

fn development_runtime_generates_video_plugin_class_event_and_component_bridges_inner() {
    let project = nexa_testkit::TestProject::new("nexa-dev-video-plugin-bridge");
    let entry = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../plugins/video-player/tests/demo/app/App.nx");
    let output = project.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "VideoPlayerDemo",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate Dev hosts with the configured native video plugin");

    let ios_bridge =
        fs::read_to_string(output.join("ios/VideoPlayerDemo/NexaDevPluginBridge.swift"))
            .expect("read generated Swift plugin bridge");
    let android_bridge_path = nexa_testkit::TestProject::collect_sources_in(
        &output.join("android/app/src/main/java"),
        "kt",
    )
    .into_iter()
    .find(|path| {
        path.file_name()
            .is_some_and(|name| name == "NexaDevPluginBridge.kt")
    })
    .expect("generated Kotlin plugin bridge path");
    let android_bridge =
        fs::read_to_string(android_bridge_path).expect("read generated Kotlin plugin bridge");

    for marker in [
        "VideoPlayer()",
        "nexaReceiver.prepare(nexaArg0)",
        "nexaReceiver.volume = nexaValue",
        "static func subscribeInstanceEvent",
        "nexaReceiver.onEnded =",
        "case (\"VideoPlayer\", \"VideoView\")",
        "VideoView(player: nexaArg_player, controls: nexaArg_controls",
    ] {
        assert!(
            ios_bridge.contains(marker),
            "Swift Dev bridge is missing {marker}"
        );
    }
    for marker in [
        "VideoPlayer()",
        "nexaReceiver.prepare(nexaArg0)",
        "receiver.volume = nexaValue",
        "fun subscribeInstanceEvent",
        "receiver.onEnded =",
        "\"VideoPlayer.VideoView\" ->",
        "VideoView(player = nexaArg_player, controls = nexaArg_controls",
    ] {
        assert!(
            android_bridge.contains(marker),
            "Kotlin Dev bridge is missing {marker}"
        );
    }
    assert!(!ios_bridge.contains("events[\"onTapped\"]"));
    assert!(!android_bridge.contains("events[\"onTapped\"]"));
}

#[test]
fn hot_reload_can_add_a_module_and_use_a_preconfigured_plugin_after_host_build() {
    let project = nexa_testkit::TestProject::new("nexa-dev-new-fast-math-module");
    let plugin = nexa_testkit::example_path("plugins/fast-math")
        .canonicalize()
        .expect("resolve installed FastMath package");
    let plugin_path = plugin
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    project.write(
        "nexa.config.nx",
        format!(
            "config {{ android {{ minSdk: 24 }} dependencies {{ FastMath {{ id: \"dev.nexa.fast-math\", path: \"{plugin_path}\" }} }} permissions {{}} }}\n"
        ),
    );
    project.write(
        "App.nx",
        "app PluginBridge {  Text(\"Before plugin use\")  }\n",
    );

    let entry = project.path().join("App.nx");
    let output = project.path().join("build");
    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "PluginBridge",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("build Dev host before the app uses its installed FastMath plugin");

    let ios_bridge_path = output.join("ios/PluginBridge/NexaDevPluginBridge.swift");
    let android_bridge_path =
        output.join("android/app/src/main/java/com/nexa/pluginbridge/NexaDevPluginBridge.kt");
    let ios_bridge = fs::read_to_string(&ios_bridge_path).expect("read prebuilt Swift bridge");
    let android_bridge =
        fs::read_to_string(&android_bridge_path).expect("read prebuilt Kotlin bridge");
    assert!(
        ios_bridge.contains("FastMathPlugin.shared.add(nexaArg0, nexaArg1)"),
        "prebuilt iOS bridge lacks FastMath.add"
    );
    assert!(
        android_bridge.contains("FastMathPlugin.instance.add(nexaArg0, nexaArg1)"),
        "prebuilt Android bridge lacks FastMath.add"
    );

    let roots = HashMap::from([("dev.nexa.fast-math".to_owned(), plugin)]);
    let mut compiler = nexa_compiler::IncrementalProjectCompiler::default();
    compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &[nexa_compiler::Target::Swift, nexa_compiler::Target::Kotlin],
            &roots,
        )
        .expect("compile initial app before adding its FastMath component");
    assert_eq!(compiler.last_compile_stats().parsed_source_files, 1);

    project.write(
        "AddedMath.nx",
        "component AddedMath() { state sum: Int32 = 0  Button(\"Compute\") { sum = FastMath.add(10, 20) }  }\n",
    );
    project.write(
        "App.nx",
        "plugin \"dev.nexa.fast-math\" as FastMath\nimport \"AddedMath.nx\"\napp PluginBridge {  AddedMath()  }\n",
    );

    compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &[nexa_compiler::Target::Swift, nexa_compiler::Target::Kotlin],
            &roots,
        )
        .expect("compile app after adding and importing its FastMath component");
    assert_eq!(compiler.last_compile_stats().parsed_source_files, 2);
    assert_eq!(compiler.last_compile_stats().reused_source_files, 0);
    let compilations = compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &[nexa_compiler::Target::Swift, nexa_compiler::Target::Kotlin],
            &roots,
        )
        .expect("recompile unchanged imported plugin component");
    assert_eq!(compiler.last_compile_stats().parsed_source_files, 0);
    assert_eq!(compiler.last_compile_stats().reused_source_files, 2);

    for compilation in compilations {
        let dev_module = nexa_dev_ir::lower(&compilation.module, "new-plugin-module");
        let json = serde_json::to_string(&dev_module).expect("serialize reloaded Dev IR");
        for marker in ["NativeCall", "AddedMath", "FastMath", "add"] {
            assert!(json.contains(marker), "reloaded Dev IR lacks {marker}");
        }
    }

    assert_eq!(
        fs::read_to_string(&ios_bridge_path).expect("read retained Swift bridge"),
        ios_bridge,
        "hot reload must use the bridge already linked into the host"
    );
    assert_eq!(
        fs::read_to_string(&android_bridge_path).expect("read retained Kotlin bridge"),
        android_bridge,
        "hot reload must use the bridge already linked into the host"
    );
}

#[test]
fn hot_reload_can_add_preconfigured_plugin_classes_events_properties_and_components() {
    let project = nexa_testkit::TestProject::new("nexa-dev-new-video-plugin-module");
    let plugin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../plugins/video-player")
        .canonicalize()
        .expect("resolve installed video-player package");
    let plugin_path = plugin
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    project.write(
        "nexa.config.nx",
        format!(
        "config {{ android {{ minSdk: 24 }} dependencies {{ VideoPlayer {{ id: \"dev.nexa.video-player\", path: \"{plugin_path}\" }} }} permissions {{}} }}\n"
        ),
    );
    project.write(
        "App.nx",
        "app VideoPluginBridge {  Text(\"Before plugin use\")  }\n",
    );

    let entry = project.path().join("App.nx");
    let output = project.path().join("build");
    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "VideoPluginBridge",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("build Dev host before the app imports its configured native plugin");

    let ios_bridge_path = output.join("ios/VideoPluginBridge/NexaDevPluginBridge.swift");
    let android_bridge_path = nexa_testkit::TestProject::collect_sources_in(
        &output.join("android/app/src/main/java"),
        "kt",
    )
    .into_iter()
    .find(|path| {
        path.file_name()
            .is_some_and(|name| name == "NexaDevPluginBridge.kt")
    })
    .expect("find generated Kotlin Dev plugin bridge");
    let ios_bridge = fs::read_to_string(&ios_bridge_path).expect("read prebuilt Swift bridge");
    let android_bridge =
        fs::read_to_string(&android_bridge_path).expect("read prebuilt Kotlin bridge");
    for marker in [
        "receiver as? any VideoPlayerSpec",
        "nexaReceiver.play()",
        "nexaReceiver.seek(nexaArg0)",
        "return (true, VideoPlayer())",
        "property == \"volume\"",
        "property == \"onEnded\"",
        "case (\"VideoPlayer\", \"VideoView\"):",
    ] {
        assert!(
            ios_bridge.contains(marker),
            "prebuilt iOS bridge lacks {marker}"
        );
    }
    for marker in [
        "receiver is VideoPlayer",
        "nexaReceiver.play()",
        "nexaReceiver.seek(nexaArg0)",
        "true to VideoPlayer()",
        "property == \"volume\"",
        "property == \"onEnded\"",
        "\"VideoPlayer.VideoView\" ->",
    ] {
        assert!(
            android_bridge.contains(marker),
            "prebuilt Android bridge lacks {marker}"
        );
    }

    let roots = HashMap::from([("dev.nexa.video-player".to_owned(), plugin)]);
    let mut compiler = nexa_compiler::IncrementalProjectCompiler::default();
    compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &[nexa_compiler::Target::Swift, nexa_compiler::Target::Kotlin],
            &roots,
        )
        .expect("compile initial app before importing the plugin");

    project.write(
        "AddedPlayer.nx",
        "plugin \"dev.nexa.video-player\" as VideoPlayer\ncomponent AddedPlayer(player: VideoPlayer.VideoPlayer) {  Pressable() { VideoPlayer.VideoView(player: player) { Text(\"Loaded\") } }.onTap { player.volume = 0.5 }  }\n",
    );
    project.write(
        "App.nx",
        "import \"AddedPlayer.nx\"\napp VideoPluginBridge { let player = VideoPlayer() state ended = false  onAppear { player.ended { ended = true } } AddedPlayer(player: player) Button(\"Play\") { player.play() } if ended { Text(\"Ended\") }  }\n",
    );

    let compilations = compiler
        .compile_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &[nexa_compiler::Target::Swift, nexa_compiler::Target::Kotlin],
            &roots,
        )
        .expect("compile the new module with plugin class, property, event, and component uses");
    assert_eq!(compiler.last_compile_stats().parsed_source_files, 2);
    for compilation in compilations {
        let dev_module = nexa_dev_ir::lower(&compilation.module, "new-video-plugin-module");
        let json = serde_json::to_string(&dev_module).expect("serialize reloaded Dev IR");
        for marker in [
            "NativeCall",
            "NativeComponentCall",
            "NativePropertyAssign",
            "NativeEventSubscribe",
        ] {
            assert!(json.contains(marker), "reloaded Dev IR lacks {marker}");
        }
    }

    assert_eq!(
        fs::read_to_string(&ios_bridge_path).expect("read retained Swift bridge"),
        ios_bridge,
        "hot reload must use the bridge already linked into the host"
    );
    assert_eq!(
        fs::read_to_string(&android_bridge_path).expect("read retained Kotlin bridge"),
        android_bridge,
        "hot reload must use the bridge already linked into the host"
    );
}

#[test]
fn android_cronet_config_selects_provider_and_cache_for_dev_and_aot_hosts() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/dev_network_fetch.nx"),
        &entry,
    )
    .expect("write network app source");
    fs::write(
        root.join("nexa.config.nx"),
        r#"config { android { minSdk: 24, applicationId: "dev.nexa.runtimesmoke", cronet { provider: "embedded", diskCacheSizeMb: 32 } } }"#,
    )
    .expect("write Android Cronet config");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "android",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate embedded Cronet Dev host");

    let source_directory = output.join("android/app/src/main/java/dev/nexa/runtimesmoke");
    let activity = fs::read_to_string(source_directory.join("MainActivity.kt"))
        .expect("read embedded Cronet Dev activity");
    assert!(!activity.contains("CronetProviderInstaller"));
    let gradle = fs::read_to_string(output.join("android/app/build.gradle.kts"))
        .expect("read embedded Cronet Dev dependencies");
    assert!(gradle.contains("org.chromium.net:cronet-embedded:143.7445.0"));
    assert!(!gradle.contains("com.google.android.gms:play-services-cronet"));
    let cronet_config = fs::read_to_string(source_directory.join("NexaCronetConfig.kt"))
        .expect("read generated Cronet Dev config");
    assert!(cronet_config.contains("DISK_CACHE_SIZE_BYTES: Long = 32L * 1024L * 1024L"));
    let native_library =
        fs::read_to_string(source_directory.join("NexaGenerated_native_library.kt"))
            .expect("read generated Cronet Dev adapter");
    assert!(native_library.contains("NexaCronetConfig.DISK_CACHE_SIZE_BYTES"));
    assert!(native_library.contains("CronetEngine.Builder.HTTP_CACHE_DISABLED"));

    nexa_cli::generate_project(&entry, "android", &output, "RuntimeSmoke")
        .expect("generate embedded Cronet AOT host");
    let aot_gradle = fs::read_to_string(output.join("android/app/build.gradle.kts"))
        .expect("read embedded Cronet AOT dependencies");
    assert!(aot_gradle.contains("org.chromium.net:cronet-embedded:143.7445.0"));
    assert!(!aot_gradle.contains("com.google.android.gms:play-services-cronet"));
    let aot_config = fs::read_to_string(source_directory.join("NexaCronetConfig.kt"))
        .expect("read generated Cronet AOT config");
    assert!(aot_config.contains("DISK_CACHE_SIZE_BYTES: Long = 32L * 1024L * 1024L"));
}

#[test]
fn android_aot_generation_removes_unused_dev_cronet_adapter() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::write(&entry, "app RuntimeSmoke {  Text(\"AOT\")  }").expect("write simple app source");
    let output = root.join("build");
    let source_directory = output.join("android/app/src/main/java/dev/nexa/runtimesmoke");

    nexa_cli::generate_dev_project(
        &entry,
        "android",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate DevRuntime host with its network adapter");
    assert!(source_directory.join("NexaCronetConfig.kt").exists());

    nexa_cli::generate_project(&entry, "android", &output, "RuntimeSmoke")
        .expect("generate network-free AOT host");

    assert!(
        !source_directory.join("NexaCronetConfig.kt").exists(),
        "AOT generation should remove the unused DevRuntime Cronet adapter"
    );
}

#[test]
fn aot_plugin_hosts_include_value_runtime_when_unused_generic_methods_exist() {
    let project = nexa_testkit::TestProject::new("nexa-aot-plugin-value-runtime");
    project.write(
        "plugins/codec-probe/native.nxid",
        "service CodecProbe {\n    fn echo<T>(value: T) -> T\n    fn ready() -> Bool\n}\n",
    );
    project.write(
        "plugins/codec-probe/plugin.config.nx",
        "plugin { schema: 2 id: \"dev.nexa.codec-probe\" version: \"0.1.0\" sources { native: \"native.nxid\" } android { sources: [\"android/src/main/kotlin/**/*.kt\"] } }\n",
    );
    project.write(
        "plugins/codec-probe/android/src/main/kotlin/dev/nexa/codeprobe/CodecProbeImpl.kt",
        "package dev.nexa.codeprobe\n",
    );
    let plugin_path = project
        .path()
        .join("plugins/codec-probe")
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    project.write(
        "nexa.config.nx",
        format!(
            "config {{ dependencies {{ CodecProbe {{ id: \"dev.nexa.codec-probe\", path: \"{plugin_path}\" }} }} permissions {{}} }}\n"
        ),
    );
    project.write(
        "App.nx",
        "plugin \"dev.nexa.codec-probe\" as CodecProbe\napp CodecRuntimeSmoke { state ready: Bool = false  onAppear { ready = CodecProbe.ready() } Text(\"ready\")  }\n",
    );

    let entry = project.path().join("App.nx");
    let output = project.path().join("build");
    nexa_cli::generate_project(&entry, "all", &output, "CodecRuntimeSmoke")
        .expect("generate AOT hosts with a generic plugin method");

    let ios_types =
        fs::read_to_string(output.join("ios/CodecRuntimeSmoke/NexaGenerated_types.swift"))
            .expect("read generated Swift type unit");
    assert!(ios_types.contains("public final class NexaValueWriter"));
    assert!(ios_types.contains("public final class NexaValueReader"));
    assert!(
        output
            .join("android/app/src/main/java/dev/nexa/core/NexaValue.kt")
            .is_file(),
        "AOT Android plugin hosts need the codec runtime even before a generic method is called"
    );
}

#[test]
fn development_remote_images_use_the_release_coil_and_cronet_pipeline() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate Android dev host");

    let kotlin = read_android_dev_runtime(&output);
    assert!(kotlin.contains("NexaRemoteImagePrimitive("));
    assert!(!kotlin.contains("URL(url).openConnection()"));
    assert!(kotlin.contains("NexaFile.readText(stringOption(\"path\"))"));
    assert!(kotlin.contains("NexaFile.read(stringOption(\"path\"))"));
    assert!(kotlin.contains("NexaFile.write(contents, stringOption(\"path\"))"));
    assert!(kotlin.contains("NexaPath.temporary(context)"));
    assert!(kotlin.contains("invokeNativeSync("));
    assert!(kotlin.contains("NexaPermissions.status(context, permission).name"));
    assert!(kotlin.contains("val currentContext = LocalContext.current"));
    assert!(kotlin.contains("NexaRuntime.bind(currentContext)"));
    assert!(kotlin.contains("NexaRuntime.bindPermissionLauncher(permissionLauncher)"));

    let activity = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/MainActivity.kt"),
    )
    .expect("read Android activity edge-to-edge layout");
    assert!(activity.contains("enableEdgeToEdge()"));
    assert!(activity.contains("Box(modifier = Modifier.fillMaxSize())"));
    assert!(!activity.contains("WindowInsets.safeDrawing"));

    let kotlin_primitives =
        fs::read_to_string(output.join(
            "android/app/src/main/java/dev/nexa/runtimesmoke/NexaGenerated_image_primitives.kt",
        ))
        .expect("read generated Android image primitives");
    assert!(kotlin_primitives.contains("internal fun NexaRemoteImagePrimitive("));
    assert!(kotlin_primitives.contains("coil3.compose.AsyncImage("));
    assert!(kotlin_primitives.contains("imageLoader = nexaImageLoader()"));

    let generated_android =
        fs::read_to_string(output.join(
            "android/app/src/main/java/dev/nexa/runtimesmoke/NexaGenerated_native_library.kt",
        ))
        .expect("read generated Android dev APIs");
    assert!(generated_android.contains("public object NexaNetwork"));
    assert!(generated_android.contains("object NexaCronetRuntime"));
    assert!(generated_android.contains(".setStoragePath(cacheDirectory.absolutePath)"));
    assert!(generated_android.contains("public object NexaPath"));
    assert!(generated_android.contains("public object NexaFile"));
    assert!(generated_android.contains("public suspend fun readText(path: String)"));
    assert!(generated_android.contains("public suspend fun read(path: String): ByteArray"));
    assert!(
        generated_android
            .contains("public suspend fun write(data: ByteArray, path: String): Boolean")
    );
    let generated_android_permissions = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/NexaGenerated_permissions.kt"),
    )
    .expect("read generated Android permission APIs");
    assert!(generated_android_permissions.contains("public enum class NexaPermission"));
    assert!(generated_android_permissions.contains("public object NexaPermissions"));

    let generated_ios =
        fs::read_to_string(output.join("ios/RuntimeSmoke/NexaGenerated_native_library.swift"))
            .expect("read generated iOS dev APIs");
    assert!(generated_ios.contains("public enum NexaNetwork"));
    assert!(generated_ios.contains("enum NexaURLSessionSupport"));
    assert!(generated_ios.contains("public enum NexaPath"));
    assert!(generated_ios.contains("public enum NexaFile"));
    assert!(
        generated_ios
            .contains("public static func readText(_ path: String) async throws -> String")
    );
    assert!(generated_ios.contains("public static func read(_ path: String) async throws -> Data"));
    assert!(
        generated_ios.contains(
            "public static func write(_ data: Data, to path: String) async throws -> Bool"
        )
    );
    let swift_runtime = read_ios_dev_runtime(&output);
    assert!(swift_runtime.contains("try await NexaFile.readText(stringOption(\"path\"))"));
    assert!(
        swift_runtime
            .contains("try await NexaFile.read(stringOption(\"path\")).base64EncodedString()")
    );
    assert!(swift_runtime.contains("try await NexaFile.write(data, to: stringOption(\"path\"))"));
    assert!(swift_runtime.contains("func invokeNativeSync("));
    assert!(swift_runtime.contains("NexaPermissions.status(permission)"));
    let generated_ios_permissions =
        fs::read_to_string(output.join("ios/RuntimeSmoke/NexaGenerated_permissions.swift"))
            .expect("read generated iOS permission APIs");
    assert!(generated_ios_permissions.contains("public enum NexaPermission"));
    assert!(generated_ios_permissions.contains("public enum NexaPermissions"));

    let activity = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/MainActivity.kt"),
    )
    .expect("read Android dev activity");
    assert!(activity.contains("CronetProviderInstaller.installProvider(this)"));
    assert!(
        activity.contains("Play Services Cronet provider is unavailable; network calls may fail")
    );
    assert!(activity.contains(
        "colorScheme = if (isSystemInDarkTheme()) darkColorScheme(primary = Color(0xFF0A84FF)"
    ));
    assert!(activity.contains("else lightColorScheme(primary = Color(0xFF007AFF)"));
    assert!(activity.contains("NexaPortableDevRuntimeRoot(serverURL = "));
    assert!(activity.contains("devIRFallback = { reason ->"));
    // The Kotlin parameter is spelled `devIrFormatVersion`; the generated
    // call must match it exactly or the dev host fails to compile.
    assert!(activity.contains("devIrFormatVersion = NexaDevSchema.DEV_IR_FORMAT_VERSION"));
    assert!(
        output
            .join("android/app/src/main/res/values/nexa_theme.xml")
            .is_file()
    );
    assert!(
        output
            .join("android/app/src/main/res/values-night/nexa_theme.xml")
            .is_file()
    );
    let light_theme =
        fs::read_to_string(output.join("android/app/src/main/res/values/nexa_theme.xml"))
            .expect("read generated Android day theme");
    assert!(light_theme.contains("@android:style/Theme.Material.Light.NoActionBar"));
    assert!(light_theme.contains("<item name=\"android:windowLightStatusBar\">true</item>"));
    let night_theme =
        fs::read_to_string(output.join("android/app/src/main/res/values-night/nexa_theme.xml"))
            .expect("read generated Android night theme");
    assert!(night_theme.contains("@android:style/Theme.Material.NoActionBar"));
    assert!(night_theme.contains("<item name=\"android:windowLightStatusBar\">false</item>"));
    assert!(!activity.contains("Network provider unavailable"));

    let gradle = fs::read_to_string(output.join("android/app/build.gradle.kts"))
        .expect("read Android dev dependencies");
    assert!(gradle.contains("io.coil-kt.coil3:coil-compose"));
    assert!(gradle.contains("io.coil-kt.coil3:coil-network-core"));
    assert!(gradle.contains("com.google.android.gms:play-services-cronet"));
    assert!(!gradle.contains("org.chromium.net:cronet-embedded"));
    let cronet_config = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/NexaCronetConfig.kt"),
    )
    .expect("read Android Cronet host configuration");
    assert!(cronet_config.contains("DISK_CACHE_SIZE_BYTES: Long = 64L * 1024L * 1024L"));

    nexa_cli::generate_project(&entry, "all", &output, "RuntimeSmoke")
        .expect("regenerate the AOT host");
    let release_gradle = fs::read_to_string(output.join("android/app/build.gradle.kts"))
        .expect("read regenerated AOT dependencies");
    assert!(!release_gradle.contains("io.coil-kt.coil3:coil-compose"));
    assert!(!release_gradle.contains("com.google.android.gms:play-services-cronet"));
    assert!(!release_gradle.contains("org.chromium.net:cronet-embedded"));
    assert!(
        !output
            .join("android/app/src/main/java/dev/nexa/runtimesmoke/NexaGenerated_native_library.kt")
            .exists()
    );
    assert!(
        !output
            .join("ios/RuntimeSmoke/NexaGenerated_native_library.swift")
            .exists()
    );
}

#[test]
fn development_async_network_calls_use_release_native_adapters() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/dev_network_fetch.nx"),
        &entry,
    )
    .expect("write async network smoke app");
    let output = root.join("build");

    for target in [nexa_compiler::Target::Swift, nexa_compiler::Target::Kotlin] {
        nexa_compiler::compile_file_for_target(&entry, target)
            .expect("async network smoke app should compile");
    }

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate cross-platform network dev hosts");

    let swift = read_ios_dev_runtime(&output);
    assert!(swift.contains("case NexaDevExprKind.nativeCall:"));
    assert!(swift.contains("NexaNetwork.fetch("));
    assert!(swift.contains("tagged[NexaDevActionKind.tryCatch] as? [String: Any]"));
    let generated_swift =
        fs::read_to_string(output.join("ios/RuntimeSmoke/NexaGenerated_native_library.swift"))
            .expect("read generated Swift networking adapter");
    assert!(generated_swift.contains("public enum NexaNetwork"));
    assert!(generated_swift.contains("cachePolicy: String = \"Default\""));
    assert!(generated_swift.contains(".returnCacheDataDontLoad"));
    let generated_swift_types =
        fs::read_to_string(output.join("ios/RuntimeSmoke/NexaGenerated_types.swift"))
            .expect("read generated Swift type declarations");
    assert!(!generated_swift_types.contains("NexaHttpHeader"));
    assert!(generated_swift.contains("let headers: [(String, String)]"));
    assert!(!generated_swift.contains("NexaHttpHeader"));
    assert!(swift.contains("options[\"headers\"] as? [String: String] ?? [:]"));
    assert!(swift.contains(
        "options[\"cachePolicy\"] as? String ?? (name == \"download\" ? \"Reload\" : \"Default\")"
    ));
    assert!(swift.contains("[\"cachePolicy\", request[\"cache_policy\"] ?? NSNull()]"));
    assert!(
        swift.contains("name == \"getHeader\" || name == \"getHeaders\" || name == \"getCookie\"")
    );
    assert!(swift.contains(
        "private func nexaDevResponseHeaderValue(_ response: Any, name: String) -> String?"
    ));
    assert!(swift.contains("nexaDevResponseHeaderValue(response, name: headerName) ?? NSNull()"));
    assert!(swift.contains(
        "nexaDevCookieHeader(nexaDevResponseHeaderValues(response, name: \"Set-Cookie\"))"
    ));
    assert!(swift.contains("maxSplits: 1, omittingEmptySubsequences: false"));
    assert!(swift.contains("pair.firstIndex(of: \"=\")"));
    assert!(swift.contains("pair[pair.index(after: equals)...]"));
    assert!(swift.contains(".joined(separator: \"; \")"));
    assert!(
        swift.contains("\"headers\": response.headers.map { [\"name\": $0.0, \"value\": $0.1] }")
    );

    let kotlin = read_android_dev_runtime(&output);
    assert!(kotlin.contains("NexaDevExprKind.NATIVE_CALL -> invokeNativeAsync"));
    assert!(kotlin.contains("NexaNetwork.fetch("));
    assert!(kotlin.contains("action.optJSONObject(NexaDevActionKind.TRY_CATCH)"));
    assert!(kotlin.contains(
        "internal fun NexaDevStateStore.nativeCall(namespace: String, name: String, arguments: JSONArray): JSONObject =\n    JSONObject()\n        .put(\"namespace\", namespace)\n        .put(\"name\", name)\n        .put(\"arguments\", arguments)"
    ));
    assert!(
        !kotlin.contains("internal fun NexaDevStateStore.nativeCall(namespace: String, name: String, arguments: JSONArray): JSONObject =\n    JSONObject().put(\"NativeCall\"")
    );
    let generated_kotlin =
        fs::read_to_string(output.join(
            "android/app/src/main/java/dev/nexa/runtimesmoke/NexaGenerated_native_library.kt",
        ))
        .expect("read generated Kotlin networking adapter");
    assert!(generated_kotlin.contains("public object NexaNetwork"));
    assert!(generated_kotlin.contains("cachePolicy: String = \"Default\""));
    assert!(generated_kotlin.contains("only-if-cached, max-stale"));
    let generated_kotlin_types = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/NexaGenerated_types.kt"),
    )
    .expect("read generated Kotlin type declarations");
    assert!(!generated_kotlin_types.contains("NexaHttpHeader"));
    assert!(generated_kotlin.contains("internal val headers: List<Pair<String, String>>"));
    assert!(!generated_kotlin.contains("NexaHttpHeader"));
    assert!(kotlin.contains("val headers = nexaDevStringMap(options[\"headers\"])"));
    assert!(kotlin.contains("val cachePolicy = options[\"cachePolicy\"] as? String"));
    assert!(kotlin.contains("?: if (name == \"download\") \"Reload\" else \"Default\""));
    assert!(kotlin.contains("argument(\"cachePolicy\", request.opt(\"cache_policy\"))"));
    assert!(
        kotlin.contains("name == \"getHeader\" || name == \"getHeaders\" || name == \"getCookie\"")
    );
    assert!(
        kotlin.contains(
            "private fun nexaDevResponseHeaderValue(response: Any?, name: String): String?"
        )
    );
    assert!(kotlin.contains("nexaDevResponseHeaderValue(response, headerName) ?: JSONObject.NULL"));
    assert!(
        kotlin
            .contains("nexaDevCookieHeader(nexaDevResponseHeaderValues(response, \"Set-Cookie\"))")
    );
    assert!(kotlin.contains("substringBefore(';').trim()"));
    assert!(kotlin.contains("pair.indexOf('=')"));
    assert!(kotlin.contains("pair.substring(equals + 1).trim()"));
    assert!(kotlin.contains("joinToString(\"; \")"));
    assert!(kotlin.contains(
        "\"headers\" to response.headers.map { mapOf(\"name\" to it.first, \"value\" to it.second) }"
    ));
    let android_screen = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/NexaGenerated.kt"),
    )
    .expect("read generated Android screen");
    assert!(android_screen.contains("import androidx.compose.ui.platform.LocalContext"));
}

#[test]
fn development_runtime_handles_locale_currency_formatting_on_both_platforms() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::write(
        &entry,
        r#"app CurrencyFormatting {
            state price: String = Number.formatCurrency(amount: 1234.5, currencyCode: "EUR")
             Text(price)
        }
        "#,
    )
    .expect("write currency formatting app source");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate both Dev hosts");

    let ios = read_ios_dev_runtime(&output);
    assert!(ios.contains("nexaDevFormatCurrency"));
    assert!(ios.contains("private func invokeSharedNative("));
    assert!(ios.contains("case \"Number\" where name == \"formatCurrency\":"));
    let android = read_android_dev_runtime(&output);
    assert!(android.contains("nexaDevFormatCurrency"));
    assert!(android.contains("private fun NexaDevStateStore.invokeSharedNative("));
    assert!(android.contains("\"Number\" -> if (name == \"formatCurrency\")"));
}

#[test]
fn core_crypto_helpers_are_ready_for_hot_reload_on_both_platforms() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::write(&entry, "app CryptoHotReload {  Text(\"ready\")  }\n")
        .expect("write app without crypto calls");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "CryptoHotReload",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate Dev hosts before Crypto is used by app source");

    let ios_crypto =
        fs::read_to_string(output.join("ios/CryptoHotReload/NexaGenerated_crypto.swift"))
            .expect("Dev host should include crypto helpers for future hot reloads");
    assert!(ios_crypto.contains("func nexaCryptoSha256"));
    assert!(ios_crypto.contains("func nexaCryptoHmacSha256"));
    assert!(ios_crypto.contains("func nexaCryptoRandomBytes"));
    let ios_runtime =
        fs::read_to_string(output.join("ios/CryptoHotReload/NexaDevNativeApis.swift"))
            .expect("read iOS native API dispatcher");
    assert!(ios_runtime.contains("case \"Crypto\":"));
    assert!(ios_runtime.contains("case \"sha256\": return .handled(nexaCryptoSha256"));
    assert!(ios_runtime.contains("case \"randomBytes\":"));
    assert!(ios_runtime.contains("nexaCryptoRandomBytes(Int32(numberOption(\"count\")))"));

    let android_crypto = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/NexaGenerated_crypto.kt"),
    )
    .expect("Android Dev host should include crypto helpers for future hot reloads");
    assert!(android_crypto.contains("internal fun nexaCryptoSha256"));
    assert!(android_crypto.contains("internal fun nexaCryptoHmacSha256"));
    assert!(android_crypto.contains("internal fun nexaCryptoRandomBytes"));
    let android_runtime = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/NexaDevNativeApis.kt"),
    )
    .expect("read Android native API dispatcher");
    assert!(android_runtime.contains("\"Crypto\" ->"));
    assert!(
        android_runtime
            .contains("\"sha256\" -> NexaDevSharedNativeResult.Handled(nexaCryptoSha256")
    );
    assert!(android_runtime.contains("\"randomBytes\" -> NexaDevSharedNativeResult.Handled("));
    assert!(android_runtime.contains("nexaCryptoRandomBytes(numberOption(\"count\").toInt())"));
}

#[test]
fn core_json_codecs_are_ready_for_hot_reload_on_both_platforms() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::write(&entry, "app JsonHotReload {  Text(\"ready\")  }\n")
        .expect("write app without JSON calls");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "JsonHotReload",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate Dev hosts before Json is used by app source");

    let ios_codecs = fs::read_to_string(output.join("ios/JsonHotReload/NexaDevValueCodec.swift"))
        .expect("Dev host should contain JSON codecs for later hot reloads");
    assert!(ios_codecs.contains("static func parseJSON("));
    assert!(ios_codecs.contains("private static func decodeJSON("));
    let ios_native = fs::read_to_string(output.join("ios/JsonHotReload/NexaDevNativeApis.swift"))
        .expect("read iOS native API dispatcher");
    assert!(ios_native.contains("NexaDevValueCodec.parseJSON("));
    assert!(ios_native.contains("NexaDevValueCodec.stringifyJSON("));

    let android_package = output.join("android/app/src/main/java/dev/nexa/runtimesmoke");
    let android_codecs = fs::read_to_string(android_package.join("NexaDevValueCodec.kt"))
        .expect("Dev host should contain JSON codecs for later hot reloads");
    assert!(android_codecs.contains("fun parseJson("));
    assert!(android_codecs.contains("private fun readJson("));
    let android_native = fs::read_to_string(android_package.join("NexaDevNativeApis.kt"))
        .expect("read Android native API dispatcher");
    assert!(android_native.contains("NexaDevValueCodec.parseJson("));
    assert!(android_native.contains("NexaDevValueCodec.stringifyJson("));
}

#[test]
fn native_clipboard_calls_are_ready_for_hot_reload_on_both_platforms() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::write(&entry, "app ClipboardHotReload {  Text(\"ready\")  }\n")
        .expect("write app without clipboard calls");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate Dev hosts before Clipboard is used by app source");

    let ios = read_ios_dev_runtime(&output);
    assert!(ios.contains("case \"Clipboard\":"));
    assert!(ios.contains("case \"setText\":"));
    assert!(ios.contains("UIPasteboard.general.hasStrings"));

    let android = read_android_dev_runtime(&output);
    assert!(android.contains("\"Clipboard\" -> {"));
    assert!(android.contains("\"setText\" ->"));
    assert!(android.contains("primaryClipDescription"));
}

#[test]
fn native_haptics_calls_are_ready_for_hot_reload_on_both_platforms() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::write(&entry, "app HapticsHotReload {  Text(\"ready\")  }\n")
        .expect("write app without haptics calls");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate Dev hosts before Haptics is used by app source");

    let ios = read_ios_dev_runtime(&output);
    assert!(ios.contains("private func nexaDevPerformHaptics"));
    assert!(ios.contains("case \"Haptics\":"));
    assert!(ios.contains("UIImpactFeedbackGenerator(style: style).impactOccurred()"));
    assert!(ios.contains("UISelectionFeedbackGenerator().selectionChanged()"));
    assert!(ios.contains("private func nexaDevLockOrientation"));
    assert!(ios.contains("case \"Screen\" where name == \"lockOrientation\":"));

    let android = read_android_dev_runtime(&output);
    assert!(android.contains("private fun nexaDevPerformHaptics"));
    assert!(android.contains("\"Haptics\" -> {"));
    assert!(android.contains("NexaRuntimeCore.performHapticFeedback(constant)"));
    assert!(android.contains("\"Screen\" -> if (name == \"lockOrientation\")"));
    let core_runtime = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/core/NexaRuntimeCore.kt"),
    )
    .expect("Android Dev host should include its haptics runtime helper");
    assert!(core_runtime.contains("performHapticFeedback(feedbackConstant: Int)"));
    assert!(core_runtime.contains("lockOrientation(mode: String)"));
}

#[test]
fn screen_orientation_calls_are_ready_for_hot_reload_on_both_platforms() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::write(&entry, "app OrientationHotReload {  Text(\"ready\")  }\n")
        .expect("write app without orientation calls");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate Dev hosts before Screen is used by app source");

    let ios = read_ios_dev_runtime(&output);
    assert!(ios.contains("private func nexaDevLockOrientation"));
    assert!(ios.contains("case \"Screen\" where name == \"lockOrientation\":"));
    assert!(ios.contains("requestGeometryUpdate(.iOS(interfaceOrientations: mask))"));

    let android = read_android_dev_runtime(&output);
    assert!(android.contains("\"Screen\" -> if (name == \"lockOrientation\")"));
    let core_runtime = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/core/NexaRuntimeCore.kt"),
    )
    .expect("Android Dev host should include its orientation runtime helper");
    assert!(core_runtime.contains("lockOrientation(mode: String)"));
    assert!(core_runtime.contains("SCREEN_ORIENTATION_FULL_USER"));
}

#[test]
fn native_storage_calls_are_ready_for_hot_reload_on_both_platforms() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::write(&entry, "app StorageHotReload {  Text(\"ready\")  }\n")
        .expect("write app without storage calls");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate Dev hosts before Storage is used by app source");

    let ios = read_ios_dev_runtime(&output);
    assert!(ios.contains("case \"Storage\":"));
    assert!(ios.contains("return .handled(nexaDevStorageMethod("));
    assert!(ios.contains("codecs: codecs"));
    assert!(ios.contains("enumCases: enumCases"));
    assert_eq!(ios.matches("private func nexaDevStorageMethod").count(), 1);
    assert!(ios.contains("case \"getFloat64\":"));
    assert!(ios.contains("case \"setInt64\":"));
    assert!(ios.contains("NexaDevValueCodec.parseJSON(raw, type: codec, enumCases: enumCases)"));
    assert!(ios.contains("NexaDevValueCodec.stringifyJSON(options[\"value\"], type: codec"));
    let ios_storage =
        fs::read_to_string(output.join("ios/RuntimeSmoke/NexaGenerated_storage.swift"))
            .expect("iOS Dev host should preload the storage helper");
    assert!(ios_storage.contains("enum NexaStorage"));
    assert!(ios_storage.contains("static func getBool(_ key: String) -> Bool?"));
    assert!(ios_storage.contains("static func getInt64(_ key: String) -> Int64?"));
    assert!(ios_storage.contains("static func getFloat64(_ key: String) -> Double?"));
    assert!(ios_storage.contains("removeOtherTypes(for: key, keeping: \"int64\")"));
    assert!(
        ios.contains("NexaSecureStorage.get(stringOption(\"key\"), options[\"scope\"] as? String)")
    );
    assert!(ios.contains("try await NexaSecureStorage.clear(options[\"scope\"] as? String)"));

    let android = read_android_dev_runtime(&output);
    assert!(android.contains("\"Storage\" -> NexaDevSharedNativeResult.Handled("));
    assert!(android.contains("nexaDevStorageMethod(context, name, options, codecs, enumCases)"));
    assert_eq!(
        android.matches("private fun nexaDevStorageMethod(").count(),
        1
    );
    assert!(android.contains("\"getFloat64\" ->"));
    assert!(android.contains("\"setInt64\" ->"));
    assert!(android.contains("NexaDevValueCodec.parseJson(raw, codec, enumCases)[\"Ok\"]"));
    assert!(android.contains("NexaDevValueCodec.stringifyJson(options[\"value\"], codec"));
    let android_storage = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/NexaGenerated_storage.kt"),
    )
    .expect("Android Dev host should preload the storage helper");
    assert!(android_storage.contains("internal object NexaStorage"));
    assert!(android_storage.contains("fun getBool(context: Context, key: String): Boolean?"));
    assert!(android_storage.contains("fun getInt64(context: Context, key: String): Long?"));
    assert!(android_storage.contains("fun getFloat64(context: Context, key: String): Double?"));
    assert!(android_storage.contains("removeOtherTypes(editor, key, keeping = \"int64\")"));
    assert!(android.contains(
        "NexaSecureStorage.get(context, stringOption(\"key\"), options[\"scope\"] as? String)"
    ));
    assert!(android.contains("NexaSecureStorage.clear(context, options[\"scope\"] as? String)"));
}

#[test]
fn network_status_calls_are_ready_for_hot_reload_on_both_platforms() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::write(&entry, "app NetworkStatusHotReload {  Text(\"ready\")  }\n")
        .expect("write app without network status calls");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate Dev hosts before Network.isOnline is used by app source");

    let ios = read_ios_dev_runtime(&output);
    assert!(ios.contains("final class NexaDevNetworkPathStatus"));
    assert!(ios.contains("case \"Network\" where name == \"isOnline\":"));
    assert!(ios.contains("NWPathMonitor()"));
    assert!(ios.contains("NetworkStatusSubscribe"));
    assert!(ios.contains("setStatusHandler(id: id)"));

    let android = read_android_dev_runtime(&output);
    assert!(android.contains("\"Network\" -> if (name == \"isOnline\")"));
    assert!(android.contains("android.net.ConnectivityManager"));
    assert!(android.contains("NET_CAPABILITY_INTERNET"));
    assert!(android.contains("NetworkStatusSubscribe"));
    assert!(android.contains("NexaDevNetworkStatus.subscribe(context, id)"));
    assert!(android.contains("NexaDevNetworkStatus.clear(it.id)"));
}

#[test]
fn development_module_preserves_app_lifecycle_callbacks_for_the_native_runtime() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/dev_lifecycle.nx");
    let module = nexa_compiler::compile_file_for_target(&fixture, nexa_compiler::Target::Kotlin)
        .expect("compile lifecycle fixture");
    assert!(module.on_appear.is_some());
    assert!(module.on_disappear.is_none());
    assert!(module.on_active.is_some());
    assert!(module.on_inactive.is_some());
    assert!(module.on_background.is_some());

    let payload = serde_json::to_value(nexa_dev_ir::lower(&module, "lifecycle-test"))
        .expect("serialize lifecycle dev module");
    let module = &payload["module"];
    for callback in ["on_appear", "on_active", "on_inactive", "on_background"] {
        assert_eq!(
            module[callback].as_array().map(Vec::len),
            Some(1),
            "serialized dev module should carry {callback} actions"
        );
    }
    let detail = module["screens"]
        .as_array()
        .expect("serialized screens")
        .iter()
        .find(|screen| screen["name"] == "Detail")
        .expect("Detail screen");
    for callback in ["on_appear", "on_disappear"] {
        assert_eq!(
            detail[callback].as_array().map(Vec::len),
            Some(1),
            "serialized Detail screen should carry {callback} actions"
        );
    }
}

#[test]
fn development_navigation_host_keeps_platform_navigation_state_outside_the_tree() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::write(
        &entry,
        include_str!("../../../examples/navigation.nx").replace("NavigationDemo", "RuntimeSmoke"),
    )
    .expect("write navigation app source");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate navigation dev hosts");

    let swift = read_ios_dev_runtime(&output);
    assert!(swift.contains("let path = Binding("));
    assert!(swift.contains("NavigationStack(path: path)"));
    assert!(swift.contains("store.setNavigationPath(updatedPath, for: stackIdentity)"));
    assert!(swift.contains("revisionObserver(for: \"navigation/\\(stackIdentity)\")"));
    assert!(swift.contains(".onChange(of: store.navigationPath(for: stackIdentity))"));
    assert!(
        swift.contains(
            "renderScreen(screen, route.values, scope, route.entryId, route.navigatorId)"
        )
    );
    assert!(swift.contains("screen/\\(name)"));

    let kotlin = read_android_dev_runtime(&output);
    assert!(kotlin.contains("rememberNavController()"));
    assert!(kotlin.contains("NavHost("));
    assert!(kotlin.contains("navController = navController"));
    assert!(kotlin.contains("modifier = modifier.fillMaxSize()"));
    assert!(kotlin.contains("navigationEpoch"));
    assert!(!kotlin.contains("BackHandler("));
    assert!(!kotlin.contains("slideIntoContainer("));
    assert!(!kotlin.contains("slideOutOfContainer("));
    assert!(
        fs::read_to_string(output.join("android/app/build.gradle.kts"))
            .expect("read Android navigation dependencies")
            .contains("androidx.navigation:navigation-compose")
    );
    assert!(
        fs::read_to_string(output.join("android/app/src/main/AndroidManifest.xml"))
            .expect("read Android manifest")
            .contains("android:enableOnBackInvokedCallback=\"true\"")
    );
}

#[test]
fn development_runtime_uses_mount_focus_and_text_input_component_refs() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::write(&entry, include_str!("fixtures/dev_focus.nx")).expect("write focus smoke app");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate text input dev hosts");

    let swift = read_ios_dev_runtime(&output);
    assert!(swift.contains("let initialFocus = store.evaluate(fields[\"focused\"], locals: locals, scope: scope) as? Bool ?? nexaDevEffectiveBoolDefault(tag, argument: \"focused\") ?? false"));
    assert!(swift.contains("componentRef: componentRef"));
    assert!(!swift.contains("focusBinding"));
    assert!(swift.contains("store.hotRestart(module: module)"));
    assert!(swift.contains("func hotRestart(module: [String: Any])"));
    assert!(swift.contains("minLines: nexaDevWireInt(fields[\"min_lines\"])"));
    assert!(swift.contains("maxLines: nexaDevWireInt(fields[\"max_lines\"])"));

    let kotlin = read_android_dev_runtime(&output);
    assert!(kotlin.contains("val initialFocus = store.evaluatePresented(fields.opt(\"focused\"), locals, scope) as? Boolean ?: nexaDevEffectiveBoolDefault(NexaDevNodeTag.TEXT_INPUT, \"focused\") ?: false"));
    assert!(kotlin.contains("componentRef = componentRef"));
    assert!(!kotlin.contains("focusedState"));
    assert!(!kotlin.contains("nativeFocus?.value"));
    let kotlin_primitives = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/NexaGenerated_types.kt"),
    )
    .expect("read shared input primitives");
    assert!(kotlin_primitives.contains("remember { initialFocus }"));
    assert!(
        kotlin_primitives
            .contains("if (inputHasFocus.value) focusManager.clearFocus(force = true)")
    );
    assert!(kotlin.contains("store.hotRestart()"));
    assert!(kotlin.contains("fun hotRestart()"));
    assert!(kotlin.contains("val minLines = fields.optInt(\"min_lines\", 1)"));
    assert!(kotlin.contains("MaterialTheme.typography.titleMedium"));
    assert!(
        fs::read_to_string(output.join("android/app/build.gradle.kts"))
            .expect("read Android dev dependencies")
            .contains("androidx.navigation:navigation-compose"),
        "debug runtime navigation dependency should be available even when the app has no navigation"
    );
}

#[test]
fn development_runtime_renders_bottom_sheets_on_both_platforms() {
    std::thread::Builder::new()
        .name("development_runtime_renders_bottom_sheets_on_both_platforms".to_owned())
        .stack_size(4 * 1024 * 1024)
        .spawn(development_runtime_renders_bottom_sheets_on_both_platforms_inner)
        .expect("spawn bottom-sheet generation test with adequate stack")
        .join()
        .expect("bottom-sheet generation test thread should not panic");
}

fn development_runtime_renders_bottom_sheets_on_both_platforms_inner() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dev_bottom_sheet.nx"),
        &entry,
    )
    .expect("write bottom-sheet smoke app");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate bottom-sheet dev hosts");

    let dev_module = nexa_compiler::compile_file_for_target(&entry, nexa_compiler::Target::Kotlin)
        .expect("compile parent and nested bottom sheets for DevRuntime");
    let dev_payload = serde_json::to_string(&nexa_dev_ir::lower(&dev_module, "nested-sheet-test"))
        .expect("serialize nested BottomSheet nodes to Dev IR");
    assert_eq!(
        dev_payload.matches("\"BottomSheet\":").count(),
        2,
        "the DevRuntime module should retain both the parent and nested sheet"
    );
    assert!(
        dev_payload.contains("\"content_padding\":{\"Static\":20.0}"),
        "the DevRuntime module should preserve the custom sheet content inset"
    );
    assert!(
        dev_payload.contains("\"component_ref\""),
        "BottomSheet Dev IR should carry its typed component reference"
    );
    assert!(
        !dev_payload.contains("showSheet") && !dev_payload.contains("showNestedSheet"),
        "BottomSheet Dev IR should not carry legacy presentation state"
    );
    assert!(
        dev_payload.contains("Save")
            && dev_payload.contains("Close")
            && dev_payload.contains("didSave")
            && dev_payload.contains("Edit task")
            && !dev_payload.contains("\"Toolbar\":"),
        "the DevRuntime module should retain the sheet header buttons and their save action"
    );

    let swift = read_ios_dev_runtime(&output);
    assert!(swift.contains("case .bottomSheet:"));
    assert!(swift.contains("NexaBottomSheetPrimitive("));
    assert!(swift.contains("fields[\"component_ref\"]"));
    assert!(swift.contains("componentRef: componentRef"));
    assert!(swift.contains("fields[\"content_sized\"] as? Bool ?? false"));
    assert!(swift.contains("nexaDevBoolProperty(fields[\"show_drag_indicator\"], store: store, locals: locals, scope: scope) ?? true"));
    assert!(swift.contains("nexaDevNumberExpression(fields[\"content_padding\"], store: store, locals: locals, scope: scope)"));
    assert!(swift.contains("nexaDevNumberExpression(fields[\"corner_radius\"], store: store, locals: locals, scope: scope)"));
    assert!(swift.contains("fields[\"detents\"] as? [NSNumber]"));
    assert!(swift.contains("fields[\"initial_detent\"] as? NSNumber"));
    assert!(!swift.contains("snap_points"));
    assert!(!swift.contains("selected_snap_point"));
    assert!(swift.contains("fields[\"scrim_color\"] as? [String: Any]"));
    assert!(swift.contains("fields[\"on_dismiss\"] as? [Any] ?? []"));
    assert!(swift.contains("nexaDevBoolProperty(fields[\"allows_dismissal\"], store: store, locals: locals, scope: scope) ?? true"));
    assert!(swift.contains("nexaDevBoolProperty(fields[\"allows_background_interaction\"], store: store, locals: locals, scope: scope) ?? false"));
    assert!(swift.contains("nexaDevBoolProperty(fields[\"should_dismiss_on_back_press\"], store: store, locals: locals, scope: scope) ?? true"));
    assert!(!swift.contains("devBottomSheet(in: module[\"body\"]"));

    let swift_primitives =
        fs::read_to_string(output.join("ios/RuntimeSmoke/NexaGenerated_types.swift"))
            .expect("read generated iOS sheet primitive");
    assert!(swift_primitives.contains("struct NexaBottomSheetPrimitive<Content: View>"));
    assert!(swift_primitives.contains("NexaBottomSheetCornerRadius(cornerRadius: cornerRadius)"));
    assert!(swift_primitives.contains("presentationCornerRadius(cornerRadius)"));
    assert!(swift_primitives.contains("sheet.preferredCornerRadius = cornerRadius"));
    assert!(swift_primitives.contains("public final class NexaBottomSheetRef"));
    assert!(swift_primitives.contains("public func present()"));
    assert!(swift_primitives.contains("public func dismiss()"));
    assert!(swift_primitives.contains("struct NexaBottomSheetContentPrimitive<Content: View>"));
    assert!(swift_primitives.contains(
        "contentPadding: contentPadding,\n                    contentSized: contentSized"
    ));
    assert!(swift_primitives.contains("NexaColumnPrimitive("));
    assert!(swift_primitives.contains("alignment: .top"));
    assert!(swift_primitives.contains(".sheet(isPresented: presentation, onDismiss: {"));
    assert!(swift_primitives.contains("allowsBackgroundInteraction: allowsBackgroundInteraction"));
    assert!(swift_primitives.contains("presentationBackgroundInteraction(.enabled)"));
    assert!(!swift_primitives.contains("fullScreenCover"));
    assert!(swift_primitives.contains(
        ".presentationDetents(\n                        contentSized ? [.height(measuredContentHeight)] : detents"
    ));
    assert!(swift_primitives.contains("NexaBottomSheetContentHeightKey.self"));
    assert!(
        swift_primitives
            .contains(".presentationDragIndicator(showDragIndicator ? .visible : .hidden)")
    );
    assert!(swift_primitives.contains(".interactiveDismissDisabled(!allowsDismissal)"));
    assert!(!swift_primitives.contains("selectedSnapPoint"));

    let kotlin = read_android_dev_runtime(&output);
    assert!(kotlin.contains("NexaDevNodeKind.BOTTOM_SHEET ->"));
    assert!(kotlin.contains("NexaBottomSheetPrimitive("));
    assert!(kotlin.contains("\"component_ref\""));
    assert!(kotlin.contains("componentRef = componentRef"));
    assert!(kotlin.contains("fields.optBoolean(\"content_sized\", false)"));
    assert!(kotlin.contains(
        "nexaDevBoolProperty(fields.opt(\"show_drag_indicator\"), store, locals, scope) ?: true"
    ));
    assert!(kotlin.contains(
        "(nexaDevNumberExpression(fields.opt(\"content_padding\"), store, locals, scope) ?: 0f).dp"
    ));
    assert!(kotlin.contains(
        "nexaDevNumberExpression(fields.opt(\"corner_radius\"), store, locals, scope)?.dp"
    ));
    assert!(kotlin.contains("fields.optJSONArray(\"detents\")"));
    assert!(kotlin.contains("fields.optDouble(\"initial_detent\""));
    assert!(!kotlin.contains("snap_points"));
    assert!(!kotlin.contains("selected_snap_point"));
    assert!(kotlin.contains("fields.optJSONObject(\"scrim_color\")"));
    assert!(kotlin.contains("fields.optJSONArray(\"on_dismiss\") ?: JSONArray()"));
    assert!(kotlin.contains(
        "nexaDevBoolProperty(fields.opt(\"allows_dismissal\"), store, locals, scope) ?: true"
    ));
    assert!(kotlin.contains("nexaDevBoolProperty(fields.opt(\"allows_background_interaction\"), store, locals, scope) ?: false"));
    assert!(kotlin.contains("nexaDevBoolProperty(fields.opt(\"should_dismiss_on_back_press\"), store, locals, scope) ?: true"));
    let kotlin_primitives = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/NexaGenerated_types.kt"),
    )
    .expect("read generated Android sheet primitive");
    assert!(kotlin_primitives.contains("public class NexaBottomSheetRef"));
    assert!(kotlin_primitives.contains("public fun present()"));
    assert!(kotlin_primitives.contains("public fun dismiss()"));
    assert!(kotlin_primitives.contains("internal fun NexaBottomSheetPrimitive("));
    assert!(kotlin_primitives.contains("shape = nexaBottomSheetShape(cornerRadius)"));
    assert!(kotlin_primitives.contains("fun NexaBottomSheetContentPrimitive("));
    assert!(kotlin_primitives.contains("NexaColumnPrimitive("));
    assert!(
        kotlin_primitives.contains("modifier = modifier.fillMaxWidth().padding(contentPadding)")
    );
    assert!(kotlin_primitives.contains("NexaCustomBottomSheetPrimitive("));
    assert!(kotlin_primitives.contains("ModalBottomSheet("));
    assert!(kotlin_primitives.contains("if (contentSized || nativeValues.size == detents.size)"));
    assert!(kotlin_primitives.contains("if (contentSized) {"));
    assert!(kotlin_primitives.contains("retainedInComposition.value = false"));
    assert!(kotlin_primitives.contains("dragHandle = if (showDragIndicator)"));
    assert!(kotlin_primitives.contains("ModalBottomSheetProperties("));
    assert!(kotlin_primitives.contains("sheetState.hide()"));
    assert!(kotlin_primitives.contains("NexaNonModalBottomSheetPrimitive("));
    assert!(!kotlin_primitives.contains("selectedSnapPoint"));
    assert!(kotlin_primitives.contains("sheetState.animateTo(initialDetent)"));
}

#[test]
fn development_runtime_renders_dialogs_on_both_platforms() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dev_dialog.nx"),
        &entry,
    )
    .expect("write dialog smoke app");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate dialog dev hosts");

    let swift = read_ios_dev_runtime(&output);
    assert!(swift.contains("case .dialog:"));
    assert!(swift.contains("NexaAlertDialogPrimitive("));
    let swift_primitives =
        fs::read_to_string(output.join("ios/RuntimeSmoke/NexaGenerated_types.swift"))
            .expect("read generated iOS alert primitive");
    assert!(swift_primitives.contains("struct NexaAlertDialogPrimitive<Actions: View>"));
    assert!(swift_primitives.contains("host.alert(title, isPresented: $isPresented)"));

    let kotlin = read_android_dev_runtime(&output);
    assert!(kotlin.contains("NexaDevNodeKind.DIALOG ->"));
    assert!(kotlin.contains("NexaAlertDialogPrimitive("));
    let kotlin_primitives = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/NexaGenerated_types.kt"),
    )
    .expect("read generated Android alert primitive");
    assert!(kotlin_primitives.contains("internal fun NexaAlertDialogPrimitive("));
    assert!(kotlin_primitives.contains("androidx.compose.material3.AlertDialog("));
}

#[test]
fn development_runtime_renders_segmented_controls_on_both_platforms() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dev_segmented_control.nx"),
        &entry,
    )
    .expect("write segmented-control smoke app");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate segmented-control dev hosts");

    let swift = read_ios_dev_runtime(&output);
    assert!(swift.contains("case .segmentedControl:"));
    assert!(swift.contains("NexaSegmentedControlPrimitive(items: items, selection: Binding("));
    assert!(swift.contains("animation: nexaDevAnimation(fields[\"animation\"])"));
    assert!(swift.contains("tint: color(\"tint\")"));
    assert!(swift.contains("textColor: color(\"text_color\")"));
    assert!(swift.contains("selectedTextColor: color(\"selected_text_color\")"));
    assert!(swift.contains("fontWeight: fontWeight"));
    assert!(swift.contains("borderWidth: nexaDevNumberExpression(fields[\"border_width\"], store: store, locals: locals, scope: scope)"));
    assert!(swift.contains("fields[\"delay\"] as? Double ?? 0.0"));
    assert!(swift.contains("easing[\"CubicBezier\"] as? [String: Any]"));
    let swift_primitives =
        fs::read_to_string(output.join("ios/RuntimeSmoke/NexaGenerated_types.swift"))
            .expect("read generated iOS component primitives");
    assert!(swift_primitives.contains("struct NexaSegmentedControlPrimitive: View"));
    assert!(swift_primitives.contains("if items.isEmpty {"));
    assert!(swift_primitives.contains("EmptyView()"));
    assert!(swift_primitives.contains("var selectedTextColor: Color? = nil"));
    assert!(swift_primitives.contains("var fontWeight: Font.Weight? = nil"));
    assert!(swift_primitives.contains("struct NexaNativeSegmentedControl: UIViewRepresentable"));
    assert!(swift_primitives.contains("UISegmentedControl"));
    assert!(swift_primitives.contains("NexaNativeSegmentedControl("));

    let kotlin = read_android_dev_runtime(&output);
    assert!(kotlin.contains("NexaDevNodeKind.SEGMENTED_CONTROL ->"));
    assert!(kotlin.contains("NexaSegmentedControlPrimitive("));
    assert!(kotlin.contains("animation = if (fields.isNull(\"animation\")) {"));
    assert!(kotlin.contains("store.devAnimationSpec(fields.opt(\"animation\"))"));
    assert!(kotlin.contains("tint = color(\"tint\")"));
    assert!(kotlin.contains("textColor = color(\"text_color\")"));
    assert!(kotlin.contains("selectedTextColor = color(\"selected_text_color\")"));
    assert!(kotlin.contains("fontWeight = when (fields.optString(\"font_weight\"))"));
    assert!(kotlin.contains("borderWidth = nexaDevNumberExpression(fields.opt(\"border_width\"), store, locals, scope)?.dp"));
    assert!(kotlin.contains("fields.optDouble(\"delay\", 0.0)"));
    assert!(kotlin.contains("androidx.compose.animation.core.CubicBezierEasing("));
    let kotlin_primitives = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/NexaGenerated_types.kt"),
    )
    .expect("read generated Android component primitives");
    assert!(kotlin_primitives.contains("internal fun NexaSegmentedControlPrimitive("));
    assert!(kotlin_primitives.contains("if (items.isEmpty()) return"));
    assert!(
        kotlin_primitives.contains("selectedTextColor: androidx.compose.ui.graphics.Color? = null")
    );
    assert!(
        kotlin_primitives.contains("fontWeight: androidx.compose.ui.text.font.FontWeight? = null")
    );
    assert!(kotlin_primitives.contains("height: androidx.compose.ui.unit.Dp? = null"));
}

#[test]
fn development_runtime_renders_bottom_tabs_on_both_platforms() {
    let root = temporary_project();
    let entry = root.join("App.nx");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dev_bottom_bar.nx"),
        &entry,
    )
    .expect("write bottom-bar smoke app");
    let output = root.join("build");

    nexa_cli::generate_dev_project(
        &entry,
        "all",
        &output,
        "RuntimeSmoke",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate bottom-bar dev hosts");

    let swift = read_ios_dev_runtime(&output);
    assert!(swift.contains("case .appBottomBar:"));
    assert!(swift.contains("TabView(selection: selection)"));
    assert!(swift.contains("private func nexaDevTabBadge("));
    assert!(swift.contains(
        "nexaDevStringProperty(tab[\"badge\"], store: store, locals: locals, scope: scope) ?? \"\""
    ));

    let kotlin = read_android_dev_runtime(&output);
    assert!(kotlin.contains("NexaDevNodeKind.APP_BOTTOM_BAR ->"));
    assert!(kotlin.contains("NexaAppBottomBarPrimitive("));
    let activity = fs::read_to_string(
        output.join("android/app/src/main/java/dev/nexa/runtimesmoke/MainActivity.kt"),
    )
    .expect("read Android bottom-bar activity");
    assert!(activity.contains("Box(modifier = Modifier.fillMaxSize())"));
    assert!(!activity.contains("WindowInsets.safeDrawing"));
    assert!(activity.contains("color = Color.Transparent"));
}

#[test]
fn android_aot_root_is_fully_edge_to_edge() {
    let root = temporary_project();
    let source = root.path().join("edge-to-edge-app");
    fs::create_dir(&source).expect("create isolated app source directory");
    let entry = source.join("App.nx");
    fs::write(&entry, "app EdgeToEdgeProbe {  Text(\"Edge to edge\")  }")
        .expect("write a simple Android app");
    let output = source.join("build");

    nexa_cli::generate_project(&entry, "android", &output, "EdgeToEdgeProbe")
        .expect("generate an Android AOT app");

    let activity = fs::read_to_string(
        output.join("android/app/src/main/java/com/nexa/edgetoedgeprobe/MainActivity.kt"),
    )
    .expect("read generated Android AOT activity");
    assert!(activity.contains("enableEdgeToEdge()"));
    assert!(activity.contains("Modifier.fillMaxSize()"));
    assert!(!activity.contains("WindowInsets.safeDrawing"));
    assert!(!activity.contains("safeDrawingPadding()"));
}
