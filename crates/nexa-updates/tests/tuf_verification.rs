// Fixtures are derived from tough 0.24.1's MIT OR Apache-2.0 test data.
use nexa_updates::{UpdateError, verify_tuf_bundle_target};

fn dir_url(path: &std::path::Path) -> url::Url {
    url::Url::from_directory_path(path).expect("test fixture path is absolute")
}

#[tokio::test]
async fn expired_tuf_repository_fails_closed() {
    let repo =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/expired-repository");
    let root = tokio::fs::read(repo.join("metadata/1.root.json"))
        .await
        .unwrap();
    let datastore = tempfile::tempdir().unwrap();
    let result = verify_tuf_bundle_target(
        &root,
        dir_url(&repo.join("metadata")),
        dir_url(&repo.join("targets")),
        datastore.path(),
        "bundle.nxota",
    )
    .await;
    assert!(matches!(result, Err(UpdateError::Tuf(_))));
}

#[tokio::test]
async fn tuf_target_is_returned_only_after_digest_verification() {
    let repo =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/consistent-snapshots");
    let root = tokio::fs::read(repo.join("metadata/1.root.json"))
        .await
        .unwrap();
    let datastore = tempfile::tempdir().unwrap();
    let bytes = verify_tuf_bundle_target(
        &root,
        dir_url(&repo.join("metadata")),
        dir_url(&repo.join("targets")),
        datastore.path(),
        "data1.txt",
    )
    .await
    .unwrap();
    assert_eq!(bytes, b"123\n456\n789\n0\n");
}

#[tokio::test]
async fn tampered_consistent_snapshot_target_is_rejected() {
    let source =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/consistent-snapshots");
    let repo = tempfile::tempdir().unwrap();
    tokio::fs::create_dir_all(repo.path().join("metadata"))
        .await
        .unwrap();
    tokio::fs::create_dir_all(repo.path().join("targets"))
        .await
        .unwrap();
    for entry in std::fs::read_dir(source.join("metadata")).unwrap() {
        let entry = entry.unwrap();
        tokio::fs::copy(
            entry.path(),
            repo.path().join("metadata").join(entry.file_name()),
        )
        .await
        .unwrap();
    }
    let hash_target = "5aa1d2b3bea034a0f9d0b27a1bc72919b3145a2b092b72ac0415a05e07e2bdd1.data1.txt";
    tokio::fs::write(repo.path().join("targets").join(hash_target), b"tampered")
        .await
        .unwrap();
    let root = tokio::fs::read(repo.path().join("metadata/1.root.json"))
        .await
        .unwrap();
    let datastore = tempfile::tempdir().unwrap();
    let result = verify_tuf_bundle_target(
        &root,
        dir_url(&repo.path().join("metadata")),
        dir_url(&repo.path().join("targets")),
        datastore.path(),
        "data1.txt",
    )
    .await;
    assert!(matches!(result, Err(UpdateError::Tuf(_))));
}

#[tokio::test]
async fn tuf_root_rotation_fixture_is_accepted_by_tough() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/rotated-root");
    let root = tokio::fs::read(repo.join("1.root.json")).await.unwrap();
    let datastore = tempfile::tempdir().unwrap();
    // The fixture has no OTA target; loading the repository exercises trusted
    // root -> version 2 root rotation and metadata-chain verification.
    let result =
        tough::RepositoryLoader::new(&root, dir_url(&repo), dir_url(&repo.join("targets")))
            .transport(tough::FilesystemTransport)
            .datastore(datastore.path())
            .expiration_enforcement(tough::ExpirationEnforcement::Safe)
            .load()
            .await
            .unwrap();
    assert_eq!(u64::from(result.root().signed.version), 2);
}
