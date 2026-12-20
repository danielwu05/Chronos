#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CLI="$ROOT_DIR/tool/build_extension_crx.dart"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

if [ ! -f "$CLI" ]; then
  echo "FAIL CLI-0: tool/build_extension_crx.dart missing ($CLI)"
  exit 1
fi

PEM="$TMP_DIR/ephemeral.pem"
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$PEM" 2>/dev/null

EPHEM_ID="$(python3 - "$PEM" <<'PY'
import hashlib, subprocess, sys
der = subprocess.check_output(["openssl", "pkey", "-in", sys.argv[1], "-pubout", "-outform", "DER"])
digest = hashlib.sha256(der).digest()[:16]
print("".join(chr(0x61 + ((b >> 4) & 0xf)) + chr(0x61 + (b & 0xf)) for b in digest))
PY
)"

echo "Ephemeral test extension ID: $EPHEM_ID"

# CLI-1: missing args -> exit != 0
if dart run "$CLI" >/dev/null 2>&1; then
  echo "FAIL CLI-1: expected non-zero exit when required args missing"
  exit 1
fi
echo "PASS CLI-1: missing args rejected"

# CLI-2: missing --pem -> exit != 0, no output file
OUT_MISSING="$TMP_DIR/missing.crx"
if dart run "$CLI" --pem "$TMP_DIR/does_not_exist.pem" --out "$OUT_MISSING" --app-version 1.3.1 >/dev/null 2>&1; then
  echo "FAIL CLI-2: expected non-zero exit for missing PEM"
  exit 1
fi
if [ -e "$OUT_MISSING" ]; then
  echo "FAIL CLI-2: output CRX must not be created when PEM is missing"
  exit 1
fi
echo "PASS CLI-2: missing PEM rejected"

# CLI-3: wrong key (!= jmbcpjljbgjabggbblfajojeahficjgi) -> exit != 0, no output file
OUT_WRONG="$TMP_DIR/wrong_id.crx"
ERR_WRONG="$TMP_DIR/wrong_id.err"
if dart run "$CLI" --pem "$PEM" --out "$OUT_WRONG" --app-version 1.3.1 >"$TMP_DIR/out.log" 2>"$ERR_WRONG"; then
  echo "FAIL CLI-3: CLI accepted wrong PEM key without failing"
  exit 1
fi
if [ -e "$OUT_WRONG" ]; then
  echo "FAIL CLI-3: output CRX must not be created on key ID mismatch"
  exit 1
fi
if ! grep -qiE "id|jmbcpjljbgjabggbblfajojeahficjgi" "$ERR_WRONG"; then
  echo "FAIL CLI-3: stderr should mention ID mismatch, got: $(cat "$ERR_WRONG")"
  exit 1
fi
echo "PASS CLI-3: wrong key ID refused"

# CLI-4: invalid --app-version -> exit != 0, no output file
OUT_BADVER="$TMP_DIR/badver.crx"
for BAD_VER in "bad-version" "1.2.3+70000" "1.3.1-rc.0" "1.3.1-rc.99" "1.3.1-rc.100" "1.3.1-beta.1" "1.3.1+655" "1.3.1-rc.36+655"; do
  if dart run "$CLI" --pem "$PEM" --out "$OUT_BADVER" --app-version "$BAD_VER" --test-expected-id "$EPHEM_ID" >/dev/null 2>&1; then
    echo "FAIL CLI-4: expected failure for invalid version $BAD_VER"
    exit 1
  fi
  if [ -e "$OUT_BADVER" ]; then
    echo "FAIL CLI-4: output CRX created for invalid version $BAD_VER"
    exit 1
  fi
done
echo "PASS CLI-4: invalid --app-version rejected"

# CLI-5: valid generation with test-expected-id -> valid CRX3 + manifest + sw
OUT_OK="$TMP_DIR/out/chronos_extension.crx"
dart run "$CLI" --pem "$PEM" --out "$OUT_OK" --app-version "2.4.6+9" --test-expected-id "$EPHEM_ID"
if [ ! -f "$OUT_OK" ]; then
  echo "FAIL CLI-5: output CRX missing at $OUT_OK"
  exit 1
fi

python3 - "$OUT_OK" "$EPHEM_ID" "$PEM" <<'PY'
import base64, hashlib, io, json, struct, subprocess, sys, zipfile

crx_path, expected_id, pem_path = sys.argv[1], sys.argv[2], sys.argv[3]
data = open(crx_path, "rb").read()
assert data[:4] == b"Cr24", f"Bad magic: {data[:4]}"
ver, header_len = struct.unpack("<II", data[4:12])
assert ver == 3, f"Bad CRX version: {ver}"
header = data[12:12 + header_len]
zip_bytes = data[12 + header_len:]

def read_varint(buf, i):
    shift = 0
    val = 0
    while True:
        b = buf[i]
        i += 1
        val |= (b & 0x7f) << shift
        if (b & 0x80) == 0:
            return val, i
        shift += 7

def parse_pb(buf):
    fields = {}
    i = 0
    while i < len(buf):
        tag, i = read_varint(buf, i)
        fn = tag >> 3
        wt = tag & 7
        assert wt == 2, f"Unexpected wire type {wt}"
        ln, i = read_varint(buf, i)
        fields.setdefault(fn, []).append(buf[i:i+ln])
        i += ln
    return fields

hdr_fields = parse_pb(header)
signed_data = hdr_fields[10000][0]
sd_fields = parse_pb(signed_data)
crx_id_bytes = sd_fields[1][0]
derived_id = "".join(chr(0x61 + ((b >> 4) & 0xf)) + chr(0x61 + (b & 0xf)) for b in crx_id_bytes)
assert derived_id == expected_id, f"CRX header id {derived_id} != {expected_id}"

spki_der = subprocess.check_output(["openssl", "pkey", "-in", pem_path, "-pubout", "-outform", "DER"])
spki_b64 = base64.b64encode(spki_der).decode("ascii")

zf = zipfile.ZipFile(io.BytesIO(zip_bytes))
names = set(zf.namelist())
assert "manifest.json" in names, "manifest.json missing in CRX zip"
manifest = json.loads(zf.read("manifest.json").decode("utf-8"))
assert manifest["version"] == "2.4.6.999", f"Unexpected version: {manifest['version']}"
assert manifest["key"] == spki_b64, "manifest key mismatch"
assert manifest["update_url"] == "http://127.0.0.1:4545/extension/update.xml", manifest.get("update_url")
assert manifest["background"]["service_worker"] == "sw_2_4_6_999.js", manifest.get("background")
assert "sw_2_4_6_999.js" in names, "sw_2_4_6_999.js missing in CRX zip"
PY
echo "PASS CLI-5: generated valid CRX3 with matching ID, version, key, update_url, and sw"

# CLI-6: strictly increasing versions for 1.3.1-rc.1 < 1.3.1-rc.2 < 1.3.1 < 1.3.2-rc.1 (with pubspec 1.3.1+7)
VER_WORK="$TMP_DIR/ver_repo"
mkdir -p "$VER_WORK/chronos_extension"
cp -R "$ROOT_DIR/chronos_extension/." "$VER_WORK/chronos_extension/"
printf 'name: chronos_app\nversion: 1.3.1+7\n' > "$VER_WORK/pubspec.yaml"

run_cli_ver() {
  local app_ver="$1"
  local out_crx="$2"
  (
    cd "$VER_WORK"
    dart run "$CLI" --pem "$PEM" --out "$out_crx" --app-version "$app_ver" --src "$VER_WORK/chronos_extension" --test-expected-id "$EPHEM_ID" >/dev/null
  )
}

run_cli_ver "1.3.1-rc.1" "$TMP_DIR/rc1.crx"
run_cli_ver "1.3.1-rc.2" "$TMP_DIR/rc2.crx"
run_cli_ver "1.3.1" "$TMP_DIR/final.crx"
run_cli_ver "1.3.2-rc.1" "$TMP_DIR/next_rc1.crx"

python3 - "$TMP_DIR/rc1.crx" "$TMP_DIR/rc2.crx" "$TMP_DIR/final.crx" "$TMP_DIR/next_rc1.crx" <<'PY'
import io, json, struct, sys, zipfile

def read_ver(path):
    data = open(path, "rb").read()
    _, header_len = struct.unpack("<II", data[4:12])
    zf = zipfile.ZipFile(io.BytesIO(data[12 + header_len:]))
    return json.loads(zf.read("manifest.json").decode("utf-8"))["version"]

v_rc1 = read_ver(sys.argv[1])
v_rc2 = read_ver(sys.argv[2])
v_final = read_ver(sys.argv[3])
v_next = read_ver(sys.argv[4])
assert v_rc1 == "1.3.1.701", f"rc.1 expected 1.3.1.701, got {v_rc1}"
assert v_rc2 == "1.3.1.702", f"rc.2 expected 1.3.1.702, got {v_rc2}"
assert v_final == "1.3.1.799", f"final expected 1.3.1.799, got {v_final}"
assert v_next == "1.3.2.1", f"next rc.1 expected 1.3.2.1, got {v_next}"

def parts(v):
    return tuple(int(x) for x in v.split("."))

assert parts(v_rc1) > (1, 3, 1, 8)
assert parts(v_rc1) < parts(v_rc2) < parts(v_final) < parts(v_next)
PY
echo "PASS CLI-6: rc.1 (1.3.1.701) < rc.2 (1.3.1.702) < final (1.3.1.799) < 1.3.2-rc.1 (1.3.2.1)"

# CLI-7: deterministic output across two runs separated by 2s (DOS mtime boundary)
DET_1="$TMP_DIR/det1.crx"
DET_2="$TMP_DIR/det2.crx"
dart run "$CLI" --pem "$PEM" --out "$DET_1" --app-version "1.3.1-rc.1+7" --test-expected-id "$EPHEM_ID" >/dev/null
sleep 2
dart run "$CLI" --pem "$PEM" --out "$DET_2" --app-version "1.3.1-rc.1+7" --test-expected-id "$EPHEM_ID" >/dev/null
if ! cmp -s "$DET_1" "$DET_2"; then
  echo "FAIL CLI-7: two CLI runs with identical inputs produced different bytes"
  exit 1
fi
echo "PASS CLI-7: deterministic CRX3 bytes across two runs"
