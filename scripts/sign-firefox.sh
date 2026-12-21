#!/usr/bin/env bash
# Signs the Firefox extension through Mozilla's AMO API (channel "unlisted": private,
# never listed on addons.mozilla.org). Firefox release only installs signed add-ons.
#
# One-time setup:
#   1. Create an AMO account and API key: https://addons.mozilla.org/developers/addon/api/key/
#   2. Save them (never commit this file):
#        mkdir -p ~/.config/chronos-release
#        printf 'AMO_JWT_ISSUER=%s\nAMO_JWT_SECRET=%s\n' 'user:123:456' 'secret' > ~/.config/chronos-release/amo.env
#        chmod 600 ~/.config/chronos-release/amo.env
#
# Usage: scripts/sign-firefox.sh
# Output: ~/.local/share/chronos/chronos-signed.xpi (picked up by the app's packager);
# then open Chronos → Configurações → "Atualizar Guard" so Firefox gets it.
#
# CI / overrides (environment):
#   AMO_JWT_ISSUER, AMO_JWT_SECRET   keys (instead of the amo.env file)
#   CHRONOS_XPI_VERSION              extension version to sign (default: what the app serves)
#   CHRONOS_XPI_OUT                  output path of the signed XPI
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ENV_FILE="${CHRONOS_AMO_ENV:-$HOME/.config/chronos-release/amo.env}"
OUT="${CHRONOS_XPI_OUT:-$HOME/.local/share/chronos/chronos-signed.xpi}"
PUBSPEC="${CHRONOS_PUBSPEC_PATH:-$ROOT/pubspec.yaml}"

die() { echo "sign-firefox: $*" >&2; exit 1; }

if [ -z "${AMO_JWT_ISSUER:-}" ] || [ -z "${AMO_JWT_SECRET:-}" ]; then
  [ -f "$ENV_FILE" ] || die "chaves da AMO não encontradas em $ENV_FILE (veja o topo deste script)."
  perm="$(stat -c %a "$ENV_FILE")"
  [ "$perm" = "600" ] || [ "$perm" = "400" ] || die "$ENV_FILE precisa de permissão 600 (chmod 600 $ENV_FILE)."
  # shellcheck disable=SC1090
  . "$ENV_FILE"
fi
[ -n "${AMO_JWT_ISSUER:-}" ] && [ -n "${AMO_JWT_SECRET:-}" ] || die "AMO_JWT_ISSUER/AMO_JWT_SECRET vazios em $ENV_FILE."
command -v npx >/dev/null || die "npx (Node.js) não encontrado."

# Strictly increasing 4-part XPI version:
#   fourth = build*1000 + rc*10 + attempt (rc 1..98, attempt 0..9)
#   fourth = build*1000 + 990 + attempt  (final, attempt 0..9)
# Ensures rc.1 < rc.2 < final < next_version and stays above earlier 1.3.1.1..3.
VERSION="${CHRONOS_XPI_VERSION:-}"
[ -n "$VERSION" ] || VERSION="$(curl -fsS http://127.0.0.1:4545/extension/update.xml 2>/dev/null | grep -o "version='[0-9.]*'" | tail -1 | tr -d "version='")"
if [ -z "$VERSION" ]; then
  VERSION="$(python3 - "$PUBSPEC" <<'PY'
import re, sys
txt = open(sys.argv[1], encoding="utf-8").read()
m = re.search(r"^version:\s*([^\s#]+)", txt, re.M)
if not m:
    raise SystemExit("sign-firefox: versão inválida em pubspec.yaml")
print(m.group(1))
PY
)"
fi

mapfile -t candidates < <(python3 - "$VERSION" "$PUBSPEC" <<'PY'
import os, re, sys

raw = sys.argv[1].strip()
pubspec_path = sys.argv[2]

def read_pubspec_build(major, minor, patch):
    if not os.path.isfile(pubspec_path):
        return 0
    txt = open(pubspec_path, encoding="utf-8").read()
    m = re.search(r"^version:\s*([0-9]+)\.([0-9]+)\.([0-9]+)(?:-[^\s+#]+)?(?:\+([0-9]+))?", txt, re.M)
    if m and (int(m.group(1)), int(m.group(2)), int(m.group(3))) == (major, minor, patch):
        return int(m.group(4) or 0)
    return 0

m4 = re.fullmatch(r"([0-9]+)\.([0-9]+)\.([0-9]+)\.([0-9]+)", raw)
if m4:
    parts = [int(x) for x in m4.groups()]
    if any(p > 65535 for p in parts):
        raise SystemExit(f"sign-firefox: parte da versão '{raw}' excede 65535")
    for attempt in range(10):
        fourth = parts[3] + attempt
        if fourth <= 65535:
            print(f"{parts[0]}.{parts[1]}.{parts[2]}.{fourth}")
    sys.exit(0)

m3 = re.fullmatch(r"([0-9]+)\.([0-9]+)\.([0-9]+)(?:-([A-Za-z0-9.]+))?(?:\+([0-9]+))?", raw)
if not m3:
    raise SystemExit(f"sign-firefox: versão '{raw}' inválida")

major, minor, patch = int(m3.group(1)), int(m3.group(2)), int(m3.group(3))
if any(p > 65535 for p in (major, minor, patch)):
    raise SystemExit(f"sign-firefox: parte da versão '{raw}' excede 65535")

pre = m3.group(4)
if pre is not None:
    mrc = re.fullmatch(r"rc\.([0-9]+)", pre)
    if not mrc:
        raise SystemExit(f"sign-firefox: pré-lançamento '{pre}' inválido (esperado rc.1..rc.98)")
    rc = int(mrc.group(1))
    if not (1 <= rc <= 98):
        raise SystemExit(f"sign-firefox: rc.{rc} fora da faixa permitida (1..98)")
    slot = rc * 10
else:
    slot = 990

build = int(m3.group(5)) if m3.group(5) is not None else read_pubspec_build(major, minor, patch)
base_fourth = build * 1000 + slot
if base_fourth > 65535:
    raise SystemExit(f"sign-firefox: 4ª parte {base_fourth} (build={build}) excede 65535")

for attempt in range(10):
    fourth = base_fourth + attempt
    if fourth <= 65535:
        print(f"{major}.{minor}.{patch}.{fourth}")
PY
)
[ "${#candidates[@]}" -gt 0 ] || die "nenhuma versão candidata válida gerada para '$VERSION'."
LOG_DIR="$HOME/.cache/chronos"
LOG="$LOG_DIR/sign-firefox.log"
mkdir -p "$LOG_DIR"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# Firefox gets the same version as Chromium (1.1.143). AMO never accepts a version
# twice, not even after a failed attempt, so only then a short 4th part is added
# (1.1.143.1, 1.1.143.2, ...) — it stays above every earlier version either way.
sign_version() {
  local version="$1"
  rm -rf "$WORK/src" "$WORK/out"
  mkdir -p "$WORK/src" "$WORK/out"
  (cd "$ROOT/chronos_extension_firefox" && tar --exclude='*.xpi' --exclude='*.pem' -cf - .) | (cd "$WORK/src" && tar -xf -)
  python3 - "$WORK/src/manifest.json" "$version" <<'PY'
import json, sys
path, version = sys.argv[1], sys.argv[2]
m = json.load(open(path))
m["version"] = version
json.dump(m, open(path, "w"), indent=2, ensure_ascii=False)
PY
  echo "==> assinando Chronos $version para Firefox (AMO, unlisted); log: $LOG"
  # Keys go through the environment (web-ext reads WEB_EXT_*): never on the command
  # line, which npm writes to ~/.npm/_logs.
  set +e
  WEB_EXT_API_KEY="$AMO_JWT_ISSUER" WEB_EXT_API_SECRET="$AMO_JWT_SECRET" \
    npx --yes --loglevel=error web-ext@8 sign \
    --channel=unlisted \
    --source-dir "$WORK/src" \
    --artifacts-dir "$WORK/out" \
    --approval-timeout 900000 2>&1 | tee "$LOG"
  local status=${PIPESTATUS[0]}
  set -e
  return "$status"
}

signed_ok=0
for candidate in "${candidates[@]}"; do
  throttle_retries=0
  while true; do
    if sign_version "$candidate"; then
      signed_ok=1
      break 2
    fi
    if grep -qiE "Request was throttled|Expected available in [0-9]+ seconds?" "$LOG"; then
      if [ "$throttle_retries" -ge 5 ]; then
        die "AMO throttled: limite de 5 espera(s) atingido para $candidate; veja $LOG"
      fi
      wait_s="$(python3 - "$LOG" <<'PY'
import re, sys
txt = open(sys.argv[1], encoding="utf-8", errors="replace").read()
matches = re.findall(r"Expected available in\s+([0-9]+)\s+seconds?", txt, re.I)
n = int(matches[-1]) if matches else 60
print(min(n + 5, 300))
PY
)"
      throttle_retries=$((throttle_retries + 1))
      echo "==> AMO throttled (espera ${throttle_retries}/5); aguardando ${wait_s}s antes de tentar $candidate novamente"
      sleep "$wait_s"
      continue
    fi
    # Only a version AMO already knows is retried with the next candidate in the same range.
    grep -qiE "already exists|already been used|version.*(exists|duplicate)|duplicate.*version" "$LOG" || die "web-ext falhou; veja $LOG"
    echo "==> a AMO já conhece a versão $candidate; tentando a próxima"
    break
  done
done
[ "$signed_ok" -eq 1 ] || die "todas as versões ${candidates[*]} já existem na AMO; veja $LOG"

SIGNED="$(ls "$WORK"/out/*.xpi 2>/dev/null | head -1)"
[ -n "$SIGNED" ] || die "a AMO não devolveu um XPI assinado."
python3 "$ROOT/scripts/ci-check-xpi.py" "$SIGNED" || die "XPI inválido ou sem assinatura da Mozilla."
mkdir -p "$(dirname "$OUT")"
cp "$SIGNED" "$OUT"
echo "XPI assinado: $OUT"
[ -n "${CI:-}" ] || echo "O Chronos publica a versão nova para o Firefox sozinho (até ~1 min); se não, Configurações → \"Atualizar Guard\"."
