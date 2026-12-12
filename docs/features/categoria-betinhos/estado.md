# Categoria Betinhos nas notificações

- Nível: 2 (integração nova com o Dataverse, login Microsoft no app, módulo novo; não cabe numa sessão)
- Etapa: 6 de 7 Verificar
- Próximo passo: teste real no notebook pela camada 3 da `verificar-betinhos` · com você
- Branch e PR: `t3/categoria-betinhos-notificacoes` · ainda não
- Protótipo: sem protótipo (o aviso usa o cartão que já existe; Configurações ganha só uma seção simples)
- Go: 12/12/2026 20:00 por Renan (card; 5 tarefas)
- PROD: não se aplica ao app (release automático no merge da `main`); o Dataverse PROD é só leitura
- Atualizado: 12/12/2026 20:50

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
| 12/12/2026 20:05 | Client id `51f81489-12ee-4a9e-aaae-a2591f45987d` (público da Microsoft), o mesmo dos 33 scripts do repo do Sistema | Já funciona no tenant da Betinhos; nada a criar. Renan não quis decidir detalhe técnico | Claude (assumido, com evidência) |

## Tarefas e provas
| # | Tarefa | Depende de | Cenário (ação → resultado) | Prova | Nível | Resultado |
|---|---|---|---|---|---|---|
| 1 | Regra pura `crates/rf-app/src/betinhos/regra.rs` portada de `dominio.ts`, com os casos de `dominio.test.ts` (Sonnet) | — | 3, 5, 7 | testes no job `test` do CI | CI | passou (local `rustc --test` 32 testes; CI run 49041728288 verde) |
| 2 | Login OAuth PKCE + token DPAPI + cliente Dataverse só GET (`betinhos/auth.rs`, `dataverse.rs`) (Opus, segurança) | — | 4 | `check-windows.sh` + testes de URL e parsing no CI; login real no notebook | CI / notebook | CI verde; login real não provado (notebook) |
| 3 | Ciclo de 60 s, AUMID "Betinhos" em `toast_post.rs`, clique, silêncio com o Sistema aberto, estado em arquivo (Sonnet) | 1, 2 | 1, 2, 6 | testes no CI + `ui-proof.yml` com aviso de mentira (print do grupo Betinhos); teste do Ferry sem regressão | CI | CI verde; toast real e clique não provados (notebook) |
| 4 | Configurações > Betinhos: ambiente, Entrar/Sair, linha de estado (tela: emil-design-eng) (Sonnet) | 2, 3 | 4 | print no `ui-proof.yml` | CI | passou (print em `prints/depois-configuracoes-betinhos.png`) |
| 5 | `verificar-betinhos` (skill) e roteiro do teste real no notebook com DEV | 1–4 | 1–7 | notebook com login | notebook | skill criada; roteiro no notebook pendente |

## Revisão
- Opus (adversarial): 1 alto (ciclo morria com o processo principal) e 4 médios, todos corrigidos (`e14fb93d`).
- Simplificação: 2 passadas (`5d1881cb`, `318e48ca`).
- code-review high: 7 nits; corrigido o da tag repetida entre apps (`2e5c597b`); os outros 6 (fluxo de login e socket) ficam para o notebook.

## Ações críticas (só nível 3)
| # | Ação | Alvo real (ambiente, tabela, registros) | Simulação | Backup conferido | Plano de volta | Executada em |
|---|---|---|---|---|---|---|

## Pendências e fora de escopo
- Web Push (PR 2 do Sistema): quando existir servidor de push, rever se o RenanDock continua consultando o Dataverse.

## Retro
-
