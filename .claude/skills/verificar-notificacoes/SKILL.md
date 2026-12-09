---
name: verificar-notificacoes
description: "Verifica as notificações do dock: sino, pop-ups próprios, silenciar e restaurar os pop-ups do Windows (ShowBanner) e as regras por app. Use após mudar crates/rf-win/src/toasts/** ou crates/rf-app/src/dock/notif_*.rs, banner_life.rs, ou quando pedirem para testar as notificações."
---
# Verificar notificações

## Cobre
- Código: `crates/rf-win/src/toasts/**` (leitor, hint, `banners.rs`), `crates/rf-app/src/dock/notif_*.rs`, `banner_life.rs`, `dock_page.rs` (switch e lista de apps).
- Spec e cenários: `docs/features/notificacoes-proprias/spec.md` e `docs/features/notificacoes-ux/spec.md` (leitor rico do banco, cartão agrupado).

## Preparar ambiente
- Só Windows (notebook `Betinhos-Renan`). Em Linux nada compila: testes unitários rodam no CI (`gh workflow run ci.yml --ref <branch>`, job `test`, `cargo test --workspace --locked`).
- Build do PR instalado: rótulo `build-release` no PR → artifact `renandock-x64` do `release-build.yml` → no notebook (por `t3_environment_links` + `delegate_task`, Sonnet), backup de `%LOCALAPPDATA%\renandock\current\` e troca do exe. A atualização automática pode sobrescrever o build de teste; confira a versão no log.
- Prova de UI sem o notebook: `ui-proof-notificacoes.yml` (só dispara quando o próprio arquivo muda; altere o comentário do fim) publica prints e o `renandock.log`. No CI a pasta de notificações não muda, então o atraso lá fica perto de 2 s; meça no notebook.
- Acesso às notificações liberado em Configurações do Windows > Privacidade > Notificações (o app só lê `GetAccessStatus`).

## Roteiro
1. CI verde no HEAD: `gh run view <id> --json jobs` → `test:success`, `check-arm64:success`.
2. Antes de ligar: `reg query "HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings" /s /v ShowBanner` → guardar a saída.
3. Configurações do RenanDock > Dock → ligar "pop-ups do RenanDock" → repetir o `reg query`: apps não exceção com `ShowBanner 0x0`; Teams, WhatsApp, Alarmes e RenanDock intactos; `%APPDATA%\renandock\banners.json` existe com `{aumid, before}`.
4. Notificação de teste (PowerShell, BurntToast ou `toasts_probe`) → cartão no canto de `dock_popup_place` (`settings.toml`; 0 acima do dock, 1 canto inferior direito), barrinha de 5 s; o pop-up do Windows não aparece (a partir da 2ª notificação de um app novo).
   - Atraso: `findstr /C:"after created" %APPDATA%\renandock\renandock.log` → `notif popup: N ms after created`. Meta: abaixo de ~1 s. Perto de 2000 ms quer dizer que o aviso da pasta de notificações não chegou e só o backstop leu.
5. Várias notificações → cartões separados, empilhados, cantos arredondados (inclusive o realce do hover). Passar o mouse de cima a baixo e voltar: o realce segue o cartão sob o ponteiro (o hover é lido do cursor no tick, `pointer_on` em `notif_popup_view.rs`; nos vãos fica o último cartão), tudo pausa enquanto o ponteiro está na pilha e volta a correr ao sair.
6. Mouse no cartão → "Só sino" / "Ignorar app" → regra gravada em `settings.toml` (`notif_rules`) e cartão fecha; clique no cartão abre o app.
7. Log sem `RefCell already borrowed` ao abrir o primeiro cartão ou a primeira prévia do hover (o estilo de pop-up é aplicado fora do `update`).
8. Sair do RenanDock → `reg query` igual ao passo 2; `banners.json` apagado.
9. Matar o processo (Gerenciador de Tarefas) com o switch ligado → abrir de novo → valores restaurados e calados de novo; diário recriado.

## Leitor rico e cartão agrupado (PR #27)
- Prova no `ui-proof.yml` (dispara no push de `crates/rf-win/src/toasts/**` ou `dock/notif*`): no log do passo "Prova", depois de `--- sonda: leitor rico`, conferir `database Id = listener id: N of N matched by id` e, na notificação rica, `images=3, inputs=1, actions=3`; depois de `--- sonda: sem o banco`, conferir `database: NOT read` com o listener respondendo.
- Prints no comentário do PR: `agrupado-recolhido` (um cartão, pílula `+3`), `agrupado-expandido` (as 3 anteriores acima da mais nova, sem barra de tempo), `agrupado-recolhido-de-novo`, `atualizado-no-lugar` (um cartão só, texto novo, sem contador), `retirada` (nenhum cartão).
- Prints do branch `ui-proof-prints` não baixam por URL (repo privado): `git fetch origin ui-proof-prints` e `git show FETCH_HEAD:<branch>/<sha8>/notificacoes/<nome>.png`.
- `RENANDOCK_TOASTS_STORE=0` desliga a leitura do banco (volta a título e texto).

## Ações no cartão: copiar, adiar e silenciar (PR #28)
- Prints do `ui-proof`: `canto-sem-hover` (canto vazio, só a hora), `canto-hover` (faixa com Copiar, Adiar, ⋯ e X por cima do fim do título, sem mudar a altura), `copiado` (check no lugar do ícone), `menu-acoes` (4 itens por extenso), `silenciado-sem-cartao`, `agrupado-hover` (pílula `+N` e setinha dentro da faixa), `adiar-antes`, `adiado-sumiu`, `adiado-voltou`, `sino-adiada` (linha "adiada até HH:MM" no painel).
- No log do passo: `clipboard: 482913` (só o código foi copiado) e `voltou N s depois do clique (adiamento de 8 s): True`. O adiamento curto vem de `RENANDOCK_SNOOZE_SECS=8`; sem a variável é 1 h.
- Depois de Silenciar, o `settings.toml` tem `[notif_muted_until]` com o AUMID e o horário, e nenhum texto de notificação.
- Cliques da faixa são calculados da borda direita do cartão: mudou largura, ordem ou tamanho dos ícones em `notif_popup_view.rs`, ajuste as contas no script.
- Lógica pura coberta por teste (CI `test`): código do Copiar (data, valor, CEP e hora não são código), ordem das mensagens quando o adiado volta, silêncio que expira e que não passa de 1 h.

## Imagem, progresso e atalho (PR #30)
- Prints do `ui-proof`: `imagem-miniatura` (quadrado de 32 px à direita do texto), `progresso-30` e `progresso-80` (barra dentro do cartão que cresce no mesmo cartão; a linha de baixo é a barra de tempo), `atalho-cartao`, `atalho-dispensou` (sem cartão) e `07-configuracoes-notifications-fim` (campo "Atalho de notificação" no fim da página).
- No log do passo: `atalho dispensou: True` (Shift + atalho). Abrir pela tecla não é provado no runner.
- A miniatura só aparece para arquivo de imagem em disco fixo, até 8 MB e 4096 px; a checagem roda em background, então o print precisa de uma espera depois do cartão. Caminho de rede, `http`, `ms-appx` e UNC não mostram nada.
- Atalho vazio por padrão; só é registrado com pop-ups próprios ligados. Conflito com outro programa aparece no campo em Configurações.
- Lógica pura coberta por teste (CI `test`): caminhos aceitos e recusados, limites da miniatura, preenchimento da barra, par de atalhos (base e Shift), alvo do atalho.
- Módulo de teste novo com `use super::*` precisa de `use std::prelude::v1::test;` (senão `recursion limit reached while expanding #[test]`).

## Abrir na conversa e botões do app (PR #31 e #32)
- Prints do `ui-proof`: `abrir-protocolo` (cartão com `launch` de protocolo) e `botoes-expandido` (cartão aberto com a fileira de botões; no runner só o botão de protocolo aparece, o `foreground` não, porque o PowerShell não tem ativador).
- No log do passo: `protocolo abriu: True` e `botao abriu: True`. O roteiro registra o protocolo de teste `renandock-prova:` (wscript, sem janela) e liga `RENANDOCK_PROOF_SCHEME=renandock-prova`; sem a variável o esquema é recusado.
- As duas linhas precisam ser `True` na mesma execução: o botão vem depois da abertura do mesmo app, então pega o caminho "app já conhecido" (`find` com memória). `botao abriu: False` sem nenhuma linha `notification open` no `dock-*.log` do artefato `ui-proof` foi a trava dupla de `find_info` (06/12/2026).
- Log do dock nunca tem texto, `launch`, `arguments` nem URI: só AUMID, tipo de tentativa e HRESULT (`notification open: app <AUMID>: protocol refused | protocol failed 0x… | start failed`).
- Só abre URI de `https`, `http`, `mailto`, `ms-settings` e dos protocolos que o pacote do próprio app declara no `AppxManifest.xml`.
- Ativador COM não é provado no runner. No notebook: Teams (`MSTeams_8wekyb3d8bbwe!MSTeams`) e Outlook novo (`Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows`) têm o ativador no manifesto do pacote; Spotify e Outlook clássico têm `CustomActivator` no registro. Prova: receber uma mensagem, clicar no cartão e conferir que abre na conversa e vem para frente.
- Lógica pura coberta por teste (CI `test`): lista de permissão de URI, GUID, leitura do manifesto (ativador e protocolos), ordem das tentativas, botões mostrados, validade da memória, `find` duas vezes no mesmo app.

## Custo em repouso da leitura (leitura só dos ids, 07/12/2026)
- Com pop-ups próprios ligados, a thread `rf-toast-dot` lê a lista a cada 2 s no mínimo. Lista com os mesmos ids da leitura anterior não é relida (`listener::read_changed` → `Reading::Same`); o app continua recebendo um `FullRead` por leitura, com `fresh` vazio.
- Medida no notebook (delegar, só leitura, por PID, sem janela): CPU por thread em 60 s com a máquina parada. Antes (1.0.32, ~184 notificações na central): `rf-toast-dot` 1,4–1,7 s/min e a thread `shcore.dll+0x47FB0` 1,2–1,6 s/min, de ~4,4 s/min do processo. Depois: as duas juntas devem cair para uma fração disso; se não caírem, a comparação de ids não está batendo (ordem instável da lista ou `Id()` falhando).
- Com `RUST_LOG=debug`, a linha `notifications: full read, access …` só aparece quando a lista muda; aparecer a cada 2 s com a central parada é o defeito de volta.
- O que não pode mudar: notificação nova vira cartão no mesmo tempo de antes (passo 4) e a retirada some com o cartão (`retirada` no `ui-proof`).
- Lógica pura coberta por teste (CI `test`): `same_list` (mesma lista, outra ordem, uma a mais, uma a menos, id que o Windows não disse).

## Leituras poupadas quando o log avisa (`LogTrust`, 08/12/2026)
- Só a comparação de ids não bastou: pedir a lista ao Windows custa ~40 ms de CPU por leitura numa thread do Windows dentro do dock (`shcore.dll+0x47FB0`), 1,4 s/min a cada 2 s com ~180 notificações. Medido no notebook em rajadas de 2,00 s coladas na `rf-toast-dot`.
- Regra: a confiança no `wpndatabase.db-wal` começa `Unproven` a cada subida do dock (lê a cada 2 s). A primeira notificação que chega numa leitura pedida por aviso torna `Proven`: daí a leitura que só o relógio pede é contada de novo sem chamar o Windows, e a lista de verdade é lida a cada 10 s (`FAST_QUIET_READ`). Notificação que chega numa leitura do relógio torna `Blind` até o caminho rápido religar (volta aos 2 s) e escreve no log `one arrived that the database's log did not tell of`.
- Para medir o custo "depois", mande ANTES um toast de teste (sem ele a confiança fica `Unproven` e o custo é o antigo). Esperado: rajadas da thread shcore a cada ~10 s em vez de 2 s.
- Conferir no log do notebook: a linha `did not tell of` não deve aparecer; se aparecer, o corte está desligado nessa execução e a causa precisa ser entendida (o log não mexeu com a notificação, ou a lista andou antes do log).
- O que não pode mudar: latência do cartão (passo 4, ~0,3–0,9 s) e a retirada. Perda de acesso às notificações passa a ser vista em até 10 s.
- Lógica pura coberta por teste (CI `test`): `LogTrust::after_arrival`, `LogTrust::spares_read`, `HintTimer::hinted`.

## Casos de borda
- Sem acesso às notificações: nada é calado; a página avisa e leva à privacidade.
- "Limpar tudo" no sino com app ignorado: a notificação do app ignorado continua na central do Windows.
- `banners.json` corrompido: vira `banners.json.bad` e nada é calado nessa execução.

## Evidência obrigatória
- Saída dos `reg query` antes/ligado/depois de sair; print do cartão; log do CI.

## Limites
- Passos 4 e 5 executados no notebook em 04/12/2026 (v1.0.20); passos 2, 3, 8 e 9 ainda não.
- Botões de ação de toast de outros apps: o de protocolo foi acionado no runner; os que dependem do ativador COM (Teams, Outlook) ainda não foram provados em app real.
- Leitor rico e agrupamento só provados no runner com toasts do PowerShell; apps reais (WhatsApp, Teams, Outlook) no notebook ainda não.
