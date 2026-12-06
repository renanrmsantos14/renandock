# Menu Iniciar refeito do zero

- Nível: 2 (refazer do zero o painel Iniciar: ~5,7 mil linhas em `crates/rf-app/src/dock/start*.rs` e `crates/rf-win/src/dock/start*.rs`, pedido ainda vago)
- Etapa: 6 de 7 Revisar e verificar
- Próximo passo: QA no notebook (modo crescido e clique nas pastas) e ok do merge · Renan
- Branch e PR: t3/redesenhar-menu-iniciar-windows · https://github.com/renanrmsantos14/renandock/pull/29
- Protótipo: 3 variações mostradas em 05/12/2026 (A faixa de fixados, B mais usados automático, C sem apps) + estado digitando; escolhida B (`prototipo-b.html`)
- Go: 05/12/2026 17:31 por Renan (clique no card)
- PROD: ainda não
- Atualizado: 05/12/2026 19:05

## Antes (print de 05/12/2026)
- Busca em pílula no topo; "Fixado" com botão "Todos ›"; sem fixados, o texto de ajuda passa da borda e é cortado.
- Grande área vazia entre Fixado e Recomendados; vidro muito transparente, o conteúdo de trás aparece borrado.
- "Recomendados": 6 arquivos recentes em duas colunas, com data.
- Rodapé: foto e nome da conta, engrenagem (Configurações) e botão de energia.

## Decisões
| Data | Decisão | Por quê | Quem decidiu |
|---|---|---|---|
| 05/12/2026 | Escopo: repensar tudo (pode tirar, juntar ou criar seções) | Card de alinhamento | Renan |
| 05/12/2026 | Layout: busca primeiro (estilo Raycast/Spotlight, compacto) | Card de alinhamento | Renan |
| 05/12/2026 | Parte de baixo: só arquivos recentes | Card de alinhamento | Renan |
| 05/12/2026 | Vidro: transparência como hoje | Card de alinhamento | Renan |
| 05/12/2026 | Todos os apps: sem página própria, só pela busca | Menu compacto | Renan |
| 05/12/2026 | Seções novas: pastas rápidas, ações rápidas (energia visível), calculadora/comandos inline na busca | Card de alinhamento | Renan |
| 05/12/2026 | Conta, engrenagem e energia: rodapé enxuto | Card de alinhamento | Renan |
| 05/12/2026 | Fixados abaixo da busca: em aberto, decidir no protótipo (faixa de fixados, mais usados automáticos ou nada) | Renan: "não sei, vamos repensar" | Renan |
| 05/12/2026 | Protótipo B: faixa "Mais usados" automática, sem fixar | Escolha no card do protótipo | Renan |
| 05/12/2026 | Assumi: ranking reaproveita o contador de uso de `quick_search`; clique no dock passa a contar; sem uso, completa com os fixados do dock | Contador já existe com decaimento | Renan Code |
| 05/12/2026 | Assumi: sai "Fixar em Início"; `start-pins` fica no disco sem uso | Reversível, nada apagado | Renan Code |

## Tarefas e provas
| # | Tarefa | Depende de | Cenário (ação → resultado) | Prova | Nível | Resultado |
|---|---|---|---|---|---|---|
| 1 | Casca nova: busca no topo, conteúdo, rodapé enxuto com 4 ações de energia; sai página Todos e grade (`startpage`, `startkeys`, `start.rs`, `start_home.rs`, `start_row.rs`) | — | 1, 8, 9, 11 | testes `rf-win` no CI + print `menu-iniciar` | 4 | commit 331ea09f; CI verde (run 47567131237: test, check-arm64); print pendente (tarefa 6) |
| 2 | Faixa Mais usados (ranking do uso, fallback dock, desinstalado some) + dock conta cliques | 1 | 2, 3, 4 | testes de ranking no CI + print | 4 | commits 5abf158e + fix PANEL_W; CI verde (run 47568798869); print pendente (tarefa 6) |
| 3 | Pastas rápidas (Known Folders → renandock) | 1 | 5 | print + clique no notebook | 5 | commit 83e010ac; CI verde (run 47569774930); print pendente |
| 4 | Recentes enxutos (reuso `startrecent`) e resultado de conta em destaque | 1 | 6, 7 | print digitando `980 + 26,5%` | 4 | commit eb635b04; CI verde (run 47569774930); calc entrou no painel (antes só na busca rápida); print pendente |
| 5 | Limpeza: "Fixar em Início", `startpins`/`startdrag` órfãos, textos órfãos e novos nos locales | 2 | 10 | `cargo test` + `rg` sem órfãos no CI | 3 | commit 37ad6cb1 (−3,3 mil linhas) + chave sobrando corrigida em ddce011e; CI do PR #29 verde |
| 6 | Prova de UI: `tools/ui-proof/menu-iniciar.ps1` + regra no `ui-proof.yml` | 1 | 1–9 | prints comentados no PR | 4 | commit 74abbfab + ajustes (pipe `start`, semeadura sem BOM, `dock_start_grow = false`); UI proof 5ba06776 verde com 4 prints |

## Revisão (Sonnet, 05/12/2026)
- Corrigido (ddce011e): seta para o rodapé caía em Bloquear/Suspender (agora sempre na engrenagem); Esc e aviso não reajustavam a altura.
- Mantido pela spec: Tab chega a Bloquear e Suspender, que agem sem perguntar.
- Pendência: app desinstalado pode ficar até 5 min na faixa (`APPS_STALE`).

## Pendências e fora de escopo
- Com `dock_start_grow` ligado e o crescimento sem engatar (visto no runner), o painel fica com 720 px e vazio embaixo: conferir no notebook.
- Nomes longos na faixa saem com reticências ("Anaconda P…").
- Modo crescido (`dock_start_grow`) mantém 720 px fixos: a geometria de `grow.rs` depende disso.
- Lançar pelo menu de contexto do dock ou soltando arquivos no ícone não conta uso.
- Primeira abertura do painel cresce quando a leitura chega (pulo visível).
- A calculadora não aceita `%` (`calc.rs`); cenário 7 passou a usar `980 * 1,265`. Suporte a `%` fica fora de escopo.

## Retro
-
