use std::{fs, path::Path, process::Command};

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
fn ota_build_reports_unsupported_construct_before_signing_or_writing_bundle() {
    let root = nexa_testkit::TempDir::new("nexa-ota-unsupported-diagnostic");
    let source = root.path().join("App.nx");
    fs::write(
        &source,
        r#"app RuntimeSmoke {
    Image(url: "https://example.com/hero.png", description: "hero")
        .sharedElement(id: "hero")
}
"#,
    )
    .expect("write source with unsupported portable image transition");
    let missing_key = root.path().join("not-present.seed");
    let bundle = root.path().join("release.nxota");
    let output = Command::new(env!("CARGO_BIN_EXE_nexa"))
        .args(["ota", "build", "--source"])
        .arg(&source)
        .arg("--signing-key")
        .arg(&missing_key)
        .args([
            "--key-id",
            "local-test",
            "--release-sequence",
            "2",
            "--platform",
            "ios",
            "--channel",
            "development",
            "--host-id",
            "ios.runtime-smoke",
            "--out",
        ])
        .arg(&bundle)
        .output()
        .expect("run ota build");

    assert!(!output.status.success(), "{output:?}");
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(
        diagnostic.contains("module.body[0]: unsupported Image options:"),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains("shared-element transition"),
        "{diagnostic}"
    );
    assert!(!diagnostic.contains("not-present.seed"), "{diagnostic}");
    assert!(!bundle.exists(), "unsupported source wrote a bundle");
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

    let payload = serde_json::to_value(&module).expect("serialize lifecycle module");
    let module = &payload;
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
