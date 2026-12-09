#!/bin/bash
# SessionStart: prepara a VM das sessões cloud do Claude Code (Rust stable, alvo windows-gnu, mingw, dependências).
# Localmente (Windows/Mac/Linux do Renan) não faz nada: só roda com CLAUDE_CODE_REMOTE=true.
set -uo pipefail
[ "${CLAUDE_CODE_REMOTE:-}" = "true" ] || exit 0

cd "${CLAUDE_PROJECT_DIR:-$(dirname "$0")/../..}"
LOG=/tmp/cloud-setup.log
rm -f /tmp/cloud-setup.done
if bash scripts/cloud-setup.sh >> "$LOG" 2>&1; then
  touch /tmp/cloud-setup.done
  grep '^\[cloud-setup\]' "$LOG" | tail -1
else
  # Não bloqueia a sessão: o resumo entra no contexto para a sessão relatar e corrigir.
  echo "[cloud-setup] FALHOU (exit $?). Últimas linhas de $LOG:"
  grep -v -i 'authtoken' "$LOG" | tail -15
fi
exit 0
