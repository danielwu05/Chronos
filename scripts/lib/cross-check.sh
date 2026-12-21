#!/usr/bin/env bash
# Compila os testes Rust no host para Windows (x86_64-pc-windows-gnu) e Android (aarch64-linux-android)
# usando o workspace exportado do HEAD.
# Uso: cross-check.sh [--skip-cross] <export_dir>
set -euo pipefail

SKIP_CROSS=0
POSITIONAL=()

for arg in "$@"; do
  case "$arg" in
    --skip-cross)
      SKIP_CROSS=1
      ;;
    -*)
      echo "Erro: opção desconhecida '$arg'. Uso: $0 [--skip-cross] <export_dir>" >&2
      exit 2
      ;;
    *)
      POSITIONAL+=("$arg")
      ;;
  esac
done

if [ "${#POSITIONAL[@]}" -ne 1 ]; then
  echo "Erro: uso: $0 [--skip-cross] <export_dir>" >&2
  exit 2
fi

EXPORT_DIR="${POSITIONAL[0]}"

if [ "$SKIP_CROSS" -eq 1 ]; then
  echo ""
  echo "==================== CROSS-CHECK SUMMARY (HOST) ===================="
  echo "AVISO: cross-check pulado (--skip-cross)."
  echo "windows-check: pulado"
  echo "android-check: pulado"
  echo "RESULTADO: OK (cross-check pulado)"
  exit 0
fi

if [ ! -f "$EXPORT_DIR/rust/Cargo.toml" ]; then
  echo "Erro: rust/Cargo.toml não encontrado em '$EXPORT_DIR'." >&2
  exit 1
fi

has_rust_target() {
  local target="$1"
  if command -v rustup >/dev/null 2>&1; then
    rustup target list --installed 2>/dev/null | grep -Fxq "$target"
    return $?
  fi
  return 0
}

resolve_android_ndk_env() {
  if [ -n "${CC_aarch64_linux_android:-}" ] && [ -n "${AR_aarch64_linux_android:-}" ] \
    && [ -x "${CC_aarch64_linux_android}" ] && [ -x "${AR_aarch64_linux_android}" ]; then
    export CC_aarch64_linux_android AR_aarch64_linux_android
    export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="${CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER:-$CC_aarch64_linux_android}"
    return 0
  fi

  local sdk_root="${ANDROID_HOME:-$HOME/Android/Sdk}"
  local candidates=()
  if [ -n "${ANDROID_NDK_HOME:-}" ]; then
    candidates+=("${ANDROID_NDK_HOME}/toolchains/llvm/prebuilt/linux-x86_64/bin")
  fi
  if [ -n "${NDK_HOME:-}" ]; then
    candidates+=("${NDK_HOME}/toolchains/llvm/prebuilt/linux-x86_64/bin")
  fi
  candidates+=("${sdk_root}/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin")

  if [ -d "${sdk_root}/ndk" ]; then
    local d
    while IFS= read -r d; do
      [ -n "$d" ] && candidates+=("$d")
    done < <(ls -1d "${sdk_root}/ndk/"*"/toolchains/llvm/prebuilt/linux-x86_64/bin" 2>/dev/null | sort -r || true)
  fi

  local dir
  for dir in "${candidates[@]}"; do
    if [ -x "$dir/aarch64-linux-android24-clang" ] && [ -x "$dir/llvm-ar" ]; then
      export CC_aarch64_linux_android="$dir/aarch64-linux-android24-clang"
      export AR_aarch64_linux_android="$dir/llvm-ar"
      export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$dir/aarch64-linux-android24-clang"
      return 0
    fi
  done

  return 1
}

run_target_check() {
  local target="$1"
  local log_file="$2"
  local rc=0
  echo "==> [HOST] cargo test --lib --bins --no-run --target $target"
  set +e
  (
    cd "$EXPORT_DIR/rust"
    cargo test --lib --bins --no-run --target "$target"
  ) 2>&1 | tee "$log_file"
  rc=${PIPESTATUS[0]}
  set -e
  return "$rc"
}

LOG_DIR="$(mktemp -d)"
trap 'rm -rf "$LOG_DIR"' EXIT

WARNINGS=()
FAILED=0
INCOMPLETE=0
WIN_STATUS="ok"
ANDROID_STATUS="ok"

if ! command -v cargo >/dev/null 2>&1; then
  WARNINGS+=("AVISO: 'cargo' não encontrado no PATH do host.")
  WIN_STATUS="INCOMPLETO (cargo ausente)"
  ANDROID_STATUS="INCOMPLETO (cargo ausente)"
  INCOMPLETE=1
else
  # 1) Windows target
  if ! has_rust_target "x86_64-pc-windows-gnu"; then
    WARNINGS+=("AVISO: alvo Rust 'x86_64-pc-windows-gnu' não instalado (rustup target add x86_64-pc-windows-gnu).")
    WIN_STATUS="INCOMPLETO (alvo ausente)"
    INCOMPLETE=1
  else
    win_log="$LOG_DIR/win.log"
    win_rc=0
    run_target_check "x86_64-pc-windows-gnu" "$win_log" || win_rc=$?
    if [ "$win_rc" -eq 0 ]; then
      WIN_STATUS="ok"
    elif grep -qiE "can't find crate for|target may not be installed|does not have target" "$win_log"; then
      WARNINGS+=("AVISO: alvo Rust 'x86_64-pc-windows-gnu' ausente no toolchain.")
      WIN_STATUS="INCOMPLETO (alvo ausente)"
      INCOMPLETE=1
    else
      WIN_STATUS="FALHOU"
      FAILED=1
    fi
  fi

  # 2) Android target
  if ! has_rust_target "aarch64-linux-android"; then
    WARNINGS+=("AVISO: alvo Rust 'aarch64-linux-android' não instalado (rustup target add aarch64-linux-android).")
    ANDROID_STATUS="INCOMPLETO (alvo ausente)"
    INCOMPLETE=1
  elif ! resolve_android_ndk_env; then
    WARNINGS+=("AVISO: Android NDK (aarch64-linux-android24-clang / llvm-ar) não encontrado.")
    ANDROID_STATUS="INCOMPLETO (NDK ausente)"
    INCOMPLETE=1
  else
    android_log="$LOG_DIR/android.log"
    android_rc=0
    run_target_check "aarch64-linux-android" "$android_log" || android_rc=$?
    if [ "$android_rc" -eq 0 ]; then
      ANDROID_STATUS="ok"
    elif grep -qiE "can't find crate for|target may not be installed|does not have target" "$android_log"; then
      WARNINGS+=("AVISO: alvo Rust 'aarch64-linux-android' ausente no toolchain.")
      ANDROID_STATUS="INCOMPLETO (alvo ausente)"
      INCOMPLETE=1
    else
      ANDROID_STATUS="FALHOU"
      FAILED=1
    fi
  fi
fi

echo ""
echo "==================== CROSS-CHECK SUMMARY (HOST) ===================="
if [ "${#WARNINGS[@]}" -gt 0 ]; then
  printf '%s\n' "${WARNINGS[@]}"
fi
echo "windows-check: $WIN_STATUS"
echo "android-check: $ANDROID_STATUS"

if [ "$FAILED" -ne 0 ]; then
  echo "RESULTADO: FALHOU (não criar tag)." >&2
  exit 1
fi
if [ "$INCOMPLETE" -ne 0 ]; then
  echo "RESULTADO: INCOMPLETO (alvo/NDK ausente; não criar tag)." >&2
  exit 1
fi
echo "RESULTADO: OK"
exit 0
