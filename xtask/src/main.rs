mod check_agent_config;
mod check_diff;
mod check_layout;
mod check_size;

use std::env;
use std::path::Path;
use std::process::ExitCode;

#[derive(Debug, Default)]
struct CheckReport {
    errors: Vec<String>,
    warnings: Vec<String>,
    summary: String,
}

impl CheckReport {
    fn ok(summary: impl Into<String>) -> Self {
        Self {
            errors: Vec::new(),
            warnings: Vec::new(),
            summary: summary.into(),
        }
    }

    fn is_ok(&self) -> bool {
        self.errors.is_empty()
    }
}

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let cmd = args.next();
    let rest: Vec<String> = args.collect();
    let root = Path::new(".");

    let fast = rest.iter().any(|a| a == "--fast");
    let staged = rest.iter().any(|a| a == "--staged");

    let results = match cmd.as_deref() {
        Some("check-size") => vec![("check-size", check_size::run(root, fast))],
        Some("check-agent-config") => {
            vec![("check-agent-config", check_agent_config::run(root))]
        }
        Some("check-layout") => vec![("check-layout", check_layout::run(root))],
        Some("check-diff") => vec![("check-diff", check_diff::run(root, staged))],
        Some("check-all") => vec![
            ("check-size", check_size::run(root, fast)),
            ("check-agent-config", check_agent_config::run(root)),
            ("check-layout", check_layout::run(root)),
        ],
        _ => {
            print_usage();
            return ExitCode::FAILURE;
        }
    };

    report_all(&results)
}

fn report_all(results: &[(&str, CheckReport)]) -> ExitCode {
    let mut failed = false;
    for (name, report) in results {
        if report.is_ok() {
            println!("OK [{name}]: {}", report.summary);
        } else {
            failed = true;
            println!("FAIL [{name}]: {} error(s)", report.errors.len());
        }
        for warn in &report.warnings {
            println!("WARN [{name}]: {warn}");
        }
        for err in &report.errors {
            eprintln!("ERROR [{name}]: {err}");
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn print_usage() {
    let usage = [
        "Usage: cargo xtask <command> [flags]",
        "",
        "Commands:",
        "  check-all                 Run size, agent-config, and layout gates",
        "  check-size [--fast]       Enforce <=350 soft / <=500 hard source lines",
        "  check-agent-config        Validate AGENTS.md, CLAUDE.md shim, and legacy files",
        "  check-layout              Check crate lint inheritance & dependency boundaries",
        "  check-diff [--staged]     Enforce <=300 changed lines / <=5 files budget",
    ];
    for line in usage {
        eprintln!("{line}");
    }
}
