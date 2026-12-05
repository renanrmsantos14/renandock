# UX das notificações (todos os casos e ações)

- Nível: 2 (pedido amplo, várias superfícies: pop-up, sino, leitor; não cabe numa sessão)
- Etapa: 1 de 7 Alinhar
- Próximo passo: respostas do card de alinhamento · com você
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

## Riscos conhecidos
- Inferência, não verificado: o conteúdo completo (XML com imagem, botões, argumento de abertura) está no `wpndatabase.db`; acionar botões de outro app depende do tipo de ativação (protocolo é simples; COM/pacote pode não ser possível).
- Prova só em Windows (runner `ui-proof` e notebook `Betinhos-Renan`).

## Tarefas e provas
| # | Tarefa | Depende de | Cenário (ação → resultado) | Prova | Nível | Resultado |
|---|---|---|---|---|---|---|

## Pendências e fora de escopo
-

## Retro
-
