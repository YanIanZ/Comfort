# Deployment with Docker, systemd and a reverse proxy

## Local container qualification

The checked-in image builds the minimal TCP and HTTPS gateway examples and runs as UID
10001. Run both smoke tests in an isolated container.

```sh
docker build -f deploy/docker/Dockerfile -t comfort-qualification .
docker run --rm --network none --entrypoint comfort-minimal comfort-qualification --smoke-test
docker run --rm --network none comfort-qualification --smoke-test
```

The gateway example uses an ephemeral self-signed certificate and a demo account on
loopback. The Compose file packages the example. Production Compose ingress, credentials,
persistent paths and startup behavior require an application that integrates those settings.

## Application deployment

An application using Comfort should configure its listeners explicitly and provide its own
credential and account store. Keep the management API on loopback. Bind the gameplay
listener and public gateway separately, and expose only the application ports you intend to
serve. With embedded TLS, load an operator-provisioned certificate or integrate the
[ACME lifecycle](https-tls.md) and verify a renewal before enabling HSTS.

For a reverse proxy, configure `gateway.trusted_proxies` with the exact proxy address or
CIDR, configure the proxy to replace forwarding headers, and restrict direct access to
Comfort's upstream listener. HTTP reverse proxies carry HTTP and WebSockets. Gameplay UDP
needs its own L4 listener or an upstream UDP service with compatible forwarding behavior.

The container and systemd examples show process isolation options. Confirm the application
uses the mounted credential and data paths, exposes readiness, handles termination, and
persists state across restart in the chosen environment. Validate firewall and certificate
rollback in staging before enabling public ingress.

## Assemble the documentation site

From the repository root, build an mdBook and Rustdoc bundle locally.

```sh
bash tools/build-pages.sh
```

The GitHub Pages upload directory is `dist/pages`, with the public API reference under
`dist/pages/api/comfort`. The bundle includes `.nojekyll`, and `.github/workflows/pages.yml`
validates and uploads the `comfort-pages-bundle` artifact in CI. Publishing the bundle
to public GitHub Pages or publishing packages to `crates.io` requires explicit owner approval.
