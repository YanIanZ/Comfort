# ADR-0008: deny-by-default admin surface

Status: accepted

## Context

Admin APIs are high-value targets.

## Decision

Admin API binds to loopback by default. All admin routes require
authentication and a specific role. mTLS is available for remote
administration.

## Consequences

- Remote administration requires explicit configuration.
- Accidental exposure is limited.
- Audit logs cover all admin operations.
