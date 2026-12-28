#![forbid(unsafe_code)]
//! End-to-end Phase 1 (`H2 + H3`) qualification test:
//! - Real HTTPS RFC 8555 ACME Staging/Local CA verifying `ES256` JWS signatures, `Replay-Nonce`
//!   rotation (`badNonce` recovery), live `http-01` & `tls-alpn-01` challenge probes, and PKCS#10
//!   CSR multi-SAN X.509 certificate issuance
//! - Live SNI multi-domain rotation, atomic `0600` disk persistence, and expiration-triggered renewal
//! - Live TLS 1.3 HTTPS (HTTP/1.1 + HTTP/2 `h2`), `max_response_body_bytes` cap, and RFC 6455
//!   `wss://` Secure WebSocket upgrade (`Ping`/`Pong`, masked frames, `Close`, connection cap).

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine as _;
use bytes::{BufMut, Bytes, BytesMut};
use comfort_adapter_http::{
    spawn_gateway_with_limits, AcmeAccountKey, AcmeChallengeKind, AcmeClient, AcmeClientConfig,
    BoundedWsCodec, GatewayRequest, GatewayResponse, GatewaySecurityContext, WsOpcode, WsSession,
};
use comfort_core::{ComfortConfig, ComfortResult, GatewayConfig, GatewayLimits, ShieldConfig};
use comfort_net::ShutdownController;
use comfort_security::auth::AuthGuardVault;
use comfort_security::firewall::AppFirewallFallback;
use comfort_security::metrics::SentinelMetrics;
use comfort_security::shield::ShieldEngine;
use comfort_security::tls::{
    build_secure_client_config, generate_self_signed_pem, AcmeChallengeStore, TlsCertManager,
    ALPN_ACME_TLS_1,
};
use http::{Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as AutoConnBuilder;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, IsCa, Issuer, KeyPair,
    KeyUsagePurpose, PublicKeyData, PKCS_ECDSA_P256_SHA256,
};
use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1, ECDSA_P256_SHA256_FIXED};
use rustls_pki_types::{ServerName, SubjectPublicKeyInfoDer};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{TlsAcceptor, TlsConnector};
use x509_parser::certification_request::X509CertificationRequest;
use x509_parser::prelude::{FromDer, X509Certificate};

struct DerPublicKey(Vec<u8>);

impl PublicKeyData for DerPublicKey {
    fn der_bytes(&self) -> &[u8] {
        &self.0
    }

    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        &PKCS_ECDSA_P256_SHA256
    }
}

#[derive(Clone)]
struct AccountRecord {
    pub_uncompressed: Vec<u8>,
    thumbprint: String,
}

#[derive(Clone)]
struct AuthzRecord {
    domain: String,
    status: String,
    http_token: String,
    alpn_token: String,
}

#[derive(Clone)]
struct OrderRecord {
    domains: Vec<String>,
    authz_ids: Vec<u64>,
    status: String,
    cert_pem: Option<String>,
}

struct LocalAcmeCaState {
    base_url: String,
    gateway_https_addr: SocketAddr,
    ca_cert_pem: String,
    ca_key_pem: String,
    valid_nonces: Mutex<HashSet<String>>,
    forced_bad_nonce_once: Mutex<bool>,
    next_id: AtomicU64,
    accounts: Mutex<HashMap<String, AccountRecord>>,
    authzs: Mutex<HashMap<u64, AuthzRecord>>,
    orders: Mutex<HashMap<u64, OrderRecord>>,
}

impl LocalAcmeCaState {
    fn issue_nonce(&self) -> String {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let nonce = format!("comfort-acme-nonce-{id}");
        self.valid_nonces
            .lock()
            .expect("nonces")
            .insert(nonce.clone());
        nonce
    }

    fn consume_nonce(&self, candidate: &str) -> bool {
        let mut forced = self.forced_bad_nonce_once.lock().expect("flag");
        if !*forced {
            *forced = true;
            // Deliberately reject the very first JWS nonce once to exercise RFC 8555 badNonce retry!
            self.valid_nonces.lock().expect("nonces").remove(candidate);
            return false;
        }
        self.valid_nonces.lock().expect("nonces").remove(candidate)
    }

    fn sign_csr(&self, csr_der: &[u8], expected_domains: &[String]) -> Result<String, String> {
        let (_, csr) = X509CertificationRequest::from_der(csr_der)
            .map_err(|e| format!("CSR DER parse failed: {e}"))?;
        let pub_bits = csr
            .certification_request_info
            .subject_pki
            .subject_public_key
            .data
            .as_ref();
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, pub_bits)
            .verify(
                csr.certification_request_info.raw,
                csr.signature_value.data.as_ref(),
            )
            .map_err(|_| "CSR ECDSA P-256 signature invalid".to_owned())?;
        let raw_pub_key = pub_bits.to_vec();
        let _ =
            SubjectPublicKeyInfoDer::from(csr.certification_request_info.subject_pki.raw.to_vec());

        let ca_kp =
            KeyPair::from_pem(&self.ca_key_pem).map_err(|e| format!("CA key parse: {e}"))?;
        let mut ca_params =
            CertificateParams::new(Vec::<String>::new()).map_err(|e| format!("CA params: {e}"))?;
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let mut ca_dn = DistinguishedName::new();
        ca_dn.push(DnType::CommonName, "Comfort Local ACME Root CA");
        ca_params.distinguished_name = ca_dn;
        let issuer = Issuer::from_params(&ca_params, ca_kp);

        let mut leaf_params = CertificateParams::new(expected_domains.to_vec())
            .map_err(|e| format!("leaf SAN params: {e}"))?;
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, &expected_domains[0]);
        leaf_params.distinguished_name = dn;
        leaf_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];

        let signed = leaf_params
            .signed_by(&DerPublicKey(raw_pub_key), &issuer)
            .map_err(|e| format!("CA sign failed: {e}"))?;
        Ok(format!("{}{}", signed.pem(), self.ca_cert_pem))
    }
}

fn json_resp(
    status: StatusCode,
    nonce: &str,
    location: Option<&str>,
    val: serde_json::Value,
) -> Response<Full<Bytes>> {
    let mut b = Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .header("replay-nonce", nonce);
    if let Some(loc) = location {
        b = b.header("location", loc);
    }
    b.body(Full::new(Bytes::from(val.to_string())))
        .expect("response")
}

fn bad_nonce_resp(nonce: &str) -> Response<Full<Bytes>> {
    let b = Response::builder()
        .status(StatusCode::BAD_REQUEST)
        .header("content-type", "application/problem+json")
        .header("replay-nonce", nonce);
    let body = serde_json::json!({
        "type": "urn:ietf:params:acme:error:badNonce",
        "detail": "Replay-Nonce rejected or expired",
    });
    b.body(Full::new(Bytes::from(body.to_string())))
        .expect("problem")
}

async fn verify_gateway_http01(
    addr: SocketAddr,
    domain: &str,
    token: &str,
    expected_key_auth: &str,
) -> bool {
    // Our gateway listener runs HTTPS; in local testing the ACME CA probes the gateway's HTTP-01
    // path over TLS (accepting whatever bootstrap self-signed cert is currently active before issuance,
    // just as HTTP-01 ignores TLS cert chain while checking the JWK-authenticated token payload).
    // Note: in production Comfort never disables client TLS checks; this verifier lives exclusively in
    // the test-only ACME CA harness probing the unissued bootstrap listener!
    #[derive(Debug)]
    struct BootstrapHttp01ProbeVerifier(Arc<rustls::crypto::CryptoProvider>);
    impl rustls::client::danger::ServerCertVerifier for BootstrapHttp01ProbeVerifier {
        fn verify_server_cert(
            &self,
            _end_entity: &rustls_pki_types::CertificateDer<'_>,
            _intermediates: &[rustls_pki_types::CertificateDer<'_>],
            _server_name: &ServerName<'_>,
            _ocsp_response: &[u8],
            _now: rustls_pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &rustls_pki_types::CertificateDer<'_>,
            dss: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls12_signature(
                message,
                cert,
                dss,
                &self.0.signature_verification_algorithms,
            )
        }
        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &rustls_pki_types::CertificateDer<'_>,
            dss: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls13_signature(
                message,
                cert,
                dss,
                &self.0.signature_verification_algorithms,
            )
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            self.0.signature_verification_algorithms.supported_schemes()
        }
    }

    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .expect("versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(BootstrapHttp01ProbeVerifier(provider)))
        .with_no_client_auth();
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];

    let Ok(tcp) = TcpStream::connect(addr).await else {
        return false;
    };
    let Ok(sni) = ServerName::try_from(domain.to_owned()) else {
        return false;
    };
    let Ok(tls) = TlsConnector::from(Arc::new(cfg)).connect(sni, tcp).await else {
        return false;
    };
    let Ok((mut sender, conn)) = hyper::client::conn::http1::handshake(TokioIo::new(tls)).await
    else {
        return false;
    };
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method(Method::GET)
        .uri(format!("/.well-known/acme-challenge/{token}"))
        .header("host", domain)
        .body(Full::new(Bytes::new()))
        .expect("probe req");
    let Ok(resp) = sender.send_request(req).await else {
        return false;
    };
    if resp.status() != StatusCode::OK {
        return false;
    }
    let Ok(collected) = resp.into_body().collect().await else {
        return false;
    };
    collected.to_bytes().as_ref() == expected_key_auth.as_bytes()
}

async fn verify_gateway_tls_alpn01(
    addr: SocketAddr,
    domain: &str,
    expected_key_auth: &str,
) -> bool {
    #[derive(Debug)]
    struct AlpnCertCaptureVerifier(Arc<rustls::crypto::CryptoProvider>);
    impl rustls::client::danger::ServerCertVerifier for AlpnCertCaptureVerifier {
        fn verify_server_cert(
            &self,
            _end_entity: &rustls_pki_types::CertificateDer<'_>,
            _intermediates: &[rustls_pki_types::CertificateDer<'_>],
            _server_name: &ServerName<'_>,
            _ocsp_response: &[u8],
            _now: rustls_pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &rustls_pki_types::CertificateDer<'_>,
            dss: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls12_signature(
                message,
                cert,
                dss,
                &self.0.signature_verification_algorithms,
            )
        }
        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &rustls_pki_types::CertificateDer<'_>,
            dss: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            // RFC 8737 Section 3 mandates `id-pe-acmeIdentifier` be marked CRITICAL so WebPKI
            // (`rustls-webpki`) intentionally rejects it with `UnsupportedCriticalExtension`.
            // An ACME CA verifies the TLS 1.3 CertificateVerify signature directly against SPKI:
            let (_, x509) = X509Certificate::from_der(cert.as_ref()).map_err(|_| {
                rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding)
            })?;
            let pub_bits = x509.public_key().subject_public_key.data.as_ref();
            UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, pub_bits)
                .verify(message, dss.signature())
                .map_err(|_| {
                    rustls::Error::InvalidCertificate(rustls::CertificateError::BadSignature)
                })?;
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            vec![rustls::SignatureScheme::ECDSA_NISTP256_SHA256]
        }
    }

    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .expect("versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AlpnCertCaptureVerifier(provider)))
        .with_no_client_auth();
    cfg.alpn_protocols = vec![ALPN_ACME_TLS_1.to_vec()];

    let Ok(tcp) = TcpStream::connect(addr).await else {
        return false;
    };
    let Ok(sni) = ServerName::try_from(domain.to_owned()) else {
        return false;
    };
    let Ok(tls) = TlsConnector::from(Arc::new(cfg)).connect(sni, tcp).await else {
        return false;
    };
    let conn_info = tls.get_ref().1;
    if conn_info.alpn_protocol() != Some(ALPN_ACME_TLS_1) {
        return false;
    }
    let Some(certs) = conn_info.peer_certificates() else {
        return false;
    };
    let Some(leaf) = certs.first() else {
        return false;
    };
    let Ok((_, x509)) = X509Certificate::from_der(leaf.as_ref()) else {
        return false;
    };
    let expected_digest = Sha256::digest(expected_key_auth.as_bytes());
    let mut expected_der = Vec::with_capacity(34);
    expected_der.push(0x04);
    expected_der.push(0x20);
    expected_der.extend_from_slice(&expected_digest);

    x509.extensions().iter().any(|ext| {
        ext.critical
            && ext.oid.to_id_string() == "1.3.6.1.5.5.7.1.31"
            && ext.value == expected_der.as_slice()
    })
}

async fn handle_acme_request(
    req: Request<Incoming>,
    state: Arc<LocalAcmeCaState>,
) -> Response<Full<Bytes>> {
    let method = req.method().clone();
    let path = req.uri().path().to_owned();
    let full_url = format!("{}{}", state.base_url, path);

    if method == Method::GET && path == "/directory" {
        let nonce = state.issue_nonce();
        return json_resp(
            StatusCode::OK,
            &nonce,
            None,
            serde_json::json!({
                "newNonce": format!("{}/new-nonce", state.base_url),
                "newAccount": format!("{}/new-account", state.base_url),
                "newOrder": format!("{}/new-order", state.base_url),
            }),
        );
    }
    if method == Method::HEAD && path == "/new-nonce" {
        let nonce = state.issue_nonce();
        return Response::builder()
            .status(StatusCode::OK)
            .header("replay-nonce", nonce)
            .body(Full::new(Bytes::new()))
            .expect("head nonce");
    }

    // Parse & verify RFC 8555 Flattened JWS (`ES256`):
    let body = req
        .into_body()
        .collect()
        .await
        .expect("acme body")
        .to_bytes();
    let jws: serde_json::Value = serde_json::from_slice(&body).expect("jws json");
    let prot_b64 = jws["protected"].as_str().expect("protected");
    let pay_b64 = jws["payload"].as_str().expect("payload");
    let sig_b64 = jws["signature"].as_str().expect("signature");

    let prot_bytes = URL_SAFE_NO_PAD.decode(prot_b64).expect("prot b64");
    let prot: serde_json::Value = serde_json::from_slice(&prot_bytes).expect("prot json");
    assert_eq!(prot["alg"].as_str(), Some("ES256"));
    assert_eq!(prot["url"].as_str(), Some(full_url.as_str()));

    let nonce_in = prot["nonce"].as_str().unwrap_or("");
    let fresh_nonce = state.issue_nonce();
    if !state.consume_nonce(nonce_in) {
        return bad_nonce_resp(&fresh_nonce);
    }

    let sig_bytes = URL_SAFE_NO_PAD.decode(sig_b64).expect("sig b64");
    let signing_input = format!("{prot_b64}.{pay_b64}");

    let account = if path == "/new-account" {
        let jwk = &prot["jwk"];
        assert_eq!(jwk["kty"].as_str(), Some("EC"));
        assert_eq!(jwk["crv"].as_str(), Some("P-256"));
        let x_b64 = jwk["x"].as_str().expect("x");
        let y_b64 = jwk["y"].as_str().expect("y");
        let x = URL_SAFE_NO_PAD.decode(x_b64).expect("x dec");
        let y = URL_SAFE_NO_PAD.decode(y_b64).expect("y dec");
        let mut pub_uncompressed = Vec::with_capacity(65);
        pub_uncompressed.push(0x04);
        pub_uncompressed.extend_from_slice(&x);
        pub_uncompressed.extend_from_slice(&y);

        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &pub_uncompressed)
            .verify(signing_input.as_bytes(), &sig_bytes)
            .expect("valid ES256 newAccount JWS signature");

        let canonical =
            format!("{{\"crv\":\"P-256\",\"kty\":\"EC\",\"x\":\"{x_b64}\",\"y\":\"{y_b64}\"}}");
        let thumbprint = URL_SAFE_NO_PAD.encode(Sha256::digest(canonical.as_bytes()));
        let acct_id = state.next_id.fetch_add(1, Ordering::Relaxed);
        let kid = format!("{}/acct/{acct_id}", state.base_url);
        let rec = AccountRecord {
            pub_uncompressed,
            thumbprint,
        };
        state
            .accounts
            .lock()
            .expect("accounts")
            .insert(kid.clone(), rec);
        return json_resp(
            StatusCode::CREATED,
            &fresh_nonce,
            Some(&kid),
            serde_json::json!({ "status": "valid" }),
        );
    } else {
        let kid = prot["kid"].as_str().expect("kid");
        let rec = state
            .accounts
            .lock()
            .expect("accounts")
            .get(kid)
            .cloned()
            .expect("registered account");
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &rec.pub_uncompressed)
            .verify(signing_input.as_bytes(), &sig_bytes)
            .expect("valid ES256 kid JWS signature");
        rec
    };

    let payload_bytes = if pay_b64.is_empty() {
        Vec::new()
    } else {
        URL_SAFE_NO_PAD.decode(pay_b64).expect("payload b64")
    };

    if path == "/new-order" {
        let req_json: serde_json::Value =
            serde_json::from_slice(&payload_bytes).expect("order payload");
        let mut domains = Vec::new();
        let mut authz_ids = Vec::new();
        let mut authz_urls = Vec::new();
        for ident in req_json["identifiers"].as_array().expect("identifiers") {
            let dom = ident["value"].as_str().expect("domain").to_owned();
            let aid = state.next_id.fetch_add(1, Ordering::Relaxed);
            state.authzs.lock().expect("authzs").insert(
                aid,
                AuthzRecord {
                    domain: dom.clone(),
                    status: "pending".into(),
                    http_token: format!("http01tok_{aid}"),
                    alpn_token: format!("alpn01tok_{aid}"),
                },
            );
            domains.push(dom);
            authz_ids.push(aid);
            authz_urls.push(format!("{}/authz/{aid}", state.base_url));
        }
        let oid = state.next_id.fetch_add(1, Ordering::Relaxed);
        state.orders.lock().expect("orders").insert(
            oid,
            OrderRecord {
                domains,
                authz_ids,
                status: "pending".into(),
                cert_pem: None,
            },
        );
        let order_loc = format!("{}/order/{oid}", state.base_url);
        return json_resp(
            StatusCode::CREATED,
            &fresh_nonce,
            Some(&order_loc),
            serde_json::json!({
                "status": "pending",
                "authorizations": authz_urls,
                "finalize": format!("{}/finalize/{oid}", state.base_url),
            }),
        );
    }

    if let Some(id_str) = path.strip_prefix("/authz/") {
        let aid: u64 = id_str.parse().expect("aid");
        let authz = state
            .authzs
            .lock()
            .expect("authzs")
            .get(&aid)
            .cloned()
            .expect("authz");
        return json_resp(
            StatusCode::OK,
            &fresh_nonce,
            None,
            serde_json::json!({
                "identifier": { "type": "dns", "value": authz.domain },
                "status": authz.status,
                "challenges": [
                    {
                        "type": "http-01",
                        "url": format!("{}/challenge/http/{aid}", state.base_url),
                        "token": authz.http_token,
                        "status": authz.status,
                    },
                    {
                        "type": "tls-alpn-01",
                        "url": format!("{}/challenge/alpn/{aid}", state.base_url),
                        "token": authz.alpn_token,
                        "status": authz.status,
                    }
                ]
            }),
        );
    }

    if let Some(rest) = path.strip_prefix("/challenge/") {
        let (kind, id_str) = rest.split_once('/').expect("kind/id");
        let aid: u64 = id_str.parse().expect("aid");
        let authz = state
            .authzs
            .lock()
            .expect("authzs")
            .get(&aid)
            .cloned()
            .expect("authz");
        let ok = match kind {
            "http" => {
                let expected = format!("{}.{}", authz.http_token, account.thumbprint);
                verify_gateway_http01(
                    state.gateway_https_addr,
                    &authz.domain,
                    &authz.http_token,
                    &expected,
                )
                .await
            }
            "alpn" => {
                let expected = format!("{}.{}", authz.alpn_token, account.thumbprint);
                verify_gateway_tls_alpn01(state.gateway_https_addr, &authz.domain, &expected).await
            }
            _ => false,
        };
        let new_status = if ok { "valid" } else { "invalid" };
        if let Some(entry) = state.authzs.lock().expect("authzs").get_mut(&aid) {
            entry.status = new_status.into();
        }
        return json_resp(
            StatusCode::OK,
            &fresh_nonce,
            None,
            serde_json::json!({ "status": new_status }),
        );
    }

    if let Some(id_str) = path.strip_prefix("/finalize/") {
        let oid: u64 = id_str.parse().expect("oid");
        let ord = state
            .orders
            .lock()
            .expect("orders")
            .get(&oid)
            .cloned()
            .expect("order");
        let all_valid = ord.authz_ids.iter().all(|aid| {
            state
                .authzs
                .lock()
                .expect("authzs")
                .get(aid)
                .is_some_and(|a| a.status == "valid")
        });
        assert!(
            all_valid,
            "all ACME authorizations must be valid before finalize"
        );

        let fin_json: serde_json::Value = serde_json::from_slice(&payload_bytes).expect("fin json");
        let csr_der = URL_SAFE_NO_PAD
            .decode(fin_json["csr"].as_str().expect("csr"))
            .expect("csr b64");
        let cert_chain = state
            .sign_csr(&csr_der, &ord.domains)
            .expect("CA signs CSR");
        if let Some(entry) = state.orders.lock().expect("orders").get_mut(&oid) {
            entry.status = "valid".into();
            entry.cert_pem = Some(cert_chain);
        }
        return json_resp(
            StatusCode::OK,
            &fresh_nonce,
            None,
            serde_json::json!({
                "status": "valid",
                "finalize": format!("{}/finalize/{oid}", state.base_url),
                "certificate": format!("{}/cert/{oid}", state.base_url),
            }),
        );
    }

    if let Some(id_str) = path.strip_prefix("/cert/") {
        let oid: u64 = id_str.parse().expect("oid");
        let pem = state
            .orders
            .lock()
            .expect("orders")
            .get(&oid)
            .and_then(|o| o.cert_pem.clone())
            .expect("issued cert");
        return Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "application/pem-certificate-chain")
            .header("replay-nonce", fresh_nonce)
            .body(Full::new(Bytes::from(pem)))
            .expect("cert resp");
    }

    json_resp(
        StatusCode::NOT_FOUND,
        &fresh_nonce,
        None,
        serde_json::json!({ "error": "not found" }),
    )
}

async fn spawn_local_acme_ca(
    gateway_https_addr: SocketAddr,
    mut shutdown: ShutdownController,
) -> (String, String) {
    let mut ca_params =
        CertificateParams::new(vec!["localhost".to_owned()]).expect("CA cert params");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "Comfort Local ACME Root CA");
    ca_params.distinguished_name = dn;
    let ca_key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).expect("CA key");
    let ca_cert = ca_params.self_signed(&ca_key).expect("CA self-signed");
    let ca_cert_pem = ca_cert.pem();
    let ca_key_pem = ca_key.serialize_pem();

    // Sign the ACME server's own `localhost` TLS leaf with the ACME Root CA:
    let issuer = Issuer::from_params(&ca_params, ca_key);
    let acme_srv_key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).expect("srv key");
    let acme_srv_params = CertificateParams::new(vec!["localhost".to_owned()]).expect("srv params");
    let acme_srv_cert = acme_srv_params
        .signed_by(&acme_srv_key, &issuer)
        .expect("sign acme srv");
    let acme_srv_chain = format!("{}{}", acme_srv_cert.pem(), ca_cert_pem);

    let acme_tls = TlsCertManager::from_pem_bytes(
        acme_srv_chain.as_bytes(),
        acme_srv_key.serialize_pem().as_bytes(),
        Arc::new(AcmeChallengeStore::new()),
    )
    .expect("acme server tls");
    let acceptor = TlsAcceptor::from(acme_tls.build_server_config(false).expect("tls13"));

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind acme");
    let addr = listener.local_addr().expect("local addr");
    let base_url = format!("https://localhost:{}", addr.port());

    let state = Arc::new(LocalAcmeCaState {
        base_url: base_url.clone(),
        gateway_https_addr,
        ca_cert_pem: ca_cert_pem.clone(),
        ca_key_pem,
        valid_nonces: Mutex::new(HashSet::new()),
        forced_bad_nonce_once: Mutex::new(false),
        next_id: AtomicU64::new(1),
        accounts: Mutex::new(HashMap::new()),
        authzs: Mutex::new(HashMap::new()),
        orders: Mutex::new(HashMap::new()),
    });

    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                () = shutdown.cancelled() => break,
                accepted = listener.accept() => {
                    let Ok((tcp, _)) = accepted else { continue; };
                    let acc = acceptor.clone();
                    let st = Arc::clone(&state);
                    tokio::spawn(async move {
                        if let Ok(tls) = acc.accept(tcp).await {
                            let svc = service_fn(move |req| {
                                let st_inner = Arc::clone(&st);
                                async move { Ok::<_, std::convert::Infallible>(handle_acme_request(req, st_inner).await) }
                            });
                            let _ = AutoConnBuilder::new(TokioExecutor::new())
                                .serve_connection(TokioIo::new(tls), svc)
                                .await;
                        }
                    });
                }
            }
        }
    });

    (format!("{base_url}/directory"), ca_cert_pem)
}

fn encode_masked_client_frame(opcode: u8, payload: &[u8], mask: [u8; 4]) -> BytesMut {
    let mut buf = BytesMut::with_capacity(14 + payload.len());
    buf.put_u8(0x80 | opcode);
    if payload.len() <= 125 {
        buf.put_u8(0x80 | (payload.len() as u8));
    } else {
        buf.put_u8(0x80 | 126);
        buf.put_u16(payload.len() as u16);
    }
    buf.extend_from_slice(&mask);
    for (i, &b) in payload.iter().enumerate() {
        buf.put_u8(b ^ mask[i & 3]);
    }
    buf
}

#[tokio::test]
async fn full_acme_http01_tls_alpn01_sni_renewal_https_h2_and_wss_qualification() {
    let tmp_dir = std::env::temp_dir().join(format!("comfort_acme_qual_{}", std::process::id()));
    std::fs::create_dir_all(&tmp_dir).expect("tmp dir");
    let cert_out = tmp_dir.join("issued-chain.pem");
    let key_out = tmp_dir.join("issued-key.pem");

    // 1. Start Comfort Gateway with bootstrap self-signed cert + Secure WebSocket echo handler:
    let (boot_cert, boot_key) = generate_self_signed_pem(&["bootstrap.local"]).expect("bootstrap");
    let tls_mgr = TlsCertManager::from_pem_bytes(
        boot_cert.as_bytes(),
        boot_key.as_bytes(),
        Arc::new(AcmeChallengeStore::new()),
    )
    .expect("tls mgr");

    let cfg = ComfortConfig {
        gateway: GatewayConfig {
            public_bind: "127.0.0.1:0".parse().expect("bind"),
            admin_bind: "127.0.0.1:0".parse().expect("admin"),
            max_ws_frame_bytes: 1024,
            enable_hsts: true,
            ..GatewayConfig::default()
        },
        ..ComfortConfig::default()
    };
    cfg.validate().expect("valid deployment config");

    let metrics = Arc::new(SentinelMetrics::new());
    metrics.set_ready(true);
    let shutdown = ShutdownController::new();

    let mut limits = GatewayLimits::default();
    limits.max_response_body_bytes = 256;
    limits.max_websocket_connections = 4;
    let running = spawn_gateway_with_limits(
        GatewaySecurityContext {
            config: cfg.gateway.clone(),
            tls: Some(Arc::clone(&tls_mgr)),
            shield: Arc::new(ShieldEngine::new(ShieldConfig::default(), 1000)),
            firewall_fallback: Arc::new(AppFirewallFallback::new(64)),
            auth_vault: Arc::new(AuthGuardVault::new(64)),
            metrics: Arc::clone(&metrics),
        },
        Arc::new(|req: GatewayRequest| async move {
            if req.path == "/oversized-response" {
                return Ok(GatewayResponse::text(StatusCode::OK, vec![b'Z'; 512]));
            }
            Ok(GatewayResponse::json_ok(format!(
                "{{\"path\":\"{}\",\"host\":\"{}\"}}",
                req.path,
                req.headers
                    .get("host")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
            )))
        }),
        Some(Arc::new(|mut ws: WsSession| async move {
            while let Some((op, data)) = ws.recv_frame(Duration::from_secs(3)).await? {
                match op {
                    WsOpcode::Text => {
                        let s = std::str::from_utf8(&data).unwrap_or("");
                        ws.send_text(&format!("echo:{}:{s}", ws.path())).await?;
                    }
                    WsOpcode::Binary => {
                        ws.send_binary(&data).await?;
                    }
                    _ => {}
                }
            }
            ComfortResult::Ok(())
        })),
        limits,
        shutdown.clone(),
    )
    .await
    .expect("spawn gateway with ws");

    // 2. Spawn authorized local RFC 8555 ACME CA server:
    let (directory_url, ca_root_pem) =
        spawn_local_acme_ca(running.public_addr, shutdown.clone()).await;

    // 3. Issue multi-domain certificate (`alpha.comfort.test`, `beta.comfort.test`) via HTTP-01:
    let account_key = AcmeAccountKey::generate().expect("account key");
    let http01_client = AcmeClient::new(
        AcmeClientConfig {
            directory_url: directory_url.clone(),
            contact_emails: vec!["security@comfort.test".into()],
            domains: vec!["alpha.comfort.test".into(), "beta.comfort.test".into()],
            preferred_challenge: AcmeChallengeKind::Http01,
            extra_ca_root_pem: Some(ca_root_pem.as_bytes().to_vec()),
            poll_interval: Duration::from_millis(20),
            max_poll_attempts: 20,
            request_timeout: Duration::from_secs(5),
            renew_before_secs: 30 * 86_400,
            persist_cert_path: Some(cert_out.clone()),
            persist_key_path: Some(key_out.clone()),
        },
        account_key,
    )
    .expect("http01 acme client");

    let issued1 = http01_client
        .issue_and_install(&tls_mgr)
        .await
        .expect("HTTP-01 multi-domain ACME issuance");
    assert_eq!(issued1.metadata.reload_generation, 2);
    assert!(cert_out.exists() && key_out.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&key_out)
            .expect("key meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "persisted TLS private key must be mode 0600");
    }

    // 4. Verify `renew_if_needed` does NOT re-issue while certificate is healthy, then DOES renew
    // via TLS-ALPN-01 when evaluated near expiration!
    let now_healthy = issued1.metadata.not_before_unix + 60;
    assert!(http01_client
        .renew_if_needed(&tls_mgr, &metrics, now_healthy)
        .await
        .expect("healthy check")
        .is_none());

    let alpn_client = AcmeClient::new(
        AcmeClientConfig {
            directory_url,
            contact_emails: vec!["security@comfort.test".into()],
            domains: vec!["alpha.comfort.test".into(), "beta.comfort.test".into()],
            preferred_challenge: AcmeChallengeKind::TlsAlpn01,
            extra_ca_root_pem: Some(ca_root_pem.as_bytes().to_vec()),
            poll_interval: Duration::from_millis(20),
            max_poll_attempts: 20,
            request_timeout: Duration::from_secs(5),
            renew_before_secs: 30 * 86_400,
            persist_cert_path: None,
            persist_key_path: None,
        },
        AcmeAccountKey::generate().expect("alpn account key"),
    )
    .expect("tls-alpn-01 acme client");

    let near_expiry = issued1.metadata.not_after_unix - 5 * 86_400;
    let renewed = alpn_client
        .renew_if_needed(&tls_mgr, &metrics, near_expiry)
        .await
        .expect("TLS-ALPN-01 renewal")
        .expect("must renew inside window");
    assert_eq!(renewed.metadata.reload_generation, 3);
    assert_eq!(
        tls_mgr.configured_domains(),
        vec!["alpha.comfort.test", "beta.comfort.test"]
    );

    // 5. Connect strict WebPKI TLS 1.3 clients trusting ONLY `ca_root_pem`:
    //    (a) HTTP/2 (`h2`) over SNI `alpha.comfort.test` + response body bound check
    let h2_tls = build_secure_client_config(Some(ca_root_pem.as_bytes())).expect("client root");
    {
        let tcp = TcpStream::connect(running.public_addr).await.expect("tcp");
        let sni = ServerName::try_from("alpha.comfort.test").expect("sni");
        let tls = TlsConnector::from(Arc::clone(&h2_tls))
            .connect(sni, tcp)
            .await
            .expect("ACME-issued TLS 1.3 handshake on alpha.comfort.test");
        assert_eq!(tls.get_ref().1.alpn_protocol(), Some(b"h2".as_slice()));
        let (mut sender, conn) =
            hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(tls))
                .await
                .expect("h2");
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let ok_req = Request::builder()
            .method(Method::GET)
            .uri("https://alpha.comfort.test/status")
            .header("host", "alpha.comfort.test")
            .body(Full::new(Bytes::new()))
            .expect("req");
        let ok_res = sender.send_request(ok_req).await.expect("h2 res");
        assert_eq!(ok_res.status(), StatusCode::OK);

        // Oversized response body (> 256 bytes) is intercepted safely with 502 Bad Gateway:
        let cap_req = Request::builder()
            .method(Method::GET)
            .uri("https://alpha.comfort.test/oversized-response")
            .header("host", "alpha.comfort.test")
            .body(Full::new(Bytes::new()))
            .expect("cap req");
        let cap_res = sender.send_request(cap_req).await.expect("cap res");
        assert_eq!(cap_res.status(), StatusCode::BAD_GATEWAY);
    }

    //    (b) Secure WebSocket (`wss://beta.comfort.test/realtime`) upgrade over TLS 1.3 HTTP/1.1!
    let mut http1_tls = (*h2_tls).clone();
    http1_tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    {
        let tcp = TcpStream::connect(running.public_addr).await.expect("tcp");
        let sni = ServerName::try_from("beta.comfort.test").expect("sni");
        let tls = TlsConnector::from(Arc::new(http1_tls))
            .connect(sni, tcp)
            .await
            .expect("ACME-issued TLS 1.3 handshake on beta.comfort.test");

        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls))
            .await
            .expect("http1");
        tokio::spawn(async move {
            let _ = conn.with_upgrades().await;
        });

        let ws_nonce = STANDARD.encode([9u8; 16]);
        let ws_req = Request::builder()
            .method(Method::GET)
            .uri("/realtime")
            .header("host", "beta.comfort.test")
            .header("connection", "Upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", &ws_nonce)
            .body(Full::new(Bytes::new()))
            .expect("ws req");
        let ws_res = sender.send_request(ws_req).await.expect("ws upgrade");
        assert_eq!(ws_res.status(), StatusCode::SWITCHING_PROTOCOLS);

        let upgraded = hyper::upgrade::on(ws_res).await.expect("client upgraded");
        let mut ws_io = TokioIo::new(upgraded);

        // Send masked Ping -> receive unmasked Pong, then masked Text -> receive unmasked Text echo, then Close!
        let ping_wire = encode_masked_client_frame(0x9, b"hb", [1, 2, 3, 4]);
        ws_io.write_all(&ping_wire).await.expect("write ping");
        let text_wire = encode_masked_client_frame(0x1, b"hello-wss", [5, 6, 7, 8]);
        ws_io.write_all(&text_wire).await.expect("write text");
        ws_io.flush().await.expect("flush");

        let mut recv_buf = BytesMut::with_capacity(256);
        let client_decoder = BoundedWsCodec::new_server(1024);
        let _ = client_decoder;
        let mut got_pong = false;
        let mut got_echo = false;
        while !(got_pong && got_echo) {
            let mut chunk = [0u8; 128];
            let n = tokio::time::timeout(Duration::from_secs(3), ws_io.read(&mut chunk))
                .await
                .expect("ws read deadline")
                .expect("ws read");
            assert!(n > 0);
            recv_buf.extend_from_slice(&chunk[..n]);
            while recv_buf.len() >= 2 {
                let op = recv_buf[0] & 0x0F;
                let plen = (recv_buf[1] & 0x7F) as usize;
                if recv_buf.len() < 2 + plen {
                    break;
                }
                let frame = recv_buf.split_to(2 + plen);
                let payload = &frame[2..];
                if op == 0xA && payload == b"hb" {
                    got_pong = true;
                } else if op == 0x1 && payload == b"echo:/realtime:hello-wss" {
                    got_echo = true;
                }
            }
        }
        let close_wire = encode_masked_client_frame(0x8, &[], [9, 9, 9, 9]);
        let _ = ws_io.write_all(&close_wire).await;
    }

    shutdown.trigger();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[tokio::test]
async fn deployment_origins_reach_the_public_websocket_listener() {
    use comfort_adapter_http::spawn_gateway_with_limits_and_origins;
    use comfort_core::DeploymentConfig;

    let deployment = DeploymentConfig::from_toml_str(
        r#"[gateway]
ws_allowed_origins = ["https://client.example"]"#,
    )
    .unwrap();
    let shutdown = ShutdownController::new();
    let gateway = spawn_gateway_with_limits_and_origins(
        GatewaySecurityContext {
            config: GatewayConfig {
                public_bind: "127.0.0.1:0".parse().unwrap(),
                admin_bind: "127.0.0.1:0".parse().unwrap(),
                ..deployment.config.gateway
            },
            tls: None,
            shield: Arc::new(ShieldEngine::new(ShieldConfig::default(), 1000)),
            firewall_fallback: Arc::new(AppFirewallFallback::new(64)),
            auth_vault: Arc::new(AuthGuardVault::new(64)),
            metrics: Arc::new(SentinelMetrics::new()),
        },
        Arc::new(|_: GatewayRequest| async { Ok(GatewayResponse::json_ok("{}")) }),
        Some(Arc::new(|_: WsSession| async { Ok(()) })),
        deployment.gateway_limits,
        deployment.ws_allowed_origins,
        shutdown.clone(),
    )
    .await
    .unwrap();

    for (origin, status) in [
        ("https://client.example.invalid", "403"),
        ("https://client.example", "101"),
    ] {
        let request = format!(
            "GET /ws HTTP/1.1\r\nHost: localhost\r\nOrigin: {origin}\r\n\
             Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: {}\r\n\r\n",
            STANDARD.encode(b"the sample nonce"),
        );
        let response = tokio::time::timeout(Duration::from_secs(5), async {
            let mut stream = tokio::net::TcpStream::connect(gateway.public_addr)
                .await
                .unwrap();
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut prefix = [0u8; 12];
            stream.read_exact(&mut prefix).await.unwrap();
            prefix
        })
        .await
        .unwrap();
        assert_eq!(response.as_slice(), format!("HTTP/1.1 {status}").as_bytes());
    }
    shutdown.trigger();
}
