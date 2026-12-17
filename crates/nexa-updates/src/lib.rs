//! Typed Nexa OTA bundle integrity and signature primitives.
//!
//! This crate validates the frozen `.nxb` v1 container shape and a signed
//! update envelope. TUF repository verification uses `tough` with safe expiry,
//! consistent snapshots, delegation handling, root rotation, and a persistent
//! rollback datastore. The repository verifier accepts HTTPS in production and
//! file URLs for local development and tests; plain HTTP is rejected.

use core::fmt;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use nexa_program::{PortableProgram, ProgramError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

mod bounded_file;
mod install_store;
mod recovery;

pub use install_store::{
    CommittedLiveActivation, HealthAttemptToken, InstallStore, StartupProgram,
};
pub use recovery::{
    CandidateActivation, LiveActivationOutcome, LiveActivationTicket, LiveDeferReason,
    ProgramPosition, RecoveryError, RecoveryLedger, RecoveryOutcome, RecoveryProgram, RecoverySlot,
    StartupSelection,
};

pub const NXB_MAGIC: &[u8; 4] = b"NXB\0";
pub const NXB_MAJOR: u16 = nexa_program::FORMAT_MAJOR;
pub const NXB_MINOR: u16 = nexa_program::FORMAT_MINOR;
pub const NXB_HEADER_SIZE: usize = nexa_program::HEADER_SIZE;
pub const NXB_SECTION_ENTRY_SIZE: usize = nexa_program::SECTION_TABLE_ENTRY_SIZE;
/// Maximum byte size of a pinned trusted TUF root.
pub const MAX_TUF_ROOT_BYTES: usize = 1024 * 1024;
pub const MAX_PROGRAM_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_SECTION_COUNT: usize = 64;
pub const MAX_BUNDLE_RESOURCE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_RESOURCE_COUNT: usize = 4096;
pub const MAX_RESOURCE_ID_BYTES: usize = 1024;
pub const MAX_CAPABILITY_COUNT: usize = 512;
pub const MAX_CAPABILITY_ID_BYTES: usize = 128;
pub const MAX_METADATA_KEYS: usize = 256;
pub const MAX_ROLE_SIGNATURES: usize = 256;
pub const MAX_MANIFEST_TEXT_BYTES: usize = 255;
pub const BUNDLE_ARTIFACT_MAGIC: &[u8; 8] = b"NXOTA\0\x01\0";
pub const MAX_BUNDLE_HEADER_BYTES: usize = 1024 * 1024;
pub const MAX_BUNDLE_ARTIFACT_BYTES: usize =
    MAX_PROGRAM_BYTES + MAX_BUNDLE_RESOURCE_BYTES as usize + MAX_BUNDLE_HEADER_BYTES + 1024 * 1024;
const BUNDLE_DOMAIN: &[u8] = b"NEXA-OTA-BUNDLE-MANIFEST-V1\0";
const ROLE_DOMAIN: &[u8] = b"NEXA-OTA-ROLE-METADATA-V1\0";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateError {
    Truncated(&'static str),
    Invalid(&'static str),
    Limit(&'static str),
    DigestMismatch(&'static str),
    SignatureInvalid,
    UntrustedKey,
    KeyNotValidForSequence,
    Incompatible(&'static str),
    CapabilityDenied(String),
    Expired(&'static str),
    Rollback(&'static str),
    ThresholdNotMet(&'static str),
    Tuf(String),
    Storage(String),
    PortableProgram(ProgramError),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated(part) => write!(f, "truncated {part}"),
            Self::Invalid(reason) => write!(f, "invalid update data: {reason}"),
            Self::Limit(reason) => write!(f, "update limit exceeded: {reason}"),
            Self::DigestMismatch(part) => write!(f, "SHA-256 mismatch for {part}"),
            Self::SignatureInvalid => f.write_str("Ed25519 signature verification failed"),
            Self::UntrustedKey => f.write_str("signing key is not trusted"),
            Self::KeyNotValidForSequence => {
                f.write_str("signing key is not valid for this release sequence")
            }
            Self::Incompatible(reason) => write!(f, "update is incompatible: {reason}"),
            Self::CapabilityDenied(id) => write!(f, "host does not allow capability `{id}`"),
            Self::Expired(role) => write!(f, "{role} metadata has expired"),
            Self::Rollback(role) => write!(f, "{role} metadata version is not monotonic"),
            Self::ThresholdNotMet(role) => write!(f, "{role} signature threshold was not met"),
            Self::Tuf(reason) => write!(f, "TUF verification failed: {reason}"),
            Self::Storage(reason) => write!(f, "OTA install storage failed: {reason}"),
            Self::PortableProgram(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for UpdateError {}

/// Verify an OTA bundle as a TUF target using the maintained `tough` client.
///
/// `trusted_root_json` must be provisioned out of band. Metadata and target
/// URLs identify the repository namespaces, and `datastore` must be durable
/// across update attempts to retain TUF rollback state. Expiry enforcement is
/// always enabled. URLs must use `https:` in production; `file:` is supported
/// for local fixtures and development. Plain `http:` is rejected.
/// The returned bytes are only usable after the target stream
/// has been fully collected, since `tough` reports digest failures while
/// yielding the stream. The TUF target digest therefore covers the exact
/// serialized Nexa bundle, including its signed manifest.
pub async fn verify_tuf_bundle_target(
    trusted_root_json: &[u8],
    metadata_base_url: url::Url,
    targets_base_url: url::Url,
    datastore: impl Into<std::path::PathBuf>,
    target_name: &str,
) -> Result<Vec<u8>, UpdateError> {
    verify_tuf_bundle_target_with_transport(
        trusted_root_json,
        metadata_base_url,
        targets_base_url,
        datastore,
        target_name,
        tough::DefaultTransport::new(),
    )
    .await
}

/// Identical to [`verify_tuf_bundle_target`] with a caller-supplied transport.
/// Production callers must not use this entry point with a transport that
/// trusts anything beyond the platform roots; it exists so tests can inject a
/// transport that trusts a loopback test certificate.
#[doc(hidden)]
pub async fn verify_tuf_bundle_target_with_transport<T>(
    trusted_root_json: &[u8],
    metadata_base_url: url::Url,
    targets_base_url: url::Url,
    datastore: impl Into<std::path::PathBuf>,
    target_name: &str,
    transport: T,
) -> Result<Vec<u8>, UpdateError>
where
    T: tough::Transport + Send + Sync + 'static,
{
    if trusted_root_json.len() > MAX_TUF_ROOT_BYTES {
        return Err(UpdateError::Limit("TUF trusted root bytes"));
    }
    for url in [&metadata_base_url, &targets_base_url] {
        if !matches!(url.scheme(), "https" | "file") {
            return Err(UpdateError::Invalid(
                "TUF repository URLs must use HTTPS (HTTP is forbidden)",
            ));
        }
    }
    let target_name =
        tough::TargetName::new(target_name).map_err(|error| UpdateError::Tuf(error.to_string()))?;
    let repository =
        tough::RepositoryLoader::new(&trusted_root_json, metadata_base_url, targets_base_url)
            .transport(transport)
            .datastore(datastore)
            .expiration_enforcement(tough::ExpirationEnforcement::Safe)
            .load()
            .await
            .map_err(|error| UpdateError::Tuf(error.to_string()))?;
    let signed_target = match repository.targets().signed.find_target(&target_name, false) {
        Ok(target) => target,
        Err(tough::schema::Error::TargetNotFound { .. }) => {
            return Err(UpdateError::Invalid(
                "TUF repository does not contain bundle target",
            ));
        }
        Err(error) => return Err(UpdateError::Tuf(error.to_string())),
    };
    let target_limit = signed_target.length;
    validate_tuf_target_size(target_limit)?;
    let target = repository
        .read_target(&target_name)
        .await
        .map_err(|error| UpdateError::Tuf(error.to_string()))?
        .ok_or(UpdateError::Invalid(
            "TUF repository does not contain bundle target",
        ))?;
    collect_tuf_target(target, target_limit).await
}

async fn collect_tuf_target<S, B, E>(stream: S, target_limit: u64) -> Result<Vec<u8>, UpdateError>
where
    S: futures::Stream<Item = Result<B, E>>,
    B: AsRef<[u8]>,
    E: fmt::Display,
{
    use futures::StreamExt;
    validate_tuf_target_size(target_limit)?;
    let limit =
        usize::try_from(target_limit).map_err(|_| UpdateError::Limit("TUF bundle target bytes"))?;
    let mut bytes = Vec::<u8>::new();
    let mut stream = std::pin::pin!(stream);
    // Keep consuming through EOF: tough reports digest errors at the end,
    // including after body length already reaches the authenticated maximum.
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| UpdateError::Tuf(error.to_string()))?;
        let chunk = chunk.as_ref();
        let wanted = bytes
            .len()
            .checked_add(chunk.len())
            .filter(|wanted| *wanted <= limit)
            .ok_or(UpdateError::Limit("TUF bundle target bytes"))?;
        if wanted > bytes.capacity() {
            let allocation = wanted.max(bytes.capacity().saturating_mul(2)).min(limit);
            bytes
                .try_reserve_exact(allocation - bytes.len())
                .map_err(|_| UpdateError::Limit("TUF bundle target allocation"))?;
        }
        bytes.extend_from_slice(chunk);
    }
    Ok(bytes)
}

fn validate_tuf_target_size(size: u64) -> Result<(), UpdateError> {
    if size > MAX_BUNDLE_ARTIFACT_BYTES as u64 {
        return Err(UpdateError::Limit("TUF bundle target bytes"));
    }
    Ok(())
}

/// Publish a target and freshly signed top-level metadata into a new local TUF
/// repository directory. The trusted root is provisioned out of band and must
/// authorize all three supplied PEM keys.
pub async fn publish_tuf_bundle(
    bundle_path: impl AsRef<std::path::Path>,
    trusted_root_path: impl AsRef<std::path::Path>,
    repository_path: impl AsRef<std::path::Path>,
    targets_key: impl AsRef<std::path::Path>,
    snapshot_key: impl AsRef<std::path::Path>,
    timestamp_key: impl AsRef<std::path::Path>,
    expires_at: &str,
) -> Result<(), UpdateError> {
    let path = bundle_path.as_ref();
    let target_name = path
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or(UpdateError::Invalid("TUF bundle needs a UTF-8 file name"))?;
    let bytes = bounded_file::read_regular_file(
        path,
        MAX_BUNDLE_ARTIFACT_BYTES as u64,
        "TUF bundle target bytes",
        true,
    )?;
    publish_tuf_bundle_bytes(
        target_name,
        &bytes,
        trusted_root_path,
        repository_path,
        targets_key,
        snapshot_key,
        timestamp_key,
        expires_at,
    )
    .await
}

/// Publish the exact caller-provided bytes under a single target basename.
/// A caller that verifies a signed bundle should pass that same byte snapshot,
/// rather than reopen the original file after verification. This function
/// signs the TUF metadata; it does not verify the bundle's own signature.
#[allow(clippy::too_many_arguments)]
pub async fn publish_tuf_bundle_bytes(
    target_name: &str,
    bundle_bytes: &[u8],
    trusted_root_path: impl AsRef<std::path::Path>,
    repository_path: impl AsRef<std::path::Path>,
    targets_key: impl AsRef<std::path::Path>,
    snapshot_key: impl AsRef<std::path::Path>,
    timestamp_key: impl AsRef<std::path::Path>,
    expires_at: &str,
) -> Result<(), UpdateError> {
    use std::{num::NonZeroU64, path::PathBuf};
    use tough::{
        editor::{RepositoryEditor, signed::PathExists},
        key_source::{KeySource, LocalKeySource},
    };

    if target_name.contains(['/', '\\', '\0'])
        || std::path::Path::new(target_name).file_name() != Some(std::ffi::OsStr::new(target_name))
    {
        return Err(UpdateError::Invalid("TUF target name must be a basename"));
    }
    validate_tuf_target_size(bundle_bytes.len() as u64)?;
    let destination = repository_path.as_ref();
    if destination.exists() {
        return Err(UpdateError::Invalid(
            "TUF repository destination already exists",
        ));
    }
    let expires = expires_at
        .parse::<jiff::Timestamp>()
        .map_err(|_| UpdateError::Invalid("--expires-at must be RFC3339"))?;
    if expires <= jiff::Timestamp::now() {
        return Err(UpdateError::Invalid(
            "TUF metadata expiration must be in the future",
        ));
    }
    let parent = destination
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    std::fs::create_dir_all(parent).map_err(|error| UpdateError::Tuf(error.to_string()))?;
    let root_bytes = bounded_file::read_regular_file(
        trusted_root_path.as_ref(),
        MAX_TUF_ROOT_BYTES as u64,
        "TUF trusted root bytes",
        true,
    )?;
    let root: tough::schema::Signed<tough::schema::Root> =
        serde_json::from_slice(&root_bytes).map_err(|error| UpdateError::Tuf(error.to_string()))?;
    if root.signed.expires <= jiff::Timestamp::now() {
        return Err(UpdateError::Invalid("trusted TUF root has expired"));
    }
    root.signed.verify_role(&root).map_err(|error| {
        UpdateError::Tuf(format!("trusted TUF root signature is invalid: {error}"))
    })?;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let staging = parent.join(format!(
        ".nexa-tuf-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    if staging.exists() {
        return Err(UpdateError::Invalid("TUF staging directory already exists"));
    }
    std::fs::create_dir(&staging).map_err(|error| UpdateError::Tuf(error.to_string()))?;
    let result = async {
        // tough's file-based editor must consume the exact root bytes
        // checked above, not reopen the operator-controlled source path.
        let root_snapshot = staging.join(".verified-root.json");
        {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&root_snapshot)
                .map_err(|error| UpdateError::Tuf(error.to_string()))?;
            file.write_all(&root_bytes)
                .map_err(|error| UpdateError::Tuf(error.to_string()))?;
        }
        let mut editor = RepositoryEditor::new(&root_snapshot)
            .await
            .map_err(|error| UpdateError::Tuf(error.to_string()))?;
        std::fs::remove_file(&root_snapshot)
            .map_err(|error| UpdateError::Tuf(error.to_string()))?;
        // The editor hashes and copies by path. Both operations must use
        // the private snapshot, preserving the original advertised basename.
        let target_inputs = staging.join(".verified-target");
        let directory = std::fs::DirBuilder::new();
        #[cfg(unix)]
        let directory = {
            use std::os::unix::fs::DirBuilderExt;
            let mut directory = directory;
            directory.mode(0o700);
            directory
        };
        directory
            .create(&target_inputs)
            .map_err(|error| UpdateError::Tuf(error.to_string()))?;
        let bundle_snapshot = target_inputs.join(target_name);
        {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&bundle_snapshot)
                .map_err(|error| UpdateError::Tuf(error.to_string()))?;
            file.write_all(bundle_bytes)
                .map_err(|error| UpdateError::Tuf(error.to_string()))?;
        }
        editor
            .add_target_path(&bundle_snapshot)
            .await
            .map_err(|error| UpdateError::Tuf(error.to_string()))?;
        editor
            .targets_version(NonZeroU64::MIN)
            .map_err(|error| UpdateError::Tuf(error.to_string()))?;
        editor
            .targets_expires(expires)
            .map_err(|error| UpdateError::Tuf(error.to_string()))?;
        editor
            .snapshot_version(NonZeroU64::MIN)
            .snapshot_expires(expires);
        editor
            .timestamp_version(NonZeroU64::MIN)
            .timestamp_expires(expires);
        let keys: Vec<Box<dyn KeySource>> = [
            targets_key.as_ref(),
            snapshot_key.as_ref(),
            timestamp_key.as_ref(),
        ]
        .into_iter()
        .map(|path| {
            Box::new(LocalKeySource {
                path: PathBuf::from(path),
            }) as Box<dyn KeySource>
        })
        .collect();
        let signed = editor
            .sign(&keys)
            .await
            .map_err(|error| UpdateError::Tuf(error.to_string()))?;
        let metadata = staging.join("metadata");
        std::fs::create_dir(&metadata).map_err(|error| UpdateError::Tuf(error.to_string()))?;
        signed
            .write(&metadata)
            .await
            .map_err(|error| UpdateError::Tuf(error.to_string()))?;
        let targets = staging.join("targets");
        signed
            .copy_targets(&target_inputs, &targets, PathExists::Fail)
            .await
            .map_err(|error| UpdateError::Tuf(error.to_string()))?;
        std::fs::remove_dir_all(&target_inputs)
            .map_err(|error| UpdateError::Tuf(error.to_string()))?;
        if destination.exists() {
            return Err(UpdateError::Invalid(
                "TUF repository destination already exists",
            ));
        }
        std::fs::rename(&staging, destination)
            .map_err(|error| UpdateError::Tuf(error.to_string()))?;
        Ok::<(), UpdateError>(())
    }
    .await;
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Sha256Digest(pub [u8; 32]);

impl Sha256Digest {
    pub fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }

    /// Hashes a stream and returns its byte count without allocating a copy.
    /// Callers handling bounded input should apply `Read::take` first.
    pub fn of_reader(mut reader: impl std::io::Read) -> std::io::Result<(Self, u64)> {
        let mut digest = Sha256::new();
        let mut bytes = 0u64;
        let mut buffer = [0; 16 * 1024];
        loop {
            let count = match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            digest.update(&buffer[..count]);
            bytes += count as u64;
        }
        Ok((Self(digest.finalize().into()), bytes))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Platform {
    Ios,
    Android,
}

impl Platform {
    const fn tag(self) -> u8 {
        match self {
            Self::Ios => 1,
            Self::Android => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActivationPolicy {
    #[default]
    NextLaunch,
    Live,
}

impl ActivationPolicy {
    const fn tag(self) -> u8 {
        match self {
            Self::NextLaunch => 1,
            Self::Live => 2,
        }
    }
}

/// How a candidate's persistent-storage schema relates to the storage the
/// currently active program has been using. Declared in the signed manifest.
///
/// - `SameOrNewerCompatible` (default, "none"): no migration is declared.
///   The transition is admitted only when the candidate's
///   `storage_schema_version` equals the active storage version, so existing
///   data carries unchanged. Any version change must be declared explicitly
///   with one of the other variants.
/// - `MigratableFrom(from)`: the candidate migrates storage whose active
///   version is exactly `from` up to its own `storage_schema_version`
///   (`from` must be strictly below the candidate version).
/// - `ResetRequired`: the candidate cannot use the existing storage; the
///   host must clear app storage on first launch of that artifact. Any
///   version relation is admitted, and the install store records a
///   pending-reset flag for the artifact until health is confirmed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StorageMigration {
    #[default]
    SameOrNewerCompatible,
    MigratableFrom(u64),
    ResetRequired,
}

impl StorageMigration {
    /// CLI/reporting label: `none`, `from:<version>`, or `reset`.
    pub fn label(self) -> String {
        match self {
            Self::SameOrNewerCompatible => "none".to_owned(),
            Self::MigratableFrom(from) => format!("from:{from}"),
            Self::ResetRequired => "reset".to_owned(),
        }
    }

    const fn is_default(self) -> bool {
        matches!(self, Self::SameOrNewerCompatible)
    }
}

fn is_default_storage_schema_version(version: &u64) -> bool {
    *version == 0
}

fn is_default_storage_migration(migration: &StorageMigration) -> bool {
    migration.is_default()
}

/// Outcome of a checked persistent-storage transition from the active
/// storage version to a candidate's declared version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageTransition {
    /// Equal versions: existing data carries unchanged.
    Carry,
    /// Declared `MigratableFrom(active_version)` upgrade.
    Migratable,
    /// Declared reset: host must clear storage on first launch.
    ResetRequired,
}

/// Check a candidate's declared storage transition against the active
/// storage version. Equal versions carry; a declared migration from exactly
/// the active version (to a strictly newer candidate version) is allowed;
/// a declared reset is always allowed. Every other relation — an undeclared
/// version jump or downgrade, or a migration source that is not the active
/// version — is rejected fail-closed.
pub fn storage_transition(
    candidate_version: u64,
    migration: StorageMigration,
    active_version: u64,
) -> Result<StorageTransition, UpdateError> {
    match migration {
        StorageMigration::ResetRequired => Ok(StorageTransition::ResetRequired),
        StorageMigration::MigratableFrom(from) => {
            if from == active_version && candidate_version > active_version {
                Ok(StorageTransition::Migratable)
            } else {
                Err(UpdateError::Incompatible(
                    "persistent storage migration source version differs from the active storage version",
                ))
            }
        }
        StorageMigration::SameOrNewerCompatible => {
            if candidate_version == active_version {
                Ok(StorageTransition::Carry)
            } else {
                Err(UpdateError::Incompatible(
                    "persistent storage version change is not declared by the candidate manifest",
                ))
            }
        }
    }
}

/// Deterministic staged-rollout bucket in `0..100` for one host/release.
///
/// Exact construction:
/// `SHA-256("NEXA-OTA-ROLLOUT-V1\0" || host_id || "\0" || app_id || "\0" ||
/// channel || "\0" || release_sequence.to_le_bytes())`, taking the first
/// eight digest bytes as a little-endian `u64` modulo 100. The host id is
/// the stable cohort source (`HostPolicy`/`RuntimeCompatibility::host_id`).
/// The bucket depends only on those inputs, so it is stable across restarts
/// and percent raises for the same release are monotonic: a host admitted
/// at `p%` stays admitted at every higher percent for that release.
pub fn rollout_bucket(host_id: &str, app_id: &str, channel: &str, release_sequence: u64) -> u8 {
    let mut input = Vec::with_capacity(host_id.len() + app_id.len() + channel.len() + 32);
    input.extend_from_slice(b"NEXA-OTA-ROLLOUT-V1\0");
    input.extend_from_slice(host_id.as_bytes());
    input.push(0);
    input.extend_from_slice(app_id.as_bytes());
    input.push(0);
    input.extend_from_slice(channel.as_bytes());
    input.push(0);
    input.extend_from_slice(&release_sequence.to_le_bytes());
    let digest = Sha256Digest::of(&input).0;
    (u64::from_le_bytes(digest[0..8].try_into().expect("eight digest bytes")) % 100) as u8
}

/// Signed cohort choice implied by the bundle manifest schema version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RolloutCohort {
    /// Historical cohort based on host/app/channel/release identifiers.
    LegacyHostRelease,
    /// App-private installation cohort, stable across release sequence changes.
    InstallV1,
}

#[cfg(unix)]
fn install_rollout_bucket(identity: &[u8; 32], app_id: &str, channel: &str) -> u8 {
    let mut hash = sha2::Sha256::new();
    hash.update(b"NEXA-OTA-INSTALL-COHORT-V1\0");
    hash.update(identity);
    for domain in [app_id, channel] {
        hash.update((domain.len() as u64).to_le_bytes());
        hash.update(domain.as_bytes());
    }
    let digest = hash.finalize();
    (u64::from_le_bytes(digest[..8].try_into().expect("eight digest bytes")) % 100) as u8
}

/// Whether `bucket` is admitted by an effective rollout percent.
/// `0` admits nobody, `100` (or an absent manifest percent) admits everybody.
pub fn rollout_admits(bucket: u8, effective_percent: u8) -> bool {
    bucket < effective_percent.min(100)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeCompatibility {
    pub host_id: String,
    pub platform: Platform,
    pub vm_abi: u32,
    pub render_contract: u16,
    pub bytecode_major: u16,
    pub bytecode_minor: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactDigest {
    pub size: u64,
    pub sha256: Sha256Digest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectionDigest {
    pub kind: u16,
    pub sha256: Sha256Digest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceDigest {
    /// Stable resource ID, not an arbitrary filesystem path.
    pub id: String,
    pub size: u64,
    pub sha256: Sha256Digest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityRequirement {
    pub id: String,
    pub abi_version: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleManifest {
    pub schema_version: u16,
    pub app_id: String,
    pub platform: Platform,
    pub channel: String,
    pub runtime: RuntimeCompatibility,
    pub release_sequence: u64,
    pub activation: ActivationPolicy,
    pub program: ArtifactDigest,
    /// Digests for every `.nxb` section except section 1 (the manifest itself).
    pub sections: Vec<SectionDigest>,
    pub resources: Vec<ResourceDigest>,
    pub required_capabilities: Vec<CapabilityRequirement>,
    /// Staged-rollout percent (`0..=100`) signed into the manifest.
    /// `None` is the legacy/absent form and admits the full cohort (100%).
    /// Serialized only when present, so pre-extension bundles decode to
    /// `None` and default manifests encode byte-identically to before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollout_percent: Option<u8>,
    /// Persistent-storage schema version this release writes. Defaults to
    /// `0` for legacy bundles; serialized only when nonzero.
    #[serde(default, skip_serializing_if = "is_default_storage_schema_version")]
    pub storage_schema_version: u64,
    /// Declared persistent-storage migration from the active version.
    /// Defaults to [`StorageMigration::SameOrNewerCompatible`]; serialized
    /// only when non-default.
    #[serde(default, skip_serializing_if = "is_default_storage_migration")]
    pub storage_migration: StorageMigration,
}

impl BundleManifest {
    /// Legacy default; callers must opt in explicitly to installation cohorts.
    pub const SCHEMA_VERSION: u16 = 1;
    pub const INSTALL_COHORT_SCHEMA_VERSION: u16 = 2;

    pub fn rollout_cohort(&self) -> Result<RolloutCohort, UpdateError> {
        match self.schema_version {
            Self::SCHEMA_VERSION => Ok(RolloutCohort::LegacyHostRelease),
            Self::INSTALL_COHORT_SCHEMA_VERSION if self.rollout_percent.is_some() => {
                Ok(RolloutCohort::InstallV1)
            }
            Self::INSTALL_COHORT_SCHEMA_VERSION => Err(UpdateError::Invalid(
                "installation cohort requires an explicit rollout percent",
            )),
            _ => Err(UpdateError::Invalid("unsupported bundle manifest version")),
        }
    }

    pub fn validate(&self) -> Result<(), UpdateError> {
        self.rollout_cohort()?;
        validate_text(
            &self.app_id,
            "application ID",
            MAX_MANIFEST_TEXT_BYTES,
            false,
        )?;
        validate_channel(&self.channel)?;
        validate_text(
            &self.runtime.host_id,
            "host ID",
            MAX_MANIFEST_TEXT_BYTES,
            false,
        )?;
        if self.release_sequence == 0 {
            return Err(UpdateError::Invalid("release sequence must be nonzero"));
        }
        if self.rollout_percent.is_some_and(|percent| percent > 100) {
            return Err(UpdateError::Invalid(
                "rollout percent must be between 0 and 100",
            ));
        }
        if let StorageMigration::MigratableFrom(from) = self.storage_migration
            && from >= self.storage_schema_version
        {
            return Err(UpdateError::Invalid(
                "storage migration source version must be below the candidate storage schema version",
            ));
        }
        if self.platform != self.runtime.platform {
            return Err(UpdateError::Incompatible(
                "bundle and host platforms differ",
            ));
        }
        if self.program.size < NXB_HEADER_SIZE as u64
            || self.program.size > MAX_PROGRAM_BYTES as u64
        {
            return Err(UpdateError::Limit("portable program size"));
        }
        if self.sections.len() > MAX_SECTION_COUNT - 1 {
            return Err(UpdateError::Limit("section digest count"));
        }
        let mut last_kind = 1u16;
        for section in &self.sections {
            if section.kind <= last_kind {
                return Err(UpdateError::Invalid(
                    "section digests must be sorted, unique, and omit manifest section 1",
                ));
            }
            last_kind = section.kind;
        }
        if self.resources.len() > MAX_RESOURCE_COUNT {
            return Err(UpdateError::Limit("resource count"));
        }
        let mut resource_total = 0u64;
        let mut previous: Option<&str> = None;
        for resource in &self.resources {
            validate_resource_id(&resource.id)?;
            if previous.is_some_and(|prev| prev >= resource.id.as_str()) {
                return Err(UpdateError::Invalid(
                    "resources must be sorted by unique ID",
                ));
            }
            previous = Some(&resource.id);
            resource_total = resource_total
                .checked_add(resource.size)
                .ok_or(UpdateError::Limit("resource byte total"))?;
            if resource_total > MAX_BUNDLE_RESOURCE_BYTES {
                return Err(UpdateError::Limit("total resource bytes"));
            }
        }
        if self.required_capabilities.len() > MAX_CAPABILITY_COUNT {
            return Err(UpdateError::Limit("capability count"));
        }
        let mut previous_cap: Option<&str> = None;
        for capability in &self.required_capabilities {
            validate_capability_id(&capability.id)?;
            if capability.abi_version == 0 {
                return Err(UpdateError::Invalid(
                    "capability ABI versions must be nonzero",
                ));
            }
            if previous_cap.is_some_and(|prev| prev >= capability.id.as_str()) {
                return Err(UpdateError::Invalid(
                    "capabilities must be sorted by unique ID",
                ));
            }
            previous_cap = Some(&capability.id);
        }
        Ok(())
    }

    /// Canonical, length-delimited signed representation. Field order is fixed
    /// and all integers are little-endian; no JSON canonicalization is needed.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, UpdateError> {
        self.validate()?;
        let mut out = Vec::with_capacity(256);
        out.extend_from_slice(b"NXB-MANIFEST\0");
        put_u16(&mut out, self.schema_version);
        put_string(&mut out, &self.app_id)?;
        out.push(self.platform.tag());
        put_string(&mut out, &self.channel)?;
        put_string(&mut out, &self.runtime.host_id)?;
        out.push(self.runtime.platform.tag());
        put_u32(&mut out, self.runtime.vm_abi);
        put_u16(&mut out, self.runtime.render_contract);
        put_u16(&mut out, self.runtime.bytecode_major);
        put_u16(&mut out, self.runtime.bytecode_minor);
        put_u64(&mut out, self.release_sequence);
        out.push(self.activation.tag());
        put_artifact(&mut out, &self.program);
        put_u32(&mut out, self.sections.len() as u32);
        for section in &self.sections {
            put_u16(&mut out, section.kind);
            out.extend_from_slice(&section.sha256.0);
        }
        put_u32(&mut out, self.resources.len() as u32);
        for resource in &self.resources {
            put_string(&mut out, &resource.id)?;
            put_artifact(
                &mut out,
                &ArtifactDigest {
                    size: resource.size,
                    sha256: resource.sha256,
                },
            );
        }
        put_u32(&mut out, self.required_capabilities.len() as u32);
        for capability in &self.required_capabilities {
            put_string(&mut out, &capability.id)?;
            put_u32(&mut out, capability.abi_version);
        }
        // Trailing optional extension section (rollout + persistent
        // storage), appended only when a field is non-default.
        //
        // The extension did not change v1's schema version. A v1 manifest
        // with all-default extension fields produces exactly the legacy
        // canonical bytes, so every pre-extension signature still verifies
        // and old bundles (whose JSON header omits the new fields, via the
        // serde defaults above) decode unchanged. The section is guarded
        // by a presence tag plus a flags byte so future decoders can skip
        // or parse it unambiguously:
        //   tag 0x01, flags (bit0 rollout present, bit1 storage version
        //   present, bit2 migration present), then in flag order:
        //   rollout_percent u8, storage_schema_version u64 LE, migration
        //   (tag u8: 1 = MigratableFrom + u64 LE from-version, 2 = Reset).
        // An old decoder meeting a non-default extension rejects the
        // unknown JSON fields / longer payload fail-closed rather than
        // silently ignoring a rollout or storage constraint.
        let migration_is_default = self.storage_migration.is_default();
        if self.rollout_percent.is_some()
            || self.storage_schema_version != 0
            || !migration_is_default
        {
            out.push(0x01);
            let mut flags = 0u8;
            if self.rollout_percent.is_some() {
                flags |= 0x01;
            }
            if self.storage_schema_version != 0 {
                flags |= 0x02;
            }
            if !migration_is_default {
                flags |= 0x04;
            }
            out.push(flags);
            if let Some(percent) = self.rollout_percent {
                out.push(percent);
            }
            if self.storage_schema_version != 0 {
                put_u64(&mut out, self.storage_schema_version);
            }
            if !migration_is_default {
                match self.storage_migration {
                    StorageMigration::MigratableFrom(from) => {
                        out.push(1);
                        put_u64(&mut out, from);
                    }
                    StorageMigration::ResetRequired => out.push(2),
                    StorageMigration::SameOrNewerCompatible => {
                        unreachable!("default migration is excluded above")
                    }
                }
            }
        }
        Ok(out)
    }

    /// Historical v1 bucket for `host_id` on this manifest's
    /// app/channel/release. This is not an installation-cohort evaluation.
    /// See [`rollout_bucket`] for the exact hash.
    pub fn rollout_bucket_for(&self, host_id: &str) -> u8 {
        rollout_bucket(host_id, &self.app_id, &self.channel, self.release_sequence)
    }

    /// Effective rollout percent: an absent manifest percent admits 100%.
    pub fn effective_rollout_percent(&self) -> u8 {
        self.rollout_percent.unwrap_or(100)
    }

    /// Legacy host-only admission. Installation-cohort manifests require an
    /// app-private store identity; this helper does not admit them.
    pub fn admits_rollout_host(&self, host_id: &str) -> bool {
        matches!(self.rollout_cohort(), Ok(RolloutCohort::LegacyHostRelease))
            && rollout_admits(
                self.rollout_bucket_for(host_id),
                self.effective_rollout_percent(),
            )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedBundleManifest {
    pub key_id: String,
    pub manifest: BundleManifest,
    pub signature: [u8; 64],
}

pub fn sign_bundle_manifest(
    key_id: impl Into<String>,
    manifest: BundleManifest,
    key: &SigningKey,
) -> Result<SignedBundleManifest, UpdateError> {
    let key_id = key_id.into();
    validate_key_id(&key_id)?;
    let payload = bundle_signing_payload(&key_id, &manifest)?;
    let signature = key.sign(&payload).to_bytes();
    Ok(SignedBundleManifest {
        key_id,
        manifest,
        signature,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleArtifact {
    pub signed_manifest: SignedBundleManifest,
    pub program_bytes: Vec<u8>,
    pub resources: BTreeMap<String, Vec<u8>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BundleArtifactHeader {
    schema_version: u16,
    key_id: String,
    manifest: BundleManifest,
    signature: Vec<u8>,
}

impl BundleArtifact {
    /// Encodes one complete signed local bundle. The signed canonical manifest
    /// covers the program/resource digests; the envelope is bounded and
    /// versioned independently from `.nxb`.
    pub fn encode(&self) -> Result<Vec<u8>, UpdateError> {
        validate_artifact_payload(
            &self.signed_manifest.manifest,
            &self.program_bytes,
            &self.resources,
        )?;
        let header = BundleArtifactHeader {
            schema_version: 1,
            key_id: self.signed_manifest.key_id.clone(),
            manifest: self.signed_manifest.manifest.clone(),
            signature: self.signed_manifest.signature.to_vec(),
        };
        let header = serde_json::to_vec(&header)
            .map_err(|_| UpdateError::Invalid("bundle artifact header encoding"))?;
        if header.len() > MAX_BUNDLE_HEADER_BYTES {
            return Err(UpdateError::Limit("bundle artifact header bytes"));
        }
        let mut total = BUNDLE_ARTIFACT_MAGIC
            .len()
            .checked_add(4 + 8 + 4)
            .and_then(|value| value.checked_add(header.len()))
            .and_then(|value| value.checked_add(self.program_bytes.len()))
            .ok_or(UpdateError::Limit("bundle artifact size"))?;
        for (id, bytes) in &self.resources {
            validate_resource_id(id)?;
            if id.len() > u16::MAX as usize {
                return Err(UpdateError::Limit("bundle artifact resource ID"));
            }
            total = total
                .checked_add(2 + 8)
                .and_then(|value| value.checked_add(id.len()))
                .and_then(|value| value.checked_add(bytes.len()))
                .ok_or(UpdateError::Limit("bundle artifact size"))?;
        }
        if total > MAX_BUNDLE_ARTIFACT_BYTES {
            return Err(UpdateError::Limit("bundle artifact size"));
        }
        let mut output = Vec::with_capacity(total);
        output.extend_from_slice(BUNDLE_ARTIFACT_MAGIC);
        output.extend_from_slice(&(header.len() as u32).to_le_bytes());
        output.extend_from_slice(&(self.program_bytes.len() as u64).to_le_bytes());
        output.extend_from_slice(&(self.resources.len() as u32).to_le_bytes());
        output.extend_from_slice(&header);
        output.extend_from_slice(&self.program_bytes);
        for (id, bytes) in &self.resources {
            output.extend_from_slice(&(id.len() as u16).to_le_bytes());
            output.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
            output.extend_from_slice(id.as_bytes());
            output.extend_from_slice(bytes);
        }
        Ok(output)
    }

    /// Decodes and validates the bounded envelope, portable program, resource
    /// set, and content digests. Signature and host checks remain in
    /// [`verify_bundle`].
    pub fn decode(bytes: &[u8]) -> Result<Self, UpdateError> {
        if bytes.len() > MAX_BUNDLE_ARTIFACT_BYTES {
            return Err(UpdateError::Limit("bundle artifact size"));
        }
        let mut reader = ArtifactReader::new(bytes);
        if reader.take(BUNDLE_ARTIFACT_MAGIC.len(), "bundle artifact magic")?
            != BUNDLE_ARTIFACT_MAGIC
        {
            return Err(UpdateError::Invalid("bundle artifact magic"));
        }
        let header_len = reader.u32("bundle artifact header length")? as usize;
        let program_len = usize::try_from(reader.u64("bundle artifact program length")?)
            .map_err(|_| UpdateError::Limit("bundle artifact program length"))?;
        let resource_count = reader.u32("bundle artifact resource count")? as usize;
        if header_len > MAX_BUNDLE_HEADER_BYTES {
            return Err(UpdateError::Limit("bundle artifact header bytes"));
        }
        if program_len > MAX_PROGRAM_BYTES {
            return Err(UpdateError::Limit("bundle artifact program bytes"));
        }
        if resource_count > MAX_RESOURCE_COUNT {
            return Err(UpdateError::Limit("bundle artifact resource count"));
        }
        let header_bytes = reader.take(header_len, "bundle artifact header")?;
        let header: BundleArtifactHeader = serde_json::from_slice(header_bytes)
            .map_err(|_| UpdateError::Invalid("bundle artifact header"))?;
        if header.schema_version != 1 || header.signature.len() != 64 {
            return Err(UpdateError::Invalid(
                "bundle artifact envelope version or signature",
            ));
        }
        validate_key_id(&header.key_id)?;
        header.manifest.validate()?;
        if program_len as u64 != header.manifest.program.size {
            return Err(UpdateError::Invalid(
                "bundle program byte length differs from manifest",
            ));
        }
        if resource_count != header.manifest.resources.len() {
            return Err(UpdateError::Invalid(
                "resource set differs from signed manifest",
            ));
        }
        let signature: [u8; 64] = header
            .signature
            .try_into()
            .map_err(|_| UpdateError::Invalid("bundle artifact signature length"))?;
        let program = reader.take(program_len, "bundle artifact program")?;
        let mut resource_slices = Vec::new();
        resource_slices
            .try_reserve_exact(resource_count)
            .map_err(|_| UpdateError::Limit("bundle artifact resource index allocation"))?;
        let mut previous_resource_id = None::<&str>;
        for expected in &header.manifest.resources {
            let id_len = reader.u16("bundle artifact resource ID length")? as usize;
            let byte_len = usize::try_from(reader.u64("bundle artifact resource length")?)
                .map_err(|_| UpdateError::Limit("bundle artifact resource length"))?;
            if id_len > MAX_RESOURCE_ID_BYTES || byte_len > MAX_BUNDLE_RESOURCE_BYTES as usize {
                return Err(UpdateError::Limit("bundle artifact resource"));
            }
            let id = std::str::from_utf8(reader.take(id_len, "bundle artifact resource ID")?)
                .map_err(|_| UpdateError::Invalid("bundle artifact resource ID UTF-8"))?;
            validate_resource_id(id)?;
            // Preserve explicit rejection of duplicate or unsorted wire IDs.
            if previous_resource_id.is_some_and(|prev| prev >= id) {
                return Err(UpdateError::Invalid(
                    "bundle artifact resources must be strictly increasing",
                ));
            }
            previous_resource_id = Some(id);
            if id != expected.id.as_str() {
                return Err(UpdateError::Invalid(
                    "resource set differs from signed manifest",
                ));
            }
            if byte_len as u64 != expected.size {
                return Err(UpdateError::Invalid(
                    "resource byte length differs from signed size",
                ));
            }
            let data = reader.take(byte_len, "bundle artifact resource bytes")?;
            resource_slices.push((id, data));
        }
        if !reader.is_empty() {
            return Err(UpdateError::Invalid("trailing bundle artifact bytes"));
        }
        // Only a complete, manifest-shaped envelope is copied. Large input
        // buffers use fallible allocation and no unchecked growth.
        let program_bytes = copy_artifact_bytes(program)?;
        let resources = resource_slices
            .into_iter()
            .map(|(id, data)| Ok((id.to_owned(), copy_artifact_bytes(data)?)))
            .collect::<Result<BTreeMap<_, _>, UpdateError>>()?;
        validate_artifact_payload(&header.manifest, &program_bytes, &resources)?;
        Ok(Self {
            signed_manifest: SignedBundleManifest {
                key_id: header.key_id,
                manifest: header.manifest,
                signature,
            },
            program_bytes,
            resources,
        })
    }
}

fn copy_artifact_bytes(data: &[u8]) -> Result<Vec<u8>, UpdateError> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(data.len())
        .map_err(|_| UpdateError::Limit("bundle artifact payload allocation"))?;
    bytes.extend_from_slice(data);
    Ok(bytes)
}

fn validate_artifact_payload(
    manifest: &BundleManifest,
    program_bytes: &[u8],
    resources: &BTreeMap<String, Vec<u8>>,
) -> Result<(), UpdateError> {
    manifest.validate()?;
    if program_bytes.len() as u64 != manifest.program.size {
        return Err(UpdateError::Invalid(
            "bundle program byte length differs from manifest",
        ));
    }
    if Sha256Digest::of(program_bytes) != manifest.program.sha256 {
        return Err(UpdateError::DigestMismatch("portable program"));
    }
    let program = PortableProgram::decode(program_bytes).map_err(UpdateError::PortableProgram)?;
    if !section_digests_match(&program, &manifest.sections) {
        return Err(UpdateError::Invalid(
            "bundle section digests differ from program",
        ));
    }
    verify_resources(&manifest.resources, resources)
}

struct ArtifactReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> ArtifactReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn take(&mut self, length: usize, part: &'static str) -> Result<&'a [u8], UpdateError> {
        let end = self
            .offset
            .checked_add(length)
            .ok_or(UpdateError::Limit("bundle artifact offset"))?;
        let slice = self
            .bytes
            .get(self.offset..end)
            .ok_or(UpdateError::Truncated(part))?;
        self.offset = end;
        Ok(slice)
    }

    fn u16(&mut self, part: &'static str) -> Result<u16, UpdateError> {
        let bytes = self.take(2, part)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self, part: &'static str) -> Result<u32, UpdateError> {
        let bytes = self.take(4, part)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self, part: &'static str) -> Result<u64, UpdateError> {
        let bytes = self.take(8, part)?;
        Ok(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    fn is_empty(&self) -> bool {
        self.offset == self.bytes.len()
    }
}

#[derive(Clone, Debug)]
pub struct TrustedBundleKey {
    pub id: String,
    pub key: VerifyingKey,
    pub valid_from_sequence: u64,
    /// Inclusive sequence at which this key stops being accepted.
    pub revoked_at_sequence: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct HostPolicy {
    pub app_id: String,
    pub platform: Platform,
    pub channel: String,
    pub runtime: RuntimeCompatibility,
    pub minimum_release_sequence: u64,
    pub allowed_capabilities: BTreeMap<String, u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedBundle {
    pub release_sequence: u64,
    pub manifest_digest: Sha256Digest,
    pub program_digest: Sha256Digest,
    /// Signed staged-rollout percent (`None` = absent/100%).
    pub rollout_percent: Option<u8>,
    /// The signed cohort derivation, never an installation identity.
    pub rollout_cohort: RolloutCohort,
    /// Signed persistent-storage schema version of this release.
    pub storage_schema_version: u64,
    /// Signed persistent-storage migration declaration of this release.
    pub storage_migration: StorageMigration,
}

/// Verify signature, runtime compatibility, capability subset, program bytes,
/// section digests, and exact resource payloads before any staging/activation.
pub fn verify_bundle(
    signed: &SignedBundleManifest,
    trusted_keys: &[TrustedBundleKey],
    host: &HostPolicy,
    program_bytes: &[u8],
    resources: &BTreeMap<String, Vec<u8>>,
) -> Result<VerifiedBundle, UpdateError> {
    signed.manifest.validate()?;
    let key = trusted_keys
        .iter()
        .find(|key| key.id == signed.key_id)
        .ok_or(UpdateError::UntrustedKey)?;
    let sequence = signed.manifest.release_sequence;
    if sequence < key.valid_from_sequence
        || key.revoked_at_sequence.is_some_and(|at| sequence >= at)
    {
        return Err(UpdateError::KeyNotValidForSequence);
    }
    let payload = bundle_signing_payload(&signed.key_id, &signed.manifest)?;
    let signature = Signature::from_bytes(&signed.signature);
    key.key
        .verify_strict(&payload, &signature)
        .map_err(|_| UpdateError::SignatureInvalid)?;
    verify_compatibility(&signed.manifest, host)?;
    if sequence <= host.minimum_release_sequence {
        return Err(UpdateError::Rollback("release sequence"));
    }
    for requirement in &signed.manifest.required_capabilities {
        match host.allowed_capabilities.get(&requirement.id) {
            Some(version) if *version == requirement.abi_version => (),
            _ => return Err(UpdateError::CapabilityDenied(requirement.id.clone())),
        }
    }
    if program_bytes.len() as u64 != signed.manifest.program.size {
        return Err(UpdateError::Invalid(
            "program byte length differs from signed size",
        ));
    }
    if Sha256Digest::of(program_bytes) != signed.manifest.program.sha256 {
        return Err(UpdateError::DigestMismatch("portable program"));
    }
    let program = PortableProgram::decode(program_bytes).map_err(UpdateError::PortableProgram)?;
    if signed.manifest.runtime.bytecode_major != NXB_MAJOR {
        return Err(UpdateError::Incompatible(".nxb format version"));
    }
    if program.manifest.app_identity != signed.manifest.app_id {
        return Err(UpdateError::Incompatible("portable program identity"));
    }
    if program.manifest.minimum_runtime_abi > signed.manifest.runtime.vm_abi {
        return Err(UpdateError::Incompatible("minimum runtime ABI"));
    }
    if program.manifest.semantic_contract_version
        != u32::from(signed.manifest.runtime.render_contract)
    {
        return Err(UpdateError::Incompatible("component contract version"));
    }
    if program.capabilities.len() != signed.manifest.required_capabilities.len()
        || program.capabilities.iter().any(|program_capability| {
            !signed
                .manifest
                .required_capabilities
                .iter()
                .any(|signed_capability| {
                    signed_capability.id == program_capability.stable_id
                        && signed_capability.abi_version == program_capability.abi_version
                })
        })
    {
        return Err(UpdateError::Invalid(
            "signed capability set differs from portable program",
        ));
    }
    if !section_digests_match(&program, &signed.manifest.sections) {
        return Err(UpdateError::Invalid(
            "external section digests differ from the embedded manifest",
        ));
    }
    // Bind render-program resource descriptors to the signed payload table
    // before staging rather than leaving this incompatibility for the native
    // host's mount step. Legacy supplemental signed resources may remain,
    // but no declared resource can be absent or differ in length or digest.
    for descriptor in &program.resources {
        let id = format!("resource-{}", descriptor.id.0);
        let index = signed
            .manifest
            .resources
            .binary_search_by(|resource| resource.id.as_str().cmp(id.as_str()))
            .map_err(|_| {
                UpdateError::Invalid("portable program resource is missing from signed bundle")
            })?;
        let signed_resource = &signed.manifest.resources[index];
        if signed_resource.size != descriptor.byte_length {
            return Err(UpdateError::Invalid(
                "signed resource byte length differs from portable program descriptor",
            ));
        }
        if signed_resource.sha256.0 != descriptor.sha256 {
            return Err(UpdateError::DigestMismatch("portable program resource"));
        }
    }
    verify_resources(&signed.manifest.resources, resources)?;
    let manifest_digest = Sha256Digest::of(&payload);
    Ok(VerifiedBundle {
        release_sequence: sequence,
        manifest_digest,
        program_digest: signed.manifest.program.sha256,
        rollout_percent: signed.manifest.rollout_percent,
        rollout_cohort: signed.manifest.rollout_cohort()?,
        storage_schema_version: signed.manifest.storage_schema_version,
        storage_migration: signed.manifest.storage_migration,
    })
}

fn section_digests_match(program: &PortableProgram, expected: &[SectionDigest]) -> bool {
    let actual = &program.manifest.section_digests;
    actual.len() == expected.len()
        && actual.iter().zip(expected).all(|(actual, expected)| {
            actual.kind == expected.kind && actual.sha256 == expected.sha256.0
        })
}

fn verify_compatibility(manifest: &BundleManifest, host: &HostPolicy) -> Result<(), UpdateError> {
    if manifest.app_id != host.app_id {
        return Err(UpdateError::Incompatible("application identity"));
    }
    if manifest.platform != host.platform || manifest.runtime.platform != host.platform {
        return Err(UpdateError::Incompatible("platform"));
    }
    if manifest.channel != host.channel {
        return Err(UpdateError::Incompatible("release channel"));
    }
    if manifest.runtime != host.runtime {
        return Err(UpdateError::Incompatible(
            "runtime compatibility identifier",
        ));
    }
    Ok(())
}

fn verify_resources(
    expected: &[ResourceDigest],
    actual: &BTreeMap<String, Vec<u8>>,
) -> Result<(), UpdateError> {
    if actual.len() != expected.len() {
        return Err(UpdateError::Invalid(
            "resource set differs from signed manifest",
        ));
    }
    for item in expected {
        let bytes = actual
            .get(&item.id)
            .ok_or(UpdateError::Invalid("signed resource is missing"))?;
        if bytes.len() as u64 != item.size {
            return Err(UpdateError::Invalid(
                "resource byte length differs from signed size",
            ));
        }
        if Sha256Digest::of(bytes) != item.sha256 {
            return Err(UpdateError::DigestMismatch("resource"));
        }
    }
    Ok(())
}

fn bundle_signing_payload(key_id: &str, manifest: &BundleManifest) -> Result<Vec<u8>, UpdateError> {
    validate_key_id(key_id)?;
    let canonical = manifest.canonical_bytes()?;
    let mut payload = Vec::with_capacity(BUNDLE_DOMAIN.len() + key_id.len() + canonical.len() + 4);
    payload.extend_from_slice(BUNDLE_DOMAIN);
    put_string(&mut payload, key_id)?;
    payload.extend_from_slice(&canonical);
    Ok(payload)
}

// -- TUF-shaped offline metadata validation ---------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MetadataRole {
    Root,
    Targets,
    Snapshot,
    Timestamp,
}

impl MetadataRole {
    const fn tag(self) -> u8 {
        match self {
            Self::Root => 1,
            Self::Targets => 2,
            Self::Snapshot => 3,
            Self::Timestamp => 4,
        }
    }
    const fn name(self) -> &'static str {
        match self {
            Self::Root => "root",
            Self::Targets => "targets",
            Self::Snapshot => "snapshot",
            Self::Timestamp => "timestamp",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleKey {
    pub id: String,
    pub public_key: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleThreshold {
    pub role: MetadataRole,
    pub key_ids: Vec<String>,
    pub threshold: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleSignature {
    pub key_id: String,
    pub signature: [u8; 64],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleMetadata {
    pub role: MetadataRole,
    pub version: u64,
    pub expires_at_unix: i64,
    /// Type-specific canonical opaque fields whose interpretation belongs to
    /// the targets/snapshot/timestamp coordinator.
    pub payload: Vec<u8>,
}

impl RoleMetadata {
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, UpdateError> {
        if self.version == 0 {
            return Err(UpdateError::Invalid("metadata version must be nonzero"));
        }
        if self.expires_at_unix <= 0 {
            return Err(UpdateError::Invalid(
                "metadata expiry must be a positive Unix timestamp",
            ));
        }
        if self.payload.len() > 1024 * 1024 {
            return Err(UpdateError::Limit("role metadata payload"));
        }
        let mut out = Vec::with_capacity(32 + self.payload.len());
        out.extend_from_slice(b"NXB-ROLE\0");
        out.push(self.role.tag());
        put_u64(&mut out, self.version);
        put_i64(&mut out, self.expires_at_unix);
        put_u32(&mut out, self.payload.len() as u32);
        out.extend_from_slice(&self.payload);
        Ok(out)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedRoleMetadata {
    pub metadata: RoleMetadata,
    pub signatures: Vec<RoleSignature>,
}

pub fn sign_role_metadata(
    metadata: RoleMetadata,
    key_id: impl Into<String>,
    key: &SigningKey,
) -> Result<SignedRoleMetadata, UpdateError> {
    let key_id = key_id.into();
    validate_key_id(&key_id)?;
    let bytes = role_signing_payload(&metadata)?;
    Ok(SignedRoleMetadata {
        metadata,
        signatures: vec![RoleSignature {
            key_id,
            signature: key.sign(&bytes).to_bytes(),
        }],
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedRoot {
    pub version: u64,
    pub keys: Vec<RoleKey>,
    pub thresholds: Vec<RoleThreshold>,
}

impl TrustedRoot {
    pub fn validate(&self) -> Result<(), UpdateError> {
        if self.version == 0 {
            return Err(UpdateError::Invalid("root version must be nonzero"));
        }
        if self.keys.len() > MAX_METADATA_KEYS {
            return Err(UpdateError::Limit("metadata key count"));
        }
        let mut keys = BTreeSet::new();
        for key in &self.keys {
            validate_key_id(&key.id)?;
            if !keys.insert(key.id.as_str()) {
                return Err(UpdateError::Invalid("duplicate root key ID"));
            }
            VerifyingKey::from_bytes(&key.public_key)
                .map_err(|_| UpdateError::Invalid("invalid root public key"))?;
        }
        let mut roles = BTreeSet::new();
        for role in &self.thresholds {
            if !roles.insert(role.role)
                || role.threshold == 0
                || role.threshold as usize > role.key_ids.len()
                || role.key_ids.len() > MAX_METADATA_KEYS
            {
                return Err(UpdateError::Invalid("invalid role threshold"));
            }
            let mut ids = BTreeSet::new();
            for id in &role.key_ids {
                if !ids.insert(id.as_str()) || !keys.contains(id.as_str()) {
                    return Err(UpdateError::Invalid(
                        "role references duplicate or unknown key",
                    ));
                }
            }
        }
        if MetadataRole::ALL.iter().any(|role| !roles.contains(role)) {
            return Err(UpdateError::Invalid("root omits a metadata role"));
        }
        Ok(())
    }
}

impl MetadataRole {
    const ALL: &'static [Self] = &[Self::Root, Self::Targets, Self::Snapshot, Self::Timestamp];
}

/// Verify a single signed role against a trusted root, expiry and rollback floor.
/// The caller still has to validate the payload's role-specific references.
pub fn verify_role_metadata(
    signed: &SignedRoleMetadata,
    root: &TrustedRoot,
    now_unix: i64,
    minimum_version: u64,
) -> Result<(), UpdateError> {
    root.validate()?;
    if signed.signatures.len() > MAX_ROLE_SIGNATURES {
        return Err(UpdateError::Limit("role signature count"));
    }
    if signed.metadata.expires_at_unix <= now_unix {
        return Err(UpdateError::Expired(signed.metadata.role.name()));
    }
    if signed.metadata.version <= minimum_version {
        return Err(UpdateError::Rollback(signed.metadata.role.name()));
    }
    let policy = root
        .thresholds
        .iter()
        .find(|entry| entry.role == signed.metadata.role)
        .ok_or(UpdateError::Invalid("missing root role policy"))?;
    let allowed = policy
        .key_ids
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let keys = root
        .keys
        .iter()
        .map(|key| (key.id.as_str(), key))
        .collect::<BTreeMap<_, _>>();
    let payload = role_signing_payload(&signed.metadata)?;
    let mut verified = BTreeSet::new();
    for signature in &signed.signatures {
        if !allowed.contains(signature.key_id.as_str())
            || !verified.insert(signature.key_id.as_str())
        {
            continue;
        }
        let key = keys
            .get(signature.key_id.as_str())
            .ok_or(UpdateError::UntrustedKey)?;
        let key = VerifyingKey::from_bytes(&key.public_key)
            .map_err(|_| UpdateError::Invalid("invalid role public key"))?;
        if key
            .verify_strict(&payload, &Signature::from_bytes(&signature.signature))
            .is_ok()
        {
            continue;
        }
        verified.remove(signature.key_id.as_str());
    }
    if verified.len() < policy.threshold as usize {
        return Err(UpdateError::ThresholdNotMet(signed.metadata.role.name()));
    }
    Ok(())
}

/// A helper for binding timestamp -> snapshot -> targets -> bundle manifest.
/// Metadata payloads are SHA-256 digests of the next role's canonical bytes;
/// role-specific parsers must validate the associated version fields.
pub fn verify_metadata_link(
    parent: &RoleMetadata,
    child: &RoleMetadata,
    expected_role: MetadataRole,
    expected_version: u64,
) -> Result<(), UpdateError> {
    if parent.role.tag() <= child.role.tag()
        || child.role != expected_role
        || child.version != expected_version
    {
        return Err(UpdateError::Invalid("metadata role/version chain mismatch"));
    }
    let child_bytes = child.canonical_bytes()?;
    if parent.payload.as_slice() != Sha256Digest::of(&child_bytes).0.as_slice() {
        return Err(UpdateError::DigestMismatch("role metadata link"));
    }
    Ok(())
}

fn role_signing_payload(metadata: &RoleMetadata) -> Result<Vec<u8>, UpdateError> {
    let canonical = metadata.canonical_bytes()?;
    let mut bytes = Vec::with_capacity(ROLE_DOMAIN.len() + canonical.len());
    bytes.extend_from_slice(ROLE_DOMAIN);
    bytes.extend_from_slice(&canonical);
    Ok(bytes)
}

fn validate_text(
    value: &str,
    label: &'static str,
    max: usize,
    allow_empty: bool,
) -> Result<(), UpdateError> {
    if value.len() > max {
        return Err(UpdateError::Limit(label));
    }
    if (!allow_empty && value.is_empty()) || value.bytes().any(|b| b == 0 || b.is_ascii_control()) {
        return Err(UpdateError::Invalid(label));
    }
    Ok(())
}

fn validate_channel(channel: &str) -> Result<(), UpdateError> {
    validate_text(channel, "release channel", MAX_MANIFEST_TEXT_BYTES, false)?;
    if !channel
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(UpdateError::Invalid(
            "release channel must be lowercase ASCII",
        ));
    }
    Ok(())
}

fn validate_resource_id(id: &str) -> Result<(), UpdateError> {
    validate_text(id, "resource ID", MAX_RESOURCE_ID_BYTES, false)?;
    if id.starts_with('/')
        || id.contains('\\')
        || id
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(UpdateError::Invalid(
            "resource ID must be a normalized relative identifier",
        ));
    }
    Ok(())
}

fn validate_capability_id(id: &str) -> Result<(), UpdateError> {
    validate_text(id, "capability ID", MAX_CAPABILITY_ID_BYTES, false)?;
    if !id.bytes().all(|b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_' | b':')
    }) {
        return Err(UpdateError::Invalid(
            "capability ID must be lowercase ASCII",
        ));
    }
    Ok(())
}

fn validate_key_id(id: &str) -> Result<(), UpdateError> {
    validate_text(id, "key ID", 128, false)?;
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(UpdateError::Invalid("key ID must be ASCII"));
    }
    Ok(())
}

fn put_string(out: &mut Vec<u8>, value: &str) -> Result<(), UpdateError> {
    let len =
        u16::try_from(value.len()).map_err(|_| UpdateError::Limit("metadata string length"))?;
    put_u16(out, len);
    out.extend_from_slice(value.as_bytes());
    Ok(())
}
fn put_artifact(out: &mut Vec<u8>, artifact: &ArtifactDigest) {
    put_u64(out, artifact.size);
    out.extend_from_slice(&artifact.sha256.0);
}
fn put_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}
fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}
fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}
fn put_i64(out: &mut Vec<u8>, value: i64) {
    out.extend_from_slice(&value.to_le_bytes());
}
#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tuf_verification_rejects_unparseable_trusted_root() {
        let scratch = tempfile::tempdir().unwrap();
        let metadata_url = url::Url::from_directory_path(&scratch).unwrap();
        let target_url = metadata_url.clone();
        let datastore = scratch.path().join("datastore");
        std::fs::create_dir_all(&datastore).unwrap();
        let result = verify_tuf_bundle_target(
            b"not TUF JSON",
            metadata_url,
            target_url,
            &datastore,
            "application.nxota",
        )
        .await;
        assert!(matches!(result, Err(UpdateError::Tuf(_))));
    }

    #[tokio::test]
    async fn tuf_verification_rejects_plain_http_urls_before_fetch() {
        let result = verify_tuf_bundle_target(
            b"not read because URL scheme is rejected first",
            url::Url::parse("http://example.invalid/metadata/").unwrap(),
            url::Url::parse("https://example.invalid/targets/").unwrap(),
            "/nonexistent/rollback-state",
            "bundle.nxota",
        )
        .await;
        assert!(matches!(
            result,
            Err(UpdateError::Invalid(
                "TUF repository URLs must use HTTPS (HTTP is forbidden)"
            ))
        ));
    }

    #[tokio::test]
    async fn tuf_root_size_is_capped_before_parsing_or_fetching() {
        let scratch = tempfile::tempdir().unwrap();
        let base = url::Url::from_directory_path(&scratch).unwrap();
        let result = verify_tuf_bundle_target(
            &vec![b' '; MAX_TUF_ROOT_BYTES + 1],
            base.clone(),
            base,
            scratch.path().join("datastore"),
            "application.nxota",
        )
        .await;
        assert!(matches!(
            result,
            Err(UpdateError::Limit("TUF trusted root bytes"))
        ));
    }

    #[tokio::test]
    async fn tuf_collection_respects_maximum_and_propagates_final_integrity_result() {
        use futures::stream;
        let complete = stream::iter([Ok::<_, &str>(&b"one"[..]), Ok(&b"two"[..])]);
        assert_eq!(collect_tuf_target(complete, 6).await.unwrap(), b"onetwo");

        let shorter = stream::iter([Ok::<_, &str>(&b"one"[..])]);
        assert_eq!(collect_tuf_target(shorter, 6).await.unwrap(), b"one");

        let exceeds = stream::iter([Ok::<_, &str>(&b"one"[..]), Ok(&b"two"[..])]);
        assert!(matches!(
            collect_tuf_target(exceeds, 5).await,
            Err(UpdateError::Limit("TUF bundle target bytes"))
        ));

        let verification_failed = stream::iter([
            Ok(&b"one"[..]),
            Err("digest verification did not complete successfully"),
        ]);
        assert!(matches!(
            collect_tuf_target(verification_failed, 3).await,
            Err(UpdateError::Tuf(_))
        ));
    }

    #[test]
    fn tuf_target_size_cap_matches_bundle_artifact_limit() {
        assert!(validate_tuf_target_size(MAX_BUNDLE_ARTIFACT_BYTES as u64).is_ok());
        assert!(matches!(
            validate_tuf_target_size(MAX_BUNDLE_ARTIFACT_BYTES as u64 + 1),
            Err(UpdateError::Limit("TUF bundle target bytes"))
        ));
    }

    fn signing_key(seed: u8) -> SigningKey {
        SigningKey::from_bytes(&[seed; 32])
    }

    fn runtime() -> RuntimeCompatibility {
        RuntimeCompatibility {
            host_id: "host-abc".into(),
            platform: Platform::Ios,
            vm_abi: 1,
            render_contract: 1,
            bytecode_major: 1,
            bytecode_minor: 0,
        }
    }

    fn sample_nxb() -> (Vec<u8>, Vec<SectionDigest>) {
        sample_nxb_with_capabilities(vec![])
    }

    fn sample_nxb_with_capabilities(
        capabilities: Vec<nexa_program::CapabilityDescriptor>,
    ) -> (Vec<u8>, Vec<SectionDigest>) {
        let portable = PortableProgram {
            manifest: nexa_program::Manifest {
                app_identity: "dev.nexa.sample".into(),
                minimum_runtime_abi: 1,
                semantic_contract_version: 1,
                section_digests: vec![],
            },
            types_and_constants: nexa_program::TypesAndConstants {
                types: vec![],
                constants: vec![],
            },
            state_schema: nexa_program::StateSchema {
                slots: vec![],
                bindings: vec![],
            },
            templates: vec![],
            functions: vec![],
            capabilities,
            resources: vec![],
            source_map: None,
            extensions: vec![],
        };
        let bytes = portable.encode().unwrap();
        let decoded = PortableProgram::decode(&bytes).unwrap();
        let sections = decoded
            .manifest
            .section_digests
            .into_iter()
            .map(|digest| SectionDigest {
                kind: digest.kind,
                sha256: Sha256Digest(digest.sha256),
            })
            .collect();
        (bytes, sections)
    }

    fn sample_manifest(program: &[u8], sections: Vec<SectionDigest>) -> BundleManifest {
        BundleManifest {
            schema_version: BundleManifest::SCHEMA_VERSION,
            app_id: "dev.nexa.sample".into(),
            platform: Platform::Ios,
            channel: "production".into(),
            runtime: runtime(),
            release_sequence: 4,
            activation: ActivationPolicy::NextLaunch,
            program: ArtifactDigest {
                size: program.len() as u64,
                sha256: Sha256Digest::of(program),
            },
            sections,
            resources: vec![],
            required_capabilities: vec![],
            rollout_percent: None,
            storage_schema_version: 0,
            storage_migration: StorageMigration::SameOrNewerCompatible,
        }
    }

    fn host() -> HostPolicy {
        HostPolicy {
            app_id: "dev.nexa.sample".into(),
            platform: Platform::Ios,
            channel: "production".into(),
            runtime: runtime(),
            minimum_release_sequence: 3,
            allowed_capabilities: BTreeMap::new(),
        }
    }

    #[test]
    fn bundle_signing_and_verification_checks_all_integrity_and_compatibility() {
        let (program, sections) = sample_nxb();
        let key = signing_key(7);
        let signed =
            sign_bundle_manifest("release-1", sample_manifest(&program, sections), &key).unwrap();
        let trusted = vec![TrustedBundleKey {
            id: "release-1".into(),
            key: key.verifying_key(),
            valid_from_sequence: 1,
            revoked_at_sequence: None,
        }];
        let verified =
            verify_bundle(&signed, &trusted, &host(), &program, &BTreeMap::new()).unwrap();
        assert_eq!(verified.release_sequence, 4);
        let mut tampered = program.clone();
        tampered[program.len() - 1] ^= 1;
        assert!(matches!(
            verify_bundle(&signed, &trusted, &host(), &tampered, &BTreeMap::new()),
            Err(UpdateError::DigestMismatch("portable program"))
        ));
        let mut incompatible = host();
        incompatible.runtime.vm_abi += 1;
        assert!(matches!(
            verify_bundle(&signed, &trusted, &incompatible, &program, &BTreeMap::new()),
            Err(UpdateError::Incompatible(_))
        ));
    }

    #[test]
    fn bundle_key_rotation_enforces_valid_from_and_inclusive_revocation_sequences() {
        let (program, sections) = sample_nxb();
        let mut old_manifest = sample_manifest(&program, sections.clone());
        old_manifest.release_sequence = 4;
        let old_key = signing_key(71);
        let old_signed = sign_bundle_manifest("release-old", old_manifest, &old_key).unwrap();

        let mut revoked_manifest = sample_manifest(&program, sections.clone());
        revoked_manifest.release_sequence = 5;
        let revoked_signed =
            sign_bundle_manifest("release-old", revoked_manifest, &old_key).unwrap();

        let mut new_manifest = sample_manifest(&program, sections.clone());
        new_manifest.release_sequence = 5;
        let new_key = signing_key(72);
        let new_signed = sign_bundle_manifest("release-new", new_manifest, &new_key).unwrap();

        let trusted = vec![
            TrustedBundleKey {
                id: "release-old".into(),
                key: old_key.verifying_key(),
                valid_from_sequence: 1,
                revoked_at_sequence: Some(5),
            },
            TrustedBundleKey {
                id: "release-new".into(),
                key: new_key.verifying_key(),
                valid_from_sequence: 5,
                revoked_at_sequence: None,
            },
        ];

        assert!(verify_bundle(&old_signed, &trusted, &host(), &program, &BTreeMap::new()).is_ok());
        assert!(matches!(
            verify_bundle(
                &revoked_signed,
                &trusted,
                &host(),
                &program,
                &BTreeMap::new()
            ),
            Err(UpdateError::KeyNotValidForSequence)
        ));
        assert!(matches!(
            verify_bundle(&new_signed, &trusted, &host(), &program, &BTreeMap::new()),
            Ok(VerifiedBundle {
                release_sequence: 5,
                ..
            })
        ));

        let mut too_early_manifest = sample_manifest(&program, sections);
        too_early_manifest.release_sequence = 4;
        let too_early = sign_bundle_manifest("release-new", too_early_manifest, &new_key).unwrap();
        assert!(matches!(
            verify_bundle(&too_early, &trusted, &host(), &program, &BTreeMap::new()),
            Err(UpdateError::KeyNotValidForSequence)
        ));
    }

    #[test]
    fn bundle_artifact_roundtrips_signed_manifest_program_and_resources() {
        let (program, sections) = sample_nxb();
        let resource = b"localized strings".to_vec();
        let mut manifest = sample_manifest(&program, sections);
        manifest.resources.push(ResourceDigest {
            id: "locales/en".into(),
            size: resource.len() as u64,
            sha256: Sha256Digest::of(&resource),
        });
        let key = signing_key(19);
        let signed = sign_bundle_manifest("release-1", manifest, &key).unwrap();
        let artifact = BundleArtifact {
            signed_manifest: signed,
            program_bytes: program,
            resources: BTreeMap::from([("locales/en".into(), resource)]),
        };
        let encoded = artifact.encode().unwrap();
        let decoded = BundleArtifact::decode(&encoded).unwrap();
        assert_eq!(decoded, artifact);
        let trusted = vec![TrustedBundleKey {
            id: "release-1".into(),
            key: key.verifying_key(),
            valid_from_sequence: 1,
            revoked_at_sequence: None,
        }];
        assert!(
            verify_bundle(
                &decoded.signed_manifest,
                &trusted,
                &host(),
                &decoded.program_bytes,
                &decoded.resources,
            )
            .is_ok()
        );
    }

    #[test]
    fn bundle_artifact_decoder_rejects_truncation_and_trailing_bytes() {
        let (program, sections) = sample_nxb();
        let signed = sign_bundle_manifest(
            "release-1",
            sample_manifest(&program, sections),
            &signing_key(20),
        )
        .unwrap();
        let artifact = BundleArtifact {
            signed_manifest: signed,
            program_bytes: program,
            resources: BTreeMap::new(),
        };
        let encoded = artifact.encode().unwrap();
        assert!(matches!(
            BundleArtifact::decode(&encoded[..encoded.len() - 1]),
            Err(UpdateError::Truncated(_))
        ));
        let mut trailing = encoded;
        trailing.push(0);
        assert!(matches!(
            BundleArtifact::decode(&trailing),
            Err(UpdateError::Invalid("trailing bundle artifact bytes"))
        ));
    }

    #[test]
    fn bundle_verification_enforces_capability_subset_and_resource_digest() {
        let (program, sections) =
            sample_nxb_with_capabilities(vec![nexa_program::CapabilityDescriptor {
                id: nexa_program::CapabilityId(1),
                stable_id: "network.fetch".into(),
                abi_version: 1,
            }]);
        let resource = b"localized strings".to_vec();
        let mut manifest = sample_manifest(&program, sections);
        manifest.resources.push(ResourceDigest {
            id: "locales/en".into(),
            size: resource.len() as u64,
            sha256: Sha256Digest::of(&resource),
        });
        manifest.required_capabilities.push(CapabilityRequirement {
            id: "network.fetch".into(),
            abi_version: 1,
        });
        let key = signing_key(8);
        let signed = sign_bundle_manifest("release-1", manifest, &key).unwrap();
        let trusted = vec![TrustedBundleKey {
            id: "release-1".into(),
            key: key.verifying_key(),
            valid_from_sequence: 1,
            revoked_at_sequence: None,
        }];
        let mut policy = host();
        let resources = BTreeMap::from([("locales/en".into(), resource.clone())]);
        assert!(matches!(
            verify_bundle(&signed, &trusted, &policy, &program, &resources),
            Err(UpdateError::CapabilityDenied(_))
        ));
        policy
            .allowed_capabilities
            .insert("network.fetch".into(), 1);
        assert!(verify_bundle(&signed, &trusted, &policy, &program, &resources).is_ok());
        let changed = BTreeMap::from([("locales/en".into(), b"changed".to_vec())]);
        assert!(matches!(
            verify_bundle(&signed, &trusted, &policy, &program, &changed),
            Err(UpdateError::Invalid(
                "resource byte length differs from signed size"
            ))
        ));
    }

    #[test]
    fn canonical_program_decoder_rejects_bad_bounds_and_signed_metadata_mismatches() {
        let (valid, sections) = sample_nxb();
        assert!(PortableProgram::decode(&valid).is_ok());
        let mut wrong_size = valid.clone();
        wrong_size[20..28].copy_from_slice(&1u64.to_le_bytes());
        assert!(matches!(
            PortableProgram::decode(&wrong_size),
            Err(ProgramError::InvalidHeader("file size mismatch"))
        ));

        let key = signing_key(11);
        let trusted = vec![TrustedBundleKey {
            id: "release-1".into(),
            key: key.verifying_key(),
            valid_from_sequence: 1,
            revoked_at_sequence: None,
        }];
        let mut manifest = sample_manifest(&valid, sections);
        manifest.sections[0].sha256 = Sha256Digest::of(b"different section");
        let signed = sign_bundle_manifest("release-1", manifest, &key).unwrap();
        assert!(matches!(
            verify_bundle(&signed, &trusted, &host(), &valid, &BTreeMap::new()),
            Err(UpdateError::Invalid(
                "external section digests differ from the embedded manifest"
            ))
        ));

        let (with_capability, sections) =
            sample_nxb_with_capabilities(vec![nexa_program::CapabilityDescriptor {
                id: nexa_program::CapabilityId(9),
                stable_id: "network.fetch".into(),
                abi_version: 1,
            }]);
        let signed_without_capability = sign_bundle_manifest(
            "release-1",
            sample_manifest(&with_capability, sections),
            &key,
        )
        .unwrap();
        assert!(matches!(
            verify_bundle(
                &signed_without_capability,
                &trusted,
                &host(),
                &with_capability,
                &BTreeMap::new()
            ),
            Err(UpdateError::Invalid(
                "signed capability set differs from portable program"
            ))
        ));
    }

    #[test]
    fn manifest_requires_sorted_unique_safe_resource_and_capability_ids() {
        let (program, sections) = sample_nxb();
        let mut manifest = sample_manifest(&program, sections);
        manifest.resources.push(ResourceDigest {
            id: "../escape".into(),
            size: 0,
            sha256: Sha256Digest::of(&[]),
        });
        assert!(matches!(
            manifest.validate(),
            Err(UpdateError::Invalid(
                "resource ID must be a normalized relative identifier"
            ))
        ));
    }

    #[test]
    fn legacy_manifest_json_without_extension_fields_decodes_to_defaults() {
        let (program, sections) = sample_nxb();
        let manifest = sample_manifest(&program, sections);
        let canonical = manifest.canonical_bytes().unwrap();

        // A default manifest serializes with no extension fields at all:
        // byte-for-byte the pre-extension JSON shape.
        let json = serde_json::to_string(&manifest).unwrap();
        assert!(!json.contains("rollout_percent"), "{json}");
        assert!(!json.contains("storage_schema_version"), "{json}");
        assert!(!json.contains("storage_migration"), "{json}");

        // The same JSON (exactly what an old bundle header carries)
        // decodes to the defaults and the identical legacy canonical
        // bytes, so pre-extension signatures still verify.
        let decoded: BundleManifest = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.rollout_percent, None);
        assert_eq!(decoded.storage_schema_version, 0);
        assert_eq!(
            decoded.storage_migration,
            StorageMigration::SameOrNewerCompatible
        );
        assert_eq!(decoded.canonical_bytes().unwrap(), canonical);

        // Strip the extension keys from a non-default manifest's JSON:
        // the remainder is a valid legacy header decoding to defaults.
        let mut extended = manifest.clone();
        extended.rollout_percent = Some(25);
        extended.storage_schema_version = 3;
        let mut value: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&extended).unwrap()).unwrap();
        let object = value.as_object_mut().unwrap();
        object.remove("rollout_percent");
        object.remove("storage_schema_version");
        object.remove("storage_migration");
        let legacy: BundleManifest =
            serde_json::from_str(&serde_json::to_value(value).unwrap().to_string()).unwrap();
        assert_eq!(legacy.rollout_percent, None);
        assert_eq!(legacy.storage_schema_version, 0);
        assert_eq!(
            legacy.storage_migration,
            StorageMigration::SameOrNewerCompatible
        );
    }

    #[test]
    fn canonical_extension_is_appended_only_for_non_default_fields_and_is_signed() {
        let (program, sections) = sample_nxb();
        let mut manifest = sample_manifest(&program, sections.clone());
        let legacy_canonical = manifest.canonical_bytes().unwrap();

        manifest.rollout_percent = Some(25);
        manifest.storage_schema_version = 3;
        manifest.storage_migration = StorageMigration::MigratableFrom(2);
        let extended_canonical = manifest.canonical_bytes().unwrap();
        assert!(
            extended_canonical.starts_with(&legacy_canonical),
            "extension is a trailing section after the legacy body"
        );
        assert!(extended_canonical.len() > legacy_canonical.len());

        // The extension is inside the signed payload: changing the
        // percent after signing fails signature verification.
        let key = signing_key(33);
        let signed = sign_bundle_manifest("release-1", manifest.clone(), &key).unwrap();
        let trusted = vec![TrustedBundleKey {
            id: "release-1".into(),
            key: key.verifying_key(),
            valid_from_sequence: 1,
            revoked_at_sequence: None,
        }];
        let verified =
            verify_bundle(&signed, &trusted, &host(), &program, &BTreeMap::new()).unwrap();
        assert_eq!(verified.rollout_percent, Some(25));
        assert_eq!(verified.storage_schema_version, 3);
        assert_eq!(
            verified.storage_migration,
            StorageMigration::MigratableFrom(2)
        );
        let mut tampered = signed.clone();
        tampered.manifest.rollout_percent = Some(100);
        assert!(matches!(
            verify_bundle(&tampered, &trusted, &host(), &program, &BTreeMap::new()),
            Err(UpdateError::SignatureInvalid)
        ));
        let mut tampered = signed;
        tampered.manifest.storage_migration = StorageMigration::ResetRequired;
        assert!(matches!(
            verify_bundle(&tampered, &trusted, &host(), &program, &BTreeMap::new()),
            Err(UpdateError::SignatureInvalid)
        ));
        let _ = sections;
    }

    #[test]
    fn manifest_validation_rejects_invalid_rollout_and_storage_declarations() {
        let (program, sections) = sample_nxb();
        let mut manifest = sample_manifest(&program, sections);

        manifest.rollout_percent = Some(101);
        assert!(matches!(
            manifest.validate(),
            Err(UpdateError::Invalid(
                "rollout percent must be between 0 and 100"
            ))
        ));
        manifest.rollout_percent = Some(0);
        assert!(manifest.validate().is_ok());
        manifest.rollout_percent = Some(100);
        assert!(manifest.validate().is_ok());
        manifest.rollout_percent = None;

        // MigratableFrom must name a strictly older version.
        manifest.storage_schema_version = 3;
        manifest.storage_migration = StorageMigration::MigratableFrom(3);
        assert!(matches!(
            manifest.validate(),
            Err(UpdateError::Invalid(
                "storage migration source version must be below the candidate storage schema version"
            ))
        ));
        manifest.storage_migration = StorageMigration::MigratableFrom(4);
        assert!(manifest.validate().is_err());
        manifest.storage_migration = StorageMigration::MigratableFrom(2);
        assert!(manifest.validate().is_ok());
    }

    #[test]
    fn storage_transition_matrix_matches_the_declared_policy() {
        use StorageMigration::*;
        // Equal versions carry.
        assert_eq!(
            storage_transition(2, SameOrNewerCompatible, 2),
            Ok(StorageTransition::Carry)
        );
        // Declared migration from exactly the active version.
        assert_eq!(
            storage_transition(5, MigratableFrom(2), 2),
            Ok(StorageTransition::Migratable)
        );
        // Wrong source version rejects.
        assert!(storage_transition(5, MigratableFrom(1), 2).is_err());
        assert!(storage_transition(5, MigratableFrom(3), 2).is_err());
        // Undeclared jump rejects.
        assert!(storage_transition(5, SameOrNewerCompatible, 2).is_err());
        // Downgrades reject without a reset declaration.
        assert!(storage_transition(1, SameOrNewerCompatible, 2).is_err());
        assert!(storage_transition(1, MigratableFrom(2), 2).is_err());
        // Reset is admitted in every direction.
        for candidate in [0, 1, 2, 9] {
            assert_eq!(
                storage_transition(candidate, ResetRequired, 2),
                Ok(StorageTransition::ResetRequired)
            );
        }
    }

    #[test]
    fn role_signatures_enforce_threshold_expiry_and_rollback_floor() {
        let key_a = signing_key(11);
        let key_b = signing_key(12);
        let root = TrustedRoot {
            version: 1,
            keys: vec![
                RoleKey {
                    id: "a".into(),
                    public_key: key_a.verifying_key().to_bytes(),
                },
                RoleKey {
                    id: "b".into(),
                    public_key: key_b.verifying_key().to_bytes(),
                },
            ],
            thresholds: MetadataRole::ALL
                .iter()
                .map(|role| RoleThreshold {
                    role: *role,
                    key_ids: vec!["a".into(), "b".into()],
                    threshold: 2,
                })
                .collect(),
        };
        let metadata = RoleMetadata {
            role: MetadataRole::Targets,
            version: 3,
            expires_at_unix: 5_000,
            payload: vec![0xaa, 0xbb],
        };
        let a = sign_role_metadata(metadata.clone(), "a", &key_a).unwrap();
        let b = sign_role_metadata(metadata, "b", &key_b).unwrap();
        let mut both = a.clone();
        both.signatures.extend(b.signatures);
        assert!(verify_role_metadata(&both, &root, 4_000, 2).is_ok());
        assert!(matches!(
            verify_role_metadata(&both, &root, 5_000, 2),
            Err(UpdateError::Expired("targets"))
        ));
        assert!(matches!(
            verify_role_metadata(&both, &root, 4_000, 4),
            Err(UpdateError::Rollback("targets"))
        ));
        assert!(matches!(
            verify_role_metadata(&a, &root, 4_000, 2),
            Err(UpdateError::ThresholdNotMet("targets"))
        ));
    }

    #[test]
    fn canonical_signatures_are_domain_separated_by_key_id() {
        let (program, sections) = sample_nxb();
        let manifest = sample_manifest(&program, sections);
        let key = signing_key(13);
        let signed = sign_bundle_manifest("release-a", manifest.clone(), &key).unwrap();
        let changed_key_id = SignedBundleManifest {
            key_id: "release-b".into(),
            manifest,
            signature: signed.signature,
        };
        assert!(matches!(
            verify_bundle(
                &changed_key_id,
                &[TrustedBundleKey {
                    id: "release-b".into(),
                    key: key.verifying_key(),
                    valid_from_sequence: 0,
                    revoked_at_sequence: None
                }],
                &host(),
                &program,
                &BTreeMap::new()
            ),
            Err(UpdateError::SignatureInvalid)
        ));
    }

    fn signed_artifact(sequence: u64) -> (Vec<u8>, Vec<u8>, Vec<TrustedBundleKey>) {
        signed_artifact_with_policy(sequence, ActivationPolicy::NextLaunch)
    }

    fn signed_artifact_with_policy(
        sequence: u64,
        activation: ActivationPolicy,
    ) -> (Vec<u8>, Vec<u8>, Vec<TrustedBundleKey>) {
        let (program, sections) = sample_nxb();
        let key = signing_key(21);
        let mut manifest = sample_manifest(&program, sections);
        manifest.release_sequence = sequence;
        manifest.activation = activation;
        let signed = sign_bundle_manifest("release-test", manifest, &key).unwrap();
        let bytes = BundleArtifact {
            signed_manifest: signed,
            program_bytes: program.clone(),
            resources: BTreeMap::new(),
        }
        .encode()
        .unwrap();
        let trusted = vec![TrustedBundleKey {
            id: "release-test".into(),
            key: key.verifying_key(),
            valid_from_sequence: 1,
            revoked_at_sequence: None,
        }];
        (bytes, program, trusted)
    }

    #[test]
    fn install_store_rolls_back_candidate_after_interrupted_startup() {
        let scratch = nexa_testkit::TempDir::new("nexa-updates-restart");
        let (bundle, baseline, trusted) = signed_artifact(4);
        let store = InstallStore::initialize(
            scratch.path(),
            1,
            &baseline,
            ActivationPolicy::NextLaunch,
            trusted.clone(),
            host(),
        )
        .unwrap();
        let mut store = store;
        store.stage_bundle(&bundle).unwrap();
        let candidate = store.select_for_startup().unwrap();
        assert!(matches!(
            candidate.selection,
            Some(StartupSelection::CandidateNeedsHealth(_))
        ));
        assert!(candidate.health_attempt.is_some());
        assert_eq!(candidate.program_bytes, baseline);
        drop(store);

        let mut reopened =
            InstallStore::open(scratch.path(), 1, &baseline, trusted, host()).unwrap();
        assert!(reopened.ledger().candidate().is_none());
        let fallback = reopened.select_for_startup().unwrap();
        assert!(matches!(
            fallback.selection,
            Some(StartupSelection::Baseline(_))
        ));
        assert_eq!(fallback.program_bytes, baseline);
    }

    #[test]
    fn install_store_promotes_only_after_health_confirmation() {
        let scratch = nexa_testkit::TempDir::new("nexa-updates-health");
        let (bundle, baseline, trusted) = signed_artifact(4);
        let mut store = InstallStore::initialize(
            scratch.path(),
            1,
            &baseline,
            ActivationPolicy::NextLaunch,
            trusted.clone(),
            host(),
        )
        .unwrap();
        store.stage_bundle(&bundle).unwrap();
        let selected = store.select_for_startup().unwrap();
        store
            .confirm_healthy(selected.health_attempt.unwrap())
            .unwrap();
        drop(store);

        let mut reopened =
            InstallStore::open(scratch.path(), 1, &baseline, trusted, host()).unwrap();
        assert!(reopened.ledger().candidate().is_none());
        let selected = reopened.select_for_startup().unwrap();
        assert!(matches!(
            selected.selection,
            Some(StartupSelection::LastKnownGood(_))
        ));
        assert_eq!(selected.release_sequence, 4);
    }

    #[test]
    fn install_store_reverifies_stored_candidate_before_returning_program() {
        let scratch = nexa_testkit::TempDir::new("nexa-updates-reverify");
        let (bundle, baseline, trusted) = signed_artifact(4);
        let mut store = InstallStore::initialize(
            scratch.path(),
            1,
            &baseline,
            ActivationPolicy::NextLaunch,
            trusted.clone(),
            host(),
        )
        .unwrap();
        store.stage_bundle(&bundle).unwrap();
        drop(store);

        let artifacts = scratch.path().join("artifacts");
        for entry in std::fs::read_dir(&artifacts).unwrap() {
            let path = entry.unwrap().path();
            let mut bytes = std::fs::read(&path).unwrap();
            if bytes.starts_with(BUNDLE_ARTIFACT_MAGIC) {
                *bytes.last_mut().unwrap() ^= 1;
                std::fs::write(path, bytes).unwrap();
            }
        }
        let mut reopened =
            InstallStore::open(scratch.path(), 1, &baseline, trusted, host()).unwrap();
        let fallback = reopened.select_for_startup().unwrap();
        assert!(matches!(
            fallback.selection,
            Some(StartupSelection::Baseline(_))
        ));
        assert!(reopened.ledger().candidate().is_none());
    }

    #[test]
    fn install_store_does_not_stage_an_invalid_bundle() {
        let scratch = nexa_testkit::TempDir::new("nexa-updates-reject");
        let (_, baseline, trusted) = signed_artifact(4);
        let mut store = InstallStore::initialize(
            scratch.path(),
            1,
            &baseline,
            ActivationPolicy::NextLaunch,
            trusted,
            host(),
        )
        .unwrap();
        assert!(store.stage_bundle(b"invalid").is_err());
        assert!(store.ledger().candidate().is_none());
    }

    #[test]
    fn install_store_rechecks_the_current_floor_for_candidates() {
        let scratch = nexa_testkit::TempDir::new("nexa-updates-current-floor");
        let (bundle, baseline, trusted) = signed_artifact(4);
        let mut store = InstallStore::initialize(
            scratch.path(),
            1,
            &baseline,
            ActivationPolicy::NextLaunch,
            trusted.clone(),
            host(),
        )
        .unwrap();
        store.stage_bundle(&bundle).unwrap();
        drop(store);

        let mut stricter_host = host();
        stricter_host.minimum_release_sequence = 5;
        let mut reopened =
            InstallStore::open(scratch.path(), 1, &baseline, trusted, stricter_host).unwrap();
        let fallback = reopened.select_for_startup().unwrap();
        assert!(matches!(
            fallback.selection,
            Some(StartupSelection::Baseline(_))
        ));
        assert!(reopened.ledger().candidate().is_none());
    }

    #[test]
    fn stale_health_confirmation_cannot_promote_a_later_candidate() {
        let scratch = nexa_testkit::TempDir::new("nexa-updates-health-token");
        let (candidate_a, baseline, trusted) = signed_artifact(4);
        let (candidate_b, _, _) = signed_artifact(5);
        let mut store = InstallStore::initialize(
            scratch.path(),
            1,
            &baseline,
            ActivationPolicy::NextLaunch,
            trusted.clone(),
            host(),
        )
        .unwrap();
        store.stage_bundle(&candidate_a).unwrap();
        let attempt_a = store.select_for_startup().unwrap().health_attempt.unwrap();
        store.report_active_failure().unwrap();
        store.stage_bundle(&candidate_b).unwrap();
        let attempt_b = store.select_for_startup().unwrap().health_attempt.unwrap();
        assert_ne!(attempt_a, attempt_b);
        assert!(matches!(
            store.confirm_healthy(attempt_a),
            Err(UpdateError::Invalid("stale OTA health confirmation"))
        ));
        store.confirm_healthy(attempt_b).unwrap();
    }

    #[test]
    fn install_store_open_is_pinned_to_the_embedded_baseline() {
        let scratch = nexa_testkit::TempDir::new("nexa-updates-baseline-pin");
        let (_, baseline, trusted) = signed_artifact(4);
        drop(
            InstallStore::initialize(
                scratch.path(),
                1,
                &baseline,
                ActivationPolicy::NextLaunch,
                trusted.clone(),
                host(),
            )
            .unwrap(),
        );
        let mut changed_program = PortableProgram::decode(&baseline).unwrap();
        changed_program.manifest.semantic_contract_version = 2;
        let changed_baseline = changed_program.encode().unwrap();
        assert!(matches!(
            InstallStore::open(scratch.path(), 1, &changed_baseline, trusted, host()),
            Err(UpdateError::Incompatible("embedded baseline identity"))
        ));
    }

    #[test]
    fn install_store_lock_excludes_a_second_open_instance() {
        let scratch = nexa_testkit::TempDir::new("nexa-updates-store-lock");
        let (_, baseline, trusted) = signed_artifact(4);
        let store = InstallStore::initialize(
            scratch.path(),
            1,
            &baseline,
            ActivationPolicy::NextLaunch,
            trusted.clone(),
            host(),
        )
        .unwrap();
        assert!(InstallStore::open(scratch.path(), 1, &baseline, trusted.clone(), host()).is_err());
        drop(store);
        assert!(InstallStore::open(scratch.path(), 1, &baseline, trusted, host()).is_ok());
    }

    #[test]
    fn signed_next_launch_policy_cannot_be_upgraded_to_live() {
        let scratch = nexa_testkit::TempDir::new("nexa-updates-activation-policy");
        let (bundle, baseline, trusted) =
            signed_artifact_with_policy(4, ActivationPolicy::NextLaunch);
        let mut store = InstallStore::initialize(
            scratch.path(),
            1,
            &baseline,
            ActivationPolicy::Live,
            trusted,
            host(),
        )
        .unwrap();
        store.stage_bundle(&bundle).unwrap();
        assert!(matches!(
            store.prepare_live(None),
            Err(UpdateError::Invalid(
                "signed bundle policy does not permit Live activation"
            ))
        ));
    }

    #[test]
    fn signed_live_bundle_can_activate_only_when_host_allows_live() {
        let scratch = nexa_testkit::TempDir::new("nexa-updates-live-policy");
        let (bundle, baseline, trusted) = signed_artifact_with_policy(4, ActivationPolicy::Live);
        let mut store = InstallStore::initialize(
            scratch.path(),
            1,
            &baseline,
            ActivationPolicy::Live,
            trusted,
            host(),
        )
        .unwrap();
        store.stage_bundle(&bundle).unwrap();
        let prepared = store.prepare_live(None).unwrap();
        let ticket = match prepared {
            LiveActivationOutcome::Prepared(ticket) => ticket,
            LiveActivationOutcome::Deferred { .. } => panic!("expected a safe prepared activation"),
        };
        let committed = store.commit_live(ticket).unwrap();
        assert!(matches!(
            committed.outcome,
            RecoveryOutcome::LiveCandidateCommitted(_)
        ));
        store.confirm_healthy(committed.health_attempt).unwrap();
    }
}
