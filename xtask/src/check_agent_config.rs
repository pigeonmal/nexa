use std::fs;
use std::path::{Path, PathBuf};

use crate::CheckReport;

const ROOT_SOFT_LINES: usize = 120;
const ROOT_HARD_LINES: usize = 200;
const NESTED_HARD_LINES: usize = 80;
const COMBINED_BYTE_BUDGET: usize = 32_768;

const REQUIRED_FILES: &[&str] = &[
    "AGENTS.md",
    "Cargo.toml",
    "clippy.toml",
    ".cargo/config.toml",
    ".githooks/pre-commit",
    ".github/CODEOWNERS",
];

const SHADOWING_FILES: &[&str] = &[
    ".rules",
    ".cursorrules",
    ".windsurfrules",
    ".clinerules",
    "AGENT.md",
    ".github/copilot-instructions.md",
];

pub(crate) fn run(root: &Path) -> CheckReport {
    let mut report = CheckReport::ok("");

    check_required_files(root, &mut report);
    check_legacy_shadowing_files(root, &mut report);
    check_claude_shim(root, &mut report);
    let total_bytes = check_agents_files(root, &mut report);

    if total_bytes > COMBINED_BYTE_BUDGET {
        report.errors.push(format!(
            "Combined AGENTS.md size ({total_bytes} B) exceeds 32 KiB budget ({COMBINED_BYTE_BUDGET} B)."
        ));
    }

    report.summary = format!("agent config valid ({total_bytes} B total AGENTS.md)");
    report
}

fn check_required_files(root: &Path, report: &mut CheckReport) {
    for rel in REQUIRED_FILES {
        if !root.join(rel).is_file() {
            report
                .errors
                .push(format!("Missing required foundation file: {rel}"));
        }
    }
}

fn check_legacy_shadowing_files(root: &Path, report: &mut CheckReport) {
    for rel in SHADOWING_FILES {
        if root.join(rel).exists() {
            report.errors.push(format!(
                "Legacy instruction file '{rel}' can shadow AGENTS.md. Remove it or keep rules in AGENTS.md."
            ));
        }
    }
}

fn check_claude_shim(root: &Path, report: &mut CheckReport) {
    let claude = root.join("CLAUDE.md");
    if !claude.is_file() {
        return;
    }
    let Ok(content) = fs::read_to_string(&claude) else {
        report.errors.push("Unable to read CLAUDE.md".to_owned());
        return;
    };
    if content.trim() != "@AGENTS.md" {
        report.errors.push(
            "CLAUDE.md must contain only `@AGENTS.md` so rules never diverge across agents."
                .to_owned(),
        );
    }
}

fn check_agents_files(root: &Path, report: &mut CheckReport) -> usize {
    let mut files = Vec::new();
    find_agents_md(root, &mut files);
    let mut total_bytes = 0usize;

    for path in files {
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        total_bytes += content.len();
        let lines = content.lines().count();
        let is_root = path == root.join("AGENTS.md");
        let label = path.display().to_string();

        if is_root {
            if lines > ROOT_HARD_LINES {
                report.errors.push(format!(
                    "{label}: {lines} lines exceeds hard cap ({ROOT_HARD_LINES})."
                ));
            } else if lines > ROOT_SOFT_LINES {
                report.warnings.push(format!(
                    "{label}: {lines} lines exceeds soft target ({ROOT_SOFT_LINES})."
                ));
            }
        } else if lines > NESTED_HARD_LINES {
            report.errors.push(format!(
                "{label}: {lines} lines exceeds nested cap ({NESTED_HARD_LINES})."
            ));
        }
    }

    total_bytes
}

fn find_agents_md(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str());
            if !matches!(
                name,
                Some(".git" | "target" | ".nexa-logs" | "node_modules")
            ) {
                find_agents_md(&path, out);
            }
        } else if path.file_name().and_then(|n| n.to_str()) == Some("AGENTS.md") {
            out.push(path);
        }
    }
}
