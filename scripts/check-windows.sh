#!/usr/bin/env bash
# Confere, numa máquina Linux (sessão cloud do Claude Code), que o workspace e os testes compilam para Windows, antes do push:
# um erro de compilação pego aqui custa ~35 s (com cache) em vez de uma volta inteira do CI (~8 min no runner Windows).
#
#   scripts/check-windows.sh            # cargo check --tests do workspace inteiro
#   scripts/check-windows.sh -p rf-app  # argumentos a mais vão para o cargo
#
# Usa o alvo x86_64-pc-windows-gnu (mingw), não o msvc do CI: o C do `ring` precisa dos cabeçalhos do Windows, e os da Microsoft
# não estão no Linux. O código Rust é o mesmo nos dois alvos (nada aqui depende de target_env), então os erros de Rust são os mesmos.
# Não gera executável nem roda teste: isso continua no CI. A 1ª vez instala o mingw e o alvo (~1 min) e compila tudo (~3 min).
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
if ! command -v x86_64-w64-mingw32-gcc >/dev/null; then
  echo "instalando o mingw (gcc-mingw-w64-x86-64)..."
  (apt-get install -y -q gcc-mingw-w64-x86-64 || { apt-get update -q && apt-get install -y -q gcc-mingw-w64-x86-64; }) >/dev/null
fi
# (o rustc da VM pode ser mais velho que o do CI e que o pedido por alguma dependência: instala ou atualiza o stable;
# sem o `install` incondicional, um stable velho já instalado ficava como estava e o cargo recusava a dependência)
rustup toolchain install stable --profile minimal --no-self-update >/dev/null 2>&1 || echo "aviso: não deu para atualizar o stable; seguindo com o instalado" >&2
rustup target list --installed --toolchain stable | grep -q x86_64-pc-windows-gnu || rustup target add --toolchain stable x86_64-pc-windows-gnu >/dev/null
exec cargo +stable check --tests --workspace --locked --target x86_64-pc-windows-gnu --message-format short "$@"
