# RenanDock

Dock para Windows em Rust (GPUI), empacotado com Velopack. Workspace em `Cargo.toml` (crates em `crates/`, ferramentas em `tools/`); CI em `.github/workflows/` (runner Windows). Verificação por área: `.claude/skills/verificar-index.md`.

## Ambiente cloud

Sessões cloud do Claude Code usam o ambiente "Padrão" de claude.ai/code, sem variável nem segredo. O preparo é do repositório: o hook `.claude/hooks/session-start.sh` roda `scripts/cloud-setup.sh` só com `CLAUDE_CODE_REMOTE=true`, grava em `/tmp/cloud-setup.log` e cria `/tmp/cloud-setup.done` no fim. Se o contexto trouxer `[cloud-setup] FALHOU`, leia o log e corrija antes de seguir.

O setup instala Rust stable (rustup, perfil minimal), o alvo `x86_64-pc-windows-gnu`, o mingw (`gcc-mingw-w64-x86-64`) e baixa as dependências (`cargo fetch --locked`).

Roda na VM: `scripts/check-windows.sh` (`cargo check --tests --workspace --locked` para `x86_64-pc-windows-gnu`, só confere que compila; sem executável e sem executar teste; `-p <crate>` limita a uma crate).

Não roda na VM (Linux, sem Windows nem login):
- `cargo test`, `cargo run` e qualquer coisa que execute o app: o código é só Windows (GPUI, crate `windows`); os testes rodam no GitHub Actions (job `test` do `ci.yml`).
- Janela do dock, bandeja, notificações, área de trabalho, instalador, atualização automática e tudo que pede Windows ou sessão de usuário: prova só no notebook Windows ou na prova de UI do CI (`ui-proof.yml`).
- Alvo `msvc` e ARM64 (`check-arm64` do CI): a VM usa `windows-gnu`, porque os cabeçalhos do Windows da Microsoft não existem no Linux; o código Rust é o mesmo, o C do `ring` não é conferido.
- Release, build otimizado e instalador (`release-build.yml`, `release.yml`).

Proibido na nuvem: release, publicação, assinatura (SignPath), `gh release`, envio ao VirusTotal, rótulo `build-release` e qualquer merge na `main` (o merge dispara o release automático). Só abra PR; o CI roda no GitHub.
