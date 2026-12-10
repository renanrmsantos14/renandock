#!/usr/bin/env bash
# Prepara a VM das sessões cloud do Claude Code para o RenanDock (Rust). Quem chama é o hook SessionStart
# (.claude/hooks/session-start.sh), só quando CLAUDE_CODE_REMOTE=true. Idempotente; não usa nem imprime segredo.
#
# O app é só Windows (GPUI, windows-rs): na VM Linux nada executa e nada vira .exe. O que a VM faz é o que o
# scripts/check-windows.sh já faz: `cargo check --tests` do workspace para x86_64-pc-windows-gnu (mingw). Este
# script deixa pronto o que ele pede: Rust stable, o alvo, o mingw e as dependências baixadas (cargo fetch).
# Testes, build de release e instalador continuam no GitHub Actions (runner Windows).
set -euo pipefail
log() { printf '\n[cloud-setup] %s\n' "$*"; }
TARGET=x86_64-pc-windows-gnu

cd "$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
[ -f Cargo.lock ] || { echo "[cloud-setup] ERRO: Cargo.lock não encontrado em $PWD." >&2; exit 1; }

# ---------- Rust ----------
# shellcheck disable=SC1091
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
if ! command -v rustup >/dev/null; then
  log "Instalando rustup (perfil minimal)"
  curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable --no-modify-path >/dev/null
  # shellcheck disable=SC1091
  . "$HOME/.cargo/env"
fi
# O stable da imagem pode ser mais velho que o do CI e que o pedido por alguma dependência: instala ou atualiza.
rustup toolchain install stable --profile minimal --no-self-update >/dev/null 2>&1 \
  || log "AVISO: não deu para atualizar o stable; seguindo com o instalado"
rustup target list --installed --toolchain stable | grep -qx "$TARGET" \
  || rustup target add --toolchain stable "$TARGET" >/dev/null
log "$(cargo +stable --version) com o alvo $TARGET"

# O shell da sessão não lê ~/.bashrc: o PATH do cargo vai pelo arquivo de ambiente da sessão (sem duplicar).
if [ -n "${CLAUDE_ENV_FILE:-}" ]; then
  LINE="export PATH=\"$HOME/.cargo/bin:\$PATH\""
  grep -qxF "$LINE" "$CLAUDE_ENV_FILE" 2>/dev/null || echo "$LINE" >> "$CLAUDE_ENV_FILE"
fi

# ---------- mingw (o C do `ring` e das outras dependências) ----------
if ! command -v x86_64-w64-mingw32-gcc >/dev/null; then
  SUDO=""
  if [ "$(id -u)" -ne 0 ]; then
    command -v sudo >/dev/null && sudo -n true 2>/dev/null \
      || { echo "[cloud-setup] ERRO: falta o mingw (gcc-mingw-w64-x86-64) e não há root nem sudo sem senha para instalar." >&2; exit 1; }
    SUDO="sudo -n"
  fi
  log "Instalando gcc-mingw-w64-x86-64"
  $SUDO apt-get install -y -q gcc-mingw-w64-x86-64 >/dev/null 2>&1 \
    || { $SUDO apt-get update -q >/dev/null && $SUDO apt-get install -y -q gcc-mingw-w64-x86-64 >/dev/null; } \
    || { echo "[cloud-setup] ERRO: apt não instalou gcc-mingw-w64-x86-64." >&2; exit 1; }
fi

# ---------- Dependências ----------
# Baixa crates e dependências git (gpui-pre-windows, filmcraft) para o check não gastar a sessão com download.
log "Baixando dependências (cargo fetch --locked)"
cargo +stable fetch --locked --target "$TARGET" >/dev/null

# ---------- Checagem rápida (não compila nada) ----------
# (--no-deps: o resolve completo pediria também as crates só de Linux, que o fetch por alvo não baixa)
cargo +stable metadata --locked --no-deps --format-version 1 >/dev/null
x86_64-w64-mingw32-gcc --version >/dev/null
log "Pronto."
