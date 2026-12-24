#!/usr/bin/env bash
# Audited local & CI secret / proprietary-leak scanner for Comfort Framework
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "[secret-scan] Scanning tracked and untracked public workspace files..."

# 1. Disallow private keys, real certificates, dotenv files, or SQLite DBs:
FORBIDDEN_FILES="$(find . \
  -not -path './.git*' \
  -not -path './target*' \
  \( -name '.env' -o -name '*.pem' -o -name '*.key' -o -name '*.p12' -o -name '*.sqlite*' -o -name '*.db' \) \
  ! -name '*.pem.example')"

if [[ -n "$FORBIDDEN_FILES" ]]; then
  echo "[secret-scan] FAIL: Forbidden credential or database artifact detected:" >&2
  echo "$FORBIDDEN_FILES" >&2
  exit 1
fi

# 2. Scan source contents for high-risk credential patterns or private host IPs:
PATTERN='(BEGIN (RSA |EC |OPENSSH |PRIVATE )?KEY|ghp_[A-Za-z0-9]{20,}|sk-[A-Za-z0-9]{20,}|AKIA[0-9A-Z]{16}|207\.180\.19\.74|103\.52\.212\.144)'

if MATCHES="$(grep -RIlE \
  --exclude-dir=.git \
  --exclude-dir=target \
  --exclude-dir=dist \
  --exclude=secret-scan.sh \
  "$PATTERN" .)"; then
  echo "[secret-scan] FAIL: High-risk pattern found in:" >&2
  echo "$MATCHES" >&2
  exit 1
elif [[ $? -ne 1 ]]; then
  echo "[secret-scan] FAIL: Scan could not read the workspace." >&2
  exit 1
fi

echo "[secret-scan] PASS: No configured secret patterns matched."
