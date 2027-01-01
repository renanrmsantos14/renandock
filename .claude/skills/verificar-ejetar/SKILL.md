---
name: verificar-ejetar
description: "Verifica que pendrive, cartão e câmera são ejetados com o RenanDock aberto. Use após mudar rf-win/src/removal.rs, rf-win/src/volume.rs ou release_drive, ou quando o Windows disser que a unidade 'está em uso'."
---
# Verificar ejeção de unidades

## Preparar
- Job `test` do CI: `removal::tests` cria um disco virtual FAT32 (pede administrador, por isso só roda lá) e trava o volume como o "Ejetar" do Explorer faz. O controle do mesmo teste mostra que uma única raiz aberta recusa a trava.
- No notebook, sem administrador: um ISO montado com `Mount-DiskImage` prova só que o aviso de trava chega ao app. A trava em si dá "Acesso negado" no ISO mesmo sem o módulo; para ela, use disco virtual (administrador) ou unidade física.

## Roteiro
1. Com o RenanDock em segundo plano, conectar um pendrive, cartão ou câmera e esperar 5 s → Explorer > Ejetar → sai sem "está em uso no momento".
2. Com uma aba do RenanDock aberta na unidade → ejetar pelo Explorer → a aba vai para o Início e a unidade sai.
3. Ejetar pela barra lateral e pelo painel do dock → mesma coisa.
4. Arquivo da unidade aberto em outro programa → o Windows recusa; depois de fechar o arquivo, ejetar funciona.

## Armadilha
Cartão e câmera não geram `DBT_DEVICEQUERYREMOVE` no "Ejetar": o Explorer trava o volume, e qualquer handle aberto, mesmo com acesso 0 na raiz, recusa a trava. Não mantenha handle aberto na unidade: o registro de `RegisterDeviceNotification` sobrevive ao fechamento dele e é desfeito no aviso de trava. Num disco virtual recém-criado, outro programa pode segurar o volume por um tempo: meça antes a trava sem o módulo.
