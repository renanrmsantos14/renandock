---
name: verificar-ambiente-cloud
description: "Verifica o preparo do RenanDock para sessões cloud do Claude Code (Rust stable, alvo windows-gnu, mingw, dependências, hook SessionStart). Use após mudar scripts/cloud-setup.sh, scripts/check-windows.sh, .claude/hooks/session-start.sh, .claude/settings.json, Cargo.lock, a toolchain do CI (.github/workflows/ci.yml) ou a seção 'Ambiente cloud' do CLAUDE.md, ou quando pedirem para testar o ambiente cloud."
---

# Verificar ambiente cloud

## Cobre
- Código: `scripts/cloud-setup.sh`, `scripts/check-windows.sh`, `.claude/hooks/session-start.sh`, `.claude/settings.json`, `Cargo.lock`, `.cargo/config.toml`, `.gitignore` (regras de `.claude/`), seção "Ambiente cloud" do `CLAUDE.md`.
- Ambiente: o "Padrão" de claude.ai/code, sem variável nem segredo (as dependências git são públicas).

## Preparar ambiente (Linux local, sem Docker)
- `free -m`: abaixo de ~4 GB disponíveis, pare. O teste baixa ~1 GB (toolchain e crates) e não compila o workspace.
- Pastas descartáveis com sufixo do projeto: `/tmp/cloud-renandock-home` (HOME), `/tmp/cloud-renandock-repo` (cópia do repo: `git ls-files -z | tar --null -T - -cf - | tar -xf - -C <pasta>`, depois `git init`; arquivo novo: `git add -N` antes).
- Rode sempre com `HOME` descartável, `PATH=/usr/local/bin:/usr/bin:/bin` (sem o cargo da máquina) e sem `CARGO_HOME`/`RUSTUP_HOME`.
- Sem root, o mingw não instala: para o caminho feliz, ponha na frente do PATH um shim `x86_64-w64-mingw32-gcc` (script que só imprime a versão). O apt real só se prova na VM.

## Roteiro
1. Sem mingw e sem root: `bash scripts/cloud-setup.sh` → exit 1 com `ERRO: falta o mingw`, depois de instalar rustup, stable e o alvo `x86_64-pc-windows-gnu`.
2. Com o shim: `CLAUDE_ENV_FILE=/tmp/cloud-renandock-env bash scripts/cloud-setup.sh` → exit 0, última linha `[cloud-setup] Pronto.`, arquivo de ambiente com uma linha `export PATH="…/.cargo/bin:$PATH"`.
3. Segunda execução → exit 0, arquivo de ambiente continua com uma linha só.
4. Hook, `CLAUDE_PROJECT_DIR=<repo> CLOUD_SETUP_LOG=/tmp/cloud-renandock-hook.log bash .claude/hooks/session-start.sh`:
   - sem `CLAUDE_CODE_REMOTE`: exit 0, sem saída;
   - com `CLAUDE_CODE_REMOTE=true`: exit 0, última linha `[cloud-setup] Pronto.`, cria `/tmp/cloud-renandock-hook.done`;
   - com falha forçada (PATH sem o shim): exit 0 e `[cloud-setup] FALHOU`, sem token.
5. `grep -ci token` nos logs → 0.
6. Prova leve do Rust no alvo (opcional, com o shim, só crates sem C): `cargo +stable check --locked --target x86_64-pc-windows-gnu -p rf-core`.
7. `.claude/settings.json` é JSON válido e `git check-ignore .claude/settings.json .claude/hooks/session-start.sh .claude/skills/verificar-index.md` não imprime nada.

## Casos de borda
- Crates que só compilam no Windows (GPUI, `windows`): `cargo test` e `cargo run` não funcionam na VM; só `cargo check --tests` para `x86_64-pc-windows-gnu` (`scripts/check-windows.sh`).
- `cargo metadata` completo pede as crates só de Linux, que o `cargo fetch --target` não baixa: o setup usa `--no-deps`.
- Rede da VM bloqueia CDNs (Playwright, por exemplo); o setup só usa `sh.rustup.rs`, `static.rust-lang.org`, crates.io, GitHub e o apt da imagem.
- Stable velho na imagem: o setup sempre roda `rustup toolchain install stable`. `Cargo.lock` v4 exige cargo ≥ 1.78.

## Evidência obrigatória
- Saída (exit e últimas linhas) dos passos 1 a 4, sem segredo.

## Limites
- Compilar de verdade na VM cloud (`scripts/check-windows.sh` completo, ~3 min na primeira vez) só se prova numa sessão cloud nova depois do merge na `main`: confira `/tmp/cloud-setup.done` e `/tmp/cloud-setup.log` terminando em `[cloud-setup] Pronto.`.
- O apt real (`gcc-mingw-w64-x86-64`) e a rede da VM não são testáveis localmente.
