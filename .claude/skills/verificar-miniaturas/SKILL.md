---
name: verificar-miniaturas
description: "Verifica as miniaturas de janela do dock (a prévia que abre ao passar o mouse num ícone) e o crescer/encolher do dock. Use após mudar hover_preview.rs, middle.rs ou thin.rs do dock, ou rf-win/src/dock/preview.rs, ou quando a miniatura piscar, travar ou entrar em loop."
---
# Verificar miniaturas do dock

## Preparar
- Regras puras: job `test` do CI (`dock::preview::tests`). O resto só no notebook Windows, com um app maximizado (dock fino) e `dock_hover_previews = true`.

## Roteiro
1. Mouse num app aberto → a miniatura abre; entrar nela → continua aberta; sair de tudo → fecha em ~0,3 s.
2. **Loop:** com a miniatura aberta, sair por cima (para outro monitor, se houver) e parar. Amostrar por 10 s a janela do dock: `IsWindowVisible` da miniatura fica `False` e a borda esquerda do vidro não muda. Antes da correção abria e fechava a cada ~0,8 s.
3. Sair por cima e voltar ao mesmo ícone → a miniatura abre de novo.
4. Ampliação "Cheia": metade de fora do primeiro e do último ícone → a miniatura abre e fica.
5. Dock em todos os monitores: sair de um dock por cima e parar num ícone do outro → a miniatura do segundo não fecha sozinha.
6. Clique no ícone fecha a miniatura; clique no cartão traz a janela.

## Armadilha
O toolkit julga o hover pela última posição que recebeu; saída por cima da janela do dock não é avisada. Todo "entrou no ícone" precisa ser conferido com o cursor real (`MiddleIsland::pointer_is_here`).
