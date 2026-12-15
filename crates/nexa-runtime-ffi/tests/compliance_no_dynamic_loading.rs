//! Phase 8 Track 2 compliance gate: no dynamic native code loading in
//! shipped runtime or generated-host code.
//!
//! Audited trees (source files only):
//! - `runtime/ios` (Swift shipped runtime)
//! - `runtime/android` (Kotlin shipped runtime, excluding the
//!   `build-fixture` test-app tree, which is not shipped code)
//! - `crates/nexa-runtime-ffi/src` (FFI boundary)
//! - `crates/nexa-cli/src/project` (generated-host templates)
//! - `crates/nexa-backend-swift/src`, `crates/nexa-backend-kotlin/src`,
//!   `crates/nexa-codegen/src` (AOT code generators / host templates)
//!
//! Forbidden patterns: `dlopen`/`dlsym`/`dlfcn`, `DexClassLoader` /
//! `InMemoryDexClassLoader` / `PathClassLoader`, `System.load(`,
//! `PROT_EXEC`, executable `mmap(`, `objc_getClass`, `NSClassFromString`,
//! `ctypes.CDLL`, and `loadLibrary("…")` of anything other than the
//! bundled native libraries. The documented legitimate loads are JNI
//! `System.loadLibrary` of the bundled libraries shipped inside the
//! app bundle/APK (`nexa_portable_bindings` for the portable runtime,
//! `nexa_plugins` for generated plugin hosts, `nexa_runtime_ffi`):
//! those exact names are allowlisted; loading an arbitrary path or any
//! other library name fails this test.

use std::path::{Path, PathBuf};

/// Exact bundled-library load spellings that are allowed.
const ALLOWED_LOADS: [&str; 3] = [
    "loadLibrary(\"nexa_portable_bindings\")",
    "loadLibrary(\"nexa_plugins\")",
    "loadLibrary(\"nexa_runtime_ffi\")",
];

/// Substrings that must never appear in audited shipped/generated code.
const FORBIDDEN: [&str; 12] = [
    "dlopen(",
    "dlsym(",
    "dlfcn",
    "DexClassLoader",
    "InMemoryDexClassLoader",
    "PathClassLoader",
    "System.load(",
    "PROT_EXEC",
    "objc_getClass(",
    "NSClassFromString",
    "ctypes.CDLL",
    "defineAnonymousClass",
];

const SOURCE_EXTENSIONS: [&str; 9] = ["rs", "kt", "kts", "swift", "java", "c", "h", "cpp", "mm"];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root exists")
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            // The Android build-fixture tree is a test app, not shipped
            // runtime code; .git/target are never audited.
            if matches!(name.as_str(), "build-fixture" | ".git" | "target") {
                continue;
            }
            collect(&path, out);
        } else if path.extension().is_some_and(|ext| {
            SOURCE_EXTENSIONS
                .iter()
                .any(|supported| ext.eq_ignore_ascii_case(supported))
        }) {
            out.push(path);
        }
    }
}

#[test]
fn shipped_and_generated_code_has_no_dynamic_native_loading() {
    let root = workspace_root();
    let trees = [
        "runtime/ios",
        "runtime/android",
        "crates/nexa-runtime-ffi/src",
        "crates/nexa-cli/src/project",
        "crates/nexa-backend-swift/src",
        "crates/nexa-backend-kotlin/src",
        "crates/nexa-codegen/src",
    ];
    let mut files = Vec::new();
    for tree in trees {
        collect(&root.join(tree), &mut files);
    }
    files.sort();
    assert!(
        files.len() >= 100,
        "compliance scan found suspiciously few files ({}); widen/verify the audit trees",
        files.len()
    );

    let mut violations: Vec<String> = Vec::new();
    let mut allowed_load_sites = 0usize;
    for file in &files {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        for (index, line) in text.lines().enumerate() {
            for pattern in FORBIDDEN {
                if line.contains(pattern) {
                    violations.push(format!(
                        "{}:{}: forbidden `{pattern}`: {}",
                        file.display(),
                        index + 1,
                        line.trim()
                    ));
                }
            }
            // Executable mmap is forbidden; plain `mmap(` in Rust/Kotlin
            // has no legitimate shipped use either.
            if line.contains("mmap(") {
                violations.push(format!(
                    "{}:{}: forbidden `mmap(`: {}",
                    file.display(),
                    index + 1,
                    line.trim()
                ));
            }
            if line.contains("loadLibrary(") {
                // Rust generator templates escape the quotes
                // (`loadLibrary(\"name\")`); normalize backslashes so
                // the allowlist matches the generated spelling too.
                let normalized = line.replace('\\', "");
                if ALLOWED_LOADS
                    .iter()
                    .any(|allowed| normalized.contains(allowed))
                {
                    allowed_load_sites += 1;
                } else {
                    violations.push(format!(
                        "{}:{}: non-bundled loadLibrary: {}",
                        file.display(),
                        index + 1,
                        line.trim()
                    ));
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "dynamic native code loading violations:\n{}",
        violations.join("\n")
    );
    // The documented bundled-library loads must still be present (the
    // Android portable runtime and the generated plugin host); if they
    // move, update the allowlist consciously rather than silently.
    assert!(
        allowed_load_sites >= 3,
        "expected >=3 allowlisted bundled-library load sites, found {allowed_load_sites}"
    );
    eprintln!(
        "compliance scan: {} files, {allowed_load_sites} allowlisted bundled loads, 0 violations",
        files.len()
    );
}
