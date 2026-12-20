#!/usr/bin/env bash
# Pre-tag verification script: runs the same test suites as the Linux CI job
# in `.github/workflows/release.yml` (`jobs.linux-x64`) with `TZ=UTC`.
#
# Connection to `.github/workflows/release.yml`:
#   - `runs-on` (`ubuntu-22.04` -> `ubuntu:22.04` container image)
#   - `env.FLUTTER_VERSION`
#   - `System dependencies` (`apt-get install` packages)
#   - `Rust tests` (`working-directory: rust`, `cargo test --lib --bins`)
#   - `Flutter tests` (`flutter pub get`, `flutter test`)
#
# If `podman` or `docker` is available and accessible, executes inside an
# Ubuntu container matching `runs-on`. Otherwise falls back to local execution
# with `TZ=UTC` and warns that the environment is not identical to CI.
# Always runs both Rust and Flutter suites, prints each suite's `test result`
# line in the summary, and exits non-zero if any suite fails.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORKFLOW="$ROOT/.github/workflows/release.yml"

[ -f "$WORKFLOW" ] || {
  echo "Erro: workflow não encontrado em $WORKFLOW" >&2
  exit 1
}

# Extract linux-x64 job settings directly from .github/workflows/release.yml.
RUNS_ON="$(awk '
  /^  linux-x64:/ { in_job=1; next }
  in_job && /^  [a-zA-Z0-9_-]+:/ { exit }
  in_job && /^[[:space:]]*runs-on:/ {
    sub(/^[[:space:]]*runs-on:[[:space:]]*/, ""); gsub(/["'\'' ]/, ""); print; exit
  }
' "$WORKFLOW")"

FLUTTER_VERSION="$(awk '
  /^  linux-x64:/ { in_job=1; next }
  in_job && /^  [a-zA-Z0-9_-]+:/ { exit }
  in_job && /^[[:space:]]*FLUTTER_VERSION:/ {
    sub(/^[[:space:]]*FLUTTER_VERSION:[[:space:]]*/, ""); gsub(/["'\'' ]/, ""); print; exit
  }
' "$WORKFLOW")"

RUST_TEST_CMD="$(awk '
  /^  linux-x64:/ { in_job=1; next }
  in_job && /^  [a-zA-Z0-9_-]+:/ { exit }
  in_job && /- name: Rust tests/ { in_step=1; next }
  in_step && /^[[:space:]]*- / { exit }
  in_step && /^[[:space:]]*run:/ {
    sub(/^[[:space:]]*run:[[:space:]]*/, ""); print; exit
  }
' "$WORKFLOW")"

FLUTTER_TEST_CMDS="$(awk '
  /^  linux-x64:/ { in_job=1; next }
  in_job && /^  [a-zA-Z0-9_-]+:/ { exit }
  in_job && /- name: Flutter tests/ { in_step=1; next }
  in_step && /^[[:space:]]*- / { exit }
  in_step && /^[[:space:]]*run:[[:space:]]*\|/ { in_run=1; next }
  in_run && /^          / {
    sub(/^[[:space:]]+/, ""); print; next
  }
  in_run { exit }
' "$WORKFLOW")"

[ -n "$RUNS_ON" ] || { echo "Erro: não foi possível ler runs-on de $WORKFLOW" >&2; exit 1; }
[ -n "$FLUTTER_VERSION" ] || { echo "Erro: não foi possível ler FLUTTER_VERSION de $WORKFLOW" >&2; exit 1; }
[ -n "$RUST_TEST_CMD" ] || { echo "Erro: não foi possível ler Rust tests de $WORKFLOW" >&2; exit 1; }
[ -n "$FLUTTER_TEST_CMDS" ] || { echo "Erro: não foi possível ler Flutter tests de $WORKFLOW" >&2; exit 1; }

run_suites() {
  export TZ=UTC
  local log_dir
  log_dir="$(mktemp -d)"
  trap 'rm -rf "$log_dir"' RETURN

  local rust_log="$log_dir/rust.log"
  local flutter_log="$log_dir/flutter.log"
  local rust_rc=0
  local flutter_rc=0

  echo "==> [TZ=$TZ] Rust tests (rust/): $RUST_TEST_CMD"
  set +e
  (
    cd "$ROOT/rust"
    bash -eo pipefail -c "$RUST_TEST_CMD"
  ) 2>&1 | tee "$rust_log"
  rust_rc=${PIPESTATUS[0]}
  set -e

  echo ""
  echo "==> [TZ=$TZ] Flutter tests (repo root):"
  printf '%s\n' "$FLUTTER_TEST_CMDS" | sed 's/^/    /'
  set +e
  (
    cd "$ROOT"
    bash -eo pipefail -c "$FLUTTER_TEST_CMDS"
  ) 2>&1 | tee "$flutter_log"
  flutter_rc=${PIPESTATUS[0]}
  set -e

  echo ""
  echo "==================== PRE-TAG CHECK SUMMARY (TZ=$TZ) ===================="
  echo "-- Rust test result lines:"
  local rust_results
  rust_results="$(grep -E '^test result:' "$rust_log" || true)"
  if [ -n "$rust_results" ]; then
    printf '%s\n' "$rust_results"
  else
    echo "(nenhuma linha 'test result:' encontrada; exit=$rust_rc)"
  fi

  echo "-- Flutter test result line:"
  local flutter_summary
  flutter_summary="$(tr '\r' '\n' < "$flutter_log" | grep -E '(\+[0-9]+|All tests passed!|Some tests failed\.)' | tail -n 1 || true)"
  if [ -n "$flutter_summary" ]; then
    echo "test result (flutter): $flutter_summary"
  else
    echo "test result (flutter): (nenhuma linha de resultado encontrada; exit=$flutter_rc)"
  fi

  echo "-- Exit codes: rust=$rust_rc flutter=$flutter_rc"
  if [ "$rust_rc" -ne 0 ] || [ "$flutter_rc" -ne 0 ]; then
    echo "RESULTADO: FALHOU (não criar tag)." >&2
    return 1
  fi
  echo "RESULTADO: OK (pronto para tag)."
  return 0
}

if [ "${1:-}" = "--inside-container" ]; then
  run_suites
  exit $?
fi

REQUIRE_CLEAN=0
SKIP_CROSS=0
for arg in "$@"; do
  case "$arg" in
    --require-clean)
      REQUIRE_CLEAN=1
      ;;
    --skip-cross)
      SKIP_CROSS=1
      ;;
    *)
      echo "Erro: opção desconhecida '$arg'. Uso: $0 [--require-clean] [--skip-cross]" >&2
      exit 2
      ;;
  esac
done

HEAD_SHA="$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || true)"
IS_DIRTY=0
if [ -n "$(git -C "$ROOT" status --porcelain 2>/dev/null || true)" ]; then
  IS_DIRTY=1
fi

EXPORT_DIR="$(mktemp -d)"
BUILD_CTX=""
cleanup_tmp() {
  if [ -n "$EXPORT_DIR" ]; then
    rm -rf "$EXPORT_DIR"
  fi
  if [ -n "$BUILD_CTX" ]; then
    rm -rf "$BUILD_CTX"
  fi
  return 0
}
trap cleanup_tmp EXIT

EXPORT_ARGS=()
if [ "$REQUIRE_CLEAN" -eq 1 ]; then
  EXPORT_ARGS+=(--require-clean)
fi
bash "$ROOT/scripts/lib/export-head.sh" "${EXPORT_ARGS[@]}" "$ROOT" "$EXPORT_DIR"

print_tested_sha() {
  if [ "$IS_DIRTY" -eq 1 ]; then
    echo "AVISO: testado: HEAD $HEAD_SHA; mudanças locais NÃO testadas"
  else
    echo "Testado: HEAD $HEAD_SHA"
  fi
}

run_host_cross_checks() {
  local cache_dir="${XDG_CACHE_HOME:-$HOME/.cache}/chronos-pre-tag-ci"
  mkdir -p "$cache_dir/cross-target"
  local cross_args=()
  if [ "$SKIP_CROSS" -eq 1 ]; then
    cross_args+=(--skip-cross)
  fi
  CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$cache_dir/cross-target}" \
    bash "$ROOT/scripts/lib/cross-check.sh" "${cross_args[@]}" "$EXPORT_DIR"
}

RUNTIME=""
if command -v podman >/dev/null 2>&1 && podman info >/dev/null 2>&1; then
  RUNTIME="podman"
elif command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1; then
  RUNTIME="docker"
fi

if [ -z "$RUNTIME" ]; then
  echo "AVISO: podman/docker indisponível ou sem acesso ao daemon." >&2
  echo "AVISO: rodando localmente com TZ=UTC — este ambiente NÃO é igual ao CI ($RUNS_ON)." >&2
  set +e
  run_suites
  rc=$?
  run_host_cross_checks
  cross_rc=$?
  set -e
  if [ "$rc" -eq 0 ] && [ "$cross_rc" -ne 0 ]; then
    rc="$cross_rc"
  fi
  print_tested_sha
  exit "$rc"
fi

# Map GitHub Actions runner label (e.g. ubuntu-22.04) to container image (ubuntu:22.04).
if [[ "$RUNS_ON" =~ ^ubuntu-(.+)$ ]]; then
  BASE_IMAGE="ubuntu:${BASH_REMATCH[1]}"
else
  BASE_IMAGE="ubuntu:22.04"
fi

CI_IMAGE="chronos-pre-tag-ci:${RUNS_ON}-flutter-${FLUTTER_VERSION}-v3"

if ! "$RUNTIME" image inspect "$CI_IMAGE" >/dev/null 2>&1; then
  echo "==> Construindo imagem CI ($CI_IMAGE a partir de $BASE_IMAGE)..."
  BUILD_CTX="$(mktemp -d)"
  cat > "$BUILD_CTX/Dockerfile" <<EOF
FROM $BASE_IMAGE
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get -o Acquire::Retries=1 -o Acquire::http::Timeout=15 update && apt-get install -y --no-install-recommends \
    ca-certificates curl git xz-utils unzip \
    clang cmake ninja-build pkg-config libgtk-3-dev liblzma-dev \
    libssl-dev libstdc++-12-dev jq libxkbcommon-dev \
  && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup \
    CARGO_HOME=/opt/cargo
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --no-modify-path --profile minimal --default-toolchain stable \
  && chmod -R a+rwX /opt/rustup /opt/cargo
RUN curl -fsSL "https://storage.googleapis.com/flutter_infra_release/releases/stable/linux/flutter_linux_${FLUTTER_VERSION}-stable.tar.xz" \
    | tar -xJ -C /opt \
  && git config --system --add safe.directory '*' \
  && /opt/flutter/bin/flutter --version \
  && chmod -R a+rwX /opt/flutter
ENV PATH="/opt/flutter/bin:/opt/cargo/bin:\${PATH}"
# GitHub Actions ubuntu runners include tzdata, sudo/visudo, and nss tools by default.
RUN apt-get -o Acquire::Retries=1 -o Acquire::http::Timeout=15 update && apt-get install -y --no-install-recommends \
    tzdata sudo libnss3-tools \
  && rm -rf /var/lib/apt/lists/*
# GitHub Actions ubuntu runners also include zip, gsettings, node, and browsers (Firefox).
RUN apt-get -o Acquire::Retries=1 -o Acquire::http::Timeout=15 update && apt-get install -y --no-install-recommends \
    zip libglib2.0-bin bzip2 \
  && rm -rf /var/lib/apt/lists/* \
  && curl -fsSL "https://nodejs.org/dist/v22.14.0/node-v22.14.0-linux-x64.tar.xz" \
    | tar -xJ -C /usr/local --strip-components=1 \
  && curl -fsSL "https://download.mozilla.org/?product=firefox-latest-ssl&os=linux64&lang=en-US" -o /tmp/firefox.tar \
  && tar -xf /tmp/firefox.tar -C /opt \
  && rm -f /tmp/firefox.tar \
  && ln -sf /opt/firefox/firefox /usr/local/bin/firefox
EOF
  "$RUNTIME" build --network=host -t "$CI_IMAGE" "$BUILD_CTX"
  rm -rf "$BUILD_CTX"
  BUILD_CTX=""
fi

CACHE_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/chronos-pre-tag-ci"
mkdir -p "$CACHE_DIR/home" "$CACHE_DIR/cargo" "$CACHE_DIR/target" "$CACHE_DIR/pub"

PASSWD_FILE="$CACHE_DIR/passwd"
GROUP_FILE="$CACHE_DIR/group"
"$RUNTIME" run --rm --entrypoint cat "$CI_IMAGE" /etc/passwd > "$PASSWD_FILE"
"$RUNTIME" run --rm --entrypoint cat "$CI_IMAGE" /etc/group > "$GROUP_FILE"
if ! grep -q ":$(id -u):" "$PASSWD_FILE"; then
  echo "runner:x:$(id -u):$(id -g)::/ci-cache/home:/bin/bash" >> "$PASSWD_FILE"
fi
if ! grep -q ":$(id -g):" "$GROUP_FILE"; then
  echo "runner:x:$(id -g):" >> "$GROUP_FILE"
fi

echo "==> Executando testes em contêiner $RUNTIME ($CI_IMAGE, TZ=UTC)..."
set +e
"$RUNTIME" run --rm --network=host \
  --user "$(id -u):$(id -g)" \
  -v "$PASSWD_FILE:/etc/passwd:ro" \
  -v "$GROUP_FILE:/etc/group:ro" \
  -e TZ=UTC \
  -e HOME=/ci-cache/home \
  -e CARGO_HOME=/ci-cache/cargo \
  -e PUB_CACHE=/ci-cache/pub \
  -e RUSTUP_HOME=/opt/rustup \
  -e PATH="/opt/flutter/bin:/opt/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin" \
  -v "$EXPORT_DIR:/src:ro" \
  -v "$CACHE_DIR:/ci-cache" \
  -w /tmp \
  "$CI_IMAGE" \
  bash -ec 'mkdir -p /tmp/workspace && tar -C /src -cf - . | tar -C /tmp/workspace -xf - && rm -rf /tmp/workspace/rust/target && ln -s /ci-cache/target /tmp/workspace/rust/target && bash /tmp/workspace/scripts/pre-tag-check.sh --inside-container'
rc=$?
run_host_cross_checks
cross_rc=$?
set -e
if [ "$rc" -eq 0 ] && [ "$cross_rc" -ne 0 ]; then
  rc="$cross_rc"
fi
print_tested_sha
exit "$rc"
