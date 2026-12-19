use std::env;
use std::process::Command;

use crate::CheckReport;

const MAX_LINES: usize = 300;
const MAX_FILES: usize = 5;

pub(crate) fn run(root: &std::path::Path, staged: bool) -> CheckReport {
    if env::var("NEXA_ALLOW_LARGE_DIFF").ok().as_deref() == Some("1") {
        return CheckReport::ok("skipped (NEXA_ALLOW_LARGE_DIFF=1)");
    }

    let args = build_git_args(staged);
    let Ok(output) = Command::new("git").args(&args).current_dir(root).output() else {
        return CheckReport::ok("skipped (git not available)");
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("not a git repository") {
            return CheckReport::ok("skipped (not inside a git repository)");
        }
        let mut report = CheckReport::ok("");
        report
            .errors
            .push(format!("git diff failed: {}", stderr.trim()));
        return report;
    }

    evaluate_numstat(&String::from_utf8_lossy(&output.stdout))
}

fn build_git_args(staged: bool) -> Vec<String> {
    if staged {
        return vec![
            "diff".to_owned(),
            "--cached".to_owned(),
            "--numstat".to_owned(),
        ];
    }
    if let Ok(base) = env::var("NEXA_DIFF_BASE")
        && !base.is_empty()
    {
        return vec![
            "diff".to_owned(),
            "--numstat".to_owned(),
            format!("{base}...HEAD"),
        ];
    }
    vec!["diff".to_owned(), "--numstat".to_owned()]
}

fn evaluate_numstat(numstat: &str) -> CheckReport {
    let mut files = 0usize;
    let mut changed_lines = 0usize;

    for line in numstat.lines() {
        let mut parts = line.split('\t');
        let (Some(added), Some(deleted), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if is_exempt(path) {
            continue;
        }
        files += 1;
        changed_lines += added.parse::<usize>().unwrap_or(0);
        changed_lines += deleted.parse::<usize>().unwrap_or(0);
    }

    let mut report = CheckReport::ok(format!("{changed_lines} line(s) across {files} file(s)"));
    if files > MAX_FILES {
        report.errors.push(format!(
            "Diff touches {files} file(s) (budget: <= {MAX_FILES}). Split into smaller commits or set NEXA_ALLOW_LARGE_DIFF=1."
        ));
    }
    if changed_lines > MAX_LINES {
        report.errors.push(format!(
            "Diff changes {changed_lines} line(s) (budget: <= {MAX_LINES}). Split into smaller commits or set NEXA_ALLOW_LARGE_DIFF=1."
        ));
    }
    report
}

fn is_exempt(path: &str) -> bool {
    path.contains("/generated/")
        || path.starts_with("generated/")
        || matches!(path, "Cargo.lock" | "nexa.lock")
}
