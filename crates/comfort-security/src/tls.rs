//! S1 Comfort TLS: `rustls` server/client configuration, atomic PEM hot-reload,
//! X.509 certificate expiration monitoring, and ACME HTTP-01 / TLS-ALPN-01 challenge responder.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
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
use rustls::server::{ClientHello, ParsedCertificate, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use rustls_pki_types::{
    pem::PemObject, CertificateDer, DnsName, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName,
};
use sha2::{Digest, Sha256};
use x509_parser::prelude::{FromDer, X509Certificate};
use zeroize::Zeroizing;

/// ALPN protocol identifier for RFC 8737 ACME TLS-ALPN-01 validation.
pub const ALPN_ACME_TLS_1: &[u8] = b"acme-tls/1";

const MAX_ACME_KEY_AUTHORIZATION_BYTES: usize = 256;
const MAX_SNI_CERTIFICATES: usize = 128;
const MAX_CERT_PEM_BYTES: usize = 256 * 1024;
const MAX_KEY_PEM_BYTES: usize = 32 * 1024;

fn validate_key_authorization(value: &str) -> ComfortResult<()> {
    if value.is_empty()
        || value.len() > MAX_ACME_KEY_AUTHORIZATION_BYTES
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(ComfortError::validation("invalid ACME key authorization"));
    }
    Ok(())
}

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

fn read_pem_file(path: &Path, limit: usize) -> ComfortResult<Zeroizing<Vec<u8>>> {
    let file = File::open(path)
        .map_err(|err| ComfortError::tls(format!("failed opening TLS PEM: {err}")))?;
    let meta = file
        .metadata()
        .map_err(|err| ComfortError::tls(format!("failed inspecting TLS PEM: {err}")))?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(ComfortError::tls(
            "TLS PEM must be a regular file within the size limit",
        ));
    }
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| ComfortError::tls(format!("failed reading TLS PEM: {err}")))?;
    if bytes.len() > limit {
        return Err(ComfortError::tls("TLS PEM exceeds size limit"));
    }
    Ok(bytes)
}

fn parse_certified_key_and_meta(
    cert_pem: &[u8],
    key_pem: &[u8],
    provider: &CryptoProvider,
    generation: u64,
) -> ComfortResult<(Arc<CertifiedKey>, CertificateMetadata)> {
    if cert_pem.len() > MAX_CERT_PEM_BYTES || key_pem.len() > MAX_KEY_PEM_BYTES {
        return Err(ComfortError::tls("TLS PEM exceeds size limit"));
    }
    let certs = CertificateDer::pem_reader_iter(cert_pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ComfortError::tls(format!("failed parsing PEM certificate chain: {e}")))?;
    if certs.is_empty() {
        return Err(ComfortError::tls("PEM certificate chain is empty"));
    }

    let priv_key = PrivateKeyDer::from_pem_reader(key_pem)
        .map_err(|e| ComfortError::tls(format!("failed parsing PEM private key: {e}")))?;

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
        validate_key_authorization(key_authorization)?;
        let mut guard = match self.http_tokens.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let now = now_unix_secs();
        guard.retain(|_, v| v.expires_unix > now);
        if guard.len() >= 256 && !guard.contains_key(token) {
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

    /// Removes a completed HTTP-01 challenge token immediately.
    pub fn remove_http01(&self, token: &str) -> bool {
        let mut guard = match self.http_tokens.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.remove(token).is_some()
    }

    /// Generates and registers an RFC 8737 `acme-tls/1` validation certificate for `domain`.
    pub fn register_tls_alpn01(
        &self,
        domain: &str,
        key_authorization: &str,
        ttl_secs: u64,
    ) -> ComfortResult<()> {
        validate_key_authorization(key_authorization)?;
        let dns_name = rustls_pki_types::DnsName::try_from(domain)
            .map_err(|_| ComfortError::validation("invalid ACME domain"))?;
        let normalized_domain = dns_name.as_ref().to_ascii_lowercase();
        let digest = Sha256::digest(key_authorization.as_bytes());
        // ASN.1 DER OCTET STRING (tag 0x04, len 0x20 = 32 bytes) per RFC 8737 Section 3:
        let mut der_ext = Vec::with_capacity(34);
        der_ext.push(0x04);
        der_ext.push(0x20);
        der_ext.extend_from_slice(&digest);

        // id-pe-acmeIdentifier OID: 1.3.6.1.5.5.7.1.31
        let mut ext = CustomExtension::from_oid_content(&[1, 3, 6, 1, 5, 5, 7, 1, 31], der_ext);
        ext.set_criticality(true);

        let mut params = CertificateParams::new(vec![normalized_domain.clone()])
            .map_err(|e| ComfortError::tls(format!("invalid ACME domain: {e}")))?;
        params.custom_extensions.push(ext);

        let kp = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
            .map_err(|e| ComfortError::tls(e.to_string()))?;
        let cert = params
            .self_signed(&kp)
            .map_err(|e| ComfortError::tls(e.to_string()))?;

        #[allow(deprecated)]
        let provider = default_provider();
        // rcgen signed this certificate with this exact key. The ACME critical
        // extension is intentionally unsupported by ordinary WebPKI validation.
        let signing_key = provider
            .key_provider
            .load_private_key(PrivatePkcs8KeyDer::from(kp.serialize_der()).into())
            .map_err(|err| ComfortError::tls(format!("invalid ACME signing key: {err}")))?;
        let ck = Arc::new(CertifiedKey::new(vec![cert.der().clone()], signing_key));

        let mut guard = match self.alpn_certs.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let now = now_unix_secs();
        guard.retain(|_, (_, exp)| *exp > now);
        if guard.len() >= 128 && !guard.contains_key(&normalized_domain) {
            return Err(ComfortError::limit_exceeded("ACME ALPN store full"));
        }
        guard.insert(
            normalized_domain,
            (
                ck,
                now.saturating_add(i64::try_from(ttl_secs).unwrap_or(300)),
            ),
        );
        Ok(())
    }

    /// Removes a completed TLS-ALPN-01 challenge certificate immediately.
    pub fn remove_tls_alpn01(&self, domain: &str) -> bool {
        let mut guard = match self.alpn_certs.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.remove(&domain.to_ascii_lowercase()).is_some()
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
    domains: RwLock<HashMap<DnsName<'static>, ActiveTlsSlot>>,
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
            domains: RwLock::new(HashMap::new()),
            acme,
        }))
    }

    /// Loads initial PEM certificate chain and private key from disk files.
    pub fn from_pem_files(
        cert_path: impl AsRef<Path>,
        key_path: impl AsRef<Path>,
        acme: Arc<AcmeChallengeStore>,
    ) -> ComfortResult<Arc<Self>> {
        let cert_bytes = read_pem_file(cert_path.as_ref(), MAX_CERT_PEM_BYTES)?;
        let key_bytes = read_pem_file(key_path.as_ref(), MAX_KEY_PEM_BYTES)?;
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
        let (certified_key, mut metadata) =
            parse_certified_key_and_meta(cert_pem, key_pem, &self.provider, 1)?;
        let mut guard = self
            .active
            .write()
            .unwrap_or_else(|error| error.into_inner());
        metadata.reload_generation = guard.metadata.reload_generation.saturating_add(1);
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
        let cert_bytes = read_pem_file(cert_path.as_ref(), MAX_CERT_PEM_BYTES)?;
        let key_bytes = read_pem_file(key_path.as_ref(), MAX_KEY_PEM_BYTES)?;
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

    /// Registers or rotates a certificate for an explicit DNS name on this listener.
    ///
    /// The leaf certificate must cover the name. The table accepts up to 128 names.
    /// Unknown SNI continues to use the default certificate.
    pub fn set_domain_certificate(
        &self,
        name: &str,
        cert_pem: &[u8],
        key_pem: &[u8],
    ) -> ComfortResult<CertificateMetadata> {
        let dns_name = DnsName::try_from(name)
            .map_err(|_| ComfortError::validation("invalid TLS domain"))?
            .to_lowercase_owned();
        let (certified_key, mut metadata) =
            parse_certified_key_and_meta(cert_pem, key_pem, &self.provider, 1)?;
        certified_key
            .end_entity_cert()
            .and_then(ParsedCertificate::try_from)
            .and_then(|parsed| {
                rustls::client::verify_server_name(&parsed, &ServerName::DnsName(dns_name.clone()))
            })
            .map_err(|err| {
                ComfortError::tls(format!(
                    "TLS certificate does not cover configured SNI: {err}"
                ))
            })?;

        let mut domains = self
            .domains
            .write()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(existing) = domains.get(&dns_name) {
            metadata.reload_generation = existing.metadata.reload_generation.saturating_add(1);
        } else if domains.len() >= MAX_SNI_CERTIFICATES {
            return Err(ComfortError::limit_exceeded(
                "TLS domain certificate limit reached",
            ));
        }
        domains.insert(
            dns_name,
            ActiveTlsSlot {
                certified_key,
                metadata: metadata.clone(),
            },
        );
        Ok(metadata)
    }

    /// Removes a named certificate. Existing connections continue with their negotiated TLS session.
    pub fn remove_domain_certificate(&self, name: &str) -> bool {
        let Ok(name) = DnsName::try_from(name) else {
            return false;
        };
        self.domains
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&name.to_lowercase_owned())
            .is_some()
    }

    /// Reports the soonest leaf expiry among the default certificate and configured SNI names.
    pub fn earliest_expiry_remaining_secs(&self, now_secs: i64) -> i64 {
        let default_expiry = self
            .active
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .metadata
            .remaining_secs(now_secs);
        self.domains
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .values()
            .map(|slot| slot.metadata.remaining_secs(now_secs))
            .fold(default_expiry, i64::min)
    }

    /// Returns metadata for a specific configured SNI domain, if registered.
    pub fn domain_metadata(&self, name: &str) -> Option<CertificateMetadata> {
        let dns_name = DnsName::try_from(name).ok()?.to_lowercase_owned();
        self.domains
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .get(&dns_name)
            .map(|slot| slot.metadata.clone())
    }

    /// Lists all configured SNI domain names in ascending lexicographical order.
    pub fn configured_domains(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .domains
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .keys()
            .map(|k| k.as_ref().to_owned())
            .collect();
        out.sort_unstable();
        out
    }

    /// Evaluates [`CertExpiryStatus`] across the default certificate (`"<default>"`) and every SNI slot.
    pub fn all_certificate_statuses(
        &self,
        now_secs: i64,
    ) -> Vec<(String, CertificateMetadata, CertExpiryStatus)> {
        let mut out = Vec::new();
        let default_meta = self.metadata();
        let default_status = default_meta.status_at(now_secs);
        out.push(("<default>".to_owned(), default_meta, default_status));

        let domains = self
            .domains
            .read()
            .unwrap_or_else(|error| error.into_inner());
        let mut named: Vec<(String, CertificateMetadata, CertExpiryStatus)> = domains
            .iter()
            .map(|(k, slot)| {
                let st = slot.metadata.status_at(now_secs);
                (k.as_ref().to_owned(), slot.metadata.clone(), st)
            })
            .collect();
        named.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        out.extend(named);
        out
    }

    /// Reports the most urgent [`CertExpiryStatus`] across the default and all SNI certificates.
    pub fn worst_expiry_status(&self, now_secs: i64) -> CertExpiryStatus {
        fn rank(status: CertExpiryStatus) -> u8 {
            match status {
                CertExpiryStatus::Healthy => 0,
                CertExpiryStatus::Warning => 1,
                CertExpiryStatus::Critical => 2,
                CertExpiryStatus::ExpiredOrNotYetValid => 3,
            }
        }
        self.all_certificate_statuses(now_secs)
            .into_iter()
            .map(|(_, _, st)| st)
            .max_by_key(|st| rank(*st))
            .unwrap_or(CertExpiryStatus::Healthy)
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
        self.server_config(allow_tls12, None)
    }

    /// Requires a TLS 1.3 client certificate signed by the supplied private roots.
    /// The caller must authorize the verified service identity separately.
    ///
    /// ```
    /// # use comfort_security::tls::TlsCertManager;
    /// # fn configure(manager: &std::sync::Arc<TlsCertManager>, ca: &[u8])->comfort_core::ComfortResult<()> {
    /// let config=manager.build_mtls_server_config(ca)?;
    /// assert_eq!(config.max_early_data_size,0);
    /// # Ok(()) }
    /// ```
    pub fn build_mtls_server_config(
        self: &Arc<Self>,
        client_ca_pem: &[u8],
    ) -> ComfortResult<Arc<ServerConfig>> {
        self.server_config(false, Some(client_ca_pem))
    }

    fn server_config(
        self: &Arc<Self>,
        allow_tls12: bool,
        client_ca: Option<&[u8]>,
    ) -> ComfortResult<Arc<ServerConfig>> {
        let versions: &[&'static rustls::SupportedProtocolVersion] = if allow_tls12 {
            &[&rustls::version::TLS13, &rustls::version::TLS12]
        } else {
            &[&rustls::version::TLS13]
        };

        let builder = ServerConfig::builder_with_provider(Arc::clone(&self.provider))
            .with_protocol_versions(versions)
            .map_err(|e| ComfortError::tls(format!("TLS protocol version setup failed: {e}")))?;
        let builder = if let Some(ca) = client_ca {
            let roots = service_roots(ca)?;
            let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
                Arc::new(roots),
                Arc::clone(&self.provider),
            )
            .build()
            .map_err(|_| ComfortError::tls("invalid client trust roots"))?;
            builder.with_client_cert_verifier(verifier)
        } else {
            builder.with_no_client_auth()
        };
        let mut cfg = builder.with_cert_resolver(Arc::clone(self) as Arc<dyn ResolvesServerCert>);

        // Application requests can mutate state. Never accept replayable TLS early data.
        cfg.max_early_data_size = 0;
        cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        if client_ca.is_none() {
            cfg.alpn_protocols.push(ALPN_ACME_TLS_1.to_vec());
        }
        Ok(Arc::new(cfg))
    }
}

impl ResolvesServerCert for TlsCertManager {
    fn resolve(&self, client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        if let Some(mut protocols) = client_hello.alpn() {
            let first = protocols.next();
            if first == Some(ALPN_ACME_TLS_1) && protocols.next().is_none() {
                return client_hello
                    .server_name()
                    .and_then(|sni| self.acme.resolve_alpn01(sni));
            }
            // An ACME certificate is only selected for a validation-only connection.
            // If ACME is offered alongside HTTP, the configured HTTP ALPNs have priority.
        }

        if let Some(name) = client_hello
            .server_name()
            .and_then(|name| DnsName::try_from(name).ok())
        {
            let domains = self
                .domains
                .read()
                .unwrap_or_else(|error| error.into_inner());
            if let Some(slot) = domains.get(&name) {
                return Some(Arc::clone(&slot.certified_key));
            }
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
        let certs = CertificateDer::pem_reader_iter(pem)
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

fn service_roots(pem: &[u8]) -> ComfortResult<RootCertStore> {
    if pem.len() > MAX_CERT_PEM_BYTES {
        return Err(ComfortError::tls("CA bundle too large"));
    }
    let mut roots = RootCertStore::empty();
    for cert in CertificateDer::pem_reader_iter(pem) {
        roots
            .add(cert.map_err(|_| ComfortError::tls("invalid CA bundle"))?)
            .map_err(|_| ComfortError::tls("invalid trust anchor"))?;
    }
    if roots.is_empty() {
        return Err(ComfortError::tls("empty service trust store"));
    }
    Ok(roots)
}

/// Builds a TLS 1.3 client with an explicit service trust store and client identity.
/// Use a verified DNS name on connection. Public web roots are excluded.
///
/// ```
/// # use comfort_security::tls::build_mtls_client_config;
/// # fn configure(ca:&[u8],chain:&[u8],key:&[u8])->comfort_core::ComfortResult<()> {
/// let config=build_mtls_client_config(ca,chain,key)?;
/// assert!(!config.enable_early_data);
/// # Ok(()) }
/// ```
pub fn build_mtls_client_config(
    ca: &[u8],
    chain: &[u8],
    key: &[u8],
) -> ComfortResult<Arc<ClientConfig>> {
    if chain.len() > MAX_CERT_PEM_BYTES || key.len() > MAX_KEY_PEM_BYTES {
        return Err(ComfortError::tls("identity exceeds PEM budget"));
    }
    let roots = service_roots(ca)?;
    let certs = CertificateDer::pem_reader_iter(chain)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| ComfortError::tls("invalid client chain"))?;
    let key =
        PrivateKeyDer::from_pem_reader(key).map_err(|_| ComfortError::tls("invalid client key"))?;
    #[allow(deprecated)]
    let provider = Arc::new(default_provider());
    let mut cfg = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| ComfortError::tls("TLS 1.3 unavailable"))?
        .with_root_certificates(roots)
        .with_client_auth_cert(certs, key)
        .map_err(|_| ComfortError::tls("invalid client identity"))?;
    cfg.enable_early_data = false;
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(cfg))
}

#[test]
fn service_handshake_requires_trusted_client() {
    let (server, key) = generate_self_signed_pem(&["localhost"]).unwrap();
    let (client, client_key) = generate_self_signed_pem(&["worker"]).unwrap();
    let mgr = TlsCertManager::from_pem_bytes(
        server.as_bytes(),
        key.as_bytes(),
        Arc::new(AcmeChallengeStore::new()),
    )
    .unwrap();
    assert!(mgr.build_mtls_server_config(b"").is_err());
    let exchange = |c: Arc<ClientConfig>| -> Result<bool, rustls::Error> {
        let mut client_conn =
            rustls::ClientConnection::new(c, ServerName::try_from("localhost").unwrap())?;
        let mut server_conn = rustls::ServerConnection::new(
            mgr.build_mtls_server_config(client.as_bytes()).unwrap(),
        )?;
        for _ in 0..8 {
            let mut packet = Vec::new();
            client_conn.write_tls(&mut packet).unwrap();
            server_conn.read_tls(&mut packet.as_slice()).unwrap();
            server_conn.process_new_packets()?;
            packet.clear();
            server_conn.write_tls(&mut packet).unwrap();
            client_conn.read_tls(&mut packet.as_slice()).unwrap();
            client_conn.process_new_packets()?;
            if !client_conn.is_handshaking() && !server_conn.is_handshaking() {
                return Ok(server_conn.peer_certificates().is_some());
            }
        }
        Ok(false)
    };
    assert!(exchange(
        build_mtls_client_config(server.as_bytes(), client.as_bytes(), client_key.as_bytes())
            .unwrap()
    )
    .unwrap());
    assert!(exchange(build_secure_client_config(Some(server.as_bytes())).unwrap()).is_err());
    assert!(exchange(
        build_mtls_client_config(server.as_bytes(), server.as_bytes(), key.as_bytes()).unwrap()
    )
    .is_err());
}
