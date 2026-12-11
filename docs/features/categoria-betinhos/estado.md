# Categoria Betinhos nas notificações

- Nível: 2 (integração nova com o Dataverse, login Microsoft no app, módulo novo; não cabe numa sessão)
- Etapa: 1 de 7 Alinhar
- Próximo passo: Renan responde o brief e o card de decisões (login, quem usa, ambiente, duplicidade) · com você
- Branch e PR: `t3/categoria-betinhos-notificacoes` · ainda não
- Protótipo: a decidir (provável sem protótipo: o aviso usa o cartão que já existe)
- Go: pendente
- PROD: não se aplica ao app (release automático no merge da `main`); o Dataverse PROD é só leitura
- Atualizado: 11/12/2026 16:48

Pedido veio da sessão do Sistema Betinhos (notificações desktop, PR #1200 do Betinhos-Sistema, mesclado na `develop`).

## Decisões
| Data | Decisão | Por quê | Quem decidiu |
|---|---|---|---|
| 11/12/2026 16:48 | A regra de seleção é cópia de `apps/shell/src/app/notificacoesDesktop/dominio.ts` (Betinhos-Sistema, `develop`), portada para Rust com os mesmos casos de teste | Não reinventar; os dois lados avisam igual | Pedido |
| 11/12/2026 16:48 | Nada escreve no Dataverse; nenhum token ou segredo no repo | Limite do pedido | Pedido |
| 11/12/2026 16:48 | Assumi: "categoria Betinhos" = os avisos saem como toast do Windows com um AppUserModelID próprio ("Betinhos"), e o sino e os pop-ups próprios já agrupam por app | O RenanDock não tem categorias; agrupa por programa (`rf_win::toasts::group`). Reaproveita `toast_post.rs`, sino, pop-ups e regras por app | Claude (assumido) |

## Tarefas e provas
| # | Tarefa | Depende de | Cenário (ação → resultado) | Prova | Nível | Resultado |
|---|---|---|---|---|---|---|

## Ações críticas (só nível 3)
| # | Ação | Alvo real (ambiente, tabela, registros) | Simulação | Backup conferido | Plano de volta | Executada em |
|---|---|---|---|---|---|---|

## Pendências e fora de escopo
- Web Push (PR 2 do Sistema): quando existir servidor de push, rever se o RenanDock continua consultando o Dataverse.

## Retro
-
