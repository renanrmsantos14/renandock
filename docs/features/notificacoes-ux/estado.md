# UX das notificações (todos os casos e ações)

- Nível: 2 (pedido amplo, várias superfícies: pop-up, sino, leitor; não cabe numa sessão)
- Etapa: 2 de 7 Protótipo
- Próximo passo: referências visuais e 2–3 variações do cartão · sozinho, depois escolha com você
- Branch e PR: `t3/ux-notificacoes-casos-acoes` · sem PR
- Protótipo: pendente
- Go:
- PROD: não se aplica (app desktop; release automático no merge da `main`)
- Atualizado: 05/12/2026

Continua `docs/features/notificacoes-proprias/` (rodadas 1 e 2, na `main` até a 1.0.26).

## Decisões
| Data | Decisão | Por quê | Quem decidiu |
|---|---|---|---|
| 05/12/2026 17:05 | Antes de desenhar, testar no runner Windows o que dá para ler de conteúdo rico (imagem, botões, abrir na conversa) | O desenho depende do que é possível | Renan (card) |
| 05/12/2026 17:05 | Dores a resolver: abrir o app e não a conversa; muitos cartões/rajada; faltam ações rápidas (expandir, copiar, adiar, silenciar por um tempo, dispensar todas, teclado). "Chega na hora errada" não foi marcado: fora do foco desta rodada | Resposta do card | Renan (card) |
| 05/12/2026 17:05 | X do pop-up só esconde; a notificação fica no sino. Remover de vez é no sino ou por gesto separado | Como hoje, sem perda acidental | Renan (card) |
| 05/12/2026 17:05 | Sequência do mesmo app/contato vira um cartão que atualiza, com contador e expandir | Menos cartões na rajada | Renan (card) |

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

Não verificado:
- Se o `Id` do banco é o mesmo `id` do `UserNotificationListener` (necessário para casar as duas leituras ou trocar uma pela outra).
- Acionar a abertura com o argumento e os botões de outro app. Protocolo (`activationType="protocol"`) é só abrir a URI. `foreground`/`background` dependem do app: desktop com `ToastActivatorCLSID` (COM `INotificationActivationCallback`) ou pacote; só dá para provar com apps reais no notebook. O desenho precisa da queda segura: se não der, abre o app como hoje e esconde os botões que não funcionam.
- Imagens de apps empacotados (`ms-appx:`/`ms-appdata:`) e remotas (`http`): caminho a resolver por app.

## Riscos conhecidos
- Formato do banco não é documentado pela Microsoft: pode mudar numa versão do Windows. Manter o listener como caminho de volta (texto simples).
- Prova só em Windows (runner `ui-proof` e notebook `Betinhos-Renan`).

## Tarefas e provas
| # | Tarefa | Depende de | Cenário (ação → resultado) | Prova | Nível | Resultado |
|---|---|---|---|---|---|---|

## Pendências e fora de escopo
-

## Retro
-
