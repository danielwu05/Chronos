#!/usr/bin/env bash
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EXPORT_SCRIPT="$ROOT/scripts/lib/export-head.sh"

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

if [ ! -f "$EXPORT_SCRIPT" ]; then
  echo "INFO: $EXPORT_SCRIPT ainda não existe."
fi

REPO="$WORK/repo"
mkdir -p "$REPO/sub dir"
git init -q "$REPO"
git -C "$REPO" config user.email "test@example.com"
git -C "$REPO" config user.name "Test"

printf '*.pem\n' > "$REPO/.gitignore"
printf 'v1-head\n' > "$REPO/tracked.txt"
printf 'keep-in-head\n' > "$REPO/to-delete.txt"
printf 'spaced-content\n' > "$REPO/sub dir/file with spaces.txt"

git -C "$REPO" add .
git -C "$REPO" commit -q -m "init"

# g1: árvore limpa com --require-clean -> saída 0
g1_ok=0
if [ -f "$EXPORT_SCRIPT" ]; then
  if bash "$EXPORT_SCRIPT" --require-clean "$REPO" "$WORK/dest_g_clean" >/dev/null 2>&1; then
    g1_ok=1
  fi
fi

# Suja o repositório para os testes a, b, c, d, e, g
printf 'secret\n' > "$REPO/chronos_extension.pem"
printf 'untracked\n' > "$REPO/untracked.txt"
printf 'v2-dirty\n' > "$REPO/tracked.txt"
rm -f "$REPO/to-delete.txt"

dirty_rc=1
dirty_out=""
if [ -f "$EXPORT_SCRIPT" ]; then
  dirty_out="$(bash "$EXPORT_SCRIPT" "$REPO" "$WORK/dest_dirty" 2>&1)"
  dirty_rc=$?
fi

# a) arquivo ignorado (*.pem no .gitignore) presente na pasta -> AUSENTE no destino
a_ok=0
if [ "$dirty_rc" -eq 0 ] && [ -d "$WORK/dest_dirty" ] && [ ! -e "$WORK/dest_dirty/chronos_extension.pem" ]; then
  a_ok=1
fi
report_case "a" "$a_ok" "arquivo ignorado (*.pem) ausente no destino"

# b) arquivo não rastreado e não ignorado -> ausente
b_ok=0
if [ "$dirty_rc" -eq 0 ] && [ -d "$WORK/dest_dirty" ] && [ ! -e "$WORK/dest_dirty/untracked.txt" ]; then
  b_ok=1
fi
report_case "b" "$b_ok" "arquivo não rastreado ausente no destino"

# c) arquivo rastreado com mudança não commitada -> destino tem a versão do HEAD
c_ok=0
if [ "$dirty_rc" -eq 0 ] && [ -f "$WORK/dest_dirty/tracked.txt" ]; then
  c_val="$(cat "$WORK/dest_dirty/tracked.txt")"
  if [ "$c_val" = "v1-head" ]; then
    c_ok=1
  fi
fi
report_case "c" "$c_ok" "arquivo rastreado modificado localmente mantém versão do HEAD"

# d) arquivo apagado localmente mas no HEAD -> presente no destino
d_ok=0
if [ "$dirty_rc" -eq 0 ] && [ -f "$WORK/dest_dirty/to-delete.txt" ]; then
  d_val="$(cat "$WORK/dest_dirty/to-delete.txt")"
  if [ "$d_val" = "keep-in-head" ]; then
    d_ok=1
  fi
fi
report_case "d" "$d_ok" "arquivo apagado localmente mas no HEAD presente no destino"

# e) nome com espaço e subpasta -> preservado
e_ok=0
if [ "$dirty_rc" -eq 0 ] && [ -f "$WORK/dest_dirty/sub dir/file with spaces.txt" ]; then
  e_val="$(cat "$WORK/dest_dirty/sub dir/file with spaces.txt")"
  if [ "$e_val" = "spaced-content" ]; then
    e_ok=1
  fi
fi
report_case "e" "$e_ok" "nome com espaço e subpasta preservado"

# f) repo sem commits -> erro claro, saída != 0
EMPTY_REPO="$WORK/empty_repo"
git init -q "$EMPTY_REPO"
f_ok=0
if [ -f "$EXPORT_SCRIPT" ]; then
  f_out="$(bash "$EXPORT_SCRIPT" "$EMPTY_REPO" "$WORK/dest_empty" 2>&1)"
  f_rc=$?
  if [ "$f_rc" -ne 0 ] && echo "$f_out" | grep -qiE 'commit|HEAD'; then
    f_ok=1
  fi
fi
report_case "f" "$f_ok" "repo sem commits retorna erro claro e saída != 0"

# g) --require-clean com árvore suja -> saída != 0; árvore limpa -> 0; sem opção e suja -> 0 + aviso
g_dirty_req_ok=0
if [ -f "$EXPORT_SCRIPT" ]; then
  if ! bash "$EXPORT_SCRIPT" --require-clean "$REPO" "$WORK/dest_g_dirty" >/dev/null 2>&1; then
    g_dirty_req_ok=1
  fi
fi
g_dirty_warn_ok=0
if [ "$dirty_rc" -eq 0 ] && echo "$dirty_out" | grep -qiE 'aviso|suja|não testad'; then
  g_dirty_warn_ok=1
fi
g_ok=0
if [ "$g1_ok" -eq 1 ] && [ "$g_dirty_req_ok" -eq 1 ] && [ "$g_dirty_warn_ok" -eq 1 ]; then
  g_ok=1
fi
report_case "g" "$g_ok" "--require-clean (suja!=0, limpa=0) e sem opção com suja (0 + aviso)"

# h) cleanup_tmp de scripts/pre-tag-check.sh preserva rc de saída
PRE_TAG_SCRIPT="$ROOT/scripts/pre-tag-check.sh"
h_fn="$(sed -n '/^cleanup_tmp()/,/^}/p' "$PRE_TAG_SCRIPT")"

h_run() {
  local rc_in="$1"
  local exp_dir="$2"
  local ctx_dir="$3"
  bash -c "
    set -euo pipefail
    EXPORT_DIR='$exp_dir'
    BUILD_CTX='$ctx_dir'
    $h_fn
    trap cleanup_tmp EXIT
    exit $rc_in
  " >/dev/null 2>&1
}

h1_exp="$WORK/h1_exp"
mkdir -p "$h1_exp"
h1_rc=0
h_run 0 "$h1_exp" "" || h1_rc=$?

h2_exp="$WORK/h2_exp"
h2_ctx="$WORK/h2_ctx"
mkdir -p "$h2_exp" "$h2_ctx"
h2_rc=0
h_run 0 "$h2_exp" "$h2_ctx" || h2_rc=$?

h3_exp="$WORK/h3_exp"
mkdir -p "$h3_exp"
h3_rc=0
h_run 3 "$h3_exp" "" || h3_rc=$?

h_ok=0
if [ "$h1_rc" -eq 0 ] && [ "$h2_rc" -eq 0 ] && [ ! -e "$h2_ctx" ] && [ "$h3_rc" -eq 3 ]; then
  h_ok=1
fi
report_case "h" "$h_ok" "cleanup_tmp preserva rc (0 vazio, 0 com pasta apagada, 3)"

# Testes de scripts/lib/cross-check.sh (com cargo/rustup/NDK falsos no PATH)
CROSS_SCRIPT="$ROOT/scripts/lib/cross-check.sh"
CROSS_WS="$WORK/cross_ws"
mkdir -p "$CROSS_WS/rust"
touch "$CROSS_WS/rust/Cargo.toml"

FAKE_BIN="$WORK/fake_bin"
FAKE_NDK_BIN="$WORK/fake_ndk/toolchains/llvm/prebuilt/linux-x86_64/bin"
mkdir -p "$FAKE_BIN" "$FAKE_NDK_BIN"

cat > "$FAKE_NDK_BIN/aarch64-linux-android24-clang" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
cat > "$FAKE_NDK_BIN/llvm-ar" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
chmod +x "$FAKE_NDK_BIN/aarch64-linux-android24-clang" "$FAKE_NDK_BIN/llvm-ar"

cat > "$FAKE_BIN/rustup" <<'EOF'
#!/usr/bin/env bash
if [ "${1:-}" = "target" ] && [ "${2:-}" = "list" ]; then
  printf '%s\n' "${FAKE_RUSTUP_TARGETS:-x86_64-pc-windows-gnu aarch64-linux-android}" | tr ' ' '\n'
  exit 0
fi
exit 0
EOF
chmod +x "$FAKE_BIN/rustup"

cat > "$FAKE_BIN/cargo" <<'EOF'
#!/usr/bin/env bash
if [ -n "${FAKE_CARGO_LOG:-}" ]; then
  printf '%s|%s|LINKER=%s\n' "$PWD" "$*" "${CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER:-}" >> "$FAKE_CARGO_LOG"
fi
if [ -n "${FAKE_CARGO_FAIL_TARGET:-}" ]; then
  for a in "$@"; do
    if [ "$a" = "$FAKE_CARGO_FAIL_TARGET" ]; then
      echo "error[E0433]: simulated compile error for $a" >&2
      exit 101
    fi
  done
fi
exit 0
EOF
chmod +x "$FAKE_BIN/cargo"

# i) cross-check ok -> 0, windows-check: ok, android-check: ok
i_ok=0
if [ -f "$CROSS_SCRIPT" ]; then
  i_log="$WORK/i_cargo.log"
  i_out="$(PATH="$FAKE_BIN:$PATH" FAKE_CARGO_LOG="$i_log" \
    CC_aarch64_linux_android="$FAKE_NDK_BIN/aarch64-linux-android24-clang" \
    AR_aarch64_linux_android="$FAKE_NDK_BIN/llvm-ar" \
    bash "$CROSS_SCRIPT" "$CROSS_WS" 2>&1)"
  i_rc=$?
  if [ "$i_rc" -eq 0 ] \
    && echo "$i_out" | grep -q "windows-check: ok" \
    && echo "$i_out" | grep -q "android-check: ok" \
    && grep -q "$CROSS_WS/rust|test --lib --bins --no-run --target x86_64-pc-windows-gnu" "$i_log" \
    && grep -q "$CROSS_WS/rust|test --lib --bins --no-run --target aarch64-linux-android" "$i_log"; then
    i_ok=1
  fi
fi
report_case "i" "$i_ok" "cross-check ok -> saída 0 e ambos alvos ok no workspace exportado"

# j) erro de compilação -> != 0 e FALHOU
j_ok=0
if [ -f "$CROSS_SCRIPT" ]; then
  j_out="$(PATH="$FAKE_BIN:$PATH" FAKE_CARGO_FAIL_TARGET="x86_64-pc-windows-gnu" \
    CC_aarch64_linux_android="$FAKE_NDK_BIN/aarch64-linux-android24-clang" \
    AR_aarch64_linux_android="$FAKE_NDK_BIN/llvm-ar" \
    bash "$CROSS_SCRIPT" "$CROSS_WS" 2>&1)"
  j_rc=$?
  if [ "$j_rc" -ne 0 ] \
    && echo "$j_out" | grep -q "windows-check: FALHOU" \
    && echo "$j_out" | grep -q "RESULTADO: FALHOU"; then
    j_ok=1
  fi
fi
report_case "j" "$j_ok" "cross-check com erro -> saída != 0 e FALHOU"

# k) alvo ausente -> != 0, AVISO e INCOMPLETO
k_ok=0
if [ -f "$CROSS_SCRIPT" ]; then
  k_out="$(PATH="$FAKE_BIN:$PATH" FAKE_RUSTUP_TARGETS="aarch64-linux-android" \
    CC_aarch64_linux_android="$FAKE_NDK_BIN/aarch64-linux-android24-clang" \
    AR_aarch64_linux_android="$FAKE_NDK_BIN/llvm-ar" \
    bash "$CROSS_SCRIPT" "$CROSS_WS" 2>&1)"
  k_rc=$?
  if [ "$k_rc" -ne 0 ] \
    && echo "$k_out" | grep -q "AVISO:" \
    && echo "$k_out" | grep -q "RESULTADO: INCOMPLETO"; then
    k_ok=1
  fi
fi
report_case "k" "$k_ok" "cross-check com alvo ausente -> saída != 0, AVISO e INCOMPLETO"

# l) NDK ausente -> != 0, AVISO e INCOMPLETO
l_ok=0
if [ -f "$CROSS_SCRIPT" ]; then
  l_out="$(PATH="$FAKE_BIN:$PATH" HOME="$WORK/empty_home" ANDROID_NDK_HOME="" ANDROID_HOME="" \
    CC_aarch64_linux_android="" AR_aarch64_linux_android="" \
    bash "$CROSS_SCRIPT" "$CROSS_WS" 2>&1)"
  l_rc=$?
  if [ "$l_rc" -ne 0 ] \
    && echo "$l_out" | grep -q "AVISO:" \
    && echo "$l_out" | grep -q "RESULTADO: INCOMPLETO"; then
    l_ok=1
  fi
fi
report_case "l" "$l_ok" "cross-check com NDK ausente -> saída != 0, AVISO e INCOMPLETO"

# m) --skip-cross -> 0 e pulado
m_ok=0
if [ -f "$CROSS_SCRIPT" ]; then
  m_out="$(PATH="$FAKE_BIN:$PATH" FAKE_RUSTUP_TARGETS="" HOME="$WORK/empty_home" \
    CC_aarch64_linux_android="" AR_aarch64_linux_android="" \
    bash "$CROSS_SCRIPT" --skip-cross "$CROSS_WS" 2>&1)"
  m_rc=$?
  if [ "$m_rc" -eq 0 ] \
    && echo "$m_out" | grep -q "windows-check: pulado" \
    && echo "$m_out" | grep -q "android-check: pulado"; then
    m_ok=1
  fi
fi
report_case "m" "$m_ok" "cross-check --skip-cross -> saída 0 e pulado"

# n) CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER chega ao cargo com o caminho do clang do NDK
n_ok=0
if [ -f "$CROSS_SCRIPT" ]; then
  n_log="$WORK/n_cargo.log"
  n_out="$(PATH="$FAKE_BIN:$PATH" FAKE_CARGO_LOG="$n_log" \
    CC_aarch64_linux_android="$FAKE_NDK_BIN/aarch64-linux-android24-clang" \
    AR_aarch64_linux_android="$FAKE_NDK_BIN/llvm-ar" \
    bash "$CROSS_SCRIPT" "$CROSS_WS" 2>&1)"
  n_rc=$?
  if [ "$n_rc" -eq 0 ] \
    && grep -q "aarch64-linux-android|LINKER=$FAKE_NDK_BIN/aarch64-linux-android24-clang" "$n_log"; then
    n_ok=1
  fi
fi
report_case "n" "$n_ok" "CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER exportado com o clang do NDK"

TOTAL=$((PASS + FAIL))
echo "TOTAL: $PASS/$TOTAL PASS ($FAIL FAIL)"
[ "$FAIL" -eq 0 ]
