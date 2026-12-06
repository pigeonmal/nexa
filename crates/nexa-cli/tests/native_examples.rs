use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use nexa_testkit::{TestProject, Toolchain, example_path};

const EXAMPLES: &[&str] = &[
    "counter",
    "crypto",
    "clipboard",
    "typed_storage",
    "network_caching",
    "haptics",
    "network_status",
    "file_api",
    "currency_formatting",
    "keyboard_ergonomics",
    "pressable_double_tap",
    "pressable_pinch",
    "spring_animation",
    "showcase",
    "adaptive_workspace",
    "todo_app",
    "virtual_list",
];

#[test]
fn typed_storage_generates_direct_json_codecs_for_both_targets() {
    let project = TestProject::new("nexa-typed-storage-native-output");

    let ios = generate_example(&project, "typed_storage", "ios");
    let swift = swift_sources(&ios.join("ios"))
        .into_iter()
        .filter_map(|path| fs::read_to_string(path).ok())
        .collect::<String>();
    assert!(swift.contains("NexaStorage.getJson("));
    assert!(swift.contains("NexaStorage.setJson("));
    assert!(swift.contains("nexaJsonParse("));
    assert!(swift.contains("nexaJsonStringify("));

    let android = generate_example(&project, "typed_storage", "android");
    let kotlin = kotlin_sources(&android.join("android/app/src/main/java"))
        .into_iter()
        .filter_map(|path| fs::read_to_string(path).ok())
        .collect::<String>();
    assert!(kotlin.contains("NexaStorage.getJson("));
    assert!(kotlin.contains("NexaStorage.setJson("));
    assert!(kotlin.contains("nexaJsonParse_"));
    assert!(kotlin.contains("nexaJsonStringify_"));
}

fn generate_example(project: &TestProject, example: &str, target: &str) -> PathBuf {
    let entry = example_path(&format!("{example}.nx"));
    let output = project.join(format!("{example}-{target}"));
    let app_name = format!(
        "Nexa{}",
        example
            .split('_')
            .map(|part| {
                let mut characters = part.chars();
                characters
                    .next()
                    .map(|first| first.to_uppercase().chain(characters).collect::<String>())
                    .unwrap_or_default()
            })
            .collect::<String>()
    );
    nexa_cli::generate_project(&entry, target, &output, &app_name)
        .unwrap_or_else(|error| panic!("failed to generate {example} for {target}:\n{error}"));
    if example == "network_status" && target == "android" {
        let manifest = fs::read_to_string(output.join("android/app/src/main/AndroidManifest.xml"))
            .expect("network status example should generate an Android manifest");
        assert!(manifest.contains("android.permission.ACCESS_NETWORK_STATE"));
        let gradle = fs::read_to_string(output.join("android/app/build.gradle.kts"))
            .expect("network status example should generate Android Gradle config");
        assert!(!gradle.to_ascii_lowercase().contains("cronet"));
    }
    output
}

#[test]
fn navigation_without_app_icons_declares_the_core_back_icon_dependency() {
    let project = TestProject::new("nexa-navigation-core-icon");
    let entry = project.join("App.nx");
    fs::write(
        &entry,
        r#"app NavigationIcons {
            screen Albums { Text("Albums") }
            body { NavigationStack(root: Albums) }
        }"#,
    )
    .expect("write navigation fixture");
    let output = project.join("generated");
    nexa_cli::generate_project(&entry, "android", &output, "NavigationIcons")
        .expect("generate Android navigation fixture");
    let gradle = fs::read_to_string(output.join("android/app/build.gradle.kts"))
        .expect("read Android dependencies");
    assert!(gradle.contains("androidx.compose.material:material-icons-core"));
    assert!(!gradle.contains("androidx.compose.material:material-icons-extended"));
}

#[test]
fn generated_android_activity_binds_runtime_before_compose_starts() {
    let project = TestProject::new("nexa-android-runtime-bind-order");
    let entry = project.join("App.nx");
    fs::write(&entry, "app RuntimeBindOrder { body { Text(\"Hello\") } }")
        .expect("write Android runtime binding fixture");
    let output = project.join("android");

    nexa_cli::generate_project(&entry, "android", &output, "RuntimeBindOrder")
        .expect("generate Android runtime binding fixture");

    let activity_path =
        output.join("android/app/src/main/java/com/nexa/runtimebindorder/MainActivity.kt");
    let activity = fs::read_to_string(activity_path).expect("read generated Android activity");
    let runtime_bind = activity
        .find("NexaRuntimeCore.bind(this)")
        .expect("Android host should bind runtime before Compose starts");
    let set_content = activity
        .find("setContent {")
        .expect("Android host should create Compose content");
    assert!(
        runtime_bind < set_content,
        "runtime lifecycle callbacks must be registered before the Activity enters STARTED"
    );
}

#[test]
fn android_bottom_bar_host_uses_theme_foreground_on_transparent_surface() {
    let project = TestProject::new("nexa-android-bottom-bar-content-color");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dev_bottom_bar.nx");
    let entry = project.write_app(&fs::read_to_string(fixture).expect("read bottom bar fixture"));
    let output = project.join("android");
    nexa_cli::generate_project(&entry, "android", &output, "BottomBarSmoke")
        .expect("generate Android bottom bar host");
    let activity = fs::read_to_string(
        output.join("android/app/src/main/java/com/nexa/bottombarsmoke/MainActivity.kt"),
    )
    .expect("read generated Android activity");
    assert!(activity.contains(
        "color = Color.Transparent, contentColor = MaterialTheme.colorScheme.onBackground"
    ));
    assert!(activity.contains("if (isSystemInDarkTheme())"));
}

#[test]
fn generated_android_project_uses_the_compile_sdk_checked_by_doctor() {
    let project = TestProject::new("nexa-android-compile-sdk");
    let entry = project.join("App.nx");
    fs::write(&entry, "app CompileSdk { body { Text(\"Hello\") } }")
        .expect("write Android compile SDK fixture");
    let output = project.join("android");

    nexa_cli::generate_project(&entry, "android", &output, "CompileSdk")
        .expect("generate Android compile SDK fixture");

    let gradle = fs::read_to_string(output.join("android/app/build.gradle.kts"))
        .expect("read generated Android Gradle config");
    assert!(gradle.contains("compileSdk = 37"));
}

#[test]
fn android_keyboard_aware_scroll_uses_native_ime_nested_scroll_for_dismissal() {
    let project = TestProject::new("nexa-android-keyboard-aware-drag");
    let entry = project.join("App.nx");
    fs::write(
        &entry,
        r#"app KeyboardScroll {
    state task: String = ""
    body {
        KeyboardAware {
            Column {
                TextInput(value: task, placeholder: "Task")
                Text("Swipe to scroll")
            }
        }
    }
}"#,
    )
    .expect("write keyboard-aware fixture");
    let output = project.join("android");
    nexa_cli::generate_project(&entry, "android", &output, "KeyboardScroll")
        .expect("generate Android keyboard-aware app");
    let kotlin = kotlin_sources(&output)
        .iter()
        .map(|path| fs::read_to_string(path).expect("read generated Kotlin"))
        .collect::<Vec<_>>()
        .join("\n");

    assert!(
        kotlin.contains(
            "NexaKeyboardAwareColumnPrimitive(interactiveDismiss = true, avoidIme = false"
        )
    );
    assert!(kotlin.contains("internal fun NexaKeyboardAwareColumnPrimitive("));
    assert!(kotlin.contains("NexaKeyboardAwareTransitionObserver"));
    assert!(kotlin.contains("WindowInsetsAnimationCompat"));
    assert!(kotlin.contains("NexaKeyboardEvent"));
    assert!(kotlin.contains("if (avoidIme) modifier = modifier.imePadding()"));
    assert!(
        kotlin.contains(
            "if (interactiveDismiss && imeVisible) modifier = modifier.imeNestedScroll()"
        )
    );
    let keyboard_modifier = kotlin
        .split("private fun nexaKeyboardAwareModifier(")
        .nth(1)
        .and_then(|source| {
            source
                .split("// nexa-codegen: NexaTextInputPrimitive")
                .next()
        })
        .unwrap_or_default();
    assert!(!keyboard_modifier.contains("pointerInput"));
    assert!(!keyboard_modifier.contains("awaitEachGesture"));
    let manifest = fs::read_to_string(output.join("android/app/src/main/AndroidManifest.xml"))
        .expect("read generated Android manifest");
    assert!(manifest.contains("android:windowSoftInputMode=\"adjustNothing\""));
    let gradle = fs::read_to_string(output.join("android/app/build.gradle.kts"))
        .expect("read generated Android dependencies");
    assert!(gradle.contains("implementation(\"androidx.core:core\")"));
}

#[test]
fn keyboard_aware_reuses_existing_scroll_owners_and_exposes_avoid_behavior() {
    let project = TestProject::new("nexa-keyboard-aware-scroll-owner");
    let entry = project.join("App.nx");
    fs::write(
        &entry,
        r#"app KeyboardOwner {
    body {
        KeyboardAware(behavior: Avoid) {
            Form {
                Text("Account")
            }
        }
    }
}"#,
    )
    .expect("write keyboard-aware scroll-owner fixture");
    let output = project.join("android");
    nexa_cli::generate_project(&entry, "android", &output, "KeyboardOwner")
        .expect("generate Android keyboard-aware owner app");
    let kotlin = kotlin_sources(&output)
        .iter()
        .map(|path| fs::read_to_string(path).expect("read generated Kotlin"))
        .collect::<Vec<_>>()
        .join("\n");

    assert!(
        kotlin
            .contains("NexaKeyboardAwareOwnerPrimitive(interactiveDismiss = true, avoidIme = true")
    );
    assert!(kotlin.contains("internal fun NexaKeyboardAwareOwnerPrimitive("));
    assert!(
        !kotlin.contains(
            "NexaKeyboardAwareColumnPrimitive(interactiveDismiss = true, avoidIme = true"
        )
    );
}

#[test]
fn fast_list_auto_grid_generates_adaptive_native_grids_for_both_targets() {
    let project = TestProject::new("nexa-fast-list-auto-grid-parity");
    let entry = project.join("App.nx");
    fs::write(
        &entry,
        r#"app AdaptiveGallery {
    let galleryRef = ComponentRef<FastList>()
    body {
        FastList(count: 3, pageSnap: true) { index in
            Text("Page \(index)")
        }
        FastList(count: 12, axis: AutoGrid(112), rowHeight: 140, gap: 4, ref: galleryRef) { index in
            Text("Clip \(index)")
        }
        Button("Show clip") {
            galleryRef.scrollToIndex(index: 8, animated: false, viewPosition: 0.5)
        }
    }
}"#,
    )
    .expect("write adaptive gallery fixture");

    let ios = project.join("ios");
    nexa_cli::generate_project(&entry, "ios", &ios, "AdaptiveGallery")
        .expect("generate the iOS adaptive gallery");
    let swift = swift_sources(&ios)
        .iter()
        .map(|path| fs::read_to_string(path).expect("read generated Swift source"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(swift.contains("scrollToIndex(8, animated: false, viewPosition: Double(0.5))"));
    assert!(swift.contains("nexaScrollFastList(to: frame"));
    assert!(
        swift.contains("minCellWidth: 112"),
        "Swift output must keep the requested minimum cell width"
    );
    assert!(
        swift.contains("environment.container.effectiveContentSize.width")
            && swift.contains("columnCount = minCellWidth.map"),
        "Swift output must calculate columns from the live available width"
    );
    assert!(
        swift.contains("spacing: 4"),
        "Swift output must preserve the shared grid spacing"
    );
    let page_snap_call = swift
        .split("NexaSwiftUIPageSnapList(")
        .nth(1)
        .expect("Swift output should use the native iOS 17 pager");
    let scroll_enabled = page_snap_call
        .find("scrollEnabled: scrollEnabled")
        .expect("Swift output should forward page snapping scroll state");
    let scroll_changed = page_snap_call
        .find("onScrollPositionChanged: onScrollPositionChanged")
        .expect("Swift output should forward the settled page callback");
    let refresh = page_snap_call
        .find("onRefresh: onRefresh")
        .expect("Swift output should forward refresh after scroll state");
    assert!(scroll_enabled < scroll_changed && scroll_changed < refresh);
    if let Some(sdk) = Toolchain::ios_simulator_sdk_path() {
        let built = Command::new("xcrun")
            .args([
                "--sdk",
                "iphonesimulator",
                "swiftc",
                "-typecheck",
                "-swift-version",
                "6",
                "-sdk",
                sdk,
                "-target",
                "arm64-apple-ios16.0-simulator",
            ])
            .args(swift_sources(&ios.join("ios/AdaptiveGallery")))
            .output()
            .expect("Swift compiler should start for the adaptive gallery");
        assert!(
            built.status.success(),
            "iOS adaptive gallery failed to type-check:\n{}\n{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
    }

    let android = project.join("android");
    nexa_cli::generate_project(&entry, "android", &android, "AdaptiveGallery")
        .expect("generate the Android adaptive gallery");
    let kotlin = kotlin_sources(&android)
        .iter()
        .map(|path| fs::read_to_string(path).expect("read generated Kotlin source"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(kotlin.contains("scrollToIndex(8, false, 0.5)"));
    assert!(kotlin.contains("animateScrollBy(delta)"));
    assert!(
        kotlin.contains("GridCells.Adaptive(minSize = 112.dp)"),
        "Compose output must use adaptive cells with the same minimum width"
    );
    assert!(
        kotlin.contains("horizontalArrangement = Arrangement.spacedBy(4.dp)")
            && kotlin.contains("verticalArrangement = Arrangement.spacedBy(4.dp)"),
        "Compose output must preserve the same horizontal and vertical grid spacing"
    );
    build_android_debug_if_available(&android, "Android adaptive gallery");
}

fn build_android_debug_if_available(android_project: &Path, host: &str) {
    if !Toolchain::should_run_native_builds() {
        return;
    }
    let (Some(gradle), Some(sdk)) = (Toolchain::gradle(), Toolchain::android_sdk()) else {
        return;
    };
    if !sdk.join("platforms/android-36/android.jar").is_file() {
        return;
    }
    let built = Command::new(gradle)
        .args([":app:assembleDebug"])
        .current_dir(android_project.join("android"))
        .output()
        .expect("Gradle should start for the Android native host");
    assert!(
        built.status.success(),
        "{host} failed to compile:\n{}\n{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
}

#[test]
fn shared_navigation_aot_hosts_compile_when_native_toolchains_are_available() {
    let temp = TestProject::new("nexa-shared-navigation-aot");
    let entry = temp.write_app(include_str!("../../../tests/fixtures/navigation-motion.nx"));

    if let Some(sdk) = Toolchain::ios_simulator_sdk_path() {
        let ios = temp.join("shared-navigation-ios");
        nexa_cli::generate_project(&entry, "ios", &ios, "NotesMotion")
            .expect("generate iOS shared navigation host");
        let output = Command::new("xcrun")
            .args([
                "--sdk",
                "iphonesimulator",
                "swiftc",
                "-typecheck",
                "-sdk",
                sdk,
                "-target",
                "arm64-apple-ios16.0-simulator",
            ])
            .args(swift_sources(&ios.join("ios/NotesMotion")))
            .output()
            .expect("start Swift compiler for shared navigation");
        assert!(
            output.status.success(),
            "iOS shared navigation host failed to type-check:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let android = temp.join("shared-navigation-android");
    nexa_cli::generate_project(&entry, "android", &android, "NotesMotion")
        .expect("generate Android shared navigation host");
    build_android_debug_if_available(&android, "Android shared navigation host");
}

#[test]
fn animations_and_segmented_control_aot_hosts_compile_when_native_toolchains_are_available() {
    let temp = TestProject::new("nexa-imperative-animation-aot");
    let entry = temp.join("AnimatedProgress.nx");
    fs::write(
        &entry,
        r#"app AnimatedProgress {
    state progress: Float64 = 0.0
    state expanded: Bool = false
    state selection: String = "Week"
    state localizedSelection: String = "Morning"
    state emptySelection: String = "Missing"
    let choices: Array<String> = ["Day", "Week", "Month"]
    let localizedChoices: Array<String> = [Locale.localized("Morning"), Locale.localized("Evening")]
    let emptyChoices: Array<String> = []
    body {
        Button("Complete") {
            withAnimation(Tween(
                duration: 0.24,
                delay: 0.04,
                easing: CubicBezier(0.2, 0.0, 0.2, 1.0)
            )) {
                progress = 1.0
            }
        }
        ProgressBar(progress: progress)
        Slider(value: progress, min: 0.0, max: 1.0)
        Slider(value: progress, min: 0.0, max: 1.0, step: 0.25, showStepIndicators: false)
            .onEditingChanged { active -> expanded = active }
        Button("Toggle details") { expanded = !expanded }
        if expanded {
            Text("Animated details")
        }.transition(.slide(from: .bottom), animation: Tween(duration: 0.24, delay: 0.04, easing: EaseOut))
        SegmentedControl(
            items: ["Day", "Week", "Month"],
            selected: selection,
            comment: "Date range options"
        )
        SegmentedControl(
            items: choices,
            selected: selection,
            animation: Tween(duration: 0.24, delay: 0.04, easing: CubicBezier(0.2, 0.0, 0.2, 1.0))
        )
        SegmentedControl(items: localizedChoices, selected: localizedSelection)
        SegmentedControl(items: emptyChoices, selected: emptySelection)
    }
}"#,
    )
    .expect("animation fixture should be written");

    let ios = temp.join("animated-progress-ios");
    nexa_cli::generate_project(&entry, "ios", &ios, "NexaAnimatedProgress")
        .expect("iOS animation host should generate");
    if let Some(sdk) = Toolchain::ios_simulator_sdk_path() {
        let built = Command::new("xcrun")
            .args([
                "--sdk",
                "iphonesimulator",
                "swiftc",
                "-typecheck",
                "-sdk",
                sdk,
                "-target",
                "arm64-apple-ios16.0-simulator",
            ])
            .args(swift_sources(&ios.join("ios/NexaAnimatedProgress")))
            .output()
            .expect("Swift compiler should start for the animation host");
        assert!(
            built.status.success(),
            "iOS animation host failed to type-check:\n{}\n{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
    }

    let android = temp.join("animated-progress-android");
    nexa_cli::generate_project(&entry, "android", &android, "NexaAnimatedProgress")
        .expect("Android animation host should generate");
    build_android_debug_if_available(&android, "Android animation host");
}

#[test]
fn animations_and_segmented_control_dev_runtime_hosts_compile_when_native_toolchains_are_available()
{
    let temp = TestProject::new("nexa-animation-dev-runtime");
    let entry = temp.join("SpringAnimation.nx");
    fs::copy(example_path("spring_animation.nx"), &entry)
        .expect("copy the shared animation fixture into the test project");
    fs::copy(
        example_path("component-parity/nexa.config.nx"),
        temp.join("nexa.config.nx"),
    )
    .expect("copy a native DevRuntime-compatible project config");

    let ios = temp.join("animation-dev-ios");
    nexa_cli::generate_dev_project(
        &entry,
        "ios",
        &ios,
        "NexaAnimationDev",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("iOS animation DevRuntime host should generate");
    if let Some(sdk) = Toolchain::ios_simulator_sdk_path() {
        let built = Command::new("xcrun")
            .args([
                "--sdk",
                "iphonesimulator",
                "swiftc",
                "-typecheck",
                "-sdk",
                sdk,
                "-target",
                "arm64-apple-ios16.0-simulator",
            ])
            .args(swift_sources(&ios.join("ios/NexaAnimationDev")))
            .output()
            .expect("Swift compiler should start for the animation DevRuntime host");
        assert!(
            built.status.success(),
            "iOS animation DevRuntime host failed to type-check:\n{}\n{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
    }

    let android = temp.join("animation-dev-android");
    nexa_cli::generate_dev_project(
        &entry,
        "android",
        &android,
        "NexaAnimationDev",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("Android animation DevRuntime host should generate");
    build_android_debug_if_available(&android, "Android animation DevRuntime host");
}

#[test]
fn multipart_upload_generates_native_streaming_calls() {
    let temp = TestProject::new("nexa-multipart-upload-codegen");
    let entry = temp.join("Upload.nx");
    fs::write(
        &entry,
        r#"app Upload {
    state statusCode: Int32 = 0
    body {
        Text("Upload")
        OnAppear async {
            try {
                statusCode = (await Network.upload(
                    url: "https://example.com/upload",
                    file: "/tmp/receipt.pdf",
                    fields: ["kind": "receipt"],
                    headers: ["Authorization": "Bearer test-token", "Content-Type": "text/plain"],
                    timeoutSeconds: 45,
                    followRedirects: false,
                    maxResponseBytes: 1048576,
                    certificatePins: ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"]
                )).statusCode
                let downloaded: Bool = await Network.download(
                    url: "https://example.com/receipt.pdf",
                    destinationPath: "/tmp/receipt.pdf",
                    maxResponseBytes: 1048576
                )
                if downloaded { statusCode = 1 } else { statusCode = 0 }
            } catch {
                statusCode = -1
            }
        }
    }
}"#,
    )
    .expect("upload fixture should be written");

    let ios = temp.join("upload-ios");
    nexa_cli::generate_project(&entry, "ios", &ios, "NexaUpload")
        .expect("iOS upload project should generate");
    let swift = swift_sources(&ios.join("ios/NexaUpload"))
        .iter()
        .map(|path| fs::read_to_string(path).expect("read generated Swift source"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(swift.contains("try await NexaNetwork.upload("));
    assert!(swift.contains("try await NexaNetwork.download("));
    assert!(swift.contains("try await collector.download("));
    assert!(swift.contains("limit: maxResponseBytes"));
    assert!(swift.contains("destinationURL: temporaryURL"));
    assert!(swift.contains("uploadFile: uploadURL"));
    assert!(swift.contains("session.uploadTask(with: request, fromFile: $0)"));
    for option in [
        "Bearer test-token",
        "Content-Type",
        "multipart/form-data; boundary=",
        "timeout: Double(45)",
        "followRedirects: false",
        "maxResponseBytes: 1048576",
        "certificatePins: [\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"]",
    ] {
        assert!(
            swift.contains(option),
            "generated Swift upload is missing {option}:\n{swift}"
        );
    }

    let android = temp.join("upload-android");
    nexa_cli::generate_project(&entry, "android", &android, "NexaUpload")
        .expect("Android upload project should generate");
    let kotlin = kotlin_sources(&android.join("android/app/src/main/java"))
        .iter()
        .map(|path| fs::read_to_string(path).expect("read generated Kotlin source"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(kotlin.contains("NexaNetwork.upload(NexaRuntime.context()"));
    assert!(kotlin.contains("NexaNetwork.download(NexaRuntime.context()"));
    assert!(kotlin.contains("1048576L"));
    assert!(kotlin.contains("NexaMultipartUploadProvider"));
    for option in [
        "Bearer test-token",
        "Content-Type",
        "multipart/form-data; boundary=",
        "45.0, false, 1048576L",
        "setOf(\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\")",
    ] {
        assert!(
            kotlin.contains(option),
            "generated Kotlin upload is missing {option}"
        );
    }

    if let Some(sdk) = Toolchain::ios_simulator_sdk_path() {
        let built = Command::new("xcrun")
            .args([
                "--sdk",
                "iphonesimulator",
                "swiftc",
                "-typecheck",
                "-sdk",
                sdk,
                "-target",
                "arm64-apple-ios16.0-simulator",
            ])
            .args(swift_sources(&ios.join("ios/NexaUpload")))
            .output()
            .expect("Swift compiler should start for the iOS upload host");
        assert!(
            built.status.success(),
            "iOS upload host failed to type-check:\n{}\n{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
    }

    build_android_debug_if_available(&android, "Android upload host");
}

#[test]
fn background_task_generates_native_schedulers_and_feature_gated_dependencies() {
    let temp = TestProject::new("nexa-background-task-codegen");
    let entry = example_path("background_task.nx");

    let ios = temp.join("background-task-ios");
    nexa_cli::generate_project(&entry, "ios", &ios, "NexaBackgroundSync")
        .expect("iOS background-task project should generate");
    let swift = swift_sources(&ios.join("ios/NexaBackgroundSync"))
        .iter()
        .map(|path| fs::read_to_string(path).expect("read generated Swift source"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(swift.contains(".backgroundTask(.appRefresh(\"dev.example.backgroundsync.refresh\"))"));
    assert!(swift.contains("await __nexaBackgroundTask0()"));
    assert!(swift.contains("NexaStorage.setString("));
    let plist = fs::read_to_string(ios.join("ios/NexaBackgroundSync/Info.plist"))
        .expect("read generated iOS background-task metadata");
    assert!(plist.contains("<key>BGTaskSchedulerPermittedIdentifiers</key>"));
    assert!(plist.contains("<string>dev.example.backgroundsync.refresh</string>"));
    assert!(plist.contains("<key>UIBackgroundModes</key><array><string>fetch</string></array>"));
    if let Some(sdk) = Toolchain::ios_simulator_sdk_path() {
        let built = Command::new("xcrun")
            .args([
                "--sdk",
                "iphonesimulator",
                "swiftc",
                "-typecheck",
                "-sdk",
                sdk,
                "-target",
                "arm64-apple-ios16.0-simulator",
            ])
            .args(swift_sources(&ios.join("ios/NexaBackgroundSync")))
            .output()
            .expect("Swift compiler should start for the iOS background-task host");
        assert!(
            built.status.success(),
            "iOS background-task host failed to type-check:\n{}\n{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
    }

    let android = temp.join("background-task-android");
    nexa_cli::generate_project(&entry, "android", &android, "NexaBackgroundSync")
        .expect("Android background-task project should generate");
    let kotlin = kotlin_sources(&android.join("android/app/src/main/java"))
        .iter()
        .map(|path| fs::read_to_string(path).expect("read generated Kotlin source"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(kotlin.contains("suspend fun __nexaBackgroundTask0()"));
    assert!(kotlin.contains("class NexaBackgroundWorker"));
    assert!(kotlin.contains("ExistingPeriodicWorkPolicy.UPDATE"));
    assert!(kotlin.contains("NexaRuntime.bind(applicationContext)"));
    let gradle = fs::read_to_string(android.join("android/app/build.gradle.kts"))
        .expect("read generated Android dependencies");
    assert!(gradle.contains("androidx.work:work-runtime-ktx:2.11.2"));
    build_android_debug_if_available(&android, "Android background-task host");
}

#[test]
fn imported_websocket_screen_generates_a_hot_reloadable_plugin_bridge() {
    let temp = TestProject::new("nexa-websocket-imported-screen-dev");
    let demo_app =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/websocket/tests/demo/app");
    let plugin_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../plugins/websocket")
        .canonicalize()
        .expect("resolve the WebSocket plugin package");
    let config = fs::read_to_string(demo_app.join("nexa.config.nx"))
        .expect("read WebSocket demo config")
        .replace("minSdk: 23", "minSdk: 24");
    let app = fs::read_to_string(demo_app.join("App.nx"))
        .expect("read WebSocket demo app")
        .replace(
            "plugin \"../../../\" as WebSocket",
            &format!("plugin \"{}\" as WebSocket", plugin_root.display()),
        );
    temp.write("nexa.config.nx", config);
    temp.write("App.nx", app);
    temp.write(
        "screens/Chat.nx",
        fs::read_to_string(demo_app.join("screens/Chat.nx"))
            .expect("read imported WebSocket screen"),
    );
    let entry = temp.path().join("App.nx");
    let ios = temp.join("websocket-dev-ios");
    nexa_cli::generate_dev_project(
        &entry,
        "ios",
        &ios,
        "NexaWebSocketDemo",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("iOS DevRuntime host should include the plugin used by imported Chat.nx");

    let swift = swift_sources(&ios.join("ios/NexaWebSocketDemo"))
        .iter()
        .map(|path| fs::read_to_string(path).expect("read generated iOS DevRuntime source"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(swift.contains("name == \"connect\""));
    assert!(swift.contains("property == \"onMessageReceived\""));
    assert!(swift.contains("nexaDevFailureWebSocketWebSocketError"));
    assert!(!ios.join("ios/NexaWebSocketDemo/Chat.nx").exists());

    if let Some(sdk) = Toolchain::ios_simulator_sdk_path() {
        let built = Command::new("xcrun")
            .args([
                "--sdk",
                "iphonesimulator",
                "swiftc",
                "-typecheck",
                "-sdk",
                sdk,
                "-target",
                "arm64-apple-ios16.0-simulator",
            ])
            .args(swift_sources(&ios.join("ios/NexaWebSocketDemo")))
            .output()
            .expect("Swift compiler should start for the WebSocket DevRuntime host");
        assert!(
            built.status.success(),
            "iOS WebSocket DevRuntime host failed to type-check:\n{}\n{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
    }

    let android = temp.join("websocket-dev-android");
    nexa_cli::generate_dev_project(
        &entry,
        "android",
        &android,
        "NexaWebSocketDemo",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("Android DevRuntime host should include the plugin used by imported Chat.nx");

    let bridge = fs::read_to_string(
        android.join("android/app/src/main/java/dev/nexa/websocket/demo/NexaDevPluginBridge.kt"),
    )
    .expect("Android DevRuntime should generate the WebSocket plugin bridge");
    assert!(bridge.contains("name == \"connect\""));
    assert!(bridge.contains("property == \"onMessageReceived\""));
    assert!(bridge.contains("nexaDevFailureWebSocketWebSocketError"));
    assert!(!android.join("android/app/src/main/assets/Chat.nx").exists());

    if Toolchain::should_run_native_builds()
        && let (Some(gradle), Some(sdk)) = (Toolchain::gradle(), Toolchain::android_sdk())
        && sdk.join("platforms/android-36/android.jar").is_file()
    {
        let built = Command::new(gradle)
            .args([":app:assembleDebug"])
            .current_dir(android.join("android"))
            .output()
            .expect("Gradle should start for the WebSocket DevRuntime host");
        assert!(
            built.status.success(),
            "Android WebSocket DevRuntime host failed to compile:\n{}\n{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
    }
}

fn copy_generated_kotlin(source: &Path, destination: &Path) {
    copy_generated_kotlin_from(source, source, destination);
}

fn copy_generated_kotlin_from(root: &Path, source: &Path, destination: &Path) {
    let Ok(entries) = fs::read_dir(source) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            copy_generated_kotlin_from(root, &path, destination);
        } else if path.extension().is_some_and(|extension| extension == "kt")
            && path
                .file_name()
                .is_some_and(|name| name != "MainActivity.kt" && name != "NexaGenerated.kt")
        {
            let relative = path.strip_prefix(root).unwrap_or(&path);
            let output = destination.join(relative);
            fs::create_dir_all(output.parent().expect("Kotlin file has a parent"))
                .expect("generated Kotlin package directory should be created");
            fs::copy(&path, output).expect("generated Kotlin source should be staged");
        }
    }
}

#[test]
fn generated_ios_example_hosts_build_with_xcode_when_available() {
    std::thread::Builder::new()
        .name("generated-ios-example-hosts".to_owned())
        .stack_size(16 * 1024 * 1024)
        .spawn(generated_ios_example_hosts_build_with_xcode_when_available_inner)
        .expect("iOS example build test thread should start")
        .join()
        .expect("iOS example generation should not overflow the test runner stack");
}

fn generated_ios_example_hosts_build_with_xcode_when_available_inner() {
    let Some(sdk) = Toolchain::ios_simulator_sdk_path() else {
        eprintln!("skipping iOS example builds: iOS Simulator SDK is unavailable");
        return;
    };

    let temp = TestProject::new("nexa-native-examples-ios");
    for example in EXAMPLES {
        let project = generate_example(&temp, example, "ios");
        let source_root = project.join("ios");
        let sources = swift_sources(&source_root.join(example_app_dir(example)));
        let mut command = Command::new("xcrun");
        command
            .args([
                "--sdk",
                "iphonesimulator",
                "swiftc",
                "-typecheck",
                "-sdk",
                sdk,
                "-target",
                "arm64-apple-ios16.0-simulator",
            ])
            .args(&sources);
        let built = command.output().expect("Swift compiler should start");
        assert!(
            built.status.success(),
            "generated iOS sources for `{example}` failed to type-check:\n{}\n{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
    }

    let dev_project = temp.join("spring-animation-dev-ios");
    nexa_cli::generate_dev_project(
        &example_path("spring_animation.nx"),
        "ios",
        &dev_project,
        "NexaSpringAnimation",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate iOS DevRuntime host");
    let sources = swift_sources(&dev_project.join("ios/NexaSpringAnimation"));
    let built = Command::new("xcrun")
        .args([
            "--sdk",
            "iphonesimulator",
            "swiftc",
            "-typecheck",
            "-sdk",
            sdk,
            "-target",
            "arm64-apple-ios16.0-simulator",
        ])
        .args(&sources)
        .output()
        .expect("Swift compiler should start for the iOS DevRuntime host");
    assert!(
        built.status.success(),
        "iOS DevRuntime host failed to type-check:\n{}\n{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );

    let split_view_dev_project = temp.join("adaptive-workspace-dev-ios");
    nexa_cli::generate_dev_project(
        &example_path("adaptive_workspace.nx"),
        "ios",
        &split_view_dev_project,
        "NexaAdaptiveWorkspace",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate iOS split-view DevRuntime host");
    let sources = swift_sources(&split_view_dev_project.join("ios/NexaAdaptiveWorkspace"));
    let built = Command::new("xcrun")
        .args([
            "--sdk",
            "iphonesimulator",
            "swiftc",
            "-typecheck",
            "-sdk",
            sdk,
            "-target",
            "arm64-apple-ios16.0-simulator",
        ])
        .args(&sources)
        .output()
        .expect("Swift compiler should start for the iOS split-view DevRuntime host");
    assert!(
        built.status.success(),
        "iOS split-view DevRuntime host failed to type-check:\n{}\n{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );

    let plugin_dev_project = temp.join("video-player-dev-ios");
    nexa_cli::generate_dev_project(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../plugins/video-player/tests/demo/app/App.nx"),
        "ios",
        &plugin_dev_project,
        "NexaVideoPlayerDemo",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate iOS DevRuntime host with class, event, and component plugin APIs");
    let sources = swift_sources(&plugin_dev_project.join("ios/NexaVideoPlayerDemo"));
    let built = Command::new("xcrun")
        .args([
            "--sdk",
            "iphonesimulator",
            "swiftc",
            "-typecheck",
            "-sdk",
            sdk,
            "-target",
            "arm64-apple-ios17.0-simulator",
        ])
        .args(&sources)
        .output()
        .expect("Swift compiler should start for the iOS plugin DevRuntime host");
    assert!(
        built.status.success(),
        "iOS plugin DevRuntime host failed to type-check:\n{}\n{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
}

#[test]
fn haptics_example_generates_native_calls_and_android_activity_binding() {
    let temp = TestProject::new("nexa-haptics-codegen");
    let ios = generate_example(&temp, "haptics", "ios");
    let swift = swift_sources(&ios.join("ios/NexaHaptics"))
        .iter()
        .map(|path| fs::read_to_string(path).expect("read generated Swift source"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(swift.contains("import UIKit"));
    assert!(swift.contains("UIImpactFeedbackGenerator(style: .light).impactOccurred()"));
    assert!(swift.contains("UINotificationFeedbackGenerator().notificationOccurred(.success)"));
    assert!(swift.contains("UISelectionFeedbackGenerator().selectionChanged()"));

    let android = generate_example(&temp, "haptics", "android");
    let kotlin = kotlin_sources(&android.join("android/app/src/main/java"))
        .iter()
        .map(|path| fs::read_to_string(path).expect("read generated Kotlin source"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(kotlin.contains("import androidx.compose.ui.platform.LocalContext"));
    assert!(kotlin.contains("NexaRuntime.bind(LocalContext.current)"));
    assert!(kotlin.contains(
        "NexaRuntimeCore.performHapticFeedback(android.view.HapticFeedbackConstants.KEYBOARD_TAP)"
    ));
    let core_runtime = fs::read_to_string(
        android.join("android/app/src/main/java/dev/nexa/core/NexaRuntimeCore.kt"),
    )
    .expect("read generated Android core runtime");
    assert!(core_runtime.contains("performHapticFeedback(feedbackConstant: Int)"));
}

#[test]
fn screen_orientation_generates_direct_native_calls_and_runtime_support() {
    let temp = TestProject::new("nexa-screen-orientation-codegen");
    let entry = temp.join("Orientation.nx");
    fs::write(
        &entry,
        r#"app Orientation {
    body {
        Column {
            Button("Portrait") { Screen.lockOrientation(mode: Portrait) }
            Button("Landscape") { Screen.lockOrientation(mode: Landscape) }
            Button("All") { Screen.lockOrientation(mode: All) }
        }
    }
}"#,
    )
    .expect("orientation fixture should be written");
    fs::write(
        temp.join("nexa.config.nx"),
        "config { app { orientation: \"portrait-phones\" } }",
    )
    .expect("write phone-only orientation policy");

    let ios = temp.join("orientation-ios");
    nexa_cli::generate_project(&entry, "ios", &ios, "NexaOrientation")
        .expect("iOS orientation project should generate");
    let swift = swift_sources(&ios.join("ios/NexaOrientation"))
        .iter()
        .map(|path| fs::read_to_string(path).expect("read generated Swift source"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(swift.contains("import UIKit"));
    assert!(swift.contains("NexaScreen.lockOrientation(\"Portrait\")"));
    assert!(swift.contains("NexaScreen.lockOrientation(\"Landscape\")"));
    assert!(swift.contains("NexaScreen.lockOrientation(\"All\")"));
    assert!(swift.contains("requestGeometryUpdate(.iOS(interfaceOrientations: mask))"));
    let plist = fs::read_to_string(ios.join("ios/NexaOrientation/Info.plist"))
        .expect("read generated iOS Info.plist");
    assert!(plist.contains("UIInterfaceOrientationLandscapeLeft"));
    assert!(plist.contains("UIInterfaceOrientationLandscapeRight"));
    if let Some(sdk) = Toolchain::ios_simulator_sdk_path() {
        let sources = swift_sources(&ios.join("ios/NexaOrientation"));
        let built = Command::new("xcrun")
            .args([
                "--sdk",
                "iphonesimulator",
                "swiftc",
                "-typecheck",
                "-sdk",
                sdk,
                "-target",
                "arm64-apple-ios17.0-simulator",
            ])
            .args(&sources)
            .output()
            .expect("Swift compiler should start for the orientation host");
        assert!(
            built.status.success(),
            "iOS orientation host failed to type-check:\n{}\n{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
    }

    let android = temp.join("orientation-android");
    nexa_cli::generate_project(&entry, "android", &android, "NexaOrientation")
        .expect("Android orientation project should generate");
    let kotlin = kotlin_sources(&android.join("android/app/src/main/java"))
        .iter()
        .map(|path| fs::read_to_string(path).expect("read generated Kotlin source"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(kotlin.contains("NexaRuntimeCore.lockOrientation(\"Portrait\")"));
    assert!(kotlin.contains("NexaRuntimeCore.lockOrientation(\"Landscape\")"));
    assert!(kotlin.contains("NexaRuntimeCore.lockOrientation(\"All\")"));
    assert!(kotlin.contains("import androidx.compose.ui.platform.LocalContext"));
    assert!(kotlin.contains("NexaRuntime.bind(LocalContext.current)"));
    let core_runtime = fs::read_to_string(
        android.join("android/app/src/main/java/dev/nexa/core/NexaRuntimeCore.kt"),
    )
    .expect("read generated Android core runtime");
    assert!(core_runtime.contains("lockOrientation(mode: String)"));
    assert!(core_runtime.contains("SCREEN_ORIENTATION_SENSOR_LANDSCAPE"));
    assert!(core_runtime.contains("applyConfiguredOrientation(activity: android.app.Activity)"));
    let activity = fs::read_to_string(
        android.join("android/app/src/main/java/com/nexa/nexaorientation/MainActivity.kt"),
    )
    .expect("read generated Android activity");
    assert!(activity.contains("applyConfiguredOrientation(this)"));
    assert!(activity.contains("onConfigurationChanged(newConfig: Configuration)"));
}

#[test]
fn generated_android_example_hosts_build_with_gradle_when_available() {
    if !Toolchain::should_run_native_builds() {
        eprintln!(
            "skipping Android example builds in default test tier (opt-in with NEXA_TEST_NATIVE_BUILDS=1 or NEXA_TEST_TIER=e2e)"
        );
        return;
    }

    let (Some(gradle), Some(sdk)) = (Toolchain::gradle(), Toolchain::android_sdk()) else {
        eprintln!("skipping Android example builds: Gradle or Android SDK is unavailable");
        return;
    };
    if !sdk.join("platforms/android-36/android.jar").is_file() {
        eprintln!("skipping Android example builds: Android API 36 is unavailable");
        return;
    }

    let temp = TestProject::new("nexa-native-examples-android");
    let project = generate_example(&temp, "showcase", "android");
    let java_root = project.join("android/app/src/main/java");
    for example in EXAMPLES
        .iter()
        .copied()
        .filter(|example| *example != "showcase")
    {
        let generated = generate_example(&temp, example, "android");
        let package_root = generated.join("android/app/src/main/java");
        copy_generated_kotlin(&package_root, &java_root);
    }
    let built = Command::new(gradle)
        .args([":app:assembleDebug"])
        .current_dir(project.join("android"))
        .output()
        .expect("Gradle should start when the Android SDK is available");
    assert!(
        built.status.success(),
        "generated Android sources for the example set failed to compile:\n{}\n{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );

    let dev_project = temp.join("spring-animation-dev-android");
    nexa_cli::generate_dev_project(
        &example_path("spring_animation.nx"),
        "android",
        &dev_project,
        "NexaSpringAnimation",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate Android DevRuntime host");
    let built = Command::new(gradle)
        .args([":app:assembleDebug"])
        .current_dir(dev_project.join("android"))
        .output()
        .expect("Gradle should start for the Android DevRuntime host");
    assert!(
        built.status.success(),
        "Android DevRuntime host failed to compile:\n{}\n{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );

    let plugin_dev_project = temp.join("video-player-dev-android");
    nexa_cli::generate_dev_project(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../plugins/video-player/tests/demo/app/App.nx"),
        "android",
        &plugin_dev_project,
        "NexaVideoPlayerDemo",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate Android DevRuntime host with class, event, and component plugin APIs");
    let built = Command::new(gradle)
        .args([":app:assembleDebug"])
        .current_dir(plugin_dev_project.join("android"))
        .output()
        .expect("Gradle should start for the Android plugin DevRuntime host");
    assert!(
        built.status.success(),
        "Android plugin DevRuntime host failed to compile:\n{}\n{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );

    let split_view_dev_project = temp.join("adaptive-workspace-dev-android");
    nexa_cli::generate_dev_project(
        &example_path("adaptive_workspace.nx"),
        "android",
        &split_view_dev_project,
        "NexaAdaptiveWorkspace",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate Android split-view DevRuntime host");
    let built = Command::new(gradle)
        .args([":app:assembleDebug"])
        .current_dir(split_view_dev_project.join("android"))
        .output()
        .expect("Gradle should start for the Android split-view DevRuntime host");
    assert!(
        built.status.success(),
        "Android split-view DevRuntime host failed to compile:\n{}\n{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
}

#[test]
fn permission_access_states_generate_buildable_ios_and_android_hosts() {
    let project = TestProject::new("nexa-permission-access-states");
    let entry = project.join("App.nx");
    fs::write(
        &entry,
        r#"app PermissionAccessStates {
    state photoStatus: PermissionStatus = PermissionStatus.notDetermined
    state notificationStatus: PermissionStatus = PermissionStatus.notDetermined
    body {
        OnAppear async {
            photoStatus = await Permissions.request(permission: Permission.Photos)
            notificationStatus = await Permissions.status(permission: Permission.Notifications)
        }
        Text("Photos: \(photoStatus)")
        Text("Notifications: \(notificationStatus)")
    }
}"#,
    )
    .expect("write permission state example");
    fs::write(
        project.join("nexa.config.nx"),
        "config { permissions { photos: \"Choose the photos used for your profile.\", notifications: \"Show order updates as notifications.\" } }\n",
    )
    .expect("write photo permission purpose");

    let ios = project.join("ios");
    nexa_cli::generate_project(&entry, "ios", &ios, "NexaPermissionStates")
        .expect("generate iOS permission host");
    let swift_sources = swift_sources(&ios.join("ios/NexaPermissionStates"));
    let swift = swift_sources
        .iter()
        .map(|path| fs::read_to_string(path).expect("read generated Swift"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(swift.contains("case limited"));
    assert!(swift.contains("case provisional"));
    assert!(swift.contains("case .limited: return .limited"));
    assert!(swift.contains("case .provisional: return .provisional"));
    if let Some(sdk) = Toolchain::ios_simulator_sdk_path() {
        let built = Command::new("xcrun")
            .args([
                "--sdk",
                "iphonesimulator",
                "swiftc",
                "-typecheck",
                "-sdk",
                sdk,
                "-target",
                "arm64-apple-ios16.0-simulator",
            ])
            .args(swift_sources)
            .output()
            .expect("Swift compiler should start for the permission host");
        assert!(
            built.status.success(),
            "iOS permission host failed to type-check:\n{}\n{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
    }

    let android = project.join("android");
    nexa_cli::generate_project(&entry, "android", &android, "NexaPermissionStates")
        .expect("generate Android permission host");
    let manifest = fs::read_to_string(android.join("android/app/src/main/AndroidManifest.xml"))
        .expect("read generated Android manifest");
    assert!(manifest.contains("android.permission.READ_MEDIA_VISUAL_USER_SELECTED"));
    let kotlin_permissions_path = kotlin_sources(&android)
        .into_iter()
        .find(|path| {
            Path::new(path)
                .file_name()
                .is_some_and(|name| name == "NexaGenerated_permissions.kt")
        })
        .expect("find generated Kotlin permission API");
    let kotlin_permissions =
        fs::read_to_string(kotlin_permissions_path).expect("read generated Kotlin permission API");
    assert!(kotlin_permissions.contains("NexaPermissionStatus.limited"));
    assert!(kotlin_permissions.contains("NexaPermissionStatus.permanentlyDenied"));
    build_android_debug_if_available(&android, "Android permission host");
}

#[test]
fn generated_android_file_api_example_compiles_when_native_builds_are_enabled() {
    if !Toolchain::should_run_native_builds() {
        eprintln!(
            "skipping Android file API build in default test tier (opt-in with NEXA_TEST_NATIVE_BUILDS=1 or NEXA_TEST_TIER=e2e)"
        );
        return;
    }

    let (Some(gradle), Some(sdk)) = (Toolchain::gradle(), Toolchain::android_sdk()) else {
        eprintln!("skipping Android file API build: Gradle or Android SDK is unavailable");
        return;
    };
    if !sdk.join("platforms/android-36/android.jar").is_file() {
        eprintln!("skipping Android file API build: Android API 36 is unavailable");
        return;
    }

    let temp = TestProject::new("nexa-file-api-android");
    let project = generate_example(&temp, "file_api", "android");
    let built = Command::new(gradle)
        .args([":app:assembleDebug"])
        .current_dir(project.join("android"))
        .output()
        .expect("Gradle should start for the Android file API example");
    assert!(
        built.status.success(),
        "generated Android File API example failed to compile:\n{}\n{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
}

#[test]
fn generated_network_cache_policy_aot_and_dev_hosts_compile_when_native_toolchains_are_available() {
    let temp = TestProject::new("nexa-network-cache-policy-android");
    let android_aot = generate_example(&temp, "network_caching", "android");
    build_android_debug_if_available(&android_aot, "Android network cache-policy AOT example");

    let dev_source = temp.join("network-cache-policy-dev-source");
    fs::create_dir_all(&dev_source).expect("create network cache-policy DevRuntime source");
    fs::copy(
        example_path("network_caching.nx"),
        dev_source.join("App.nx"),
    )
    .expect("copy network cache-policy DevRuntime app");
    fs::copy(
        example_path("component-parity/nexa.config.nx"),
        dev_source.join("nexa.config.nx"),
    )
    .expect("copy native DevRuntime project config");

    let ios_dev = temp.join("network-cache-policy-dev-ios");
    nexa_cli::generate_dev_project(
        &dev_source.join("App.nx"),
        "ios",
        &ios_dev,
        "NexaNetworkCachePolicyDev",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate iOS network cache-policy DevRuntime host");
    if let Some(sdk) = Toolchain::ios_simulator_sdk_path() {
        let built = Command::new("xcrun")
            .args([
                "--sdk",
                "iphonesimulator",
                "swiftc",
                "-typecheck",
                "-sdk",
                sdk,
                "-target",
                "arm64-apple-ios16.0-simulator",
            ])
            .args(swift_sources(
                &ios_dev.join("ios/NexaNetworkCachePolicyDev"),
            ))
            .output()
            .expect("Swift compiler should start for the network cache-policy DevRuntime host");
        assert!(
            built.status.success(),
            "iOS network cache-policy DevRuntime host failed to type-check:\n{}\n{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
    }

    let android_dev = temp.join("network-cache-policy-dev-android");
    nexa_cli::generate_dev_project(
        &dev_source.join("App.nx"),
        "android",
        &android_dev,
        "NexaNetworkCachePolicyDev",
        "ws://127.0.0.1:43210",
        "0123456789abcdef0123456789abcdef",
    )
    .expect("generate Android network cache-policy DevRuntime host");
    build_android_debug_if_available(&android_dev, "Android network cache-policy DevRuntime host");
}

fn example_app_dir(example: &str) -> String {
    let mut name = String::from("Nexa");
    for part in example.split('_') {
        let mut characters = part.chars();
        if let Some(first) = characters.next() {
            name.push_str(&first.to_uppercase().collect::<String>());
            name.extend(characters);
        }
    }
    name
}

fn swift_sources(root: &Path) -> Vec<String> {
    let mut sources = Vec::new();
    collect_swift_sources(root, &mut sources);
    sources.sort();
    sources
}

fn kotlin_sources(root: &Path) -> Vec<String> {
    let mut sources = Vec::new();
    collect_kotlin_sources(root, &mut sources);
    sources.sort();
    sources
}

fn collect_kotlin_sources(root: &Path, sources: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_kotlin_sources(&path, sources);
        } else if path.extension().is_some_and(|extension| extension == "kt") {
            sources.push(path.to_string_lossy().into_owned());
        }
    }
}

fn collect_swift_sources(root: &Path, sources: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_swift_sources(&path, sources);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "swift")
        {
            sources.push(path.to_string_lossy().into_owned());
        }
    }
}
