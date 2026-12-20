#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -lt 2 ] || [ -z "${1:-}" ] || [ -z "${2:-}" ]; then
  echo "Uso: $0 <bundle_dir> <version>" >&2
  exit 1
fi

BUNDLE_DIR="$1"
VERSION="$2"

if [ ! -d "$BUNDLE_DIR" ]; then
  echo "Erro: bundle_dir não encontrado: $BUNDLE_DIR" >&2
  exit 1
fi

if [ -z "${CHRONOS_EXTENSION_PEM:-}" ]; then
  echo "Erro: CHRONOS_EXTENSION_PEM ausente ou vazio." >&2
  exit 1
fi

EXPECTED_ID="${CHRONOS_CRX_EXPECTED_ID:-jmbcpjljbgjabggbblfajojeahficjgi}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

TMP_BASE="${TMPDIR:-/tmp}"
TMP_DIR="$(mktemp -d "${TMP_BASE%/}/chronos-crx.XXXXXX")"
chmod 700 "$TMP_DIR"
trap 'rm -rf "$TMP_DIR"' EXIT INT TERM

PEM_FILE="$TMP_DIR/extension.pem"
OUT_CRX="$TMP_DIR/chronos_extension.crx"

(
  umask 077
  printf '%s\n' "$CHRONOS_EXTENSION_PEM" > "$PEM_FILE"
)
chmod 600 "$PEM_FILE"

if [ -n "${CHRONOS_CRX_TOOL:-}" ]; then
  "$CHRONOS_CRX_TOOL" --pem "$PEM_FILE" --out "$OUT_CRX" --app-version "$VERSION"
else
  (
    cd "$REPO_ROOT"
    dart run tool/build_extension_crx.dart --pem "$PEM_FILE" --out "$OUT_CRX" --app-version "$VERSION"
  )
fi

if [ ! -s "$OUT_CRX" ]; then
  echo "Erro: CRX não gerado em $OUT_CRX" >&2
  exit 1
fi

python3 - "$OUT_CRX" "$EXPECTED_ID" <<'PY'
import hashlib
import struct
import sys

crx_path = sys.argv[1]
expected_id = sys.argv[2]

def read_varint(buf: bytes, pos: int):
    val = 0
    shift = 0
    while True:
        if pos >= len(buf):
            raise ValueError("Truncated varint")
        b = buf[pos]
        pos += 1
        val |= (b & 0x7F) << shift
        if not (b & 0x80):
            return val, pos
        shift += 7
        if shift > 63:
            raise ValueError("Varint overflow")

def parse_fields(buf: bytes):
    pos = 0
    while pos < len(buf):
        tag, pos = read_varint(buf, pos)
        field_num = tag >> 3
        wire_type = tag & 0x07
        if wire_type == 0:
            val, pos = read_varint(buf, pos)
            yield field_num, wire_type, val
        elif wire_type == 1:
            if pos + 8 > len(buf):
                raise ValueError("Truncated fixed64")
            val = buf[pos:pos + 8]
            pos += 8
            yield field_num, wire_type, val
        elif wire_type == 2:
            length, pos = read_varint(buf, pos)
            if pos + length > len(buf):
                raise ValueError("Truncated length-delimited field")
            val = buf[pos:pos + length]
            pos += length
            yield field_num, wire_type, val
        elif wire_type == 5:
            if pos + 4 > len(buf):
                raise ValueError("Truncated fixed32")
            val = buf[pos:pos + 4]
            pos += 4
            yield field_num, wire_type, val
        else:
            raise ValueError(f"Unsupported wire type {wire_type}")

def to_crx_id(raw16: bytes) -> str:
    if len(raw16) != 16:
        raise ValueError(f"Expected 16-byte CRX ID, got {len(raw16)}")
    return "".join(chr(97 + (b >> 4)) + chr(97 + (b & 0x0F)) for b in raw16)

with open(crx_path, "rb") as f:
    data = f.read()

if len(data) < 16 or data[:4] != b"Cr24":
    raise SystemExit("CRX inválido: magic Cr24 ausente")

version, header_size = struct.unpack("<II", data[4:12])
if version != 3:
    raise SystemExit(f"CRX inválido: versão {version} != 3")

if 12 + header_size >= len(data):
    raise SystemExit("CRX inválido: cabeçalho truncado ou sem payload")

header = data[12:12 + header_size]
payload = data[12 + header_size:]
if not payload.startswith(b"PK"):
    raise SystemExit("CRX inválido: payload ZIP ausente")

proof_ids = []
signed_ids = []

for fnum, wtype, val in parse_fields(header):
    if fnum in (2, 3) and wtype == 2:
        for sfnum, swtype, sval in parse_fields(val):
            if sfnum == 1 and swtype == 2:
                digest = hashlib.sha256(sval).digest()[:16]
                proof_ids.append(to_crx_id(digest))
    elif fnum == 10000 and wtype == 2:
        for sfnum, swtype, sval in parse_fields(val):
            if sfnum == 1 and swtype == 2:
                signed_ids.append(to_crx_id(sval))

if not proof_ids:
    raise SystemExit("CRX inválido: nenhuma chave pública no cabeçalho CRX3")

if expected_id not in proof_ids:
    raise SystemExit(f"ID do CRX não confere: esperado={expected_id}, obtido={proof_ids}")

if signed_ids and expected_id not in signed_ids:
    raise SystemExit(f"signed_header_data.crx_id não confere: esperado={expected_id}, obtido={signed_ids}")
PY

DEST_DIR="$BUNDLE_DIR/data/chronos_assets"
mkdir -p "$DEST_DIR"
cp -f "$OUT_CRX" "$DEST_DIR/chronos_extension.crx"
echo "CRX assinado e verificado ($EXPECTED_ID) -> $DEST_DIR/chronos_extension.crx"
