//! Automatic OTA compilation gate for all Nexa `.nx` applications in `examples/`
//! and `docs/`. Every standalone `.nx` application must compile, lower to
//! `.nxb`, and verify in the portable VM without falling back or rejecting.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use nexa_testkit::{TempDir, workspace_root};

fn collect_example_apps(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .expect("read examples directory")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            if path
                .file_name()
                .is_some_and(|name| name == "build" || name == ".nexa" || name == "target")
            {
                continue;
            }
            collect_example_apps(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "nx")
            && path.file_name().is_some_and(|name| name != "nexa.config.nx")
        {
            let Ok(source) = fs::read_to_string(&path) else {
                continue;
            };
            if source
                .lines()
                .any(|line| {
                    let trimmed = line.trim_start();
                    trimmed.starts_with("app ") || trimmed.starts_with("pub app ")
                })
            {
                out.push(path);
            }
        }
    }
}

fn collect_markdown_files(dir: &Path, files: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .expect("read docs directory")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_markdown_files(&path, files);
        } else if path.extension().is_some_and(|ext| ext == "md") {
            files.push(path);
        }
    }
}

fn documented_app_examples() -> Vec<(String, String)> {
    let docs = workspace_root().join("docs");
    let mut files = Vec::new();
    collect_markdown_files(&docs, &mut files);
    files.sort();
    let mut examples = Vec::new();
    for file in files {
        let content = fs::read_to_string(&file).expect("read doc markdown");
        let relative = file
            .strip_prefix(workspace_root())
            .unwrap_or(&file)
            .display()
            .to_string();
        let mut lines = content.lines().enumerate().peekable();
        while let Some((index, line)) = lines.next() {
            let trimmed = line.trim();
            if trimmed == "```nx" {
                let start_line = index + 2;
                let mut body = String::new();
                for (_, code_line) in lines.by_ref() {
                    if code_line.trim() == "```" {
                        break;
                    }
                    body.push_str(code_line);
                    body.push('\n');
                }
                if body.trim_start().starts_with("app ") {
                    examples.push((format!("{relative}:{start_line}"), body));
                }
            }
        }
    }
    examples
}

fn custom_icon_sets(source: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut sets = BTreeMap::new();
    let mut cursor = 0;
    while let Some(relative) = source[cursor..].find("Icons.") {
        let start = cursor + relative + "Icons.".len();
        let rest = &source[start..];
        let set_len = rest
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
            .unwrap_or(rest.len());
        let set = &rest[..set_len];
        cursor = start + set_len;
        if set.is_empty() || set == "system" || !rest[set_len..].starts_with('.') {
            continue;
        }
        let icon_rest = &rest[set_len + 1..];
        let icon_len = icon_rest
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
            .unwrap_or(icon_rest.len());
        let name = &icon_rest[..icon_len];
        cursor = start + set_len + 1 + icon_len;
        let valid_set = set.chars().enumerate().all(|(index, value)| {
            value == '_' || value.is_ascii_alphanumeric() && (index > 0 || !value.is_ascii_digit())
        });
        if !valid_set || name.is_empty() {
            continue;
        }
        sets.entry(set.to_owned())
            .or_insert_with(BTreeSet::new)
            .insert(name.to_owned());
    }
    sets
}

#[test]
fn all_example_and_documented_nx_apps_compile_for_ota() {
    std::thread::Builder::new()
        .name("ota-all-examples-gate".to_owned())
        .stack_size(8 * 1024 * 1024)
        .spawn(run_ota_all_examples_gate)
        .expect("spawn ota gate thread")
        .join()
        .expect("ota gate thread completed without panic");
}

fn run_ota_all_examples_gate() {
    let examples_dir = workspace_root().join("examples");
    let mut app_paths = Vec::new();
    collect_example_apps(&examples_dir, &mut app_paths);
    assert!(
        app_paths.len() >= 30,
        "expected at least 30 example apps, found {}",
        app_paths.len()
    );

    let temp = TempDir::new("nexa-ota-all-examples");
    let mut failures = Vec::new();

    for (idx, path) in app_paths.iter().enumerate() {
        let rel = path
            .strip_prefix(workspace_root())
            .unwrap_or(path)
            .display()
            .to_string();
        let out = temp.path().join(format!("ex-{idx}"));
        if let Err(err) = nexa_cli::generate_ota_project(path, "all", &out, "NexaOtaGate") {
            failures.push(format!("[EXAMPLE] {rel}: {err}"));
        }
    }

    for (idx, (location, source)) in documented_app_examples().into_iter().enumerate() {
        let doc_proj = temp.path().join(format!("doc-src-{idx}"));
        fs::create_dir_all(&doc_proj).expect("create doc project dir");
        let needs_cam = source.contains("Camera") || source.contains("permissions.camera");
        let mut cfg = String::from("config {\n    android {\n        minSdk: 24\n    }\n");
        if needs_cam {
            cfg.push_str("    permissions {\n        camera: \"Allow camera access for OTA compilation gate\"\n    }\n");
        }
        cfg.push_str("}\n");
        fs::write(doc_proj.join("nexa.config.nx"), cfg).expect("write doc nexa.config.nx");
        let app_path = doc_proj.join("App.nx");
        fs::write(&app_path, &source).expect("write doc app");
        let icon_sets = custom_icon_sets(&source);
        if !icon_sets.is_empty() {
            let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#E11D48" d="M12 21 3 12a5 5 0 0 1 9-5 5 5 0 0 1 9 5z"/></svg>"##;
            for (set, names) in icon_sets {
                for name in names {
                    let icon_path = doc_proj
                        .join("assets/icons")
                        .join(set.as_str())
                        .join(format!("{name}.svg"));
                    fs::create_dir_all(icon_path.parent().unwrap()).expect("create icon dir");
                    fs::write(icon_path, svg).expect("write icon");
                }
            }
        }
        let out = temp.path().join(format!("doc-out-{idx}"));
        if let Err(err) = nexa_cli::generate_ota_project(&app_path, "all", &out, "NexaDocOtaGate") {
            failures.push(format!("[DOC] {location}: {err}"));
        }
    }

    assert!(
        failures.is_empty(),
        "{} apps failed OTA compilation:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
