//! Complete RFC 8555 ACME certificate issuance, multi-domain SAN CSR finalization,
//! HTTP-01 / TLS-ALPN-01 challenge orchestration, and automated zero-downtime renewal.
//!
//! Security properties:
//! - Outbound ACME directory/CA requests strictly require `https://` with full hostname and CA
//!   chain verification (`build_secure_client_config`, supporting Let's Encrypt production, Let's
//!   Encrypt staging, or an authorized local ACME root CA via `extra_ca_root_pem`).
//! - JWS requests use ECDSA P-256 (`ES256`) via `ring` with single-use `Replay-Nonce` tracking
//!   and bounded automatic retry on `urn:ietf:params:acme:error:badNonce`.
//! - Private keys are wrapped in [`SecretValue`] (`Zeroize`/zero-on-drop, redacted `Debug`) and
//!   persisted with mode `0600` on Unix when file output is configured.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use bytes::Bytes;
use comfort_core::{ComfortError, ComfortResult};
use comfort_net::ShutdownController;
use comfort_security::auth::SecretValue;
use comfort_security::metrics::SentinelMetrics;
use comfort_security::tls::{
    build_secure_client_config, CertExpiryStatus, CertificateMetadata, TlsCertManager,
};
use http::{Method, Request, StatusCode, Uri};
use http_body_util::{BodyExt, Full, Limited};
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioIo;
use rcgen::{CertificateParams, DistinguishedName, DnType, KeyPair, PKCS_ECDSA_P256_SHA256};
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair as _, ECDSA_P256_SHA256_FIXED_SIGNING};
use rustls_pki_types::{pem::PemObject, CertificateDer, DnsName, ServerName};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

const MAX_ACME_RESPONSE_BYTES: usize = 512 * 1024;
const DEFAULT_CHALLENGE_TTL_SECS: u64 = 300;

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// ACME domain-control validation method (RFC 8555 / RFC 8737).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AcmeChallengeKind {
    /// RFC 8555 Section 8.3 `http-01` (`GET /.well-known/acme-challenge/<token>`).
    Http01,
    /// RFC 8737 `tls-alpn-01` (`ALPN = "acme-tls/1"` with critical `id-pe-acmeIdentifier`).
    TlsAlpn01,
}

impl AcmeChallengeKind {
    const fn wire_type(self) -> &'static str {
        match self {
            Self::Http01 => "http-01",
            Self::TlsAlpn01 => "tls-alpn-01",
        }
    }
}

/// Validated configuration for [`AcmeClient`].
#[derive(Clone, Debug)]
pub struct AcmeClientConfig {
    /// HTTPS URL of the ACME directory (e.g. Let's Encrypt staging or local Pebble/test CA).
    pub directory_url: String,
    /// Contact URIs (`mailto:ops@example.com`).
    pub contact_emails: Vec<String>,
    /// Subject Alternative Name (SAN) DNS domains to request (`1..=32`).
    pub domains: Vec<String>,
    /// Preferred ACME challenge type (`Http01` or `TlsAlpn01`).
    pub preferred_challenge: AcmeChallengeKind,
    /// Optional additional trusted root CA PEM (for Let's Encrypt Staging or local ACME test CA).
    pub extra_ca_root_pem: Option<Vec<u8>>,
    /// Interval between authorization/order polling requests.
    pub poll_interval: Duration,
    /// Maximum polling attempts per authorization or order finalization.
    pub max_poll_attempts: usize,
    /// Per-HTTP request timeout against the ACME server.
    pub request_timeout: Duration,
    /// Remaining validity threshold (seconds) at or below which automatic renewal triggers.
    pub renew_before_secs: i64,
    /// Optional atomic PEM certificate output path on disk.
    pub persist_cert_path: Option<PathBuf>,
    /// Optional atomic PEM private key output path on disk (`0600` on Unix).
    pub persist_key_path: Option<PathBuf>,
}

impl AcmeClientConfig {
    /// Validates ACME configuration invariants before network activity.
    pub fn validate(&self) -> ComfortResult<()> {
        let uri: Uri = self
            .directory_url
            .parse()
            .map_err(|e| ComfortError::config(format!("invalid ACME directory_url: {e}")))?;
        if uri.scheme_str() != Some("https") {
            return Err(ComfortError::config(
                "ACME directory_url must use https:// scheme",
            ));
        }
        if uri.host().is_none() {
            return Err(ComfortError::config("ACME directory_url missing host"));
        }
        if self.domains.is_empty() || self.domains.len() > 32 {
            return Err(ComfortError::config(
                "ACME domains must specify 1..=32 DNS names",
            ));
        }
        for domain in &self.domains {
            DnsName::try_from(domain.as_str())
                .map_err(|_| ComfortError::config(format!("invalid ACME DNS domain '{domain}'")))?;
        }
        if self.max_poll_attempts == 0 || self.max_poll_attempts > 120 {
            return Err(ComfortError::config(
                "ACME max_poll_attempts must be 1..=120",
            ));
        }
        if self.renew_before_secs < 60 {
            return Err(ComfortError::config(
                "ACME renew_before_secs must be >= 60 seconds",
            ));
        }
        Ok(())
    }
}

/// Newly issued X.509 certificate chain and zeroized private key returned by [`AcmeClient`].
#[derive(Clone, Debug)]
pub struct IssuedCertificate {
    /// Full PEM certificate chain (leaf followed by intermediates).
    pub cert_chain_pem: String,
    /// Leaf PKCS#8 private key PEM wrapped in [`SecretValue`].
    pub private_key_pem: SecretValue,
    /// Parsed leaf certificate metadata after atomic installation into [`TlsCertManager`].
    pub metadata: CertificateMetadata,
}

/// ECDSA P-256 (`ES256`) ACME account signing key.
pub struct AcmeAccountKey {
    rng: SystemRandom,
    key_pair: EcdsaKeyPair,
    pkcs8_der: SecretValue,
    jwk_x_b64: String,
    jwk_y_b64: String,
    thumbprint_b64: String,
}

impl std::fmt::Debug for AcmeAccountKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcmeAccountKey")
            .field("thumbprint", &self.thumbprint_b64)
            .finish_non_exhaustive()
    }
}

impl AcmeAccountKey {
    /// Generates a fresh ECDSA P-256 ACME account key using OS CSPRNG.
    pub fn generate() -> ComfortResult<Self> {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
            .map_err(|_| ComfortError::tls("failed generating ACME P-256 account key"))?;
        Self::from_pkcs8_der(pkcs8.as_ref())
    }

    /// Loads an existing ECDSA P-256 ACME account key from PKCS#8 DER bytes.
    pub fn from_pkcs8_der(der: &[u8]) -> ComfortResult<Self> {
        let rng = SystemRandom::new();
        let key_pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, der, &rng)
            .map_err(|_| ComfortError::tls("failed loading ACME ECDSA P-256 PKCS#8 account key"))?;
        let pub_bytes = key_pair.public_key().as_ref();
        if pub_bytes.len() != 65 || pub_bytes[0] != 0x04 {
            return Err(ComfortError::tls(
                "unexpected uncompressed P-256 public key format",
            ));
        }
        let jwk_x_b64 = URL_SAFE_NO_PAD.encode(&pub_bytes[1..33]);
        let jwk_y_b64 = URL_SAFE_NO_PAD.encode(&pub_bytes[33..65]);
        // RFC 7638 Section 3.1: lexicographical member order `crv`, `kty`, `x`, `y` with no whitespace!
        let canonical_jwk = format!(
            "{{\"crv\":\"P-256\",\"kty\":\"EC\",\"x\":\"{jwk_x_b64}\",\"y\":\"{jwk_y_b64}\"}}"
        );
        let thumbprint_b64 = URL_SAFE_NO_PAD.encode(Sha256::digest(canonical_jwk.as_bytes()));

        Ok(Self {
            rng,
            key_pair,
            pkcs8_der: SecretValue::new(der.to_vec()),
            jwk_x_b64,
            jwk_y_b64,
            thumbprint_b64,
        })
    }

    /// Exports raw PKCS#8 DER bytes wrapped in [`SecretValue`] for encrypted operator backup.
    pub fn pkcs8_der(&self) -> &SecretValue {
        &self.pkcs8_der
    }

    /// RFC 7638 JWK SHA-256 thumbprint (`base64url`).
    pub fn jwk_thumbprint(&self) -> &str {
        &self.thumbprint_b64
    }

    /// Computes RFC 8555 Section 8.1 `keyAuthorization` (`"{token}.{thumbprint}"`).
    pub fn key_authorization(&self, token: &str) -> String {
        format!("{token}.{}", self.thumbprint_b64)
    }

    fn sign_jws(
        &self,
        url: &str,
        nonce: &str,
        kid: Option<&str>,
        payload_json: Option<&str>,
    ) -> ComfortResult<Vec<u8>> {
        let protected_json = match kid {
            Some(account_url) => serde_json::json!({
                "alg": "ES256",
                "kid": account_url,
                "nonce": nonce,
                "url": url,
            }),
            None => serde_json::json!({
                "alg": "ES256",
                "jwk": {
                    "crv": "P-256",
                    "kty": "EC",
                    "x": self.jwk_x_b64,
                    "y": self.jwk_y_b64,
                },
                "nonce": nonce,
                "url": url,
            }),
        };
        let protected_b64 = URL_SAFE_NO_PAD.encode(protected_json.to_string().as_bytes());
        let payload_b64 = match payload_json {
            Some(p) => URL_SAFE_NO_PAD.encode(p.as_bytes()),
            None => String::new(), // RFC 8555 Section 6.3 POST-as-GET
        };
        let signing_input = format!("{protected_b64}.{payload_b64}");
        let sig = self
            .key_pair
            .sign(&self.rng, signing_input.as_bytes())
            .map_err(|_| ComfortError::tls("ACME JWS ES256 signing failed"))?;
        let sig_b64 = URL_SAFE_NO_PAD.encode(sig.as_ref());

        let body = serde_json::json!({
            "protected": protected_b64,
            "payload": payload_b64,
            "signature": sig_b64,
        });
        serde_json::to_vec(&body).map_err(|e| ComfortError::tls(format!("JWS encode failed: {e}")))
    }
}

#[derive(Clone, Debug, Deserialize)]
struct AcmeDirectory {
    #[serde(rename = "newNonce")]
    new_nonce: String,
    #[serde(rename = "newAccount")]
    new_account: String,
    #[serde(rename = "newOrder")]
    new_order: String,
}

#[derive(Clone, Debug, Deserialize)]
struct AcmeOrderResponse {
    status: String,
    #[serde(default)]
    authorizations: Vec<String>,
    finalize: String,
    certificate: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct AcmeIdentifier {
    #[serde(rename = "type")]
    kind: String,
    value: String,
}

#[derive(Clone, Debug, Deserialize)]
struct AcmeChallengeDesc {
    #[serde(rename = "type")]
    kind: String,
    url: String,
    token: String,
    status: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct AcmeAuthzResponse {
    identifier: AcmeIdentifier,
    status: String,
    challenges: Vec<AcmeChallengeDesc>,
}

#[derive(Clone, Debug, Deserialize)]
struct AcmeProblem {
    #[serde(rename = "type")]
    problem_type: Option<String>,
    detail: Option<String>,
}

struct RawHttpsResponse {
    status: StatusCode,
    location: Option<String>,
    replay_nonce: Option<String>,
    body: Bytes,
}

/// Complete RFC 8555 ACME HTTPS client for certificate issuance, rotation, and renewal.
pub struct AcmeClient {
    cfg: AcmeClientConfig,
    account_key: AcmeAccountKey,
    tls_connector: TlsConnector,
    cached_nonce: Mutex<Option<String>>,
    account_kid: Mutex<Option<String>>,
    directory_cache: Mutex<Option<AcmeDirectory>>,
}

impl std::fmt::Debug for AcmeClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcmeClient")
            .field("directory_url", &self.cfg.directory_url)
            .field("domains", &self.cfg.domains)
            .field("preferred_challenge", &self.cfg.preferred_challenge)
            .finish_non_exhaustive()
    }
}

impl AcmeClient {
    /// Constructs a validated [`AcmeClient`] with `account_key`.
    pub fn new(cfg: AcmeClientConfig, account_key: AcmeAccountKey) -> ComfortResult<Self> {
        cfg.validate()?;
        let mut client_tls =
            (*build_secure_client_config(cfg.extra_ca_root_pem.as_deref())?).clone();
        client_tls.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Self {
            cfg,
            account_key,
            tls_connector: TlsConnector::from(Arc::new(client_tls)),
            cached_nonce: Mutex::new(None),
            account_kid: Mutex::new(None),
            directory_cache: Mutex::new(None),
        })
    }

    /// Borrows the ACME account key.
    pub fn account_key(&self) -> &AcmeAccountKey {
        &self.account_key
    }

    /// Returns the configuration.
    pub fn config(&self) -> &AcmeClientConfig {
        &self.cfg
    }

    async fn send_https(
        &self,
        method: Method,
        url: &str,
        content_type: Option<&'static str>,
        accept: &'static str,
        body: Bytes,
    ) -> ComfortResult<RawHttpsResponse> {
        let uri: Uri = url
            .parse()
            .map_err(|e| ComfortError::tls(format!("invalid ACME endpoint URL '{url}': {e}")))?;
        if uri.scheme_str() != Some("https") {
            return Err(ComfortError::tls(format!(
                "refusing non-HTTPS ACME endpoint '{url}'"
            )));
        }
        let host = uri
            .host()
            .ok_or_else(|| ComfortError::tls("ACME endpoint missing host"))?
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_owned();
        let port = uri.port_u16().unwrap_or(443);
        let path_and_query = uri
            .path_and_query()
            .map(|pq| pq.as_str().to_owned())
            .unwrap_or_else(|| "/".to_owned());

        let fut = async {
            let tcp = TcpStream::connect((host.as_str(), port))
                .await
                .map_err(|e| ComfortError::transport(format!("ACME TCP connect failed: {e}")))?;
            let _ = tcp.set_nodelay(true);
            let server_name = ServerName::try_from(host.clone())
                .map_err(|_| ComfortError::tls(format!("invalid ACME TLS server name '{host}'")))?;
            let tls_stream = self
                .tls_connector
                .connect(server_name, tcp)
                .await
                .map_err(|e| ComfortError::tls(format!("ACME TLS handshake failed: {e}")))?;

            let (mut sender, conn) =
                hyper::client::conn::http1::handshake(TokioIo::new(tls_stream))
                    .await
                    .map_err(|e| ComfortError::transport(format!("ACME HTTP handshake: {e}")))?;
            tokio::spawn(async move {
                let _ = conn.await;
            });

            let host_header = if port == 443 {
                host
            } else {
                format!("{host}:{port}")
            };
            let mut req_builder = Request::builder()
                .method(method)
                .uri(path_and_query)
                .header(http::header::HOST, host_header)
                .header(http::header::USER_AGENT, "Comfort-ACME/1.1")
                .header(http::header::ACCEPT, accept);
            if let Some(ct) = content_type {
                req_builder = req_builder.header(http::header::CONTENT_TYPE, ct);
            }
            let req = req_builder
                .body(Full::new(body))
                .map_err(|e| ComfortError::tls(format!("ACME request build error: {e}")))?;

            let resp = sender
                .send_request(req)
                .await
                .map_err(|e| ComfortError::transport(format!("ACME HTTP request error: {e}")))?;
            let status = resp.status();
            let location = resp
                .headers()
                .get(http::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let replay_nonce = resp
                .headers()
                .get("replay-nonce")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let collected = Limited::new(resp.into_body(), MAX_ACME_RESPONSE_BYTES)
                .collect()
                .await
                .map_err(|_| ComfortError::limit_exceeded("ACME response exceeded 512 KiB"))?
                .to_bytes();

            if let Some(ref n) = replay_nonce {
                let mut g = self
                    .cached_nonce
                    .lock()
                    .unwrap_or_else(|err| err.into_inner());
                *g = Some(n.clone());
            }

            Ok(RawHttpsResponse {
                status,
                location,
                replay_nonce,
                body: collected,
            })
        };

        tokio::time::timeout(self.cfg.request_timeout, fut)
            .await
            .map_err(|_| ComfortError::transport("ACME HTTPS request timed out"))?
    }

    async fn directory(&self) -> ComfortResult<AcmeDirectory> {
        {
            let g = self
                .directory_cache
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            if let Some(ref d) = *g {
                return Ok(d.clone());
            }
        }
        let resp = self
            .send_https(
                Method::GET,
                &self.cfg.directory_url,
                None,
                "application/json",
                Bytes::new(),
            )
            .await?;
        if !resp.status.is_success() {
            return Err(ComfortError::tls(format!(
                "ACME directory discovery failed with HTTP {}",
                resp.status
            )));
        }
        let dir: AcmeDirectory = serde_json::from_slice(&resp.body)
            .map_err(|e| ComfortError::tls(format!("invalid ACME directory JSON: {e}")))?;
        for endpoint in [&dir.new_nonce, &dir.new_account, &dir.new_order] {
            if !endpoint.starts_with("https://") {
                return Err(ComfortError::tls(
                    "ACME directory advertised non-HTTPS endpoint",
                ));
            }
        }
        let mut g = self
            .directory_cache
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        *g = Some(dir.clone());
        Ok(dir)
    }

    async fn take_or_fetch_nonce(&self, dir: &AcmeDirectory) -> ComfortResult<String> {
        {
            let mut g = self
                .cached_nonce
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            if let Some(nonce) = g.take() {
                return Ok(nonce);
            }
        }
        let resp = self
            .send_https(Method::HEAD, &dir.new_nonce, None, "*/*", Bytes::new())
            .await?;
        let mut g = self
            .cached_nonce
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        g.take()
            .or(resp.replay_nonce)
            .ok_or_else(|| ComfortError::tls("ACME newNonce response missing Replay-Nonce header"))
    }

    async fn post_signed(
        &self,
        dir: &AcmeDirectory,
        url: &str,
        kid: Option<&str>,
        payload_json: Option<&str>,
        accept: &'static str,
    ) -> ComfortResult<RawHttpsResponse> {
        for attempt in 0..3 {
            let nonce = self.take_or_fetch_nonce(dir).await?;
            let jws = self.account_key.sign_jws(url, &nonce, kid, payload_json)?;
            let resp = self
                .send_https(
                    Method::POST,
                    url,
                    Some("application/jose+json"),
                    accept,
                    Bytes::from(jws),
                )
                .await?;
            if resp.status == StatusCode::BAD_REQUEST && attempt < 2 {
                if let Ok(problem) = serde_json::from_slice::<AcmeProblem>(&resp.body) {
                    if problem
                        .problem_type
                        .as_deref()
                        .is_some_and(|t| t.ends_with(":badNonce"))
                    {
                        continue;
                    }
                }
            }
            return Ok(resp);
        }
        Err(ComfortError::tls("ACME badNonce retries exhausted"))
    }

    /// Registers or retrieves the ACME account URL (`kid`).
    pub async fn ensure_account(&self) -> ComfortResult<String> {
        {
            let g = self
                .account_kid
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            if let Some(ref kid) = *g {
                return Ok(kid.clone());
            }
        }
        let dir = self.directory().await?;
        let contacts: Vec<String> = self
            .cfg
            .contact_emails
            .iter()
            .map(|c| {
                if c.starts_with("mailto:") {
                    c.clone()
                } else {
                    format!("mailto:{c}")
                }
            })
            .collect();
        let payload = serde_json::json!({
            "termsOfServiceAgreed": true,
            "contact": contacts,
        })
        .to_string();
        let resp = self
            .post_signed(
                &dir,
                &dir.new_account,
                None,
                Some(&payload),
                "application/json",
            )
            .await?;
        if resp.status != StatusCode::CREATED && resp.status != StatusCode::OK {
            return Err(ComfortError::tls(format!(
                "ACME newAccount failed with HTTP {}",
                resp.status
            )));
        }
        let kid = resp
            .location
            .ok_or_else(|| ComfortError::tls("ACME newAccount missing Location header"))?;
        let mut g = self
            .account_kid
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        *g = Some(kid.clone());
        Ok(kid)
    }

    /// Executes a complete RFC 8555 ACME issuance/renewal workflow, validates the returned X.509
    /// chain against all configured SAN domains, atomically updates `tls_manager`, and optionally
    /// persists PEM files to disk.
    pub async fn issue_and_install(
        &self,
        tls_manager: &Arc<TlsCertManager>,
    ) -> ComfortResult<IssuedCertificate> {
        let dir = self.directory().await?;
        let kid = self.ensure_account().await?;

        let identifiers: Vec<serde_json::Value> = self
            .cfg
            .domains
            .iter()
            .map(|d| serde_json::json!({ "type": "dns", "value": d.to_ascii_lowercase() }))
            .collect();
        let order_payload = serde_json::json!({ "identifiers": identifiers }).to_string();
        let order_resp = self
            .post_signed(
                &dir,
                &dir.new_order,
                Some(&kid),
                Some(&order_payload),
                "application/json",
            )
            .await?;
        if order_resp.status != StatusCode::CREATED && order_resp.status != StatusCode::OK {
            return Err(ComfortError::tls(format!(
                "ACME newOrder failed with HTTP {}",
                order_resp.status
            )));
        }
        let order_url = order_resp
            .location
            .ok_or_else(|| ComfortError::tls("ACME newOrder missing Location header"))?;
        let order: AcmeOrderResponse = serde_json::from_slice(&order_resp.body)
            .map_err(|e| ComfortError::tls(format!("invalid ACME order JSON: {e}")))?;

        // Complete every authorization challenge:
        let mut registered_tokens: Vec<(AcmeChallengeKind, String)> = Vec::new();
        let authz_result = async {
            for authz_url in &order.authorizations {
                let authz_raw = self
                    .post_signed(&dir, authz_url, Some(&kid), None, "application/json")
                    .await?;
                if !authz_raw.status.is_success() {
                    return Err(ComfortError::tls(format!(
                        "ACME authorization fetch failed with HTTP {}",
                        authz_raw.status
                    )));
                }
                let authz: AcmeAuthzResponse = serde_json::from_slice(&authz_raw.body)
                    .map_err(|e| ComfortError::tls(format!("invalid ACME authz JSON: {e}")))?;
                if authz.status == "valid" {
                    continue;
                }
                if authz.identifier.kind != "dns" {
                    return Err(ComfortError::tls("unsupported non-DNS ACME identifier"));
                }
                let wanted = self.cfg.preferred_challenge.wire_type();
                let chal = authz
                    .challenges
                    .iter()
                    .find(|c| c.kind == wanted)
                    .ok_or_else(|| {
                        ComfortError::tls(format!(
                            "ACME server did not offer {wanted} challenge for {}",
                            authz.identifier.value
                        ))
                    })?;

                let key_auth = self.account_key.key_authorization(&chal.token);
                match self.cfg.preferred_challenge {
                    AcmeChallengeKind::Http01 => {
                        tls_manager.acme_store().register_http01(
                            &chal.token,
                            &key_auth,
                            DEFAULT_CHALLENGE_TTL_SECS,
                        )?;
                        registered_tokens.push((AcmeChallengeKind::Http01, chal.token.clone()));
                    }
                    AcmeChallengeKind::TlsAlpn01 => {
                        tls_manager.acme_store().register_tls_alpn01(
                            &authz.identifier.value,
                            &key_auth,
                            DEFAULT_CHALLENGE_TTL_SECS,
                        )?;
                        registered_tokens
                            .push((AcmeChallengeKind::TlsAlpn01, authz.identifier.value.clone()));
                    }
                }

                if chal.status.as_deref() != Some("valid") {
                    let trig = self
                        .post_signed(&dir, &chal.url, Some(&kid), Some("{}"), "application/json")
                        .await?;
                    if !trig.status.is_success() {
                        return Err(ComfortError::tls(format!(
                            "ACME challenge trigger failed with HTTP {}",
                            trig.status
                        )));
                    }
                }

                let mut validated = false;
                for _ in 0..self.cfg.max_poll_attempts {
                    let poll_raw = self
                        .post_signed(&dir, authz_url, Some(&kid), None, "application/json")
                        .await?;
                    let polled: AcmeAuthzResponse = serde_json::from_slice(&poll_raw.body)
                        .map_err(|e| ComfortError::tls(format!("ACME authz poll JSON: {e}")))?;
                    match polled.status.as_str() {
                        "valid" => {
                            validated = true;
                            break;
                        }
                        "pending" | "processing" => {
                            tokio::time::sleep(self.cfg.poll_interval).await;
                        }
                        other => {
                            return Err(ComfortError::tls(format!(
                                "ACME authorization for '{}' entered terminal status '{other}'",
                                authz.identifier.value
                            )));
                        }
                    }
                }
                if !validated {
                    return Err(ComfortError::tls(format!(
                        "ACME authorization polling timed out for '{}'",
                        authz.identifier.value
                    )));
                }
            }
            Ok(())
        }
        .await;

        // Always clean up ephemeral challenge tokens regardless of outcome:
        for (kind, key) in registered_tokens {
            match kind {
                AcmeChallengeKind::Http01 => {
                    tls_manager.acme_store().remove_http01(&key);
                }
                AcmeChallengeKind::TlsAlpn01 => {
                    tls_manager.acme_store().remove_tls_alpn01(&key);
                }
            }
        }
        authz_result?;

        // Generate fresh ECDSA P-256 leaf key + PKCS#10 CSR for all configured domains:
        let normalized_domains: Vec<String> = self
            .cfg
            .domains
            .iter()
            .map(|d| d.to_ascii_lowercase())
            .collect();
        let mut csr_params = CertificateParams::new(normalized_domains.clone())
            .map_err(|e| ComfortError::tls(format!("CSR SAN build failed: {e}")))?;
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, &normalized_domains[0]);
        csr_params.distinguished_name = dn;
        let leaf_key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
            .map_err(|e| ComfortError::tls(format!("CSR ECDSA P-256 keygen failed: {e}")))?;
        let csr = csr_params
            .serialize_request(&leaf_key)
            .map_err(|e| ComfortError::tls(format!("PKCS#10 CSR serialization failed: {e}")))?;
        let leaf_key_pem = SecretValue::new(leaf_key.serialize_pem().into_bytes());

        let finalize_payload =
            serde_json::json!({ "csr": URL_SAFE_NO_PAD.encode(csr.der()) }).to_string();
        let fin_resp = self
            .post_signed(
                &dir,
                &order.finalize,
                Some(&kid),
                Some(&finalize_payload),
                "application/json",
            )
            .await?;
        if !fin_resp.status.is_success() {
            let detail = serde_json::from_slice::<AcmeProblem>(&fin_resp.body)
                .ok()
                .and_then(|p| p.detail)
                .unwrap_or_default();
            return Err(ComfortError::tls(format!(
                "ACME order finalize failed with HTTP {} {detail}",
                fin_resp.status
            )));
        }

        let mut cert_url = serde_json::from_slice::<AcmeOrderResponse>(&fin_resp.body)
            .ok()
            .filter(|o| o.status == "valid")
            .and_then(|o| o.certificate);

        if cert_url.is_none() {
            for _ in 0..self.cfg.max_poll_attempts {
                let ord_raw = self
                    .post_signed(&dir, &order_url, Some(&kid), None, "application/json")
                    .await?;
                let ord: AcmeOrderResponse = serde_json::from_slice(&ord_raw.body)
                    .map_err(|e| ComfortError::tls(format!("ACME order poll JSON: {e}")))?;
                match ord.status.as_str() {
                    "valid" => {
                        cert_url = ord.certificate;
                        break;
                    }
                    "pending" | "processing" | "ready" => {
                        tokio::time::sleep(self.cfg.poll_interval).await;
                    }
                    other => {
                        return Err(ComfortError::tls(format!(
                            "ACME order failed with status '{other}'"
                        )));
                    }
                }
            }
        }
        let cert_url = cert_url
            .ok_or_else(|| ComfortError::tls("ACME order did not yield certificate URL"))?;

        let cert_resp = self
            .post_signed(
                &dir,
                &cert_url,
                Some(&kid),
                None,
                "application/pem-certificate-chain",
            )
            .await?;
        if !cert_resp.status.is_success() {
            return Err(ComfortError::tls(format!(
                "ACME certificate download failed with HTTP {}",
                cert_resp.status
            )));
        }
        let cert_chain_pem = std::str::from_utf8(&cert_resp.body)
            .map_err(|_| ComfortError::tls("ACME certificate chain is not valid UTF-8 PEM"))?
            .to_owned();

        // Verify downloaded chain parses cleanly before atomic installation:
        let certs = CertificateDer::pem_slice_iter(cert_chain_pem.as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| ComfortError::tls(format!("invalid ACME PEM chain: {e}")))?;
        if certs.is_empty() {
            return Err(ComfortError::tls("ACME server returned empty PEM chain"));
        }

        // Install into SNI slots first (which verifies leaf SAN coverage for every domain!), then swap default:
        for domain in &normalized_domains {
            tls_manager.set_domain_certificate(
                domain,
                cert_chain_pem.as_bytes(),
                leaf_key_pem.expose_bytes(),
            )?;
        }
        let metadata = tls_manager
            .reload_from_pem_bytes(cert_chain_pem.as_bytes(), leaf_key_pem.expose_bytes())?;

        if let (Some(cert_path), Some(key_path)) =
            (&self.cfg.persist_cert_path, &self.cfg.persist_key_path)
        {
            persist_pem_pair_atomically(
                cert_path,
                key_path,
                cert_chain_pem.as_bytes(),
                leaf_key_pem.expose_bytes(),
            )?;
        }

        Ok(IssuedCertificate {
            cert_chain_pem,
            private_key_pem: leaf_key_pem,
            metadata,
        })
    }

    /// Checks certificate expiry across the default and all configured SNI domains at `now_secs`,
    /// renewing automatically if remaining validity is `<= renew_before_secs` or non-healthy.
    pub async fn renew_if_needed(
        &self,
        tls_manager: &Arc<TlsCertManager>,
        metrics: &SentinelMetrics,
        now_secs: i64,
    ) -> ComfortResult<Option<IssuedCertificate>> {
        let remaining = tls_manager.earliest_expiry_remaining_secs(now_secs);
        metrics.set_tls_expiry_remaining_secs(remaining);
        let status = tls_manager.worst_expiry_status(now_secs);
        let missing_domain = self
            .cfg
            .domains
            .iter()
            .any(|d| tls_manager.domain_metadata(d).is_none());

        if !missing_domain
            && remaining > self.cfg.renew_before_secs
            && status == CertExpiryStatus::Healthy
        {
            return Ok(None);
        }
        let issued = self.issue_and_install(tls_manager).await?;
        let updated_remaining = tls_manager.earliest_expiry_remaining_secs(now_unix_secs());
        metrics.set_tls_expiry_remaining_secs(updated_remaining);
        Ok(Some(issued))
    }
}

fn persist_pem_pair_atomically(
    cert_path: &PathBuf,
    key_path: &PathBuf,
    cert_pem: &[u8],
    key_pem: &[u8],
) -> ComfortResult<()> {
    for (target, bytes, secret) in [(cert_path, cert_pem, false), (key_path, key_pem, true)] {
        #[cfg(not(unix))]
        let _ = secret;
        if let Some(parent) = target.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    ComfortError::tls(format!("failed creating TLS PEM directory: {e}"))
                })?;
            }
        }
        let tmp = target.with_extension("tmp.comfort");
        {
            let mut opts = std::fs::OpenOptions::new();
            opts.create(true).truncate(true).write(true);
            #[cfg(unix)]
            if secret {
                use std::os::unix::fs::OpenOptionsExt as _;
                opts.mode(0o600);
            }
            use std::io::Write as _;
            let mut f = opts
                .open(&tmp)
                .map_err(|e| ComfortError::tls(format!("failed writing temporary PEM: {e}")))?;
            f.write_all(bytes)
                .and_then(|()| f.sync_all())
                .map_err(|e| ComfortError::tls(format!("failed syncing temporary PEM: {e}")))?;
        }
        std::fs::rename(&tmp, target)
            .map_err(|e| ComfortError::tls(format!("failed atomic PEM rename: {e}")))?;
    }
    Ok(())
}

/// Spawns a cooperative background ACME renewal and expiry-monitoring loop with bounded backoff.
pub fn spawn_acme_renewal_worker(
    client: Arc<AcmeClient>,
    tls_manager: Arc<TlsCertManager>,
    metrics: Arc<SentinelMetrics>,
    check_interval: Duration,
    mut shutdown: ShutdownController,
) -> tokio::task::JoinHandle<()> {
    let base_interval = check_interval.max(Duration::from_millis(250));
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(base_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut failures = 0u32;

        loop {
            tokio::select! {
                biased;
                () = shutdown.cancelled() => break,
                _ = ticker.tick() => {
                    let now = now_unix_secs();
                    match client.renew_if_needed(&tls_manager, &metrics, now).await {
                        Ok(_) => {
                            failures = 0;
                        }
                        Err(err) => {
                            metrics.record_error(err.kind());
                            failures = failures.saturating_add(1);
                            let backoff_secs = (1u64 << failures.min(6)).min(60);
                            tokio::select! {
                                biased;
                                () = shutdown.cancelled() => break,
                                () = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                            }
                        }
                    }
                }
            }
        }
    })
}

/// Simple HTTP client helper hint kept private to ensure unused `HttpConnector` warnings never occur.
const _: fn() -> HttpConnector = HttpConnector::new;
const _: Option<Client<HttpConnector, Full<Bytes>>> = None;
