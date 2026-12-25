#!/usr/bin/env bash
# Instala o Chronos Guard em paths protegidos pelo root (/usr/local, /etc).
# Deve ser executado uma única vez com privilégio administrativo (pkexec ou sudo).

set -euo pipefail

DESTDIR="${DESTDIR:-${CHRONOS_GUARD_ROOT:-}}"
if [ -z "$DESTDIR" ]; then
  [ "$(id -u)" -eq 0 ] || { echo "install-guard: execute como root (sudo ou pkexec)." >&2; exit 1; }
fi

if [ "$(id -u)" -eq 0 ]; then
  OWN_ARGS=(-o root -g root)
else
  OWN_ARGS=()
fi

SCRIPT_DIR="${2:-$(cd "$(dirname "$0")" && pwd)}"
TARGET_USER="${1:-${SUDO_USER:-${PKEXEC_UID:+$(id -nu "$PKEXEC_UID")}}}"
[ -n "${TARGET_USER:-}" ] || TARGET_USER="$(logname 2>/dev/null || echo dwu)"
TARGET_HOME="${CHRONOS_TARGET_HOME:-$(getent passwd "$TARGET_USER" 2>/dev/null | cut -d: -f6 || true)}"
[ -n "${TARGET_HOME:-}" ] || TARGET_HOME="${HOME:-/tmp}"

export CHRONOS_GUARD_ROOT="$DESTDIR"
export CHRONOS_TARGET_HOME="$TARGET_HOME"
# shellcheck source=system/guard/chronos-guard
CHRONOS_GUARD_LIB_ONLY=1 . "$SCRIPT_DIR/chronos-guard"
load_conf 2>/dev/null || true
[ -n "${TARGET_USER:-}" ] || TARGET_USER="${1:-}"
[ -n "${DB_PATH:-}" ] || DB_PATH="$TARGET_HOME/Documents/chronos.db"

BUNDLE_TARBALL="${CHRONOS_BUNDLE_TARBALL:-}"
BUNDLE_SRC="${3:-${CHRONOS_BUNDLE_DIR:-}}"
if [ -n "$BUNDLE_SRC" ] && [ -f "$BUNDLE_SRC" ]; then
  BUNDLE_TARBALL="$BUNDLE_SRC"
  BUNDLE_SRC=""
fi
if [ -z "$BUNDLE_TARBALL" ] && [ -f "$SCRIPT_DIR/bundle.tar.gz" ]; then
  BUNDLE_TARBALL="$SCRIPT_DIR/bundle.tar.gz"
fi

VERIFIED_APP_VERSION=""
if guard_anti_cheat_active; then
  if [ -z "$BUNDLE_TARBALL" ]; then
    echo "install-guard: Anti-Burla ativo — instalação/reinstalação do bundle exige tarball com assinatura Ed25519 válida." >&2
    exit 1
  fi
  install_bundle_from_tarball "$BUNDLE_TARBALL"
elif [ -n "$BUNDLE_TARBALL" ]; then
  install_bundle_from_tarball "$BUNDLE_TARBALL"
else
  if [ -z "$BUNDLE_SRC" ] && [ -d "$SCRIPT_DIR/bundle" ]; then
    BUNDLE_SRC="$SCRIPT_DIR/bundle"
  fi
  if [ -z "$BUNDLE_SRC" ] && [ -f "$SCRIPT_DIR/bundle.path" ]; then
    BUNDLE_SRC="$(head -n 1 "$SCRIPT_DIR/bundle.path" | tr -d '\r\n')"
  fi
  if [ -z "$BUNDLE_SRC" ] && [ -d "$TARGET_HOME/.local/share/chronos/app/current" ]; then
    BUNDLE_SRC="$TARGET_HOME/.local/share/chronos/app/current"
  fi
  if [ -z "$BUNDLE_SRC" ] && [ -d "${DESTDIR}/usr/local/lib/chronos/bundle" ]; then
    BUNDLE_SRC="${DESTDIR}/usr/local/lib/chronos/bundle"
  fi
  if [ -z "$BUNDLE_SRC" ] || [ ! -f "$BUNDLE_SRC/chronos_app" ] || [ ! -f "$BUNDLE_SRC/chronos_proxy" ] || [ ! -d "$BUNDLE_SRC/lib" ] || [ ! -d "$BUNDLE_SRC/data" ]; then
    echo "install-guard: bundle inválido ou ausente (esperado chronos_app, chronos_proxy, lib/, data/): ${BUNDLE_SRC:-<vazio>}" >&2
    exit 1
  fi
  _dir_ver=""
  if [ -f "$SCRIPT_DIR/guard.conf" ]; then
    _dir_ver="$(sed -n 's/^APP_VERSION="\?\([^"]*\)"\?$/\1/p' "$SCRIPT_DIR/guard.conf" | tail -1)"
    [ -n "$_dir_ver" ] || _dir_ver="$(sed -n 's/^VERSION="\?\([^"]*\)"\?$/\1/p' "$SCRIPT_DIR/guard.conf" | tail -1)"
  fi
  install_bundle_atomically_from_dir "$BUNDLE_SRC" "$_dir_ver"
fi

# 1. Instala binário do guard (somente root pode modificar) e link no PATH
install -d -m 0755 "${OWN_ARGS[@]}" "${DESTDIR}/usr/local/lib/chronos" "${DESTDIR}/usr/local/bin"
install -m 0755 "${OWN_ARGS[@]}" "$SCRIPT_DIR/chronos-guard" "${DESTDIR}/usr/local/lib/chronos/chronos-guard"
ln -sf /usr/local/lib/chronos/chronos-guard "${DESTDIR}/usr/local/bin/chronos-guard"

# Root vault of the layered anti-cheat (state copy, daemon watchdog, trusted clock).
if [ -f "$SCRIPT_DIR/chronos_vault" ]; then
  install -m 0755 "${OWN_ARGS[@]}" "$SCRIPT_DIR/chronos_vault" "${DESTDIR}/usr/local/lib/chronos/chronos_vault"
  install -d -m 0755 "${OWN_ARGS[@]}" "${DESTDIR}/var/lib/chronos" "${DESTDIR}/var/lib/chronos/vault"
  install -d -m 0700 "${OWN_ARGS[@]}" "${DESTDIR}/var/lib/chronos/cloud"
  install -d -m 0755 "${OWN_ARGS[@]}" "${DESTDIR}/run/chronos"
fi

# 2. Instala pacotes CRX3 / XPI, config, Root CA público e PAC no store protegido
install -d -m 0755 "${OWN_ARGS[@]}" "${DESTDIR}/usr/local/share/chronos"
install -m 0644 "${OWN_ARGS[@]}" "$SCRIPT_DIR/chronos.crx"  "${DESTDIR}/usr/local/share/chronos/chronos.crx"
install -m 0644 "${OWN_ARGS[@]}" "$SCRIPT_DIR/guard.conf"   "${DESTDIR}/usr/local/share/chronos/guard.conf"
if [ -n "${VERIFIED_APP_VERSION:-}" ]; then
  set_conf_app_version "$VERIFIED_APP_VERSION"
fi
if [ -f "$SCRIPT_DIR/chronos.xpi" ]; then
  install -m 0644 "${OWN_ARGS[@]}" "$SCRIPT_DIR/chronos.xpi" "${DESTDIR}/usr/local/share/chronos/chronos.xpi"
fi
if [ -f "$SCRIPT_DIR/chronos-proxy-ca.crt" ]; then
  install -m 0644 "${OWN_ARGS[@]}" "$SCRIPT_DIR/chronos-proxy-ca.crt" "${DESTDIR}/usr/local/share/chronos/chronos-proxy-ca.crt"
fi
if [ -f "$SCRIPT_DIR/proxy.pac" ]; then
  install -m 0644 "${OWN_ARGS[@]}" "$SCRIPT_DIR/proxy.pac" "${DESTDIR}/usr/local/share/chronos/proxy.pac"
fi

# 3. Ação polkit (padrão: exige senha administrativa)
install -d -m 0755 "${DESTDIR}/usr/share/polkit-1/actions"
cat > "${DESTDIR}/usr/share/polkit-1/actions/org.chronos.guard.policy" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE policyconfig PUBLIC
 "-//freedesktop//DTD PolicyKit Policy Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/PolicyKit/1/policyconfig.dtd">
<policyconfig>
  <vendor>Chronos</vendor>
  <action id="org.chronos.guard.run">
    <description>Chronos Guard Browser Policy Manager</description>
    <message>Autenticação necessária para alterar a proteção dos navegadores</message>
    <defaults>
      <allow_any>auth_admin</allow_any>
      <allow_inactive>auth_admin</allow_inactive>
      <allow_active>auth_admin_keep</allow_active>
    </defaults>
    <annotate key="org.freedesktop.policykit.exec.path">/usr/local/lib/chronos/chronos-guard</annotate>
  </action>
</policyconfig>
EOF
chmod 0644 "${DESTDIR}/usr/share/polkit-1/actions/org.chronos.guard.policy"

cat > "${DESTDIR}/usr/share/polkit-1/actions/org.chronos.vault.policy" <<'VAULTPOLICY'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE policyconfig PUBLIC
 "-//freedesktop//DTD PolicyKit Policy Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/PolicyKit/1/policyconfig.dtd">
<policyconfig>
  <vendor>Chronos</vendor>
  <action id="org.chronos.vault.run">
    <description>Chronos anti-cheat vault</description>
    <message>Autenticação necessária para alterar o cofre do Chronos</message>
    <defaults>
      <allow_any>auth_admin</allow_any>
      <allow_inactive>auth_admin</allow_inactive>
      <allow_active>auth_admin</allow_active>
    </defaults>
    <annotate key="org.freedesktop.policykit.exec.path">/usr/local/lib/chronos/chronos_vault</annotate>
  </action>
</policyconfig>
VAULTPOLICY
chmod 0644 "${DESTDIR}/usr/share/polkit-1/actions/org.chronos.vault.policy"

# 4. Regra polkit: libera SEM senha apenas subcomandos que reforçam/atualizam proteção.
install -d -m 0755 "${DESTDIR}/etc/polkit-1/rules.d"
ESCAPED_HOME="${TARGET_HOME//\//\\/}"
cat > "${DESTDIR}/etc/polkit-1/rules.d/49-chronos-guard.rules" <<EOF
polkit.addRule(function(action, subject) {
  if (action.id === "org.chronos.guard.run" && subject.user === "$TARGET_USER") {
    var cmd = action.lookup("command_line") || "";
    if (cmd === "/usr/local/lib/chronos/chronos-guard apply" ||
        cmd === "/usr/local/lib/chronos/chronos-guard apply --quiet" ||
        /^\/usr\/local\/lib\/chronos\/chronos-guard update-app ${ESCAPED_HOME}\/\.local\/share\/chronos\/app\/\.download\/chronos-linux-x64-[0-9A-Za-z.+-]+\.tar\.gz$/.test(cmd) ||
        /^\/usr\/local\/lib\/chronos\/chronos-guard update-crx ${ESCAPED_HOME}\/\.local\/share\/chronos\/guard\/build\/chronos\.crx [0-9.]+$/.test(cmd) ||
        cmd === "/usr/local/lib/chronos/chronos-guard update-ca ${TARGET_HOME}/.local/share/chronos/ca/chronos-proxy-ca.crt ${TARGET_HOME}/.local/share/chronos/proxy.pac" ||
        /^\/usr\/local\/lib\/chronos\/chronos-guard set-dns (adguard|cloudflare|opendns) 1$/.test(cmd) ||
        cmd === "/usr/local/lib/chronos/chronos-guard set-incognito 1" ||
        cmd === "/usr/local/lib/chronos/chronos-guard set-guest 1") {
      return polkit.Result.YES;
    }
  }
  // Vault unlock checks the challenge text itself (sent on stdin); unlock-guardian (PGJ-2) checks the guardian password.
  if (action.id === "org.chronos.vault.run" && subject.user === "$TARGET_USER") {
    var vcmd = action.lookup("command_line") || "";
    if (/^\/usr\/local\/lib\/chronos\/chronos_vault (unlock|unlock-guardian) --user $TARGET_USER --db ${ESCAPED_HOME}\/[^ ]+\.db$/.test(vcmd)) {
      return polkit.Result.YES;
    }
  }
});
EOF
chmod 0644 "${DESTDIR}/etc/polkit-1/rules.d/49-chronos-guard.rules"

# 5. Serviço systemd que restaura políticas continuamente
install -d -m 0755 "${DESTDIR}/etc/systemd/system"
cat > "${DESTDIR}/etc/systemd/system/chronos-guard.service" <<'EOF'
[Unit]
Description=Chronos Browser Extension & Focus Policy Guard
After=local-fs.target

[Service]
Type=simple
ExecStartPre=/usr/local/lib/chronos/chronos-guard apply --quiet
ExecStart=/usr/local/lib/chronos/chronos-guard watch
Restart=always
RestartSec=3

[Install]
WantedBy=multi-user.target
EOF
chmod 0644 "${DESTDIR}/etc/systemd/system/chronos-guard.service"

if [ -z "$DESTDIR" ]; then
  systemctl daemon-reload
  systemctl enable --now chronos-guard.service
  systemctl restart chronos-guard.service
  /usr/local/lib/chronos/chronos-guard apply
fi

echo "Chronos Guard instalado e ativo para Chrome, Chromium, Brave, Edge, Vivaldi, Opera e Firefox!"
