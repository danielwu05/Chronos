#!/usr/bin/env bash
# Exporta apenas os arquivos rastreados do HEAD de um repositório git para um diretório destino.
# Uso: export-head.sh [--require-clean] <repo> <destino>
set -euo pipefail

REQUIRE_CLEAN=0
POSITIONAL=()

for arg in "$@"; do
  case "$arg" in
    --require-clean)
      REQUIRE_CLEAN=1
      ;;
    -*)
      echo "Erro: opção desconhecida '$arg'. Uso: $0 [--require-clean] <repo> <destino>" >&2
      exit 2
      ;;
    *)
      POSITIONAL+=("$arg")
      ;;
  esac
done

if [ "${#POSITIONAL[@]}" -ne 2 ]; then
  echo "Erro: uso: $0 [--require-clean] <repo> <destino>" >&2
  exit 2
fi

REPO="${POSITIONAL[0]}"
DEST="${POSITIONAL[1]}"

if [ ! -d "$REPO" ]; then
  echo "Erro: diretório de repositório não encontrado: $REPO" >&2
  exit 1
fi

if ! git -C "$REPO" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  echo "Erro: $REPO não é um repositório git válido." >&2
  exit 1
fi

if ! HEAD_SHA="$(git -C "$REPO" rev-parse --short HEAD 2>/dev/null)"; then
  echo "Erro: repositório sem commits (HEAD inexistente) em $REPO." >&2
  exit 1
fi

PORCELAIN="$(git -C "$REPO" status --porcelain)"
if [ -n "$PORCELAIN" ]; then
  if [ "$REQUIRE_CLEAN" -eq 1 ]; then
    echo "Erro: árvore de trabalho suja em $REPO e --require-clean foi informado." >&2
    exit 1
  fi
  echo "AVISO: árvore de trabalho suja; testado: HEAD $HEAD_SHA; mudanças locais NÃO testadas." >&2
fi

mkdir -p "$DEST"
git -C "$REPO" archive --format=tar HEAD | tar -C "$DEST" -xf -
