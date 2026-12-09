#!/bin/bash
# SessionStart: prepara a VM das sessões cloud do Claude Code (Rust stable, alvo windows-gnu, mingw, dependências).
# Localmente (Windows/Mac/Linux do Renan) não faz nada: só roda com CLAUDE_CODE_REMOTE=true.
set -uo pipefail
[ "${CLAUDE_CODE_REMOTE:-}" = "true" ] || exit 0

cd "${CLAUDE_PROJECT_DIR:-$(dirname "$0")/../..}"
LOG="${CLOUD_SETUP_LOG:-/tmp/cloud-setup.log}"   # (CLOUD_SETUP_LOG só nos testes locais)
DONE="${LOG%.log}.done"
rm -f "$DONE"
if bash scripts/cloud-setup.sh >> "$LOG" 2>&1; then
  touch "$DONE"
  grep '^\[cloud-setup\]' "$LOG" | tail -1
else
  # Não bloqueia a sessão: o resumo entra no contexto para a sessão relatar e corrigir.
  echo "[cloud-setup] FALHOU (exit $?). Últimas linhas de $LOG:"
  grep -v -i 'authtoken' "$LOG" | tail -15
fi
exit 0
