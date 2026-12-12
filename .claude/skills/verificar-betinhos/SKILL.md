---
name: verificar-betinhos
description: "Verifica os avisos do Sistema Betinhos no RenanDock: regra de seleção, login Microsoft (PKCE, token DPAPI), leitura só-GET do Dataverse, ciclo de 60 s, toast do grupo Betinhos, clique que abre o Sistema e a seção Configurações > Betinhos. Use após mudar crates/rf-app/src/betinhos/**, betinhos_page.rs ou register_app_id/join_mta em rf-win/src/toast_post.rs."
---
# Verificar avisos do Sistema Betinhos

## Cobre
- Código: `crates/rf-app/src/betinhos/{mod,regra,auth,dataverse,ciclo}.rs`, `crates/rf-app/src/betinhos_page.rs`, `crates/rf-win/src/toast_post.rs` (`register_app_id`, `unregister_app_id`, `join_mta`), `crates/rf-win/src/single_instance.rs` (`wait_to_own`).
- Quem roda o ciclo: o dono do mutex `Local\RenanDock.Betinhos.ciclo`, disputado pelo processo principal e pelo do dock (`ciclo::candidatar`). A página fala com ele por arquivos em `%APPDATA%\RenanDock\betinhos\` (`<env>.token`, `<env>.estado`, `situacao`).
- Spec: `docs/features/categoria-betinhos/spec.md` (cenários 1 a 7). Origem da regra: `apps/shell/src/app/notificacoesDesktop/dominio.ts` do Betinhos-Sistema (`develop`).

## Camada 1: regra pura (qualquer máquina)
- `rustc --edition 2024 --test crates/rf-app/src/betinhos/regra.rs -o <scratch>/regra && <scratch>/regra`. Esperado: `test result: ok` (31+ testes). O arquivo só usa `std`; se alguém acrescentar `crate::`, este passo quebra de propósito.
- Mudou `dominio.ts` no Sistema? Compare os títulos, tipos, folga (120 s), idade (15 min), máximo por ciclo (5) e limite de avisados (200) com as constantes de `regra.rs`.

## Camada 2: CI (Windows)
- `gh workflow run ci.yml --ref <branch>`: jobs `test` (todos os testes de `betinhos::*` e `betinhos_page`) e `check-arm64`.
- `ui-proof.yml` roda `tools/ui-proof/notificacoes.ps1`, que abre `--settings=betinhos`: o print mostra a seção sem login ("Desligado" e o botão "Entrar").

## Camada 3: notebook com login (só o Renan)
1. Configurações > Betinhos > DEV > Entrar → navegador abre o login da Microsoft; ao concluir, a página "Pronto, pode fechar esta aba" e a linha "Conectado · DEV".
2. Sistema fechado. Grave no DEV uma `appnotification` para o próprio usuário com título `SERVIÇO EMERGENCIAL` e corpo com `OS-<número>` (pelo Sistema ou por um flow de teste; esta skill não escreve no Dataverse). Em até ~60 s: toast com o nome "Betinhos", e o grupo "Betinhos" no sino.
3. Clique no toast → abre `…/WebResources/cr40f_SistemaBetinhos.html#/geral?q=OS-<número>`. Confira se cai na PWA ou numa aba (anote).
4. Feche e reabra o RenanDock → o mesmo aviso não volta. Um aviso com mais de 15 min também não aparece.
5. Abra o Sistema (aba em primeiro plano ou PWA) e gere outro aviso → o RenanDock não mostra nada; feche o Sistema → o aviso não reaparece. Com o Sistema numa aba de trás o aviso aparece (limite conhecido).
6. Desligue o Wi-Fi → "Sem rede · tentando de novo", sem crash; religue → "Conectado".
7. Revogue a sessão em myaccount.microsoft.com → "Login expirado" e um único toast "Betinhos: entre de novo", que não volta ao reiniciar.
8. Com o dock ligado e `run_in_background` desligado, feche a última janela do RenanDock e gere um aviso → ainda aparece (o processo do dock assume o ciclo; no log, `betinhos: ciclo seguindo`).
9. Sair → "Desligado"; somem `<env>.token`, `<env>.estado` e a chave `HKCU\Software\Classes\AppUserModelId\RenanDock.Betinhos`. Entrar e, com o navegador aberto, "Cancelar" → volta a "Desligado" e concluir o login depois não grava token.
- Onde olhar: `%LOCALAPPDATA%\renandock\renandock.log` (só ids e contagens, nunca títulos, corpos ou tokens); token e estado em `%APPDATA%\RenanDock\betinhos\`.

## Limites
- PROD é só leitura: o cliente só tem GET. Teste de escrita de aviso é sempre no DEV.
- O clique só funciona com o processo que mostrou o toast ainda rodando (sem ativador COM).
