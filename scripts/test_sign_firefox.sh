#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
SCRIPT="$ROOT_DIR/scripts/sign-firefox.sh"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

PASS=0
FAIL=0

record_pass() {
  echo "PASS: $1"
  PASS=$((PASS + 1))
}

record_fail() {
  echo "FAIL: $1 — $2"
  FAIL=$((FAIL + 1))
}

# Create a fake npx in $TMP_DIR/bin that logs args, reads manifest.json version,
# and behaves according to FAKE_NPX_MODE.
mkdir -p "$TMP_DIR/bin"
cat > "$TMP_DIR/bin/npx" <<'FAKE_NPX'
#!/usr/bin/env bash
set -euo pipefail

SRC_DIR=""
OUT_DIR=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --source-dir) SRC_DIR="$2"; shift 2 ;;
    --artifacts-dir) OUT_DIR="$2"; shift 2 ;;
    *) shift ;;
  esac
done

VER="$(python3 -c "import json,sys; print(json.load(open(sys.argv[1]))['version'])" "$SRC_DIR/manifest.json")"
echo "$VER" >> "$FAKE_NPX_CALLS_FILE"
CALL_NUM="$(wc -l < "$FAKE_NPX_CALLS_FILE" | tr -d ' ')"

case "${FAKE_NPX_MODE:-ok}" in
  ok)
    python3 - "$OUT_DIR/signed.xpi" <<'PY'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w") as zf:
    zf.writestr("META-INF/mozilla.rsa", b"fake-mozilla-sig")
    zf.writestr("manifest.json", b"{}")
PY
    exit 0
    ;;
  throttle_2x_then_ok)
    if [ "$CALL_NUM" -le 2 ]; then
      echo "Request was throttled. Expected available in 3 seconds." >&2
      exit 1
    fi
    python3 - "$OUT_DIR/signed.xpi" <<'PY'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w") as zf:
    zf.writestr("META-INF/mozilla.rsa", b"fake-mozilla-sig")
    zf.writestr("manifest.json", b"{}")
PY
    exit 0
    ;;
  throttle_always)
    echo "Request was throttled. Expected available in 0 seconds." >&2
    exit 1
    ;;
  already_exists_1x_then_ok)
    if [ "$CALL_NUM" -eq 1 ]; then
      echo "Version $VER already exists." >&2
      exit 1
    fi
    python3 - "$OUT_DIR/signed.xpi" <<'PY'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w") as zf:
    zf.writestr("META-INF/mozilla.rsa", b"fake-mozilla-sig")
    zf.writestr("manifest.json", b"{}")
PY
    exit 0
    ;;
  unknown_error)
    echo "Unexpected AMO internal error 500" >&2
    exit 1
    ;;
  *)
    echo "Unknown FAKE_NPX_MODE=$FAKE_NPX_MODE" >&2
    exit 2
    ;;
esac
FAKE_NPX
chmod +x "$TMP_DIR/bin/npx"

make_pubspec() {
  local ver="$1"
  local path="$2"
  printf 'name: chronos_app\nversion: %s\n' "$ver" > "$path"
}

run_sign() {
  local case_dir="$1"
  local mode="$2"
  local xpi_ver="$3"
  local pubspec_ver="$4"
  local out_xpi="$case_dir/out.xpi"
  local home_dir="$case_dir/home"
  local calls_file="$case_dir/calls.txt"
  local stdout_file="$case_dir/stdout.txt"
  local pubspec_file="$case_dir/pubspec.yaml"

  mkdir -p "$home_dir"
  : > "$calls_file"
  make_pubspec "$pubspec_ver" "$pubspec_file"

  set +e
  PATH="$TMP_DIR/bin:$PATH" \
  HOME="$home_dir" \
  CI=1 \
  AMO_JWT_ISSUER="test-issuer-secret-111" \
  AMO_JWT_SECRET="test-jwt-secret-999" \
  CHRONOS_XPI_VERSION="$xpi_ver" \
  CHRONOS_XPI_OUT="$out_xpi" \
  CHRONOS_PUBSPEC_PATH="$pubspec_file" \
  FAKE_NPX_MODE="$mode" \
  FAKE_NPX_CALLS_FILE="$calls_file" \
    bash "$SCRIPT" >"$stdout_file" 2>&1
  local rc=$?
  set -e
  return "$rc"
}

# a) throttle 2x (3s -> 3+5=8s each -> >= 16s) then sign -> success, same version, >= 2 waits
CASE_A="$TMP_DIR/case_a"
mkdir -p "$CASE_A"
t0="$(date +%s)"
if run_sign "$CASE_A" "throttle_2x_then_ok" "1.3.1-rc.1" "1.3.1+7"; then
  t1="$(date +%s)"
  elapsed=$((t1 - t0))
  calls="$(wc -l < "$CASE_A/calls.txt" | tr -d ' ')"
  uniq_vers="$(sort -u "$CASE_A/calls.txt" | wc -l | tr -d ' ')"
  if [ "$calls" -eq 3 ] && [ "$uniq_vers" -eq 1 ] && [ "$elapsed" -ge 15 ] && [ -f "$CASE_A/out.xpi" ]; then
    record_pass "a_throttle_2x_then_ok (calls=$calls, elapsed=${elapsed}s)"
  else
    record_fail "a_throttle_2x_then_ok" "calls=$calls uniq=$uniq_vers elapsed=${elapsed}s"
  fi
else
  record_fail "a_throttle_2x_then_ok" "expected exit 0, got nonzero"
fi

# b) throttle 6x -> clear failure (initial + 5 retries = 6 calls)
CASE_B="$TMP_DIR/case_b"
mkdir -p "$CASE_B"
if run_sign "$CASE_B" "throttle_always" "1.3.1-rc.1" "1.3.1+7"; then
  record_fail "b_throttle_6x_fails" "expected nonzero exit, got 0"
else
  calls="$(wc -l < "$CASE_B/calls.txt" | tr -d ' ')"
  if [ "$calls" -eq 6 ] && grep -qiE "throttl|limite|espera" "$CASE_B/stdout.txt"; then
    record_pass "b_throttle_6x_fails (calls=$calls)"
  else
    record_fail "b_throttle_6x_fails" "calls=$calls, log=$(cat "$CASE_B/stdout.txt")"
  fi
fi

# c) already exists on 1st -> tries next attempt in SAME range
CASE_C="$TMP_DIR/case_c"
mkdir -p "$CASE_C"
if run_sign "$CASE_C" "already_exists_1x_then_ok" "1.3.1-rc.1" "1.3.1+7"; then
  v1="$(sed -n '1p' "$CASE_C/calls.txt")"
  v2="$(sed -n '2p' "$CASE_C/calls.txt")"
  if [ "$v1" = "1.3.1.7010" ] && [ "$v2" = "1.3.1.7011" ]; then
    record_pass "c_already_exists_next_in_range ($v1 -> $v2)"
  else
    record_fail "c_already_exists_next_in_range" "got v1=$v1 v2=$v2"
  fi
else
  record_fail "c_already_exists_next_in_range" "expected exit 0, got nonzero"
fi

# d) strict ordering: 1.3.1.3 < 1.3.1-rc.1 < 1.3.1-rc.2 < 1.3.1 < 1.3.2-rc.1 (build 7->8)
CASE_D="$TMP_DIR/case_d"
mkdir -p "$CASE_D/rc1" "$CASE_D/rc2" "$CASE_D/final" "$CASE_D/next_rc1"
d_ok=1
run_sign "$CASE_D/rc1" "ok" "1.3.1-rc.1" "1.3.1+7" || d_ok=0
run_sign "$CASE_D/rc2" "ok" "1.3.1-rc.2" "1.3.1+7" || d_ok=0
run_sign "$CASE_D/final" "ok" "1.3.1" "1.3.1+7" || d_ok=0
run_sign "$CASE_D/next_rc1" "ok" "1.3.2-rc.1" "1.3.2+8" || d_ok=0
if [ "$d_ok" -eq 1 ]; then
  v_rc1="$(cat "$CASE_D/rc1/calls.txt")"
  v_rc2="$(cat "$CASE_D/rc2/calls.txt")"
  v_fin="$(cat "$CASE_D/final/calls.txt")"
  v_nxt="$(cat "$CASE_D/next_rc1/calls.txt")"
  if python3 - "$v_rc1" "$v_rc2" "$v_fin" "$v_nxt" <<'PY'
import sys
def parse(v):
    parts = [int(x) for x in v.split(".")]
    assert 1 <= len(parts) <= 4, f"bad part count: {v}"
    assert all(0 <= p <= 65535 for p in parts), f"part out of range: {v}"
    while len(parts) < 4:
        parts.append(0)
    return tuple(parts)

v_old = parse("1.3.1.3")
vers = [parse(x) for x in sys.argv[1:]]
assert v_old < vers[0] < vers[1] < vers[2] < vers[3], f"order failed: {v_old} {vers}"
PY
  then
    record_pass "d_version_ordering ($v_rc1 < $v_rc2 < $v_fin < $v_nxt)"
  else
    record_fail "d_version_ordering" "order/range check failed: $v_rc1, $v_rc2, $v_fin, $v_nxt"
  fi
else
  record_fail "d_version_ordering" "one of the 4 sign runs failed"
fi

# e) 65535 limit and invalid rc (-rc.0, -rc.99, -beta.1) -> fail
e_fail=0
for bad_case in "1.3.1+65:1.3.1+65" "65536.0.0:1.3.1+7" "1.3.1-rc.0:1.3.1+7" "1.3.1-rc.99:1.3.1+7" "1.3.1-beta.1:1.3.1+7"; do
  xpi_v="${bad_case%%:*}"
  pub_v="${bad_case##*:}"
  sub="$TMP_DIR/case_e_${xpi_v//[^a-zA-Z0-9]/_}"
  mkdir -p "$sub"
  if run_sign "$sub" "ok" "$xpi_v" "$pub_v"; then
    record_fail "e_reject_$xpi_v" "expected failure, got exit 0"
    e_fail=1
  else
    calls="$(wc -l < "$sub/calls.txt" | tr -d ' ')"
    if [ "$calls" -eq 0 ]; then
      record_pass "e_reject_$xpi_v"
    else
      record_fail "e_reject_$xpi_v" "npx was called $calls times"
      e_fail=1
    fi
  fi
done

# f) unknown error -> fail without trying another version
CASE_F="$TMP_DIR/case_f"
mkdir -p "$CASE_F"
if run_sign "$CASE_F" "unknown_error" "1.3.1-rc.1" "1.3.1+7"; then
  record_fail "f_unknown_error_no_retry" "expected failure, got exit 0"
else
  calls="$(wc -l < "$CASE_F/calls.txt" | tr -d ' ')"
  if [ "$calls" -eq 1 ]; then
    record_pass "f_unknown_error_no_retry (calls=$calls)"
  else
    record_fail "f_unknown_error_no_retry" "expected 1 call, got $calls"
  fi
fi

# g) secrets never appear in log or stdout
CASE_G="$TMP_DIR/case_g"
mkdir -p "$CASE_G"
run_sign "$CASE_G" "ok" "1.3.1-rc.1" "1.3.1+7" || true
if grep -qE "test-issuer-secret-111|test-jwt-secret-999" "$CASE_G/stdout.txt" "$CASE_G/home/.cache/chronos/sign-firefox.log" 2>/dev/null; then
  record_fail "g_no_secrets_in_logs" "secret found in stdout or sign-firefox.log"
else
  record_pass "g_no_secrets_in_logs"
fi

echo "TOTAL: $PASS/$((PASS + FAIL)) PASS"
[ "$FAIL" -eq 0 ]
