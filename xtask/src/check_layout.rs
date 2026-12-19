use std::ffi::OsStr;
use std::fs;
use std::path::Path;

use crate::CheckReport;

pub(crate) fn run(root: &Path) -> CheckReport {
    let mut report = CheckReport::ok("");
    let mut manifests = 0usize;

    let crates_dir = root.join("crates");
    if crates_dir.is_dir() {
        manifests += scan_dir(&crates_dir, true, &mut report);
    }

    let plugins_dir = root.join("plugins");
    if plugins_dir.is_dir() {
        manifests += scan_plugin_rust_dirs(&plugins_dir, &mut report);
    }

    let xtask_manifest = root.join("xtask/Cargo.toml");
    if xtask_manifest.is_file() {
        manifests += 1;
        check_workspace_lints(&xtask_manifest, &mut report);
    }

    report.summary = format!("{manifests} crate manifest(s) validated");
    report
}

fn scan_dir(dir: &Path, is_core_crates: bool, report: &mut CheckReport) -> usize {
    let mut count = 0usize;
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let manifest = path.join("Cargo.toml");
        if !manifest.is_file() {
            continue;
        }
        count += 1;
        check_workspace_lints(&manifest, report);
        if is_core_crates {
            let crate_name = path.file_name().and_then(OsStr::to_str).unwrap_or_default();
            check_core_boundaries(crate_name, &manifest, report);
        }
    }
    count
}

fn scan_plugin_rust_dirs(plugins_dir: &Path, report: &mut CheckReport) -> usize {
    let mut count = 0usize;
    let Ok(entries) = fs::read_dir(plugins_dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let manifest = entry.path().join("rust/Cargo.toml");
        if manifest.is_file() {
            count += 1;
            check_workspace_lints(&manifest, report);
        }
    }
    count
}

fn check_workspace_lints(manifest: &Path, report: &mut CheckReport) {
    let Ok(content) = fs::read_to_string(manifest) else {
        return;
    };
    let mut in_lints = false;
    let mut inherited = false;

    for raw in content.lines() {
        let line = raw.split('#').next().unwrap_or_default().trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_lints = line == "[lints]";
            continue;
        }
        let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        if in_lints && compact == "workspace=true" {
            inherited = true;
        }
    }

    if !inherited {
        report.errors.push(format!(
            "{}: missing `[lints] workspace = true`.",
            manifest.display()
        ));
    }
}

fn check_core_boundaries(crate_name: &str, manifest: &Path, report: &mut CheckReport) {
    let Ok(content) = fs::read_to_string(manifest) else {
        return;
    };
    let mut in_deps = false;

    for raw in content.lines() {
        let line = raw.split('#').next().unwrap_or_default().trim();
        if line.starts_with('[') && line.ends_with(']') {
            let section = line.trim_matches(['[', ']']);
            if let Some(sub_dep) = section
                .strip_prefix("dependencies.")
                .or_else(|| section.strip_prefix("dev-dependencies."))
                .or_else(|| section.strip_prefix("build-dependencies."))
            {
                check_dep_rule(crate_name, sub_dep, manifest, report);
                in_deps = false;
                continue;
            }
            in_deps = matches!(
                section,
                "dependencies" | "dev-dependencies" | "build-dependencies"
            );
            continue;
        }
        if !in_deps || line.is_empty() {
            continue;
        }
        let Some((dep, _)) = line.split_once('=') else {
            continue;
        };
        let raw_dep = dep.trim();
        let dep_name = raw_dep.split('.').next().unwrap_or(raw_dep);
        check_dep_rule(crate_name, dep_name, manifest, report);
    }
}

fn check_dep_rule(crate_name: &str, dep_name: &str, manifest: &Path, report: &mut CheckReport) {
    if crate_name.starts_with("nexa-codegen-") && matches!(dep_name, "salsa" | "nexa-db") {
        report.errors.push(format!(
            "{}: `{crate_name}` must not depend on `{dep_name}`.",
            manifest.display()
        ));
    }
    if dep_name.starts_with("nexa-plugin-") {
        report.errors.push(format!(
            "{}: core crate `{crate_name}` must not depend on plugin `{dep_name}`.",
            manifest.display()
        ));
    }
}
