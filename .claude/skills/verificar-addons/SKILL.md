---
name: verificar-addons
description: "Verifica os add-ons do RenanDock: a lista addons.json (URL, tamanho e SHA-256 contra o release do GitHub), a página Configurações → Add-ons e o \"Gerenciador de Tarefas\" do dock abrindo o HyperTask (add-on instalado e opção ligada) ou o do Windows, também pelo Ctrl+Shift+Esc. Use após mudar addons.json, addons*.rs, hypertask.rs, hyperdownload.rs, dock/actions.rs, rf-win/src/dock/taskmgr.rs, rf-win/src/winkey/** ou shell/keylayer.rs."
---
# Verificar add-ons

## Preparar
- Regras puras: job `test` do CI (`addons::tests`, `hypertask::tests`, `dock::actions::tests`, `winkey::layer::tests` com `ctrl_shift_esc`, `shell::keylayer`).
- Página e HyperTask no Windows: prova de UI do CI (`tools/ui-proof/addons.ps1`, roda sozinha quando o diff toca a área) ou o notebook.
- Nunca mexer no `taskmgr.exe`, no HKLM nem no Image File Execution Options. O Ctrl+Shift+Esc é pego só pelo gancho de teclado do dock (`winkey`, regra 9), enquanto o dock roda: nada fica gravado no sistema.
- O Ctrl+Shift+Esc não se prova no CI: o gancho ignora tecla injetada (`SendInput`), então a prova é no notebook.

## Roteiro
1. **Lista:** para cada arquivo novo ou mudado no `addons.json`, baixar a URL e conferir `sha256sum` e o tamanho em bytes contra a entrada. O zip tem `<id>.exe` na raiz (`unzip -l`).
2. **CI:** `test` e `check-arm64` verdes no PR.
3. **Página Add-ons** (`renandock --settings=addons`, com `RENANDOCK_ADDONS_MANIFEST` apontando para o `addons.json` do branch):
   - sem o add-on instalado: a linha do HyperTask aparece com versão, licença e tamanho, e **sem** o cartão "Abrir HyperTask em vez do Gerenciador de Tarefas do Windows";
   - com o add-on instalado: o cartão aparece, desligado por padrão; ligar grava `hypertask_for_task_manager = true` no `settings.toml`.
4. **Dock, opção ligada e add-on instalado:** menu da ilha (clique direito no vidro vazio) → "Gerenciador de Tarefas", e menu de sistema do painel Iniciar → "Gerenciador de Tarefas": abre o HyperTask, sem janela de console. `Get-CimInstance Win32_Process -Filter "Name='hypertask.exe'"` mostra `--theme <tema> --lang <idioma>` na linha de comando; o tema segue o do RenanDock (trocar o tema no RenanDock muda o HyperTask aberto).
5. **Volta ao do Windows:** opção desligada → abre o `taskmgr`; opção ligada e add-on removido → abre o `taskmgr`.
6. **Ctrl+Shift+Esc (notebook):** opção ligada → abre o HyperTask e o `renandock.log` tem `keys: ready - ... Ctrl+Shift+Esc opens the dock's task manager` e `ctrl+shift+esc: the dock's task manager`; o layout do teclado não troca ao soltar Ctrl+Shift. Opção desligada, dock fechado ou janela elevada em primeiro plano → abre o `taskmgr` do Windows. Ctrl+Esc e Shift+Esc continuam como antes.
7. **Duplo clique rápido:** abre uma janela só (a trava do `TASK_MANAGER` e a instância única do HyperTask).

## Armadilhas
- O HyperTask lê `RUSTYFILES_CONFIG_DIR` (a pasta de configurações do RenanDock) e só usa `--theme` enquanto não há `settings.toml`; ao reabrir elevado ele perde a variável e cai no `--theme`.
- Memória: o HyperTask mediu ~132–138 MB de memória privada no notebook (o autor anuncia 58 MB).
