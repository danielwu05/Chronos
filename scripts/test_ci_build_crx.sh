#!/usr/bin/env bash
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SCRIPT="$ROOT/scripts/ci-build-crx.sh"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

PASS=0
FAIL=0

report_case() {
  local id="$1"
  local ok="$2"
  local msg="$3"
  if [ "$ok" -eq 1 ]; then
    echo "PASS [$id] $msg"
    PASS=$((PASS + 1))
  else
    echo "FAIL [$id] $msg"
    FAIL=$((FAIL + 1))
  fi
}

# Helper in Python to create a valid CRX3 file with a given public_key bytes
# and optional override for signed_header_data crx_id.
FAKE_TOOL="$WORK/fake_crx_tool.sh"
cat > "$FAKE_TOOL" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

PEM=""
OUT=""
VER=""
while [ $# -gt 0 ]; do
  case "$1" in
    --pem) PEM="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --app-version) VER="$2"; shift 2 ;;
    *) shift ;;
  esac
done

if [ "${FAKE_TOOL_FAIL:-0}" = "1" ]; then
  echo "fake tool failure" >&2
  exit 2
fi

if [ -n "${FAKE_TOOL_RECORD:-}" ]; then
  printf 'pem=%s\nver=%s\nmode=%s\n' "$PEM" "$VER" "$(stat -c '%a' "$PEM")" > "$FAKE_TOOL_RECORD"
  cat "$PEM" > "${FAKE_TOOL_RECORD}.pem_copy"
fi

if [ "${FAKE_TOOL_BAD_HEADER:-0}" = "1" ]; then
  printf 'NOT_CRX3_DATA' > "$OUT"
  exit 0
fi

python3 - "$OUT" "${FAKE_TOOL_PUBKEY:-chronos-test-pubkey-1}" <<'PY'
import hashlib, struct, sys

out_path = sys.argv[1]
pub_key = sys.argv[2].encode("utf-8")

def encode_varint(n: int) -> bytes:
    buf = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            buf.append(b | 0x80)
        else:
            buf.append(b)
            break
    return bytes(buf)

def ld_field(field_num: int, data: bytes) -> bytes:
    tag = (field_num << 3) | 2
    return encode_varint(tag) + encode_varint(len(data)) + data

crx_id = hashlib.sha256(pub_key).digest()[:16]
proof = ld_field(1, pub_key) + ld_field(2, b"fake-sig")
signed_data = ld_field(1, crx_id)
header = ld_field(2, proof) + ld_field(10000, signed_data)
zip_payload = b"PK\x03\x04fake-zip-payload"

with open(out_path, "wb") as f:
    f.write(b"Cr24")
    f.write(struct.pack("<II", 3, len(header)))
    f.write(header)
    f.write(zip_payload)
PY
EOF
chmod +x "$FAKE_TOOL"

EXPECTED_TEST_ID="$(python3 -c '
import hashlib
d = hashlib.sha256(b"chronos-test-pubkey-1").digest()[:16]
print("".join(chr(97 + (b >> 4)) + chr(97 + (b & 0xf)) for b in d))
')"

SECRET_PEM="-----BEGIN PRIVATE KEY-----
FAKE-SECRET-KEY-DO-NOT-LOG-987654321
-----END PRIVATE KEY-----"

# T1: missing args -> exit != 0
t1_ok=0
if [ -f "$SCRIPT" ]; then
  if ! CHRONOS_EXTENSION_PEM="$SECRET_PEM" CHRONOS_CRX_TOOL="$FAKE_TOOL" bash "$SCRIPT" >/dev/null 2>&1; then
    t1_ok=1
  fi
fi
report_case "T1" "$t1_ok" "argumentos ausentes retornam erro"

# T2: empty/unset secret -> exit != 0, no crx, no leftover pem
T2_TMP="$WORK/t2_tmp"
T2_BUNDLE="$WORK/t2_bundle"
mkdir -p "$T2_TMP" "$T2_BUNDLE"
t2_ok=0
if [ -f "$SCRIPT" ]; then
  if ! TMPDIR="$T2_TMP" CHRONOS_EXTENSION_PEM="" CHRONOS_CRX_TOOL="$FAKE_TOOL" bash "$SCRIPT" "$T2_BUNDLE" "1.3.1" >/dev/null 2>&1; then
    if [ ! -e "$T2_BUNDLE/data/chronos_assets/chronos_extension.crx" ] && [ -z "$(find "$T2_TMP" -name '*.pem' 2>/dev/null)" ]; then
      t2_ok=1
    fi
  fi
fi
report_case "T2" "$t2_ok" "segredo vazio falha sem criar CRX nem deixar .pem"

# T3: tool fails -> exit != 0, no crx, no leftover pem
T3_TMP="$WORK/t3_tmp"
T3_BUNDLE="$WORK/t3_bundle"
mkdir -p "$T3_TMP" "$T3_BUNDLE"
t3_ok=0
if [ -f "$SCRIPT" ]; then
  if ! TMPDIR="$T3_TMP" CHRONOS_EXTENSION_PEM="$SECRET_PEM" CHRONOS_CRX_TOOL="$FAKE_TOOL" FAKE_TOOL_FAIL=1 bash "$SCRIPT" "$T3_BUNDLE" "1.3.1" >/dev/null 2>&1; then
    if [ ! -e "$T3_BUNDLE/data/chronos_assets/chronos_extension.crx" ] && [ -z "$(find "$T3_TMP" -name '*.pem' 2>/dev/null)" ]; then
      t3_ok=1
    fi
  fi
fi
report_case "T3" "$t3_ok" "falha da ferramenta apaga .pem temporário e não copia CRX"

# T4: wrong CRX ID -> exit != 0, no crx, no leftover pem
T4_TMP="$WORK/t4_tmp"
T4_BUNDLE="$WORK/t4_bundle"
mkdir -p "$T4_TMP" "$T4_BUNDLE"
t4_ok=0
if [ -f "$SCRIPT" ]; then
  if ! TMPDIR="$T4_TMP" CHRONOS_EXTENSION_PEM="$SECRET_PEM" CHRONOS_CRX_TOOL="$FAKE_TOOL" FAKE_TOOL_PUBKEY="wrong-key-material" bash "$SCRIPT" "$T4_BUNDLE" "1.3.1" >/dev/null 2>&1; then
    if [ ! -e "$T4_BUNDLE/data/chronos_assets/chronos_extension.crx" ] && [ -z "$(find "$T4_TMP" -name '*.pem' 2>/dev/null)" ]; then
      t4_ok=1
    fi
  fi
fi
report_case "T4" "$t4_ok" "ID CRX diferente do esperado falha e apaga .pem"

# T5: bad CRX3 header -> exit != 0, no crx, no leftover pem
T5_TMP="$WORK/t5_tmp"
T5_BUNDLE="$WORK/t5_bundle"
mkdir -p "$T5_TMP" "$T5_BUNDLE"
t5_ok=0
if [ -f "$SCRIPT" ]; then
  if ! TMPDIR="$T5_TMP" CHRONOS_EXTENSION_PEM="$SECRET_PEM" CHRONOS_CRX_TOOL="$FAKE_TOOL" FAKE_TOOL_BAD_HEADER=1 bash "$SCRIPT" "$T5_BUNDLE" "1.3.1" >/dev/null 2>&1; then
    if [ ! -e "$T5_BUNDLE/data/chronos_assets/chronos_extension.crx" ] && [ -z "$(find "$T5_TMP" -name '*.pem' 2>/dev/null)" ]; then
      t5_ok=1
    fi
  fi
fi
report_case "T5" "$t5_ok" "cabeçalho CRX3 inválido falha e apaga .pem"

# T6: happy path -> crx in bundle, pem mode 0600 outside repo, pem deleted after, secret not in logs
T6_TMP="$WORK/t6_tmp"
T6_BUNDLE="$WORK/t6_bundle"
T6_REC="$WORK/t6_record"
mkdir -p "$T6_TMP" "$T6_BUNDLE"
t6_ok=0
if [ -f "$SCRIPT" ]; then
  t6_out="$(TMPDIR="$T6_TMP" CHRONOS_EXTENSION_PEM="$SECRET_PEM" CHRONOS_CRX_TOOL="$FAKE_TOOL" CHRONOS_CRX_EXPECTED_ID="$EXPECTED_TEST_ID" FAKE_TOOL_RECORD="$T6_REC" bash "$SCRIPT" "$T6_BUNDLE" "1.3.1" 2>&1)"
  t6_rc=$?
  if [ "$t6_rc" -eq 0 ] \
    && [ -f "$T6_BUNDLE/data/chronos_assets/chronos_extension.crx" ] \
    && [ -z "$(find "$T6_TMP" -name '*.pem' 2>/dev/null)" ] \
    && ! printf '%s' "$t6_out" | grep -q "FAKE-SECRET-KEY-DO-NOT-LOG-987654321" \
    && grep -q '^mode=600$' "$T6_REC" \
    && grep -q '^ver=1\.3\.1$' "$T6_REC" \
    && ! grep -q "^pem=$ROOT" "$T6_REC" \
    && grep -q 'FAKE-SECRET-KEY-DO-NOT-LOG-987654321' "${T6_REC}.pem_copy"; then
    t6_ok=1
  fi
fi
report_case "T6" "$t6_ok" "caminho feliz gera CRX no bundle, .pem 0600 fora do repo, apaga .pem e não vaza segredo no log"

# T7: tar package verification (crx present, no .pem present)
T7_BUNDLE="$WORK/t7_bundle"
mkdir -p "$T7_BUNDLE/data/chronos_assets"
cp "$T6_BUNDLE/data/chronos_assets/chronos_extension.crx" "$T7_BUNDLE/data/chronos_assets/chronos_extension.crx" 2>/dev/null || true
t7_ok=0
if [ -f "$T7_BUNDLE/data/chronos_assets/chronos_extension.crx" ]; then
  tar -czf "$WORK/t7_clean.tar.gz" -C "$T7_BUNDLE" .
  if tar -tzf "$WORK/t7_clean.tar.gz" | grep -q 'data/chronos_assets/chronos_extension\.crx$' \
    && ! tar -tzf "$WORK/t7_clean.tar.gz" | grep -qi '\.pem$'; then
    printf 'leak' > "$T7_BUNDLE/leak.pem"
    tar -czf "$WORK/t7_dirty.tar.gz" -C "$T7_BUNDLE" .
    if tar -tzf "$WORK/t7_dirty.tar.gz" | grep -qi '\.pem$'; then
      t7_ok=1
    fi
  fi
fi
report_case "T7" "$t7_ok" "verificação tar-tzf aceita pacote com .crx e detecta .pem vazado"

CHECK_SCRIPT="$ROOT/scripts/ci-check-package.sh"

# T8 (a): large package (>= 20,000 files, .crx among first) with .crx and no .pem -> exit 0
T8_TAR="$WORK/t8_large.tar.gz"
python3 - "$T8_TAR" <<'PY'
import io, sys, tarfile
with tarfile.open(sys.argv[1], "w:gz") as tf:
    info = tarfile.TarInfo("./data/chronos_assets/chronos_extension.crx")
    info.size = 4
    tf.addfile(info, io.BytesIO(b"Cr24"))
    for i in range(20000):
        tf.addfile(tarfile.TarInfo(f"./z/file_{i:05d}.txt"), io.BytesIO(b""))
PY
t8_ok=0
if [ -f "$CHECK_SCRIPT" ] && bash "$CHECK_SCRIPT" "$T8_TAR" >/dev/null 2>&1; then
  t8_ok=1
fi
report_case "T8" "$t8_ok" "ci-check-package aceita pacote grande (>=20000 arquivos) com .crx e sem .pem"

# T9 (b): large package with x/chave.PEM at the end -> exit != 0
T9_TAR="$WORK/t9_large_pem.tar.gz"
python3 - "$T9_TAR" <<'PY'
import io, sys, tarfile
with tarfile.open(sys.argv[1], "w:gz") as tf:
    info = tarfile.TarInfo("./data/chronos_assets/chronos_extension.crx")
    info.size = 4
    tf.addfile(info, io.BytesIO(b"Cr24"))
    for i in range(20000):
        tf.addfile(tarfile.TarInfo(f"./z/file_{i:05d}.txt"), io.BytesIO(b""))
    pem = tarfile.TarInfo("./x/chave.PEM")
    pem.size = 4
    tf.addfile(pem, io.BytesIO(b"leak"))
PY
t9_ok=0
if [ -f "$CHECK_SCRIPT" ] && ! bash "$CHECK_SCRIPT" "$T9_TAR" >/dev/null 2>&1; then
  t9_ok=1
fi
report_case "T9" "$t9_ok" "ci-check-package recusa pacote grande com x/chave.PEM no fim"

# T10 (c): package without .crx -> exit != 0
T10_TAR="$WORK/t10_no_crx.tar.gz"
python3 - "$T10_TAR" <<'PY'
import io, sys, tarfile
with tarfile.open(sys.argv[1], "w:gz") as tf:
    tf.addfile(tarfile.TarInfo("./data/other.txt"), io.BytesIO(b""))
PY
t10_ok=0
if [ -f "$CHECK_SCRIPT" ] && ! bash "$CHECK_SCRIPT" "$T10_TAR" >/dev/null 2>&1; then
  t10_ok=1
fi
report_case "T10" "$t10_ok" "ci-check-package recusa pacote sem .crx"

# T11 (d): corrupted .tar.gz -> exit != 0
T11_TAR="$WORK/t11_corrupt.tar.gz"
printf 'not-a-valid-gzip-tar' > "$T11_TAR"
t11_ok=0
if [ -f "$CHECK_SCRIPT" ] && ! bash "$CHECK_SCRIPT" "$T11_TAR" >/dev/null 2>&1; then
  t11_ok=1
fi
report_case "T11" "$t11_ok" "ci-check-package falha com .tar.gz corrompido"

# T12 (e): filename with spaces -> exit 0
T12_TAR="$WORK/t12 com espaco.tar.gz"
cp "$WORK/t7_clean.tar.gz" "$T12_TAR"
t12_ok=0
if [ -f "$CHECK_SCRIPT" ] && bash "$CHECK_SCRIPT" "$T12_TAR" >/dev/null 2>&1; then
  t12_ok=1
fi
report_case "T12" "$t12_ok" "ci-check-package aceita nome de arquivo com espaço"

echo "TOTAL: PASS=$PASS FAIL=$FAIL"
[ "$FAIL" -eq 0 ]
