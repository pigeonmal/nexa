//! Project-pinned Nexa toolchain selection and self-update commands.

use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

pub(super) const PIN_FILE: &str = ".nexa-version";
pub(super) const BYPASS_ENV: &str = "NEXA_TOOLCHAIN_BYPASS";
/// Enables project toolchain selection in debug binaries for focused tests.
pub(super) const ENABLE_ENV: &str = "NEXA_TOOLCHAIN_ENABLE";
const REPOSITORY: &str = "pigeonmal/nexa";
const HOME_ENV: &str = "NEXA_HOME";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Dispatches update commands or selects the exact project/global toolchain.
/// `None` leaves general CLI help and unknown commands to the regular parser.
pub(super) fn dispatch(args: &[String]) -> Result<Option<Result<(), String>>, String> {
    match args.first().map(String::as_str) {
        Some("update") => return Ok(Some(update(args))),
        Some("upgrade") => return Ok(Some(upgrade(args))),
        Some("--help" | "-h") | None => return Ok(None),
        Some(
            "create" | "check" | "audit" | "fmt" | "build" | "dev" | "test" | "release" | "doctor"
            | "plugin",
        )
        | Some("--version" | "-V") => {}
        _ => return Ok(None),
    }

    let version = selected_version()?;
    if version == env!("CARGO_PKG_VERSION") {
        return Ok(None);
    }
    let binary = ensure_toolchain(&version)?;
    Ok(Some(run_binary(&binary, args, None)))
}

fn update(args: &[String]) -> Result<(), String> {
    if args
        .get(1)
        .is_some_and(|argument| matches!(argument.as_str(), "--help" | "-h"))
    {
        println!(
            "Usage: nexa update\nInstalls the latest Nexa toolchain as the global default. Project pins do not change."
        );
        return Ok(());
    }
    if args.len() != 1 {
        return Err("usage: nexa update".to_owned());
    }
    // An unpinned legacy app is pinned before the global default changes.
    if let Some(root) = find_project_root()?
        && !root.join(PIN_FILE).exists()
    {
        selected_project_version(&root)?;
    }
    let version = latest_version()?;
    ensure_toolchain(&version)?;
    write_version_file(&default_version_path()?, &version)?;
    println!("Nexa {version} is now the global default.");
    Ok(())
}

fn upgrade(args: &[String]) -> Result<(), String> {
    if args
        .get(1)
        .is_some_and(|argument| matches!(argument.as_str(), "--help" | "-h"))
    {
        println!(
            "Usage: nexa upgrade [VERSION]\nChecks a candidate version, then updates this project's .nexa-version pin."
        );
        return Ok(());
    }
    if args.len() > 2 {
        return Err("usage: nexa upgrade [VERSION]".to_owned());
    }
    let root = find_project_root()?.ok_or_else(|| {
        "`nexa upgrade` must be run inside a Nexa project containing nexa.config.nx".to_owned()
    })?;
    let previous = selected_project_version(&root)?;
    let candidate = match args.get(1) {
        Some(version) => validate_version(version)?,
        None => latest_version()?,
    };
    let binary = ensure_toolchain(&candidate)?;
    let status = run_binary(
        &binary,
        &["check".to_owned(), "--locked".to_owned()],
        Some(&root),
    );
    if let Err(error) = status {
        return Err(format!(
            "Nexa {candidate} could not validate this project; it remains pinned to {previous}. {error}"
        ));
    }
    write_version_file(&root.join(PIN_FILE), &candidate)?;
    println!("Project toolchain upgraded from {previous} to {candidate}.");
    Ok(())
}

fn selected_version() -> Result<String, String> {
    match find_project_root()? {
        Some(root) => selected_project_version(&root),
        None => Ok(default_version()?.unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned())),
    }
}

fn selected_project_version(root: &Path) -> Result<String, String> {
    let pin = root.join(PIN_FILE);
    if pin.exists() {
        return read_version_file(&pin);
    }
    let version = default_version()?.unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
    write_version_file(&pin, &version)?;
    Ok(version)
}

fn find_project_root() -> Result<Option<PathBuf>, String> {
    let current =
        env::current_dir().map_err(|error| format!("cannot read current directory: {error}"))?;
    for path in current.ancestors() {
        if path.join("nexa.config.nx").is_file() {
            return Ok(Some(path.to_owned()));
        }
    }
    Ok(None)
}

fn home() -> Result<PathBuf, String> {
    if let Some(path) = env::var_os(HOME_ENV).filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    #[cfg(windows)]
    {
        if let Some(path) = env::var_os("LOCALAPPDATA") {
            return Ok(PathBuf::from(path).join("Nexa"));
        }
        return env::var_os("USERPROFILE")
            .map(|path| PathBuf::from(path).join(".nexa"))
            .ok_or_else(|| "cannot locate Nexa's user directory; set NEXA_HOME".to_owned());
    }
    #[cfg(not(windows))]
    env::var_os("HOME")
        .map(PathBuf::from)
        .map(|path| path.join(".nexa"))
        .ok_or_else(|| "cannot locate Nexa's user directory; set NEXA_HOME".to_owned())
}

fn default_version_path() -> Result<PathBuf, String> {
    Ok(home()?.join("default-version"))
}

fn default_version() -> Result<Option<String>, String> {
    let path = default_version_path()?;
    if path.is_file() {
        read_version_file(&path).map(Some)
    } else {
        Ok(None)
    }
}

fn toolchain_binary(version: &str) -> Result<PathBuf, String> {
    Ok(home()?
        .join("toolchains")
        .join(version)
        .join(target_triple()?)
        .join(if cfg!(windows) { "nexa.exe" } else { "nexa" }))
}

fn ensure_toolchain(version: &str) -> Result<PathBuf, String> {
    let version = validate_version(version)?;
    if version == env!("CARGO_PKG_VERSION") {
        return env::current_exe()
            .map_err(|error| format!("cannot locate this Nexa executable: {error}"));
    }
    let binary = toolchain_binary(&version)?;
    if binary.is_file() {
        return Ok(binary);
    }
    download_toolchain(&version, &binary)?;
    Ok(binary)
}

fn toolchain_download_paths(binary: &Path, pid: u32, nonce: u64) -> (PathBuf, PathBuf) {
    (
        binary.with_extension(format!("download-{pid}-{nonce}")),
        binary.with_extension(format!("sha256-{pid}-{nonce}")),
    )
}

fn download_toolchain(version: &str, binary: &Path) -> Result<(), String> {
    let parent = binary
        .parent()
        .ok_or_else(|| "invalid toolchain cache path".to_owned())?;
    fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    let target = target_triple()?;
    let filename = format!(
        "nexa-{version}-{target}{}",
        if cfg!(windows) { ".exe" } else { "" }
    );
    let url = release_asset_url(version, &filename);
    let checksum_url = format!("{url}.sha256");
    let (temporary, checksum_path) = toolchain_download_paths(
        binary,
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed),
    );
    let result = (|| {
        fetch(&url, &temporary)?;
        fetch(&checksum_url, &checksum_path)?;
        let expected = fs::read_to_string(&checksum_path)
            .map_err(|error| format!("{}: {error}", checksum_path.display()))?
            .split_whitespace()
            .next()
            .ok_or_else(|| format!("release checksum is empty: {checksum_url}"))?
            .to_ascii_lowercase();
        if expected.len() != 64 || !expected.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!(
                "release checksum has invalid SHA-256 format: {checksum_url}"
            ));
        }
        let actual = sha256(&temporary)?;
        if actual != expected {
            return Err(format!("checksum verification failed for Nexa {version}"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temporary, fs::Permissions::from_mode(0o755))
                .map_err(|error| format!("{}: {error}", temporary.display()))?;
        }
        fs::rename(&temporary, binary).map_err(|error| format!("{}: {error}", binary.display()))?;
        Ok(())
    })();
    let _ = fs::remove_file(&temporary);
    let _ = fs::remove_file(&checksum_path);
    result
}

fn latest_version() -> Result<String, String> {
    let url = format!("https://api.github.com/repos/{REPOSITORY}/releases/latest");
    let output = Command::new(curl_program())
        .args(["-fsSL", "-H", "User-Agent: nexa-cli", &url])
        .output()
        .map_err(|error| format!("cannot query Nexa releases with curl: {error}"))?;
    let body = checked_output(output, "querying the latest Nexa release")?;
    let response: serde_json::Value = serde_json::from_slice(&body)
        .map_err(|error| format!("GitHub returned invalid release metadata: {error}"))?;
    let tag = response
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "GitHub release metadata is missing tag_name".to_owned())?;
    let version = tag.strip_prefix('v').unwrap_or(tag);
    validate_version(version)
}

fn fetch(url: &str, destination: &Path) -> Result<(), String> {
    let output = Command::new(curl_program())
        .args(["-fLsS", "--retry", "2", "-o"])
        .arg(destination)
        .arg(url)
        .output()
        .map_err(|error| format!("cannot download {url} with curl: {error}"))?;
    checked_output(output, &format!("downloading {url}"))?;
    Ok(())
}

fn sha256(path: &Path) -> Result<String, String> {
    #[cfg(windows)]
    {
        let literal = path.to_string_lossy().replace('\'', "''");
        let script = format!(
            "(Get-FileHash -Algorithm SHA256 -LiteralPath '{literal}').Hash.ToLowerInvariant()"
        );
        let output = Command::new("powershell.exe")
            .arg("-NoProfile")
            .arg("-NonInteractive")
            .arg("-Command")
            .arg(script)
            .output()
            .map_err(|error| format!("cannot verify SHA-256 with PowerShell: {error}"))?;
        let output = checked_output(output, "verifying the downloaded checksum")?;
        return String::from_utf8(output)
            .map(|value| value.trim().to_ascii_lowercase())
            .map_err(|error| format!("PowerShell returned invalid checksum text: {error}"));
    }
    #[cfg(not(windows))]
    {
        for (program, args) in [
            ("shasum", vec!["-a".to_owned(), "256".to_owned()]),
            ("sha256sum", vec![]),
        ] {
            let output = match Command::new(program).args(args).arg(path).output() {
                Ok(output) if output.status.success() => output,
                _ => continue,
            };
            let stdout = String::from_utf8(output.stdout)
                .map_err(|error| format!("{program} returned invalid checksum text: {error}"))?;
            return stdout
                .split_whitespace()
                .next()
                .map(|value| value.to_ascii_lowercase())
                .ok_or_else(|| format!("{program} returned an empty checksum"));
        }
        Err("cannot verify SHA-256: install shasum or sha256sum".to_owned())
    }
}

fn target_triple() -> Result<&'static str, String> {
    match (env::consts::OS, env::consts::ARCH) {
        ("macos", "x86_64") => Ok("x86_64-apple-darwin"),
        ("macos", "aarch64") => Ok("aarch64-apple-darwin"),
        ("linux", "x86_64") => Ok("x86_64-unknown-linux-gnu"),
        ("windows", "x86_64") => Ok("x86_64-pc-windows-msvc"),
        (os, arch) => Err(format!(
            "Nexa toolchain downloads do not support {os}/{arch}"
        )),
    }
}

fn release_asset_url(version: &str, filename: &str) -> String {
    format!("https://github.com/{REPOSITORY}/releases/download/v{version}/{filename}")
}

fn curl_program() -> &'static str {
    if cfg!(windows) { "curl.exe" } else { "curl" }
}

fn run_binary(binary: &Path, args: &[String], cwd: Option<&Path>) -> Result<(), String> {
    let mut command = Command::new(binary);
    command
        .args(args)
        .env(BYPASS_ENV, "1")
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let status = command
        .status()
        .map_err(|error| format!("cannot start {}: {error}", binary.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Nexa exited with status {status}"))
    }
}

fn checked_output(output: Output, action: &str) -> Result<Vec<u8>, String> {
    if output.status.success() {
        return Ok(output.stdout);
    }
    let detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if detail.is_empty() {
        Err(format!("failed while {action}: {}", output.status))
    } else {
        Err(format!("failed while {action}: {detail}"))
    }
}

fn validate_version(version: &str) -> Result<String, String> {
    let components = version.split('.').collect::<Vec<_>>();
    let valid = components.len() == 3
        && components.iter().all(|component| {
            !component.is_empty()
                && component.bytes().all(|byte| byte.is_ascii_digit())
                && (component == &"0" || !component.starts_with('0'))
        });
    if valid {
        Ok(version.to_owned())
    } else {
        Err(format!(
            "invalid Nexa version `{version}`; expected exact MAJOR.MINOR.PATCH"
        ))
    }
}

fn read_version_file(path: &Path) -> Result<String, String> {
    let value = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    validate_version(value.trim()).map_err(|error| format!("{}: {error}", path.display()))
}

fn write_version_file(path: &Path, version: &str) -> Result<(), String> {
    let version = validate_version(version)?;
    let parent = path
        .parent()
        .ok_or_else(|| "invalid Nexa version path".to_owned())?;
    fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    let nonce = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(
        ".nexa-version.{}.{}.tmp",
        std::process::id(),
        nonce
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|error| format!("{}: {error}", temporary.display()))?;
    let result = (|| {
        writeln!(file, "{version}").map_err(|error| format!("{}: {error}", temporary.display()))?;
        file.sync_all()
            .map_err(|error| format!("{}: {error}", temporary.display()))?;
        #[cfg(windows)]
        {
            if path.exists() {
                let backup = parent.join(format!(
                    ".nexa-version.{}.{}.bak",
                    std::process::id(),
                    nonce
                ));
                fs::rename(path, &backup)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                if let Err(error) = fs::rename(&temporary, path) {
                    return match fs::rename(&backup, path) {
                        Ok(()) => Err(format!("{}: {error}", path.display())),
                        Err(restore_error) => Err(format!(
                            "{}: {error}; also failed to restore the previous version pin from {}: {restore_error}",
                            path.display(),
                            backup.display()
                        )),
                    };
                }
                let _ = fs::remove_file(backup);
            } else {
                fs::rename(&temporary, path)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
            }
        }
        #[cfg(not(windows))]
        fs::rename(&temporary, path).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{release_asset_url, validate_version};

    #[test]
    fn accepts_exact_semver_versions() {
        assert_eq!(validate_version("0.3.0").expect("valid version"), "0.3.0");
        assert_eq!(
            validate_version("12.10.4").expect("valid version"),
            "12.10.4"
        );
    }

    #[test]
    fn rejects_non_exact_versions() {
        for version in ["", "0.3", "v0.3.0", "0.03.0", "0.3.0-beta.1", "0.3.0\n"] {
            assert!(validate_version(version).is_err(), "accepted {version:?}");
        }
    }

    #[test]
    fn parallel_toolchain_downloads_never_share_staging_paths() {
        let destination = std::path::Path::new("toolchains/0.3.2/x86_64-pc-windows-msvc/nexa.exe");
        let mut staging_paths = std::collections::BTreeSet::new();
        for (pid, nonce) in [(7, 0), (8, 0), (7, 1)] {
            let (binary, checksum) = super::toolchain_download_paths(destination, pid, nonce);
            for path in [binary, checksum] {
                assert_eq!(path.parent(), destination.parent());
                assert_ne!(path, destination);
                assert!(staging_paths.insert(path));
            }
        }
        assert_eq!(staging_paths.len(), 6);
    }

    #[test]
    fn release_assets_use_version_and_rust_target() {
        assert_eq!(
            release_asset_url("0.3.0", "nexa-0.3.0-aarch64-apple-darwin"),
            "https://github.com/pigeonmal/nexa/releases/download/v0.3.0/nexa-0.3.0-aarch64-apple-darwin"
        );
    }
}
