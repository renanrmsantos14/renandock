# UX das notificações (todos os casos e ações)

- Nível: 2 (pedido amplo, várias superfícies: pop-up, sino, leitor; não cabe numa sessão)
- Etapa: 5 de 7 Construir
- Próximo passo: prova com Teams e Outlook no notebook (ativador COM e vir para frente), depois merge do PR #32 · a prova no notebook é com o Renan
- Branch e PR: PR #27 (tarefas 1–2) e PR #28 (tarefas 3–4) mesclados em 05/12/2026 · PR #30 (tarefas 5 e 7) mesclado em 05/12/2026, com a lacuna "abrir pela tecla" aceita pelo Renan (card) · PR #31 (tarefa 6) mesclado pelo Renan em 06/12/2026, antes da revisão Opus · PR #32 (rascunho, branch `t3/ux-notificacoes-pr5`): CI verde em `badeb9d8` (run 47682981797: `protocolo abriu: True`, `botao abriu: True`)
- Protótipo: A (ícones no canto no hover; conversa recolhida mostra só a mais nova + contador). Arquivos em `prototipos/`; B e C descartados
- Go: 05/12/2026 17:20 por Renan (card; os 4 PRs, tarefas 1–7)
- PROD: não se aplica (app desktop; release automático no merge da `main`)
- Atualizado: 06/12/2026

Continua `docs/features/notificacoes-proprias/` (rodadas 1 e 2, na `main` até a 1.0.26).

## Decisões
| Data | Decisão | Por quê | Quem decidiu |
|---|---|---|---|
| 05/12/2026 17:05 | Antes de desenhar, testar no runner Windows o que dá para ler de conteúdo rico (imagem, botões, abrir na conversa) | O desenho depende do que é possível | Renan (card) |
| 05/12/2026 17:05 | Dores a resolver: abrir o app e não a conversa; muitos cartões/rajada; faltam ações rápidas (expandir, copiar, adiar, silenciar por um tempo, dispensar todas, teclado). "Chega na hora errada" não foi marcado: fora do foco desta rodada | Resposta do card | Renan (card) |
| 05/12/2026 17:05 | X do pop-up só esconde; a notificação fica no sino. Remover de vez é no sino ou por gesto separado | Como hoje, sem perda acidental | Renan (card) |
| 05/12/2026 17:05 | Sequência do mesmo app/contato vira um cartão que atualiza, com contador e expandir | Menos cartões na rajada | Renan (card) |
| 05/12/2026 17:17 | Protótipo A: Copiar, Adiar, ⋯ e X como ícones no canto no hover | Um clique a menos nas ações rápidas | Renan (card) |
| 05/12/2026 17:17 | Cartão agrupado recolhido mostra só a mais nova + contador | Ocupa menos tela | Renan (card) |
| 05/12/2026 17:17 | Assumi: adiamento só em memória (por id), sem texto em disco; silenciar por 1 h é camada por cima da regra do app; agrupar no sino fica fora | Mantém a decisão de não guardar histórico; menor mudança | Claude (assumido) |
| 05/12/2026 17:17 | Sem referências do `pablooo` (MCP conectou sem ferramentas); protótipos a partir de padrões conhecidos | Falha de ferramenta | Claude (registrado) |

## Base existente (lida em 05/12/2026)
- `rf_win::toasts::Toast` só tem `id`, `app_id`, `app`, `title`, `body`, `created`. O leitor (`listener.rs`) pega apenas os textos do binding `ToastGeneric`: sem imagem, botões, resposta rápida, progresso, cenário (chamada/alarme), tag/grupo nem argumento de abertura.
- Pop-up (`notif_popup_view.rs`): clique abre o app pelo AUMID (não a conversa), X fecha, ⋯ abre "Só sino"/"Ignorar app", hover pausa, some no tempo configurado, pilha até o máximo configurado; não recebe teclado.
- Sino (`notif_view.rs`): grupos por app, clique abre o app, remover uma, limpar tudo, setas/Enter/Delete, estado sem acesso.
- Regras por app (`NotifRule`): Mostrar, Só sino, Ignorar, Windows.

## Mapa de casos (rascunho do alinhamento)
Conteúdo: texto simples; conversa em sequência (mesmo remetente); imagem; botões de ação; resposta rápida; progresso; chamada/alarme/lembrete; urgente; atualização da mesma notificação; retirada pelo app; texto longo/vazio/app desconhecido; avisos do próprio RenanDock; rajada.
Contexto: tela cheia/jogo/apresentação; compartilhando tela; Não Perturbe; ausente; tela bloqueada; vários monitores; dock oculto; painel do sino aberto; sem acesso; abertura do dock.
Ações: abrir (app ou conversa); dispensar; remover; expandir; botões do app; responder; copiar; adiar; silenciar app por um tempo; regra do app; dispensar todas; atalho de teclado.

## Teste do banco (runner Windows, 05/12/2026, run 47563472664)
Fato verificado: `wpndatabase.db` abre no lugar em modo somente leitura (SQLite, `mode=ro`) com o serviço rodando. A tabela `Notification` traz por linha:
- `Payload` = XML inteiro do toast: `launch` (argumento de abertura), `activationType`, `scenario`, textos (inclusive `placement="attribution"`), `<image>` (logo, hero, inline, com `src`), `<progress>`, `<input>` e `<action>` (rótulo, `arguments`, `activationType`, `hint-inputId`).
- `Tag`, `Group`, `HandlerId` (→ `NotificationHandler.PrimaryId` = AUMID), `ArrivalTime` em ticks de 100 ns (sem o truncamento de 1 s do listener), `ExpiryTime`.
- Mesma tag/grupo: a linha é trocada por uma de `Id` novo (2 → 3), `Order` igual: dá para tratar como atualização do mesmo cartão.
- Retirada pelo app (`History.Remove`): a linha some em até 3 s.

Verificado depois (run 47565501133): o `Id` do banco é o `id` do `UserNotificationListener`; `NotificationHandler.RecordId` liga ao `HandlerId`.

Não verificado:
- Acionar a abertura com o argumento e os botões de outro app. Protocolo (`activationType="protocol"`) é só abrir a URI. `foreground`/`background` dependem do app: desktop com `ToastActivatorCLSID` (COM `INotificationActivationCallback`) ou pacote; só dá para provar com apps reais no notebook. O desenho precisa da queda segura: se não der, abre o app como hoje e esconde os botões que não funcionam.
- Imagens de apps empacotados (`ms-appx:`/`ms-appdata:`) e remotas (`http`): caminho a resolver por app.

## Riscos conhecidos
- Formato do banco não é documentado pela Microsoft: pode mudar numa versão do Windows. Manter o listener como caminho de volta (texto simples).
- Prova só em Windows (runner `ui-proof` e notebook `Betinhos-Renan`).

## Tarefas e provas
| # | Tarefa | Depende de | Cenário (ação → resultado) | Prova | Nível | Resultado |
|---|---|---|---|---|---|---|
| 1 | Leitor rico `rf_win::toasts::store`: abre o banco em `mode=ro` (preferir `winsqlite3` do Windows a SQLite embutido), parser puro do XML (launch, imagens, ações, input, progress, scenario), tag/grupo, hora em ticks; casa com o leitor atual; queda para o leitor atual | — | 14, base de 3, 4, 10 | testes do parser com os XML do run 47563472664 + `toasts_probe` no runner mostrando os campos; conferir se `Id` do banco = id do listener | 4 | passou (run 47565501133: 7 de 7 casam por Id; rico com `images=3, inputs=1, actions=3`; sem o banco, `database: NOT read` e o listener segue). Testes unitários: passou (CI do PR #27, job `test`) |
| 2 | Agrupar: chave (AUMID + tag/grupo, senão título), contador, atualização no lugar, retirada, tempo recomeça; expandir/recolher | 1 | 1, 2, 3, 4 | testes do modelo + prints no `ui-proof` (recolhido, expandido, após retirada) | 5 | passou (run 47566678998, commit 1e0e0de2): prints `agrupado-recolhido` (+3), `agrupado-expandido`, `agrupado-recolhido-de-novo`, `atualizado-no-lugar` (um cartão, texto novo), `retirada` (sem cartão). Revisão Opus: 1 alto e 3 médios corrigidos; ficou sem limite de tempo o cartão expandido (conforme a spec) |
| 3 | Cartão A: ícones no canto no hover sem mudar altura; menu ⋯ com Silenciar 1 h, Só sino, Ignorar, Dispensar todas; X esconde o grupo | 2 | 5, 8, 9 | prints no `ui-proof` (sem hover, hover, menu) + settings conferidos após cada item | 5 | passou (run 47569853366: `canto-sem-hover`, `canto-hover`, `menu-acoes`, `silenciado-sem-cartao`, `agrupado-hover`; revisão: clique no vão da faixa e do menu não abre mais o app, sem print próprio) |
| 4 | Ações rápidas: Copiar (código de 4–8 dígitos), Adiar 1 h com linha "adiada até" no sino, silenciamento temporário que expira | 3 | 6, 7, 8 | testes puros (código, expiração com relógio falso) + `ui-proof`: área de transferência lida depois do clique; adiar com prazo curto por env de teste | 4/5 | passou (runs 47569853366 e 47571178067: `clipboard: 482913`, `copiado`, `adiar-antes`, `adiado-sumiu`, `adiado-voltou` com adiamento de 8 s, `sino-adiada` com "adiada até 9:32 PM") |
| 5 | Conteúdo rico no cartão: miniatura de imagem local e barra de progresso | 1, 2 | 10 | prints no `ui-proof` com toast de imagem e de progresso atualizado | 5 | passou (run 47591610863, `fa3a0007`: `imagem-miniatura` com a checagem em background, `progresso-30`, `progresso-80`) |
| 6 | Abrir na conversa e botões do app: protocolo primeiro; depois ativador COM de app desktop; pacote e resposta só se provados; queda segura | 1, 3 | 11, 12 | runner: toast de protocolo abre a URI. Apps reais (WhatsApp, Teams, Outlook) só no notebook `Betinhos-Renan`, com você | 5 | parcial (run 47678422372, `83ac4e9a`: `protocolo abriu: True`, `botao abriu: True`, prints `abrir-protocolo` e `botoes-expandido`; ativador COM e apps reais: não provado) |
| 7 | Atalho global para abrir/dispensar a mais recente; opção em Configurações > Notificações; textos pt-BR/en | 3 | 13 | teste do modelo + `ui-proof` enviando a tecla | 5 | parcial (run 47591610863: `atalho-cartao`, `atalho-dispensou`, log `atalho dispensou: True`; campo em `07-configuracoes-notifications-fim`, mostrado desativado; abrir pela tecla e gravar um atalho pelo campo: não provado) |

Entrega em PRs empilhados: PR 1 = tarefas 1–2; PR 2 = 3–4; PR 3 = 5 e 7; PR 4 = 6 (a de maior risco, por último). Modelo: Sonnet nas tarefas; Opus na 1 (banco de outro programa, privacidade) e na 6 (ativação COM).
Ponto mais fraco: tarefa 6 depende de cada app e o banco não é documentado. Alternativa se cair: ficar com 1–5 e 7 (agrupar, ações rápidas, imagem), abrindo só o app.

## Pendências e fora de escopo
- Da revisão do PR #27: o poll do sino deixou de ler o banco (1640a2ab). Ficou: o banco ainda é lido com os pop-ups próprios desligados (a via rápida também serve à contagem de apps ignorados).
- A hora do "adiada até" segue o formato do Windows (no runner, em inglês, saiu `9:32 PM`); em pt-BR não foi visto.
- Revisão Opus do PR #28 (05/12/2026 18:25), corrigido: ordem das mensagens quando o adiado volta e já há cartão novo; clique no vão da faixa/menu abria o app; Copiar tomava ano, valor, CEP e hora por código; silêncio com fim além de 1 h (relógio voltou) valia para sempre. Segurança: toca área de transferência e `settings.toml` (só AUMID e horário); nenhum texto em log ou disco.
- Aceito, sem mudar: o Copiar entra no histórico da área de transferência do Windows (Win+V), como qualquer cópia; `RENANDOCK_SNOOZE_SECS` vale também no build de release (a prova de UI usa); adiado que volta com o app silenciado ou ignorado fica só no sino.
- Não verificado: se duas gravações simultâneas de settings (poda do silêncio no dock e regra salva nas Configurações) podem perder uma das mudanças.
- "Pedido #12345" e "Ligue 4002" ainda copiam só o número (segue a letra do cenário 6).
- Fora: momento errado (tela cheia, compartilhando, Não Perturbe, ausente); agrupar por conversa no sino; chamadas/alarmes seguem no Windows.
- `tools/diag/wpn_dump.py` e `diag-notif-banco.yml` são do teste; decidir na entrega se ficam.
- Revisão Opus do PR #30 (05/12/2026 22:10), corrigido: a checagem do arquivo da miniatura rodava na thread da UI e podia travar o dock com caminho de rede (agora em background, só disco fixo local); imagem pequena em bytes e enorme em pixels (limite de 4096 px por lado); falso "em uso" ao escolher a variante com Shift do atalho salvo; conflito com a busca rápida não percebido depois; atalhos iguais em outra ordem. Segurança: o `src` da imagem vem de outro programa (entrada não confiável).
- Aceito, sem mudar: atualização de progresso recomeça o tempo do cartão (fica na tela enquanto o app atualiza); symlink em disco fixo que aponta para a rede ainda é seguido, mas fora da thread da UI; conflito de atalho que só aparece no dock vai só para o log.
- Simplificação do PR #30 (Sonnet, 05/12/2026 22:18): só `keys_if` em `notif_hotkey.rs`. Suspeita não verificada: a miniatura pode piscar quando o mesmo cartão é atualizado (a checagem recomeça a cada `rev`).
- Visto no print das Configurações, fora desta feature: o título "Sabitlenenler" na barra lateral aparece sem tradução.
- Diagnóstico somente leitura no notebook (06/12/2026, build 26300): Teams (`MSTeams_8wekyb3d8bbwe!MSTeams`) e Outlook novo declaram `ToastActivatorCLSID` no `AppxManifest.xml` e não têm chave em `AppUserModelId`; Spotify e Outlook clássico têm `CustomActivator` no registro. WhatsApp, Telegram, Slack e Discord não estão instalados como app no notebook.
- Revisão Opus da tarefa 6 (06/12/2026 14:35, feita depois do merge do #31), a corrigir no PR 5: lista de bloqueio de URI deixava passar `search:`, esquemas do Office e outros (vira lista de permissão); app ativado não vinha para frente (`CoAllowSetForegroundWindow`); ausência de ativador ficava no cache para sempre; buscas repetidas; índice de botão instável; clique duplo; threads sem limite; botão de fundo que falha abria o app. Até o PR 5 entrar, a `main` tem a lista de bloqueio.
- Não verificável: `Activate` que devolve sucesso e o app ignora; fica como "aberto", sem queda.
- Regra nova do Renan (06/12/2026): nenhuma janela de terminal visível; o app não cria processo para abrir notificação e o roteiro usa `wscript`.
- PR #32, 06/12/2026 15:10: a prova de UI do `70fe6843` deu `botao abriu: False`. Causa: `find_info` pegava a trava do estado duas vezes quando o app já era conhecido (vinha das correções da revisão) e nunca voltava. Corrigido em `badeb9d8`, com teste (`find` duas vezes no mesmo app).
- Item 9 da revisão (`buttons_of` a cada desenho) ficou de fora do PR #32.

## Retro
-
