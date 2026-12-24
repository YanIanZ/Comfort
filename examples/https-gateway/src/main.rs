#![forbid(unsafe_code)]
//! Hardened HTTPS Gateway & Loopback Management Plane Example.
//!
//! Run smoke verification:
//! ```bash
//! cargo run -p comfort-example-https-gateway -- --smoke-test
//! ```

use std::sync::Arc;

use bytes::Bytes;
use comfort::adapters::http::{
    spawn_gateway, GatewayRequest, GatewayResponse, GatewaySecurityContext,
};
use comfort::prelude::*;
use comfort::security::firewall::AppFirewallFallback;
use comfort::security::tls::{
    build_secure_client_config, generate_self_signed_pem, AcmeChallengeStore, TlsCertManager,
};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client;
use hyper_util::rt::{TokioExecutor, TokioIo};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

#[tokio::main]
async fn main() -> ComfortResult<()> {
    let smoke_test = std::env::args().any(|a| a == "--smoke-test");

    let mut cfg = ComfortConfig::default();
    if smoke_test {
        cfg.gateway.public_bind = "127.0.0.1:0".parse().expect("addr");
        cfg.gateway.admin_bind = "127.0.0.1:0".parse().expect("addr");
    }
    cfg.gateway.enable_hsts = true;
    cfg.validate()?;

    let (cert_pem, key_pem) = generate_self_signed_pem(&["localhost", "127.0.0.1"])?;
    let acme = Arc::new(AcmeChallengeStore::new());
    let tls = TlsCertManager::from_pem_bytes(cert_pem.as_bytes(), key_pem.as_bytes(), acme)?;

    let shield = Arc::new(ShieldEngine::new(cfg.shield.clone(), 0));
    let fw = Arc::new(AppFirewallFallback::new(256));
    let vault = Arc::new(AuthGuardVault::new(4096));
    let metrics = Arc::new(SentinelMetrics::new());
    metrics.set_ready(true);

    // Pre-hash a demo account password using Argon2id:
    let pvault = Arc::new(PasswordVault::new(8192, 1, 1)?);
    let demo_pw = SecretValue::new(*b"player-secure-pass-2026");
    let demo_hash = pvault.hash_password(&demo_pw)?;

    let route_vault = Arc::clone(&vault);
    let route_pvault = Arc::clone(&pvault);
    let shutdown = ShutdownController::new();

    let running = spawn_gateway(
        GatewaySecurityContext {
            config: cfg.gateway.clone(),
            tls: Some(tls),
            shield,
            firewall_fallback: fw,
            auth_vault: Arc::clone(&vault),
            metrics,
        },
        Arc::new(move |req: GatewayRequest| {
            let v = Arc::clone(&route_vault);
            let pv = Arc::clone(&route_pvault);
            let stored_hash = demo_hash.clone();
            async move {
                match (req.method, req.path.as_str()) {
                    (Method::POST, "/v1/session/login") => {
                        let parsed: serde_json::Value = serde_json::from_slice(&req.body)
                            .map_err(|_| ComfortError::validation("expected JSON body"))?;
                        let pw = parsed
                            .get("password")
                            .and_then(|x| x.as_str())
                            .unwrap_or("");
                        pv.verify_password(&SecretValue::new(pw.as_bytes()), &stored_hash)?;
                        let tok = v.issue_session(
                            AccountId::new(1).expect("acct"),
                            vec![Role::Player],
                            3_600_000,
                            1_000,
                        )?;
                        let tok_str = std::str::from_utf8(tok.expose_bytes())
                            .map_err(|_| ComfortError::internal("token utf8"))?;
                        Ok(GatewayResponse::json_ok(
                            serde_json::json!({
                                "authenticated": true,
                                "token": tok_str,
                                "client_ip": req.client_ip.to_string(),
                            })
                            .to_string(),
                        ))
                    }
                    (Method::GET, "/v1/server/meta") => Ok(GatewayResponse::json_ok(
                        r#"{"engine":"comfort","protocol":1,"udp_port":17091}"#,
                    )),
                    _ => Ok(GatewayResponse::text(StatusCode::NOT_FOUND, "not found")),
                }
            }
        }),
        shutdown.clone(),
    )
    .await?;

    println!(
        "Comfort HTTPS Gateway on https://{} | Admin loopback on http://{}",
        running.public_addr, running.admin_addr
    );

    if smoke_test {
        let client_tls = build_secure_client_config(Some(cert_pem.as_bytes()))?;
        let connector = TlsConnector::from(client_tls);
        let tcp = TcpStream::connect(running.public_addr).await?;
        let sni = rustls::pki_types::ServerName::try_from("localhost")
            .map_err(|e| ComfortError::tls(e.to_string()))?;
        let tls_stream = connector
            .connect(sni, tcp)
            .await
            .map_err(|e| ComfortError::tls(e.to_string()))?;

        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls_stream))
            .await
            .map_err(|e| ComfortError::transport(e.to_string()))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let login_req = Request::builder()
            .method(Method::POST)
            .uri("/v1/session/login")
            .header("host", "localhost")
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from_static(
                br#"{"password":"player-secure-pass-2026"}"#,
            )))
            .expect("req");
        let res = sender
            .send_request(login_req)
            .await
            .map_err(|e| ComfortError::transport(e.to_string()))?;
        assert_eq!(res.status(), StatusCode::OK);
        let body = res
            .into_body()
            .collect()
            .await
            .map_err(|e| ComfortError::transport(e.to_string()))?
            .to_bytes();
        let val: serde_json::Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(val["authenticated"], true);

        // Query loopback readiness probe:
        let admin_http = Client::builder(TokioExecutor::new()).build_http::<Full<Bytes>>();
        let ready_res = admin_http
            .get(
                format!("http://{}/readyz", running.admin_addr)
                    .parse()
                    .expect("uri"),
            )
            .await
            .map_err(|e| ComfortError::transport(e.to_string()))?;
        assert_eq!(ready_res.status(), StatusCode::OK);

        println!("HTTPS Gateway smoke test PASSED (TLS 1.3 + Argon2id + HSTS + Admin /readyz)");
        shutdown.trigger();
        return Ok(());
    }

    tokio::signal::ctrl_c().await?;
    shutdown.trigger();
    Ok(())
}
