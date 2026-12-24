#!/usr/bin/env bash
# scripts/vm-windows-run.sh
# Inicia VM Windows (se necessário), envia o código via tar/SSH,
# compila dentro da VM e executa o Chronos na sessão gráfica interativa.

set -euo pipefail

send_source_to_vm() {
  local user="$1"
  local host="$2"
  local dest_dir="$3"
  local ssh_key="$4"
  local ssh_opts=(-i "$ssh_key" -o BatchMode=yes -o StrictHostKeyChecking=no -o ConnectTimeout=5)

  ssh "${ssh_opts[@]}" "$user@$host" "if not exist \"$dest_dir\" mkdir \"$dest_dir\""
  python3 scripts/gen-changelog.py >/dev/null || true  # CHANGELOG-TAB (o .git não vai para a VM)
  tar --exclude="build" \
      --exclude="rust/target" \
      --exclude=".dart_tool" \
      --exclude="dist" \
      --exclude=".git" \
      --exclude="android/.gradle" \
      -cf - . | ssh "${ssh_opts[@]}" "$user@$host" "tar -xf - -C \"$dest_dir\""
}

send_dev_extensions_to_vm() {
  local user="$1"
  local host="$2"
  local vm_ext_dir="$3"
  local ssh_key="$4"
  local build_mode="$5"
  local script_dir="$6"
  local ssh_opts=(-i "$ssh_key" -o BatchMode=yes -o StrictHostKeyChecking=no -o ConnectTimeout=5)

  local tmp_ext
  tmp_ext="$(mktemp -d)"
  trap 'rm -rf "$tmp_ext"' RETURN

  "$script_dir/qa/prep-dev-extension.sh" --mode "$build_mode" "$tmp_ext"
  ssh "${ssh_opts[@]}" "$user@$host" "(if exist \"$vm_ext_dir\" rmdir /s /q \"$vm_ext_dir\") & mkdir \"$vm_ext_dir\""
  tar -cf - -C "$tmp_ext" . | ssh "${ssh_opts[@]}" "$user@$host" "tar -xf - -C \"$vm_ext_dir\""
}

if [[ "${BASH_SOURCE[0]}" == "${0}" ]]; then
DOMAIN="chronos-win11"
DRY_RUN=false
PROFILE=false
RELEASE=false

for arg in "$@"; do
  case "$arg" in
    --dry-run)
      DRY_RUN=true
      ;;
    --profile)
      PROFILE=true
      ;;
    --release)
      RELEASE=true
      ;;
    -h|--help)
      echo "Uso: $0 [win10|win11] [--profile|--release] [--dry-run]"
      echo "  --profile  Compila e executa em modo Profile (padrão: Debug)"
      echo "  --release  Compila e executa em modo Release (sem cópia dev da extensão)"
      echo "Exemplo: $0 win11"
      echo "         $0 win10 --profile"
      echo "         $0 --profile --dry-run"
      exit 0
      ;;
    win10|chronos-win10)
      DOMAIN="chronos-win10"
      ;;
    win11|chronos-win11)
      DOMAIN="chronos-win11"
      ;;
    *)
      if [[ ! "$arg" =~ ^-- ]]; then
        DOMAIN="$arg"
      fi
      ;;
  esac
done

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ENV_FILE="$SCRIPT_DIR/vm-windows.env"

if [ -f "$ENV_FILE" ]; then
  # shellcheck source=/dev/null
  source "$ENV_FILE"
fi

VM_USER="${VM_USER:-User}"
VM_HOST="${VM_HOST:-}"
VM_SRC_DIR="${VM_SRC_DIR:-C:\\chronos-src}"
VM_DEV_EXT_DIR="${VM_DEV_EXT_DIR:-C:\\chronos-dev-ext}"
SSH_KEY="${SSH_KEY:-$HOME/.ssh/id_ed25519}"

if [ "$RELEASE" = true ]; then
  BUILD_MODE="Release"
  BUILD_CMD="flutter build windows --release --no-tree-shake-icons"
  RUNNER_SUBDIR="Release"
  TASK_NAME="ChronosRelRun"
  USE_DEV_EXT=false
elif [ "$PROFILE" = true ]; then
  BUILD_MODE="Profile"
  BUILD_CMD="flutter build windows --profile --no-tree-shake-icons"
  RUNNER_SUBDIR="Profile"
  TASK_NAME="ChronosProfRun"
  USE_DEV_EXT=true
else
  BUILD_MODE="Debug"
  BUILD_CMD="flutter build windows --debug"
  RUNNER_SUBDIR="Debug"
  TASK_NAME="ChronosDevRun"
  USE_DEV_EXT=true
fi

if [ "$DRY_RUN" = true ]; then
  echo "=== [DRY-RUN] scripts/vm-windows-run.sh ==="
  echo "Domínio libvirt: $DOMAIN"
  echo "Modo: $BUILD_MODE"
  echo "Configuração:"
  echo "  VM_USER: $VM_USER"
  echo "  VM_HOST: ${VM_HOST:-[descoberta automática via virsh domifaddr]}"
  echo "  VM_SRC_DIR: $VM_SRC_DIR"
  if [ "$USE_DEV_EXT" = true ]; then
    echo "  VM_DEV_EXT_DIR: $VM_DEV_EXT_DIR"
  fi
  echo "  SSH_KEY: $SSH_KEY"
  echo "[1/6] Verificar estado da VM '$DOMAIN' em qemu:///system. Se 'shut off', executar:"
  echo "      virsh -c qemu:///system start $DOMAIN"
  echo "[2/6] Verificar se virt-viewer já está aberto para o domínio. Se não:"
  echo "      setsid virt-viewer -c qemu:///system $DOMAIN >/dev/null 2>&1 &"
  echo "[3/6] Resolver IP (${VM_HOST:-virsh -c qemu:///system domifaddr $DOMAIN --source arp}) e aguardar porta 22 (SSH) responder (timeout 240s)"
  echo "[4/6] Enviar código-fonte atualizado via tar streaming:"
  echo "      tar --exclude=\"build\" --exclude=\"rust/target\" --exclude=\".dart_tool\" --exclude=\"dist\" --exclude=\".git\" --exclude=\"android/.gradle\" -cf - . | ssh -i $SSH_KEY $VM_USER@<IP> \"tar -xf - -C $VM_SRC_DIR\""
  if [ "$USE_DEV_EXT" = true ]; then
    echo "      + Gerar e enviar cópia DEV das extensões (Chrome e Firefox, portas 5545/5546) para:"
    echo "        Chrome/Edge: $VM_DEV_EXT_DIR\\chrome"
    echo "        Firefox:     $VM_DEV_EXT_DIR\\firefox"
    echo "        msedge.exe --load-extension=$VM_DEV_EXT_DIR\\chrome"
  fi
  echo "[5/6] Compilar Chronos dentro da VM via SSH:"
  echo "      ssh -i $SSH_KEY $VM_USER@<IP> \"cd /d $VM_SRC_DIR && flutter pub get && $BUILD_CMD\""
  echo "      (se falhar, exibe as últimas 40 linhas do log)"
  echo "[6/6] Executar Chronos na sessão gráfica interativa do Windows:"
  echo "      ssh -i $SSH_KEY $VM_USER@<IP> \"taskkill /F /IM chronos_app.exe 2>nul || exit /b 0\""
  echo "      ssh -i $SSH_KEY $VM_USER@<IP> \"schtasks /create /tn $TASK_NAME /tr \\\"\\\"$VM_SRC_DIR\\build\\windows\\x64\\runner\\$RUNNER_SUBDIR\\chronos_app.exe\\\"\\\" /sc once /st 00:00 /it /ru $VM_USER /f\""
  echo "      ssh -i $SSH_KEY $VM_USER@<IP> \"schtasks /run /tn $TASK_NAME\""
  echo "Resumo: Chronos compilado ($BUILD_MODE) e executado na sessão gráfica da VM Windows."
  exit 0
fi

if [ ! -f "$SSH_KEY" ]; then
  echo "ERRO: Chave SSH não encontrada em '$SSH_KEY'." >&2
  echo "Para configurar o acesso SSH à VM Windows, consulte as instruções em docs/test-envs.md" >&2
  exit 1
fi

VM_STATE=$(virsh -c qemu:///system domstate "$DOMAIN" 2>/dev/null || echo "not_found")
if [ "$VM_STATE" = "not_found" ]; then
  echo "ERRO: Domínio '$DOMAIN' não encontrado no libvirt (qemu:///system)." >&2
  exit 1
fi

if [ "$VM_STATE" != "running" ]; then
  echo "Iniciando VM '$DOMAIN'..."
  virsh -c qemu:///system start "$DOMAIN"
fi

if ! pgrep -f "virt-viewer.*$DOMAIN" >/dev/null 2>&1; then
  echo "Abrindo console gráfico com virt-viewer..."
  setsid virt-viewer -c qemu:///system "$DOMAIN" >/dev/null 2>&1 &
fi

START_TIME=$(date +%s)
TIMEOUT=240
SSH_READY=false
SSH_OPTS=(-i "$SSH_KEY" -o BatchMode=yes -o StrictHostKeyChecking=no -o ConnectTimeout=5)

echo "Aguardando conectividade SSH com a VM Windows (timeout ${TIMEOUT}s)..."
while [ $(($(date +%s) - START_TIME)) -lt $TIMEOUT ]; do
  CURRENT_HOST="$VM_HOST"
  if [ -z "$CURRENT_HOST" ]; then
    CURRENT_HOST=$(virsh -c qemu:///system domifaddr "$DOMAIN" --source arp 2>/dev/null | grep -Eo '([0-9]{1,3}\.){3}[0-9]{1,3}' | head -n 1 || true)
    if [ -z "$CURRENT_HOST" ]; then
      CURRENT_HOST=$(virsh -c qemu:///system domifaddr "$DOMAIN" --source lease 2>/dev/null | grep -Eo '([0-9]{1,3}\.){3}[0-9]{1,3}' | head -n 1 || true)
    fi
  fi

  if [ -n "$CURRENT_HOST" ]; then
    if ssh "${SSH_OPTS[@]}" "$VM_USER@$CURRENT_HOST" "echo ssh_ready" >/dev/null 2>&1; then
      VM_HOST="$CURRENT_HOST"
      SSH_READY=true
      break
    fi
  fi
  sleep 3
done

if [ "$SSH_READY" != true ]; then
  echo "ERRO: Timeout de ${TIMEOUT}s aguardando conexão SSH com $VM_USER@${VM_HOST:-[IP desconhecido]}." >&2
  echo "A VM pode estar iniciando ou o OpenSSH Server não está configurado." >&2
  echo "Consulte docs/test-envs.md para instruções detalhadas de configuração." >&2
  exit 1
fi

echo "Conexão SSH estabelecida com sucesso ($VM_USER@$VM_HOST)."

echo "Enviando código-fonte via tar streaming..."
send_source_to_vm "$VM_USER" "$VM_HOST" "$VM_SRC_DIR" "$SSH_KEY"

if [ "$USE_DEV_EXT" = true ]; then
  echo "Enviando cópia DEV das extensões (5545/5546) para $VM_DEV_EXT_DIR..."
  send_dev_extensions_to_vm "$VM_USER" "$VM_HOST" "$VM_DEV_EXT_DIR" "$SSH_KEY" "$BUILD_MODE" "$SCRIPT_DIR"
fi

# Encerra o app antes de compilar: com ele aberto, o passo INSTALL não consegue sobrescrever a DLL.
echo "Encerrando instâncias anteriores do Chronos na VM..."
ssh "${SSH_OPTS[@]}" "$VM_USER@$VM_HOST" "taskkill /F /IM chronos_app.exe 2>nul || exit /b 0"

echo "Compilando Chronos na VM Windows (flutter pub get && $BUILD_CMD)..."
BUILD_LOG=$(mktemp)
set +e
ssh "${SSH_OPTS[@]}" "$VM_USER@$VM_HOST" "cd /d \"$VM_SRC_DIR\" && flutter pub get && $BUILD_CMD" > "$BUILD_LOG" 2>&1
BUILD_STATUS=$?
set -e

if [ $BUILD_STATUS -ne 0 ]; then
  echo "ERRO: Compilação falhou dentro da VM Windows (código $BUILD_STATUS)." >&2
  echo "Últimas 40 linhas da saída de compilação:" >&2
  tail -n 40 "$BUILD_LOG" >&2
  rm -f "$BUILD_LOG"
  exit 1
fi
rm -f "$BUILD_LOG"

echo "Encerrando instâncias anteriores do Chronos na VM..."
ssh "${SSH_OPTS[@]}" "$VM_USER@$VM_HOST" "taskkill /F /IM chronos_app.exe 2>nul || exit /b 0"

EXE_PATH="$VM_SRC_DIR\\build\\windows\\x64\\runner\\$RUNNER_SUBDIR\\chronos_app.exe"

echo "Agendando e disparando execução na sessão gráfica interativa..."
ssh "${SSH_OPTS[@]}" "$VM_USER@$VM_HOST" "schtasks /create /tn $TASK_NAME /tr \"\\\"$EXE_PATH\\\"\" /sc once /st 00:00 /it /ru $VM_USER /f"
ssh "${SSH_OPTS[@]}" "$VM_USER@$VM_HOST" "schtasks /run /tn $TASK_NAME"

echo ""
echo "=========================================================="
echo "Chronos Windows iniciado com sucesso na VM!"
echo "Domínio: $DOMAIN"
echo "Host: $VM_HOST"
echo "Usuário: $VM_USER"
echo "Executável: $EXE_PATH"
if [ "$USE_DEV_EXT" = true ]; then
  echo "Extensão DEV (Chrome/Edge): $VM_DEV_EXT_DIR\\chrome"
  echo "Extensão DEV (Firefox):     $VM_DEV_EXT_DIR\\firefox"
  echo "Carregar no Edge: msedge.exe --load-extension=$VM_DEV_EXT_DIR\\chrome"
fi
echo "Console gráfico ativo no virt-viewer."
echo "=========================================================="
fi
