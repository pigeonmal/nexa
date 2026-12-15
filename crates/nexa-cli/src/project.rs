//! Native project bundle generation.
//!
//! This module deliberately owns only project scaffolding. The compiler and
//! backends continue to own parsing, semantic analysis, and native source
//! generation. Command orchestration stays here while deterministic templates
//! and optional plugin emission live in child modules, so host projects can
//! evolve without adding a runtime or coupling build files to the IR.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

use nexa_backend_kotlin::KotlinBackend;
use nexa_backend_swift::SwiftBackend;
use nexa_compiler::{CompileWarning, Target, WarningCode};
use nexa_ir::{Module, TextFontStyle, system_icons::SHARED_ICONS};

use crate::{cache, config, config::ProjectConfig};

mod assets;
mod dev_catalog;
mod file_ops;
pub mod plan;
use self::plan::ProjectPlan;
mod localization;
mod pbxproj;
pub(crate) mod plugin_package;
mod plugins;
mod templates;
pub mod writers;

static NEXT_DEV_MODULE_REVISION: AtomicU64 = AtomicU64::new(1);
const IOS_OTA_RUNTIME_MINIMUM_OS_VERSION: &str = "15.0";

/// Which Rust runtime the generated host links. OTA hosts additionally compile
/// the signed update store; Dev hosts use the runtime's default feature set and
/// keep the update-store adapters out of the build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RuntimeArtifactMode {
    Dev,
    Ota,
}

impl RuntimeArtifactMode {
    fn features(self) -> &'static [&'static str] {
        match self {
            Self::Dev => &[],
            Self::Ota => &["ota-store"],
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Dev => "Dev",
            Self::Ota => "OTA",
        }
    }
}

/// Builds the mode-specific Rust runtime artifact that OTA- and Dev-generated
/// native projects link. Project generation remains deterministic and
/// toolchain-free; the release/dev commands call this only after validating and
/// writing a host plan.
pub(crate) fn build_runtime_artifacts(
    output: &Path,
    app_name: &str,
    platform: &str,
    mode: RuntimeArtifactMode,
) -> Result<(), String> {
    if !matches!(platform, "ios" | "android" | "all") {
        return Err(format!(
            "unsupported {} runtime platform `{platform}`",
            mode.label()
        ));
    }
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .ok_or_else(|| {
            format!(
                "cannot locate the Nexa workspace for the {} runtime build",
                mode.label()
            )
        })?
        .to_path_buf();
    let cargo_target_dir = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(path) => {
            let path = PathBuf::from(path);
            if path.is_absolute() {
                path
            } else {
                workspace.join(path)
            }
        }
        None => workspace.join("target"),
    };

    if matches!(platform, "android" | "all") {
        let ndk = android_ndk_path()?;
        let host_tag = match std::env::consts::OS {
            "macos" => "darwin-x86_64",
            "linux" => "linux-x86_64",
            other => {
                return Err(format!(
                    "Android OTA runtime build is unsupported on `{other}`"
                ));
            }
        };
        let ndk_bin = ndk
            .join("toolchains/llvm/prebuilt")
            .join(host_tag)
            .join("bin");
        let cpp_root = output.join("android/app/src/main/cpp");
        for (target, abi, compiler) in [
            (
                "aarch64-linux-android",
                "arm64-v8a",
                "aarch64-linux-android21-clang",
            ),
            (
                "x86_64-linux-android",
                "x86_64",
                "x86_64-linux-android21-clang",
            ),
        ] {
            let linker = ndk_bin.join(compiler);
            if !linker.is_file() {
                return Err(format!(
                    "Android {} runtime needs the NDK compiler {}; install NDK 28.2.13676358 or set ANDROID_NDK_HOME",
                    mode.label(),
                    linker.display()
                ));
            }
            let arch_name = target.replace('-', "_");
            let envs = vec![
                (
                    format!("CARGO_TARGET_{}_LINKER", arch_name.to_ascii_uppercase()),
                    linker.to_string_lossy().into_owned(),
                ),
                (
                    format!("CC_{arch_name}"),
                    ndk_bin
                        .join(compiler.replace("21-clang", "24-clang"))
                        .to_string_lossy()
                        .into_owned(),
                ),
                (
                    format!("AR_{arch_name}"),
                    ndk_bin.join("llvm-ar").to_string_lossy().into_owned(),
                ),
            ];
            let cc = PathBuf::from(&envs[1].1);
            if !cc.is_file() {
                return Err(format!("Android NDK compiler is missing: {}", cc.display()));
            }
            let archive =
                build_runtime_archive(&workspace, &cargo_target_dir, target, &envs, mode)?;
            let destination = cpp_root
                .join("nexa-runtime")
                .join(abi)
                .join("libnexa_runtime_ffi.a");
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("{}: {error}", parent.display()))?;
            }
            fs::copy(&archive, &destination).map_err(|error| {
                format!(
                    "copy Android {} runtime {} to {}: {error}",
                    mode.label(),
                    archive.display(),
                    destination.display()
                )
            })?;
        }
    }

    if matches!(platform, "ios" | "all") {
        let app_directory = output.join("ios").join(app_name);
        let build_directory = app_directory.join(".nexa-runtime-build");
        // AWS-LC's C build otherwise picks the current SDK's deployment target
        // (27.2 here), while Rust's iOS target links with its older default
        // (10.0). The generated runtime framework declares iOS 15 as its
        // minimum, so compile both slices against that same floor.
        let ios_environment = ios_runtime_build_environment();
        let device_archive = build_runtime_archive(
            &workspace,
            &cargo_target_dir,
            "aarch64-apple-ios",
            &ios_environment,
            mode,
        )?;
        let simulator_archive = build_runtime_archive(
            &workspace,
            &cargo_target_dir,
            "aarch64-apple-ios-sim",
            &ios_environment,
            mode,
        )?;
        if build_directory.exists() {
            fs::remove_dir_all(&build_directory)
                .map_err(|error| format!("{}: {error}", build_directory.display()))?;
        }
        let device_framework = build_directory.join("device/NexaRuntimeFFI.framework");
        let simulator_framework = build_directory.join("simulator/NexaRuntimeFFI.framework");
        for (framework, archive) in [
            (&device_framework, &device_archive),
            (&simulator_framework, &simulator_archive),
        ] {
            fs::create_dir_all(framework.join("Headers"))
                .map_err(|error| format!("{}: {error}", framework.display()))?;
            fs::create_dir_all(framework.join("Modules"))
                .map_err(|error| format!("{}: {error}", framework.display()))?;
            fs::copy(archive, framework.join("NexaRuntimeFFI"))
                .map_err(|error| format!("{}: {error}", framework.display()))?;
            fs::copy(
                workspace.join("crates/nexa-runtime-ffi/include/nexa_runtime_ffi.h"),
                framework.join("Headers/nexa_runtime_ffi.h"),
            )
            .map_err(|error| format!("{}: {error}", framework.display()))?;
            fs::write(
                framework.join("Modules/module.modulemap"),
                "framework module NexaRuntimeFFI {\n  umbrella header \"nexa_runtime_ffi.h\"\n  export *\n}\n",
            )
            .map_err(|error| format!("{}: {error}", framework.display()))?;
            fs::write(
                framework.join("Info.plist"),
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\"><plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>NexaRuntimeFFI</string><key>CFBundleIdentifier</key><string>dev.nexa.runtimeffi</string><key>CFBundleName</key><string>NexaRuntimeFFI</string><key>CFBundlePackageType</key><string>FMWK</string><key>CFBundleVersion</key><string>1</string><key>MinimumOSVersion</key><string>{IOS_OTA_RUNTIME_MINIMUM_OS_VERSION}</string></dict></plist>\n"
                ),
            )
            .map_err(|error| format!("{}: {error}", framework.display()))?;
        }
        let xcframework = app_directory.join("NexaRuntime.xcframework");
        if xcframework.exists() {
            fs::remove_dir_all(&xcframework)
                .map_err(|error| format!("{}: {error}", xcframework.display()))?;
        }
        let mut command = Command::new("xcodebuild");
        command
            .args(["-create-xcframework", "-framework"])
            .arg(&simulator_framework)
            .arg("-framework")
            .arg(&device_framework)
            .arg("-output")
            .arg(&xcframework);
        run_ota_command(command, "create NexaRuntime.xcframework")?;
        fs::remove_dir_all(&build_directory)
            .map_err(|error| format!("{}: {error}", build_directory.display()))?;
    }
    Ok(())
}

fn ios_runtime_build_environment() -> [(String, String); 1] {
    [(
        "IPHONEOS_DEPLOYMENT_TARGET".to_owned(),
        IOS_OTA_RUNTIME_MINIMUM_OS_VERSION.to_owned(),
    )]
}

fn android_ndk_path() -> Result<PathBuf, String> {
    for variable in ["ANDROID_NDK_HOME", "ANDROID_NDK_ROOT"] {
        if let Some(path) = std::env::var_os(variable).map(PathBuf::from)
            && path.join("toolchains/llvm/prebuilt").is_dir()
        {
            return Ok(path);
        }
    }
    let sdk = std::env::var_os("ANDROID_HOME")
        .or_else(|| std::env::var_os("ANDROID_SDK_ROOT"))
        .map(PathBuf::from)
        .ok_or("set ANDROID_HOME or ANDROID_NDK_HOME to build the Android portable runtime")?;
    let ndk = sdk.join("ndk/28.2.13676358");
    if ndk.join("toolchains/llvm/prebuilt").is_dir() {
        Ok(ndk)
    } else {
        Err(format!(
            "Android portable runtime requires NDK 28.2.13676358 under {}; install it or set ANDROID_NDK_HOME",
            ndk.display()
        ))
    }
}

fn build_runtime_archive(
    workspace: &Path,
    target_dir: &Path,
    target: &str,
    environment: &[(String, String)],
    mode: RuntimeArtifactMode,
) -> Result<PathBuf, String> {
    let target_libdir = Command::new("rustc")
        .args(["--print", "target-libdir", "--target", target])
        .output()
        .map_err(|error| format!("find Rust target `{target}`: {error}"))?;
    let target_libdir = String::from_utf8_lossy(&target_libdir.stdout)
        .trim()
        .to_owned();
    let standard_installed = fs::read_dir(&target_libdir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .any(|entry| {
            entry.file_name().to_string_lossy().starts_with("libcore-")
                && entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "rlib")
        });
    let rust_src = Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()
        .map_err(|error| format!("find Rust sysroot: {error}"))?;
    let sysroot = PathBuf::from(String::from_utf8_lossy(&rust_src.stdout).trim());
    let rust_std_sources = sysroot.join("lib/rustlib/src/rust/library/std/Cargo.toml");
    if !standard_installed && !rust_std_sources.is_file() {
        return Err(format!(
            "Rust target `{target}` is not installed and rust-src is unavailable; install the target or rust-src explicitly"
        ));
    }

    let run_build = |build_std: bool| -> Result<std::process::Output, String> {
        let mut command = Command::new("cargo");
        if build_std {
            command.args(["-Z", "build-std=std,panic_abort"]);
            command.env("RUSTC_BOOTSTRAP", "1");
        }
        command.args([
            "build",
            "--locked",
            "--manifest-path",
            workspace.join("Cargo.toml").to_string_lossy().as_ref(),
            "-p",
            "nexa-runtime-ffi",
            "--target",
            target,
            "--release",
        ]);
        if !mode.features().is_empty() {
            command.arg("--features").arg(mode.features().join(","));
        }
        command
            .current_dir(workspace)
            .env("CARGO_TARGET_DIR", target_dir)
            .envs(environment.iter().map(|(key, value)| (key, value)));
        command.output().map_err(|error| {
            format!(
                "run Rust {} runtime build for `{target}`: {error}",
                mode.label()
            )
        })
    };
    let output = run_build(!standard_installed)?;
    if !output.status.success() {
        return Err(format!(
            "Rust {} runtime build for `{target}` failed:\n{}{}",
            mode.label(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let archive = target_dir
        .join(target)
        .join("release/libnexa_runtime_ffi.a");
    if !archive.is_file() {
        return Err(format!(
            "Rust {} runtime build succeeded but did not create {}",
            mode.label(),
            archive.display()
        ));
    }
    Ok(archive)
}

fn run_ota_command(mut command: Command, label: &str) -> Result<(), String> {
    let output = command
        .output()
        .map_err(|error| format!("run {label}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{label} failed:\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

fn report_warnings(warnings: &[CompileWarning], deny_warnings: bool) -> Result<(), String> {
    for warning in warnings {
        eprintln!("{warning}");
    }
    if deny_warnings && !warnings.is_empty() {
        return Err(format!("{} warning(s) treated as errors", warnings.len()));
    }
    Ok(())
}

fn deduplicate_warnings(warnings: Vec<CompileWarning>) -> Vec<CompileWarning> {
    let mut seen = std::collections::HashSet::new();
    warnings
        .into_iter()
        .filter(|warning| seen.insert(warning.to_string()))
        .collect()
}

pub(crate) fn validate_permission_configuration(
    module: &Module,
    packages: &[plugin_package::PluginPackage],
    config: &ProjectConfig,
    config_path: &Path,
    target: Target,
) -> Result<Vec<CompileWarning>, String> {
    let facts = nexa_ir::facts::ModuleFacts::analyze(module).permissions;
    let reachable_plugins = module
        .plugins
        .iter()
        .map(|plugin| plugin.namespace.as_str())
        .collect::<std::collections::HashSet<_>>();
    let permission_names = |permission: nexa_ir::Permission| match target {
        Target::Swift => config::ios_usage_description_keys(permission).to_vec(),
        Target::Kotlin => config::android_permission_names(permission).to_vec(),
        Target::All => config::ios_usage_description_keys(permission)
            .iter()
            .chain(config::android_permission_names(permission))
            .copied()
            .collect(),
    };
    let plugin_declares_permission = |permission: nexa_ir::Permission| {
        let ios_names = config::ios_usage_description_keys(permission);
        let android_names = config::android_permission_names(permission);
        packages.iter().any(|package| {
            reachable_plugins.contains(package.namespace.as_str())
                && match target {
                    Target::Swift => package
                        .artifacts
                        .ios_usage_descriptions
                        .iter()
                        .any(|(key, _)| ios_names.contains(&key.as_str())),
                    Target::Kotlin => package
                        .artifacts
                        .android_permissions
                        .iter()
                        .any(|name| android_names.contains(&name.as_str())),
                    Target::All => {
                        (ios_names.is_empty()
                            || package
                                .artifacts
                                .ios_usage_descriptions
                                .iter()
                                .any(|(key, _)| ios_names.contains(&key.as_str())))
                            && (android_names.is_empty()
                                || package
                                    .artifacts
                                    .android_permissions
                                    .iter()
                                    .any(|name| android_names.contains(&name.as_str())))
                    }
                }
        })
    };
    let configured = config
        .permissions()
        .map(|(permission, _)| *permission)
        .collect::<std::collections::HashSet<_>>();
    let required = match target {
        Target::Swift => &facts.requested,
        Target::Kotlin => &facts.used,
        Target::All => &facts.used,
    };
    for permission in required {
        if permission_names(*permission).is_empty()
            || configured.contains(permission)
            || plugin_declares_permission(*permission)
        {
            continue;
        }
        return Err(format!(
            "{}: permission `{}` is used but its native requirement `{}` is missing; add `{}: \"...\"` under `permissions` or declare it in the reachable plugin manifest",
            config_path.display(),
            config::permission_name(*permission),
            permission_names(*permission)[0],
            config::permission_name(*permission),
        ));
    }

    let mut warnings = Vec::new();
    if facts.dynamic {
        warnings.push(
            CompileWarning::new(
                Default::default(),
                "permission is selected at runtime, so Nexa cannot verify that every possible native permission is declared",
            )
            .with_code(WarningCode::DYNAMIC_PERMISSION)
            .with_file(config_path.display().to_string()),
        );
    }
    if !facts.dynamic {
        for (permission, _) in config.permissions() {
            if facts.used.contains(permission)
                || plugin_declares_permission(*permission)
                || permission_names(*permission).is_empty()
            {
                continue;
            }
            let message = format!(
                "permission `{}` is declared but unused by this target and its reachable native plugins",
                config::permission_name(*permission)
            );
            warnings.push(
                CompileWarning::new(
                    config.permission_span(*permission).unwrap_or_default(),
                    message,
                )
                .with_code(WarningCode::UNUSED_PERMISSION)
                .with_file(config_path.display().to_string()),
            );
        }
    }
    Ok(warnings)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProjectTarget {
    Ios,
    Android,
    All,
}

#[derive(Clone, Debug)]
pub(crate) struct DevSessionConfig {
    pub(crate) server_url: String,
    pub(crate) session_token: String,
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    run_with_summary(args, true)
}

pub(crate) fn run_quiet(args: &[String]) -> Result<(), String> {
    run_with_summary(args, false)
}

fn run_with_summary(args: &[String], print_summary: bool) -> Result<(), String> {
    let mut input = None;
    let mut output = None;
    let mut name = None;
    let mut target = ProjectTarget::All;
    let mut deny_warnings = false;
    let mut locked = false;
    let mut execute_tests = false;
    let mut subset_icon_fonts = false;
    let mut ota_host = false;
    let mut flavor = None;
    let mut arch = None;
    let mut dev_server_url = None;
    let mut dev_session_token = None;
    let mut cursor = 0;
    while cursor < args.len() {
        match args[cursor].as_str() {
            "--deny-warnings" => deny_warnings = true,
            "--locked" => locked = true,
            "--execute-tests" => execute_tests = true,
            "--subset-icon-fonts" => subset_icon_fonts = true,
            "--host-mode" => {
                cursor += 1;
                let mode = args.get(cursor).ok_or("`--host-mode` requires a value")?;
                match mode.as_str() {
                    "ota" => ota_host = true,
                    "aot" => ota_host = false,
                    _ => {
                        return Err(format!(
                            "unsupported host mode `{mode}`; expected `aot` or `ota`"
                        ));
                    }
                }
            }
            "--dev-server-url" => {
                cursor += 1;
                dev_server_url = Some(
                    args.get(cursor)
                        .ok_or("`--dev-server-url` requires a URL")?
                        .clone(),
                );
            }
            "--dev-session-token" => {
                cursor += 1;
                dev_session_token = Some(
                    args.get(cursor)
                        .ok_or("`--dev-session-token` requires a token")?
                        .clone(),
                );
            }
            "--staging" => flavor = Some("staging".to_owned()),
            "--flavor" => {
                cursor += 1;
                flavor = Some(
                    args.get(cursor)
                        .ok_or("`--flavor` requires a name")?
                        .clone(),
                );
            }
            "--arch" => {
                cursor += 1;
                arch = Some(
                    args.get(cursor)
                        .ok_or("`--arch` requires an architecture")?
                        .clone(),
                );
            }
            "--target" | "-t" => {
                cursor += 1;
                target = match args.get(cursor).map(String::as_str) {
                    Some("ios") | Some("swift") => ProjectTarget::Ios,
                    Some("android") | Some("kotlin") => ProjectTarget::Android,
                    Some("all") => ProjectTarget::All,
                    Some(value) => {
                        return Err(format!(
                            "unknown target `{value}`; expected `ios`, `android`, or `all`"
                        ));
                    }
                    None => return Err("`--target` requires `ios`, `android`, or `all`".to_owned()),
                };
            }
            "--out" | "--output" | "-o" => {
                cursor += 1;
                output = Some(PathBuf::from(
                    args.get(cursor).ok_or("`--out` requires a directory")?,
                ));
            }
            "--name" | "-n" => {
                cursor += 1;
                name = Some(
                    args.get(cursor)
                        .ok_or("`--name` requires an app name")?
                        .clone(),
                );
            }
            option if option.starts_with('-') => return Err(format!("unknown option `{option}`")),
            value if input.is_none() => input = Some(PathBuf::from(value)),
            value => return Err(format!("unexpected argument `{value}`")),
        }
        cursor += 1;
    }

    let input = input.ok_or("usage: nexa generate <source.nx> [--target <ios|android|all>] [--out <directory>] [--name <AppName>] [--deny-warnings]")?;
    let dev_session = match (dev_server_url, dev_session_token) {
        (Some(server_url), Some(session_token))
            if server_url.starts_with("ws://127.0.0.1:") && !session_token.is_empty() =>
        {
            Some(DevSessionConfig {
                server_url,
                session_token,
            })
        }
        (None, None) => None,
        (Some(_), Some(_)) => {
            return Err("dev runtime requires a loopback `ws://127.0.0.1:<port>` URL and a non-empty session token".to_owned());
        }
        _ => {
            return Err(
                "`--dev-server-url` and `--dev-session-token` must be supplied together".to_owned(),
            );
        }
    };
    if ota_host && dev_session.is_some() {
        return Err("OTA host mode cannot be combined with a DevRuntime session".to_owned());
    }
    let output = output.unwrap_or_else(|| {
        let stem = input
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("nexa-app");
        input.with_file_name(format!("{stem}-project"))
    });

    let inferred_name = source_app_name(&input).unwrap_or_else(|| "NexaApp".to_owned());
    let requested_name = name.as_deref().unwrap_or(&inferred_name);
    let app_name = type_name(requested_name);
    if app_name.is_empty() {
        return Err("`--name` must contain at least one letter or digit".to_owned());
    }
    let project_target = match target {
        ProjectTarget::Ios => "project-ios",
        ProjectTarget::Android => "project-android",
        ProjectTarget::All => "project-all",
    };
    let project_target = if let Some(flavor) = &flavor {
        format!("{project_target}-flavor-{flavor}")
    } else {
        project_target.to_owned()
    };
    let project_target = if let Some(arch) = &arch {
        format!("{project_target}-arch-{arch}")
    } else {
        project_target
    };
    let project_target = if dev_session.is_some() {
        format!("{project_target}-dev-runtime")
    } else {
        project_target
    };
    let project_target = if ota_host {
        format!("{project_target}-ota-host")
    } else {
        project_target
    };
    let project_target = if subset_icon_fonts {
        format!("{project_target}-subset-icon-fonts")
    } else {
        project_target
    };
    let project_root = input.parent().unwrap_or_else(|| Path::new("."));
    let config_path = input
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("nexa.config.nx");
    let app_images_path = project_root.join("assets/images");
    let app_fonts_path = project_root.join("assets/fonts");
    let app_icons_path = project_root.join("assets/icons");
    let translations_path = project_root.join("locales/translations.json");
    let existing_config = config_path.is_file();
    let project_cache_checked = !execute_tests && dev_session.is_none() && existing_config;
    let dependencies = config::load_plugin_dependencies(&config_path)?;
    let resolved_dependencies = crate::dependencies::resolve(project_root, &dependencies)?;
    crate::dependencies::sync_lock(
        project_root,
        !dependencies.is_empty(),
        &resolved_dependencies.lock_file,
        locked,
    )?;
    let plugin_roots = &resolved_dependencies.plugin_roots;
    let plugin_definitions = config::load_plugin_definitions(&input, plugin_roots)?;
    let project_config = if existing_config {
        Some(ProjectConfig::parse_file(
            &config_path,
            &plugin_definitions,
            &app_name,
        )?)
    } else {
        None
    };
    let mut extra_cache_files = vec![
        config_path.as_path(),
        app_images_path.as_path(),
        app_fonts_path.as_path(),
        app_icons_path.as_path(),
        translations_path.as_path(),
    ];
    if let Some(repository) = project_config
        .as_ref()
        .and_then(|config| config.ota_repository.as_ref())
    {
        extra_cache_files.push(repository.trusted_root_path.as_path());
    }
    let sorted_plugin_roots = plugin_roots
        .iter()
        .map(|(package_id, path)| (package_id.clone(), path.clone()))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut cache_key = cache::key_with_extra_and_roots(
        &input,
        &project_target,
        &extra_cache_files,
        &sorted_plugin_roots,
    )
    .map_err(|error| format!("project cache: {error}"))?;
    if !execute_tests
        && dev_session.is_none()
        && project_config.as_ref().is_some_and(|config| {
            let config = match &flavor {
                Some(flavor) => match config.with_flavor(flavor) {
                    Ok(config) => config,
                    Err(_) => return false,
                },
                None => config.clone(),
            };
            project_cache_is_current(&output, &app_name, target, &cache_key, &config, ota_host)
        })
    {
        let cached_warnings = cache::restore_warnings(&input, &cache_key)
            .map_err(|error| format!("project cache: {error}"))?;
        if let Some(warnings) = cached_warnings {
            for warning in &warnings {
                eprintln!("{warning}");
            }
            if deny_warnings && !warnings.is_empty() {
                return Err(format!("{} warning(s) treated as errors", warnings.len()));
            }
            if print_summary {
                println!("generated {} (cache hit)", output.display());
            }
            return Ok(());
        }
    }

    let targets: &[Target] = match target {
        ProjectTarget::Ios => &[Target::Swift],
        ProjectTarget::Android => &[Target::Kotlin],
        ProjectTarget::All => &[Target::Swift, Target::Kotlin],
    };
    let compilations = if dev_session.is_some() {
        nexa_compiler::compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &input,
            targets,
            plugin_roots,
        )
    } else {
        nexa_compiler::compile_file_with_warnings_for_targets_and_plugin_roots(
            &input,
            targets,
            plugin_roots,
        )
    }
    .map_err(|error| error.to_string())?;
    // OTA projects embed the exact same portable program that the update
    // builder emits. Compile it before touching generated host files so an
    // unsupported portable construct cannot leave a half-switched project.
    let ota_baseline = if ota_host {
        let source =
            fs::read_to_string(&input).map_err(|error| format!("{}: {error}", input.display()))?;
        Some(
            nexa_compiler::compile_portable(&source)
                .map_err(|error| format!("OTA host baseline is not portable: {error}"))?
                .encode()
                .map_err(|error| format!("encode OTA host baseline: {error}"))?,
        )
    } else {
        None
    };
    if execute_tests {
        let Some(compilation) = compilations.first() else {
            return Err("no compilation target was selected for in-language tests".to_owned());
        };
        crate::commands::report_in_language_tests(&compilation.tests, &input)?;
    }
    let mut warnings = Vec::new();
    let compiled = targets
        .iter()
        .copied()
        .zip(compilations)
        .map(|(target, compilation)| -> Result<_, String> {
            warnings.extend(compilation.warnings);
            let packages = if dev_session.is_some() {
                plugin_package::packages_for_dev_with_dependencies(
                    &compilation.plugins,
                    &dependencies,
                    plugin_roots,
                )?
            } else {
                plugin_package::packages_for_module(&compilation.plugins, &compilation.module)
            };
            Ok((target, compilation.module, packages))
        })
        .collect::<Result<Vec<_>, String>>()?;

    let mut project_config = match project_config {
        Some(config) => config,
        None => match ProjectConfig::from_defaults(&plugin_definitions, &app_name) {
            Ok(config) => config,
            Err(error) => {
                write_if_changed(&config_path, &config::render_template(&plugin_definitions))?;
                return Err(format!(
                    "{error}; edit {} and run `nexa dev` again",
                    config_path.display()
                ));
            }
        },
    };
    if !existing_config {
        write_if_changed(&config_path, &project_config.render())?;
        cache_key = cache::key_with_extra_and_roots(
            &input,
            &project_target,
            &[
                config_path.as_path(),
                app_images_path.as_path(),
                app_fonts_path.as_path(),
                app_icons_path.as_path(),
                translations_path.as_path(),
            ],
            &sorted_plugin_roots,
        )
        .map_err(|error| format!("project cache: {error}"))?;
    }
    if let Some(flavor) = &flavor {
        project_config = project_config.with_flavor(flavor)?;
    }
    if let Some(arch) = &arch {
        let target = match target {
            ProjectTarget::Ios => "ios",
            ProjectTarget::Android => "android",
            ProjectTarget::All => "all",
        };
        project_config.set_arch_override(arch, target)?;
    }
    let font_catalog = assets::load_font_catalog(project_root, &project_config.font_families)?;
    for (_, module, _) in &compiled {
        validate_font_family_references(module, &font_catalog)?;
    }
    let generation_context = ProjectGenerationContext {
        config: &project_config,
        font_catalog: &font_catalog,
        subset_icon_fonts: subset_icon_fonts && dev_session.is_none(),
        ota_baseline: ota_baseline.as_deref(),
    };

    for (compile_target, module, packages) in &compiled {
        warnings.extend(validate_permission_configuration(
            module,
            packages,
            &project_config,
            &config_path,
            *compile_target,
        )?);
    }
    let warnings = deduplicate_warnings(warnings);
    report_warnings(&warnings, deny_warnings)?;

    for (compile_target, _, packages) in &compiled {
        if *compile_target == Target::Kotlin {
            let requirements = packages
                .iter()
                .map(|plugin| (plugin.namespace.as_str(), plugin.artifacts.android_min_sdk))
                .collect::<Vec<_>>();
            project_config.validate_android_plugin_minimums(&requirements)?;
        }
    }

    fs::create_dir_all(&output).map_err(|error| format!("{}: {error}", output.display()))?;

    let mut generated_targets = Vec::new();
    for (compile_target, module, packages) in compiled {
        match compile_target {
            Target::Swift => {
                generate_ios(
                    &output,
                    project_root,
                    &app_name,
                    &module,
                    &packages,
                    &generation_context,
                    dev_session.as_ref(),
                )?;
                generated_targets.push("ios");
            }
            Target::Kotlin => {
                generate_android(
                    &output,
                    project_root,
                    &app_name,
                    &module,
                    &packages,
                    &generation_context,
                    dev_session.as_ref(),
                )?;
                generated_targets.push("android");
            }
            Target::All => unreachable!("project generation compiles concrete platform targets"),
        }
    }

    let entry = input.canonicalize().unwrap_or(input.clone());
    let has_ios_privacy_manifest = generated_targets.contains(&"ios")
        && output
            .join("ios")
            .join(&app_name)
            .join("PrivacyInfo.xcprivacy")
            .is_file();
    let manifest = format!(
        "{{\n  \"format\": 1,\n  \"entry\": \"{}\",\n  \"name\": \"{}\",\n  \"targets\": [{}],\n  \"sourceManifest\": \"nexa.sources.json\",\n  \"iosPrivacyManifest\": {},\n  \"cacheKey\": \"{}\"\n}}\n",
        json_escape(&entry.display().to_string()),
        json_escape(&app_name),
        generated_targets
            .iter()
            .map(|target| format!("\"{target}\""))
            .collect::<Vec<_>>()
            .join(", "),
        has_ios_privacy_manifest,
        cache_key,
    );
    write_if_changed(&output.join("nexa.project.json"), &manifest)?;
    write_if_changed(
        &output.join("nexa.sources.json"),
        &source_manifest(&output, &app_name, &generated_targets)?,
    )?;
    write_if_changed(
        &output.join("README.md"),
        &templates::root_readme(&app_name, &generated_targets),
    )?;
    let warning_text = warnings.iter().map(ToString::to_string).collect::<Vec<_>>();
    if let Err(error) = cache::store_warnings(&input, &cache_key, &warning_text) {
        eprintln!("warning: could not update project cache: {error}");
    }
    if print_summary {
        let cache_status = if project_cache_checked {
            "cache miss"
        } else {
            "cache bypassed"
        };
        println!(
            "generated {} ({}, {cache_status})",
            output.display(),
            generated_targets.join(", ")
        );
    }
    Ok(())
}

pub(crate) type DevTargetProgram = (
    nexa_dev_protocol::TargetPlatform,
    Arc<nexa_dev_ir::DevProgram>,
);

#[derive(Default)]
pub(crate) struct DevProjectCompiler {
    pub(crate) sources: nexa_compiler::IncrementalProjectCompiler,
    translations: Option<localization::DevTranslations>,
    catalog_sync: Option<dev_catalog::DevCatalogSync>,
    previous_programs: HashMap<nexa_dev_protocol::TargetPlatform, Arc<nexa_dev_ir::DevProgram>>,
    pub(crate) pending_portable: HashMap<
        nexa_dev_protocol::TargetPlatform,
        Result<nexa_compiler::PortableCompilation, String>,
    >,
    pub(crate) active_portable: HashMap<nexa_dev_protocol::TargetPlatform, DevPortableProgram>,
    icon_fonts: Option<BTreeMap<String, Vec<u8>>>,
}

pub(crate) struct DevPortableProgram {
    pub(crate) compilation: nexa_compiler::PortableCompilation,
    pub(crate) revision: u64,
}

impl DevProjectCompiler {
    /// Install the initial portable baseline before a dev host is launched.
    /// Unsupported programs remain available to the existing Dev IR host, but
    /// cannot negotiate `program_delta_v1` until a later supported compile.
    pub(crate) fn install_initial_portable_baselines(
        &mut self,
        server: &nexa_dev_server::DevServer,
    ) {
        let pending = std::mem::take(&mut self.pending_portable);
        for target in pending.keys() {
            self.active_portable.remove(target);
        }
        for (target, portable) in pending {
            match portable {
                Ok(compilation) => match server.publish_portable_baseline(
                    target,
                    0,
                    compilation.program.clone(),
                    compilation.declarations.clone(),
                ) {
                    Ok(()) => {
                        self.active_portable.insert(
                            target,
                            DevPortableProgram {
                                compilation,
                                revision: 0,
                            },
                        );
                    }
                    Err(error) => {
                        eprintln!("Nexa {target:?} portable dev baseline unavailable: {error}")
                    }
                },
                Err(error) => eprintln!(
                    "Nexa {target:?} portable dev baseline unavailable; this host will use Dev IR: {error}"
                ),
            }
        }
    }

    pub(crate) fn invalidate_icon_assets(&mut self) {
        self.sources.invalidate_dev_icon_registry();
        self.icon_fonts = None;
    }

    pub(crate) fn catalog_changed(&mut self, path: &Path) -> Result<bool, String> {
        let translations = localization::read_dev_translations(path)?;
        if self.translations.as_ref() == Some(&translations) {
            return Ok(false);
        }
        self.translations = Some(translations);
        Ok(true)
    }

    pub(crate) fn synchronize_dev_catalog(
        &mut self,
        root: &Path,
        modules: Vec<DevTargetProgram>,
    ) -> Result<(), String> {
        if self.catalog_sync.is_none() {
            self.catalog_sync = Some(dev_catalog::DevCatalogSync::start(root.to_owned())?);
        }
        if let Some(sync) = &self.catalog_sync {
            sync.synchronize(modules);
        }
        Ok(())
    }
}

/// Portable image catalog for dev lowering: every supported static image
/// under `<project>/assets/images`, keyed by file name (the `Image(asset:)`
/// key). Mirrors the OTA packaging discovery in `ota.rs` so dev portable
/// lowering accepts the same assets instead of failing with an empty
/// catalog. Unreadable/oversized entries are skipped (the lowering then
/// rejects references to them with the existing diagnostic).
fn dev_portable_image_catalog(
    project_root: &Path,
    module: &nexa_ir::Module,
) -> std::collections::BTreeMap<String, nexa_compiler::PortableImageResource> {
    let mut catalog = std::collections::BTreeMap::new();
    let image_dir = project_root.join("assets/images");
    // Only images actually referenced by Image(asset:) nodes may be
    // supplied (the portable compiler rejects unreferenced catalog entries).
    let mut names = std::collections::BTreeSet::new();
    for nodes in std::iter::once(module.body.as_slice())
        .chain(module.screens.iter().map(|screen| screen.body.as_slice()))
    {
        nexa_ir::walk::walk_ir(
            nodes,
            &mut |node| {
                if let nexa_ir::Node::Image {
                    source: nexa_ir::ImageSource::Asset(name),
                    ..
                } = node
                {
                    names.insert(name.clone());
                }
            },
            &mut |_| {},
        );
    }
    for name in names {
        let path = image_dir.join(&name);
        let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if !matches!(
            extension.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "webp"
        ) {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if bytes.is_empty() || bytes.len() > nexa_updates::MAX_BUNDLE_RESOURCE_BYTES as usize {
            continue;
        }
        catalog.insert(
            name,
            nexa_compiler::PortableImageResource {
                byte_length: bytes.len() as u64,
                sha256: nexa_updates::Sha256Digest::of(&bytes).0,
            },
        );
    }
    catalog
}

/// Compile the current project into the serializable representation consumed
/// by Nexa's debug development server. Release generation never calls this.
pub(crate) fn compile_dev_modules_with_compiler(
    entry: &Path,
    platform: &str,
    plugin_roots: &HashMap<String, PathBuf>,
    compiler: &mut DevProjectCompiler,
) -> Result<Vec<DevTargetProgram>, String> {
    let targets: &[Target] = match platform {
        "ios" => &[Target::Swift],
        "android" => &[Target::Kotlin],
        "all" => &[Target::Swift, Target::Kotlin],
        value => return Err(format!("unknown platform `{value}`")),
    };
    let project_root = entry.parent().unwrap_or_else(|| Path::new("."));
    let compile_started = Instant::now();
    let compilations = compiler
        .sources
        .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            entry,
            targets,
            plugin_roots,
        )
        .map_err(|error| error.to_string())?;
    let compile_elapsed = compile_started.elapsed();
    let localization_started = Instant::now();
    if compiler.translations.is_none() {
        let entries = compilations
            .iter()
            .map(|compilation| nexa_ir::localization::extract(&compilation.module));
        let translations = localization::Catalog::synchronize_entries(project_root, entries)?;
        compiler.translations = Some(translations.dev_translations());
    }
    let dev_translations = compiler.translations.clone().unwrap_or_default();
    let localization_elapsed = localization_started.elapsed();
    // Dev revisions guard patch application; stable state identity is carried
    // separately. Do not content-hash source and plugin trees on every edit.
    let generation = NEXT_DEV_MODULE_REVISION.fetch_add(1, Ordering::Relaxed);
    let dev_ir_started = Instant::now();
    let mut portable_updates = Vec::with_capacity(compilations.len());
    let prepared = targets
        .iter()
        .copied()
        .zip(compilations)
        .map(|(target, compilation)| {
            let platform = match target {
                Target::Swift => nexa_dev_protocol::TargetPlatform::Ios,
                Target::Kotlin => nexa_dev_protocol::TargetPlatform::Android,
                Target::All => unreachable!("dev compiler targets are concrete"),
            };
            for warning in &compilation.warnings {
                eprintln!("{warning}");
            }
            let dev_image_catalog = dev_portable_image_catalog(project_root, &compilation.module);
            let portable = nexa_compiler::lower_portable_with_declarations_and_resources(
                &compilation.module,
                &dev_image_catalog,
            )
            .map_err(|error| error.to_string());
            portable_updates.push((platform, portable));
            let cache_target = match target {
                Target::Swift => "dev-ios",
                Target::Kotlin => "dev-android",
                Target::All => unreachable!("dev compiler targets are concrete"),
            };
            let revision = format!("{cache_target}-{generation}");
            let change_hint = compiler.sources.last_dev_change_hint(target).map(|hint| {
                nexa_dev_ir::DevModuleChangeHint {
                    unchanged_function_indices: hint.unchanged_function_indices,
                    unchanged_screen_indices: hint.unchanged_screen_indices,
                }
            });
            let previous = compiler.previous_programs.get(&platform).map(Arc::as_ref);
            (platform, compilation, revision, change_hint, previous)
        })
        .collect::<Vec<_>>();
    let result = if prepared.len() == 1 {
        let (platform, compilation, revision, change_hint, previous) =
            prepared.into_iter().next().ok_or("missing Dev IR target")?;
        Ok(vec![lower_dev_compilation(
            platform,
            compilation,
            revision,
            dev_translations,
            change_hint,
            previous,
        )])
    } else {
        std::thread::scope(|scope| {
            let mut workers = Vec::with_capacity(prepared.len());
            let mut first_error = None;
            for (platform, compilation, revision, change_hint, previous) in prepared {
                let translations = dev_translations.clone();
                let worker_name = format!("nexa-dev-ir-{platform:?}");
                let worker = std::thread::Builder::new()
                    .name(worker_name.clone())
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        lower_dev_compilation(
                            platform,
                            compilation,
                            revision,
                            translations,
                            change_hint,
                            previous,
                        )
                    });
                match worker {
                    Ok(worker) => workers.push(worker),
                    Err(error) => {
                        first_error = Some(format!(
                            "cannot start {worker_name} lowering worker: {error}"
                        ));
                        break;
                    }
                }
            }
            let mut modules = Vec::with_capacity(workers.len());
            for worker in workers {
                match worker.join() {
                    Ok(module) => modules.push(module),
                    Err(_) if first_error.is_none() => {
                        first_error = Some("Nexa Dev IR lowering worker panicked".to_owned());
                    }
                    Err(_) => {}
                }
            }
            match first_error {
                Some(error) => Err(error),
                None => Ok(modules),
            }
        })
    };
    let dev_ir_elapsed = dev_ir_started.elapsed();
    println!(
        "Nexa dev compile phases: compiler {} ms, localization {} ms, Dev IR {} ms",
        compile_elapsed.as_millis(),
        localization_elapsed.as_millis(),
        dev_ir_elapsed.as_millis(),
    );
    if compiler.icon_fonts.is_none() {
        compiler.icon_fonts = Some(dev_icon_font_assets(project_root)?);
    }
    let modules = result?
        .into_iter()
        .map(|(target, mut module)| {
            if let Some(icon_fonts) = &compiler.icon_fonts {
                module.font_assets.clone_from(icon_fonts);
            }
            let module = Arc::new(module);
            compiler
                .previous_programs
                .insert(target, Arc::clone(&module));
            (target, module)
        })
        .collect();
    compiler.pending_portable.extend(portable_updates);
    Ok(modules)
}

fn dev_icon_font_assets(project_root: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut fonts = BTreeMap::new();
    let generated_root = project_root.join(".nexa/build/icon-fonts");
    let registry = nexa_icon_font::IconRegistry::load(project_root, &generated_root)?;
    for icon_set in registry.sets.values() {
        fonts.insert(
            icon_set.font_family.clone(),
            fs::read(&icon_set.font_path)
                .map_err(|error| format!("{}: {error}", icon_set.font_path.display()))?,
        );
    }
    Ok(fonts)
}

fn lower_dev_compilation(
    platform: nexa_dev_protocol::TargetPlatform,
    compilation: nexa_compiler::Compilation,
    revision: String,
    translations: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
    change_hint: Option<nexa_dev_ir::DevModuleChangeHint>,
    previous: Option<&nexa_dev_ir::DevProgram>,
) -> (nexa_dev_protocol::TargetPlatform, nexa_dev_ir::DevProgram) {
    (
        platform,
        nexa_dev_ir::lower_incremental(
            compilation.module,
            revision,
            translations,
            change_hint,
            previous,
        ),
    )
}

fn source_manifest(root: &Path, app_name: &str, targets: &[&str]) -> Result<String, String> {
    let mut units = Vec::new();
    for target in targets {
        let directory = if *target == "ios" {
            root.join("ios").join(app_name)
        } else {
            root.join("android").join("app").join("src").join("main")
        };
        let mut files = Vec::new();
        collect_source_units(&directory, root, &mut files)?;
        if *target == "android" {
            collect_source_units(&root.join("android/app/src/debug"), root, &mut files)?;
        }
        files.sort();
        for file in files {
            units.push(format!(
                "    {{ \"target\": \"{}\", \"path\": \"{}\" }}",
                target,
                json_escape(&file)
            ));
        }
    }
    Ok(format!(
        "{{\n  \"format\": 1,\n  \"generatedBy\": \"nexa\",\n  \"units\": [\n{}\n  ]\n}}\n",
        units.join(",\n")
    ))
}

fn collect_source_units(
    directory: &Path,
    root: &Path,
    files: &mut Vec<String>,
) -> Result<(), String> {
    if !directory.is_dir() {
        return Ok(());
    }
    for entry in
        fs::read_dir(directory).map_err(|error| format!("{}: {error}", directory.display()))?
    {
        let entry = entry.map_err(|error| format!("{}: {error}", directory.display()))?;
        let path = entry.path();
        if path.is_dir() {
            collect_source_units(&path, root, files)?;
        } else if path
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|extension| {
                matches!(
                    extension,
                    "swift" | "kt" | "xml" | "plist" | "json" | "xcprivacy"
                )
            })
            || path
                .components()
                .any(|component| component.as_os_str() == "Assets.xcassets")
            || path
                .components()
                .any(|component| component.as_os_str() == "NexaPluginResources")
            || (path
                .components()
                .any(|component| component.as_os_str() == "assets")
                && path
                    .components()
                    .any(|component| component.as_os_str() == "plugins"))
        {
            let relative = path
                .strip_prefix(root)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            files.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

struct ProjectGenerationContext<'a> {
    config: &'a ProjectConfig,
    font_catalog: &'a nexa_codegen::FontCatalog,
    subset_icon_fonts: bool,
    ota_baseline: Option<&'a [u8]>,
}

/// Generates the iOS host project.
///
/// The work is split in three. `prepare_ios` performs the filesystem copies
/// whose results the Xcode project has to reference. `ios_plan` then computes
/// every path and file body from those facts without touching disk, and the
/// writer only materializes the validated plan.
fn generate_ios(
    root: &Path,
    source_root: &Path,
    app_name: &str,
    module: &Module,
    plugins: &[plugin_package::PluginPackage],
    generation: &ProjectGenerationContext<'_>,
    dev_session: Option<&DevSessionConfig>,
) -> Result<(), String> {
    validate_ios_background_task_minimum(module, plugins, generation.config)?;
    let dev_runtime = dev_session.is_some();
    let prepared = prepare_ios(
        root,
        source_root,
        app_name,
        module,
        plugins,
        generation,
        dev_runtime,
    )?;
    let plan = ios_plan(
        app_name,
        module,
        plugins,
        generation.config,
        dev_session,
        generation.ota_baseline,
        &prepared,
    )?;
    writers::write_plan(root, &plan)?;
    writers::remove_stale_units(
        &root.join("ios").join(app_name),
        &generated_unit_names(&plan, dev_runtime),
        plan.platform().unit_extension(),
    )
}

const IOS_DEV_RUNTIME_FILES: &[(&str, &str)] = &[
    (
        "NexaDevValueCodec.swift",
        include_str!("../../../runtime/ios/NexaDevValueCodec.swift"),
    ),
    (
        "NexaDevSchema.swift",
        include_str!("../../../runtime/ios/NexaDevSchema.swift"),
    ),
    (
        "NexaDevProgramFrame.swift",
        include_str!("../../../runtime/ios/NexaDevProgramFrame.swift"),
    ),
    (
        "NexaDevProtocol.swift",
        include_str!("../../../runtime/ios/NexaDevProtocol.swift"),
    ),
    (
        "NexaDevProgram.swift",
        include_str!("../../../runtime/ios/NexaDevProgram.swift"),
    ),
    (
        "NexaDevState.swift",
        include_str!("../../../runtime/ios/NexaDevState.swift"),
    ),
    (
        "NexaDevClasses.swift",
        include_str!("../../../runtime/ios/NexaDevClasses.swift"),
    ),
    (
        "NexaDevActions.swift",
        include_str!("../../../runtime/ios/NexaDevActions.swift"),
    ),
    (
        "NexaDevNavigation.swift",
        include_str!("../../../runtime/ios/NexaDevNavigation.swift"),
    ),
    (
        "NexaDevNativeApis.swift",
        include_str!("../../../runtime/ios/NexaDevNativeApis.swift"),
    ),
    (
        "NexaDevOverlay.swift",
        include_str!("../../../runtime/ios/NexaDevOverlay.swift"),
    ),
    (
        "NexaDevRenderer.swift",
        include_str!("../../../runtime/ios/NexaDevRenderer.swift"),
    ),
    (
        "NexaDevRuntime.swift",
        include_str!("../../../runtime/ios/NexaDevRuntime.swift"),
    ),
];

/// Shared portable host adapters that link the Rust `NexaRuntimeFFI` static
/// runtime without any update-store dependency. OTA and Dev hosts both stage
/// these; the Dev host compiles the same Swift against the same framework.
const IOS_PORTABLE_RUNTIME_FILES: &[(&str, &str)] = &[
    (
        "NexaPortableNativePrimitives.swift",
        include_str!("../../../runtime/ios/primitives/NexaPortableNativePrimitives.swift"),
    ),
    (
        "NexaPortableAsync.swift",
        include_str!("../../../runtime/ios/bindings/NexaPortableAsync.swift"),
    ),
    (
        "NexaPortableRuntime.swift",
        include_str!("../../../runtime/ios/bindings/NexaPortableRuntime.swift"),
    ),
    (
        "NexaPortableBindingStore.swift",
        include_str!("../../../runtime/ios/bindings/NexaPortableBindingStore.swift"),
    ),
    (
        "NexaPortableRuntimeBootstrap.swift",
        include_str!("../../../runtime/ios/portable/NexaPortableRuntimeBootstrap.swift"),
    ),
    (
        "NexaPortableProgramDecoder.swift",
        include_str!("../../../runtime/ios/portable/NexaPortableProgramDecoder.swift"),
    ),
    (
        "NexaPortableNode.swift",
        include_str!("../../../runtime/ios/portable/NexaPortableNode.swift"),
    ),
    (
        "NexaPortableContentCatalogs.swift",
        include_str!("../../../runtime/ios/portable/NexaPortableContentCatalogs.swift"),
    ),
    (
        "NexaPortableNodeHost.swift",
        include_str!("../../../runtime/ios/portable/NexaPortableNodeHost.swift"),
    ),
    (
        "NexaPortableRuntimeSession.swift",
        include_str!("../../../runtime/ios/portable/NexaPortableRuntimeSession.swift"),
    ),
    (
        "NexaPortableFastList.swift",
        include_str!("../../../runtime/ios/portable/NexaPortableFastList.swift"),
    ),
    (
        // Parity with Android's staged NexaAotStateHandoff.kt: owns the
        // stable AOT-handoff identity/value model next to the portable
        // runtime so generated OTA hosts never need a late staging fix
        // when a handoff consumer lands.
        "NexaAotStateHandoff.swift",
        include_str!("../../../runtime/ios/portable/NexaAotStateHandoff.swift"),
    ),
];

/// OTA-store-only Swift adapters. They are guarded by
/// `NEXA_ENABLE_OTA_STORE`, which Dev hosts intentionally do not define, so a
/// Dev host must not stage them (nor the TUF/baseline payloads they read).
const IOS_OTA_STORE_RUNTIME_FILES: &[(&str, &str)] = &[
    (
        "NexaUpdateResourceFrame.swift",
        include_str!("../../../runtime/ios/updates/NexaUpdateResourceFrame.swift"),
    ),
    (
        "NexaOTAResourceInstaller.swift",
        include_str!("../../../runtime/ios/updates/NexaOTAResourceInstaller.swift"),
    ),
    (
        "NexaUpdateStoreTypes.swift",
        include_str!("../../../runtime/ios/updates/NexaUpdateStoreTypes.swift"),
    ),
    (
        "NexaUpdateStoreClient.swift",
        include_str!("../../../runtime/ios/updates/NexaUpdateStoreClient.swift"),
    ),
    (
        "NexaOTAHostBootstrap.swift",
        include_str!("../../../runtime/ios/updates/NexaOTAHostBootstrap.swift"),
    ),
];

/// Complete source set for an OTA host: shared portable adapters plus the
/// update-store client.
fn ios_ota_runtime_files() -> impl Iterator<Item = (&'static str, &'static str)> {
    IOS_PORTABLE_RUNTIME_FILES
        .iter()
        .chain(IOS_OTA_STORE_RUNTIME_FILES)
        .copied()
}

/// Portable Dev socket/receiver sources. Generated Dev hosts stage these
/// alongside the shared portable runtime and mount the portable root by
/// default: it negotiates `program_delta_v1`, mounts an NXPF baseline, and
/// applies NXPD deltas. The Dev IR runtime is staged as the explicit
/// fallback for programs the portable subset rejects (see
/// `IOS_DEV_RUNTIME_FILES`); the portable root renders it with a visible
/// fallback reason, never silently.
const IOS_PORTABLE_DEV_RUNTIME_FILES: &[(&str, &str)] = &[
    (
        "NexaPortableDevBaselineSlot.swift",
        include_str!("../../../runtime/ios/portable/NexaPortableDevBaselineSlot.swift"),
    ),
    (
        "NexaPortableDevProgramFrame.swift",
        include_str!("../../../runtime/ios/portable/NexaPortableDevProgramFrame.swift"),
    ),
    (
        "NexaPortableDevProgramReceiver.swift",
        include_str!("../../../runtime/ios/portable/NexaPortableDevProgramReceiver.swift"),
    ),
    (
        "NexaPortableDevConnection.swift",
        include_str!("../../../runtime/ios/portable/NexaPortableDevConnection.swift"),
    ),
    (
        "NexaPortableDevRuntimeRoot.swift",
        include_str!("../../../runtime/ios/portable/NexaPortableDevRuntimeRoot.swift"),
    ),
];

const ANDROID_OTA_RUNTIME_FILES: &[(&str, &str)] = &[
    (
        "NexaOTAAppRoot.kt",
        include_str!("../../../runtime/android/portable/NexaOTAAppRoot.kt"),
    ),
    (
        "NexaPortableAppBootstrap.kt",
        include_str!("../../../runtime/android/portable/NexaPortableAppBootstrap.kt"),
    ),
    (
        "NexaPortableAsyncWire.kt",
        include_str!("../../../runtime/android/portable/NexaPortableAsyncWire.kt"),
    ),
    (
        "NexaPortableBindingState.kt",
        include_str!("../../../runtime/android/portable/NexaPortableBindingState.kt"),
    ),
    (
        "NexaPortableBindings.kt",
        include_str!("../../../runtime/android/portable/NexaPortableBindings.kt"),
    ),
    (
        "NexaPortableFastList.kt",
        include_str!("../../../runtime/android/portable/NexaPortableFastList.kt"),
    ),
    (
        "NexaPortableNativePrimitives.kt",
        include_str!("../../../runtime/android/portable/NexaPortableNativePrimitives.kt"),
    ),
    (
        "NexaPortableNode.kt",
        include_str!("../../../runtime/android/portable/NexaPortableNode.kt"),
    ),
    (
        "NexaPortableNodeHost.kt",
        include_str!("../../../runtime/android/portable/NexaPortableNodeHost.kt"),
    ),
    (
        "NexaPortableProgramDecoder.kt",
        include_str!("../../../runtime/android/portable/NexaPortableProgramDecoder.kt"),
    ),
    (
        "NexaPortableResourceFrame.kt",
        include_str!("../../../runtime/android/portable/NexaPortableResourceFrame.kt"),
    ),
    (
        "NexaPortableInstalledResources.kt",
        include_str!("../../../runtime/android/portable/NexaPortableInstalledResources.kt"),
    ),
    (
        "NexaPortableRuntimeSession.kt",
        include_str!("../../../runtime/android/portable/NexaPortableRuntimeSession.kt"),
    ),
    (
        "NexaPortableUpdateStore.kt",
        include_str!("../../../runtime/android/portable/NexaPortableUpdateStore.kt"),
    ),
    (
        "NexaPortableWireFrame.kt",
        include_str!("../../../runtime/android/portable/NexaPortableWireFrame.kt"),
    ),
    (
        "NexaVmStateSnapshotCodec.kt",
        include_str!("../../../runtime/android/portable/NexaVmStateSnapshotCodec.kt"),
    ),
    (
        "NexaAotStateHandoff.kt",
        include_str!("../../../runtime/android/portable/NexaAotStateHandoff.kt"),
    ),
];

/// Portable Dev receiver/connection sources staged with the shared
/// portable runtime in generated Dev hosts, whose root mounts the portable
/// session by default. The Dev IR runtime files below are the explicit
/// fallback (rendered with the fallback reason) for programs outside the
/// portable subset.
const ANDROID_PORTABLE_DEV_RUNTIME_FILES: &[(&str, &str)] = &[
    (
        "NexaPortableDevReceiver.kt",
        include_str!("../../../runtime/android/portable/NexaPortableDevReceiver.kt"),
    ),
    (
        "NexaPortableDevConnection.kt",
        include_str!("../../../runtime/android/portable/NexaPortableDevConnection.kt"),
    ),
];

const ANDROID_DEV_RUNTIME_TEST: &str =
    include_str!("../../../runtime/android/tests/NexaDevPatchTest.kt");
const ANDROID_DEV_NAVIGATION_TEST: &str =
    include_str!("../../../runtime/android/tests/NexaDevNavigationTest.kt");
const ANDROID_DEV_BOTTOM_SHEET_TEST: &str =
    include_str!("../../../runtime/android/tests/NexaBottomSheetTest.kt");

const ANDROID_DEV_RUNTIME_FILES: &[(&str, &str)] = &[
    (
        "NexaDevValueCodec.kt",
        include_str!("../../../runtime/android/NexaDevValueCodec.kt"),
    ),
    (
        "NexaDevSchema.kt",
        include_str!("../../../runtime/android/NexaDevSchema.kt"),
    ),
    (
        "NexaDevProgramFrame.kt",
        include_str!("../../../runtime/android/NexaDevProgramFrame.kt"),
    ),
    (
        "NexaDevProtocol.kt",
        include_str!("../../../runtime/android/NexaDevProtocol.kt"),
    ),
    (
        "NexaDevPatch.kt",
        include_str!("../../../runtime/android/NexaDevPatch.kt"),
    ),
    (
        "NexaDevProgram.kt",
        include_str!("../../../runtime/android/NexaDevProgram.kt"),
    ),
    (
        "NexaDevState.kt",
        include_str!("../../../runtime/android/NexaDevState.kt"),
    ),
    (
        "NexaDevStateSlots.kt",
        include_str!("../../../runtime/android/NexaDevStateSlots.kt"),
    ),
    (
        "NexaDevActions.kt",
        include_str!("../../../runtime/android/NexaDevActions.kt"),
    ),
    (
        "NexaDevNavigation.kt",
        include_str!("../../../runtime/android/NexaDevNavigation.kt"),
    ),
    (
        "NexaDevNativeApis.kt",
        include_str!("../../../runtime/android/NexaDevNativeApis.kt"),
    ),
    (
        "NexaDevOverlay.kt",
        include_str!("../../../runtime/android/NexaDevOverlay.kt"),
    ),
    (
        "NexaDevRenderer.kt",
        include_str!("../../../runtime/android/NexaDevRenderer.kt"),
    ),
    (
        "NexaFastListReorder.kt",
        include_str!("../../../runtime/android/NexaFastListReorder.kt"),
    ),
    (
        "NexaFastListSwipe.kt",
        include_str!("../../../runtime/android/NexaFastListSwipe.kt"),
    ),
    (
        "NexaDevRuntime.kt",
        include_str!("../../../runtime/android/NexaDevRuntime.kt"),
    ),
];

fn validate_font_family_references(
    module: &Module,
    catalog: &nexa_codegen::FontCatalog,
) -> Result<(), String> {
    let mut unresolved = std::collections::BTreeSet::new();
    let mut record_family = |family: &str| {
        if catalog
            .resolve(family, nexa_ir::FontWeight::Normal)
            .is_none()
        {
            unresolved.insert(family.to_owned());
        }
    };
    let mut inspect = |nodes: &[nexa_ir::Node]| {
        nexa_ir::walk::walk_ir(
            nodes,
            &mut |node| {
                let family = match node {
                    nexa_ir::Node::Text { style, .. } => style.font_family.as_deref(),
                    nexa_ir::Node::TextInput { font_family, .. } => font_family.as_deref(),
                    // Custom icon fonts belong to the icon asset pipeline, not
                    // the catalog of font families used by text components.
                    _ => None,
                };
                if let Some(family) = family {
                    record_family(family);
                }
            },
            &mut |_| {},
        );
    };
    inspect(&module.body);
    for screen in &module.screens {
        inspect(&screen.body);
    }
    for component in &module.components {
        inspect(&component.body);
    }
    for widget in &module.widgets {
        inspect(&widget.body);
    }
    drop(inspect);
    drop(record_family);
    if unresolved.is_empty() {
        return Ok(());
    }
    let families = unresolved
        .iter()
        .map(|family| format!("`{family}`"))
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "cannot resolve custom font family {families}; add matching TTF/OTF files to `assets/fonts/` or map faces under `assets.fonts` in `nexa.config.nx`"
    ))
}

fn font_lookup_names(catalog: &nexa_codegen::FontCatalog) -> std::collections::BTreeSet<String> {
    catalog
        .faces()
        .flat_map(|face| [face.family.clone(), face.postscript_name.clone()])
        .collect()
}

fn dev_swift_font_face_cases(catalog: &nexa_codegen::FontCatalog) -> String {
    let weights = [
        ("Normal", nexa_ir::FontWeight::Normal),
        ("Medium", nexa_ir::FontWeight::Medium),
        ("Semibold", nexa_ir::FontWeight::Semibold),
        ("Bold", nexa_ir::FontWeight::Bold),
    ];
    font_lookup_names(catalog)
        .into_iter()
        .flat_map(|name| {
            let lower_name = name.to_ascii_lowercase();
            weights.into_iter().filter_map(move |(label, weight)| {
                catalog.resolve(&name, weight).map(|face| {
                    format!(
                        "        case (\"{}\", \"{label}\"): return \"{}\"",
                        swift_escape(&lower_name),
                        swift_escape(&face.postscript_name)
                    )
                })
            })
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn dev_kotlin_font_family_cases(catalog: &nexa_codegen::FontCatalog) -> String {
    let weights = [
        ("Normal", nexa_ir::FontWeight::Normal),
        ("Medium", nexa_ir::FontWeight::Medium),
        ("SemiBold", nexa_ir::FontWeight::Semibold),
        ("Bold", nexa_ir::FontWeight::Bold),
    ];
    font_lookup_names(catalog)
        .into_iter()
        .flat_map(|name| {
            let lower_name = kotlin_escape(&name.to_ascii_lowercase());
            weights.into_iter().filter_map(move |(label, weight)| {
                catalog.resolve(&name, weight).map(|face| {
                    format!(
                        "            \"{lower_name}\" to FontWeight.{label} -> androidx.compose.ui.text.font.FontFamily(androidx.compose.ui.text.font.Font(R.font.{}, weight = FontWeight.{label}))",
                        face.android_resource_name
                    )
                })
            })
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
fn dev_runtime_source(filename: &str, template: &str, package: &str, module: &Module) -> String {
    dev_runtime_source_with_fonts(
        filename,
        template,
        package,
        module,
        &nexa_codegen::FontCatalog::default(),
    )
}

fn dev_runtime_source_with_fonts(
    filename: &str,
    template: &str,
    package: &str,
    _module: &Module,
    font_catalog: &nexa_codegen::FontCatalog,
) -> String {
    let mut source =
        nexa_dev_protocol::render_runtime_schema(template).replace("__NEXA_PACKAGE__", package);
    match filename {
        "NexaDevRenderer.swift" => {
            source = source.replace(
                "__NEXA_FONT_FACE_CASES__",
                &dev_swift_font_face_cases(font_catalog),
            );
            let cases = SHARED_ICONS
                .iter()
                .map(|icon| format!("    case \"{}\": return \"{}\"", icon.name, icon.sf_symbol))
                .collect::<Vec<_>>()
                .join("\n");
            source = source.replace("__NEXA_SHARED_ICON_SF_CASES__", &cases);
        }
        "NexaDevRenderer.kt" => {
            source = source.replace(
                "__NEXA_ANDROID_FONT_FAMILY_CASES__",
                &dev_kotlin_font_family_cases(font_catalog),
            );
            let material_cases = SHARED_ICONS
                .iter()
                .map(|icon| {
                    format!(
                        "    \"{}\" -> Icons.{}.{}",
                        icon.name, icon.material_namespace, icon.material_name
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            let auto_mirrored_imports = SHARED_ICONS
                .iter()
                .filter(|icon| icon.material_namespace.starts_with("AutoMirrored."))
                .map(|icon| {
                    format!(
                        "import androidx.compose.material.icons.{}.{}",
                        icon.material_namespace.to_lowercase(),
                        icon.material_name
                    )
                })
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
                .join("\n");
            source = source
                .replace("__NEXA_SHARED_ICON_MATERIAL_CASES__", &material_cases)
                .replace(
                    "__NEXA_SHARED_ICON_AUTO_MIRRORED_IMPORTS__",
                    &auto_mirrored_imports,
                );
        }
        _ => {}
    }
    if matches!(filename, "NexaDevRenderer.swift" | "NexaDevRenderer.kt") {
        use nexa_codegen::design_system as design;

        let muted_red = (design::MUTED_TEXT_ARGB >> 16) & 0xFF;
        let muted_green = (design::MUTED_TEXT_ARGB >> 8) & 0xFF;
        let muted_blue = design::MUTED_TEXT_ARGB & 0xFF;
        let swift_text_font_style_sizes = [
            (TextFontStyle::LargeTitle, "LargeTitle"),
            (TextFontStyle::Title, "Title"),
            (TextFontStyle::Title2, "Title2"),
            (TextFontStyle::Title3, "Title3"),
            (TextFontStyle::Headline, "Headline"),
            (TextFontStyle::Subheadline, "Subheadline"),
            (TextFontStyle::Body, "Body"),
            (TextFontStyle::Callout, "Callout"),
            (TextFontStyle::Footnote, "Footnote"),
            (TextFontStyle::Caption, "Caption"),
            (TextFontStyle::Caption2, "Caption2"),
        ]
        .iter()
        .map(|(style, name)| {
            format!(
                "    case \"{name}\": return CGFloat({})",
                design::text_metrics(*style).size
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
        let replacements = [
            (
                "__NEXA_SWIFT_TEXT_FONT_STYLE_SIZE_CASES__",
                swift_text_font_style_sizes,
            ),
            (
                "__NEXA_DEFAULT_BODY_FONT_SIZE__",
                design::DEFAULT_BODY_FONT_SIZE.to_string(),
            ),
            (
                "__NEXA_DEFAULT_MATERIAL_ICON_SIZE__",
                design::DEFAULT_MATERIAL_ICON_SIZE.to_string(),
            ),
            (
                "__NEXA_MATERIAL_SEARCH_SIZE_SCALE__",
                design::MATERIAL_SEARCH_SIZE_SCALE.to_string(),
            ),
            (
                "__NEXA_DEFAULT_LINE_HEIGHT_MULTIPLIER__",
                design::DEFAULT_LINE_HEIGHT_MULTIPLIER.to_string(),
            ),
            (
                "__NEXA_DEFAULT_ACCENT_ARGB__",
                format!("0x{:08X}", design::DEFAULT_ACCENT_ARGB),
            ),
            (
                "__NEXA_SWIFT_DEFAULT_ACCENT_COLOR__",
                design::SWIFT_DEFAULT_ACCENT_COLOR.to_owned(),
            ),
            (
                "__NEXA_DARK_ACCENT_ARGB__",
                format!("0x{:08X}", design::DARK_ACCENT_ARGB),
            ),
            (
                "__NEXA_LIGHT_PRIMARY_CONTAINER_ARGB__",
                format!("0x{:08X}", design::LIGHT_PRIMARY_CONTAINER_ARGB),
            ),
            (
                "__NEXA_DARK_PRIMARY_CONTAINER_ARGB__",
                format!("0x{:08X}", design::DARK_PRIMARY_CONTAINER_ARGB),
            ),
            (
                "__NEXA_LIGHT_ON_PRIMARY_CONTAINER_ARGB__",
                format!("0x{:08X}", design::LIGHT_ON_PRIMARY_CONTAINER_ARGB),
            ),
            (
                "__NEXA_DARK_ON_PRIMARY_CONTAINER_ARGB__",
                format!("0x{:08X}", design::DARK_ON_PRIMARY_CONTAINER_ARGB),
            ),
            (
                "__NEXA_LIGHT_BACKGROUND_ARGB__",
                format!("0x{:08X}", design::LIGHT_BACKGROUND_ARGB),
            ),
            (
                "__NEXA_DARK_BACKGROUND_ARGB__",
                format!("0x{:08X}", design::DARK_BACKGROUND_ARGB),
            ),
            (
                "__NEXA_LIGHT_SURFACE_ARGB__",
                format!("0x{:08X}", design::LIGHT_SURFACE_ARGB),
            ),
            (
                "__NEXA_DARK_SURFACE_ARGB__",
                format!("0x{:08X}", design::DARK_SURFACE_ARGB),
            ),
            (
                "__NEXA_LIGHT_SURFACE_VARIANT_ARGB__",
                format!("0x{:08X}", design::LIGHT_SURFACE_VARIANT_ARGB),
            ),
            (
                "__NEXA_DARK_SURFACE_VARIANT_ARGB__",
                format!("0x{:08X}", design::DARK_SURFACE_VARIANT_ARGB),
            ),
            (
                "__NEXA_FORM_ROW_HORIZONTAL_INSET__",
                design::FORM_ROW_HORIZONTAL_INSET.to_string(),
            ),
            (
                "__NEXA_FORM_ROW_MIN_HEIGHT__",
                design::FORM_ROW_MIN_HEIGHT.to_string(),
            ),
            (
                "__NEXA_ANDROID_FORM_ROW_MIN_HEIGHT__",
                design::ANDROID_FORM_ROW_MIN_HEIGHT.to_string(),
            ),
            (
                "__NEXA_FORM_LARGE_TITLE_TOP_PADDING__",
                design::FORM_LARGE_TITLE_TOP_PADDING.to_string(),
            ),
            (
                "__NEXA_TITLE_BAR_HEIGHT__",
                design::TITLE_BAR_METRICS.header_height.to_string(),
            ),
            (
                "__NEXA_TITLE_BAR_COLLAPSE_DISTANCE__",
                design::TITLE_BAR_METRICS.collapse_distance.to_string(),
            ),
            (
                "__NEXA_TITLE_BAR_COLLAPSED_FONT_SIZE__",
                design::TITLE_BAR_METRICS.collapsed_font_size.to_string(),
            ),
            (
                "__NEXA_TITLE_BAR_EXPANDED_FONT_SIZE__",
                design::TITLE_BAR_METRICS.expanded_font_size.to_string(),
            ),
            (
                "__NEXA_TITLE_BAR_HORIZONTAL_INSET__",
                design::TITLE_BAR_METRICS.horizontal_inset.to_string(),
            ),
            (
                "__NEXA_FORM_SWITCH_OFF_TRACK_ARGB__",
                format!("0x{:08X}", design::FORM_SWITCH_OFF_TRACK_ARGB),
            ),
            (
                "__NEXA_LIGHT_OUTLINE_ARGB__",
                format!("0x{:08X}", design::LIGHT_OUTLINE_ARGB),
            ),
            (
                "__NEXA_DARK_OUTLINE_ARGB__",
                format!("0x{:08X}", design::DARK_OUTLINE_ARGB),
            ),
            (
                "__NEXA_LIGHT_ON_SURFACE_ARGB__",
                format!("0x{:08X}", design::LIGHT_ON_SURFACE_ARGB),
            ),
            (
                "__NEXA_DARK_ON_SURFACE_ARGB__",
                format!("0x{:08X}", design::DARK_ON_SURFACE_ARGB),
            ),
            (
                "__NEXA_MUTED_TEXT_ARGB__",
                format!("0x{:08X}", design::MUTED_TEXT_ARGB),
            ),
            (
                "__NEXA_DEFAULT_ERROR_ARGB__",
                format!("0x{:08X}", design::DEFAULT_ERROR_ARGB),
            ),
            (
                "__NEXA_MUTED_TEXT_RED__",
                format!("{:.6}", f64::from(muted_red) / 255.0),
            ),
            (
                "__NEXA_MUTED_TEXT_GREEN__",
                format!("{:.6}", f64::from(muted_green) / 255.0),
            ),
            (
                "__NEXA_MUTED_TEXT_BLUE__",
                format!("{:.6}", f64::from(muted_blue) / 255.0),
            ),
        ];
        for (placeholder, value) in replacements {
            source = source.replace(placeholder, &value);
        }
    }
    source
}

fn ota_swift_app_root_source(module: &Module, config: &ProjectConfig) -> String {
    let trusted_keys = config
        .ota_trusted_keys
        .iter()
        .map(|key| {
            let bytes = key
                .public_key
                .iter()
                .map(|byte| format!("0x{byte:02x}"))
                .collect::<Vec<_>>()
                .join(", ");
            let revoked_at = key
                .revoked_at_sequence
                .map(|sequence| sequence.to_string())
                .unwrap_or_else(|| "nil".to_owned());
            format!(
                "                NexaTrustedBundleKey(id: \"{}\", publicKey: Data([{bytes}]), validFromSequence: {}, revokedAtSequence: {revoked_at}),\n",
                swift_escape(&key.id),
                key.valid_from_sequence
            )
        })
        .collect::<String>();
    let repository = config.ota_repository.as_ref();
    include_str!("../../../runtime/ios/updates/NexaOTAAppRoot.swift")
        .replace("__NEXA_OTA_APP_ID__", &swift_escape(&module.app_name))
        .replace("__NEXA_OTA_CHANNEL__", &swift_escape(&config.ota_channel))
        .replace(
            "__NEXA_OTA_HOST_ID__",
            &swift_escape(&config.ios_bundle_identifier),
        )
        .replace("// __NEXA_OTA_TRUSTED_KEYS__", &trusted_keys)
        .replace(
            "private let nexaOTAHasTufRepository = false",
            if repository.is_some() {
                "private let nexaOTAHasTufRepository = true"
            } else {
                "private let nexaOTAHasTufRepository = false"
            },
        )
        .replace(
            "__NEXA_OTA_METADATA_URL__",
            &repository
                .map(|repository| swift_escape(&repository.metadata_url))
                .unwrap_or_default(),
        )
        .replace(
            "__NEXA_OTA_TARGETS_URL__",
            &repository
                .map(|repository| swift_escape(&repository.targets_url))
                .unwrap_or_default(),
        )
        .replace(
            "__NEXA_OTA_TARGET_NAME__",
            &repository
                .map(|repository| swift_escape(&repository.target_name))
                .unwrap_or_default(),
        )
}

fn ota_kotlin_app_root_source(module: &Module, config: &ProjectConfig) -> String {
    let trusted_keys = config
        .ota_trusted_keys
        .iter()
        .map(|key| {
            let bytes = key
                .public_key
                .iter()
        .map(|byte| i8::from_ne_bytes([*byte]).to_string())
                .collect::<Vec<_>>()
                .join(", ");
            let revoked_at = key
                .revoked_at_sequence
                .map(|sequence| format!("{sequence}uL"))
                .unwrap_or_else(|| "null".to_owned());
            format!(
                "                NexaPortableTrustedBundleKey(\n                    keyId = \"{}\",\n                    publicKey = byteArrayOf({bytes}),\n                    validFromSequence = {}uL,\n                    revokedAtSequence = {revoked_at},\n                ),\n",
                kotlin_escape(&key.id),
                key.valid_from_sequence
            )
        })
        .collect::<String>();
    let trusted_keys_expression = if trusted_keys.is_empty() {
        "trustedKeys = emptyList()".to_owned()
    } else {
        format!("trustedKeys = listOf(\n{trusted_keys}            )")
    };
    let repository = config.ota_repository.as_ref();
    include_str!("../../../runtime/android/portable/NexaOTAAppRoot.kt")
        .replace("__NEXA_OTA_APP_ID__", &kotlin_escape(&module.app_name))
        .replace("__NEXA_OTA_CHANNEL__", &kotlin_escape(&config.ota_channel))
        .replace(
            "__NEXA_OTA_HOST_ID__",
            &kotlin_escape(&config.android_application_id),
        )
        .replace("trustedKeys = emptyList()", &trusted_keys_expression)
        .replace(
            "private const val NEXA_OTA_HAS_TUF_REPOSITORY = false",
            if repository.is_some() {
                "private const val NEXA_OTA_HAS_TUF_REPOSITORY = true"
            } else {
                "private const val NEXA_OTA_HAS_TUF_REPOSITORY = false"
            },
        )
        .replace(
            "__NEXA_OTA_METADATA_URL__",
            &repository
                .map(|repository| kotlin_escape(&repository.metadata_url))
                .unwrap_or_default(),
        )
        .replace(
            "__NEXA_OTA_TARGETS_URL__",
            &repository
                .map(|repository| kotlin_escape(&repository.targets_url))
                .unwrap_or_default(),
        )
        .replace(
            "__NEXA_OTA_TARGET_NAME__",
            &repository
                .map(|repository| kotlin_escape(&repository.target_name))
                .unwrap_or_default(),
        )
}

/// Appends the Nexa Rust runtime target to an Android CMake project.
///
/// OTA hosts compile both the portable bindings and the signed update-store
/// bridge. Dev hosts compile only the portable bindings against the runtime's
/// default feature set, so they neither need `ota-store` nor stage its JNI
/// source.
fn android_portable_cmake(existing: &str, ota_store: bool) -> String {
    let mut cmake = existing.to_owned();
    if cmake.trim().is_empty() {
        cmake.push_str(
            "cmake_minimum_required(VERSION 3.22.1)\nproject(nexa_portable_bindings LANGUAGES CXX)\n\n",
        );
    }
    if !cmake.ends_with('\n') {
        cmake.push('\n');
    }
    if ota_store {
        cmake.push_str(
            "\n# Nexa OTA portable runtime (Rust verifier/VM + typed JNI bridge).\nadd_library(nexa_runtime_ffi STATIC IMPORTED)\nset_target_properties(nexa_runtime_ffi PROPERTIES IMPORTED_LOCATION \"${CMAKE_CURRENT_SOURCE_DIR}/nexa-runtime/${ANDROID_ABI}/libnexa_runtime_ffi.a\")\nadd_library(nexa_portable_bindings SHARED NexaPortableBindingsJni.cpp NexaPortableUpdateStoreJni.cpp)\ntarget_compile_features(nexa_portable_bindings PRIVATE cxx_std_17)\ntarget_compile_definitions(nexa_portable_bindings PRIVATE NEXA_ENABLE_OTA_STORE=1)\ntarget_include_directories(nexa_portable_bindings PRIVATE \"${CMAKE_CURRENT_SOURCE_DIR}/nexa-runtime/include\")\ntarget_compile_options(nexa_portable_bindings PRIVATE -Wall -Wextra -Werror)\nfind_library(nexa_android_log log)\ntarget_link_libraries(nexa_portable_bindings PRIVATE nexa_runtime_ffi ${nexa_android_log} android)\n",
        );
    } else {
        cmake.push_str(
            "\n# Nexa portable runtime (Rust verifier/VM + typed JNI bridge).\nadd_library(nexa_runtime_ffi STATIC IMPORTED)\nset_target_properties(nexa_runtime_ffi PROPERTIES IMPORTED_LOCATION \"${CMAKE_CURRENT_SOURCE_DIR}/nexa-runtime/${ANDROID_ABI}/libnexa_runtime_ffi.a\")\nadd_library(nexa_portable_bindings SHARED NexaPortableBindingsJni.cpp)\ntarget_compile_features(nexa_portable_bindings PRIVATE cxx_std_17)\ntarget_include_directories(nexa_portable_bindings PRIVATE \"${CMAKE_CURRENT_SOURCE_DIR}/nexa-runtime/include\")\ntarget_compile_options(nexa_portable_bindings PRIVATE -Wall -Wextra -Werror)\nfind_library(nexa_android_log log)\ntarget_link_libraries(nexa_portable_bindings PRIVATE nexa_runtime_ffi ${nexa_android_log} android)\n",
        );
    }
    cmake
}

/// Every generated file name in an iOS source directory, including the dev
/// runtime when this build uses it. Used to clear units a previous run left.
fn generated_unit_names(plan: &ProjectPlan, dev_runtime: bool) -> Vec<String> {
    let mut names: Vec<String> = plan
        .source_units()
        .iter()
        .map(|unit| unit.name.clone())
        .collect();
    if dev_runtime {
        for (filename, _) in IOS_DEV_RUNTIME_FILES {
            names.push((*filename).to_owned());
        }
        // Dev hosts also package the shared portable runtime and its typed
        // NXPF/NXPD receiver; selection still defaults to the Dev IR root.
        // Update-store sources stay OTA-only.
        for (filename, _) in IOS_PORTABLE_RUNTIME_FILES
            .iter()
            .chain(IOS_PORTABLE_DEV_RUNTIME_FILES)
        {
            names.push((*filename).to_owned());
        }
    }
    names
}

/// Facts gathered by the filesystem work, which the Xcode project references.
struct PreparedIos {
    source_units: Vec<nexa_codegen::SourceUnit>,
    font_catalog: nexa_codegen::FontCatalog,
    privacy_manifest: Option<String>,
    supports_screen_orientation: bool,
    /// Whether the app bundle carries images, icons, or a splash screen.
    has_assets: bool,
    /// Registered custom font files copied into the app bundle.
    font_files: Vec<String>,
    /// Swift files staged from plugin packages, relative to the app directory.
    plugin_sources: Vec<String>,
    /// C++ sources staged for the bridging header.
    cpp_sources: Vec<String>,
    /// XCFrameworks vendored into the app.
    xcframeworks: Vec<String>,
    /// The XCFrameworks to copy, and the ones a previous run staged that this
    /// build no longer produces.
    artifacts: Vec<plan::CopyAction>,
    removed_artifacts: Vec<String>,
    /// Plugin resources staged for the app bundle.
    resources: plugins::StagedResources,
    /// Apple string catalog compiled as a main-bundle localization resource.
    localization_catalog: Option<String>,
    /// Backend-generated WidgetKit units and explicitly extension-safe plugin
    /// sources compiled only by the widget extension target.
    widget_sources: Vec<NativeWidgetSource>,
    previous_widget_sources: Vec<String>,
}

/// A generated native widget source, addressed relative to its target-owned
/// output directory.
#[derive(Clone, Debug, PartialEq, Eq)]
struct NativeWidgetSource {
    relative_path: String,
    contents: String,
}

/// Performs the iOS filesystem copies and gathers the facts they produce.
fn prepare_ios(
    root: &Path,
    source_root: &Path,
    app_name: &str,
    module: &Module,
    plugins: &[plugin_package::PluginPackage],
    generation: &ProjectGenerationContext<'_>,
    dev_runtime: bool,
) -> Result<PreparedIos, String> {
    let directory = root.join("ios").join(app_name);
    fs::create_dir_all(&directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    let (mut source_units, project_features) = ios_source_units(
        module,
        plugins,
        generation.config,
        generation.font_catalog,
        dev_runtime,
    )?;
    if generation.ota_baseline.is_some() {
        source_units.extend(ios_ota_runtime_files().map(|(name, contents)| {
            nexa_codegen::SourceUnit {
                name: name.to_owned(),
                contents: contents.to_owned(),
            }
        }));
        source_units.push(nexa_codegen::SourceUnit {
            name: "NexaOTAAppRoot.swift".to_owned(),
            contents: ota_swift_app_root_source(module, generation.config),
        });
    }
    let widget_sources = generated_ios_widget_sources(module, plugins, generation.config)?;
    let mut previous_widget_sources =
        read_generated_marker(&directory.join(".nexa-widget-sources"))?;
    let widget_directory = directory.join("NexaWidgets");
    if widget_directory.is_dir() {
        previous_widget_sources.extend(
            fs::read_dir(&widget_directory)
                .map_err(|error| format!("{}: {error}", widget_directory.display()))?
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
                .filter_map(|entry| entry.file_name().into_string().ok())
                .collect::<Vec<_>>(),
        );
    }
    previous_widget_sources.sort();
    previous_widget_sources.dedup();
    let privacy_manifest = templates::ios_privacy_manifest(project_features);
    let supports_screen_orientation = project_features.uses_screen_orientation_api;
    copy_config_icons(root, app_name, generation.config)?;
    let ios_icon = generation
        .config
        .ios_icon
        .as_ref()
        .or(generation.config.icon_source.as_ref());
    let has_project_images = assets::copy_ios_project_images(source_root, root, app_name)?;
    let icon_usage = generation
        .subset_icon_fonts
        .then(|| assets::IconFontUsage::analyze(module, generation.font_catalog));
    let font_files =
        assets::copy_ios_project_fonts(source_root, root, app_name, icon_usage.as_ref())?;
    let has_plugin_assets = plugins::copy_plugin_assets(root, app_name, module)?;
    let has_assets = generation.ota_baseline.is_some()
        || has_plugin_assets
        || has_project_images
        || ios_icon
            .is_some_and(|path| path.is_dir() || path.extension().is_some_and(|ext| ext != "icon"))
        || generation.config.splash_source.is_some();
    let plugin_sources = plugins::copy_ios_plugin_sources(root, app_name, plugins)?;
    let cpp_sources = plugins::copy_ios_plugin_cpp_sources(root, app_name, plugins)?;
    let (staged_artifacts, previous_artifacts) =
        plugins::stage_ios_plugin_artifacts(root, app_name, plugins)?;
    let mut xcframeworks = staged_artifacts
        .iter()
        .map(|artifact| artifact.name.clone())
        .collect::<Vec<_>>();
    // OTA and Dev hosts both compile the shared portable Swift adapters, which
    // import the Rust `NexaRuntimeFFI` module. Link the same static
    // XCFramework in both modes so Dev does not silently depend on a
    // previously generated OTA project. The framework is link-only (see the
    // Xcode project template): a static framework has no embed phase.
    if generation.ota_baseline.is_some() || dev_runtime {
        xcframeworks.push("NexaRuntime.xcframework".to_owned());
        xcframeworks.sort();
        xcframeworks.dedup();
    }
    let resources = plugins::stage_ios_plugin_resources(
        root,
        source_root,
        app_name,
        plugins,
        generation.config,
    )?;
    let translations = localization::synchronize(source_root, module)?;
    let localization_catalog = if translations.strings.is_empty() {
        None
    } else {
        Some(translations.apple_string_catalog()?)
    };
    Ok(PreparedIos {
        source_units,
        font_catalog: generation.font_catalog.clone(),
        privacy_manifest,
        supports_screen_orientation,
        has_assets,
        font_files,
        plugin_sources,
        cpp_sources,
        xcframeworks: xcframeworks.clone(),
        artifacts: staged_artifacts
            .iter()
            .map(|artifact| artifact.copy.clone())
            .collect(),
        removed_artifacts: previous_artifacts
            .iter()
            .filter(|name| !xcframeworks.iter().any(|current| current == *name))
            .map(|name| format!("ios/{app_name}/{name}"))
            .collect(),
        resources,
        localization_catalog,
        widget_sources,
        previous_widget_sources,
    })
}

/// Computes every iOS file and path from prepared facts, without touching disk.
fn ios_plan(
    app_name: &str,
    module: &Module,
    plugins: &[plugin_package::PluginPackage],
    config: &ProjectConfig,
    dev_session: Option<&DevSessionConfig>,
    ota_baseline: Option<&[u8]>,
    prepared: &PreparedIos,
) -> Result<ProjectPlan, String> {
    let screen = nexa_codegen::names::screen_name(&module.app_name);
    let directory = format!("ios/{app_name}");
    let dev_runtime = dev_session.is_some();
    let app_root = match dev_session {
        Some(dev_session) => format!(
            "NexaPortableDevRuntimeRoot(serverURL: \"{}\", sessionToken: \"{}\", protocolVersion: NexaDevSchema.protocolVersion, devIRFormatVersion: NexaDevSchema.devIRFormatVersion)",
            swift_escape(&dev_session.server_url),
            swift_escape(&dev_session.session_token)
        ),
        None if ota_baseline.is_some() => "NexaOTAAppRoot()".to_owned(),
        None => format!("{screen}()"),
    };
    let generated_names = generated_unit_names(
        &ProjectPlan::ios(app_name).with_source_units(prepared.source_units.clone()),
        dev_runtime,
    );
    let mut plan = ProjectPlan::ios(app_name)
        .with_source_directory(directory.clone())
        .with_source_units(prepared.source_units.clone());
    match &prepared.privacy_manifest {
        Some(contents) => {
            plan = plan.with_file(
                format!("{directory}/PrivacyInfo.xcprivacy"),
                contents.clone(),
            );
        }
        None => {
            plan = plan.with_removal(format!("{directory}/PrivacyInfo.xcprivacy"));
        }
    }
    for copy in &prepared.artifacts {
        plan = plan.with_copy(copy.clone());
    }
    for stale in &prepared.removed_artifacts {
        plan = plan.with_removal(stale.clone());
    }
    // Plugin resources are staged relative to the resource root so the marker
    // survives the app being renamed; the plan prefixes them on the way in.
    let resource_directory = plugins::ios_resource_directory(app_name);
    for resource in &prepared.resources.copies {
        plan = plan.with_copy(resource.copy.clone());
    }
    for file in &prepared.resources.generated {
        plan = plan.with_file(
            format!("{resource_directory}/{}", file.relative),
            file.contents.clone(),
        );
    }
    let staged_now: Vec<&str> = prepared
        .resources
        .copies
        .iter()
        .map(|resource| resource.relative.as_str())
        .chain(
            prepared
                .resources
                .generated
                .iter()
                .map(|file| file.relative.as_str()),
        )
        .collect();
    for stale in &prepared.resources.previous {
        if !staged_now.contains(&stale.as_str()) {
            plan = plan.with_removal(format!("{resource_directory}/{stale}"));
        }
    }
    if let Some(catalog) = &prepared.localization_catalog {
        plan = plan.with_file(
            format!("{directory}/Localizable.xcstrings"),
            catalog.clone(),
        );
    } else {
        plan = plan.with_removal(format!("{directory}/Localizable.xcstrings"));
    }
    if prepared.resources.present {
        plan = plan.with_file(
            format!("{resource_directory}/.nexa-plugin-resources"),
            format!("{}\n", staged_now.join("\n")),
        );
    } else {
        plan = plan.with_removal(format!("{resource_directory}/.nexa-plugin-resources"));
    }
    // The marker records what this build staged, so the next run can tell what
    // to remove. It is a planned file like any other, which keeps staging free
    // of writes and stale removal inside the plan.
    if prepared.xcframeworks.is_empty() {
        plan = plan.with_removal(format!("{directory}/.nexa-plugin-frameworks"));
    } else {
        plan = plan.with_file(
            format!("{directory}/.nexa-plugin-frameworks"),
            format!("{}\n", prepared.xcframeworks.join("\n")),
        );
    }
    plan = plan
        .with_file(
            format!("{directory}/{app_name}App.swift"),
            templates::ios_app_source(
                app_name,
                &app_root,
                &module.background_tasks,
                plugins,
                !prepared.widget_sources.is_empty(),
            )?,
        )
        .with_file(
            format!("ios/{app_name}.xcodeproj/xcshareddata/xcschemes/{app_name}.xcscheme"),
            templates::ios_scheme(app_name),
        )
        .with_file(
            format!("ios/{app_name}.xcodeproj/project.pbxproj"),
            templates::ios_project_file_with_localization_config_and_widgets(
                app_name,
                prepared.has_assets,
                !prepared.font_files.is_empty(),
                prepared.resources.present,
                prepared.localization_catalog.is_some(),
                prepared.privacy_manifest.is_some(),
                &generated_names,
                &prepared.plugin_sources,
                &prepared.cpp_sources,
                &prepared.xcframeworks,
                plugins,
                config,
                &prepared.widget_sources,
                module
                    .widgets
                    .iter()
                    .any(|widget| widget.configuration.is_some()),
                dev_runtime,
                ota_baseline.is_some(),
            )?,
        )
        .with_file(
            format!("{directory}/Info.plist"),
            templates::ios_info_plist_with_orientation_and_fonts(
                app_name,
                config,
                plugins,
                dev_runtime,
                dev_runtime || prepared.supports_screen_orientation,
                &prepared.font_files,
                &module
                    .background_tasks
                    .iter()
                    .map(|task| task.identifier.clone())
                    .collect::<Vec<_>>(),
            )?,
        );
    if !prepared.widget_sources.is_empty() {
        plan = plan.with_file(
            format!("{directory}/NexaWidgets-Info.plist"),
            templates::ios_widget_info_plist(app_name, config),
        );
        for source in &prepared.widget_sources {
            plan = plan.with_file(
                format!("{directory}/NexaWidgets/{}", source.relative_path),
                source.contents.clone(),
            );
        }
        plan = plan.with_file(
            format!("{directory}/NexaWidgets.entitlements"),
            templates::ios_widget_entitlements(config),
        );
        let current = prepared
            .widget_sources
            .iter()
            .map(|source| source.relative_path.as_str())
            .collect::<std::collections::HashSet<_>>();
        for stale in &prepared.previous_widget_sources {
            if !current.contains(stale.as_str()) {
                plan = plan.with_removal(format!("{directory}/NexaWidgets/{stale}"));
            }
        }
        plan = plan.with_removal(format!("{directory}/.nexa-widget-sources"));
    } else {
        plan = plan.with_removal(format!("{directory}/NexaWidgets-Info.plist"));
        plan = plan.with_removal(format!("{directory}/NexaWidgets.entitlements"));
        plan = plan.with_removal(format!("{directory}/.nexa-widget-sources"));
        for stale in &prepared.previous_widget_sources {
            plan = plan.with_removal(format!("{directory}/NexaWidgets/{stale}"));
        }
    }
    if config.splash_source.is_some() {
        plan = plan.with_file(
            format!("{directory}/LaunchScreen.storyboard"),
            templates::ios_launch_storyboard(),
        );
    }
    if let Some(baseline) = ota_baseline {
        plan = plan
            .with_file(
                format!("{directory}/Assets.xcassets/Contents.json"),
                "{\"info\":{\"author\":\"xcode\",\"version\":1}}\n",
            )
            .with_file(
                format!("{directory}/Assets.xcassets/NexaBaseline.dataset/Contents.json"),
                "{\"data\":[{\"filename\":\"NexaBaseline.nxb\",\"idiom\":\"universal\"}],\"info\":{\"author\":\"xcode\",\"version\":1}}\n",
            )
            .with_binary(
                format!("{directory}/Assets.xcassets/NexaBaseline.dataset/NexaBaseline.nxb"),
                baseline.to_vec(),
            );
        if let Some(repository) = &config.ota_repository {
            plan = plan
                .with_file(
                    format!("{directory}/Assets.xcassets/NexaTufRoot.dataset/Contents.json"),
                    "{\"data\":[{\"filename\":\"NexaTufRoot.json\",\"idiom\":\"universal\"}],\"info\":{\"author\":\"xcode\",\"version\":1}}\n",
                )
                .with_binary(
                    format!("{directory}/Assets.xcassets/NexaTufRoot.dataset/NexaTufRoot.json"),
                    repository.trusted_root_json.clone(),
                );
        } else {
            plan = plan
                .with_removal(format!(
                    "{directory}/Assets.xcassets/NexaTufRoot.dataset/Contents.json"
                ))
                .with_removal(format!(
                    "{directory}/Assets.xcassets/NexaTufRoot.dataset/NexaTufRoot.json"
                ));
        }
    } else {
        plan = plan
            .with_removal(format!(
                "{directory}/Assets.xcassets/NexaBaseline.dataset/Contents.json"
            ))
            .with_removal(format!(
                "{directory}/Assets.xcassets/NexaBaseline.dataset/NexaBaseline.nxb"
            ))
            .with_removal(format!(
                "{directory}/Assets.xcassets/NexaTufRoot.dataset/Contents.json"
            ))
            .with_removal(format!(
                "{directory}/Assets.xcassets/NexaTufRoot.dataset/NexaTufRoot.json"
            ));
        if !prepared.has_assets {
            plan = plan.with_removal(format!("{directory}/Assets.xcassets/Contents.json"));
        }
    }
    if dev_runtime {
        for (filename, content) in IOS_DEV_RUNTIME_FILES {
            plan = plan.with_file(
                format!("{directory}/{filename}"),
                dev_runtime_source_with_fonts(
                    filename,
                    content,
                    "",
                    module,
                    &prepared.font_catalog,
                ),
            );
        }
        // Package the shared portable renderer/FFI adapters and the opt-in
        // typed Dev receiver next to the Dev IR runtime. The generated app
        // root still selects the Dev IR root until a host negotiates
        // `program_delta_v1`. Update-store adapters are OTA-only; Dev hosts
        // do not define `NEXA_ENABLE_OTA_STORE`.
        for (filename, content) in IOS_PORTABLE_RUNTIME_FILES
            .iter()
            .chain(IOS_PORTABLE_DEV_RUNTIME_FILES)
        {
            plan = plan.with_file(format!("{directory}/{filename}"), (*content).to_owned());
        }
        // A prior OTA generation may have staged the OTA app root and update
        // store; Dev hosts keep the Dev IR root and must not leave a second
        // entry point or OTA-only material behind.
        plan = plan.with_removal(format!("{directory}/NexaOTAAppRoot.swift"));
        for (filename, _) in IOS_OTA_STORE_RUNTIME_FILES {
            plan = plan.with_removal(format!("{directory}/{filename}"));
        }
    } else {
        for (filename, _) in IOS_DEV_RUNTIME_FILES {
            plan = plan.with_removal(format!("{directory}/{filename}"));
        }
        for (filename, _) in IOS_PORTABLE_DEV_RUNTIME_FILES {
            plan = plan.with_removal(format!("{directory}/{filename}"));
        }
        plan = plan.with_removal(format!("{directory}/NexaDevPluginBridge.swift"));
    }
    if ota_baseline.is_none() && !dev_runtime {
        for (filename, _) in ios_ota_runtime_files() {
            plan = plan.with_removal(format!("{directory}/{filename}"));
        }
        plan = plan.with_removal(format!("{directory}/NexaOTAAppRoot.swift"));
    }
    match templates::ios_entitlements(config, plugins)? {
        Some(entitlements) => {
            plan = plan.with_file(format!("{directory}/Nexa.entitlements"), entitlements);
        }
        None => {
            plan = plan.with_removal(format!("{directory}/Nexa.entitlements"));
        }
    }
    let has_aps_environment = plugins.iter().any(|plugin| {
        plugin
            .artifacts
            .ios_entitlements
            .iter()
            .any(|(key, _)| key == "aps-environment")
    });
    if has_aps_environment {
        match templates::ios_release_entitlements(config, plugins)? {
            Some(entitlements) => {
                plan = plan.with_file(
                    format!("{directory}/Nexa-Release.entitlements"),
                    entitlements,
                );
            }
            None => {
                plan = plan.with_removal(format!("{directory}/Nexa-Release.entitlements"));
            }
        }
    } else {
        plan = plan.with_removal(format!("{directory}/Nexa-Release.entitlements"));
    }
    plan.validate()?;
    Ok(plan)
}

fn generate_android(
    root: &Path,
    source_root: &Path,
    app_name: &str,
    module: &Module,
    plugins: &[plugin_package::PluginPackage],
    generation: &ProjectGenerationContext<'_>,
    dev_session: Option<&DevSessionConfig>,
) -> Result<(), String> {
    let project_features = nexa_backend_kotlin::KotlinBackend.analyze_project_features(module);
    validate_android_feature_minimums(project_features, dev_session.is_some(), generation.config)?;
    let widget_generated = KotlinBackend
        .generate_widget_units(module)
        .map_err(|error| error.to_string())?;
    let widget_units = widget_generated.sources;
    let widget_resources = widget_generated.resources;
    validate_android_widget_resources(&widget_resources, module)?;
    let package = generation.config.android_application_id.clone();
    let package_path = package.replace('.', "/");
    let source_dir = root.join("android/app/src/main/java").join(&package_path);
    let stale_widget_sources = read_generated_marker(&source_dir.join(".nexa-widget-sources"))?;
    let stale_widget_resources =
        read_generated_marker(&root.join("android/app/src/main/res/.nexa-widget-resources"))?;
    let widget_xml_directory = root.join("android/app/src/main/res/xml");
    let stale_widget_xml = if widget_xml_directory.is_dir() {
        fs::read_dir(&widget_xml_directory)
            .map_err(|error| format!("{}: {error}", widget_xml_directory.display()))?
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| {
                name.strip_prefix("nexa_widget_info_")
                    .and_then(|value| value.strip_suffix(".xml"))
                    .and_then(|index| index.parse::<usize>().ok())
                    .is_some_and(|index| index >= module.widgets.len())
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    fs::create_dir_all(&source_dir)
        .map_err(|error| format!("{}: {error}", source_dir.display()))?;
    let plugin_requires_network = plugins
        .iter()
        .any(|plugin| plugin.artifacts.requires_network);
    let project_images = assets::project_images(source_root)?;
    let known_drawables = if dev_session.is_some() {
        std::collections::BTreeSet::new()
    } else {
        project_images
            .iter()
            .map(|image| image.name.clone())
            .collect()
    };
    let (mut sources, mut project_features) = if dev_session.is_some() {
        KotlinBackend.generate_for_dev_units_with_font_catalog_and_project_features(
            module,
            generation.font_catalog.clone(),
        )
    } else if generation.ota_baseline.is_some() {
        // OTA hosts include the portable runtime, so their AOT units carry
        // the NXAH state exporters (compiled out of pure AOT generation).
        KotlinBackend.generate_ota_project_units(
            module,
            generation.font_catalog.clone(),
            known_drawables.clone(),
            plugin_requires_network,
        )
    } else {
        KotlinBackend.generate_project_units(
            module,
            generation.font_catalog.clone(),
            known_drawables.clone(),
            plugin_requires_network,
        )
    };
    if !module.widgets.is_empty() {
        // The normal app generation already emits application types and
        // functions. Widget-specific files reference those declarations, so
        // only merge the per-widget units and their import set here.
        let imports = sources
            .imports
            .lines()
            .chain(widget_units.imports.lines())
            .filter(|line| line.starts_with("import "))
            .map(str::to_owned)
            .collect::<std::collections::BTreeSet<_>>();
        sources.imports = if imports.is_empty() {
            String::new()
        } else {
            imports.iter().map(|line| format!("{line}\n")).collect()
        };
        let mut merged_unit_names = sources
            .units
            .iter()
            .map(|unit| unit.name.clone())
            .collect::<std::collections::HashSet<_>>();
        sources
            .units
            .extend(widget_units.units.into_iter().filter(|unit| {
                (unit.name.starts_with("widget-")
                    || unit.name == "NexaWidgetFamily.kt"
                    || unit.contents.contains("WidgetConfigurationActivity"))
                    && merged_unit_names.insert(unit.name.clone())
            }));
    }
    if dev_session.is_some() || project_features.uses_network {
        sources.units.push(nexa_codegen::SourceUnit {
            name: "NexaCronetConfig.kt".to_owned(),
            contents: format!(
                "internal object NexaCronetConfig {{\n    const val DISK_CACHE_SIZE_BYTES: Long = {}L * 1024L * 1024L\n}}\n",
                generation.config.android_cronet_disk_cache_size_mb
            ),
        });
    }
    if dev_session.is_some() {
        let contracts = dev_plugin_contracts(plugins)?;
        sources.units.push(nexa_codegen::SourceUnit {
            name: "NexaDevPluginBridge.kt".to_owned(),
            contents: nexa_codegen::plugin::render_dev_bridge_kotlin(&contracts)?,
        });
    }
    // The debug runtime contains a generic Navigation Compose host even when
    // the app's own tree does not currently declare navigation.
    project_features.uses_navigation |= dev_session.is_some();
    let (plugin_packages, plugin_uses_coroutines) =
        plugins::copy_android_plugin_sources(root, plugins, &package, generation.config)?;
    project_features.uses_coroutines |= plugin_uses_coroutines;
    plugins::copy_android_plugin_cpp_sources(root, plugins, &package)?;
    let local_aars = plugins::copy_android_plugin_artifacts(root, plugins)?;
    let resources =
        plugins::stage_android_plugin_resources(root, source_root, plugins, generation.config)?;
    copy_config_icons(root, app_name, generation.config)?;
    plugins::copy_plugin_assets(root, app_name, module)?;
    assets::copy_android_project_images(&project_images, root)?;
    assets::write_android_image_keep_rules(root, &package, module, &known_drawables)?;
    let icon_usage = generation
        .subset_icon_fonts
        .then(|| assets::IconFontUsage::analyze(module, generation.font_catalog));
    assets::copy_android_project_fonts(source_root, root, icon_usage.as_ref())?;
    assets::copy_android_localizations(source_root, root, module)?;
    // Every generated file needs the package declaration, and plugin bindings
    // add an import between the package line and the generator's own imports.
    // The header is assembled here rather than by rewriting a concatenated
    // string, so the unit files are written exactly as computed.
    let plugin_imports = plugin_packages
        .iter()
        .map(|plugin_package| format!("import {plugin_package}.*"))
        .collect::<Vec<_>>();
    let mut header_lines = vec![format!("package {package}"), String::new()];
    if !plugin_imports.is_empty() {
        header_lines.extend(plugin_imports.iter().cloned());
        header_lines.push(String::new());
    }
    // `header_with` keeps the generator's own import block spacing, including
    // the blank line it ends with.
    header_lines.push(sources.header_with(&[]));
    let header = header_lines.join("\n");
    let generated_units = sources.into_files_with_header(
        &header,
        &plugins::render_kotlin_plugin_config(plugins, generation.config),
    );
    let generated_names = generated_units
        .iter()
        .map(|unit| unit.name.clone())
        .collect::<Vec<_>>();

    // The generated core runtime is written outside the app's package: a
    // plugin lives in its own package and still has to reach the application
    // context, and a generic plugin contract names the value codec. The codec
    // is emitted when app calls or included plugin declarations need it.
    let core_package_path = nexa_codegen::value::KOTLIN_CORE_PACKAGE.replace('.', "/");
    let mut value_codec_files = vec![(
        format!("{core_package_path}/NexaRuntimeCore.kt"),
        nexa_codegen::value::kotlin_core_runtime_source(),
    )];
    value_codec_files.push((
        format!("{core_package_path}/NexaComponentRef.kt"),
        nexa_codegen::value::kotlin_component_ref_runtime_source(),
    ));
    let plugin_value_runtime =
        dev_session.is_none() && plugin_packages_require_value_runtime(plugins)?;
    let uses_value_codec = !nexa_codegen::value::collect(module).is_empty()
        || dev_session.is_some()
        || plugin_value_runtime;
    if uses_value_codec {
        value_codec_files.push((
            format!("{core_package_path}/NexaValue.kt"),
            nexa_codegen::value::kotlin_runtime_source(),
        ));
    }
    if project_features.uses_network_api {
        value_codec_files.push((
            format!("{core_package_path}/NexaNetwork.kt"),
            kotlin_network_plugin_bridge_source(&package),
        ));
    }

    let mut plan = android_plan(
        app_name,
        module,
        nexa_codegen::names::screen_name(&module.app_name),
        &package,
        &package_path,
        &generated_units,
        generation.config,
        generation.font_catalog,
        plugins,
        dev_session,
        generation.ota_baseline.is_some(),
        project_features,
        &module.background_tasks,
        &local_aars,
        &resources,
        &widget_resources,
    )?;
    let portable_source_directory = "android/app/src/main/java/dev/nexa/runtime/portable";
    let cpp_directory = "android/app/src/main/cpp";
    let cmake_path = root.join("android/app/src/main/cpp/CMakeLists.txt");
    let existing_cmake = fs::read_to_string(&cmake_path).unwrap_or_default();
    if let Some(baseline) = generation.ota_baseline {
        plan = plan.with_binary(
            "android/app/src/main/assets/nexa-baseline.nxb",
            baseline.to_vec(),
        );
        if let Some(repository) = &generation.config.ota_repository {
            plan = plan.with_binary(
                "android/app/src/main/assets/nexa-tuf-root.json",
                repository.trusted_root_json.clone(),
            );
        } else {
            plan = plan.with_removal("android/app/src/main/assets/nexa-tuf-root.json");
        }
        for (filename, contents) in ANDROID_OTA_RUNTIME_FILES {
            let contents = if *filename == "NexaOTAAppRoot.kt" {
                ota_kotlin_app_root_source(module, generation.config)
            } else {
                (*contents).to_owned()
            };
            plan = plan.with_file(format!("{portable_source_directory}/{filename}"), contents);
        }
        plan = plan
            .with_file(
                format!("{cpp_directory}/NexaPortableBindingsJni.cpp"),
                include_str!(
                    "../../../runtime/android/portable/native/NexaPortableBindingsJni.cpp"
                ),
            )
            .with_file(
                format!("{cpp_directory}/NexaPortableUpdateStoreJni.cpp"),
                include_str!(
                    "../../../runtime/android/portable/native/NexaPortableUpdateStoreJni.cpp"
                ),
            )
            .with_file(
                format!("{cpp_directory}/nexa-runtime/include/nexa_runtime_ffi.h"),
                include_str!("../../../crates/nexa-runtime-ffi/include/nexa_runtime_ffi.h"),
            )
            .with_file(
                format!("{cpp_directory}/CMakeLists.txt"),
                android_portable_cmake(&existing_cmake, true),
            );
    } else if dev_session.is_some() {
        // Dev hosts compile the same portable JNI bridge as OTA hosts but
        // against the runtime's default feature set: no signed update store,
        // no embedded baseline or TUF root. `NexaOTAAppRoot.kt` is the OTA
        // entry point and stays out of the Dev host.
        plan = plan
            .with_removal("android/app/src/main/assets/nexa-baseline.nxb")
            .with_removal("android/app/src/main/assets/nexa-tuf-root.json")
            .with_removal(format!("{portable_source_directory}/NexaOTAAppRoot.kt"))
            .with_removal(format!("{cpp_directory}/NexaPortableUpdateStoreJni.cpp"))
            .with_file(
                format!("{cpp_directory}/NexaPortableBindingsJni.cpp"),
                include_str!(
                    "../../../runtime/android/portable/native/NexaPortableBindingsJni.cpp"
                ),
            )
            .with_file(
                format!("{cpp_directory}/nexa-runtime/include/nexa_runtime_ffi.h"),
                include_str!("../../../crates/nexa-runtime-ffi/include/nexa_runtime_ffi.h"),
            )
            .with_file(
                format!("{cpp_directory}/CMakeLists.txt"),
                android_portable_cmake(&existing_cmake, false),
            );
    } else {
        plan = plan
            .with_removal("android/app/src/main/assets/nexa-baseline.nxb")
            .with_removal("android/app/src/main/assets/nexa-tuf-root.json")
            .with_removal(format!("{cpp_directory}/nexa-runtime"))
            .with_removal(format!("{cpp_directory}/NexaPortableBindingsJni.cpp"))
            .with_removal(format!("{cpp_directory}/NexaPortableUpdateStoreJni.cpp"))
            .with_removal(format!(
                "{cpp_directory}/nexa-runtime/include/nexa_runtime_ffi.h"
            ));
        for (filename, _) in ANDROID_OTA_RUNTIME_FILES {
            plan = plan.with_removal(format!("{portable_source_directory}/{filename}"));
        }
        if !plugins.iter().any(plugins::plugin_has_cpp_sources) {
            plan = plan.with_removal(format!("{cpp_directory}/CMakeLists.txt"));
        }
    }
    for filename in stale_widget_xml {
        plan = plan.with_removal(format!("android/app/src/main/res/xml/{filename}"));
    }
    for filename in stale_widget_sources {
        plan = plan.with_removal(format!(
            "android/app/src/main/java/{package_path}/{filename}"
        ));
    }
    let mut current_widget_resources = module
        .widgets
        .iter()
        .enumerate()
        .map(|(index, _)| format!("xml/{}.xml", templates::android_widget_resource_name(index)))
        .chain(
            widget_resources
                .iter()
                .map(|resource| resource.name.clone()),
        )
        .collect::<std::collections::HashSet<_>>();
    current_widget_resources.insert("values/nexa_widget_strings.xml".to_owned());
    current_widget_resources.insert("xml/nexa_widget_info.xml".to_owned());
    for relative in stale_widget_resources {
        if !current_widget_resources.contains(&relative) {
            plan = plan.with_removal(format!("android/app/src/main/res/{relative}"));
        }
    }
    let plan = plan.with_files(
        value_codec_files
            .iter()
            .map(|(path, contents)| {
                (
                    format!("android/app/src/main/java/{path}"),
                    contents.clone(),
                )
            })
            .collect::<Vec<_>>(),
    );
    writers::write_plan(root, &plan)?;
    let mut keep = generated_names;
    if dev_session.is_some() {
        for (filename, _) in ANDROID_DEV_RUNTIME_FILES {
            keep.push((*filename).to_owned());
        }
    }
    // The core runtime lives outside the app's source directory, so the unit
    // sweep never sees it. An app that stopped using generic plugin calls must
    // not keep compiling a value codec no app or plugin contract references.
    if !uses_value_codec {
        let _ = fs::remove_file(
            root.join("android/app/src/main/java")
                .join(&core_package_path)
                .join("NexaValue.kt"),
        );
    }
    if !project_features.uses_network_api {
        let _ = fs::remove_file(
            root.join("android/app/src/main/java")
                .join(&core_package_path)
                .join("NexaNetwork.kt"),
        );
    }
    writers::remove_stale_units(&source_dir, &keep, plan.platform().unit_extension())
}

fn kotlin_network_plugin_bridge_source(app_package: &str) -> String {
    format!(
        r#"package dev.nexa.core

public typealias NexaNetworkResponse = {app_package}.NexaNetworkResponse

/** Stable plugin-facing access to the app's generated Nexa network client. */
public object NexaNetwork {{
    public fun cronetEngine(context: android.content.Context): org.chromium.net.CronetEngine =
        {app_package}.NexaNetwork.cronetEngine(context)

    public fun cronetExecutor(): java.util.concurrent.Executor =
        {app_package}.NexaNetwork.cronetExecutor()

    public suspend fun fetch(
        context: android.content.Context,
        url: String,
        method: String = "GET",
        body: ByteArray? = null,
        headers: Map<String, String> = emptyMap(),
        timeoutMillis: Long = 30_000L,
        cachePolicy: String = "Default",
        followRedirects: Boolean = true,
        maxResponseBytes: Long = 64L * 1024L * 1024L,
        certificatePins: Set<String> = emptySet(),
    ): NexaNetworkResponse = {app_package}.NexaNetwork.fetch(
        context,
        url,
        method,
        body,
        headers,
        timeoutMillis,
        cachePolicy,
        followRedirects,
        maxResponseBytes,
        certificatePins,
    )

    public suspend fun download(
        context: android.content.Context,
        url: String,
        destinationPath: String,
        method: String = "GET",
        body: ByteArray? = null,
        headers: Map<String, String> = emptyMap(),
        timeoutMillis: Long = 30_000L,
        cachePolicy: String = "Reload",
        followRedirects: Boolean = false,
        maxResponseBytes: Long = 64L * 1024L * 1024L,
        certificatePins: Set<String> = emptySet(),
        appendOn206: Boolean = false,
    ): NexaNetworkResponse = {app_package}.NexaNetwork.download(
        context,
        url,
        destinationPath,
        method,
        body,
        headers,
        timeoutMillis,
        cachePolicy,
        followRedirects,
        maxResponseBytes,
        certificatePins,
        appendOn206,
    )
}}
"#
    )
}

pub(crate) fn validate_ios_background_task_minimum(
    module: &Module,
    plugins: &[plugin_package::PluginPackage],
    config: &ProjectConfig,
) -> Result<(), String> {
    if module.background_tasks.is_empty() {
        return Ok(());
    }
    let minimum = templates::minimum_ios_version(&config.ios_min_version, plugins)?;
    let parts = minimum
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| format!("invalid iOS minimum version `{minimum}`"))?;
    let major = *parts.first().unwrap_or(&0);
    let minor = *parts.get(1).unwrap_or(&0);
    if (major, minor) < (16, 0) {
        return Err(format!(
            "iOS background tasks require iOS 16.0 or later, but the resolved deployment target is {minimum}. Increase `ios.minVersion` in `nexa.config.nx`."
        ));
    }
    Ok(())
}

pub(crate) fn validate_android_feature_minimums(
    features: nexa_backend_kotlin::KotlinProjectFeatures,
    dev_runtime: bool,
    config: &ProjectConfig,
) -> Result<(), String> {
    templates::validate_android_feature_minimums(features, dev_runtime, config)
}

/// Computes every Android file and path, without touching the filesystem.
#[allow(clippy::too_many_arguments)]
fn android_plan(
    app_name: &str,
    module: &Module,
    screen: String,
    package: &str,
    package_path: &str,
    source_units: &[nexa_codegen::SourceUnit],
    config: &ProjectConfig,
    font_catalog: &nexa_codegen::FontCatalog,
    plugins: &[plugin_package::PluginPackage],
    dev_session: Option<&DevSessionConfig>,
    ota_runtime: bool,
    project_features: nexa_backend_kotlin::KotlinProjectFeatures,
    background_tasks: &[nexa_ir::BackgroundTask],
    local_aars: &[String],
    resources: &plugins::StagedResources,
    widget_resources: &[nexa_codegen::SourceUnit],
) -> Result<ProjectPlan, String> {
    let dev_runtime = dev_session.is_some();
    let source_directory = format!("android/app/src/main/java/{package_path}");
    let portable_source_directory = "android/app/src/main/java/dev/nexa/runtime/portable";
    let compose_root = match dev_session {
        Some(dev_session) => format!(
            "dev.nexa.runtime.portable.NexaPortableDevRuntimeRoot(serverURL = \"{url}\", sessionToken = \"{token}\", protocolVersion = NexaDevSchema.PROTOCOL_VERSION, devIrFormatVersion = NexaDevSchema.DEV_IR_FORMAT_VERSION, devIRFallback = {{ reason -> dev.nexa.runtime.portable.NexaPortableDevFallback(reason) {{ NexaDevRuntimeRoot(serverURL = \"{url}\", sessionToken = \"{token}\") }} }})",
            url = kotlin_escape(&dev_session.server_url),
            token = kotlin_escape(&dev_session.session_token)
        ),
        None if ota_runtime => "dev.nexa.runtime.portable.NexaOTAAppRoot()".to_owned(),
        None => format!("{screen}()"),
    };
    let install_play_services_cronet = project_features.uses_network
        && config.android_cronet_provider == config::AndroidCronetProvider::PlayServices;
    let cronet_import = if install_play_services_cronet {
        "import com.google.android.gms.net.CronetProviderInstaller\n"
    } else {
        ""
    };
    let (splash_install, splash_import) = if config.splash_source.is_some() {
        (
            "        installSplashScreen()\n",
            "import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen\n",
        )
    } else {
        ("", "")
    };
    let (orientation_imports, orientation_apply, orientation_callbacks) = if config.orientation
        == "portrait-phones"
    {
        (
            "import android.content.res.Configuration\n",
            "        dev.nexa.core.NexaRuntimeCore.applyConfiguredOrientation(this)\n",
            "\n    override fun onConfigurationChanged(newConfig: Configuration) {\n        super.onConfigurationChanged(newConfig)\n        dev.nexa.core.NexaRuntimeCore.applyConfiguredOrientation(this)\n    }\n",
        )
    } else if config.orientation == "portrait" {
        (
            "",
            "        dev.nexa.core.NexaRuntimeCore.applyConfiguredOrientation(this)\n",
            "",
        )
    } else {
        ("", "", "")
    };
    let background_schedule = if background_tasks.is_empty() {
        String::new()
    } else {
        "        NexaBackgroundWorker.scheduleAll(applicationContext)\n".to_owned()
    };
    let uses_firebase_messaging = plugins.iter().any(|plugin| {
        plugin
            .artifacts
            .android_firebase_messaging_service
            .is_some()
    });
    let uses_notifications_plugin = plugins.iter().any(|plugin| {
        Path::new(&plugin.idl_path)
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == "notifications")
    });
    let remote_notification_imports = if uses_firebase_messaging || uses_notifications_plugin {
        "import android.content.Intent\nimport dev.nexa.notifications.NotificationsRemoteHub\n"
    } else {
        ""
    };
    let remote_notification_dispatch = if uses_firebase_messaging || uses_notifications_plugin {
        let mut dispatch = String::new();
        if uses_firebase_messaging {
            dispatch.push_str("        NotificationsRemoteHub.dispatchOpened(intent)\n");
        }
        if uses_notifications_plugin {
            dispatch.push_str("        NotificationsRemoteHub.dispatchLocalOpened(intent)\n");
        }
        dispatch
    } else {
        String::new()
    };
    let remote_notification_new_intent = if uses_firebase_messaging || uses_notifications_plugin {
        let mut dispatch = String::from(
            "\n    override fun onNewIntent(intent: Intent) {\n        super.onNewIntent(intent)\n        setIntent(intent)\n",
        );
        if uses_firebase_messaging {
            dispatch.push_str("        NotificationsRemoteHub.dispatchOpened(intent)\n");
        }
        if uses_notifications_plugin {
            dispatch.push_str("        NotificationsRemoteHub.dispatchLocalOpened(intent)\n");
        }
        dispatch.push_str("    }\n");
        dispatch
    } else {
        String::new()
    };
    let has_widgets = !module.widgets.is_empty();
    let widget_refresh_imports = if has_widgets {
        "import androidx.glance.appwidget.updateAll\nimport androidx.lifecycle.lifecycleScope\nimport kotlinx.coroutines.launch\n"
    } else {
        ""
    };
    let widget_refresh_lifecycle = if has_widgets {
        let refreshes = module
            .widgets
            .iter()
            .map(|widget| {
                format!(
                    "            {}().updateAll(applicationContext)\n",
                    nexa_codegen::names::widget_name(&widget.name)
                )
            })
            .collect::<String>();
        format!(
            "\n    override fun onStop() {{\n        super.onStop()\n        lifecycleScope.launch {{\n{refreshes}        }}\n    }}\n"
        )
    } else {
        String::new()
    };
    let dark_colors = nexa_codegen::design_system::kotlin_color_scheme(true);
    let light_colors = nexa_codegen::design_system::kotlin_color_scheme(false);
    let default_colors = format!("if (isSystemInDarkTheme()) {dark_colors} else {light_colors}");
    let activity_surface = if project_features.uses_bottom_bar {
        "Surface(modifier = Modifier.fillMaxSize(), color = Color.Transparent, contentColor = MaterialTheme.colorScheme.onBackground)"
    } else {
        "Surface(modifier = Modifier.fillMaxSize())"
    };
    let activity_safe_insets = "Modifier.fillMaxSize()";
    let activity_inset_imports = "";
    let activity_content = if install_play_services_cronet {
        format!(
            "        CronetProviderInstaller.installProvider(this).addOnCompleteListener {{ result ->\n            if (!result.isSuccessful) android.util.Log.w(\"Nexa\", \"Play Services Cronet provider is unavailable; network calls may fail\", result.exception)\n            setContent {{\n                MaterialTheme(\n                    colorScheme = {default_colors},\n                ) {{\n                    {activity_surface} {{\n                        Box(modifier = {activity_safe_insets}) {{\n                            {compose_root}\n                        }}\n                    }}\n                }}\n            }}\n        }}\n"
        )
    } else {
        format!(
            "        setContent {{\n            MaterialTheme(\n                colorScheme = {default_colors},\n            ) {{\n                {activity_surface} {{\n                    Box(modifier = {activity_safe_insets}) {{\n                        {compose_root}\n                    }}\n                }}\n            }}\n        }}\n"
        )
    };
    let mut plan = ProjectPlan::android(app_name)
        .with_source_directory(source_directory.clone())
        .with_source_units(source_units.to_vec())
        .with_file(
            format!("{source_directory}/MainActivity.kt"),
            format!(
                "package {package}\n\nimport android.os.Bundle\nimport androidx.activity.ComponentActivity\nimport androidx.activity.enableEdgeToEdge\nimport androidx.activity.compose.setContent\nimport androidx.compose.foundation.isSystemInDarkTheme\nimport androidx.compose.foundation.layout.Box\nimport androidx.compose.foundation.layout.fillMaxSize\n{activity_inset_imports}import androidx.compose.material3.MaterialTheme\nimport androidx.compose.material3.Surface\nimport androidx.compose.material3.darkColorScheme\nimport androidx.compose.material3.lightColorScheme\nimport androidx.compose.ui.graphics.Color\nimport androidx.compose.ui.Modifier\n{splash_import}{cronet_import}{remote_notification_imports}{widget_refresh_imports}{orientation_imports}\nclass MainActivity : ComponentActivity() {{\n    override fun onCreate(savedInstanceState: Bundle?) {{\n{splash_install}        super.onCreate(savedInstanceState)\n        enableEdgeToEdge()\n        dev.nexa.core.NexaRuntimeCore.bind(this)\n{orientation_apply}{remote_notification_dispatch}{background_schedule}{activity_content}    }}{orientation_callbacks}{remote_notification_new_intent}{widget_refresh_lifecycle}}}\n"
            ),
        )
        .with_file(
            "android/app/src/main/res/values/nexa_theme.xml",
            "<resources><style name=\"NexaAppTheme\" parent=\"@android:style/Theme.Material.Light.NoActionBar\"><item name=\"android:windowLightStatusBar\">true</item></style></resources>\n",
        )
        .with_file(
            "android/app/src/main/res/values-night/nexa_theme.xml",
            "<resources><style name=\"NexaAppTheme\" parent=\"@android:style/Theme.Material.NoActionBar\"><item name=\"android:windowLightStatusBar\">false</item></style></resources>\n",
        )
        .with_file(
            "android/app/src/main/AndroidManifest.xml",
            templates::android_manifest_with_widgets(
                package,
                templates::AndroidManifestOptions {
                    remote: project_features.uses_network || ota_runtime,
                    network_connectivity: dev_session.is_some()
                        || project_features.uses_network_connectivity
                        || ota_runtime,
                    large_heap: dev_session.is_some(),
                },
                config,
                plugins,
                &module.widgets,
            )?,
        )
        .with_file(
            "android/settings.gradle.kts",
            templates::android_settings(app_name, plugins),
        )
        .with_file("android/build.gradle.kts", templates::android_root_gradle())
        .with_file("android/gradle.properties", templates::android_properties())
        .with_file(
            "android/gradle/wrapper/gradle-wrapper.properties",
            templates::android_gradle_wrapper_properties(),
        )
        .with_file("android/gradlew", templates::ANDROID_GRADLEW)
        .with_executable("android/gradlew")
        .with_file("android/gradlew.bat", templates::ANDROID_GRADLEW_BAT)
        .with_binary(
            "android/gradle/wrapper/gradle-wrapper.jar",
            templates::ANDROID_GRADLE_WRAPPER_JAR,
        )
        .with_file(
            "android/app/build.gradle.kts",
            templates::android_app_gradle_with_widgets_and_dev_runtime(
                package,
                project_features,
                plugins,
                local_aars,
                config,
                dev_runtime,
                has_widgets,
                ota_runtime,
            )?,
        )
        .with_file(
            "android/app/proguard-rules.pro",
            plugins::android_plugin_proguard_rules(plugins, package)?,
        );
    plan = plan
        .with_removal(format!("{source_directory}/.nexa-widget-sources"))
        .with_removal("android/app/src/main/res/xml/nexa_widget_info.xml")
        .with_removal("android/app/src/main/res/values/nexa_widget_strings.xml");
    for (index, widget) in module.widgets.iter().enumerate() {
        plan = plan.with_file(
            format!(
                "android/app/src/main/res/xml/{}.xml",
                templates::android_widget_resource_name(index)
            ),
            templates::android_widget_provider_info(widget, package),
        );
    }
    for resource in widget_resources {
        plan = plan.with_file(
            format!("android/app/src/main/res/{}", resource.name),
            resource.contents.clone(),
        );
    }
    if widget_resources.is_empty() {
        plan = plan.with_removal("android/app/src/main/res/.nexa-widget-resources");
    } else {
        let mut resource_paths = widget_resources
            .iter()
            .map(|resource| resource.name.as_str())
            .collect::<Vec<_>>();
        resource_paths.sort_unstable();
        plan = plan.with_file(
            "android/app/src/main/res/.nexa-widget-resources",
            format!("{}\n", resource_paths.join("\n")),
        );
    }
    // Legacy marker and resource names are removed as part of the transition
    // to declaration-indexed generated metadata.
    let background_worker_path = format!("{source_directory}/NexaBackgroundWorker.kt");
    if background_tasks.is_empty() {
        plan = plan.with_removal(background_worker_path);
    } else {
        plan = plan.with_file(
            background_worker_path,
            android_background_worker_source(package, background_tasks),
        );
    }
    // Plugin resources are staged relative to the asset directory so the
    // marker survives the application id changing.
    let resource_directory = plugins::ANDROID_RESOURCES;
    for resource in &resources.copies {
        plan = plan.with_copy(resource.copy.clone());
    }
    for file in &resources.generated {
        plan = plan.with_file(
            format!("{resource_directory}/{}", file.relative),
            file.contents.clone(),
        );
    }
    let staged_now: Vec<&str> = resources
        .copies
        .iter()
        .map(|resource| resource.relative.as_str())
        .collect();
    for stale in &resources.previous {
        if !staged_now.contains(&stale.as_str()) {
            plan = plan.with_removal(format!("{resource_directory}/{stale}"));
        }
    }
    if resources.present {
        plan = plan.with_file(
            format!("{resource_directory}/.nexa-plugin-resources"),
            format!("{}\n", staged_now.join("\n")),
        );
    } else {
        plan = plan.with_removal(format!("{resource_directory}/.nexa-plugin-resources"));
    }
    match templates::android_firebase_resources(plugins, config)? {
        Some(resources) => {
            plan = plan.with_file(
                "android/app/src/main/res/values/nexa_firebase.xml",
                resources,
            );
        }
        None => {
            plan = plan.with_removal("android/app/src/main/res/values/nexa_firebase.xml");
        }
    }
    if dev_runtime {
        for (filename, content) in ANDROID_DEV_RUNTIME_FILES {
            plan = plan.with_file(
                format!("{source_directory}/{filename}"),
                dev_runtime_source_with_fonts(filename, content, package, module, font_catalog),
            );
        }
        // Shared portable renderer/JNI adapters plus the opt-in typed Dev
        // receiver. `NexaOTAAppRoot.kt` stays OTA-only; the Dev IR root is
        // still the generated entry point until a host negotiates the typed
        // transport.
        for (filename, contents) in ANDROID_OTA_RUNTIME_FILES {
            if *filename == "NexaOTAAppRoot.kt" {
                continue;
            }
            plan = plan.with_file(
                format!("{portable_source_directory}/{filename}"),
                (*contents).to_owned(),
            );
        }
        for (filename, contents) in ANDROID_PORTABLE_DEV_RUNTIME_FILES {
            plan = plan.with_file(
                format!("{portable_source_directory}/{filename}"),
                (*contents).to_owned(),
            );
        }
        plan = plan.with_file(
            format!("android/app/src/test/java/{package_path}/NexaDevPatchTest.kt"),
            dev_runtime_source_with_fonts(
                "NexaDevPatchTest.kt",
                ANDROID_DEV_RUNTIME_TEST,
                package,
                module,
                font_catalog,
            ),
        );
        plan = plan.with_file(
            format!("android/app/src/test/java/{package_path}/NexaDevNavigationTest.kt"),
            dev_runtime_source_with_fonts(
                "NexaDevNavigationTest.kt",
                ANDROID_DEV_NAVIGATION_TEST,
                package,
                module,
                font_catalog,
            ),
        );
        plan = plan.with_file(
            format!("android/app/src/test/java/{package_path}/NexaBottomSheetTest.kt"),
            dev_runtime_source_with_fonts(
                "NexaBottomSheetTest.kt",
                ANDROID_DEV_BOTTOM_SHEET_TEST,
                package,
                module,
                font_catalog,
            ),
        );
        plan = plan.with_file(
            "android/app/src/debug/AndroidManifest.xml",
            "<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"><uses-permission android:name=\"android.permission.INTERNET\"/><application android:usesCleartextTraffic=\"true\"/></manifest>\n",
        );
    } else {
        for (filename, _) in ANDROID_DEV_RUNTIME_FILES {
            plan = plan.with_removal(format!("{source_directory}/{filename}"));
        }
        for (filename, _) in ANDROID_PORTABLE_DEV_RUNTIME_FILES {
            plan = plan.with_removal(format!("{portable_source_directory}/{filename}"));
        }
        plan = plan.with_removal(format!(
            "android/app/src/test/java/{package_path}/NexaDevPatchTest.kt"
        ));
        plan = plan.with_removal(format!(
            "android/app/src/test/java/{package_path}/NexaDevNavigationTest.kt"
        ));
        plan = plan.with_removal(format!(
            "android/app/src/test/java/{package_path}/NexaBottomSheetTest.kt"
        ));
        plan = plan.with_removal(format!("{source_directory}/NexaDevPluginBridge.kt"));
        plan = plan.with_removal("android/app/src/debug/AndroidManifest.xml");
    }
    if !dev_runtime && !project_features.uses_network {
        // Older DevRuntime hosts emitted the Cronet adapter in this legacy
        // filename. AOT source-unit cleanup only removes NexaGenerated_*
        // files, so explicitly remove the adapter when the AOT app no longer
        // needs network transport.
        plan = plan.with_removal(format!("{source_directory}/NexaCronetConfig.kt"));
    }
    plan.validate()?;
    Ok(plan)
}

fn android_background_worker_source(package: &str, tasks: &[nexa_ir::BackgroundTask]) -> String {
    let mut schedules = String::new();
    for (index, task) in tasks.iter().enumerate() {
        schedules.push_str(&format!(
            "        workManager.enqueueUniquePeriodicWork(\n            \"{}\",\n            ExistingPeriodicWorkPolicy.UPDATE,\n            PeriodicWorkRequestBuilder<NexaBackgroundWorker>({}, TimeUnit.MINUTES)\n                .setInputData(workDataOf(\"nexaTaskIndex\" to {index}))\n                .build(),\n        )\n",
            task.identifier, task.interval_minutes
        ));
    }
    format!(
        "package {package}\n\nimport android.content.Context\nimport androidx.work.CoroutineWorker\nimport androidx.work.ExistingPeriodicWorkPolicy\nimport androidx.work.PeriodicWorkRequestBuilder\nimport androidx.work.WorkManager\nimport androidx.work.WorkerParameters\nimport androidx.work.workDataOf\nimport kotlinx.coroutines.CancellationException\nimport java.util.concurrent.TimeUnit\n\nclass NexaBackgroundWorker(context: Context, parameters: WorkerParameters) : CoroutineWorker(context, parameters) {{\n    override suspend fun doWork(): Result {{\n        NexaRuntime.bind(applicationContext)\n        return try {{\n            __nexaRunBackgroundTask(inputData.getInt(\"nexaTaskIndex\", -1))\n            Result.success()\n        }} catch (cancelled: CancellationException) {{\n            throw cancelled\n        }} catch (_: Exception) {{\n            Result.retry()\n        }}\n    }}\n\n    companion object {{\n        fun scheduleAll(context: Context) {{\n            val workManager = WorkManager.getInstance(context.applicationContext)\n{schedules}        }}\n    }}\n}}\n"
    )
}

fn copy_config_icons(root: &Path, app_name: &str, config: &ProjectConfig) -> Result<(), String> {
    let ios_source = config.ios_icon.as_ref().or(config.icon_source.as_ref());
    if let Some(source) = ios_source {
        if source.is_dir() {
            copy_directory_contents(
                source,
                &root
                    .join("ios")
                    .join(app_name)
                    .join("Assets.xcassets/AppIcon.appiconset"),
            )?;
        } else if source
            .extension()
            .is_some_and(|extension| extension == "icon")
        {
            let destination = root.join("ios").join(app_name).join("AppIcon.icon");
            assets::copy_icon_composer(source, &destination)?;
        } else {
            assets::generate_ios_icon(source, root, app_name)?;
        }
    }
    for source in &config.ios_alternate_icons {
        let name = source
            .file_stem()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("invalid alternate iOS icon path: {}", source.display()))?;
        assets::copy_icon_composer(
            source,
            &root.join("ios").join(app_name).join(format!("{name}.icon")),
        )?;
    }
    let android_source = config.android_icon.as_ref().or(config.icon_source.as_ref());
    if let Some(source) = android_source {
        assets::generate_android_icon(source, root)?;
    }
    for source in &config.android_alternate_icons {
        let name = source
            .file_stem()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("invalid alternate Android icon path: {}", source.display()))?
            .to_ascii_lowercase();
        assets::generate_android_icon_named(source, root, &name)?;
    }
    if let Some(splash) = &config.splash_source {
        generate_splash(splash, root, app_name)?;
    }
    Ok(())
}

fn generate_splash(source: &Path, root: &Path, app_name: &str) -> Result<(), String> {
    let image = image::open(source).map_err(|error| format!("{}: {error}", source.display()))?;
    let ios = root
        .join("ios")
        .join(app_name)
        .join("Assets.xcassets/NexaSplash.imageset");
    fs::create_dir_all(&ios).map_err(|error| error.to_string())?;
    image
        .save(ios.join("NexaSplash.png"))
        .map_err(|error| error.to_string())?;
    write_if_changed(
        &ios.join("Contents.json"),
        "{\"images\":[{\"filename\":\"NexaSplash.png\",\"idiom\":\"universal\"}],\"info\":{\"author\":\"xcode\",\"version\":1}}\n",
    )?;
    let android = root.join("android/app/src/main/res/drawable-nodpi");
    fs::create_dir_all(&android).map_err(|error| error.to_string())?;
    image
        .save(android.join("nexa_splash.png"))
        .map_err(|error| error.to_string())?;
    write_if_changed(
        &root.join("android/app/src/main/res/values/nexa_splash_theme.xml"),
        "<resources><style name=\"NexaSplashTheme\" parent=\"Theme.SplashScreen\"><item name=\"windowSplashScreenBackground\">#FFFFFFFF</item><item name=\"windowSplashScreenAnimatedIcon\">@drawable/nexa_splash</item><item name=\"postSplashScreenTheme\">@style/NexaAppTheme</item></style></resources>\n",
    )?;
    write_if_changed(
        &root.join("android/app/src/main/res/values-night/nexa_splash_theme.xml"),
        "<resources><style name=\"NexaSplashTheme\" parent=\"Theme.SplashScreen\"><item name=\"windowSplashScreenBackground\">#FF121212</item><item name=\"windowSplashScreenAnimatedIcon\">@drawable/nexa_splash</item><item name=\"postSplashScreenTheme\">@style/NexaAppTheme</item></style></resources>\n",
    )?;
    Ok(())
}

fn copy_directory_contents(source: &Path, destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination)
        .map_err(|error| format!("{}: {error}", destination.display()))?;
    for entry in fs::read_dir(source).map_err(|error| format!("{}: {error}", source.display()))? {
        let entry = entry.map_err(|error| format!("{}: {error}", source.display()))?;
        let source_path = entry.path();
        let destination_path = destination.join(entry.file_name());
        let metadata = fs::symlink_metadata(&source_path)
            .map_err(|error| format!("{}: {error}", source_path.display()))?;
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "icon resources cannot contain symlinks: {}",
                source_path.display()
            ));
        }
        if metadata.is_dir() {
            copy_directory_contents(&source_path, &destination_path)?;
        } else if metadata.is_file()
            && (!destination_path.is_file()
                || fs::read(&source_path)
                    .map_err(|error| format!("{}: {error}", source_path.display()))?
                    != fs::read(&destination_path).unwrap_or_default())
        {
            fs::copy(&source_path, &destination_path)
                .map_err(|error| format!("{}: {error}", destination_path.display()))?;
        }
    }
    Ok(())
}

/// Renders the iOS compile units for a host project.
///
/// Plugin bindings add an import that every generated file must see, and a
/// configuration enum that belongs at the end of the output. Both are applied
/// to the unit list directly, rather than by rewriting a concatenated string
/// and splitting it again.
fn ios_source_units(
    module: &Module,
    plugins: &[plugin_package::PluginPackage],
    config: &ProjectConfig,
    font_catalog: &nexa_codegen::FontCatalog,
    dev_runtime: bool,
) -> Result<
    (
        Vec<nexa_codegen::SourceUnit>,
        nexa_backend_swift::SwiftProjectFeatures,
    ),
    String,
> {
    let plugin_value_runtime = !dev_runtime && plugin_packages_require_value_runtime(plugins)?;
    let plugin_requires_network = plugins
        .iter()
        .any(|plugin| plugin.artifacts.requires_network);
    let (mut sources, project_features) = if dev_runtime {
        SwiftBackend.generate_for_dev_units_with_font_catalog_and_project_features(
            module,
            font_catalog.clone(),
        )
    } else if plugin_requires_network && plugin_value_runtime {
        SwiftBackend
            .generate_units_with_plugin_value_runtime_and_network_and_font_catalog_and_project_features(
                module,
                font_catalog.clone(),
            )
    } else if plugin_requires_network {
        SwiftBackend.generate_units_with_network_and_font_catalog_and_project_features(
            module,
            font_catalog.clone(),
        )
    } else if plugin_value_runtime {
        SwiftBackend.generate_units_with_plugin_value_runtime_and_font_catalog_and_project_features(
            module,
            font_catalog.clone(),
        )
    } else {
        SwiftBackend
            .generate_units_with_font_catalog_and_project_features(module, font_catalog.clone())
    };
    if dev_runtime {
        let contracts = dev_plugin_contracts(plugins)?;
        sources.units.push(nexa_codegen::SourceUnit {
            name: "NexaDevPluginBridge.swift".to_owned(),
            contents: nexa_codegen::plugin::render_dev_bridge_swift(&contracts)?,
        });
    }
    if module.plugins.is_empty() && (!dev_runtime || plugins.is_empty()) {
        return Ok((sources.into_files(&[], ""), project_features));
    }
    let plugin_config = plugins::render_swift_plugin_config(plugins, config);
    // Plugin bindings add an import every generated file must see.
    Ok((
        sources.into_files(&["import Foundation"], &plugin_config),
        project_features,
    ))
}

/// Produces the complete source set owned by the WidgetKit extension. Widget
/// declarations and their reachable helpers come from the Swift backend; a
/// plugin contributes extension code only when its manifest explicitly opts
/// into the extension target.
fn generated_ios_widget_sources(
    module: &Module,
    plugins: &[plugin_package::PluginPackage],
    config: &ProjectConfig,
) -> Result<Vec<NativeWidgetSource>, String> {
    if module.widgets.is_empty() {
        return Ok(Vec::new());
    }
    let generated = SwiftBackend
        .generate_widget_units(module)
        .map_err(|error| error.to_string())?;
    let mut extension_plugins = Vec::new();
    let mut selected_extension_sources = Vec::new();
    for (plugin_index, plugin) in plugins.iter().enumerate() {
        let extension_sources = plugins::native_plugin_extension_sources(plugin)?;
        if !extension_sources.is_empty() {
            extension_plugins.push(plugin.clone());
            selected_extension_sources.push((plugin_index, plugin, extension_sources));
        }
    }
    let plugin_config = plugins::render_swift_plugin_config(&extension_plugins, config);
    let files = generated
        .sources
        .into_files(&["import Foundation"], &plugin_config)
        .into_iter()
        .map(|unit| NativeWidgetSource {
            relative_path: unit.name,
            contents: unit.contents,
        })
        .collect::<Vec<_>>();
    let mut output = files;
    for (plugin_index, plugin, extension_sources) in selected_extension_sources {
        let contract = nexa_plugin_idl::parse_file(Path::new(&plugin.idl_path))?;
        output.push(NativeWidgetSource {
            relative_path: format!("NexaPluginExtension{plugin_index}_Bindings.swift"),
            contents: crate::plugin::render_swift_bindings(&contract)?,
        });
        for (source_index, (source, _)) in extension_sources.into_iter().enumerate() {
            let stem = source
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("PluginSource")
                .chars()
                .map(|character| {
                    if character.is_ascii_alphanumeric() || character == '_' {
                        character
                    } else {
                        '_'
                    }
                })
                .collect::<String>();
            output.push(NativeWidgetSource {
                relative_path: format!(
                    "NexaPluginExtension{plugin_index}_{source_index}_{stem}.swift"
                ),
                contents: fs::read_to_string(&source)
                    .map_err(|error| format!("{}: {error}", source.display()))?,
            });
        }
    }
    output.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    Ok(output)
}

/// Reads a previous generated-file marker only for deleting outputs from the
/// retired hand-authored widget scaffold. Invalid or escaping entries are
/// ignored so stale marker contents cannot name paths outside generated roots.
fn read_generated_marker(marker: &Path) -> Result<Vec<String>, String> {
    if !marker.is_file() {
        return Ok(Vec::new());
    }
    let contents =
        fs::read_to_string(marker).map_err(|error| format!("{}: {error}", marker.display()))?;
    Ok(contents
        .lines()
        .filter(|line| {
            !line.is_empty()
                && Path::new(line)
                    .components()
                    .all(|component| matches!(component, std::path::Component::Normal(_)))
        })
        .map(str::to_owned)
        .collect())
}

fn validate_android_widget_resources(
    resources: &[nexa_codegen::SourceUnit],
    module: &Module,
) -> Result<(), String> {
    let mut paths = std::collections::HashSet::new();
    paths.insert("values/nexa_widget_strings.xml".to_owned());
    paths.insert("xml/nexa_widget_info.xml".to_owned());
    for index in 0..module.widgets.len() {
        paths.insert(format!(
            "xml/{}.xml",
            templates::android_widget_resource_name(index)
        ));
    }
    for resource in resources {
        let path = Path::new(&resource.name);
        if path.as_os_str().is_empty()
            || path.is_absolute()
            || path
                .components()
                .any(|component| !matches!(component, std::path::Component::Normal(_)))
        {
            return Err(format!(
                "Android widget resource path `{}` must be relative to `src/main/res`",
                resource.name
            ));
        }
        if !paths.insert(resource.name.clone()) {
            return Err(format!(
                "Android widget resource `{}` conflicts with another generated widget resource",
                resource.name
            ));
        }
    }
    Ok(())
}

fn dev_plugin_contracts(
    plugins: &[plugin_package::PluginPackage],
) -> Result<Vec<(String, nexa_plugin_idl::PluginIdl)>, String> {
    plugins
        .iter()
        .map(|plugin| {
            let contract = nexa_plugin_idl::parse_file(Path::new(&plugin.idl_path))?;
            Ok((plugin.namespace.clone(), contract))
        })
        .collect()
}

fn plugin_packages_require_value_runtime(
    plugins: &[plugin_package::PluginPackage],
) -> Result<bool, String> {
    for plugin in plugins {
        let contract = nexa_plugin_idl::parse_file(Path::new(&plugin.idl_path))?;
        if contract.interfaces.iter().any(|interface| {
            interface
                .methods
                .iter()
                .any(|method| !method.type_parameters.is_empty())
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn write_if_changed(path: &Path, contents: &str) -> Result<(), String> {
    if path.is_file() && fs::read_to_string(path).ok().as_deref() == Some(contents) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    fs::write(path, contents).map_err(|error| format!("{}: {error}", path.display()))
}

fn type_name(value: &str) -> String {
    let mut result = String::new();
    for character in value.chars() {
        if character.is_ascii_alphanumeric() || character == '_' {
            result.push(character);
        }
    }
    if result.starts_with(|character: char| character.is_ascii_digit()) {
        result.insert(0, 'N');
    }
    result
}

fn json_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn swift_escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

fn kotlin_escape(value: &str) -> String {
    swift_escape(value)
}

fn source_app_name(path: &Path) -> Option<String> {
    let source = fs::read_to_string(path).ok()?;
    nexa_syntax::parse_program(&source)
        .ok()?
        .app
        .map(|app| app.name)
}

fn project_cache_is_current(
    output: &Path,
    app_name: &str,
    target: ProjectTarget,
    cache_key: &str,
    config: &ProjectConfig,
    ota_host: bool,
) -> bool {
    let Ok(manifest) = fs::read_to_string(output.join("nexa.project.json")) else {
        return false;
    };
    if !manifest.contains(&format!("\"cacheKey\": \"{cache_key}\"")) {
        return false;
    }
    if !output.join("README.md").is_file() {
        return false;
    }
    if !output.join("nexa.sources.json").is_file() {
        return false;
    }
    let needs_ios = matches!(target, ProjectTarget::Ios | ProjectTarget::All);
    let needs_android = matches!(target, ProjectTarget::Android | ProjectTarget::All);
    if needs_ios {
        for path in [
            output
                .join("ios")
                .join(app_name)
                .join("NexaGenerated.swift"),
            output
                .join("ios")
                .join(app_name)
                .join(format!("{app_name}App.swift")),
            output.join("ios").join(app_name).join("Info.plist"),
            output
                .join("ios")
                .join(format!("{app_name}.xcodeproj/project.pbxproj")),
        ] {
            if !path.is_file() {
                return false;
            }
        }
        if manifest.contains("\"iosPrivacyManifest\": true")
            && !output
                .join("ios")
                .join(app_name)
                .join("PrivacyInfo.xcprivacy")
                .is_file()
        {
            return false;
        }
        if ota_host
            && [
                output.join(format!(
                    "ios/{app_name}/Assets.xcassets/NexaBaseline.dataset/NexaBaseline.nxb"
                )),
                output.join(format!("ios/{app_name}/NexaOTAAppRoot.swift")),
                output.join(format!("ios/{app_name}/NexaPortableRuntime.swift")),
            ]
            .iter()
            .any(|path| !path.is_file())
        {
            return false;
        }
    }
    if needs_android {
        let package = &config.android_application_id;
        let package_path = package.replace('.', "/");
        for path in [
            output
                .join("android/app/src/main/java")
                .join(&package_path)
                .join("NexaGenerated.kt"),
            output
                .join("android/app/src/main/java")
                .join(&package_path)
                .join("MainActivity.kt"),
            output.join("android/app/build.gradle.kts"),
            output.join("android/build.gradle.kts"),
            output.join("android/settings.gradle.kts"),
            output.join("android/gradle.properties"),
            output.join("android/gradlew"),
            output.join("android/gradlew.bat"),
            output.join("android/gradle/wrapper/gradle-wrapper.jar"),
            output.join("android/gradle/wrapper/gradle-wrapper.properties"),
            output.join("android/app/proguard-rules.pro"),
            output.join("android/app/src/main/AndroidManifest.xml"),
        ] {
            if !path.is_file() {
                return false;
            }
        }
        if ota_host
            && [
                output.join("android/app/src/main/assets/nexa-baseline.nxb"),
                output
                    .join("android/app/src/main/java/dev/nexa/runtime/portable/NexaOTAAppRoot.kt"),
                output.join("android/app/src/main/cpp/CMakeLists.txt"),
                output.join("android/app/src/main/cpp/NexaPortableBindingsJni.cpp"),
                output.join("android/app/src/main/cpp/nexa-runtime/include/nexa_runtime_ffi.h"),
            ]
            .iter()
            .any(|path| !path.is_file())
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use nexa_codegen::Backend;
    use nexa_compiler::{Target, compile_file_with_warnings_for_targets};
    use nexa_testkit::TestProject;

    use super::{
        KotlinBackend, ProjectPlan, SHARED_ICONS, SwiftBackend, dev_icon_font_assets,
        dev_runtime_source, dev_runtime_source_with_fonts, generate_splash,
        ios_runtime_build_environment, kotlin_network_plugin_bridge_source, plugin_package,
        plugins, writers,
    };

    #[test]
    fn ios_ota_runtime_build_uses_the_framework_deployment_floor() {
        assert_eq!(
            ios_runtime_build_environment(),
            [("IPHONEOS_DEPLOYMENT_TARGET".to_owned(), "15.0".to_owned(),)]
        );
    }

    #[test]
    fn runtime_artifact_modes_select_the_matching_rust_feature_set() {
        use super::RuntimeArtifactMode;
        assert!(
            RuntimeArtifactMode::Dev.features().is_empty(),
            "Dev hosts must not compile the OTA update store"
        );
        assert_eq!(RuntimeArtifactMode::Ota.features(), ["ota-store"]);
    }

    #[test]
    fn android_portable_cmake_matches_the_host_mode() {
        let dev = super::android_portable_cmake("", false);
        assert!(dev.contains("nexa_portable_bindings"));
        assert!(dev.contains("NexaPortableBindingsJni.cpp"));
        assert!(!dev.contains("NexaPortableUpdateStoreJni.cpp"));
        assert!(!dev.contains("NEXA_ENABLE_OTA_STORE"));
        let ota = super::android_portable_cmake("", true);
        assert!(ota.contains("NexaPortableUpdateStoreJni.cpp"));
        assert!(ota.contains("NEXA_ENABLE_OTA_STORE=1"));
    }

    #[test]
    fn ota_host_generation_embeds_portable_runtime_and_aot_generation_removes_it() {
        let project = TestProject::new("nexa-ota-host-project-plan");
        let entry = project.write_app(r#"app PortableOTA { Text("OTA baseline") }"#);
        let public_key = (0..=u8::MAX)
            .find_map(|seed| {
                let bytes = ed25519_dalek::SigningKey::from_bytes(&[seed; 32])
                    .verifying_key()
                    .to_bytes();
                (bytes.contains(&0x80) && bytes.contains(&0xff)).then_some(bytes)
            })
            .expect("a deterministic Ed25519 test key includes 0x80 and 0xff");
        let public_key_hex = public_key
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let trusted_root_path = project.join("config/ota/root.json");
        std::fs::create_dir_all(trusted_root_path.parent().unwrap())
            .expect("create TUF config directory");
        let fixture_trusted_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../nexa-updates/tests/data/consistent-snapshots/metadata/1.root.json");
        std::fs::copy(&fixture_trusted_root, &trusted_root_path).expect("copy valid test TUF root");
        let config_source = format!(
            "config {{ ota {{ channel: \"beta-2\", trustedKeys {{ \"release-2026\" {{ publicKey: \"{public_key_hex}\", validFromSequence: 4 }} }}, repository {{ trustedRoot: \"config/ota/root.json\", metadataUrl: \"https://updates.example/metadata/\", targetsUrl: \"https://updates.example/targets/\", targetName: \"production/mobile.nxota\" }} }} }}"
        );
        std::fs::write(project.join("nexa.config.nx"), config_source)
            .expect("write OTA host trust configuration");
        let output = project.join("generated");
        let ota_args = vec![
            entry.display().to_string(),
            "--target".to_owned(),
            "all".to_owned(),
            "--out".to_owned(),
            output.display().to_string(),
            "--name".to_owned(),
            "PortableOTA".to_owned(),
            "--host-mode".to_owned(),
            "ota".to_owned(),
        ];
        super::run_with_summary(&ota_args, false).expect("generate OTA native hosts");

        let android = output.join("android");
        let baseline = std::fs::read(android.join("app/src/main/assets/nexa-baseline.nxb"))
            .expect("Android embeds the portable baseline");
        assert!(baseline.starts_with(b"NXB\0"));
        assert_eq!(
            std::fs::read(android.join("app/src/main/assets/nexa-tuf-root.json"))
                .expect("Android packages the host-owned TUF root"),
            std::fs::read(&fixture_trusted_root).unwrap()
        );
        assert!(
            std::fs::read_to_string(android.join("app/src/main/cpp/CMakeLists.txt"))
                .expect("Android CMake plan")
                .contains("nexa_portable_bindings")
        );
        assert!(
            std::fs::read_to_string(android.join("app/build.gradle.kts"))
                .expect("Android OTA Gradle plan")
                .contains("ndkVersion = \"28.2.13676358\""),
            "OTA Gradle host should pin its runtime NDK"
        );
        assert!(
            android
                .join("app/src/main/java/dev/nexa/runtime/portable/NexaOTAAppRoot.kt")
                .is_file()
        );
        assert!(
            android
                .join(
                    "app/src/main/java/dev/nexa/runtime/portable/NexaPortableInstalledResources.kt"
                )
                .is_file(),
            "Android OTA packages the selected artifact's verified resource resolver"
        );
        let android_ota_root = std::fs::read_to_string(
            android.join("app/src/main/java/dev/nexa/runtime/portable/NexaOTAAppRoot.kt"),
        )
        .expect("generated Android OTA root");
        assert!(android_ota_root.contains("channel = \"beta-2\""));
        assert!(android_ota_root.contains("keyId = \"release-2026\""));
        assert!(android_ota_root.contains("validFromSequence = 4uL"));
        assert!(android_ota_root.contains("byteArrayOf("));
        assert!(android_ota_root.contains("-128"));
        assert!(android_ota_root.contains("-1"));
        assert!(android_ota_root.contains("metadataUrl = \"https://updates.example/metadata/\""));
        assert!(android_ota_root.contains("targetsUrl = \"https://updates.example/targets/\""));
        assert!(android_ota_root.contains("targetName = \"production/mobile.nxota\""));
        assert!(android_ota_root.contains("withContext(Dispatchers.IO)"));
        assert!(!android_ota_root.contains("__NEXA_OTA_HAS_TUF_REPOSITORY__"));
        assert!(
            std::fs::read_to_string(
                android.join("app/src/main/java/com/nexa/portableota/MainActivity.kt")
            )
            .expect("generated Android activity")
            .contains("dev.nexa.runtime.portable.NexaOTAAppRoot()")
        );

        let ios = output.join("ios/PortableOTA");
        let ios_baseline =
            std::fs::read(ios.join("Assets.xcassets/NexaBaseline.dataset/NexaBaseline.nxb"))
                .expect("iOS embeds the portable baseline");
        assert!(ios_baseline.starts_with(b"NXB\0"));
        assert_eq!(
            std::fs::read(ios.join("Assets.xcassets/NexaTufRoot.dataset/NexaTufRoot.json"))
                .expect("iOS packages the host-owned TUF root"),
            std::fs::read(&fixture_trusted_root).unwrap()
        );
        assert!(ios.join("NexaPortableRuntime.swift").is_file());
        assert!(ios.join("NexaOTAAppRoot.swift").is_file());
        // Every staged portable source must land in the OTA host; a file
        // added to a runtime directory but not to the staging list (the
        // NexaVmStateSnapshotCodec incident) must fail here, not at
        // generated-host compile time.
        for (filename, _) in super::ios_ota_runtime_files() {
            assert!(
                ios.join(filename).is_file(),
                "iOS OTA host stages {filename}"
            );
        }
        for (filename, _) in super::ANDROID_OTA_RUNTIME_FILES {
            assert!(
                android
                    .join("app/src/main/java/dev/nexa/runtime/portable")
                    .join(filename)
                    .is_file(),
                "Android OTA host stages {filename}"
            );
        }
        let ios_ota_root = std::fs::read_to_string(ios.join("NexaOTAAppRoot.swift"))
            .expect("generated iOS OTA root");
        assert!(ios_ota_root.contains("channel: \"beta-2\""));
        assert!(ios_ota_root.contains("NexaTrustedBundleKey(id: \"release-2026\""));
        assert!(ios_ota_root.contains("validFromSequence: 4"));
        assert!(ios_ota_root.contains("Data(["));
        assert!(ios_ota_root.contains("0x80"));
        assert!(ios_ota_root.contains("0xff"));
        assert!(ios_ota_root.contains("https://updates.example/metadata/"));
        assert!(ios_ota_root.contains("production/mobile.nxota"));
        assert!(ios_ota_root.contains("await store.stageTufTarget"));
        let ios_project =
            std::fs::read_to_string(output.join("ios/PortableOTA.xcodeproj/project.pbxproj"))
                .expect("generated iOS project");
        assert!(ios_project.contains("NexaRuntime.xcframework"));
        for (filename, _) in super::ios_ota_runtime_files() {
            assert!(
                ios_project.contains(filename),
                "OTA Xcode project references staged portable file {filename}"
            );
        }
        assert!(ios_project.contains("NEXA_ENABLE_OTA_STORE"));
        assert!(ios_project.contains(
            "SWIFT_ACTIVE_COMPILATION_CONDITIONS = ( \"$(inherited)\", \"NEXA_ENABLE_OTA_STORE\" )"
        ));
        assert!(ios_project.contains(
            "GCC_PREPROCESSOR_DEFINITIONS = ( \"$(inherited)\", \"NEXA_ENABLE_OTA_STORE=1\" )"
        ));

        let project_manifest = output.join("nexa.project.json");
        let read_cache_key = || {
            let manifest: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&project_manifest).unwrap()).unwrap();
            manifest["cacheKey"].as_str().unwrap().to_owned()
        };
        let original_cache_key = read_cache_key();
        let rotated_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../nexa-updates/tests/data/rotated-root/1.root.json");
        std::fs::copy(&rotated_root, &trusted_root_path).expect("replace with valid rotated root");
        super::run_with_summary(&ota_args, false)
            .expect("root metadata change invalidates the OTA project cache");
        assert_ne!(original_cache_key, read_cache_key());
        assert_eq!(
            std::fs::read(android.join("app/src/main/assets/nexa-tuf-root.json")).unwrap(),
            std::fs::read(&rotated_root).unwrap()
        );

        let aot_args = ota_args[..ota_args.len() - 2].to_vec();
        super::run_with_summary(&aot_args, false).expect("regenerate pure AOT hosts");
        assert!(
            !android
                .join("app/src/main/assets/nexa-baseline.nxb")
                .exists()
        );
        assert!(!android.join("app/src/main/cpp/CMakeLists.txt").exists());
        assert!(
            !android
                .join("app/src/main/java/dev/nexa/runtime/portable/NexaOTAAppRoot.kt")
                .exists()
        );
        assert!(
            !android
                .join(
                    "app/src/main/java/dev/nexa/runtime/portable/NexaPortableInstalledResources.kt"
                )
                .exists(),
            "pure AOT output removes the portable resource runtime"
        );
        assert!(
            !ios.join("Assets.xcassets/NexaBaseline.dataset/NexaBaseline.nxb")
                .exists()
        );
        assert!(
            !android
                .join("app/src/main/assets/nexa-tuf-root.json")
                .exists()
        );
        assert!(
            !ios.join("Assets.xcassets/NexaTufRoot.dataset/NexaTufRoot.json")
                .exists()
        );
        assert!(!ios.join("NexaPortableRuntime.swift").exists());
        assert!(!ios.join("NexaOTAAppRoot.swift").exists());
        for (filename, _) in super::ios_ota_runtime_files() {
            assert!(
                !ios.join(filename).exists(),
                "pure AOT output removes staged iOS portable file {filename}"
            );
        }
        for (filename, _) in super::ANDROID_OTA_RUNTIME_FILES {
            assert!(
                !android
                    .join("app/src/main/java/dev/nexa/runtime/portable")
                    .join(filename)
                    .exists(),
                "pure AOT output removes staged Android portable file {filename}"
            );
        }
        let aot_ios_project =
            std::fs::read_to_string(output.join("ios/PortableOTA.xcodeproj/project.pbxproj"))
                .expect("regenerated AOT iOS project");
        for (filename, _) in super::ios_ota_runtime_files() {
            assert!(
                !aot_ios_project.contains(filename),
                "pure AOT Xcode project must not reference portable file {filename}"
            );
        }
        assert!(
            !std::fs::read_to_string(output.join("ios/PortableOTA.xcodeproj/project.pbxproj"))
                .expect("regenerated AOT iOS project")
                .contains("NexaRuntime.xcframework")
        );
    }

    #[test]
    fn dev_host_generation_stages_portable_dev_runtime_and_aot_generation_removes_it() {
        let project = TestProject::new("nexa-dev-portable-staging");
        let entry = project.write_app(r#"app PortableDev { Text("dev baseline") }"#);
        std::fs::write(
            project.join("nexa.config.nx"),
            "config { android { minSdk: 24 } }\n",
        )
        .expect("write DevRuntime minimum SDK config");
        let output = project.join("generated");
        crate::generate_dev_project(
            &entry,
            "all",
            &output,
            "PortableDev",
            "ws://127.0.0.1:43210",
            "0123456789abcdef0123456789abcdef",
        )
        .expect("generate dev hosts");

        let ios = output.join("ios/PortableDev");
        let android = output.join("android");
        let android_source = android.join("app/src/main/java/com/nexa/portabledev");
        let android_portable = android.join("app/src/main/java/dev/nexa/runtime/portable");
        for (filename, _) in super::IOS_DEV_RUNTIME_FILES
            .iter()
            .chain(super::IOS_PORTABLE_RUNTIME_FILES)
            .chain(super::IOS_PORTABLE_DEV_RUNTIME_FILES)
        {
            assert!(
                ios.join(filename).is_file(),
                "Dev iOS host stages {filename}"
            );
        }
        // Update-store adapters are OTA-only: Dev hosts do not define
        // `NEXA_ENABLE_OTA_STORE` and must not carry OTA material.
        for (filename, _) in super::IOS_OTA_STORE_RUNTIME_FILES {
            assert!(
                !ios.join(filename).exists(),
                "Dev iOS host must not stage OTA store source {filename}"
            );
        }
        assert!(
            !ios.join("Assets.xcassets/NexaBaseline.dataset/NexaBaseline.nxb")
                .exists(),
            "Dev iOS host must not embed an OTA baseline"
        );
        assert!(
            !ios.join("Assets.xcassets/NexaTufRoot.dataset/NexaTufRoot.json")
                .exists(),
            "Dev iOS host must not embed a TUF root"
        );
        assert!(!ios.join("NexaOTAAppRoot.swift").exists());
        for (filename, _) in super::ANDROID_DEV_RUNTIME_FILES {
            assert!(
                android_source.join(filename).is_file(),
                "Dev Android host stages {filename}"
            );
        }
        for (filename, _) in super::ANDROID_OTA_RUNTIME_FILES {
            // The OTA entry point is generated only for OTA hosts.
            if *filename == "NexaOTAAppRoot.kt" {
                continue;
            }
            assert!(
                android_portable.join(filename).is_file(),
                "Dev Android host stages shared portable runtime {filename}"
            );
        }
        for (filename, _) in super::ANDROID_PORTABLE_DEV_RUNTIME_FILES {
            assert!(
                android_portable.join(filename).is_file(),
                "Dev Android host stages typed receiver {filename}"
            );
        }
        let dev_cpp = android.join("app/src/main/cpp");
        assert!(
            dev_cpp.join("NexaPortableBindingsJni.cpp").is_file(),
            "Dev Android host packages the portable JNI bridge"
        );
        assert!(
            !dev_cpp.join("NexaPortableUpdateStoreJni.cpp").exists(),
            "Dev Android host must not package the OTA update-store JNI bridge"
        );
        assert!(
            dev_cpp
                .join("nexa-runtime/include/nexa_runtime_ffi.h")
                .is_file(),
            "Dev Android host packages the Rust FFI header"
        );
        let dev_cmake = std::fs::read_to_string(dev_cpp.join("CMakeLists.txt"))
            .expect("Dev Android CMake plan");
        assert!(
            dev_cmake
                .contains("add_library(nexa_portable_bindings SHARED NexaPortableBindingsJni.cpp)")
        );
        assert!(dev_cmake.contains("nexa_runtime_ffi STATIC IMPORTED"));
        assert!(!dev_cmake.contains("NexaPortableUpdateStoreJni.cpp"));
        assert!(!dev_cmake.contains("NEXA_ENABLE_OTA_STORE"));
        let dev_gradle = std::fs::read_to_string(android.join("app/build.gradle.kts"))
            .expect("Dev Android Gradle plan");
        assert!(dev_gradle.contains("externalNativeBuild"));
        assert!(dev_gradle.contains("ndkVersion = \"28.2.13676358\""));
        assert!(
            !android
                .join("app/src/main/assets/nexa-baseline.nxb")
                .exists(),
            "Dev Android host must not embed an OTA baseline"
        );
        assert!(
            !android
                .join("app/src/main/assets/nexa-tuf-root.json")
                .exists(),
            "Dev Android host must not embed a TUF root"
        );

        // The portable root is the default entry; it negotiates
        // `program_delta_v1` and falls back to the Dev IR root explicitly.
        assert!(
            std::fs::read_to_string(ios.join("PortableDevApp.swift"))
                .expect("generated iOS app entry")
                .contains("NexaPortableDevRuntimeRoot")
        );
        assert!(
            std::fs::read_to_string(android_source.join("MainActivity.kt"))
                .expect("generated Android activity")
                .contains("NexaPortableDevRuntimeRoot")
        );
        let dev_ios_project =
            std::fs::read_to_string(output.join("ios/PortableDev.xcodeproj/project.pbxproj"))
                .expect("generated Dev iOS project");
        assert!(
            dev_ios_project.contains("NexaRuntime.xcframework"),
            "Dev iOS project links the Rust NexaRuntime XCFramework"
        );
        for (filename, _) in super::IOS_PORTABLE_RUNTIME_FILES
            .iter()
            .chain(super::IOS_PORTABLE_DEV_RUNTIME_FILES)
        {
            assert!(
                dev_ios_project.contains(filename),
                "Dev Xcode project references staged portable file {filename}"
            );
        }
        for (filename, _) in super::IOS_OTA_STORE_RUNTIME_FILES {
            assert!(
                !dev_ios_project.contains(filename),
                "Dev Xcode project must not reference OTA store source {filename}"
            );
        }
        assert!(!dev_ios_project.contains("NEXA_ENABLE_OTA_STORE"));

        crate::generate_project(&entry, "all", &output, "PortableDev")
            .expect("regenerate AOT hosts");
        for (filename, _) in super::IOS_PORTABLE_DEV_RUNTIME_FILES {
            assert!(
                !ios.join(filename).exists(),
                "pure AOT output removes staged iOS portable dev file {filename}"
            );
        }
        for (filename, _) in super::ANDROID_PORTABLE_DEV_RUNTIME_FILES {
            assert!(
                !android_portable.join(filename).exists(),
                "pure AOT output removes staged Android portable dev file {filename}"
            );
        }
        let aot_ios_project =
            std::fs::read_to_string(output.join("ios/PortableDev.xcodeproj/project.pbxproj"))
                .expect("regenerated AOT iOS project");
        for (filename, _) in super::IOS_PORTABLE_DEV_RUNTIME_FILES {
            assert!(
                !aot_ios_project.contains(filename),
                "pure AOT Xcode project must not reference portable dev file {filename}"
            );
        }
        assert!(
            !aot_ios_project.contains("NexaRuntime.xcframework"),
            "pure AOT Xcode project must not link the portable runtime"
        );
        assert!(
            !android.join("app/src/main/cpp/CMakeLists.txt").exists(),
            "pure AOT Android project must not keep the portable CMake target"
        );
        assert!(
            !android
                .join("app/src/main/cpp/NexaPortableBindingsJni.cpp")
                .exists(),
            "pure AOT Android project must not keep the portable JNI bridge"
        );
    }

    #[test]
    fn unresolved_custom_text_fonts_report_a_project_configuration_error() {
        let module = nexa_compiler::compile(
            r##"app MissingFont {  Text("Assigned tasks", fontFamily: "Brand Display")  }"##,
        )
        .expect("compile missing font fixture");
        let error =
            super::validate_font_family_references(&module, &nexa_codegen::FontCatalog::default())
                .expect_err("unresolved font family must be rejected");

        assert!(error.contains("`Brand Display`"));
        assert!(error.contains("assets/fonts/"));
        assert!(error.contains("assets.fonts"));
    }

    #[test]
    fn generated_svg_icon_fonts_are_not_validated_as_text_font_families() {
        let project = TestProject::new("nexa-svg-icon-font-validation");
        let fixture_fonts = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/component-parity/assets/fonts");
        std::fs::create_dir_all(project.join("assets/fonts"))
            .expect("create temporary project font directory");
        std::fs::copy(
            fixture_fonts.join("gilroy_regular.ttf"),
            project.join("assets/fonts/gilroy_regular.ttf"),
        )
        .expect("copy the discovered text font");
        let svg = project.join("assets/icons/Brand/heart.svg");
        std::fs::create_dir_all(svg.parent().expect("SVG parent"))
            .expect("create custom icon set directory");
        std::fs::write(
            &svg,
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M12 21 3 12a5 5 0 0 1 9-5 5 5 0 0 1 9 5z"/></svg>"##,
        )
        .expect("write the custom SVG icon");
        let entry = project.write_app(
            r##"app IconFontValidation {
                Text("Assigned task", fontFamily: "Gilroy")
                Icon(Icons.Brand.heart, description: "Save task", size: 24)
             }"##,
        );

        let module = nexa_compiler::compile_file(&entry)
            .expect("compile the text and auto-converted SVG icon");
        let catalog = super::assets::load_font_catalog(project.path(), &[])
            .expect("discover only project text fonts");
        super::validate_font_family_references(&module, &catalog)
            .expect("generated icon font names are resolved through the icon pipeline");
    }

    #[test]
    fn discovered_text_font_family_uses_deterministic_weight_fallback_on_both_backends() {
        let project = TestProject::new("nexa-text-font-weight-fallback");
        let fixture_fonts = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/component-parity/assets/fonts");
        std::fs::create_dir_all(project.join("assets/fonts"))
            .expect("create temporary project font directory");
        for filename in ["gilroy_regular.ttf", "gilroy_semibold.ttf"] {
            std::fs::copy(
                fixture_fonts.join(filename),
                project.join("assets/fonts").join(filename),
            )
            .expect("copy the parity font face");
        }
        let entry = project.write_app(
            r##"app TextFontFallbackProbe {
                Text("Normal face", fontFamily: "Gilroy", fontWeight: Normal)
                Text("Medium fallback", fontFamily: "Gilroy", fontWeight: Medium)
                Text("Semibold face", fontFamily: "Gilroy", fontWeight: Semibold)
                Text("Bold fallback", fontFamily: "Gilroy", fontWeight: Bold)
             }"##,
        );
        let catalog = super::assets::load_font_catalog(project.path(), &[])
            .expect("discover font families from embedded font metadata");
        assert_eq!(
            catalog
                .resolve("Gilroy", nexa_ir::FontWeight::Medium)
                .expect("resolve the closest face for Medium")
                .weight,
            nexa_ir::FontWeight::Normal,
            "the shared fallback prefers Regular for a missing Medium face"
        );
        assert_eq!(
            catalog
                .resolve("Gilroy", nexa_ir::FontWeight::Bold)
                .expect("resolve the closest face for Bold")
                .weight,
            nexa_ir::FontWeight::Semibold,
            "the shared fallback prefers Semibold for a missing Bold face"
        );

        let compilations =
            compile_file_with_warnings_for_targets(&entry, &[Target::Swift, Target::Kotlin])
                .expect("compile font-family samples for both native targets");
        let swift = SwiftBackend
            .generate_units_with_font_catalog_and_project_features(
                &compilations[0].module,
                catalog.clone(),
            )
            .0
            .units
            .into_iter()
            .map(|unit| unit.contents)
            .collect::<Vec<_>>()
            .join("\n");
        let kotlin = KotlinBackend
            .generate_units_with_font_catalog_and_project_features(&compilations[1].module, catalog)
            .0
            .units
            .into_iter()
            .map(|unit| unit.contents)
            .collect::<Vec<_>>()
            .join("\n");

        assert!(swift.contains(".custom(\"Gilroy-Regular\""));
        assert!(swift.contains(".custom(\"Gilroy-Semibold\""));
        assert!(kotlin.contains("R.font.gilroy_regular, weight = FontWeight.Normal"));
        assert!(kotlin.contains("R.font.gilroy_semibold, weight = FontWeight.SemiBold"));
    }

    #[test]
    fn text_input_only_aot_keeps_locale_and_layout_helpers_without_icon_dependency() {
        let project = TestProject::new("nexa-text-input-only-aot");
        let entry = project.write_app(
            r##"app TextInputOnly { state query: String = ""
                Column(width: Fill, height: Fill, gap: 16, padding: 16) {
                    TextInput(value: query, placeholder: "Search tasks", clearable: true)
                }
             }"##,
        );
        let compilations =
            compile_file_with_warnings_for_targets(&entry, &[Target::Swift, Target::Kotlin])
                .expect("compile a TextInput-only app for both native targets");

        let swift = SwiftBackend
            .generate_units(&compilations[0].module)
            .units
            .into_iter()
            .map(|unit| unit.contents)
            .collect::<Vec<_>>()
            .join("\n");
        let (kotlin_sources, kotlin_features) =
            KotlinBackend.generate_units_with_project_features(&compilations[1].module);
        let kotlin = kotlin_sources
            .units
            .into_iter()
            .map(|unit| unit.contents)
            .collect::<Vec<_>>()
            .join("\n");

        assert!(swift.contains("static func localizedString("));
        assert!(swift.contains("NexaLocale.localizedString(key:"));
        assert!(
            kotlin.contains("internal val LocalNexaTextAlignment ="),
            "layout/text references in generated Kotlin: {}",
            kotlin
                .lines()
                .filter(|line| {
                    line.contains("NexaColumnPrimitive")
                        || line.contains("TextInput")
                        || line.contains("query")
                        || line.contains("LocalNexaTextAlignment")
                        || line.contains("LocalNexaLayoutOverflowAlignment")
                })
                .collect::<Vec<_>>()
                .join("\n")
        );
        assert!(kotlin.contains("internal val LocalNexaLayoutOverflowAlignment ="));
        assert!(!kotlin.contains("internal fun NexaTextPrimitive("));
        assert!(!kotlin.contains("androidx.compose.material.icons.Icons"));
        assert!(!kotlin_features.uses_system_icons);
    }

    #[test]
    fn android_plugin_network_bridge_reuses_the_configured_app_client() {
        let source = kotlin_network_plugin_bridge_source("com.mazica.android");

        assert!(source.contains("package dev.nexa.core"));
        assert!(
            source
                .contains("typealias NexaNetworkResponse = com.mazica.android.NexaNetworkResponse")
        );
        assert!(source.contains("com.mazica.android.NexaNetwork.cronetEngine(context)"));
        assert!(source.contains("com.mazica.android.NexaNetwork.cronetExecutor()"));
        assert!(source.contains("com.mazica.android.NexaNetwork.fetch("));
        assert!(source.contains("com.mazica.android.NexaNetwork.download("));
    }

    #[test]
    fn native_dev_runtime_schemas_use_canonical_rust_versions() {
        let module = nexa_compiler::compile(r##"app DevIrVersionProbe {  Text("Ready")  }"##)
            .expect("compile the Dev IR version fixture");
        let swift = dev_runtime_source(
            "NexaDevSchema.swift",
            include_str!("../../../runtime/ios/NexaDevSchema.swift"),
            "",
            &module,
        );
        let kotlin = dev_runtime_source(
            "NexaDevSchema.kt",
            include_str!("../../../runtime/android/NexaDevSchema.kt"),
            "dev.nexa",
            &module,
        );
        let version = nexa_dev_ir::DEV_IR_FORMAT_VERSION;
        let protocol_version = nexa_dev_protocol::PROTOCOL_VERSION;

        assert!(swift.contains(&format!("protocolVersion: Int = {protocol_version}")));
        assert!(swift.contains(&format!("devIRFormatVersion: Int = {version}")));
        assert!(kotlin.contains(&format!("PROTOCOL_VERSION: Int = {protocol_version}")));
        assert!(kotlin.contains(&format!("DEV_IR_FORMAT_VERSION: Int = {version}")));
        assert!(!swift.contains(nexa_dev_protocol::PROTOCOL_VERSION_TOKEN));
        assert!(!kotlin.contains(nexa_dev_protocol::PROTOCOL_VERSION_TOKEN));
        assert!(!swift.contains(nexa_dev_ir::DEV_IR_FORMAT_VERSION_TOKEN));
        assert!(!kotlin.contains(nexa_dev_ir::DEV_IR_FORMAT_VERSION_TOKEN));
    }

    #[test]
    fn dev_android_projects_ship_runtime_logic_with_its_jvm_tests() {
        let mut config = super::config::ProjectConfig::from_defaults(&[], "PatchTests")
            .expect("resolve default project configuration");
        config.android_min_sdk = 24;
        let dev_gradle = super::templates::android_app_gradle_with_dev_runtime(
            "dev.nexa.patchtests",
            nexa_backend_kotlin::KotlinProjectFeatures::default(),
            &[],
            &[],
            &config,
            true,
        )
        .expect("render the development Gradle project");
        assert!(dev_gradle.contains("testImplementation(\"junit:junit:4.13.2\")"));
        assert!(dev_gradle.contains("testImplementation(\"org.json:json:20231013\")"));
        assert!(dev_gradle.contains("testOptions { unitTests.isReturnDefaultValues = true }"));

        let release_gradle = super::templates::android_app_gradle_with_dev_runtime(
            "dev.nexa.patchtests",
            nexa_backend_kotlin::KotlinProjectFeatures::default(),
            &[],
            &[],
            &config,
            false,
        )
        .expect("render the release Gradle project");
        assert!(!release_gradle.contains("testImplementation(\"junit:junit"));
        assert!(!release_gradle.contains("unitTests.isReturnDefaultValues"));

        let module = nexa_compiler::compile("app PatchTests {  Text(\"Ready\")  }")
            .expect("compile the patch-test fixture");
        let test_source = dev_runtime_source(
            "NexaDevPatchTest.kt",
            super::ANDROID_DEV_RUNTIME_TEST,
            "dev.nexa.patchtests",
            &module,
        );
        assert!(test_source.starts_with("package dev.nexa.patchtests"));
        assert!(
            test_source.contains("fun typedBodyReplacementBuildsCandidateWithoutMutatingBase()")
        );
        assert!(test_source.contains("fun mismatchedStableIdentityAndOrderingAreRejected()"));
        assert!(
            test_source.contains("fun typedScreenReplacementInvalidatesOnlyItsNamedScreenScope()")
        );
        assert!(test_source.contains("fun rootNavigationCommandsResolveToTheActiveNativeStack()"));
        assert!(!test_source.contains("__NEXA_PACKAGE__"));

        let navigation_test_source = dev_runtime_source(
            "NexaDevNavigationTest.kt",
            super::ANDROID_DEV_NAVIGATION_TEST,
            "dev.nexa.patchtests",
            &module,
        );
        assert!(navigation_test_source.starts_with("package dev.nexa.patchtests"));
        assert!(navigation_test_source.contains(
            "fun popToRouteMatchesScreenPayloadOnSharedNativeDestinationAndKeepsLatestMatch()"
        ));
        assert!(navigation_test_source.contains("fun missingPopTargetDoesNotMutateTheStack()"));
        assert!(!navigation_test_source.contains("__NEXA_PACKAGE__"));

        let bottom_sheet_test_source = dev_runtime_source(
            "NexaBottomSheetTest.kt",
            super::ANDROID_DEV_BOTTOM_SHEET_TEST,
            "dev.nexa.patchtests",
            &module,
        );
        assert!(bottom_sheet_test_source.starts_with("package dev.nexa.patchtests"));
        assert!(
            bottom_sheet_test_source.contains(
                "fun partialOnlyDetentCreatesValidSheetStateWithoutAllowingFullExpansion()"
            )
        );
        assert!(
            bottom_sheet_test_source
                .contains("fun hiddenStateIsOnlyAllowedWhenDismissalIsEnabledOrPresentationEnds()")
        );
        assert!(!bottom_sheet_test_source.contains("__NEXA_PACKAGE__"));
    }

    #[test]
    fn ios_dev_navigation_commands_resolve_the_root_sentinel_from_screen_context() {
        let actions = include_str!("../../../runtime/ios/NexaDevActions.swift");

        assert!(actions.contains("requested == \"app/root\""));
        assert!(actions.contains("resolveCommandStackIdentity(push[\"navigator\"] as? String"));
        assert!(
            actions.contains("resolveCommandStackIdentity(popToRoute[\"navigator\"] as? String")
        );
    }

    #[test]
    fn dev_android_registers_shared_list_reordering_in_the_app_package() {
        let module = nexa_compiler::compile("app ListProbe {  Text(\"Ready\")  }")
            .expect("compile a host with no reorderable lists");
        let (filename, source) = super::ANDROID_DEV_RUNTIME_FILES
            .iter()
            .find(|(name, _)| *name == "NexaFastListReorder.kt")
            .expect("reorder support must be staged even when enabled later by hot reload");
        let generated = dev_runtime_source(filename, source, "dev.nexa.listprobe", &module);
        assert!(generated.starts_with("package dev.nexa.listprobe\n"));
        assert!(generated.contains("internal fun NexaFastStaggeredGridReorderableItem("));
        assert!(generated.contains("internal fun rememberNexaFastListReorderState("));

        let renderer = include_str!("../../../runtime/android/NexaDevRenderer.kt");
        assert!(
            renderer.contains(
                "stableRowKey(reorderState?.dataIndexForPosition(itemIndex) ?: itemIndex)"
            )
        );
        assert!(renderer.contains("val rowLocals = listRowLocals(dataIndex)"));
        assert!(renderer.contains("onMove = performMove,"));
    }

    #[test]
    fn dev_android_registers_shared_list_swipe_actions_in_the_app_package() {
        let module = nexa_compiler::compile("app ListProbe {  Text(\"Ready\")  }")
            .expect("compile a host with no swipe actions");
        let (filename, source) = super::ANDROID_DEV_RUNTIME_FILES
            .iter()
            .find(|(name, _)| *name == "NexaFastListSwipe.kt")
            .expect("swipe support must be staged even when introduced by hot reload");
        let generated = dev_runtime_source(filename, source, "dev.nexa.listprobe", &module);
        assert!(generated.starts_with("package dev.nexa.listprobe\n"));
        assert!(generated.contains("internal fun NexaFastListSwipePrimitive("));
        assert!(generated.contains("viewConfiguration.touchSlop"));
        assert!(generated.contains("latestOnFullSwipe.value?.invoke()"));
        assert!(!generated.contains("__NEXA_PACKAGE__"));
    }

    #[test]
    fn generated_android_projects_pin_native_title_material3_version_without_menus() {
        let config = super::config::ProjectConfig::from_defaults(&[], "TitleParity")
            .expect("resolve default project configuration");
        let gradle = super::templates::android_app_gradle_with_dev_runtime(
            "dev.nexa.titleparity",
            nexa_backend_kotlin::KotlinProjectFeatures {
                uses_navigation: true,
                ..Default::default()
            },
            &[],
            &[],
            &config,
            false,
        )
        .expect("render Android project dependencies");

        assert!(
            gradle
                .contains("implementation(\"androidx.compose.material3:material3:1.5.0-alpha25\")")
        );
        assert!(gradle.contains("implementation(\"androidx.compose.foundation:foundation\")"));
    }

    #[test]
    fn generated_android_projects_use_expressive_menu_groups_when_needed() {
        let mut config = super::config::ProjectConfig::from_defaults(&[], "MenuParity")
            .expect("resolve default project configuration");
        config.android_min_sdk = 24;
        let gradle = super::templates::android_app_gradle_with_dev_runtime(
            "dev.nexa.menuparity",
            nexa_backend_kotlin::KotlinProjectFeatures {
                uses_expressive_menus: true,
                uses_bottom_bar: true,
                ..Default::default()
            },
            &[],
            &[],
            &config,
            false,
        )
        .expect("render expressive-menu Android project dependencies");

        assert!(
            gradle
                .contains("implementation(\"androidx.compose.material3:material3:1.5.0-beta01\")")
        );
        assert!(gradle.contains(
            "implementation(\"androidx.compose.material3:material3-adaptive-navigation-suite:1.5.0-beta01\")"
        ));
    }

    #[test]
    fn segmented_control_animation_uses_expressive_motion_without_raising_min_sdk() {
        let config = super::config::ProjectConfig::from_defaults(&[], "SegmentedMotion")
            .expect("resolve default project configuration");
        let gradle = super::templates::android_app_gradle_with_dev_runtime(
            "dev.nexa.segmentedmotion",
            nexa_backend_kotlin::KotlinProjectFeatures {
                uses_expressive_motion: true,
                uses_compose_animation: true,
                ..Default::default()
            },
            &[],
            &[],
            &config,
            false,
        )
        .expect("segmented motion does not require the expressive-menu minimum SDK");

        assert!(gradle.contains("material3:1.5.0-beta01"));
        assert!(gradle.contains("androidx.compose.animation:animation"));
        assert!(gradle.contains(&format!("minSdk = {}", config.android_min_sdk)));
    }

    #[test]
    fn android_wavy_progress_uses_material3_with_the_wavy_indicator_api() {
        let config = super::config::ProjectConfig::from_defaults(&[], "WavyProgress")
            .expect("resolve default project configuration");
        let gradle = super::templates::android_app_gradle_with_dev_runtime(
            "dev.nexa.wavyprogress",
            nexa_backend_kotlin::KotlinProjectFeatures {
                uses_wavy_progress_bar: true,
                ..Default::default()
            },
            &[],
            &[],
            &config,
            false,
        )
        .expect("render Android project dependencies");

        assert!(gradle.contains("material3:1.5.0-beta01"));
        assert!(!gradle.contains("material3-adaptive-navigation-suite"));

        let ring_gradle = super::templates::android_app_gradle_with_dev_runtime(
            "dev.nexa.wavyprogressring",
            nexa_backend_kotlin::KotlinProjectFeatures {
                uses_wavy_progress_ring: true,
                ..Default::default()
            },
            &[],
            &[],
            &config,
            false,
        )
        .expect("render Android circular-wavy project dependencies");
        assert!(ring_gradle.contains("material3:1.5.0-beta01"));
    }

    #[test]
    fn generated_android_expressive_menus_report_their_minimum_sdk() {
        let config = super::config::ProjectConfig::from_defaults(&[], "MenuParity")
            .expect("resolve default project configuration");
        let error = super::templates::android_app_gradle_with_dev_runtime(
            "dev.nexa.menuparity",
            nexa_backend_kotlin::KotlinProjectFeatures {
                uses_expressive_menus: true,
                ..Default::default()
            },
            &[],
            &[],
            &config,
            false,
        )
        .expect_err("API 23 cannot use the expressive menu artifact");

        assert!(error.contains("Material 3 Expressive menus require minSdk 24"));
    }

    #[test]
    fn dev_runtime_ui_defaults_are_injected_from_the_shared_design_system() {
        let module = nexa_compiler::compile(r##"app DesignSystemProbe {  Text("Parity")  }"##)
            .expect("compile the runtime design-system fixture");
        let swift = dev_runtime_source(
            "NexaDevRenderer.swift",
            include_str!("../../../runtime/ios/NexaDevRenderer.swift"),
            "",
            &module,
        );
        let kotlin = dev_runtime_source(
            "NexaDevRenderer.kt",
            include_str!("../../../runtime/android/NexaDevRenderer.kt"),
            "dev.nexa",
            &module,
        );
        let kotlin_runtime = include_str!("../../../runtime/android/NexaDevRuntime.kt");
        let kotlin_overlay = include_str!("../../../runtime/android/NexaDevOverlay.kt");
        let (kotlin_generated, _) = KotlinBackend.generate_for_dev_with_project_features(&module);

        for (platform, source) in [("iOS", swift.as_str()), ("Android", kotlin.as_str())] {
            assert!(
                !source.contains("__NEXA_"),
                "{platform} DevRuntime retained an unresolved design-system token"
            );
        }
        assert!(
            !kotlin_generated.contains("__NEXA_"),
            "Android generated DevRuntime primitives retained an unresolved design-system token"
        );
        assert!(swift.contains("NexaTextPrimitive("));
        assert!(swift.contains("nativeStyle = nativeStyle.withFont(resolvedFont)"));
        assert!(swift.contains("case \"Body\": return CGFloat(17)"));
        assert!(swift.contains("nativeStyle = nativeStyle.withLineHeight("));
        assert!(swift.contains("private let nexaDevFormRowMinHeight: CGFloat = 56"));
        assert!(swift.contains("minHeight: nexaDevFormRowMinHeight"));
        assert!(swift.contains("NexaFormRowPrimitive("));
        assert!(swift.contains("NexaButtonPrimitive("));
        assert!(swift.contains("NexaPagePagerPrimitive("));
        assert!(swift.contains("showIndicator: showIndicator"));
        assert!(!swift.contains("nexaDevPageIndicator"));

        assert!(kotlin.contains("private const val nexaDevDefaultBodyFontSize = 17"));
        assert!(kotlin.contains(&format!(
            "private const val nexaDevFormRowMinHeight = {}",
            nexa_codegen::design_system::ANDROID_FORM_ROW_MIN_HEIGHT
        )));
        assert!(kotlin.contains("isDisclosureLabel = fields.optString("));
        assert!(kotlin_generated.contains("LocalNexaNavigationFormRow provides true"));
        assert!(kotlin_generated.contains(
            "modifier = androidx.compose.ui.Modifier.size(androidx.compose.ui.unit.Dp(22f))"
        ));
        assert!(kotlin_generated.contains("onSurfaceVariant.copy(alpha = 0.5f)"));
        assert!(kotlin.contains("NexaFormRowPrimitive("));
        assert!(kotlin.contains("minHeight = nexaDevFormRowMinHeight.toFloat()"));
        assert!(!kotlin.contains("nexaDevFormButtonRowMinHeight"));
        assert!(!kotlin.contains("nexaDevFormMultilineRowMinHeight"));
        assert!(kotlin.contains("private const val nexaDevDefaultMaterialIconSize = 24"));
        assert!(kotlin.contains("NexaIconContent("));
        assert!(kotlin.contains("symbolScale = 1.32f"));
        assert!(
            kotlin.contains("nexaDevNumberExpression(fields.opt(\"size\"), store, locals, scope)")
        );
        assert!(kotlin.contains("private const val nexaDevDefaultLineHeightMultiplier = 1.2f"));
        assert!(kotlin.contains("NexaButtonPrimitive("));
        assert!(kotlin.contains("NexaNavigationChrome("));
        assert!(!kotlin.contains("LargeTopAppBar("));
        assert!(!kotlin.contains("nexaDevButtonMinWidth"));
        assert!(!kotlin.contains("outlinedTint"));
        assert!(kotlin_generated.contains("Color(0xFF1C1C1E)"));
        assert!(kotlin_generated.contains("Color(0xFFFFFFFF)"));
        assert!(kotlin_generated.contains("Color(0xFF404042)"));
        assert!(kotlin_generated.contains(&format!(
            "start = androidx.compose.ui.unit.Dp({}.toFloat()),",
            nexa_codegen::design_system::FORM_SECTION_HORIZONTAL_INSET
        )));
        assert!(kotlin_generated.contains("endInset = androidx.compose.ui.unit.Dp(20.toFloat())"));
        assert!(!kotlin_generated.contains("LocalNexaNavigationContent"));
        assert!(!kotlin_generated.contains("firstSection"));
        assert!(kotlin_generated.contains("Color(0x493C3C43)"));
        assert!(
            kotlin_generated.contains("primary = androidx.compose.ui.graphics.Color(0xFF007AFF)")
        );
        assert!(kotlin.contains(
            "lineHeight = nexaDevDefaultBodyFontSize.sp * nexaDevDefaultLineHeightMultiplier"
        ));
        assert!(kotlin.contains(
            "contentAlignment = if (fillMaxSize || LocalNexaInToolbar.current) Alignment.Center else Alignment.TopStart"
        ));
        assert!(kotlin.contains("evalTabString(tab.opt(\"badge\"))?.takeIf(String::isNotEmpty)"));
        assert!(!kotlin.contains("tab.optString(\"badge\")"));
        assert!(kotlin.contains("NexaPagePagerPrimitive("));
        assert!(!kotlin.contains("nexaDevPageIndicator"));
        assert!(kotlin.contains("autoCorrectEnabled = fields.optBoolean(\"autocorrect\", true)"));
        assert!(!kotlin.contains("autoCorrect = fields.optBoolean"));
        assert!(kotlin_generated.contains("internal fun NexaStatusBarBackgroundPrimitive("));
        assert!(
            kotlin_runtime.contains(
                "NexaDevStatusBarContent(rootStatusBar, isSystemInDarkTheme(), renderApp)"
            )
        );
        assert!(!kotlin_overlay.contains("statusBarColor"));
    }

    #[test]
    fn generated_dev_icon_mappings_cover_the_shared_catalog() {
        let module = nexa_compiler::compile(
            r##"app IconMap {  Icon(Icons.system.person, description: "Profile", size: 24, color: "#FFFFFF")  }"##,
        )
        .expect("compile icon mapping fixture");
        let swift = dev_runtime_source(
            "NexaDevRenderer.swift",
            include_str!("../../../runtime/ios/NexaDevRenderer.swift"),
            "",
            &module,
        );
        let kotlin = dev_runtime_source(
            "NexaDevRenderer.kt",
            include_str!("../../../runtime/android/NexaDevRenderer.kt"),
            "dev.nexa",
            &module,
        );
        for icon in SHARED_ICONS {
            assert!(
                swift.contains(&format!(
                    "case \"{}\": return \"{}\"",
                    icon.name, icon.sf_symbol
                )),
                "iOS DevRuntime is missing shared icon {}",
                icon.name
            );
            assert!(
                kotlin.contains(&format!(
                    "\"{}\" -> Icons.{}.{}",
                    icon.name, icon.material_namespace, icon.material_name
                )),
                "Android DevRuntime is missing shared icon {}",
                icon.name
            );
        }
    }

    #[test]
    fn android_dev_runtime_uses_generated_static_font_mappings() {
        let runtime = include_str!("../../../runtime/android/NexaDevRenderer.kt");

        assert!(runtime.contains("__NEXA_ANDROID_FONT_FAMILY_CASES__"));
        assert!(!runtime.contains("getIdentifier("));
        assert!(!runtime.contains("assets.open("));
        for node_kind in [
            "TEXT",
            "SPACER",
            "DIVIDER",
            "ICON",
            "SYSTEM_ICON",
            "FONT_ICON",
            "LINEAR_GRADIENT",
        ] {
            assert!(
                runtime.contains(&format!("NexaDevNodeKind.{node_kind}")),
                "Android DevRuntime is missing {node_kind} dispatch"
            );
        }
    }

    #[test]
    fn dev_runtime_font_mappings_match_the_shared_font_catalog() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/component-parity");
        let catalog = super::assets::load_font_catalog(&project, &[])
            .expect("load actual fixture font metadata");
        let icon_project = TestProject::new("nexa-dev-runtime-custom-icons");
        let entry = icon_project.write_app(
            r##"app FontRuntimeProbe {
                Text("Regular fallback", fontFamily: "Gilroy", fontWeight: Medium)
                Text("Exact face", fontFamily: "Gilroy", fontWeight: Semibold)
                Text("Semibold fallback", fontFamily: "Gilroy", fontWeight: Bold)
                Icon(Icons.Brand.heart, description: "Brand", size: 24, color: "#000000")
             }"##,
        );
        let icon_path = icon_project.join("assets/icons/Brand/heart.svg");
        std::fs::create_dir_all(icon_path.parent().expect("icon directory"))
            .expect("create icon directory");
        std::fs::write(
            &icon_path,
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M12 21 3 12a5 5 0 0 1 9-5 5 5 0 0 1 9 5z"/></svg>"##,
        )
        .expect("write SVG icon");
        let module = nexa_compiler::compile_file(&entry).expect("compile custom icon fixture");
        let swift = dev_runtime_source_with_fonts(
            "NexaDevRenderer.swift",
            include_str!("../../../runtime/ios/NexaDevRenderer.swift"),
            "",
            &module,
            &catalog,
        );
        let kotlin = dev_runtime_source_with_fonts(
            "NexaDevRenderer.kt",
            include_str!("../../../runtime/android/NexaDevRenderer.kt"),
            "dev.nexa",
            &module,
            &catalog,
        );

        assert!(swift.contains("case (\"gilroy\", \"Semibold\"): return \"Gilroy-Semibold\""));
        assert!(swift.contains("case (\"gilroy\", \"Medium\"): return \"Gilroy-Regular\""));
        assert!(swift.contains("case (\"gilroy\", \"Bold\"): return \"Gilroy-Semibold\""));
        assert!(swift.contains(
            "if !(style[\"font_family\"] is String), let weight = weight ?? semanticWeight"
        ));
        assert!(swift.contains("fontFamily: family"));
        assert!(kotlin.contains("\"gilroy\" to FontWeight.SemiBold ->"));
        assert!(kotlin.contains(
            "\"gilroy\" to FontWeight.Medium -> androidx.compose.ui.text.font.FontFamily(androidx.compose.ui.text.font.Font(R.font.gilroy_regular, weight = FontWeight.Medium))"
        ));
        assert!(kotlin.contains(
            "\"gilroy\" to FontWeight.Bold -> androidx.compose.ui.text.font.FontFamily(androidx.compose.ui.text.font.Font(R.font.gilroy_semibold, weight = FontWeight.Bold))"
        ));
        assert!(kotlin.contains("R.font.gilroy_semibold"));
        assert!(kotlin.contains(
            "val customFontFamily = style.nexaDevOptionalString(\"font_family\")?.takeIf(String::isNotBlank)"
        ));
        assert!(kotlin.contains("nexaDevIconFontFamily(family)"));
        assert!(!kotlin.contains("__NEXA_ANDROID_FONT_FAMILY_CASES__"));
        assert!(!kotlin.contains("getIdentifier("));
        assert!(!kotlin.contains("assets.open("));
    }

    #[test]
    fn dev_runtime_icon_decoders_follow_typed_ir_icon_serialization() {
        let system = serde_json::to_value(nexa_ir::IconSpec::system(
            nexa_ir::SystemIcon::shared("search").expect("catalog icon"),
        ))
        .expect("serialize typed system icon");
        assert_eq!(system["source"]["System"]["shared"], "search");
        assert!(system["size"].is_null());

        let custom = serde_json::to_value(nexa_ir::IconSpec {
            source: nexa_ir::IconSource::FontGlyph {
                font_family: "Brand_heart".to_owned(),
                font_resource: "brand_heart".to_owned(),
                glyph: 0xE000,
                layers: vec![nexa_ir::IconGlyphLayer {
                    glyph: 0xF0000,
                    rgba: [225, 29, 72, 255],
                    tintable: false,
                }],
            },
            description: None,
            size: None,
            color: None,
            layer_colors: Vec::new(),
        })
        .expect("serialize typed font icon with its SVG layer");
        assert_eq!(custom["source"]["FontGlyph"]["font_family"], "Brand_heart");
        assert_eq!(custom["source"]["FontGlyph"]["glyph"], 0xE000);
        assert_eq!(custom["source"]["FontGlyph"]["layers"][0]["glyph"], 0xF0000);
        assert_eq!(custom["source"]["FontGlyph"]["layers"][0]["rgba"][0], 225);

        let swift = include_str!("../../../runtime/ios/NexaDevRenderer.swift");
        let kotlin = include_str!("../../../runtime/android/NexaDevRenderer.kt");
        assert!(swift.contains("source[\"FontGlyph\"]"));
        assert!(swift.contains("source[\"System\"]"));
        assert!(swift.contains(
            "nexaDevNumberExpression(icon[\"size\"], store: store, locals: locals, scope: scope)"
        ));
        assert!(kotlin.contains("source.optJSONObject(\"FontGlyph\")"));
        assert!(kotlin.contains("source.optJSONObject(\"System\")"));
        assert!(
            kotlin
                .contains("nexaDevNumberExpression(selection.opt(\"size\"), store, locals, scope)")
        );
        assert!(kotlin.contains("nexaDevIconLayers(fontGlyph.optJSONArray(\"layers\"))"));
    }

    #[test]
    fn dev_runtime_transfers_both_generated_and_prebuilt_custom_icon_fonts() {
        let project = TestProject::new("nexa-dev-icon-font-assets");
        let svg = project.join("assets/icons/Brand/heart.svg");
        std::fs::create_dir_all(svg.parent().expect("SVG parent")).expect("create custom icon set");
        std::fs::write(
            &svg,
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><circle cx="5" cy="5" r="4"/></svg>"#,
        )
        .expect("write SVG icon");

        let fonts = project.join("assets/fonts");
        std::fs::create_dir_all(&fonts).expect("create font assets");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/component-parity/assets/fonts/mazicon.ttf");
        std::fs::copy(&fixture, fonts.join("Mazicon.ttf")).expect("copy prebuilt icon font");
        std::fs::write(fonts.join("Mazicon.icons.json"), r#"{"play":61696}"#)
            .expect("write font icon map");

        let assets = dev_icon_font_assets(project.path()).expect("load DevRuntime icon fonts");

        assert!(
            assets.keys().any(|family| family.starts_with("Brand_")),
            "generated SVG icon font should be transferred"
        );
        let prebuilt_bytes =
            std::fs::read(fonts.join("Mazicon.ttf")).expect("read prebuilt icon font");
        assert_eq!(assets.get("Mazicon"), Some(&prebuilt_bytes));
    }

    /// Builds a plugin package that vendors one XCFramework.
    fn package_with_xcframework(root: &Path, name: &str) -> plugin_package::PluginPackage {
        let xcframework = root.join("ios").join(format!("{name}.xcframework"));
        std::fs::create_dir_all(&xcframework).expect("xcframework directory");
        std::fs::write(xcframework.join("Info.plist"), "metadata").expect("xcframework metadata");
        plugin_package::PluginPackage {
            namespace: "Vendor".to_owned(),
            idl_path: root.join("native.nxid").display().to_string(),
            artifacts: plugin_package::PluginArtifacts {
                ios_xcframeworks: vec![xcframework.display().to_string()],
                ..Default::default()
            },
        }
    }

    /// Claims a temporary project root that stays alive for the whole test.
    fn temp_root(tag: &str) -> nexa_testkit::TempDir {
        nexa_testkit::TempDir::new(&format!("nexa-artifact-staging-{tag}"))
    }

    #[test]
    fn android_splash_resources_follow_day_and_night_appearance() {
        let root = temp_root("appearance-splash");
        let source = root.path().join("splash.png");
        let output = root.path().join("generated");
        std::fs::create_dir_all(&output).expect("create generated project root");
        image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 255, 255, 255]))
            .save(&source)
            .expect("write splash image");

        generate_splash(&source, &output, "Demo").expect("generate platform splash assets");

        let day = std::fs::read_to_string(
            output.join("android/app/src/main/res/values/nexa_splash_theme.xml"),
        )
        .expect("read day splash style");
        let night = std::fs::read_to_string(
            output.join("android/app/src/main/res/values-night/nexa_splash_theme.xml"),
        )
        .expect("read night splash style");
        assert!(day.contains("#FFFFFFFF"));
        assert!(night.contains("#FF121212"));
        assert!(day.contains("@style/NexaAppTheme"));
        assert!(night.contains("@style/NexaAppTheme"));
    }

    #[test]
    fn xcframework_staging_is_planned_and_replaced_across_builds() {
        let root = temp_root("xcframework");
        let package_root = root.join("pkg");
        std::fs::create_dir_all(&package_root).expect("package root");
        let plugins = [package_with_xcframework(&package_root, "Vendor")];

        // First build: the framework is copied and the marker records it.
        let (staged, previous) =
            plugins::stage_ios_plugin_artifacts(&root, "Demo", &plugins).expect("staging");
        assert!(previous.is_empty(), "nothing staged before the first build");
        assert_eq!(staged.len(), 1);
        assert_eq!(
            staged[0].name,
            "Frameworks/NexaPlugin0_0_vendor.xcframework"
        );
        assert_eq!(
            staged[0].copy.destination,
            "ios/Demo/Frameworks/NexaPlugin0_0_vendor.xcframework"
        );
        let plan = ProjectPlan::ios("Demo")
            .with_copy(staged[0].copy.clone())
            .with_file(
                "ios/Demo/.nexa-plugin-frameworks",
                format!("{}\n", staged[0].name),
            );
        writers::write_plan(&root, &plan).expect("first build writes");
        assert!(
            root.join("ios/Demo/Frameworks/NexaPlugin0_0_vendor.xcframework/Info.plist")
                .is_file()
        );

        // Dropping the plugin must plan a removal of what the marker recorded.
        let (_, previous) =
            plugins::stage_ios_plugin_artifacts(&root, "Demo", &[]).expect("staging");
        assert_eq!(
            previous,
            vec!["Frameworks/NexaPlugin0_0_vendor.xcframework"]
        );
        let plan = ProjectPlan::ios("Demo")
            .with_removal("ios/Demo/Frameworks/NexaPlugin0_0_vendor.xcframework")
            .with_removal("ios/Demo/.nexa-plugin-frameworks");
        writers::write_plan(&root, &plan).expect("second build writes");
        assert!(
            !root
                .join("ios/Demo/Frameworks/NexaPlugin0_0_vendor.xcframework")
                .exists(),
            "a framework the app no longer uses must not be left behind"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn video_player_demo_generates_two_direct_native_instances_on_both_targets() {
        std::thread::Builder::new()
            .name("video-player-project-test".to_owned())
            .stack_size(4 * 1024 * 1024)
            .spawn(video_player_demo_generates_two_direct_native_instances_on_both_targets_inner)
            .expect("video player project test thread should start")
            .join()
            .expect("video player project test should not panic");
    }

    fn video_player_demo_generates_two_direct_native_instances_on_both_targets_inner() {
        let entry = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../plugins/video-player/tests/demo/app/App.nx");
        let compilations =
            compile_file_with_warnings_for_targets(&entry, &[Target::Swift, Target::Kotlin])
                .expect("the plugin example should compile for both native targets");

        assert_eq!(compilations.len(), 2);
        assert_eq!(compilations[0].module.plugins.len(), 1);
        assert_eq!(compilations[1].module.plugins.len(), 1);

        let swift = SwiftBackend.generate(&compilations[0].module);
        assert_eq!(
            swift
                .matches("= NexaNativeObjectStorage { VideoPlayer() }")
                .count(),
            2
        );
        assert!(swift.contains(
            "private var nexa_player1: VideoPlayer {\n        get { __nexaNativeObjectStorage_nexa_player1.value }"
        ));
        assert!(swift.contains(
            "private var nexa_player2: VideoPlayer {\n        get { __nexaNativeObjectStorage_nexa_player2.value }"
        ));
        for fragment in [
            "NexaPlayerSurfaceComponent(nexa_player1, \"First player\")",
            "NexaPlayerMediaComponent(nexa_player, nexa_title)",
            "VideoView(player: nexa_player,",
            "VideoView(player: nexa_player2",
            "nexa_tapped = true",
            "nexa_secondTapped = true",
            "await nexa_player1.prepare(\"",
            "await nexa_player2.prepare(\"",
            "nexa_player1.volume = Double(0.5)",
            "nexa_player2.volume = Double(0.25)",
            "nexa_player1.dispose()",
            "nexa_player2.dispose()",
            "nexa_player1.onEnded = {",
            "nexa_player2.onEnded = {",
            "nexa_firstEnded = true",
            "nexa_secondEnded = true",
            "First player ended",
            "Second player ended",
            "Second view tapped",
        ] {
            assert!(swift.contains(fragment), "missing Swift output: {fragment}");
        }
        assert!(!swift.contains("onTapped"));
        assert!(swift.contains("do {"));
        assert!(swift.contains("try await nexa_player1.prepare(\""));
        assert!(swift.contains("} catch let error as PlayerError {"));
        assert!(swift.contains("case .invalidUrl:"));
        assert!(swift.contains("case let .decodingFailed(nexa_message):"));
        assert!(swift.contains("nexa_loadError = nexa_message"));
        assert!(!swift.contains("try?"));

        let kotlin = KotlinBackend.generate(&compilations[1].module);
        assert_eq!(kotlin.matches("remember { VideoPlayer() }").count(), 2);
        assert!(kotlin.contains("val nexa_player1: VideoPlayer = remember { VideoPlayer() }"));
        assert!(kotlin.contains("val nexa_player2: VideoPlayer = remember { VideoPlayer() }"));
        for fragment in [
            "NexaPlayerSurfaceComponent(nexa_player1, \"First player\")",
            "NexaPlayerMediaComponent(nexa_player, nexa_title)",
            "VideoView(player = nexa_player,",
            "VideoView(player = nexa_player2",
            "nexa_tapped = true",
            "nexa_secondTapped = true",
            "nexa_player1.prepare(",
            "nexa_player2.prepare(",
            "nexa_player1.volume = 0.5",
            "nexa_player2.volume = 0.25",
            "nexa_player1.dispose()",
            "nexa_player2.dispose()",
            "nexa_player1.onEnded = {",
            "nexa_player2.onEnded = {",
            "nexa_firstEnded = true",
            "nexa_secondEnded = true",
        ] {
            assert!(
                kotlin.contains(fragment),
                "missing Kotlin output: {fragment}"
            );
        }
        for source_text in [
            "First player ended",
            "Second player ended",
            "Second view tapped",
        ] {
            let resource = nexa_codegen::names::localization_resource_name(source_text);
            assert!(
                kotlin.contains(&format!("NexaLocale.string(R.string.{resource})")),
                "missing localized Kotlin output for {source_text}"
            );
        }
        assert!(!kotlin.contains("onTapped"));
        assert!(kotlin.contains("when (error) {"));
        assert!(kotlin.contains("PlayerError.invalidUrl ->"));
        assert!(kotlin.contains("is PlayerError.decodingFailed ->"));
        assert!(kotlin.contains("nexa_loadError = nexa_message"));
        assert!(kotlin.contains("try {"));
        assert!(kotlin.contains("nexa_player1.prepare("));
        assert!(kotlin.contains("} catch (error: Exception) {"));
    }

    #[test]
    fn app_owned_native_resources_are_shared_across_route_lifetimes() {
        let plugin = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/video-player");
        if !plugin.join("plugin.config.nx").is_file() {
            return;
        }
        let scratch = nexa_testkit::TempDir::new("nexa-route-sharing");
        let entry = scratch.path().join("App.nx");
        let plugin_path = serde_json::to_string(&plugin).expect("encode video player plugin path");
        std::fs::write(
            &entry,
            format!(
                r#"plugin {plugin_path} as VideoPlayer

app VideoPlayerRouteSharing {{
    let sharedPlayer = VideoPlayer()

    screen Library {{
        Column {{
            Button("Play shared player") {{ sharedPlayer.play() }}
            NavigationLink(destination: Details) {{ Text("Open details") }}
        }}
    }}

    screen Details {{
        NavigationTitle("Details")
        Column {{
            Button("Pause shared player") {{ sharedPlayer.pause() }}
            Button("Return to library") {{ Navigation.back() }}
        }}
    }}


        onDisappear {{ sharedPlayer.dispose() }}
        NavigationStack(root: Library)

}}
"#
            ),
        )
        .expect("write route-sharing plugin test app");
        let compilations =
            compile_file_with_warnings_for_targets(&entry, &[Target::Swift, Target::Kotlin])
                .expect("route-sharing plugin test app should compile for both native targets");

        let swift = SwiftBackend.generate(&compilations[0].module);
        assert_eq!(
            swift
                .matches("= NexaNativeObjectStorage { VideoPlayer() }")
                .count(),
            1
        );
        assert!(swift.contains("NexaNavigationRoute.screen1(UUID(), nil, nil, nil)"));
        assert!(swift.contains("nexa_sharedPlayer.play()"));
        assert!(swift.contains("nexa_sharedPlayer.pause()"));
        assert!(swift.contains("nexa_sharedPlayer.dispose()"));

        let kotlin = KotlinBackend.generate(&compilations[1].module);
        assert_eq!(kotlin.matches("remember { VideoPlayer() }").count(), 1);
        assert!(kotlin.contains("nexa_sharedPlayer.play()"));
        assert!(kotlin.contains("nexa_sharedPlayer.pause()"));
        assert!(kotlin.contains("nexa_sharedPlayer.dispose()"));
        assert!(kotlin.find("val nexa_sharedPlayer").unwrap() < kotlin.find("NavHost(").unwrap());
    }
}
