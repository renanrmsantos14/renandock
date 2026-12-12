# Prova de UI: notificações próprias do dock (pop-ups, menu ⋯, aparência, posição, Configurações > Notificações, registro dos banners).
# Chamado por .github/workflows/ui-proof.yml com $env:OUT (prints e logs) e $env:RENANDOCK_CONFIG_DIR. Salvo em UTF-8 com BOM.
$ErrorActionPreference = 'Continue'
New-Item -ItemType Directory -Force $env:OUT, $env:RENANDOCK_CONFIG_DIR | Out-Null
$exe = Resolve-Path target\debug\renandock.exe
$say = Resolve-Path target\debug\examples\dock_say.exe
$probe = Resolve-Path target\debug\examples\toasts_probe.exe
$key = 'HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings'
$ps = '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe'

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text; using System.Collections.Generic;
public static class W {
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  // os atalhos globais (RegisterHotKey) também respondem a teclas sintéticas: desce na ordem dada e solta na ordem inversa
  public static void Chord(byte[] vks) { foreach (var k in vks) keybd_event(k, 0, 0, UIntPtr.Zero); System.Threading.Thread.Sleep(120); for (int i = vks.Length - 1; i >= 0; i--) keybd_event(vks[i], 0, 2, UIntPtr.Zero); }
  public static void Click(int x, int y) { SetCursorPos(x, y); System.Threading.Thread.Sleep(120); mouse_event(2, 0, 0, 0, UIntPtr.Zero); mouse_event(4, 0, 0, 0, UIntPtr.Zero); }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  public static List<int[]> Rects(uint want) {
    var o = new List<int[]>();
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p);
      if (p == want && IsWindowVisible(h)) { RECT r; GetWindowRect(h, out r); o.Add(new[] { r.L, r.T, r.R, r.B }); }
      return true; }, IntPtr.Zero);
    return o;
  }
}
'@
[W]::SetProcessDPIAware() | Out-Null

function Shot($name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $bmp.Save("$env:OUT\$name.png", [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $bmp.Dispose()
  "shot $name ($($b.Width)x$($b.Height))"
}
# (não "Reg": a função esconderia o reg.exe e chamaria a si mesma)
function Snap($name) { reg.exe query $key /s > "$env:OUT\reg-$name.txt" 2>&1; "reg $name" }
# (este arquivo é UTF-8 com BOM: o PowerShell 5.1 já lê os acentos certos)
function Fix($s) { $s }
function Toast($title, $body) {
  $title = Fix $title; $body = Fix $body
  [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null
  $x = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02)
  $t = $x.GetElementsByTagName('text')
  $t.Item(0).AppendChild($x.CreateTextNode($title)) > $null
  $t.Item(1).AppendChild($x.CreateTextNode($body)) > $null
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($ps).Show([Windows.UI.Notifications.ToastNotification]::new($x))
  "toast $title"
}
function Dock { Start-Process $exe -ArgumentList '--dock' -NoNewWindow -PassThru -RedirectStandardError "$env:OUT\dock-$((Get-Date).ToString('HHmmss')).log" }
function Stop-Dock { & $say stop; Start-Sleep 4 }
function Windows($p) { [W]::Rects($p.Id) | ForEach-Object { $_ -join ',' } }
# o cartão (janela nova do dock) que está debaixo do mouse: o cartão cresce quando o menu abre, então o retângulo é lido de novo
function Under-Mouse($p, $base) {
  $m = [System.Windows.Forms.Cursor]::Position
  [W]::Rects($p.Id) | Where-Object { $base -notcontains ($_ -join ',') -and $_[0] -le $m.X -and $m.X -le $_[2] -and $_[1] -le $m.Y -and $m.Y -le $_[3] } | Select-Object -First 1
}
# o push roda o essencial; o completo (posições, processo morto, registro de volta) fica para o botão com "completo"
$full = $env:UI_PROOF_FULL -eq '1'
# espera a 1ª janela visível do processo (o dock de pé) em vez de uma pausa fixa; mais 3 s para ele calar os banners
function Wait-Up($p, $secs) {
  $end = (Get-Date).AddSeconds($secs)
  while ((Get-Date) -lt $end -and -not [W]::Rects($p.Id)) { Start-Sleep -Milliseconds 250 }
  Start-Sleep 3
}

# acesso às notificações (o que a pessoa liga em Privacidade > Notificações)
$cs = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\userNotificationListener'
New-Item -Force $cs, "$cs\NonPackaged" | Out-Null
Set-ItemProperty $cs Value Allow; Set-ItemProperty "$cs\NonPackaged" Value Allow
& $probe > "$env:OUT\toasts-probe.txt" 2>&1

# o PowerShell já notificou uma vez (a chave dele existe antes de o dock abrir)
Toast 'Aquecimento' 'primeira notificação do PowerShell'; Start-Sleep 3
Shot '00-pop-up-do-windows'
Snap '1-antes'

@"
language = "pt-BR"
dock_own_notifications = true
dock_own_popups = true
"@ | Set-Content -Encoding UTF8 "$env:RENANDOCK_CONFIG_DIR\settings.toml"

$d = Dock; Wait-Up $d 15
Shot '01-dock-ligado'
Snap '2-ligado'
Copy-Item "$env:RENANDOCK_CONFIG_DIR\banners.json" "$env:OUT\banners-ligado.json" -ErrorAction SilentlyContinue

# espera uma janela nova do dock (o cartão) por até $secs s; devolve o retângulo
function Wait-Card($p, $base, $secs) {
  $end = (Get-Date).AddSeconds($secs)
  while ((Get-Date) -lt $end) {
    $new = [W]::Rects($p.Id) | Where-Object { $base -notcontains ($_ -join ',') }
    if ($new) { "cartão em $((Get-Date).ToString('HH:mm:ss.fff')): $(($new | % { $_ -join ',' }) -join ' ')" | Write-Host; return ,($new | Select-Object -First 1) }
    Start-Sleep -Milliseconds 200
  }
  Write-Host "nenhum cartão em $secs s"; $null
}
$base = Windows $d
Toast 'Reunião às 14h' 'Pauta em anexo. Confirme presença.'
$c = Wait-Card $d $base 10
Start-Sleep -Milliseconds 600
Shot '02-cartao-simples'
Start-Sleep 6
Shot '03-cartao-sumiu'
"janelas: $(Windows $d)"

$base = Windows $d
Toast 'Mensagem 1' 'Primeira de três'
$c = Wait-Card $d $base 10
Toast 'Mensagem 2' 'Segunda de três'; Start-Sleep -Milliseconds 700
Toast 'Mensagem 3' 'Terceira de três'; Start-Sleep -Milliseconds 1500
Shot '04-cartoes-empilhados'
"janelas: $(Windows $d)"
$r = [W]::Rects($d.Id) | Where-Object { $base -notcontains ($_ -join ',') } | Select-Object -First 1
if ($r) {
  [W]::SetCursorPos([int](($r[0] + $r[2]) / 2), [int](($r[1] + $r[3]) / 2)) | Out-Null
  Start-Sleep 2
  Shot '05-mouse-em-cima-depois-de-8s'
  # a faixa de ícones do canto (só com o mouse em cima, sobreposta à linha do título), da direita para a esquerda: margem 14, x 18,
  # vão 4, "⋯" 18, vão 4, adiar 18, vão 4, copiar 18; a linha do título fica a 12 + 9 do topo. Só o "⋯" abre o menu; o mouse em
  # cima sozinho não abre. O menu cresce a janela, então o retângulo do cartão é lido de novo (o mouse continua dentro dele).
  $mx = $r[2] - 14 - 18 - 4 - 9; $my = $r[1] + 12 + 9
  [W]::Click($mx, $my); Start-Sleep 1
  Shot '05b-menu-aberto'
  $m = Under-Mouse $d $base
  if ($m) { [W]::Click($m[2] - 14 - 18 - 4 - 9, $m[1] + 12 + 9); Start-Sleep 1 }
  Shot '05c-menu-fechado-de-novo'
  [W]::SetCursorPos(5, 5) | Out-Null
  if ($full) { Start-Sleep 8; Shot '06-mouse-fora-depois-de-8s' }
}
& $probe > "$env:OUT\toasts-probe-depois.txt" 2>&1

# leitor rico (banco de notificações do Windows): uma notificação com imagem, resposta, botões, tag e argumento de abertura, outra
# com progresso; a sonda diz o que o banco deu a mais e se o Id do banco é o id do leitor. Saída no log (são notificações de teste).
function Rich($xml, $tag, $group) {
  [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] > $null
  $x = New-Object Windows.Data.Xml.Dom.XmlDocument
  $x.LoadXml($xml)
  $t = [Windows.UI.Notifications.ToastNotification]::new($x)
  $t.Tag = $tag; $t.Group = $group
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($ps).Show($t)
  Start-Sleep 3
}
$foto = "$env:OUT\foto.png"
$bmp = New-Object System.Drawing.Bitmap 96, 96
$g = [System.Drawing.Graphics]::FromImage($bmp); $g.Clear([System.Drawing.Color]::OrangeRed); $g.Dispose()
$bmp.Save($foto, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
$src = 'file:///' + ($foto -replace '\\', '/')
Rich "<toast launch=`"conversa=42&amp;mensagem=7`" activationType=`"foreground`"><visual><binding template=`"ToastGeneric`"><text>Ana Souza</text><text>Segue a foto do carro</text><text placement=`"attribution`">via Teste</text><image placement=`"appLogoOverride`" hint-crop=`"circle`" src=`"$src`"/><image placement=`"hero`" src=`"$src`"/><image src=`"$src`"/></binding></visual><actions><input id=`"resposta`" type=`"text`" placeHolderContent=`"Responder`"/><action content=`"Enviar`" arguments=`"acao=responder`" activationType=`"background`" hint-inputId=`"resposta`"/><action content=`"Abrir site`" arguments=`"https://example.com/x`" activationType=`"protocol`"/><action content=`"Arquivar`" arguments=`"acao=arquivar`" activationType=`"background`"/></actions></toast>" 'c1' 'g1'
Rich '<toast><visual><binding template="ToastGeneric"><text>Baixando</text><progress title="arquivo.zip" value="0.4" valueStringOverride="40%" status="Baixando..."/></binding></visual></toast>' 'p1' 'g2'
$env:RF_TOASTS_PROBE_FULL = '1'
& $probe > "$env:OUT\toasts-probe-rico.txt" 2>&1
'--- sonda: leitor rico'; Get-Content "$env:OUT\toasts-probe-rico.txt"
# sem o banco (pasta vazia no lugar da %LOCALAPPDATA%): a sonda segue lendo pelo leitor de sempre
$real = $env:LOCALAPPDATA
$env:LOCALAPPDATA = "$env:OUT\sem-banco"; New-Item -ItemType Directory -Force $env:LOCALAPPDATA | Out-Null
& $probe > "$env:OUT\toasts-probe-sem-banco.txt" 2>&1
$env:LOCALAPPDATA = $real; Remove-Item Env:RF_TOASTS_PROBE_FULL
'--- sonda: sem o banco'; Get-Content "$env:OUT\toasts-probe-sem-banco.txt"

# conversa agrupada: 4 notificações do mesmo app com o mesmo título viram um cartão com "+3" e a setinha ⌄; a setinha abre as anteriores
# (a mais nova embaixo) e fecha de novo. Posições (px, escala 100% do runner) a partir do retângulo do cartão: linha do título a
# 12 + 9 do topo; com o mouse em cima a faixa do canto cobre a hora e leva, da esquerda: pílula +N, setinha (18), copiar, adiar, "⋯",
# x (18 cada, vãos de 4, margem 14): o centro da setinha fica a 14 + 4 * (18 + 4) + 9 da borda direita do cartão.
$arrow = 14 + 4 * (18 + 4) + 9
Start-Sleep 7
$base = Windows $d
Toast 'Conversa agrupada' 'Mensagem 1 de 4'
$c = Wait-Card $d $base 10
foreach ($i in 2..4) { Start-Sleep -Milliseconds 800; Toast 'Conversa agrupada' "Mensagem $i de 4" }
Start-Sleep -Milliseconds 1500
Shot 'agrupado-recolhido'
"agrupado, janelas: $(Windows $d)"
$r = [W]::Rects($d.Id) | Where-Object { $base -notcontains ($_ -join ',') } | Select-Object -First 1
if ($r) {
  [W]::SetCursorPos([int](($r[0] + $r[2]) / 2), [int](($r[1] + $r[3]) / 2)) | Out-Null
  Start-Sleep 1
  Shot 'agrupado-hover'
  [W]::Click($r[2] - $arrow, $r[1] + 12 + 9); Start-Sleep 1
  Shot 'agrupado-expandido'
  # (a janela cresceu: a linha do título subiu junto com o topo dela)
  $r = [W]::Rects($d.Id) | Where-Object { $base -notcontains ($_ -join ',') } | Select-Object -First 1
  "agrupado expandido, janelas: $(Windows $d)"
  if ($r) {
    [W]::Click($r[2] - $arrow, $r[1] + 12 + 9); Start-Sleep 1
    Shot 'agrupado-recolhido-de-novo'
  }
  [W]::SetCursorPos(5, 5) | Out-Null
}

# a mesma tag e grupo trocam o texto no lugar (sem cartão novo nem "+1"); retirada pelo app (History.Remove) tira o cartão
Start-Sleep 7
$base = Windows $d
Rich '<toast><visual><binding template="ToastGeneric"><text>Entrega 118</text><text>Motorista a caminho</text></binding></visual></toast>' 'entrega' 'pedidos'
$c = Wait-Card $d $base 10
Rich '<toast><visual><binding template="ToastGeneric"><text>Entrega 118</text><text>Motorista chegou ao local</text></binding></visual></toast>' 'entrega' 'pedidos'
Shot 'atualizado-no-lugar'
"atualizado, janelas: $(Windows $d)"
$r = [W]::Rects($d.Id) | Where-Object { $base -notcontains ($_ -join ',') } | Select-Object -First 1
# (o mouse em cima para o relógio do cartão: só a retirada pode tirá-lo agora)
if ($r) { [W]::SetCursorPos([int](($r[0] + $r[2]) / 2), [int](($r[1] + $r[3]) / 2)) | Out-Null }
Start-Sleep 1
[Windows.UI.Notifications.ToastNotificationManager]::History.Remove('entrega', 'pedidos', $ps)
Start-Sleep 4
Shot 'retirada'
"retirada, janelas: $(Windows $d)"
[W]::SetCursorPos(5, 5) | Out-Null

# conteúdo rico no cartão (cenário 10): imagem em arquivo local vira miniatura à direita do texto; <progress> vira uma barra fina sob o
# texto, que acompanha a troca no lugar (mesma tag e grupo). O PNG é gerado aqui, em pasta temporária; textos são dados de teste.
Start-Sleep 7
[W]::SetCursorPos(5, 5) | Out-Null
$pasta = Join-Path ([System.IO.Path]::GetTempPath()) 'rf-prova-imagem'
New-Item -ItemType Directory -Force $pasta | Out-Null
$mini = Join-Path $pasta 'miniatura.png'
$bmp = New-Object System.Drawing.Bitmap 64, 64
$g = [System.Drawing.Graphics]::FromImage($bmp); $g.Clear([System.Drawing.Color]::SteelBlue)
$g.FillEllipse([System.Drawing.Brushes]::Gold, 14, 14, 36, 36); $g.Dispose()
$bmp.Save($mini, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
$srcMini = 'file:///' + ($mini -replace '\\', '/')
$base = Windows $d
Rich "<toast><visual><binding template=`"ToastGeneric`"><text>Carla Dias</text><text>Veja a foto que tirei agora</text><image src=`"$srcMini`"/></binding></visual></toast>" 'foto1' 'imagens'
$c = Wait-Card $d $base 10
Start-Sleep -Milliseconds 400
Shot 'imagem-miniatura'
"imagem, janelas: $(Windows $d)"
Start-Sleep 7
$base = Windows $d
Rich '<toast><visual><binding template="ToastGeneric"><text>Baixando relatorio.zip</text><text>Em andamento</text><progress value="0.3" status="Baixando..."/></binding></visual></toast>' 'baixa' 'transferencias'
$c = Wait-Card $d $base 10
Start-Sleep -Milliseconds 300
Shot 'progresso-30'
"progresso 30, janelas: $(Windows $d)"
Rich '<toast><visual><binding template="ToastGeneric"><text>Baixando relatorio.zip</text><text>Em andamento</text><progress value="0.8" status="Baixando..."/></binding></visual></toast>' 'baixa' 'transferencias'
Shot 'progresso-80'
"progresso 80, janelas: $(Windows $d)"
Remove-Item -Recurse -Force $pasta -ErrorAction SilentlyContinue

# cartão A: os ícones do canto só aparecem com o mouse em cima; copiar leva o código; o menu ⋯ silencia o app por 1 h (a regra do app
# volta depois). Roda depois dos blocos do mesmo dock (o silenciamento é do PowerShell, que posta todos os testes) e termina com o dock
# reiniciado em config limpa. O texto "Seu código é 482913" e o que o log mostra são dados de teste.
Start-Sleep 7
[W]::SetCursorPos(5, 5) | Out-Null
$base = Windows $d
Toast 'Verificação' 'Seu código é 482913'
$c = Wait-Card $d $base 10
Start-Sleep -Milliseconds 800
$r = [W]::Rects($d.Id) | Where-Object { $base -notcontains ($_ -join ',') } | Select-Object -First 1
Shot 'canto-sem-hover'
if ($r) {
  [W]::SetCursorPos([int](($r[0] + $r[2]) / 2), [int](($r[1] + $r[3]) / 2)) | Out-Null
  Start-Sleep -Milliseconds 1200
  Shot 'canto-hover'
  # copiar: o primeiro ícone da faixa, à esquerda do adiar (centro a 14 + 3 * (18 + 4) + 9 da borda direita)
  [W]::Click($r[2] - 14 - 3 * (18 + 4) - 9, $r[1] + 12 + 9); Start-Sleep -Milliseconds 150
  Shot 'copiado'
  "clipboard: $(Get-Clipboard)"
  "cartão depois de copiar, janelas: $(Windows $d)"
  Start-Sleep -Milliseconds 1200
  # o menu ⋯, e dentro dele "Silenciar … por 1 h" (a 1ª entrada: a janela cresceu para baixo, o menu fica nos últimos 120 px dela,
  # com 4 de margem e 24 por entrada, então a 1ª entrada tem o centro a 120 - 4 - 12 = 104 px da borda de baixo)
  [W]::Click($r[2] - 14 - 18 - 4 - 9, $r[1] + 12 + 9); Start-Sleep 1
  Shot 'menu-acoes'
  $m = Under-Mouse $d $base
  "menu aberto, janela: $($m -join ',')"
  if ($m) {
    [W]::Click([int](($m[0] + $m[2]) / 2), $m[3] - 104)
    Start-Sleep 2
  }
}
[W]::SetCursorPos(5, 5) | Out-Null
$base = Windows $d
Toast 'Verificação' 'Outra mensagem, com o app silenciado'
$c = Wait-Card $d $base 5
Shot 'silenciado-sem-cartao'
"silenciado, janelas: $(Windows $d)"
"settings (silenciamento; só o AUMID e a hora em segundos Unix):"
Get-Content "$env:RENANDOCK_CONFIG_DIR\settings.toml" | Select-String -Pattern 'notif_muted_until' -Context 0, 2 | ForEach-Object { $_.ToString() }
# config limpa de volta (sem o silenciamento) e o dock de pé para o resto da prova
Stop-Dock
@"
language = "pt-BR"
dock_own_notifications = true
dock_own_popups = true
"@ | Set-Content -Encoding UTF8 "$env:RENANDOCK_CONFIG_DIR\settings.toml"
# adiar (cenário 7): a duração do adiamento é de 1 h; a env RENANDOCK_SNOOZE_SECS (lida uma vez, na partida do dock) a troca por 8 s para
# esta prova. O dock sobe de novo com ela e a env sai antes do próximo reinício. O texto da notificação é dado de teste.
$env:RENANDOCK_SNOOZE_SECS = '8'
$d = Dock; Wait-Up $d 12
[W]::SetCursorPos(5, 5) | Out-Null
$base = Windows $d
Toast 'Lembrete' 'Ligar para o cliente às 16h'
$c = Wait-Card $d $base 10
Start-Sleep -Milliseconds 800
$r = [W]::Rects($d.Id) | Where-Object { $base -notcontains ($_ -join ',') } | Select-Object -First 1
if ($r) {
  [W]::SetCursorPos([int](($r[0] + $r[2]) / 2), [int](($r[1] + $r[3]) / 2)) | Out-Null
  Start-Sleep -Milliseconds 1200
  Shot 'adiar-antes'
  # adiar: o segundo ícone da faixa (centro a 14 + 2 * (18 + 4) + 9 da borda direita); não abre o app
  [W]::Click($r[2] - 14 - 2 * (18 + 4) - 9, $r[1] + 12 + 9)
  $t0 = Get-Date
  [W]::SetCursorPos(5, 5) | Out-Null
  Start-Sleep 2
  Shot 'adiado-sumiu'
  "adiado, janelas: $(Windows $d)"
  $base = Windows $d
  $back = Wait-Card $d $base 14
  "voltou $([int]((Get-Date) - $t0).TotalSeconds) s depois do clique (adiamento de 8 s): $($null -ne $back)"
  Start-Sleep -Milliseconds 800
  Shot 'adiado-voltou'
  # no sino, a adiada aparece como "adiada até HH:MM": adia de novo o cartão que voltou e abre o painel pelo sino do dock (o último
  # ícone da ilha da direita; a posição é a da tela de 1024x768 do runner). Se o clique errar, o print mostra e nada mais depende dele.
  $r2 = [W]::Rects($d.Id) | Where-Object { $base -notcontains ($_ -join ',') } | Select-Object -First 1
  if ($r2) {
    [W]::SetCursorPos([int](($r2[0] + $r2[2]) / 2), [int](($r2[1] + $r2[3]) / 2)) | Out-Null
    Start-Sleep -Milliseconds 1200
    [W]::Click($r2[2] - 14 - 2 * (18 + 4) - 9, $r2[1] + 12 + 9)
    Start-Sleep -Milliseconds 600
    [W]::Click(993, 694)
    Start-Sleep -Milliseconds 1500
    Shot 'sino-adiada'
    [W]::Click(993, 694)
    Start-Sleep -Milliseconds 800
    "sino aberto e fechado, janelas: $(Windows $d)"
  }
}
[W]::SetCursorPos(5, 5) | Out-Null
Remove-Item Env:RENANDOCK_SNOOZE_SECS

# atalho global (cenário 13): grava o atalho no settings.toml e reinicia o dock (ele também o acompanha sem reiniciar; o reinício só
# garante o registro antes do toast). Só se prova o "dispensar" (Shift + atalho): o "abrir" abriria um app por cima dos outros prints.
Stop-Dock
@"
language = "pt-BR"
dock_own_notifications = true
dock_own_popups = true
notif_hotkey = "ctrl-alt-n"
"@ | Set-Content -Encoding UTF8 "$env:RENANDOCK_CONFIG_DIR\settings.toml"
# (o bloco seguinte abre URIs renandock-prova:; o dock só abre esquemas fixos ou do pacote do app, mais este, lido na partida)
$env:RENANDOCK_PROOF_SCHEME = 'renandock-prova'
$d = Dock; Wait-Up $d 12
[W]::SetCursorPos(5, 5) | Out-Null
$base = Windows $d
Toast 'Atalho' 'Cartão para o atalho dispensar'
$c = Wait-Card $d $base 10
Start-Sleep -Milliseconds 800
$r = [W]::Rects($d.Id) | Where-Object { $base -notcontains ($_ -join ',') } | Select-Object -First 1
Shot 'atalho-cartao'
if ($r) {
  $antes = Windows $d
  # Ctrl + Alt + Shift + N: a variante com Shift do atalho (VK: Ctrl 0x11, Alt 0x12, Shift 0x10, N 0x4E)
  [W]::Chord([byte[]](0x11, 0x12, 0x10, 0x4E))
  Start-Sleep 2
  Shot 'atalho-dispensou'
  $depois = Windows $d
  "atalho dispensou: $(-not ($depois -contains ($r -join ',')))"
  "atalho janelas antes: $(@($antes).Count) depois: $(@($depois).Count)"
} else {
  Shot 'atalho-dispensou'
  "atalho dispensou: False (nenhum cartão apareceu)"
}

# abrir na conversa e botões do app (cenários 11 e 12): um protocolo de teste (renandock-prova:) em HKCU cujo comando grava um
# marcador em $env:OUT. O comando é um .vbs pelo wscript //B: nenhuma janela de terminal aparece; a URI chega como argumento, sem cmd.
$marca = "$env:OUT\protocolo-marcador.txt"
$vbs = "$env:OUT\protocolo-prova.vbs"
"Set f = CreateObject(`"Scripting.FileSystemObject`").CreateTextFile(`"$marca`", True)`r`nf.WriteLine WScript.Arguments(0)`r`nf.Close" | Set-Content -Encoding ASCII $vbs
$proto = 'HKCU:\Software\Classes\renandock-prova'
New-Item -Force "$proto\shell\open\command" | Out-Null
Set-ItemProperty $proto '(default)' 'URL:RenanDock prova'
Set-ItemProperty $proto 'URL Protocol' ''
Set-ItemProperty "$proto\shell\open\command" '(default)' "`"$env:SystemRoot\System32\wscript.exe`" //B //Nologo `"$vbs`" `"%1`""
function Show-Xml($xml) {
  [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] > $null
  $x = New-Object Windows.Data.Xml.Dom.XmlDocument
  $x.LoadXml($xml)
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($ps).Show([Windows.UI.Notifications.ToastNotification]::new($x))
}
function Wait-File($p, $secs) {
  $end = (Get-Date).AddSeconds($secs)
  while ((Get-Date) -lt $end -and -not (Test-Path $p)) { Start-Sleep -Milliseconds 250 }
  Test-Path $p
}
[W]::SetCursorPos(5, 5) | Out-Null
Remove-Item -Force $marca -ErrorAction SilentlyContinue
$base = Windows $d
Show-Xml '<toast activationType="protocol" launch="renandock-prova:conversa-42"><visual><binding template="ToastGeneric"><text>Ana Souza</text><text>Abre na conversa 42</text></binding></visual></toast>'
$c = Wait-Card $d $base 10
Start-Sleep -Milliseconds 600
Shot 'abrir-protocolo'
$r = [W]::Rects($d.Id) | Where-Object { $base -notcontains ($_ -join ',') } | Select-Object -First 1
if ($r) {
  # no texto do corpo, longe da faixa do canto
  [W]::Click($r[0] + 80, $r[3] - 22)
  "protocolo abriu: $(Wait-File $marca 8)"
} else { "protocolo abriu: False (nenhum cartão apareceu)" }
[W]::SetCursorPos(5, 5) | Out-Null
Start-Sleep 2

# um botão de protocolo e um foreground (sem ativador COM no runner): só o de protocolo aparece no cartão aberto
Remove-Item -Force $marca -ErrorAction SilentlyContinue
$base = Windows $d
Show-Xml '<toast launch="conversa=7"><visual><binding template="ToastGeneric"><text>Pedido 7</text><text>Dois botões do app</text></binding></visual><actions><action content="Abrir pedido" arguments="renandock-prova:botao-7" activationType="protocol"/><action content="Arquivar" arguments="acao=arquivar" activationType="foreground"/></actions></toast>'
$c = Wait-Card $d $base 10
Start-Sleep -Milliseconds 600
$r = [W]::Rects($d.Id) | Where-Object { $base -notcontains ($_ -join ',') } | Select-Object -First 1
if ($r) {
  [W]::SetCursorPos([int](($r[0] + $r[2]) / 2), [int](($r[1] + $r[3]) / 2)) | Out-Null
  Start-Sleep -Milliseconds 1200
  # a seta de abrir: sem mensagens anteriores, é a primeira da faixa (x, ⋯, adiar, copiar e ela: 14 + 4 * (18 + 4) + 9 da direita)
  [W]::Click($r[2] - 14 - 4 * (18 + 4) - 9, $r[1] + 12 + 9)
  Start-Sleep 1
  Shot 'botoes-expandido'
  $m = Under-Mouse $d $base
  "botoes: cartão $($r -join ',') -> aberto $($m -join ',')"
  if ($m) {
    # a fileira de botões: 24 px, 8 px acima da borda de baixo; o único botão ocupa a largura entre as margens de 14
    [W]::Click([int](($m[0] + $m[2]) / 2), $m[3] - 8 - 12)
    "botao abriu: $(Wait-File $marca 8)"
  } else { "botao abriu: False (o cartão não abriu)" }
} else { "botao abriu: False (nenhum cartão apareceu)" }
[W]::SetCursorPos(5, 5) | Out-Null
Remove-Item -Recurse -Force $proto -ErrorAction SilentlyContinue
Remove-Item Env:RENANDOCK_PROOF_SCHEME -ErrorAction SilentlyContinue
Remove-Item -Force $vbs, $marca -ErrorAction SilentlyContinue

# estilo de pop-up aplicado fora do update: sem RefCell already borrowed ao criar o cartão
# cada notificação sai num cartão de vidro separado, com o vidro das ilhas do dock
foreach ($pl in $(if ($full) { 1, 2 } else { @() })) {
  Stop-Dock
  @"
language = "pt-BR"
dock_own_notifications = true
dock_own_popups = true
dock_popup_place = $pl
"@ | Set-Content -Encoding UTF8 "$env:RENANDOCK_CONFIG_DIR\settings.toml"
  $d = Dock; Wait-Up $d 12
  $base = Windows $d
  Toast "Canto $pl - 1" 'Primeira'
  $c = Wait-Card $d $base 10
  Toast "Canto $pl - 2" 'Segunda'; Start-Sleep -Milliseconds 700
  Toast "Canto $pl - 3" 'Terceira (a mais nova)'; Start-Sleep -Milliseconds 1500
  Shot "08-posicao-$pl"
  "posição $pl, janelas: $(Windows $d)"
  Start-Sleep 6
}

# a aparência escolhida em Configurações > Notificações: tamanho grande + tema escuro + até eu fechar + no máximo 2
Stop-Dock
@"
language = "pt-BR"
dock_own_notifications = true
dock_own_popups = true
dock_popup_size = 120
dock_popup_theme = 2
dock_popup_secs = 0
dock_popup_max = 2
"@ | Set-Content -Encoding UTF8 "$env:RENANDOCK_CONFIG_DIR\settings.toml"
$d = Dock; Wait-Up $d 12
$base = Windows $d
Toast 'Grande e escuro 1' 'Fica até fechar'
$c = Wait-Card $d $base 10
Toast 'Grande e escuro 2' 'No máximo dois'; Start-Sleep -Milliseconds 700
Toast 'Grande e escuro 3' 'A mais nova'; Start-Sleep -Milliseconds 1500
Shot '09-grande-escuro-max2'
"grande/escuro, janelas: $(Windows $d)"
Start-Sleep 6
Shot '10-ainda-na-tela-depois-de-8s'
# pequeno + claro
Stop-Dock
@"
language = "pt-BR"
dock_own_notifications = true
dock_own_popups = true
dock_popup_size = 85
dock_popup_theme = 1
"@ | Set-Content -Encoding UTF8 "$env:RENANDOCK_CONFIG_DIR\settings.toml"
$d = Dock; Wait-Up $d 12
$base = Windows $d
Toast 'Pequeno e claro' 'Tema claro'
$c = Wait-Card $d $base 10
Start-Sleep -Milliseconds 600
Shot '11-pequeno-claro'

# Configurações > Dock, > Notificações e > Betinhos (outro processo, o app principal; Betinhos sem login: "Devre dışı"/"Desligado" e o botão Entrar)
foreach ($pg in 'dock', 'notifications', 'betinhos') {
  $s = Start-Process $exe -ArgumentList "--settings=$pg" -NoNewWindow -PassThru -RedirectStandardError "$env:OUT\settings-$pg.log"
  Wait-Up $s 15
  Shot "07-configuracoes-$pg"
  if ($pg -eq 'notifications') {
    # o campo do atalho fica abaixo da dobra: rola a página até o fim
    [W]::SetCursorPos(600, 400) | Out-Null
    Start-Sleep -Milliseconds 200
    1..12 | ForEach-Object { [W]::mouse_event(0x0800, 0, 0, [uint32]4294966936, [UIntPtr]::Zero); Start-Sleep -Milliseconds 60 }
    Start-Sleep -Milliseconds 500
    Shot '07-configuracoes-notifications-fim'
    [W]::SetCursorPos(5, 5) | Out-Null
  }
  Stop-Process -Id $s.Id -Force -ErrorAction SilentlyContinue
}

Stop-Dock
Snap '3-depois-de-sair'
"banners.json depois de sair: $(Test-Path "$env:RENANDOCK_CONFIG_DIR\banners.json")"

# processo morto com tudo calado: na próxima abertura volta e cala de novo; ao sair, volta ao original (só no completo)
if ($full) {
  $d = Dock; Wait-Up $d 12
  Stop-Process -Id $d.Id -Force; Start-Sleep 2
  Snap '4-processo-morto'
  $d = Dock; Wait-Up $d 12
  Snap '5-reaberto'
  Stop-Dock
  Snap '6-final'
}
Copy-Item "$env:RENANDOCK_CONFIG_DIR\*" $env:OUT -Recurse -Force -ErrorAction SilentlyContinue

foreach ($n in $(if ($full) { '3-depois-de-sair', '6-final' } else { '3-depois-de-sair' })) {
  $same = (Get-Content "$env:OUT\reg-1-antes.txt" -Raw) -eq (Get-Content "$env:OUT\reg-$n.txt" -Raw)
  "registro $n igual ao de antes: $same"
}
