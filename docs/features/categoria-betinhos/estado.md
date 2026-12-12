# Categoria Betinhos nas notificações

- Nível: 2 (integração nova com o Dataverse, login Microsoft no app, módulo novo; não cabe numa sessão)
- Etapa: 1 de 7 Alinhar
- Próximo passo: Renan decide o client id do login (card) · com você
- Branch e PR: `t3/categoria-betinhos-notificacoes` · ainda não
- Protótipo: a decidir (provável sem protótipo: o aviso usa o cartão que já existe)
- Go: pendente
- PROD: não se aplica ao app (release automático no merge da `main`); o Dataverse PROD é só leitura
- Atualizado: 12/12/2026 19:57

Pedido veio da sessão do Sistema Betinhos (notificações desktop, PR #1200 do Betinhos-Sistema, mesclado na `develop`).

## Decisões
| Data | Decisão | Por quê | Quem decidiu |
|---|---|---|---|
| 11/12/2026 16:48 | A regra de seleção é cópia de `apps/shell/src/app/notificacoesDesktop/dominio.ts` (Betinhos-Sistema, `develop`), portada para Rust com os mesmos casos de teste | Não reinventar; os dois lados avisam igual | Pedido |
| 11/12/2026 16:48 | Nada escreve no Dataverse; nenhum token ou segredo no repo | Limite do pedido | Pedido |
| 11/12/2026 16:48 | Assumi: "categoria Betinhos" = os avisos saem como toast do Windows com um AppUserModelID próprio ("Betinhos"), e o sino e os pop-ups próprios já agrupam por app | O RenanDock não tem categorias; agrupa por programa (`rf_win::toasts::group`). Reaproveita `toast_post.rs`, sino, pop-ups e regras por app | Claude (assumido) |
| 12/12/2026 19:57 | Só a conta do Renan usa (sem onboarding nem distribuição para terceiros) | Uso pessoal | Renan (card) |
| 12/12/2026 19:57 | Seletor de ambiente em Configurações > Betinhos, padrão PROD (só leitura); DEV para teste | Avisos reais no dia a dia, DEV para provar | Renan (card) |
| 12/12/2026 19:57 | Com uma janela do Sistema aberta, o RenanDock não avisa (só avança a marca d'água) | Evita aviso duplicado | Renan (card) |
| 12/12/2026 19:57 | Client id do login: pendente; Renan perguntou por que precisa | Explicado na conversa; nova pergunta no card | pendente |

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
