#!/usr/bin/env bash
# VM Linux do RELEASE (Ubuntu 24.04 + GNOME, usuário `tester`). Decisão do usuário 12/12: o release Linux é testado
# aqui, nunca no PC do usuário. Compila como a CI (release.yml) DENTRO da VM e instala como o install.sh.
#   bash scripts/vm-linux-run.sh ip|ssh <cmd>|setup|build|install|launch|stop|status|shot <arquivo.png>
# Só o Claude compila (setup/build/install). Testadores usam ip/ssh/launch/stop/status/shot.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DOM=chronos-linux
FLUTTER_VERSION="$(grep -o 'FLUTTER_VERSION: "[^"]*"' "$ROOT/.github/workflows/release.yml" | cut -d'"' -f2 | head -1)"
V="virsh -c qemu:///system"

ip_of() { $V domifaddr "$DOM" --source agent 2>/dev/null | awk '/ipv4/ && $4 !~ /^127\./{split($4,a,"/");print a[1]}' | head -1; return; $V domifaddr "$DOM" 2>/dev/null | awk '/ipv4/{split($4,a,"/");print a[1]}' | head -1; }
start_vm() { [ "$($V domstate "$DOM")" = running ] || $V start "$DOM" >/dev/null; for _ in $(seq 60); do [ -n "$(ip_of)" ] && return; sleep 2; done; echo "sem IP" >&2; exit 1; }
S() { ssh -o BatchMode=yes -o StrictHostKeyChecking=accept-new -o ConnectTimeout=8 "tester@$(ip_of)" "$@"; }
# Ambiente da sessão gráfica (GNOME Wayland do autologin).
SESS='export XDG_RUNTIME_DIR=/run/user/$(id -u) WAYLAND_DISPLAY=wayland-0 DISPLAY=:0 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus;'
APP='$HOME/.local/share/chronos/app'

case "${1:-}" in
  ip) start_vm; ip_of ;;
  ssh) start_vm; shift; S "$SESS $*" ;;
  setup)
    start_vm
    S "set -e; command -v cargo >/dev/null || (curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal >/dev/null);
       sudo apt-get install -y libssl-dev jq libxkbcommon-dev >/dev/null;
       if [ ! -x \$HOME/flutter/bin/flutter ]; then curl -sSfL https://storage.googleapis.com/flutter_infra_release/releases/stable/linux/flutter_linux_${FLUTTER_VERSION}-stable.tar.xz | tar -xJ -C \$HOME; fi;
       \$HOME/flutter/bin/flutter --disable-analytics >/dev/null 2>&1 || true; \$HOME/flutter/bin/flutter --version | head -1; \$HOME/.cargo/bin/cargo --version" ;;
  build)
    start_vm
    VERSION0="$(grep '^version:' "$ROOT/pubspec.yaml" | awk '{print $2}' | cut -d+ -f1)"
    python3 "$ROOT/scripts/gen-changelog.py" --repo "$ROOT" --out "$ROOT/assets/changelog.json" --current "$VERSION0" >/dev/null || true  # CHANGELOG-TAB
    rsync -a --delete --exclude build/ --exclude .dart_tool/ --exclude rust/target/ --exclude .git/ --exclude android/.gradle/ \
      "$ROOT/" "tester@$(ip_of):chronos/"
    VERSION="${VERSION:-$VERSION0}"   # VERSION=1.3.1-rc.1 bash … build: finge uma versão antiga (teste da atualização)
    S "set -e; export CHRONOS_VERSION=$VERSION PATH=\$HOME/flutter/bin:\$HOME/.cargo/bin:\$PATH; cd chronos;
       (cd rust && cargo build --release --bin chronos_proxy --bin chronos_vault 2>&1 | tail -2);
       flutter pub get >/dev/null; flutter build linux --release --no-tree-shake-icons --build-name ${VERSION%%[-+]*} --dart-define=CHRONOS_VERSION=$VERSION 2>&1 | tail -3;
       test -x build/linux/x64/release/bundle/chronos_app; mkdir -p dist; tar -czf dist/chronos-linux-x64-$VERSION.tar.gz -C build/linux/x64/release/bundle .; ls -la dist" ;;
  install)
    # Mesmos passos do scripts/install.sh, mas com o pacote local (a chave de assinatura só existe na CI).
    start_vm
    S "set -e; cd chronos; A=\$(ls -t dist/chronos-linux-x64-*.tar.gz | head -1); VER=\$(basename \$A .tar.gz | sed 's/chronos-linux-x64-//');
       R=$APP; D=\$R/versions/\$VER; rm -rf \$D.tmp; mkdir -p \$D.tmp; tar -xzf \$A -C \$D.tmp; rm -rf \$D; mv \$D.tmp \$D;
       ln -sfn versions/\$VER \$R/current.new; mv -Tf \$R/current.new \$R/current;
       mkdir -p ~/.local/share/applications; printf '[Desktop Entry]\nType=Application\nName=Chronos\nExec=%s/current/chronos_app\nIcon=preferences-system-time\nTerminal=false\nCategories=Utility;\nStartupNotify=true\nStartupWMClass=com.example.chronos_app\n' \$R > ~/.local/share/applications/chronos.desktop;
       echo instalado \$VER; ldd \$R/current/chronos_app | grep 'not found' || echo libs-ok" ;;
  launch) start_vm; S "$SESS systemd-run --user --collect --unit=chronos-qa-app $APP/current/chronos_app >/dev/null 2>&1 || true; sleep 4; pgrep -a chronos_app | head -2" ;;
  stop) S "$SESS systemctl --user stop chronos-qa-app 2>/dev/null; pkill -x chronos_app || true; echo parado" ;;
  status) start_vm; S "pgrep -a 'chronos_(app|proxy|vault)' || echo nenhum; curl -s -m 3 http://127.0.0.1:4545/api/status | head -c 300; echo" ;;
  shot) out="${2:-$ROOT/build/qa/vm-linux.png}"; mkdir -p "$(dirname "$out")"; $V screenshot "$DOM" /tmp/chronos-linux.ppm >/dev/null && magick /tmp/chronos-linux.ppm "$out" && echo "$out" ;;
  *) sed -n 2,5p "$0"; exit 1 ;;
esac
