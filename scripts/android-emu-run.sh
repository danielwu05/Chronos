#!/usr/bin/env bash
# scripts/android-emu-run.sh
# Inicia emulador Android (se necessário), compila o APK debug do Chronos,
# instala e abre o aplicativo em primeiro plano.

set -euo pipefail

AVD="chronos_api26"
DRY_RUN=false

for arg in "$@"; do
  case "$arg" in
    --dry-run)
      DRY_RUN=true
      ;;
    -h|--help)
      echo "Uso: $0 [avd] [--dry-run]"
      echo "Exemplo: $0 chronos_api26"
      echo "         $0 chronos_api37"
      echo "         $0 --dry-run"
      exit 0
      ;;
    *)
      if [[ ! "$arg" =~ ^-- ]]; then
        AVD="$arg"
      fi
      ;;
  esac
done

SDK_DIR="${ANDROID_HOME:-$HOME/Android/Sdk}"
if [ -x "$SDK_DIR/emulator/emulator" ]; then
  EMULATOR="$SDK_DIR/emulator/emulator"
elif command -v emulator >/dev/null 2>&1; then
  EMULATOR="$(command -v emulator)"
else
  EMULATOR="$SDK_DIR/emulator/emulator"
fi

if [ -x "$SDK_DIR/platform-tools/adb" ]; then
  ADB="$SDK_DIR/platform-tools/adb"
elif command -v adb >/dev/null 2>&1; then
  ADB="$(command -v adb)"
else
  ADB="$SDK_DIR/platform-tools/adb"
fi

if [ "$DRY_RUN" = true ]; then
  echo "=== [DRY-RUN] scripts/android-emu-run.sh ==="
  echo "AVD: $AVD"
  echo "SDK_DIR: $SDK_DIR"
  echo "EMULATOR: $EMULATOR"
  echo "ADB: $ADB"
  echo "[1/6] Verificar se algum emulador já está ativo via: $ADB devices"
  echo "[2/6] Se desligado: executar 'setsid $EMULATOR -avd $AVD > build/test-envs/emulator.log 2>&1 &'"
  echo "[3/6] Aguardar emulador via '$ADB wait-for-device' e checar 'sys.boot_completed=1' (timeout 180s)"
  echo "[4/6] Compilar APK de desenvolvimento: 'flutter build apk --debug'"
  echo "[5/6] Instalar APK no emulador: '$ADB install -r build/app/outputs/flutter-apk/app-debug.apk'"
  echo "[6/6] Abrir app: '$ADB shell monkey -p io.github.danielwu05.chronos -c android.intent.category.LAUNCHER 1'"
  echo "Resumo: Exibir AVD, versão do APK e comando para monitorar logs via adb logcat"
  exit 0
fi

if [ ! -x "$EMULATOR" ]; then
  echo "ERRO: Executável do emulador não encontrado em $EMULATOR." >&2
  exit 1
fi

if [ ! -x "$ADB" ]; then
  echo "ERRO: Executável adb não encontrado em $ADB." >&2
  exit 1
fi

mkdir -p build/test-envs

RUNNING_EMULATOR=$("$ADB" devices 2>/dev/null | grep -E '^emulator-[0-9]+' || true)

if [ -n "$RUNNING_EMULATOR" ]; then
  echo "Emulador já em execução detectado via adb."
else
  echo "Iniciando emulador Android '$AVD' em background (setsid)..."
  setsid "$EMULATOR" -avd "$AVD" > build/test-envs/emulator.log 2>&1 &
fi

echo "Aguardando dispositivo via adb wait-for-device..."
"$ADB" wait-for-device

echo "Aguardando conclusão do boot do Android (sys.boot_completed=1, timeout 180s)..."
START_TIME=$(date +%s)
TIMEOUT=180
BOOT_DONE=0

while [ $(($(date +%s) - START_TIME)) -lt $TIMEOUT ]; do
  BOOT_VAL=$("$ADB" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r\n')
  if [ "$BOOT_VAL" = "1" ]; then
    BOOT_DONE=1
    break
  fi
  sleep 2
done

if [ "$BOOT_DONE" -ne 1 ]; then
  echo "ERRO: Timeout de 180s aguardando 'sys.boot_completed=1' no emulador '$AVD'." >&2
  echo "Verifique o log em build/test-envs/emulator.log" >&2
  exit 1
fi

echo "Emulador pronto!"

echo "Compilando APK debug..."
python3 scripts/gen-changelog.py >/dev/null || true  # CHANGELOG-TAB
flutter build apk --debug

APK_PATH="build/app/outputs/flutter-apk/app-debug.apk"
if [ ! -f "$APK_PATH" ]; then
  echo "ERRO: Arquivo APK não encontrado em $APK_PATH após flutter build apk --debug." >&2
  exit 1
fi

echo "Instalando APK no emulador..."
"$ADB" install -r "$APK_PATH"

echo "Abrindo aplicativo Chronos..."
"$ADB" shell monkey -p io.github.danielwu05.chronos -c android.intent.category.LAUNCHER 1

VERSION=$(sed -n 's/^version:[[:space:]]*//p' pubspec.yaml | head -n 1)

echo ""
echo "=========================================================="
echo "Chronos Android iniciado com sucesso!"
echo "AVD: $AVD"
echo "Versão do APK: ${VERSION:-desconhecida}"
echo "Para acompanhar os logs:"
echo "  adb logcat --pid=\$(adb shell pidof -s io.github.danielwu05.chronos)"
echo "=========================================================="
