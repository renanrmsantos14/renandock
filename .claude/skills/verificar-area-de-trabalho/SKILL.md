---
name: verificar-area-de-trabalho
description: Verifica a regra da área de trabalho do RenanDock (barra do Explorer oculta, borda do dock, monitor principal deixado ao registro do dock). Use ao mudar crates/rf-shellguard/src/tb*.rs, crates/rf-win/src/taskbar_hide.rs, taskbar_autohide.rs ou dock/system.rs.
---

# Verificar área de trabalho

Sintoma que não pode voltar: janela maximizada cobre o dock por segundos ou pisca (clique em Wi-Fi, volume, bateria, ou sozinha).

## 1. Testes puros (Linux, ~2 s; bloqueado na máquina local pelo hook de build pesado: use a sessão cloud ou o CI)
`rf-shellguard` não compila no Linux (crate `windows`). Monte uma crate de rascunho fora do repo (edition 2024, `[workspace]` vazio) cujo `src/lib.rs` inclui por `#[path]` os módulos `json, machine, messages, paths, statefile, sys, tbctl, tbfakes, tbmodel, tbwork` e, sob `#[cfg(test)]`, `tbctl_tests, tbedge_tests`; rode `cargo test --offline`. Só `paths::tests::host_order` pode falhar (é de Windows). A suíte completa roda no CI (`test`).

## 2. Prova real (notebook Windows, via delegate; usuário ausente ≥ 5 min)
Roteiro `C:\Users\Public\renandock-prova\medir-area.ps1` (sem janela):
- `-Cutucar`: 10 recálculos forçados do Explorer (faixa de 2 px no topo). Esperado: 0 ms com janela maximizada cobrindo o dock. Base 1.0.32: 14,3–14,7 s em 29 s.
- `-Wifi "x,y" -Volume "x,y" -Bateria "x,y"`: cliques nos painéis. Esperado: 0 ms.
- `%APPDATA%\renandock\renandock.log`: nenhuma linha `took the work area back`, `set too often` nem `did not give the primary monitor the work area wanted`. `not the one the dock's registration asks for` é a recuperação funcionando: uma vez é aceitável; seguida de `took the work area back` em série é falha.
- Sair do dock (WM_QUIT na thread principal, por PID): barra do Explorer volta e a área de trabalho original é restaurada.

## Casos de borda
- Faixa registrada DE NOVO depois de removida não conta para o Explorer (medido: 24,2 s cobertos). Só o registro feito na partida conta; por isso a borda não é tomada no monitor principal com ocultação automática.
- Não rodados em Windows real: segundo monitor, reinício do Explorer, suspender/retomar, mudança de posição ou `dock_reserve`. A rede é `LEFT_HOLD_MS` (1 s): área errada é reposta com o registro mantido; a borda só é tomada se o Explorer reservar faixa própria (`LEFT_WAIT_MS`, 8 s), e é devolvida quando ele deixa de reservar (`LEFT_RETRY_MS`).
- Build de teste sempre mostra FileVersion 1.0.32; confira pelo log e pelo comportamento.
- O Setup do Velopack (`renandock-win-Setup.exe --silent`) apaga TUDO em `%LOCALAPPDATA%\renandock` que não é dele, inclusive pastas `backup-*` e `download-*` (aconteceu em 08/12/2026). Backups e downloads de teste ficam fora dessa pasta (ex.: `C:\Users\Public\renandock-prova\`), e o Setup roda de fora dela.
- O Setup silencioso não reabre o dock: inicie `current\renandock.exe --dock` sem console.
- Guarda da barra (`renandock-shellguard.exe --beside-guard`): sem elevação, nasce filho do Explorer (`guard_proc.rs`), fora da árvore e do job do dock. Prova: o pai do guarda é o PID do `explorer.exe`; encerrar a árvore do dock pelo PID dele deixa o guarda vivo, e ele mostra a barra do Explorer. A linha `the guard could not be started under the shell` indica que caiu no caminho antigo (filho do dock). Teste de agente que inicia o dock deve iniciá-lo fora da própria sessão (WMI), senão o fim da sessão derruba o dock (11/12/2026).
