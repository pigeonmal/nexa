//! Loopback HTTPS coverage for TUF bundle verification.
//!
//! A signed repository produced by `publish_tuf_bundle` is served by a real
//! TLS server on 127.0.0.1 with an rcgen self-signed certificate. The success
//! case injects a transport that trusts only that test certificate; the
//! production transport (platform roots) and a wrong-host name must both fail
//! closed. No traffic leaves loopback.

use nexa_testkit::TempDir;
use nexa_updates::{
    ArtifactDigest, BundleArtifact, BundleManifest, Platform, RuntimeCompatibility, Sha256Digest,
    UpdateError, publish_tuf_bundle, sign_bundle_manifest, verify_tuf_bundle_target,
    verify_tuf_bundle_target_with_transport,
};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

fn loopback_cert(subject_alt_names: &[&str]) -> (Vec<u8>, Vec<u8>) {
    let key_pair = rcgen::KeyPair::generate().expect("generate test key pair");
    let params = rcgen::CertificateParams::new(
        subject_alt_names
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>(),
    )
    .expect("test certificate params");
    let cert = params
        .self_signed(&key_pair)
        .expect("self-sign test certificate");
    (cert.der().to_vec(), key_pair.serialize_der())
}

#[allow(deprecated)]
fn tls_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn server_config(cert_der: &[u8], key_der: &[u8]) -> Arc<rustls::ServerConfig> {
    let mut config = rustls::ServerConfig::builder_with_provider(tls_provider())
        .with_safe_default_protocol_versions()
        .expect("server TLS versions")
        .with_no_client_auth()
        .with_single_cert(
            vec![rustls::pki_types::CertificateDer::from(cert_der.to_vec())],
            rustls::pki_types::PrivateKeyDer::Pkcs8(key_der.to_vec().into()),
        )
        .expect("server certificate");
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Arc::new(config)
}

/// Minimal HTTPS client transport used only by these tests. It trusts exactly
/// the roots handed to its constructor (the loopback test certificate) and
/// maps HTTP 403/404 to `FileNotFound`, mirroring `tough`'s HTTP transport.
#[derive(Clone)]
struct LoopbackHttpsTransport {
    config: Arc<rustls::ClientConfig>,
}

impl std::fmt::Debug for LoopbackHttpsTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LoopbackHttpsTransport")
    }
}

impl LoopbackHttpsTransport {
    fn trusting(cert_der: &[u8]) -> Self {
        let mut roots = rustls::RootCertStore::empty();
        roots
            .add(rustls::pki_types::CertificateDer::from(cert_der.to_vec()))
            .expect("add test root");
        let mut config = rustls::ClientConfig::builder_with_provider(tls_provider())
            .with_safe_default_protocol_versions()
            .expect("client TLS versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Self {
            config: Arc::new(config),
        }
    }
}

fn transport_error(
    kind: tough::TransportErrorKind,
    url: &Url,
    message: impl Into<Box<dyn std::error::Error + Send + Sync>>,
) -> tough::TransportError {
    tough::TransportError::new_with_cause(kind, url.to_string(), message.into())
}

#[tough::async_trait]
impl tough::Transport for LoopbackHttpsTransport {
    async fn fetch(&self, url: Url) -> Result<tough::TransportStream, tough::TransportError> {
        let config = self.config.clone();
        async move {
            if url.scheme() != "https" {
                return Err(transport_error(
                    tough::TransportErrorKind::UnsupportedUrlScheme,
                    &url,
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "loopback transport is HTTPS only",
                    ),
                ));
            }
            let host = url
                .host_str()
                .ok_or_else(|| {
                    transport_error(
                        tough::TransportErrorKind::Other,
                        &url,
                        io::Error::new(io::ErrorKind::InvalidInput, "missing host"),
                    )
                })?
                .to_owned();
            let port = url.port().unwrap_or(443);
            let server_name = match host.parse::<std::net::IpAddr>() {
                Ok(address) => rustls::pki_types::ServerName::IpAddress(address.into()),
                Err(_) => rustls::pki_types::ServerName::DnsName(
                    rustls::pki_types::DnsName::try_from(host.clone()).map_err(|error| {
                        transport_error(tough::TransportErrorKind::Other, &url, error)
                    })?,
                ),
            };
            let stream = TcpStream::connect((host.as_str(), port))
                .await
                .map_err(|error| transport_error(tough::TransportErrorKind::Other, &url, error))?;
            let connector = tokio_rustls::TlsConnector::from(config);
            let mut tls = connector
                .connect(server_name, stream)
                .await
                .map_err(|error| transport_error(tough::TransportErrorKind::Other, &url, error))?;
            let path = if url.path().is_empty() {
                "/".to_owned()
            } else {
                url.path().to_owned()
            };
            let request =
                format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n");
            tls.write_all(request.as_bytes())
                .await
                .map_err(|error| transport_error(tough::TransportErrorKind::Other, &url, error))?;
            let mut raw = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                let count = tls.read(&mut chunk).await.map_err(|error| {
                    transport_error(tough::TransportErrorKind::Other, &url, error)
                })?;
                if count == 0 {
                    break;
                }
                raw.extend_from_slice(&chunk[..count]);
                if let Some(header_end) = find_header_end(&raw) {
                    if let Some(length) = content_length(&raw[..header_end]) {
                        if raw.len() >= header_end + 4 + length {
                            break;
                        }
                    }
                }
            }
            let header_end = find_header_end(&raw).ok_or_else(|| {
                transport_error(
                    tough::TransportErrorKind::Other,
                    &url,
                    io::Error::new(io::ErrorKind::InvalidData, "truncated HTTP response"),
                )
            })?;
            let header = String::from_utf8_lossy(&raw[..header_end]).into_owned();
            let status = header
                .split_whitespace()
                .nth(1)
                .and_then(|value| value.parse::<u16>().ok())
                .ok_or_else(|| {
                    transport_error(
                        tough::TransportErrorKind::Other,
                        &url,
                        io::Error::new(io::ErrorKind::InvalidData, "missing HTTP status"),
                    )
                })?;
            match status {
                200 => {
                    let body = raw[header_end + 4..].to_vec();
                    let length = content_length(&raw[..header_end]).unwrap_or(body.len());
                    let body = body[..length.min(body.len())].to_vec();
                    Ok(Box::pin(futures::stream::once(async move {
                        Ok::<tough::Bytes, tough::TransportError>(tough::Bytes::from(body))
                    })) as tough::TransportStream)
                }
                403 | 404 | 410 => Err(transport_error(
                    tough::TransportErrorKind::FileNotFound,
                    &url,
                    io::Error::new(io::ErrorKind::NotFound, "loopback repository miss"),
                )),
                _ => Err(transport_error(
                    tough::TransportErrorKind::Other,
                    &url,
                    io::Error::new(io::ErrorKind::InvalidData, "unexpected HTTP status"),
                )),
            }
        }
        .await
    }
}

fn find_header_end(bytes: &[u8]) -> Option<usize> {
    bytes.windows(4).position(|window| window == b"\r\n\r\n")
}

fn content_length(header: &[u8]) -> Option<usize> {
    String::from_utf8_lossy(header).lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.trim().eq_ignore_ascii_case("content-length") {
            value.trim().parse().ok()
        } else {
            None
        }
    })
}

/// Serves `<repo>/metadata` and `<repo>/targets` over TLS loopback. Returns
/// the bound port and an abort handle for the accept loop.
async fn serve_repo(
    repo: PathBuf,
    cert_der: Vec<u8>,
    key_der: Vec<u8>,
) -> (u16, tokio::task::AbortHandle) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback TLS server");
    let port = listener.local_addr().expect("loopback port").port();
    let acceptor = tokio_rustls::TlsAcceptor::from(server_config(&cert_der, &key_der));
    let handle = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let acceptor = acceptor.clone();
            let repo = repo.clone();
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(stream).await else {
                    return;
                };
                let mut request = Vec::new();
                let mut chunk = [0u8; 4096];
                while find_header_end(&request).is_none() {
                    match tls.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(count) => request.extend_from_slice(&chunk[..count]),
                    }
                    if request.len() > 64 * 1024 {
                        return;
                    }
                }
                let header = String::from_utf8_lossy(&request).into_owned();
                let path = header.split_whitespace().nth(1).unwrap_or("/");
                let relative = path.trim_start_matches('/');
                let response = if relative.contains("..") {
                    b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\n\r\n".to_vec()
                } else {
                    match tokio::fs::read(repo.join(relative)).await {
                        Ok(bytes) => {
                            let mut out = format!(
                                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n",
                                bytes.len()
                            )
                            .into_bytes();
                            out.extend_from_slice(&bytes);
                            out
                        }
                        Err(_) => b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n".to_vec(),
                    }
                };
                let _ = tls.write_all(&response).await;
                let _ = tls.flush().await;
            });
        }
    });
    (port, handle.abort_handle())
}

fn signed_bundle_bytes() -> Vec<u8> {
    let program = nexa_program::PortableProgram {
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
        capabilities: vec![],
        resources: vec![],
        source_map: None,
        extensions: vec![],
    }
    .encode()
    .expect("encode sample program");
    let decoded = nexa_program::PortableProgram::decode(&program).expect("decode sample program");
    let sections = decoded
        .manifest
        .section_digests
        .iter()
        .map(|digest| nexa_updates::SectionDigest {
            kind: digest.kind,
            sha256: Sha256Digest(digest.sha256),
        })
        .collect();
    let key = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
    let manifest = BundleManifest {
        schema_version: BundleManifest::SCHEMA_VERSION,
        app_id: "dev.nexa.sample".into(),
        platform: Platform::Ios,
        channel: "production".into(),
        runtime: RuntimeCompatibility {
            host_id: "host-abc".into(),
            platform: Platform::Ios,
            vm_abi: 1,
            render_contract: 1,
            bytecode_major: nexa_updates::NXB_MAJOR,
            bytecode_minor: nexa_updates::NXB_MINOR,
        },
        release_sequence: 4,
        activation: nexa_updates::ActivationPolicy::NextLaunch,
        program: ArtifactDigest {
            size: program.len() as u64,
            sha256: Sha256Digest::of(&program),
        },
        sections,
        resources: vec![],
        required_capabilities: vec![],
        rollout_percent: None,
        storage_schema_version: 0,
        storage_migration: nexa_updates::StorageMigration::SameOrNewerCompatible,
    };
    BundleArtifact {
        signed_manifest: sign_bundle_manifest("release-1", manifest, &key)
            .expect("sign sample bundle"),
        program_bytes: program,
        resources: BTreeMap::new(),
    }
    .encode()
    .expect("encode sample bundle")
}

fn tuf_publish_fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../nexa-cli/tests/data/tuf-publish")
}

async fn published_repo(temp: &TempDir, bundle: &[u8]) -> (PathBuf, Vec<u8>) {
    let bundle_path = temp.path().join("release.nxota");
    tokio::fs::write(&bundle_path, bundle)
        .await
        .expect("write bundle");
    let fixture = tuf_publish_fixture();
    let root_path = fixture.join("root.json");
    let repo = temp.path().join("repository");
    publish_tuf_bundle(
        &bundle_path,
        &root_path,
        &repo,
        fixture.join("role-key.pem"),
        fixture.join("role-key.pem"),
        fixture.join("role-key.pem"),
        "2999-01-01T00:00:00Z",
    )
    .await
    .expect("publish signed TUF repository");
    (repo, tokio::fs::read(&root_path).await.expect("read root"))
}

#[tokio::test]
async fn https_loopback_target_verifies_with_trusted_test_transport_only() {
    let temp = TempDir::new("nexa-tuf-https-loopback");
    let bundle = signed_bundle_bytes();
    let (repo, root) = published_repo(&temp, &bundle).await;
    let (cert_der, key_der) = loopback_cert(&["127.0.0.1"]);
    let (port, server) = serve_repo(repo.clone(), cert_der.clone(), key_der).await;
    let metadata_url = Url::parse(&format!("https://127.0.0.1:{port}/metadata/")).unwrap();
    let targets_url = Url::parse(&format!("https://127.0.0.1:{port}/targets/")).unwrap();

    // Trusting only the loopback test certificate: target download plus TUF
    // SHA-256 verification returns the exact signed bundle bytes.
    let datastore = temp.path().join("datastore-trusted");
    tokio::fs::create_dir_all(&datastore).await.unwrap();
    let verified = verify_tuf_bundle_target_with_transport(
        &root,
        metadata_url.clone(),
        targets_url.clone(),
        &datastore,
        "release.nxota",
        LoopbackHttpsTransport::trusting(&cert_der),
    )
    .await
    .expect("loopback HTTPS TUF verification");
    assert_eq!(verified, bundle);

    // The production transport trusts platform roots only, so the self-signed
    // loopback certificate must fail closed and return nothing.
    let prod_datastore = temp.path().join("datastore-production");
    tokio::fs::create_dir_all(&prod_datastore).await.unwrap();
    let rejected = verify_tuf_bundle_target(
        &root,
        metadata_url,
        targets_url,
        &prod_datastore,
        "release.nxota",
    )
    .await;
    assert!(
        matches!(rejected, Err(UpdateError::Tuf(_))),
        "untrusted loopback certificate must be rejected: {rejected:?}"
    );
    server.abort();
}

#[tokio::test]
async fn https_loopback_wrong_host_is_rejected() {
    let temp = TempDir::new("nexa-tuf-https-wrong-host");
    let bundle = signed_bundle_bytes();
    let (repo, root) = published_repo(&temp, &bundle).await;
    // Certificate is valid only for the 127.0.0.1 SAN.
    let (cert_der, key_der) = loopback_cert(&["127.0.0.1"]);
    let (port, server) = serve_repo(repo, cert_der.clone(), key_der).await;
    let datastore = temp.path().join("datastore-wrong-host");
    tokio::fs::create_dir_all(&datastore).await.unwrap();
    let result = verify_tuf_bundle_target_with_transport(
        &root,
        Url::parse(&format!("https://localhost:{port}/metadata/")).unwrap(),
        Url::parse(&format!("https://localhost:{port}/targets/")).unwrap(),
        &datastore,
        "release.nxota",
        LoopbackHttpsTransport::trusting(&cert_der),
    )
    .await;
    assert!(
        matches!(result, Err(UpdateError::Tuf(_))),
        "wrong-host certificate must be rejected: {result:?}"
    );
    server.abort();
}
