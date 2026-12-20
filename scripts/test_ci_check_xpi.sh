#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
SCRIPT="$ROOT_DIR/scripts/ci-check-xpi.py"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

PASS=0
FAIL=0

check_case() {
  local name="$1"
  local expected="$2"
  local target="$3"
  set +e
  python3 "$SCRIPT" "$target" >/dev/null 2>&1
  local rc=$?
  set -e
  if [ "$expected" = "0" ] && [ "$rc" -eq 0 ]; then
    echo "PASS: $name"
    PASS=$((PASS + 1))
  elif [ "$expected" = "nonzero" ] && [ "$rc" -ne 0 ]; then
    echo "PASS: $name (rc=$rc)"
    PASS=$((PASS + 1))
  else
    echo "FAIL: $name (expected=$expected, rc=$rc)"
    FAIL=$((FAIL + 1))
  fi
}

python3 - "$TMP_DIR" <<'PY'
import sys, zipfile, os
tmp = sys.argv[1]

with zipfile.ZipFile(os.path.join(tmp, "valid.xpi"), "w") as zf:
    zf.writestr("META-INF/mozilla.rsa", b"sig")
    zf.writestr("manifest.json", b"{}")

with zipfile.ZipFile(os.path.join(tmp, "unsigned.xpi"), "w") as zf:
    zf.writestr("manifest.json", b"{}")

with open(os.path.join(tmp, "empty.xpi"), "wb") as f:
    pass

with open(os.path.join(tmp, "notzip.xpi"), "wb") as f:
    f.write(b"not a zip file")
PY

check_case "a_valid_signed_xpi" "0" "$TMP_DIR/valid.xpi"
check_case "b_zip_without_mozilla_rsa" "nonzero" "$TMP_DIR/unsigned.xpi"
check_case "c_empty_file" "nonzero" "$TMP_DIR/empty.xpi"
check_case "d_not_a_zip" "nonzero" "$TMP_DIR/notzip.xpi"
check_case "e_missing_file" "nonzero" "$TMP_DIR/missing.xpi"

echo "TOTAL: $PASS/$((PASS + FAIL)) PASS"
[ "$FAIL" -eq 0 ]
