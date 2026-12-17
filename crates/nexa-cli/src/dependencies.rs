use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

use nexa_syntax::ast::PluginDependencyConfig;

#[derive(Debug)]
pub(super) struct ResolvedDependencies {
    pub(super) plugin_roots: HashMap<String, PathBuf>,
    pub(super) lock_file: String,
}

pub(super) fn resolve(
    project_root: &Path,
    dependencies: &[PluginDependencyConfig],
) -> Result<ResolvedDependencies, String> {
    resolve_with_mode(project_root, dependencies, true)
}

/// Checks configured packages and their lockfile without fetching or writing.
pub(super) fn check_offline(
    project_root: &Path,
    dependencies: &[PluginDependencyConfig],
) -> Result<(), String> {
    let resolved = resolve_with_mode(project_root, dependencies, false)?;
    sync_lock(
        project_root,
        !dependencies.is_empty(),
        &resolved.lock_file,
        true,
    )
}

fn resolve_with_mode(
    project_root: &Path,
    dependencies: &[PluginDependencyConfig],
    fetch_missing_repositories: bool,
) -> Result<ResolvedDependencies, String> {
    let mut roots = HashMap::new();
    let mut lock_entries = BTreeMap::new();
    for dependency in dependencies {
        let source = dependency_source(project_root, dependency, fetch_missing_repositories)?;
        let root = validate_package_root(&source.root, dependency)?;
        let content_hash = package_content_hash(&root)?;
        if let Some(existing) = roots.get(&dependency.package_id)
            && existing != &root
        {
            return Err(format!(
                "plugin package `{}` resolves to more than one root",
                dependency.package_id
            ));
        }
        roots.insert(dependency.package_id.clone(), root);
        lock_entries.insert(
            dependency.alias.clone(),
            LockEntry {
                id: dependency.package_id.clone(),
                source: source.source,
                revision: source.revision,
                package: source.package,
                content_hash,
            },
        );
    }

    Ok(ResolvedDependencies {
        plugin_roots: roots,
        lock_file: render_lock(&lock_entries),
    })
}

struct DependencySource {
    root: PathBuf,
    source: String,
    revision: Option<String>,
    package: Option<String>,
}

fn dependency_source(
    project_root: &Path,
    dependency: &PluginDependencyConfig,
    fetch_missing_repositories: bool,
) -> Result<DependencySource, String> {
    if let Some(path) = &dependency.path {
        return Ok(DependencySource {
            root: project_root.join(path),
            source: format!("path:{path}"),
            revision: None,
            package: None,
        });
    }

    let git = dependency
        .git
        .as_deref()
        .ok_or_else(|| format!("dependency `{}` requires `path` or `git`", dependency.alias))?;
    let revision = dependency
        .revision
        .as_deref()
        .ok_or_else(|| format!("Git dependency `{}` must pin `rev`", dependency.alias))?;
    if !valid_commit(revision) {
        return Err(format!(
            "Git dependency `{}` rev must be a full 40- or 64-digit commit hash",
            dependency.alias
        ));
    }
    let package = dependency.package_path.clone();
    if package
        .as_deref()
        .is_some_and(|path| !valid_package_path(path))
    {
        return Err(format!(
            "Git dependency `{}` package must be a relative path without `..` segments",
            dependency.alias
        ));
    }
    let repo = if fetch_missing_repositories {
        checkout(project_root, git, revision)?
    } else {
        cached_checkout(project_root, git, revision)?
    };
    let repository_root =
        fs::canonicalize(&repo).map_err(|error| format!("{}: {error}", repo.display()))?;
    let candidate = match &package {
        Some(subdirectory) => repository_root.join(subdirectory),
        None => repository_root.clone(),
    };
    let root = fs::canonicalize(&candidate)
        .map_err(|error| format!("{}: {error}", candidate.display()))?;
    if !root.starts_with(&repository_root) {
        return Err(format!(
            "Git dependency `{}` package resolves outside the pinned repository",
            dependency.alias
        ));
    }
    Ok(DependencySource {
        root,
        source: format!("git:{git}"),
        revision: Some(revision.to_ascii_lowercase()),
        package,
    })
}

fn validate_package_root(
    root: &Path,
    dependency: &PluginDependencyConfig,
) -> Result<PathBuf, String> {
    let root = fs::canonicalize(root).map_err(|error| {
        format!(
            "plugin dependency `{}` at {}: {error}",
            dependency.alias,
            root.display()
        )
    })?;
    let manifest_path = root.join("plugin.config.nx");
    let manifest = nexa_plugin_idl::manifest::parse_file(&manifest_path)
        .map_err(|error| format!("plugin dependency `{}`: {error}", dependency.alias))?;
    if manifest.id != dependency.package_id {
        return Err(format!(
            "plugin dependency `{}` declares id `{}` but package manifest is `{}`",
            dependency.alias, dependency.package_id, manifest.id
        ));
    }
    Ok(root)
}

pub(super) fn write_lock(project_root: &Path, contents: &str) -> Result<(), String> {
    let path = project_root.join("nexa.lock");
    if fs::read_to_string(&path).is_ok_and(|existing| existing == contents) {
        return Ok(());
    }
    fs::write(&path, contents).map_err(|error| format!("{}: {error}", path.display()))
}

pub(super) fn sync_lock(
    project_root: &Path,
    has_dependencies: bool,
    contents: &str,
    locked: bool,
) -> Result<(), String> {
    let path = project_root.join("nexa.lock");
    if locked {
        if !has_dependencies && !path.exists() {
            return Ok(());
        }
        let existing = fs::read_to_string(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                "`nexa.lock` is missing; run `nexa check` to create it before a locked build"
                    .to_owned()
            } else {
                format!("{}: {error}", path.display())
            }
        })?;
        if existing != contents {
            return Err(
                "`nexa.lock` is out of date; run `nexa check` to update it before a locked build"
                    .to_owned(),
            );
        }
        return Ok(());
    }
    if has_dependencies || path.is_file() {
        write_lock(project_root, contents)?;
    }
    Ok(())
}

fn package_content_hash(root: &Path) -> Result<String, String> {
    fn update(hash: &mut u64, bytes: &[u8]) {
        for byte in bytes {
            *hash = (*hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
    }

    fn generated_directory(name: &std::ffi::OsStr) -> bool {
        matches!(
            name.to_str(),
            Some(
                ".git"
                    | ".build"
                    | ".expo"
                    | ".gradle"
                    | ".nexa"
                    | ".swiftpm"
                    | "DerivedData"
                    | "Pods"
                    | "build"
                    | "dist"
                    | "node_modules"
                    | "target"
            )
        )
    }

    fn collect_files(
        root: &Path,
        directory: &Path,
        files: &mut Vec<Vec<u8>>,
    ) -> Result<(), String> {
        let mut entries = fs::read_dir(directory)
            .map_err(|error| format!("{}: {error}", directory.display()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("{}: {error}", directory.display()))?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if metadata.is_dir() {
                if generated_directory(&entry.file_name()) {
                    continue;
                }
                collect_files(root, &path, files)?;
            } else if metadata.is_file() || metadata.file_type().is_symlink() {
                let relative = path
                    .strip_prefix(root)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                files.push(relative.to_string_lossy().as_bytes().to_vec());
            }
        }
        Ok(())
    }

    fn read_tracked_file(root: &Path, relative: &[u8], hash: &mut u64) -> Result<(), String> {
        let relative = String::from_utf8_lossy(relative);
        let relative_path = Path::new(relative.as_ref() as &str);
        if relative_path.is_absolute()
            || relative_path
                .components()
                .any(|component| matches!(component, Component::ParentDir | Component::RootDir))
        {
            return Err(format!("invalid plugin package path `{relative}`"));
        }
        let path = root.join(relative_path);
        let metadata =
            fs::symlink_metadata(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        update(hash, relative.as_bytes());
        update(hash, &[0]);
        if metadata.file_type().is_symlink() {
            update(hash, b"link\0");
            let target =
                fs::read_link(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            let resolved_target =
                fs::canonicalize(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            if !resolved_target.starts_with(root) {
                return Err(format!(
                    "plugin package symlink {} resolves outside the package root",
                    path.display()
                ));
            }
            update(hash, target.to_string_lossy().as_bytes());
        } else if metadata.is_file() {
            update(hash, b"file\0");
            let mut file =
                fs::File::open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            let mut buffer = [0_u8; 8192];
            loop {
                use std::io::Read;
                let count = file
                    .read(&mut buffer)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                if count == 0 {
                    break;
                }
                update(hash, &buffer[..count]);
            }
        } else {
            return Err(format!(
                "plugin package entry {} is neither a file nor a symlink",
                path.display()
            ));
        }
        update(hash, &[0xff]);
        Ok(())
    }

    let mut files = Command::new("git")
        .current_dir(root)
        .args([
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
        ])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| {
            output
                .stdout
                .split(|byte| *byte == 0)
                .filter(|path| !path.is_empty())
                .map(<[u8]>::to_vec)
                .collect::<Vec<_>>()
        });
    if files.is_none() {
        files = Some(Vec::new());
        collect_files(
            root,
            root,
            files.as_mut().expect("fallback file list exists"),
        )?;
    }
    let mut files = files.unwrap_or_default();
    files.sort();

    let mut hash = 0xcbf29ce484222325;
    update(&mut hash, b"nexa-plugin-content-v2\0");
    for relative in files {
        read_tracked_file(root, &relative, &mut hash)?;
    }
    Ok(format!("{hash:016x}"))
}

fn checkout(project_root: &Path, url: &str, revision: &str) -> Result<PathBuf, String> {
    let git_root = checkout_path(project_root, url, revision);
    if !git_root.join(".git").is_dir() {
        if git_root.exists() {
            fs::remove_dir_all(&git_root)
                .map_err(|error| format!("{}: {error}", git_root.display()))?;
        }
        if let Some(parent) = git_root.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
        }
        let output = Command::new("git")
            .args([
                "clone",
                "--quiet",
                "--no-checkout",
                "--filter=blob:none",
                "--",
            ])
            .arg(url)
            .arg(&git_root)
            .output()
            .map_err(|error| format!("cannot start git to fetch `{url}`: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "cannot clone plugin repository `{url}`: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
    }

    let output = Command::new("git")
        .arg("-C")
        .arg(&git_root)
        .args(["checkout", "--quiet", "--detach"])
        .arg(revision)
        .output()
        .map_err(|error| format!("cannot start git to check out `{revision}`: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cannot check out plugin revision `{revision}` from `{url}`: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    validate_checkout(&git_root, url, revision)?;
    Ok(git_root)
}

fn cached_checkout(project_root: &Path, url: &str, revision: &str) -> Result<PathBuf, String> {
    let git_root = checkout_path(project_root, url, revision);
    if !git_root.join(".git").is_dir() {
        return Err(format!(
            "pinned plugin repository `{url}` at `{revision}` is not cached; run `nexa check` to fetch it"
        ));
    }
    validate_checkout(&git_root, url, revision)?;
    Ok(git_root)
}

fn checkout_path(project_root: &Path, url: &str, revision: &str) -> PathBuf {
    project_root.join(".nexa/plugins").join(format!(
        "{:016x}-{}",
        stable_hash(url.as_bytes()),
        revision.to_ascii_lowercase()
    ))
}

fn validate_checkout(git_root: &Path, url: &str, revision: &str) -> Result<(), String> {
    let actual = git_output(git_root, &["rev-parse", "HEAD"])?;
    if actual != revision.to_ascii_lowercase() {
        return Err(format!(
            "plugin repository `{url}` resolved `{revision}` to unexpected commit `{actual}`"
        ));
    }
    let actual_url = git_output(git_root, &["config", "--get", "remote.origin.url"])?;
    if actual_url != url {
        return Err(format!(
            "cached plugin checkout {} points to `{actual_url}`, expected `{url}`",
            git_root.display()
        ));
    }
    let changes = git_output(
        git_root,
        &["status", "--porcelain", "--untracked-files=all"],
    )?;
    if !changes.is_empty() {
        return Err(format!(
            "cached plugin checkout {} has local changes; remove it to restore the pinned source",
            git_root.display()
        ));
    }
    Ok(())
}

fn git_output(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|error| format!("cannot start git in {}: {error}", root.display()))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed in {}: {}",
            args.join(" "),
            root.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn valid_commit(revision: &str) -> bool {
    matches!(revision.len(), 40 | 64) && revision.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn valid_package_path(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

fn stable_hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    })
}

struct LockEntry {
    id: String,
    source: String,
    revision: Option<String>,
    package: Option<String>,
    content_hash: String,
}

fn render_lock(entries: &BTreeMap<String, LockEntry>) -> String {
    let plugins = entries
        .iter()
        .map(|(alias, entry)| {
            format!(
                "    {{\"alias\":{},\"id\":{},\"source\":{},\"revision\":{},\"package\":{},\"contentHash\":{}}}",
                json_string(alias),
                json_string(&entry.id),
                json_string(&entry.source),
                entry
                    .revision
                    .as_deref()
                    .map(json_string)
                    .unwrap_or_else(|| "null".to_owned()),
                entry
                    .package
                    .as_deref()
                    .map(json_string)
                    .unwrap_or_else(|| "null".to_owned()),
                json_string(&entry.content_hash),
            )
        })
        .collect::<Vec<_>>()
        .join(",\n");
    format!("{{\n  \"version\": 1,\n  \"plugins\": [\n{plugins}\n  ]\n}}\n")
}

fn json_string(value: &str) -> String {
    let mut output = String::from("\"");
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            character if character.is_control() => {
                output.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => output.push(character),
        }
    }
    output.push('"');
    output
}

#[cfg(test)]
mod tests {
    use std::{fs, process::Command};

    use super::package_content_hash;

    #[test]
    fn package_hash_ignores_git_ignored_build_outputs_but_tracks_source() {
        let temp = nexa_testkit::TempDir::new("nexa-plugin-content-hash");
        let root = temp.path();
        fs::write(root.join(".gitignore"), "target/\nbuild/\n.nexa/\n")
            .expect("gitignore should be written");
        fs::create_dir_all(root.join("src")).expect("source directory should exist");
        fs::create_dir_all(root.join("target/debug")).expect("target directory should exist");
        fs::write(root.join("plugin.config.nx"), "plugin Example { }\n")
            .expect("manifest should be written");
        fs::write(root.join("src/native.swift"), "let value = 1\n")
            .expect("source should be written");
        fs::write(root.join("target/debug/generated.swift"), "generated one")
            .expect("build output should be written");

        let init = Command::new("git")
            .current_dir(root)
            .args(["init", "--quiet"])
            .status()
            .expect("git should be available");
        assert!(init.success(), "temporary Git repository should initialize");
        let add = Command::new("git")
            .current_dir(root)
            .args(["add", "."])
            .status()
            .expect("git should stage package source");
        assert!(add.success(), "temporary package source should stage");

        let initial = package_content_hash(root).expect("package should hash");
        fs::write(root.join("target/debug/generated.swift"), "generated two")
            .expect("build output should change");
        assert_eq!(
            initial,
            package_content_hash(root).expect("ignored build output should remain excluded"),
            "generated build output must not invalidate the package lock"
        );

        fs::write(root.join("src/native.swift"), "let value = 2\n").expect("source should change");
        assert_ne!(
            initial,
            package_content_hash(root).expect("modified source should hash"),
            "package source changes must invalidate the package lock"
        );
    }
}
