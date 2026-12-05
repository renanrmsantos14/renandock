# Prova de UI: menu Iniciar novo (busca primeiro, Mais usados, pastas rápidas, Recentes, conta na busca, teclado, energia com confirmação).
# Chamado por .github/workflows/ui-proof.yml com $env:OUT (prints e logs) e $env:RENANDOCK_CONFIG_DIR. Salvo em UTF-8 com BOM.
# O painel abre pela mensagem `start` no pipe do dock (só numa cópia de teste); o clique no logo fica de reserva, porque a posição do
# dock na tela do runner varia.
$ErrorActionPreference = 'Continue'
New-Item -ItemType Directory -Force $env:OUT, $env:RENANDOCK_CONFIG_DIR | Out-Null
$exe = Resolve-Path target\debug\renandock.exe
$say = Resolve-Path target\debug\examples\dock_say.exe

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Collections.Generic;
public static class MenuWin {
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
  public static void Click(int x, int y) { SetCursorPos(x, y); System.Threading.Thread.Sleep(900); mouse_event(2, 0, 0, 0, UIntPtr.Zero); System.Threading.Thread.Sleep(60); mouse_event(4, 0, 0, 0, UIntPtr.Zero); }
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
[MenuWin]::SetProcessDPIAware() | Out-Null
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$gs = [System.Drawing.Graphics]::FromHwnd([IntPtr]::Zero); $scale = $gs.DpiX / 96.0; $gs.Dispose()
"tela $($b.Width)x$($b.Height) escala $scale"

function Shot($name, $ext = 'png') {
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $fmt = if ($ext -eq 'png') { [System.Drawing.Imaging.ImageFormat]::Png } else { [System.Drawing.Imaging.ImageFormat]::Jpeg }
  $bmp.Save("$env:OUT\$name.$ext", $fmt)
  $g.Dispose(); $bmp.Dispose()
  "shot $name"
}
function Dock { Start-Process $exe -ArgumentList '--dock' -NoNewWindow -PassThru -RedirectStandardError "$env:OUT\dock-$((Get-Date).ToString('HHmmss')).log" }
function Stop-Dock { & $say stop; Start-Sleep 4 }
function Wait-Up($p, $secs) {
  $end = (Get-Date).AddSeconds($secs)
  while ((Get-Date) -lt $end -and -not [MenuWin]::Rects($p.Id)) { Start-Sleep -Milliseconds 250 }
  Start-Sleep 4
}
# o painel é a janela nova do dock com a largura do painel (642 px lógicos) e altura de painel
function Find-Panel($p, $base) {
  [MenuWin]::Rects($p.Id) | Where-Object { $base -notcontains ($_ -join ',') -and ($_[2] - $_[0]) -ge 500 * $scale -and ($_[2] - $_[0]) -le 900 * $scale -and ($_[3] - $_[1]) -ge 150 * $scale } | Select-Object -First 1
}
function Wait-Panel($p, $base, $secs) {
  $end = (Get-Date).AddSeconds($secs)
  while ((Get-Date) -lt $end) { $r = Find-Panel $p $base; if ($r) { return , $r }; Start-Sleep -Milliseconds 250 }
  $null
}
# prova que falha de verdade: sem nenhum PNG o passo "Prova" do workflow vira erro (o diagnóstico fica em .jpg, só no artefato)
function Fail($msg) {
  Write-Host "FALHA: $msg"
  Shot 'falha-tela' 'jpg'
  Write-Host "janelas do dock: $(([MenuWin]::Rects($d.Id) | ForEach-Object { $_ -join ',' }) -join ' | ')"
  Remove-Item "$env:OUT\*.png" -ErrorAction SilentlyContinue
  Stop-Dock
  exit 1
}

# --- semeadura -------------------------------------------------------------------------------------------------------------------------
# Mais usados: quicksearch.json (chave "app:<id>") com os primeiros apps de verdade do Menu Iniciar do runner (Get-StartApps dá os mesmos ids)
$now = [int64]([DateTimeOffset]::UtcNow.ToUnixTimeSeconds())
$use = [ordered]@{}
try {
  # (só ids de app empacotado ou AUMID: os de caminho, "{GUID}\pasta\x.exe", a lista "Todos os apps" do painel grava de outro jeito)
  $apps = @(Get-StartApps | Where-Object { $_.AppID -and $_.Name -and $_.AppID -notmatch '[\\{}]' } | Select-Object -First 8)
  $n = 30
  foreach ($a in $apps) {
    $use["app:$($a.AppID)"] = [ordered]@{ count = $n; last = $now - 3600; title = $a.Name; detail = ''; target = [ordered]@{ kind = 'app'; id = $a.AppID; name = $a.Name } }
    $n -= 3
  }
  "semeados em Mais usados: $($apps.Count)"
} catch { "Get-StartApps falhou: $_ (Mais usados fica como o painel o montar sozinho)" }
# (sem BOM: o Set-Content -Encoding UTF8 do PowerShell 5 põe um, e o leitor de JSON do app recusa o arquivo inteiro)
[IO.File]::WriteAllText("$env:RENANDOCK_CONFIG_DIR\quicksearch.json", ($use | ConvertTo-Json -Depth 5), (New-Object System.Text.UTF8Encoding $false))

# Recentes: arquivos de verdade e atalhos na pasta Recent do usuário (é de lá que o painel lê)
$demo = 'D:\recent-demo'; New-Item -ItemType Directory -Force $demo | Out-Null
$recent = [Environment]::GetFolderPath('Recent'); New-Item -ItemType Directory -Force $recent | Out-Null
$wsh = New-Object -ComObject WScript.Shell
$i = 0
foreach ($f in 'Proposta Cliente Maio.docx', 'Orçamento 2026.xlsx', 'Apresentação Diretoria.pptx', 'Notas da reunião.txt') {
  $i++
  Set-Content -Encoding UTF8 "$demo\$f" "demo $f"
  $lnk = $wsh.CreateShortcut("$recent\$f.lnk")
  $lnk.TargetPath = "$demo\$f"; $lnk.Save()
  (Get-Item $lnk.FullName).LastWriteTime = (Get-Date).AddHours(-$i)
}
"recentes criados: $(@(Get-ChildItem $recent -Filter *.lnk).Count) atalhos"

@"
language = "pt-BR"
dock_start_recommended = true
dock_start_grow = false
"@ | Set-Content -Encoding UTF8 "$env:RENANDOCK_CONFIG_DIR\settings.toml"

# --- dock e painel ----------------------------------------------------------------------------------------------------------------------
$d = Dock; Wait-Up $d 20
if (-not [MenuWin]::Rects($d.Id)) { Fail 'o dock não abriu janela nenhuma em 20 s' }
$base = @([MenuWin]::Rects($d.Id) | ForEach-Object { $_ -join ',' })

# a mensagem `start` no pipe abre o painel como o logo; sem resposta, cai para o clique no logo (ilha esquerda, rente ao canto de baixo)
"start no pipe: $(& $say start)"
$panel = Wait-Panel $d $base 8
if ($panel) { "painel aberto pelo pipe: $($panel -join ',')" }
$tries = @()
foreach ($y in 28, 36) { foreach ($x in 48, 36, 62) { $tries += , @([int]($x * $scale), [int]($b.Height - $y * $scale)) } }
$tries += , @(1, [int]($b.Height - 1))
foreach ($t in $tries) {
  if ($panel) { break }
  "clique em $($t -join ',')"
  [MenuWin]::Click($t[0], $t[1])
  $panel = Wait-Panel $d $base 3
  if ($panel) { "painel aberto com o clique em $($t -join ',') : $($panel -join ',')"; break }
}
if (-not $panel) { Fail 'o painel Iniciar não apareceu com nenhum clique no logo' }
# um clique na busca (topo do painel) garante o foco do teclado também quando o painel veio pelo pipe, sem clique de quem usa
[MenuWin]::Click([int](($panel[0] + $panel[2]) / 2), [int]($panel[1] + 46 * $scale))
[MenuWin]::SetCursorPos([int](($panel[0] + $panel[2]) / 2), [int]($panel[1] + 6)) | Out-Null
Start-Sleep 3
Shot '01-home'

$w = New-Object -ComObject WScript.Shell
$w.SendKeys('980 * 1,265'); Start-Sleep -Milliseconds 1800
if (-not (Find-Panel $d $base)) { Fail 'o painel sumiu ao digitar a conta' }
Shot '02-digitando-conta'

# Esc limpa a busca (o painel continua), duas setas para baixo mostram a seleção no teclado
$w.SendKeys('{ESC}'); Start-Sleep -Milliseconds 800
if (-not (Find-Panel $d $base)) { Fail 'o painel fechou no primeiro Esc (devia só limpar a busca)' }
$w.SendKeys('{DOWN}'); Start-Sleep -Milliseconds 300
$w.SendKeys('{DOWN}'); Start-Sleep -Milliseconds 800
Shot '03-teclado'

# energia: Shift+Tab duas vezes a partir do campo vai ao Reiniciar (a volta passa pelo Desligar, que também só pergunta); Enter pergunta "Tem certeza?"
# (nunca Tab para frente: ali passam Bloquear e Suspender, que agem na hora)
$w.SendKeys('+{TAB}'); Start-Sleep -Milliseconds 300
$w.SendKeys('+{TAB}'); Start-Sleep -Milliseconds 600
$w.SendKeys('{ENTER}'); Start-Sleep -Milliseconds 1200
if (-not (Find-Panel $d $base)) { Fail 'o painel sumiu ao pedir Reiniciar' }
Shot '04-energia'
# sem confirmar: Esc fecha a pergunta e, de novo, o painel
$w.SendKeys('{ESC}'); Start-Sleep -Milliseconds 800
$w.SendKeys('{ESC}'); Start-Sleep -Milliseconds 1200
"painel aberto depois dos Esc: $([bool](Find-Panel $d $base))"

Stop-Dock
Copy-Item "$env:RENANDOCK_CONFIG_DIR\*" $env:OUT -Recurse -Force -ErrorAction SilentlyContinue
