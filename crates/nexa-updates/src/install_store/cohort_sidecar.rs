//! An OS-protected installation identity kept outside the OTA ledger.
#![cfg(unix)]

use super::storage_error;
use crate::{Sha256Digest, UpdateError};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const NAME: &str = "install-rollout-v1";
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// This seed has no serialization or debug implementation; it must never leave the sidecar.
pub(super) struct InstallIdentity([u8; 32]);

impl InstallIdentity {
    pub(super) fn seed(&self) -> &[u8; 32] {
        &self.0
    }

    /// Bind one candidate to this local installation without placing a stable
    /// installation identifier or the seed in a backup-eligible ledger.
    pub(super) fn commitment(&self, candidate: Sha256Digest) -> Sha256Digest {
        let mut digest = Sha256::new();
        digest.update(b"NEXA-OTA-INSTALL-CANDIDATE-COMMITMENT-V1\0");
        digest.update(self.0);
        digest.update(candidate.0);
        Sha256Digest(digest.finalize().into())
    }
}

/// Validate both roots once. The trusted platform adapter is responsible
/// for configuring and checking backup protection on the dedicated directory.
pub(super) fn checked_directory(
    store_root: &Path,
    protected: &Path,
) -> Result<PathBuf, UpdateError> {
    if !protected.is_absolute() {
        return Err(UpdateError::Invalid(
            "rollout cohort directory must be absolute",
        ));
    }
    let protected = protected.canonicalize().map_err(storage_error)?;
    let store = store_root.canonicalize().map_err(storage_error)?;
    if !protected.is_dir() || protected.starts_with(&store) || store.starts_with(&protected) {
        return Err(UpdateError::Invalid(
            "rollout cohort directory must be separate from the OTA store",
        ));
    }
    Ok(protected)
}

/// Read an existing identity. Never substitutes or repairs an absent/corrupt
/// identity while evaluating an already-staged candidate.
pub(super) fn load(directory: &Path) -> Result<Option<InstallIdentity>, UpdateError> {
    let path = directory.join(NAME);
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(storage_error(error)),
    };
    let metadata = file.metadata().map_err(storage_error)?;
    if !metadata.is_file() || metadata.len() != 32 || metadata.permissions().mode() & 0o077 != 0 {
        return Err(UpdateError::Invalid(
            "invalid protected rollout cohort identity",
        ));
    }
    let mut bytes = [0; 32];
    file.read_exact(&mut bytes).map_err(storage_error)?;
    let mut extra = [0];
    if file.read(&mut extra).map_err(storage_error)? != 0 {
        return Err(UpdateError::Invalid(
            "invalid protected rollout cohort identity",
        ));
    }
    Ok(Some(InstallIdentity(bytes)))
}

struct TemporarySidecar(PathBuf);

impl Drop for TemporarySidecar {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Open or securely create the seed at staging time. A hard-link publishes
/// the fully written same-directory inode without replacing an existing
/// identity; concurrent creators converge. Directory sync happens before
/// the caller is allowed to publish a ledger referencing the seed.
pub(super) fn load_or_create(directory: &Path) -> Result<InstallIdentity, UpdateError> {
    if let Some(identity) = load(directory)? {
        // Another process may have just linked the identity. Ensure its
        // directory entry is durable before attaching it to this transaction.
        File::open(directory)
            .and_then(|dir| dir.sync_all())
            .map_err(storage_error)?;
        return Ok(identity);
    }
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| {
        UpdateError::Storage("OS randomness unavailable for private rollout cohort".into())
    })?;
    for _ in 0..128 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = directory.join(format!(
            ".nexa-cohort-{}-{sequence}.tmp",
            std::process::id()
        ));
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(storage_error(error)),
        };
        let temp = TemporarySidecar(path);
        file.write_all(&bytes).map_err(storage_error)?;
        file.sync_all().map_err(storage_error)?;
        drop(file);
        match fs::hard_link(&temp.0, directory.join(NAME)) {
            Ok(()) => (),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => (),
            Err(error) => return Err(storage_error(error)),
        }
        let identity = load(directory)?.ok_or(UpdateError::Invalid(
            "protected rollout cohort identity unavailable after publication",
        ))?;
        drop(temp);
        File::open(directory)
            .and_then(|dir| dir.sync_all())
            .map_err(storage_error)?;
        return Ok(identity);
    }
    Err(UpdateError::Storage(
        "could not create protected rollout cohort identity".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_identity_stays_stable_and_commitments_are_candidate_scoped() {
        let store = tempfile::tempdir().unwrap();
        let protected = tempfile::tempdir().unwrap();
        let directory = checked_directory(store.path(), protected.path()).unwrap();
        assert!(load(&directory).unwrap().is_none());
        let first = load_or_create(&directory).unwrap();
        let reopened = load_or_create(&directory).unwrap();
        assert_eq!(first.seed(), reopened.seed());
        assert_eq!(
            first.commitment(Sha256Digest([1; 32])),
            reopened.commitment(Sha256Digest([1; 32]))
        );
        assert_ne!(
            first.commitment(Sha256Digest([1; 32])),
            first.commitment(Sha256Digest([2; 32]))
        );
        assert_eq!(
            fs::metadata(directory.join(NAME))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    #[test]
    fn missing_corrupt_and_symlink_paths_cannot_silently_change_identity() {
        let protected = tempfile::tempdir().unwrap();
        let directory = protected.path();
        let _ = load_or_create(directory).unwrap();
        fs::remove_file(directory.join(NAME)).unwrap();
        assert!(load(directory).unwrap().is_none());
        fs::write(directory.join(NAME), [3; 3]).unwrap();
        assert!(load_or_create(directory).is_err());
        assert_eq!(fs::read(directory.join(NAME)).unwrap(), [3; 3]);
        fs::remove_file(directory.join(NAME)).unwrap();
        let target = directory.join("not-the-seed");
        fs::write(&target, b"fixture").unwrap();
        std::os::unix::fs::symlink(&target, directory.join(NAME)).unwrap();
        assert!(load_or_create(directory).is_err());
        assert_eq!(fs::read(target).unwrap(), b"fixture");
    }
}
