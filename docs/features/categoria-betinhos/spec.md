# Spec: avisos do Sistema Betinhos no RenanDock

## Objetivo
Com o Sistema Betinhos fechado, o Renan recebe pelo RenanDock, num grupo "Betinhos" do sino e dos pop-ups, os mesmos avisos que o Sistema mostra no Windows. O clique abre o Sistema na OS ou no Planner.

## Fora de escopo
- Escrever no Dataverse (nem marcar como lido).
- Outras pessoas além do Renan (sem onboarding, sem distribuição para terceiros).
- Web Push (PR 2 do Sistema): sem servidor de push, o RenanDock consulta o Dataverse direto.
- Abrir o Sistema por clique com o RenanDock fechado (sem ativador COM, como os toasts do Ferry).

## Como funciona
1. **Login:** OAuth 2.0 com PKCE no navegador padrão (redirect em `http://localhost:<porta livre>`), com o client id público `51f81489-12ee-4a9e-aaae-a2591f45987d`, o mesmo dos 33 scripts PowerShell do repositório do Sistema. Escopo `https://<org>.crm2.dynamics.com/user_impersonation offline_access`. O refresh token fica cifrado com DPAPI (usuário atual) num arquivo em `%APPDATA%`, fora de `%LOCALAPPDATA%\renandock`, que o setup do Velopack apaga. Não há segredo no repo.
2. **Ambiente:** seletor em Configurações > Betinhos: PROD `https://orgf261ae8e.crm2.dynamics.com` (padrão, só GET) ou DEV `https://org23b93544.crm2.dynamics.com`. Trocar de ambiente zera a marca e os ids avisados daquele ambiente.
3. **Regra:** cópia de `apps/shell/src/app/notificacoesDesktop/dominio.ts` e `useNotificacoesDesktop.ts` (Betinhos-Sistema, `develop`, PR #1200):
   - `WhoAmI`, depois `cr40f_funcionarioses` (`_cr40f_usuariodataverse_value eq <usuário> and statecode eq 0`).
   - `appnotifications` do usuário (`_ownerid_value`), `createdon gt` (marca − 2 min), títulos exatos: SERVIÇO EMERGENCIAL, INCLUSÃO DO DIA POSTERIOR, Serviço sem motorista designado, Serviço não visualizado pelo motorista, Você foi mencionado; ou `startswith(title,'Nova tarefa:')`. `$top=50`.
   - `cr40f_plannernotificacaos` do funcionário (`_cr40f_destinatario_value`), `statecode eq 0`, `cr40f_lidoem eq null`, tipos `quote_urgent` e `completion_request`.
   - Marca d'água por fonte, ids avisados (até 200) e deduplicação igual à do Sistema. Primeira execução só grava a marca. Aviso com mais de 15 min é descartado. No máximo 5 por ciclo, e o excedente vira "Mais N avisos". Ciclo de 60 s, sem sobrepor.
   - Destino: menção e "Nova tarefa:" vão para `#/planner`; Planner com tarefa ou cotação, para o link direto; o resto, para `#/geral?q=OS-…` (ou `#/geral`).
4. **Aviso:** toast do Windows por `crates/rf-win/src/toast_post.rs` com um AppUserModelID próprio (`RenanDock.Betinhos`, DisplayName "Betinhos", registrado em `HKCU\Software\Classes\AppUserModelId`). Assim o sino, os pop-ups próprios e as regras por app o tratam como o programa "Betinhos". Os textos nunca vão para o log.
5. **Clique:** abre `<org>/WebResources/cr40f_SistemaBetinhos.html<destino>` no navegador padrão (inferência: a PWA instalada captura o link se "abrir links no app" estiver ligado; a confirmar no notebook).
6. **Sistema aberto:** se houver uma janela visível cujo título é o do Sistema, o ciclo avança a marca e os avisados, mas não mostra nada.
7. **Estado:** uma linha em Configurações > Betinhos ("Conectado como … · PROD", "Login expirado · Entrar", "Sem rede · tentando de novo", "Desligado"). Quando o login expira, sai um único toast "Betinhos: entre de novo". Erro de rede ou 5xx: silêncio e nova tentativa no próximo ciclo.

## Cenários de aceite
1. RenanDock aberto, Sistema fechado, DEV: gravar uma appnotification "SERVIÇO EMERGENCIAL" com "OS-123" no corpo → em até ~60 s aparece o aviso no grupo Betinhos.
2. Clicar no aviso → o Sistema abre em `#/geral?q=OS-123`; num aviso "Nova tarefa: …", abre em `#/planner`.
3. Aviso com mais de 15 min, ou já avisado → não aparece, nem depois de reiniciar o RenanDock.
4. Refresh token revogado ou sem rede → sem crash; a linha de estado mostra o motivo e "Entrar" refaz o login.
5. Mais de 5 avisos novos num ciclo → 4 avisos + "Mais N avisos".
6. Sistema aberto → nenhum aviso do RenanDock, e ao fechar o Sistema os antigos não reaparecem.
7. Primeira execução com histórico no Dataverse → nenhum aviso antigo.

## Dependências do que muda
- `toast_post.rs` ganha um AUMID por chamada (hoje o Ferry passa `installer::APP_ID`). O Ferry é dependente e continua igual (cenário de regressão no teste existente).
- Configurações: seção nova; nada existente muda.

## Irreversível
Nada. Desligar a seção remove o AUMID do registro e o arquivo do token.
