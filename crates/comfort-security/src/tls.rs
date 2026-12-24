//! S1 Comfort TLS: `rustls` server/client configuration, atomic PEM hot-reload,
//! X.509 certificate expiration monitoring, and ACME HTTP-01 / TLS-ALPN-01 challenge responder.

use std::collections::HashMap;
use std::io::BufReader;
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use comfort_core::{ComfortError, ComfortResult};
use rcgen::{
    CertificateParams, CustomExtension, DistinguishedName, KeyPair, PKCS_ECDSA_P256_SHA256,
};
#[allow(deprecated)]
use rustls::crypto::ring::default_provider;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use sha2::{Digest, Sha256};
use x509_parser::prelude::{FromDer, X509Certificate};

/// ALPN protocol identifier for RFC 8737 ACME TLS-ALPN-01 validation.
pub const ALPN_ACME_TLS_1: &[u8] = b"acme-tls/1";

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Certificate expiration health alert level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertExpiryStatus {
    /// More than 30 days remaining.
    Healthy,
    /// 7 to 30 days remaining — schedule renewal check.
    Warning,
    /// Less than 7 days remaining — urgent operator alert.
    Critical,
    /// Certificate `notAfter` timestamp has passed or `notBefore` is in the future.
    ExpiredOrNotYetValid,
}

/// Parsed metadata for the active leaf X.509 certificate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CertificateMetadata {
    /// Leaf certificate `notBefore` UNIX timestamp (seconds).
    pub not_before_unix: i64,
    /// Leaf certificate `notAfter` UNIX timestamp (seconds).
    pub not_after_unix: i64,
    /// Subject common name or distinguished name summary.
    pub subject: String,
    /// Monotonic reload generation counter.
    pub reload_generation: u64,
}

impl CertificateMetadata {
    /// Remaining validity in seconds relative to `now_secs` (negative if expired).
    pub const fn remaining_secs(&self, now_secs: i64) -> i64 {
        self.not_after_unix.saturating_sub(now_secs)
    }

    /// Evaluates [`CertExpiryStatus`] at `now_secs`.
    pub const fn status_at(&self, now_secs: i64) -> CertExpiryStatus {
        if now_secs < self.not_before_unix || now_secs >= self.not_after_unix {
            return CertExpiryStatus::ExpiredOrNotYetValid;
        }
        let rem = self.remaining_secs(now_secs);
        if rem < 7 * 86_400 {
            CertExpiryStatus::Critical
        } else if rem < 30 * 86_400 {
            CertExpiryStatus::Warning
        } else {
            CertExpiryStatus::Healthy
        }
    }
}

/// Generates a local self-signed ECDSA P-256 PEM certificate + private key for testing and local dev.
///
/// Never use self-signed certificates in public production without explicit pinning or ACME renewal.
pub fn generate_self_signed_pem(subject_alt_names: &[&str]) -> ComfortResult<(String, String)> {
    if subject_alt_names.is_empty() {
        return Err(ComfortError::validation(
            "at least one Subject Alternative Name is required",
        ));
    }
    let sans: Vec<String> = subject_alt_names.iter().map(|s| (*s).to_owned()).collect();
    let mut params = CertificateParams::new(sans)
        .map_err(|e| ComfortError::tls(format!("invalid SAN for self-signed cert: {e}")))?;
    let mut dn = DistinguishedName::new();
    dn.push(rcgen::DnType::CommonName, subject_alt_names[0]);
    params.distinguished_name = dn;

    let key_pair = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
        .map_err(|e| ComfortError::tls(format!("ECDSA keygen failed: {e}")))?;
    let cert = params
        .self_signed(&key_pair)
        .map_err(|e| ComfortError::tls(format!("self-signed cert generation failed: {e}")))?;
    Ok((cert.pem(), key_pair.serialize_pem()))
}

fn parse_certified_key_and_meta(
    cert_pem: &[u8],
    key_pem: &[u8],
    provider: &CryptoProvider,
    generation: u64,
) -> ComfortResult<(Arc<CertifiedKey>, CertificateMetadata)> {
    let mut cert_reader = BufReader::new(cert_pem);
    let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut cert_reader)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ComfortError::tls(format!("failed parsing PEM certificate chain: {e}")))?;
    if certs.is_empty() {
        return Err(ComfortError::tls("PEM certificate chain is empty"));
    }

    let mut key_reader = BufReader::new(key_pem);
    let priv_key: PrivateKeyDer<'static> = rustls_pemfile::private_key(&mut key_reader)
        .map_err(|e| ComfortError::tls(format!("failed parsing PEM private key: {e}")))?
        .ok_or_else(|| ComfortError::tls("no private key found in PEM input"))?;

    let signing_key = provider
        .key_provider
        .load_private_key(priv_key)
        .map_err(|e| ComfortError::tls(format!("invalid TLS private key: {e}")))?;

    let (_, x509) = X509Certificate::from_der(certs[0].as_ref())
        .map_err(|e| ComfortError::tls(format!("failed parsing leaf X.509 DER: {e}")))?;
    let not_before_unix = x509.validity().not_before.timestamp();
    let not_after_unix = x509.validity().not_after.timestamp();
    let subject = x509.subject().to_string();

    let certified = CertifiedKey::new(certs, signing_key);
    certified
        .keys_match()
        .map_err(|e| ComfortError::tls(format!("certificate and private key mismatch: {e}")))?;

    Ok((
        Arc::new(certified),
        CertificateMetadata {
            not_before_unix,
            not_after_unix,
            subject,
            reload_generation: generation,
        },
    ))
}

#[derive(Debug)]
struct ActiveTlsSlot {
    certified_key: Arc<CertifiedKey>,
    metadata: CertificateMetadata,
}

#[derive(Clone, Debug)]
struct AcmeHttpEntry {
    key_authorization: String,
    expires_unix: i64,
}

/// Manages bounded ACME HTTP-01 (`/.well-known/acme-challenge/<token>`) and TLS-ALPN-01 challenges.
#[derive(Debug, Default)]
pub struct AcmeChallengeStore {
    http_tokens: RwLock<HashMap<String, AcmeHttpEntry>>,
    alpn_certs: RwLock<HashMap<String, (Arc<CertifiedKey>, i64)>>,
}

impl AcmeChallengeStore {
    /// Creates an empty ACME challenge responder store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an HTTP-01 token (`[A-Za-z0-9_-]+`) and key authorization with TTL seconds.
    pub fn register_http01(
        &self,
        token: &str,
        key_authorization: &str,
        ttl_secs: u64,
    ) -> ComfortResult<()> {
        if token.is_empty()
            || token.len() > 128
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(ComfortError::validation(
                "invalid ACME HTTP-01 token format",
            ));
        }
        let mut guard = match self.http_tokens.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let now = now_unix_secs();
        guard.retain(|_, v| v.expires_unix > now);
        if guard.len() >= 256 {
            return Err(ComfortError::limit_exceeded(
                "ACME challenge store capacity (256) reached",
            ));
        }
        guard.insert(
            token.to_owned(),
            AcmeHttpEntry {
                key_authorization: key_authorization.to_owned(),
                expires_unix: now.saturating_add(i64::try_from(ttl_secs).unwrap_or(300)),
            },
        );
        Ok(())
    }

    /// Resolves an HTTP-01 challenge response if present and unexpired.
    pub fn resolve_http01(&self, token: &str) -> Option<String> {
        let now = now_unix_secs();
        let guard = match self.http_tokens.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard
            .get(token)
            .filter(|e| e.expires_unix > now)
            .map(|e| e.key_authorization.clone())
    }

    /// Generates and registers an RFC 8737 `acme-tls/1` validation certificate for `domain`.
    pub fn register_tls_alpn01(
        &self,
        domain: &str,
        key_authorization: &str,
        ttl_secs: u64,
    ) -> ComfortResult<()> {
        let digest = Sha256::digest(key_authorization.as_bytes());
        // ASN.1 DER OCTET STRING (tag 0x04, len 0x20 = 32 bytes) per RFC 8737 Section 3:
        let mut der_ext = Vec::with_capacity(34);
        der_ext.push(0x04);
        der_ext.push(0x20);
        der_ext.extend_from_slice(&digest);

        // id-pe-acmeIdentifier OID: 1.3.6.1.5.5.7.1.31
        let mut ext = CustomExtension::from_oid_content(&[1, 3, 6, 1, 5, 5, 7, 1, 31], der_ext);
        ext.set_criticality(true);

        let mut params = CertificateParams::new(vec![domain.to_ascii_lowercase()])
            .map_err(|e| ComfortError::tls(format!("invalid ACME domain: {e}")))?;
        params.custom_extensions.push(ext);

        let kp = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
            .map_err(|e| ComfortError::tls(e.to_string()))?;
        let cert = params
            .self_signed(&kp)
            .map_err(|e| ComfortError::tls(e.to_string()))?;

        #[allow(deprecated)]
        let provider = default_provider();
        let (ck, _) = parse_certified_key_and_meta(
            cert.pem().as_bytes(),
            kp.serialize_pem().as_bytes(),
            &provider,
            1,
        )?;

        let mut guard = match self.alpn_certs.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let now = now_unix_secs();
        guard.retain(|_, (_, exp)| *exp > now);
        if guard.len() >= 128 {
            return Err(ComfortError::limit_exceeded("ACME ALPN store full"));
        }
        guard.insert(
            domain.to_ascii_lowercase(),
            (
                ck,
                now.saturating_add(i64::try_from(ttl_secs).unwrap_or(300)),
            ),
        );
        Ok(())
    }

    fn resolve_alpn01(&self, sni: &str) -> Option<Arc<CertifiedKey>> {
        let now = now_unix_secs();
        let guard = match self.alpn_certs.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard
            .get(&sni.to_ascii_lowercase())
            .filter(|(_, exp)| *exp > now)
            .map(|(ck, _)| Arc::clone(ck))
    }
}

/// Zero-downtime hot-reloadable TLS certificate manager and `rustls` resolver.
#[derive(Debug)]
pub struct TlsCertManager {
    provider: Arc<CryptoProvider>,
    active: RwLock<ActiveTlsSlot>,
    acme: Arc<AcmeChallengeStore>,
}

impl TlsCertManager {
    /// Initializes a TLS certificate manager from PEM certificate chain and private key bytes.
    pub fn from_pem_bytes(
        cert_pem: &[u8],
        key_pem: &[u8],
        acme: Arc<AcmeChallengeStore>,
    ) -> ComfortResult<Arc<Self>> {
        #[allow(deprecated)]
        let provider = Arc::new(default_provider());
        let (certified_key, metadata) =
            parse_certified_key_and_meta(cert_pem, key_pem, &provider, 1)?;
        Ok(Arc::new(Self {
            provider,
            active: RwLock::new(ActiveTlsSlot {
                certified_key,
                metadata,
            }),
            acme,
        }))
    }

    /// Loads initial PEM certificate chain and private key from disk files.
    pub fn from_pem_files(
        cert_path: impl AsRef<Path>,
        key_path: impl AsRef<Path>,
        acme: Arc<AcmeChallengeStore>,
    ) -> ComfortResult<Arc<Self>> {
        let cert_bytes = std::fs::read(cert_path.as_ref())
            .map_err(|e| ComfortError::tls(format!("failed reading TLS cert file: {e}")))?;
        let key_bytes = std::fs::read(key_path.as_ref())
            .map_err(|e| ComfortError::tls(format!("failed reading TLS key file: {e}")))?;
        Self::from_pem_bytes(&cert_bytes, &key_bytes, acme)
    }

    /// Atomically validates and swaps in a new PEM certificate/key pair with zero connection drops.
    ///
    /// If the new certificate or key is malformed or mismatched, the existing certificate remains active.
    pub fn reload_from_pem_bytes(
        &self,
        cert_pem: &[u8],
        key_pem: &[u8],
    ) -> ComfortResult<CertificateMetadata> {
        let next_gen = {
            let guard = match self.active.read() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.metadata.reload_generation + 1
        };
        let (certified_key, metadata) =
            parse_certified_key_and_meta(cert_pem, key_pem, &self.provider, next_gen)?;
        let mut guard = match self.active.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.certified_key = certified_key;
        guard.metadata = metadata.clone();
        Ok(metadata)
    }

    /// Atomically reloads PEM files from disk.
    pub fn reload_from_pem_files(
        &self,
        cert_path: impl AsRef<Path>,
        key_path: impl AsRef<Path>,
    ) -> ComfortResult<CertificateMetadata> {
        let cert_bytes = std::fs::read(cert_path.as_ref())
            .map_err(|e| ComfortError::tls(format!("failed reading TLS cert file: {e}")))?;
        let key_bytes = std::fs::read(key_path.as_ref())
            .map_err(|e| ComfortError::tls(format!("failed reading TLS key file: {e}")))?;
        self.reload_from_pem_bytes(&cert_bytes, &key_bytes)
    }

    /// Returns metadata and expiration timestamps for the currently active leaf certificate.
    pub fn metadata(&self) -> CertificateMetadata {
        let guard = match self.active.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.metadata.clone()
    }

    /// Returns the shared [`AcmeChallengeStore`].
    pub fn acme_store(&self) -> &Arc<AcmeChallengeStore> {
        &self.acme
    }

    /// Builds a hardened `rustls::ServerConfig` preferring TLS 1.3 (and optionally TLS 1.2).
    pub fn build_server_config(
        self: &Arc<Self>,
        allow_tls12: bool,
    ) -> ComfortResult<Arc<ServerConfig>> {
        let versions: &[&'static rustls::SupportedProtocolVersion] = if allow_tls12 {
            &[&rustls::version::TLS13, &rustls::version::TLS12]
        } else {
            &[&rustls::version::TLS13]
        };

        let mut cfg = ServerConfig::builder_with_provider(Arc::clone(&self.provider))
            .with_protocol_versions(versions)
            .map_err(|e| ComfortError::tls(format!("TLS protocol version setup failed: {e}")))?
            .with_no_client_auth()
            .with_cert_resolver(Arc::clone(self) as Arc<dyn ResolvesServerCert>);

        cfg.alpn_protocols = vec![
            b"h2".to_vec(),
            b"http/1.1".to_vec(),
            ALPN_ACME_TLS_1.to_vec(),
        ];
        Ok(Arc::new(cfg))
    }
}

impl ResolvesServerCert for TlsCertManager {
    fn resolve(&self, client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let asks_acme_alpn = client_hello
            .alpn()
            .map(|mut protos| protos.any(|p| p == ALPN_ACME_TLS_1))
            .unwrap_or(false);

        if asks_acme_alpn {
            if let Some(sni) = client_hello.server_name() {
                if let Some(acme_ck) = self.acme.resolve_alpn01(sni) {
                    return Some(acme_ck);
                }
            }
            return None;
        }

        let guard = match self.active.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        Some(Arc::clone(&guard.certified_key))
    }
}

/// Builds a secure `rustls::ClientConfig` enforcing full hostname & CA chain verification (Mozilla roots + optional extra PEM root).
///
/// Insecure certificate verification bypasses are intentionally omitted.
pub fn build_secure_client_config(
    extra_root_pem: Option<&[u8]>,
) -> ComfortResult<Arc<ClientConfig>> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    if let Some(pem) = extra_root_pem {
        let mut reader = BufReader::new(pem);
        let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut reader)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| ComfortError::tls(format!("invalid extra root PEM: {e}")))?;
        for cert in certs {
            roots
                .add(cert)
                .map_err(|e| ComfortError::tls(format!("failed adding root CA: {e}")))?;
        }
    }

    #[allow(deprecated)]
    let provider = Arc::new(default_provider());
    let mut cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| ComfortError::tls(e.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(cfg))
}
