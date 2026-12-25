#![forbid(unsafe_code)]

use std::sync::Arc;

use comfort::adapters::http::{
    spawn_gateway, GatewayRequest, GatewayResponse, GatewaySecurityContext,
};
use comfort::prelude::*;
use comfort::security::firewall::AppFirewallFallback;
use comfort::security::tls::{generate_self_signed_pem, AcmeChallengeStore, TlsCertManager};

#[tokio::main]
async fn main() -> ComfortResult<()> {
    let smoke_test = std::env::args().any(|arg| arg == "--smoke-test");
    let mut deployment = DeploymentConfig::load_from_path("comfort.toml")?;
    if smoke_test {
        deployment.config.gateway.public_bind = "127.0.0.1:0".parse().expect("loopback");
        deployment.config.gateway.admin_bind = "127.0.0.1:0".parse().expect("loopback");
    }
    deployment.validate()?;

    let (cert_pem, key_pem) = generate_self_signed_pem(&["localhost", "127.0.0.1"])?;
    let acme = Arc::new(AcmeChallengeStore::new());
    let tls = TlsCertManager::from_pem_bytes(cert_pem.as_bytes(), key_pem.as_bytes(), acme)?;

    let shield = Arc::new(ShieldEngine::new(deployment.config.shield.clone(), 0));
    let firewall_fallback = Arc::new(AppFirewallFallback::new(256));
    let auth_vault = Arc::new(AuthGuardVault::new(deployment.resource_budget.max_auth_sessions));
    let metrics = Arc::new(SentinelMetrics::new());
    metrics.set_ready(true);

    let shutdown = ShutdownController::new();
    let running = spawn_gateway(
        GatewaySecurityContext {
            config: deployment.config.gateway.clone(),
            tls: Some(tls),
            shield,
            firewall_fallback,
            auth_vault,
            metrics,
        },
        Arc::new(|req: GatewayRequest| async move {
            Ok(GatewayResponse::json_ok(format!(
                "{{\"status\":\"ok\",\"path\":{:?}}}",
                req.path
            )))
        }),
        shutdown.clone(),
    )
    .await?;

    println!(
        "HTTPS gateway listening on https://{} (admin loopback http://{})",
        running.public_addr, running.admin_addr
    );

    if smoke_test {
        shutdown.trigger();
        return Ok(());
    }

    tokio::signal::ctrl_c().await?;
    shutdown.trigger();
    Ok(())
}
