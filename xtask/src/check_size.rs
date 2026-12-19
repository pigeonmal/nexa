use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::CheckReport;

const SOFT_LIMIT: usize = 350;
const HARD_LIMIT: usize = 500;
const LOG_DIR: &str = ".nexa-logs";
const MAX_INLINE_ERRORS: usize = 10;

pub(crate) fn run(root: &Path, fast: bool) -> CheckReport {
    let files = if fast {
        collect_changed_files(root).unwrap_or_else(|| collect_walk_files(root))
    } else {
        collect_walk_files(root)
    };

    let mut report = CheckReport::ok("");
    let mut checked = 0usize;

    for path in files {
        if !is_checked_source(&path) {
            continue;
        }
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        checked += 1;
        let lines = content.lines().count();
        let display = path.display().to_string();

        if lines > HARD_LIMIT {
            report.errors.push(format!(
                "{display}: {lines} lines exceeds hard limit ({HARD_LIMIT}). Split into sibling modules."
            ));
        } else if lines > SOFT_LIMIT {
            report.warnings.push(format!(
                "{display}: {lines} lines exceeds soft target ({SOFT_LIMIT})."
            ));
        }
    }

    write_log_if_large(&report);
    truncate_inline_errors(&mut report);
    report.summary = format!(
        "{checked} source file(s) checked, {} warning(s)",
        report.warnings.len()
    );
    report
}

fn collect_changed_files(root: &Path) -> Option<Vec<PathBuf>> {
    let output = Command::new("git")
        .args(["diff", "--name-only", "HEAD"])
        .current_dir(root)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let staged = Command::new("git")
        .args(["diff", "--cached", "--name-only"])
        .current_dir(root)
        .output()
        .ok()?;
    if !staged.status.success() {
        return None;
    }

    let mut paths: Vec<PathBuf> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .chain(String::from_utf8_lossy(&staged.stdout).lines())
        .filter(|s| !s.is_empty())
        .map(|s| root.join(s))
        .collect();
    paths.sort();
    paths.dedup();
    if paths.is_empty() {
        return None;
    }
    Some(paths)
}

fn collect_walk_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if !is_ignored_dir(&path) {
                out.extend(collect_walk_files(&path));
            }
        } else {
            out.push(path);
        }
    }
    out
}

fn is_ignored_dir(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(OsStr::to_str) else {
        return false;
    };
    matches!(
        name,
        ".git"
            | "target"
            | "generated"
            | "node_modules"
            | ".gradle"
            | "DerivedData"
            | ".build"
            | ".nexa-logs"
    )
}

fn is_checked_source(path: &Path) -> bool {
    if path.components().any(|c| c.as_os_str() == "generated") {
        return false;
    }
    let Some(ext) = path.extension().and_then(OsStr::to_str) else {
        return false;
    };
    matches!(ext, "rs" | "swift" | "kt" | "nx")
}

fn write_log_if_large(report: &CheckReport) {
    if report.errors.len() <= MAX_INLINE_ERRORS {
        return;
    }
    let dir = Path::new(LOG_DIR);
    if fs::create_dir_all(dir).is_ok() {
        let body = report.errors.join("\n");
        let _ = fs::write(dir.join("check-size.log"), body);
    }
}

fn truncate_inline_errors(report: &mut CheckReport) {
    if report.errors.len() > MAX_INLINE_ERRORS {
        let total = report.errors.len();
        report.errors.truncate(MAX_INLINE_ERRORS);
        report.errors.push(format!(
            "... truncated ({total} total errors). Full log: {LOG_DIR}/check-size.log"
        ));
    }
}
