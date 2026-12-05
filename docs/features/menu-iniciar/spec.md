# Spec: menu Iniciar refeito (busca primeiro, mais usados)

## Objetivo
O painel que abre no logo do dock vira um lançador compacto: busca grande no topo, os 8 apps mais usados (sem fixar nada), pastas rápidas, arquivos recentes e um rodapé enxuto com energia direta. Referência visual: variação B do protótipo de 05/12/2026 (`prototipo-b.html`).

## Fora de escopo
- Vidro/transparência (fica como hoje).
- Busca em si (`quick_search`, `search_pipe`, painel de detalhe `start_pane.rs`): só muda onde aparece.
- Apagar `start-pins` do disco: o arquivo fica, só deixa de ser lido pelo painel.

## Cenários de aceite (ação → resultado)
1. Clicar no logo do dock → painel abre com busca no topo e foco nela; sem a página "Todos", sem a grade de 6×3.
2. Abrir apps pelo menu, pela busca ou pelo dock → a faixa "Mais usados" mostra os 8 apps de maior peso de uso (contagem que decai com semanas sem uso), em uma linha, sem cortar texto.
3. Primeiro uso, menos de 8 apps com uso → a faixa completa com os apps fixados no dock; com zero, mostra uma linha curta que cabe na largura.
4. App desinstalado → some da faixa na próxima abertura.
5. Clicar em Downloads, Documentos, Área de trabalho ou Imagens → abre a pasta no renandock e fecha o painel.
6. "Recentes" → até 6 arquivos em duas colunas, nome com reticências, data; `dock_start_recommended = false` esconde a seção.
7. Digitar `980 * 1,265` → primeira linha com o resultado grande, Enter copia; abaixo, apps e comandos que casam.
8. Rodapé: conta, engrenagem (Configurações do Windows), Bloquear, Suspender, Reiniciar, Desligar. Reiniciar e Desligar pedem "Tem certeza?" dentro do painel, como hoje.
9. Teclado: setas percorrem faixa → pastas → recentes → rodapé; Tab segue a ordem da tela; Esc limpa a busca e depois fecha.
10. Botão direito num app (faixa ou resultado) → o menu não oferece mais "Fixar em Início".
11. Modo crescido (`dock_start_grow`): a busca fica na linha da ilha, embaixo; o resto do conteúdo fica na mesma ordem, acima dela.

## Dados
- Uso: o store que já existe em `quick_search` (`remember`, `boost`, `quicksearch-usage.json`), filtrado em `Target::App`. Novo: o clique em app no dock também chama `remember`.
- Pastas: Known Folders do Windows (Downloads, Documents, Desktop, Pictures).
- Sem schema, sem Dataverse, sem PROD.

## Dependentes do que muda
- `rf_win::dock::startpage` (geometria, `Page::AllApps`, `home_layout`), `startkeys`, `startlist`, `startpins`, `startdrag` e seus 118 testes: reescritos ou removidos junto.
- `ctx_menu.rs` e `dock/app_menu.rs` ("Fixar em Início"), `dock/pins.rs` em `rf-win`.
- Locales (`crates/rf-app/locales/*.json`): textos novos e órfãos.
- `ui-proof.yml`: cenário novo `menu-iniciar`.

## Irreversível
Nada. Tudo volta com revert do PR; os arquivos de fixados e uso no disco não são apagados.
