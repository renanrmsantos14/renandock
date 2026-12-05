# Spec: UX das notificações

## Objetivo
O pop-up do RenanDock passa a resolver a notificação sem abrir o painel: agrupa a conversa num cartão que atualiza, mostra o conteúdo rico (imagem, progresso, botões do app), oferece ações rápidas nos ícones do canto (protótipo A) e abre na conversa certa quando o app permite.

## Fora de escopo
- Momento errado (tela cheia, compartilhando tela, Não Perturbe, ausente): não marcado no alinhamento.
- Chamadas e alarmes continuam no pop-up do Windows (exceção de 03/12/2026).
- Agrupar por conversa dentro do painel do sino; histórico em disco. Nenhum texto de notificação é gravado em disco nem em log.
- Imagens remotas (`http`) e de pacote (`ms-appx:`, `ms-appdata:`) que não se resolvam para um arquivo local: o cartão sai sem imagem.

## Cenários de aceite (ação → resultado)
1. Chegam 4 notificações do mesmo app com o mesmo título (ou mesma tag/grupo) → um cartão só, com a mais nova e o contador `+3`; o tempo na tela recomeça a cada chegada.
2. Clique na setinha do cartão agrupado → expande e mostra as anteriores (até 5, a mais nova embaixo); a setinha recolhe. Expandido não some pelo tempo.
3. O app troca a notificação (mesma tag e grupo) → o cartão atualiza o texto no lugar, sem cartão novo e sem subir o contador.
4. O app retira a notificação (lida no celular) → o cartão some em até 3 s; num grupo, o contador desce.
5. Mouse em cima do cartão → aparecem no canto Copiar, Adiar, ⋯ e X, sem mexer no texto nem na altura do cartão; fora do hover, o canto fica vazio.
6. Copiar → o texto vai para a área de transferência; se o texto tem um código de 4 a 8 dígitos, vai só o código; o ícone confirma por 1 s.
7. Adiar → o cartão some e volta em 1 h, se a notificação ainda existir no Windows; no sino ela aparece como "adiada até HH:MM". Fechar o dock cancela os adiamentos (ficam só no sino).
8. ⋯ → menu por extenso: Silenciar <app> por 1 h, Só sino para este app, Ignorar este app, Dispensar todas. Silenciar por 1 h manda as notificações do app direto para o sino até o horário e depois volta sozinho, mesmo reabrindo o dock.
9. X → esconde o cartão (grupo inteiro); as notificações ficam no sino (decisão mantida).
10. Notificação com imagem em arquivo local → miniatura no cartão; com `<progress>` → barra com o valor, que acompanha as atualizações (cenário 3).
11. Clique no cartão de um app que aceita o argumento de abertura → o app abre naquela conversa. App que não aceita → abre o app, como hoje.
12. Notificação com botões → os botões que o RenanDock consegue acionar aparecem no cartão expandido e funcionam; os demais não aparecem. Campo de resposta só se o envio for provado num app real.
13. Atalho global (configurável, desligado por padrão) → abre a notificação mais recente; com Shift, dispensa.
14. O banco de notificações não abre, muda de formato ou falha → tudo volta ao leitor atual (título e texto), sem erro na tela; um aviso só no log, sem texto de notificação.

## Dados
- Fonte nova: `%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db`, tabela `Notification` (`Id`, `HandlerId`, `Payload`, `Tag`, `Group`, `ArrivalTime`) e `NotificationHandler.PrimaryId` (AUMID). Só leitura (`mode=ro`). Formato não documentado: ver cenário 14.
- Settings novos: silenciamento temporário por AUMID (horário de fim) e atalho global. Adiamentos só em memória (ids).

## Quem depende do que muda
- `rf_win::toasts::Toast` ganha campos: usam-no `notif_view.rs` (sino), `notif_popups.rs`, `notif_popup_view.rs`, `notif_state.rs`, `notif_apps_card.rs`. O sino segue igual, salvo a linha "adiada até" (cenário 7).
- `NotifRule` e `banner_life` não mudam; o silenciamento temporário é uma camada por cima da regra.
- `tools/ui-proof/notificacoes.ps1` e a skill `verificar-notificacoes` ganham os cenários novos.

## Irreversível
Nada. Nenhuma escrita no banco do Windows; o registro (`ShowBanner`) segue como está.
