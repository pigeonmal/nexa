//! Deterministic TUF key-rotation, revocation, expiry, and downgrade tests.
//!
//! Repositories are assembled by hand from `tough` schema objects signed with
//! freshly generated Ed25519 keys (PKCS#8 DER files in a scratch directory),
//! so root cross-signing, revoked targets keys, expired metadata, and
//! datastore rollback behavior are exercised without network access.

use nexa_testkit::TempDir;
use nexa_updates::{UpdateError, verify_tuf_bundle_target};
use std::collections::HashMap;
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use tough::editor::signed::SignedRole;
use tough::key_source::{KeySource, LocalKeySource};
use tough::schema::decoded::{Decoded, Hex};
use tough::schema::{
    Hashes, KeyHolder, Metafile, RoleKeys, RoleType, Root, Snapshot, Target, Targets, Timestamp,
};
use url::Url;

const FAR_FUTURE: &str = "2999-01-01T00:00:00Z";
const DISTANT_PAST: &str = "2000-01-01T00:00:00Z";
const TARGET_BYTES: &[u8] = b"signed bundle placeholder bytes\n";

#[derive(Clone)]
struct TestKey {
    path: PathBuf,
    key: tough::schema::key::Key,
    keyid: Decoded<Hex>,
}

fn ed25519_key(directory: &Path, name: &str, seed: u8) -> TestKey {
    // PKCS#8 DER for an Ed25519 key: fixed prefix followed by the 32-byte seed.
    let mut der = vec![
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    der.extend_from_slice(&[seed; 32]);
    let path = directory.join(format!("{name}.der"));
    std::fs::write(&path, &der).expect("write test key");
    let key_pair = tough::sign::parse_keypair(&der).expect("parse test key");
    let key = tough::sign::Sign::tuf_key(&key_pair);
    let keyid = key.key_id().expect("compute key id");
    TestKey { path, key, keyid }
}

fn key_source(key: &TestKey) -> Box<dyn KeySource> {
    Box::new(LocalKeySource {
        path: key.path.clone(),
    })
}

fn role_keys(key: &TestKey) -> RoleKeys {
    RoleKeys {
        keyids: vec![key.keyid.clone()],
        threshold: NonZeroU64::new(1).expect("threshold"),
        _extra: HashMap::new(),
    }
}

fn expires(value: &str) -> jiff::Timestamp {
    value.parse().expect("test expiry timestamp")
}

fn version(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).expect("nonzero version")
}

/// Builds a root whose role keys are R (root), T (targets), S (snapshot),
/// TS (timestamp). The keys map also carries `extra` keys that are not
/// authorized for any role in this root version.
fn make_root(
    version_value: u64,
    root_key: &TestKey,
    targets_key: &TestKey,
    snapshot_key: &TestKey,
    timestamp_key: &TestKey,
    extra: &[&TestKey],
) -> Root {
    let mut keys = HashMap::new();
    for key in [root_key, targets_key, snapshot_key, timestamp_key]
        .into_iter()
        .chain(extra.iter().copied())
    {
        keys.insert(key.keyid.clone(), key.key.clone());
    }
    let mut roles = HashMap::new();
    roles.insert(RoleType::Root, role_keys(root_key));
    roles.insert(RoleType::Targets, role_keys(targets_key));
    roles.insert(RoleType::Snapshot, role_keys(snapshot_key));
    roles.insert(RoleType::Timestamp, role_keys(timestamp_key));
    Root {
        spec_version: "1.0.0".into(),
        consistent_snapshot: true,
        version: version(version_value),
        expires: expires(FAR_FUTURE),
        keys,
        roles,
        _extra: HashMap::new(),
    }
}

async fn sign_role<T>(role: T, holder_root: &Root, signer: &TestKey) -> SignedRole<T>
where
    T: tough::schema::Role + serde::Serialize,
{
    SignedRole::new(
        role,
        &KeyHolder::Root(holder_root.clone()),
        &[key_source(signer)],
        &aws_lc_rs::rand::SystemRandom::new(),
    )
    .await
    .expect("sign test role")
}

struct RepoSpec<'a> {
    /// Serialized root buffers in version order (1.root.json, 2.root.json, ...).
    root_buffers: &'a [Vec<u8>],
    /// Root used as the verification key holder for targets/snapshot/timestamp.
    holder_root: &'a Root,
    targets_key: &'a TestKey,
    snapshot_key: &'a TestKey,
    timestamp_key: &'a TestKey,
    targets_version: u64,
    snapshot_version: u64,
    timestamp_version: u64,
    targets_expires: &'a str,
    snapshot_expires: &'a str,
    timestamp_expires: &'a str,
}

async fn write_repo(base: &Path, spec: RepoSpec<'_>) -> PathBuf {
    let metadata = base.join("metadata");
    let targets_dir = base.join("targets");
    std::fs::create_dir_all(&metadata).expect("create metadata dir");
    std::fs::create_dir_all(&targets_dir).expect("create targets dir");
    for (index, buffer) in spec.root_buffers.iter().enumerate() {
        std::fs::write(metadata.join(format!("{}.root.json", index + 1)), buffer)
            .expect("write root metadata");
    }

    let target_digest = nexa_updates::Sha256Digest::of(TARGET_BYTES);
    let mut targets = Targets::new(
        "1.0.0".into(),
        version(spec.targets_version),
        expires(spec.targets_expires),
    );
    targets.add_target(
        tough::TargetName::new("bundle.nxota").expect("target name"),
        Target {
            length: TARGET_BYTES.len() as u64,
            hashes: Hashes {
                sha256: target_digest.0.to_vec().into(),
                _extra: HashMap::new(),
            },
            custom: HashMap::new(),
            _extra: HashMap::new(),
        },
    );
    let signed_targets = sign_role(targets, spec.holder_root, spec.targets_key).await;

    let mut snapshot = Snapshot::new(
        "1.0.0".into(),
        version(spec.snapshot_version),
        expires(spec.snapshot_expires),
    );
    snapshot.meta.insert(
        "targets.json".into(),
        Metafile {
            length: Some(*signed_targets.length()),
            hashes: Some(Hashes {
                sha256: signed_targets.sha256().to_vec().into(),
                _extra: HashMap::new(),
            }),
            version: version(spec.targets_version),
            _extra: HashMap::new(),
        },
    );
    let signed_snapshot = sign_role(snapshot, spec.holder_root, spec.snapshot_key).await;

    let mut timestamp = Timestamp::new(
        "1.0.0".into(),
        version(spec.timestamp_version),
        expires(spec.timestamp_expires),
    );
    timestamp.meta.insert(
        "snapshot.json".into(),
        Metafile {
            length: Some(*signed_snapshot.length()),
            hashes: Some(Hashes {
                sha256: signed_snapshot.sha256().to_vec().into(),
                _extra: HashMap::new(),
            }),
            version: version(spec.snapshot_version),
            _extra: HashMap::new(),
        },
    );
    let signed_timestamp = sign_role(timestamp, spec.holder_root, spec.timestamp_key).await;

    std::fs::write(
        metadata.join(format!("{}.targets.json", spec.targets_version)),
        signed_targets.buffer(),
    )
    .expect("write targets metadata");
    std::fs::write(
        metadata.join(format!("{}.snapshot.json", spec.snapshot_version)),
        signed_snapshot.buffer(),
    )
    .expect("write snapshot metadata");
    std::fs::write(metadata.join("timestamp.json"), signed_timestamp.buffer())
        .expect("write timestamp metadata");
    let target_hex: String = target_digest
        .0
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    std::fs::write(
        targets_dir.join(format!("{target_hex}.bundle.nxota")),
        TARGET_BYTES,
    )
    .expect("write target bytes");
    base.to_path_buf()
}

async fn verify_repo(
    repo: &Path,
    trusted_root: &[u8],
    datastore: &Path,
) -> Result<Vec<u8>, UpdateError> {
    std::fs::create_dir_all(datastore).expect("create datastore");
    verify_tuf_bundle_target(
        trusted_root,
        Url::from_directory_path(repo.join("metadata")).expect("metadata url"),
        Url::from_directory_path(repo.join("targets")).expect("targets url"),
        datastore,
        "bundle.nxota",
    )
    .await
}

struct KeySet {
    old_root: TestKey,
    new_root: TestKey,
    old_targets: TestKey,
    new_targets: TestKey,
    snapshot: TestKey,
    timestamp: TestKey,
}

fn key_set(directory: &Path) -> KeySet {
    KeySet {
        old_root: ed25519_key(directory, "root-old", 1),
        new_root: ed25519_key(directory, "root-new", 2),
        old_targets: ed25519_key(directory, "targets-old", 3),
        new_targets: ed25519_key(directory, "targets-new", 6),
        snapshot: ed25519_key(directory, "snapshot", 4),
        timestamp: ed25519_key(directory, "timestamp", 5),
    }
}

fn base_spec<'a>(
    keys: &'a KeySet,
    holder_root: &'a Root,
    root_buffers: &'a [Vec<u8>],
) -> RepoSpec<'a> {
    RepoSpec {
        root_buffers,
        holder_root,
        targets_key: &keys.old_targets,
        snapshot_key: &keys.snapshot,
        timestamp_key: &keys.timestamp,
        targets_version: 1,
        snapshot_version: 1,
        timestamp_version: 1,
        targets_expires: FAR_FUTURE,
        snapshot_expires: FAR_FUTURE,
        timestamp_expires: FAR_FUTURE,
    }
}

#[tokio::test]
async fn cross_signed_root_rotation_accepted_and_partial_signatures_rejected() {
    let temp = TempDir::new("nexa-tuf-root-rotation");
    let keys = key_set(temp.path());
    let root1 = make_root(
        1,
        &keys.old_root,
        &keys.old_targets,
        &keys.snapshot,
        &keys.timestamp,
        &[&keys.new_root],
    );
    let root2 = make_root(
        2,
        &keys.new_root,
        &keys.old_targets,
        &keys.snapshot,
        &keys.timestamp,
        &[&keys.old_root],
    );

    let signed_root1 = sign_role(root1.clone(), &root1, &keys.old_root).await;
    let root1_buffer = signed_root1.buffer().clone();

    // Properly rotated root: signed by the new root key and cross-signed by
    // the old root key.
    let by_new = sign_role(root2.clone(), &root2, &keys.new_root).await;
    let by_old = sign_role(root2.clone(), &root1, &keys.old_root).await;
    let cross_signed = by_new
        .add_old_signatures(by_old.signed().signatures.clone())
        .expect("cross-sign rotated root");

    let cases: [(&str, Vec<u8>); 3] = [
        ("cross-signed", cross_signed.buffer().clone()),
        ("new-key-only", {
            sign_role(root2.clone(), &root2, &keys.new_root)
                .await
                .buffer()
                .clone()
        }),
        ("old-key-only", {
            sign_role(root2.clone(), &root1, &keys.old_root)
                .await
                .buffer()
                .clone()
        }),
    ];

    for (label, root2_buffer) in &cases {
        let repo_dir = temp.path().join(label);
        std::fs::create_dir_all(&repo_dir).unwrap();
        let buffers = vec![root1_buffer.clone(), root2_buffer.clone()];
        let repo = write_repo(&repo_dir.join("repo"), base_spec(&keys, &root2, &buffers)).await;
        let datastore = repo_dir.join("datastore");
        let result = verify_repo(&repo, &root1_buffer, &datastore).await;
        if *label == "cross-signed" {
            assert_eq!(
                result.expect("cross-signed root rotation must be accepted"),
                TARGET_BYTES,
                "{label}"
            );
        } else {
            assert!(
                matches!(result, Err(UpdateError::Tuf(_))),
                "{label} root must be rejected, got {result:?}"
            );
        }
    }
}

#[tokio::test]
async fn revoked_targets_key_signatures_are_rejected_after_root_rotation() {
    let temp = TempDir::new("nexa-tuf-key-revocation");
    let keys = key_set(temp.path());
    let root1 = make_root(
        1,
        &keys.old_root,
        &keys.old_targets,
        &keys.snapshot,
        &keys.timestamp,
        &[&keys.new_root, &keys.new_targets],
    );
    // Rotated root revokes the old targets key in favor of a new one.
    let root2 = make_root(
        2,
        &keys.new_root,
        &keys.new_targets,
        &keys.snapshot,
        &keys.timestamp,
        &[&keys.old_root, &keys.old_targets],
    );

    let signed_root1 = sign_role(root1.clone(), &root1, &keys.old_root).await;
    let root1_buffer = signed_root1.buffer().clone();
    let by_new = sign_role(root2.clone(), &root2, &keys.new_root).await;
    let by_old = sign_role(root2.clone(), &root1, &keys.old_root).await;
    let cross_signed = by_new
        .add_old_signatures(by_old.signed().signatures.clone())
        .expect("cross-sign rotated root");
    let buffers = vec![root1_buffer.clone(), cross_signed.buffer().clone()];

    // Targets metadata signed only by the revoked key must be rejected even
    // though its signatures are valid under the old root.
    let revoked_dir = temp.path().join("revoked");
    std::fs::create_dir_all(&revoked_dir).unwrap();
    let mut spec = base_spec(&keys, &root1, &buffers);
    spec.targets_key = &keys.old_targets;
    let repo = write_repo(&revoked_dir.join("repo"), spec).await;
    let revoked = verify_repo(&repo, &root1_buffer, &revoked_dir.join("datastore")).await;
    assert!(
        matches!(revoked, Err(UpdateError::Tuf(_))),
        "revoked targets key must be rejected: {revoked:?}"
    );

    // Control: the same rotated root with targets signed by the new key is
    // accepted.
    let ok_dir = temp.path().join("current");
    std::fs::create_dir_all(&ok_dir).unwrap();
    let mut spec = base_spec(&keys, &root2, &buffers);
    spec.targets_key = &keys.new_targets;
    let repo = write_repo(&ok_dir.join("repo"), spec).await;
    let accepted = verify_repo(&repo, &root1_buffer, &ok_dir.join("datastore")).await;
    assert_eq!(
        accepted.expect("new targets key must be accepted"),
        TARGET_BYTES
    );
}

#[tokio::test]
async fn expired_snapshot_and_timestamp_metadata_are_rejected() {
    let temp = TempDir::new("nexa-tuf-expiry");
    let keys = key_set(temp.path());
    let root1 = make_root(
        1,
        &keys.old_root,
        &keys.old_targets,
        &keys.snapshot,
        &keys.timestamp,
        &[],
    );
    let signed_root1 = sign_role(root1.clone(), &root1, &keys.old_root).await;
    let root1_buffer = signed_root1.buffer().clone();
    let buffers = vec![root1_buffer.clone()];

    let mutated: [(&str, &str, &str); 2] = [
        ("expired-snapshot", DISTANT_PAST, FAR_FUTURE),
        ("expired-timestamp", FAR_FUTURE, DISTANT_PAST),
    ];
    for (label, snapshot_expires, timestamp_expires) in mutated {
        let dir = temp.path().join(label);
        std::fs::create_dir_all(&dir).unwrap();
        let mut spec = base_spec(&keys, &root1, &buffers);
        spec.snapshot_expires = snapshot_expires;
        spec.timestamp_expires = timestamp_expires;
        let repo = write_repo(&dir.join("repo"), spec).await;
        let result = verify_repo(&repo, &root1_buffer, &dir.join("datastore")).await;
        assert!(
            matches!(result, Err(UpdateError::Tuf(_))),
            "{label} metadata must be rejected under Safe expiry enforcement: {result:?}"
        );
    }
}

#[tokio::test]
async fn retained_datastore_rejects_timestamp_and_snapshot_downgrades() {
    let temp = TempDir::new("nexa-tuf-downgrade");
    let keys = key_set(temp.path());
    let root1 = make_root(
        1,
        &keys.old_root,
        &keys.old_targets,
        &keys.snapshot,
        &keys.timestamp,
        &[],
    );
    let signed_root1 = sign_role(root1.clone(), &root1, &keys.old_root).await;
    let root1_buffer = signed_root1.buffer().clone();
    let buffers = vec![root1_buffer.clone()];
    let datastore = temp.path().join("datastore");

    let build =
        |label: &str, targets_version: u64, snapshot_version: u64, timestamp_version: u64| {
            let keys = &keys;
            let root1 = &root1;
            let buffers = &buffers;
            let dir = temp.path().join(label);
            std::fs::create_dir_all(&dir).unwrap();
            async move {
                let mut spec = base_spec(keys, root1, buffers);
                spec.targets_version = targets_version;
                spec.snapshot_version = snapshot_version;
                spec.timestamp_version = timestamp_version;
                write_repo(&dir.join("repo"), spec).await
            }
        };

    let v1 = build("v1", 1, 1, 1).await;
    assert_eq!(
        verify_repo(&v1, &root1_buffer, &datastore)
            .await
            .expect("v1 accepted"),
        TARGET_BYTES
    );
    let v2 = build("v2", 2, 2, 2).await;
    assert_eq!(
        verify_repo(&v2, &root1_buffer, &datastore)
            .await
            .expect("v2 accepted"),
        TARGET_BYTES
    );

    // Replaying the older repository against the retained datastore is a
    // timestamp rollback and must fail closed.
    let replay = verify_repo(&v1, &root1_buffer, &datastore).await;
    assert!(
        matches!(replay, Err(UpdateError::Tuf(_))),
        "timestamp downgrade must be rejected: {replay:?}"
    );

    // A newer timestamp pointing back at snapshot version 1 is a snapshot
    // rollback against the retained datastore.
    let snapshot_downgrade = build("snapshot-downgrade", 1, 1, 3).await;
    let result = verify_repo(&snapshot_downgrade, &root1_buffer, &datastore).await;
    assert!(
        matches!(result, Err(UpdateError::Tuf(_))),
        "snapshot downgrade must be rejected: {result:?}"
    );
}
