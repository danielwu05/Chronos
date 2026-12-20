#!/usr/bin/env bash
# scripts/qa-run.sh [linux|android|windows|ext|all]
# Executa testes automatizados de ponta a ponta do Chronos por plataforma.

set -uo pipefail

TARGET="${1:-all}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$ROOT_DIR"

mkdir -p build build/qa-shots build/test-envs

STATUS_LINUX="NÃO EXECUTADO"
STATUS_EXT="NÃO EXECUTADO"
STATUS_ANDROID="NÃO EXECUTADO"
STATUS_WINDOWS="NÃO EXECUTADO"

FAILURES=()

log_step() {
  echo ""
  echo "=========================================================="
  echo ">> $1"
  echo "=========================================================="
}

run_linux() {
  log_step "Executando testes no Linux"
  local linux_failed=0

  echo "[1/3] flutter test (testes unitários e de widget)..."
  if ! flutter test; then
    echo "FALHA: flutter test falhou." >&2
    FAILURES+=("Linux: flutter test")
    linux_failed=1
  fi

  echo "[2/3] flutter drive integration_test/*_test.dart -d linux..."
  for test_file in integration_test/home_test.dart integration_test/rules_test.dart integration_test/metrics_test.dart integration_test/settings_test.dart; do
    echo ">> Rodando $test_file..."
    if ! QA_PLATFORM=linux flutter drive --driver=test_driver/integration_test.dart --target="$test_file" -d linux; then
      echo "FALHA em $test_file." >&2
      FAILURES+=("Linux: $test_file")
      linux_failed=1
    fi
  done

  echo "[3/3] cargo test --lib --manifest-path rust/Cargo.toml..."
  if ! cargo test --lib --manifest-path rust/Cargo.toml; then
    echo "FALHA: cargo test --lib falhou." >&2
    FAILURES+=("Linux: cargo test --lib")
    linux_failed=1
  fi

  if [ $linux_failed -eq 0 ]; then
    STATUS_LINUX="PASSOU"
  else
    STATUS_LINUX="FALHOU"
  fi
}

run_ext() {
  log_step "Executando testes das Extensões de Navegador"
  local ext_failed=0

  echo "[1/2] node --test (testes unitários do núcleo compartilhado focus_filters_core.js)..."
  if ! node --test test_e2e/extensions/focus_filters_core.test.js; then
    echo "FALHA: testes unitários em Node falharam." >&2
    FAILURES+=("Extensões: focus_filters_core.test.js (Node)")
    ext_failed=1
  fi

  echo "[2/2] npx playwright test (testes E2E Chromium)..."
  if ! npx --prefix test_e2e/extensions playwright test --config test_e2e/extensions/playwright.config.js; then
    echo "FALHA: testes Playwright falharam." >&2
    FAILURES+=("Extensões: Playwright E2E")
    ext_failed=1
  fi

  if [ $ext_failed -eq 0 ]; then
    STATUS_EXT="PASSOU"
  else
    STATUS_EXT="FALHOU"
  fi
}

run_android() {
  local avd="${CHRONOS_QA_AVD:-chronos_api35}"
  log_step "Executando testes no Android (emulador $avd)"
  local sdk_dir="${ANDROID_HOME:-$HOME/Android/Sdk}"
  local adb="$sdk_dir/platform-tools/adb"
  local emulator="$sdk_dir/emulator/emulator"

  if [ ! -x "$adb" ]; then
    adb="$(command -v adb 2>/dev/null || true)"
  fi
  if [ ! -x "$emulator" ]; then
    emulator="$(command -v emulator 2>/dev/null || true)"
  fi

  if [ -z "$adb" ] || [ ! -x "$adb" ]; then
    echo "AVISO: adb não encontrado. Pulando testes do Android."
    STATUS_ANDROID="PULADO (adb não disponível)"
    return 0
  fi

  local target_serial=""
  local devices
  devices=$("$adb" devices 2>/dev/null | grep -E '^emulator-[0-9]+' | awk '{print $1}' || true)

  for dev in $devices; do
    if [ "$dev" = "emulator-5554" ]; then
      continue # Proibido tocar no chronos_api26 / emulator-5554 do usuário
    fi
    local avd_name
    avd_name=$("$adb" -s "$dev" emu avd name 2>/dev/null | tr -d '\r\n' || true)
    if [[ "$avd_name" == *"$avd"* ]]; then
      target_serial="$dev"
      break
    fi
  done

  local started_here=0
  if [ -z "$target_serial" ]; then
    started_here=1
    if [ -x "$emulator" ]; then
      echo "Iniciando emulador $avd na porta 5556 via setsid..."
      setsid "$emulator" -avd "$avd" -port 5556 -no-audio > "build/test-envs/emulator-${avd}.log" 2>&1 &
    else
      echo "Iniciando emulador $avd via flutter emulators..."
      flutter emulators --launch "$avd" >/dev/null 2>&1 &
    fi
    target_serial="emulator-5556"

    echo "Aguardando dispositivo $target_serial via adb..."
    timeout 120 "$adb" -s "$target_serial" wait-for-device 2>/dev/null || true
  fi

  local start_time
  start_time=$(date +%s)
  local boot_done=0
  while [ $(($(date +%s) - start_time)) -lt 300 ]; do
    local val
    val=$("$adb" -s "$target_serial" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r\n' || true)
    if [ "$val" = "1" ]; then
      boot_done=1
      break
    fi
    sleep 2
  done

  if [ $boot_done -ne 1 ]; then
    echo "ERRO: Timeout aguardando boot do emulador $target_serial ($avd)." >&2
    if [ $started_here -eq 1 ]; then
      "$adb" -s "$target_serial" emu kill 2>/dev/null || true
    fi
    STATUS_ANDROID="FALHOU (timeout no boot do emulador)"
    FAILURES+=("Android: emulador $avd não terminou o boot em 300 s")
    return 0
  fi

  echo "Dispositivo Android pronto: $target_serial"
  echo "Executando testes no Android: flutter drive em $target_serial..."
  local android_failed=0
  for test_file in integration_test/home_test.dart integration_test/rules_test.dart integration_test/metrics_test.dart integration_test/settings_test.dart; do
    echo ">> Rodando $test_file no Android ($target_serial)..."
    if ! QA_PLATFORM=android flutter drive --driver=test_driver/integration_test.dart --target="$test_file" -d "$target_serial"; then
      echo "FALHA em $test_file (Android)." >&2
      FAILURES+=("Android: $test_file")
      android_failed=1
    fi
  done

  if [ $android_failed -eq 0 ]; then
    STATUS_ANDROID="PASSOU"
  else
    STATUS_ANDROID="FALHOU"
  fi

  echo "Puxando capturas de tela do emulador (se houver)..."
  mkdir -p build/qa-shots/android
  "$adb" -s "$target_serial" pull /sdcard/Download/qa-shots/. build/qa-shots/android/ 2>/dev/null || true
}

run_windows() {
  log_step "Executando testes no Windows (VM chronos-win11)"
  local env_file="$SCRIPT_DIR/vm-windows.env"
  if [ -f "$env_file" ]; then
    # shellcheck source=/dev/null
    source "$env_file"
  fi

  local domain="chronos-win11"
  local vm_user="${VM_USER:-User}"
  local vm_host="${VM_HOST:-}"
  local vm_src_dir="${VM_SRC_DIR:-C:\\chronos-src}"
  local ssh_key="${SSH_KEY:-$HOME/.ssh/id_ed25519}"

  if ! command -v virsh >/dev/null 2>&1; then
    echo "AVISO: virsh não instalado. Pulando testes na VM Windows."
    STATUS_WINDOWS="PULADO (virsh ausente)"
    return 0
  fi

  local vm_state
  vm_state=$(virsh -c qemu:///system domstate "$domain" 2>/dev/null || echo "not_found")
  if [ "$vm_state" = "not_found" ]; then
    echo "AVISO: Domínio '$domain' não encontrado no libvirt."
    STATUS_WINDOWS="PULADO (domínio $domain não encontrado)"
    return 0
  fi

  if [ "$vm_state" != "running" ]; then
    echo "Iniciando VM '$domain'..."
    virsh -c qemu:///system start "$domain" || true
  fi

  local start_time
  start_time=$(date +%s)
  local ssh_ready=false
  local ssh_opts=(-i "$ssh_key" -o BatchMode=yes -o StrictHostKeyChecking=no -o ConnectTimeout=5)

  echo "Aguardando conectividade SSH com a VM Windows (timeout 60s)..."
  while [ $(($(date +%s) - start_time)) -lt 60 ]; do
    local current_host="$vm_host"
    if [ -z "$current_host" ]; then
      current_host=$(virsh -c qemu:///system domifaddr "$domain" --source arp 2>/dev/null | grep -Eo '([0-9]{1,3}\.){3}[0-9]{1,3}' | head -n 1 || true)
      if [ -z "$current_host" ]; then
        current_host=$(virsh -c qemu:///system domifaddr "$domain" --source lease 2>/dev/null | grep -Eo '([0-9]{1,3}\.){3}[0-9]{1,3}' | head -n 1 || true)
      fi
    fi

    if [ -n "$current_host" ]; then
      if ssh "${ssh_opts[@]}" "$vm_user@$current_host" "echo ssh_ready" >/dev/null 2>&1; then
        vm_host="$current_host"
        ssh_ready=true
        break
      fi
    fi
    sleep 3
  done

  if [ "$ssh_ready" != true ]; then
    echo "AVISO: Conexão SSH com a VM Windows não respondeu a tempo."
    STATUS_WINDOWS="PULADO (VM Windows desligada ou SSH não respondeu)"
    return 0
  fi

  echo "Sincronizando código-fonte com a VM Windows via send_source_to_vm..."
  source "$SCRIPT_DIR/vm-windows-run.sh" >/dev/null 2>&1 || true
  send_source_to_vm "$vm_user" "$vm_host" "$vm_src_dir" "$ssh_key"

  echo "Preparando script de execução na VM..."
  ssh "${ssh_opts[@]}" "$vm_user@$vm_host" "echo cd /d \"$vm_src_dir\" > \"$vm_src_dir\\qa-run.bat\" && echo flutter test integration_test -d windows ^> \"$vm_src_dir\\qa-windows.log\" 2^>^&1 >> \"$vm_src_dir\\qa-run.bat\""

  echo "Disparando testes de integração na sessão interativa do Windows (schtasks /it)..."
  ssh "${ssh_opts[@]}" "$vm_user@$vm_host" "schtasks /create /tn ChronosQaTest /tr \"cmd.exe /c \\\"$vm_src_dir\\qa-run.bat\\\"\" /sc once /st 00:00 /it /ru $vm_user /f"
  ssh "${ssh_opts[@]}" "$vm_user@$vm_host" "schtasks /run /tn ChronosQaTest"

  echo "Aguardando conclusão da tarefa interativa..."
  sleep 4
  local task_info
  task_info=$(ssh "${ssh_opts[@]}" "$vm_user@$vm_host" "schtasks /query /tn ChronosQaTest /v /fo list" 2>/dev/null || true)
  if [[ "$task_info" =~ "267011" ]] && ! [[ "$task_info" =~ "Running" ]]; then
    echo "AVISO: A tarefa agendada interativa não pôde iniciar (código 267011)."
    echo "A sessão gráfica do usuário '$vm_user' não está logada/desbloqueada na VM."
    STATUS_WINDOWS="PULADO (Sessão gráfica interativa não logada na VM Windows - faça login no virt-viewer)"
    return 0
  fi

  for _ in {1..90}; do
    local task_status
    task_status=$(ssh "${ssh_opts[@]}" "$vm_user@$vm_host" "schtasks /query /tn ChronosQaTest /fo list" 2>/dev/null | grep -i "Status:" | tr -d '\r\n' || true)
    if [[ "$task_status" =~ Ready|Pronto ]] && ! [[ "$task_status" =~ Running ]]; then
      break
    fi
    sleep 3
  done

  mkdir -p build/qa-shots/windows
  scp "${ssh_opts[@]}" "$vm_user@$vm_host:$vm_src_dir\\qa-windows.log" build/qa-windows.log 2>/dev/null || true
  scp "${ssh_opts[@]}" -r "$vm_user@$vm_host:$vm_src_dir\\build\\qa-shots\\windows\\*" build/qa-shots/windows/ 2>/dev/null || true

  if [ -f "build/qa-windows.log" ] && grep -q "All tests passed" build/qa-windows.log 2>/dev/null; then
    STATUS_WINDOWS="PASSOU"
  elif [ -f "build/qa-windows.log" ]; then
    STATUS_WINDOWS="FALHOU"
    FAILURES+=("Windows: integration_test (ver build/qa-windows.log)")
  else
    STATUS_WINDOWS="PULADO (Sessão interativa não produziu log)"
  fi
}

case "$TARGET" in
  linux)
    run_linux
    ;;
  ext)
    run_ext
    ;;
  android)
    run_android
    ;;
  windows)
    run_windows
    ;;
  all)
    run_linux
    run_ext
    run_android
    run_windows
    ;;
  *)
    echo "Uso: $0 [linux|android|windows|ext|all]"
    exit 1
    ;;
esac

# Gerar relatório final em build/qa-report.md
REPORT_FILE="build/qa-report.md"
cat <<EOF > "$REPORT_FILE"
# Relatório de Execução QA Automatizada

**Data:** $(date '+%Y-%m-%d %H:%M:%S')
**Alvo:** $TARGET

## Resumo por Plataforma
| Plataforma | Status |
|------------|--------|
| Linux      | $STATUS_LINUX |
| Extensões  | $STATUS_EXT |
| Android    | $STATUS_ANDROID |
| Windows    | $STATUS_WINDOWS |

## Falhas Detectadas
EOF

if [ ${#FAILURES[@]} -eq 0 ]; then
  echo "Nenhuma falha detectada nos testes executados." >> "$REPORT_FILE"
else
  for fail in "${FAILURES[@]}"; do
    echo "- ❌ $fail" >> "$REPORT_FILE"
  done
fi

echo ""
cat "$REPORT_FILE"
echo ""

if [ ${#FAILURES[@]} -gt 0 ]; then
  exit 1
fi
exit 0
