//! Bounded reads of local OTA inputs, from one open file descriptor.

use crate::UpdateError;
use std::fs::OpenOptions;
use std::io::Read;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub(crate) fn read_regular_file(
    path: &Path,
    limit: u64,
    limit_label: &'static str,
    allow_symlink: bool,
) -> Result<Vec<u8>, UpdateError> {
    let storage_error = |error: std::io::Error| UpdateError::Storage(error.to_string());
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NONBLOCK | if allow_symlink { 0 } else { libc::O_NOFOLLOW });
    #[cfg(not(unix))]
    if !allow_symlink
        && std::fs::symlink_metadata(path)
            .map_err(storage_error)?
            .file_type()
            .is_symlink()
    {
        return Err(UpdateError::Invalid("OTA input must be a regular file"));
    }
    let mut file = options.open(path).map_err(storage_error)?;
    let metadata = file.metadata().map_err(storage_error)?;
    if !metadata.is_file() {
        return Err(UpdateError::Invalid("OTA input must be a regular file"));
    }
    let length = metadata.len();
    if length > limit {
        return Err(UpdateError::Limit(limit_label));
    }
    let size = usize::try_from(length).map_err(|_| UpdateError::Limit(limit_label))?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size)
        .map_err(|_| UpdateError::Limit(limit_label))?;
    bytes.resize(size, 0);
    file.read_exact(&mut bytes).map_err(storage_error)?;
    let mut extra = [0];
    if file.read(&mut extra).map_err(storage_error)? != 0 {
        return if length == limit {
            Err(UpdateError::Limit(limit_label))
        } else {
            Err(UpdateError::Invalid("OTA input size changed while reading"))
        };
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn regular_local_inputs_have_exact_allocation_bound() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("local-fixture");
        fs::write(&file, b"example").unwrap();
        assert_eq!(
            read_regular_file(&file, 7, "fixture", false).unwrap(),
            b"example"
        );
        assert!(matches!(
            read_regular_file(&file, 6, "fixture", false),
            Err(UpdateError::Limit("fixture"))
        ));
        assert!(read_regular_file(directory.path(), 4096, "fixture", false).is_err());
    }
}
