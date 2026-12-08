# Medição do dock num Windows de verdade (runner do GitHub): CPU parado (processo e cada thread), memória, tempo até a 1ª janela e
# quanto tempo uma janela maximizada fica por cima do dock quando o Explorer recalcula a área de trabalho (o defeito do Wi-Fi, volume
# e bateria). Chamado por .github/workflows/diag-dock-perf.yml com $env:OUT, $env:RENANDOCK_CONFIG_DIR e $env:DIAG_REF, a partir da
# raiz do código compilado. Só encerra o que ele mesmo abriu, pelo PID. Salvo em UTF-8 com BOM.
$ErrorActionPreference = 'Continue'
New-Item -ItemType Directory -Force $env:OUT, $env:RENANDOCK_CONFIG_DIR | Out-Null
$exe = Resolve-Path target\debug\renandock.exe
$say = Resolve-Path target\debug\examples\dock_say.exe
$log = "$env:OUT\medicao.txt"
function Say($s) { $s | Tee-Object -Append $log | Out-Host }

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -ReferencedAssemblies System.Windows.Forms, System.Drawing @'
using System; using System.Runtime.InteropServices; using System.Collections.Generic; using System.Text; using System.Threading; using System.Diagnostics;
public static class D {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct APPBARDATA { public uint cbSize; public IntPtr hWnd; public uint uCallbackMessage; public uint uEdge; public RECT rc; public IntPtr lParam; }
  [DllImport("kernel32.dll")] static extern IntPtr OpenThread(uint a, bool i, uint id);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32.dll")] static extern bool GetThreadTimes(IntPtr h, out long c, out long e, out long k, out long u);
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern int GetThreadDescription(IntPtr h, out IntPtr d);
  [DllImport("kernel32.dll")] static extern IntPtr LocalFree(IntPtr p);
  [DllImport("winmm.dll")] static extern uint timeBeginPeriod(uint ms);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] static extern bool SystemParametersInfo(uint a, uint p, out RECT r, uint f);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string cls, string title);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("shell32.dll")] static extern UIntPtr SHAppBarMessage(uint msg, ref APPBARDATA d);

  // id -> (nome, 100 ns de CPU)
  public static Dictionary<int, Tuple<string, long>> Snap(Process p) {
    var o = new Dictionary<int, Tuple<string, long>>();
    p.Refresh();
    foreach (ProcessThread t in p.Threads) {
      IntPtr h = OpenThread(0x0800 | 0x1000, false, (uint)t.Id);
      if (h == IntPtr.Zero) continue;
      long c, e, k, u; GetThreadTimes(h, out c, out e, out k, out u);
      string name = "";
      IntPtr d; if (GetThreadDescription(h, out d) >= 0 && d != IntPtr.Zero) { name = Marshal.PtrToStringUni(d); LocalFree(d); }
      CloseHandle(h);
      o[t.Id] = Tuple.Create(name, k + u);
    }
    return o;
  }
  public static int[] Work() { RECT r; SystemParametersInfo(0x0030, 0, out r, 0); return new[] { r.L, r.T, r.R, r.B }; }
  public static int[] Rect(IntPtr h) { RECT r; GetWindowRect(h, out r); return new[] { r.L, r.T, r.R, r.B }; }
  public static int Visible(uint want) {
    int n = 0;
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == want && IsWindowVisible(h)) n++; return true; }, IntPtr.Zero);
    return n;
  }
  // espera a 1ª janela visível do processo; devolve os ms que levou (ou o limite)
  public static long WaitVisible(uint pid, int limitMs) {
    var t = Stopwatch.StartNew();
    while (t.ElapsedMilliseconds < limitMs && Visible(pid) == 0) Thread.Sleep(25);
    return t.ElapsedMilliseconds;
  }
  // espera uma janela pelo título
  public static IntPtr WaitWindow(string title, int limitMs) {
    var t = Stopwatch.StartNew();
    IntPtr h = IntPtr.Zero;
    while (t.ElapsedMilliseconds < limitMs && (h = FindWindow(null, title)) == IntPtr.Zero) Thread.Sleep(100);
    return h;
  }
  // as barras de tarefas (as do Explorer e a do hospedeiro da bandeja): classe, dono, visível, retângulo
  public static List<string> Bars() {
    var o = new List<string>();
    EnumWindows((h, l) => {
      var s = new StringBuilder(64); GetClassName(h, s, 64);
      var c = s.ToString();
      if (c == "Shell_TrayWnd" || c == "Shell_SecondaryTrayWnd") { uint p; GetWindowThreadProcessId(h, out p); RECT r; GetWindowRect(h, out r);
        string who; try { who = Process.GetProcessById((int)p).ProcessName; } catch { who = "?"; }
        o.Add(c + " " + who + " visivel=" + IsWindowVisible(h) + " [" + r.L + "," + r.T + "," + r.R + "," + r.B + "]"); }
      return true; }, IntPtr.Zero);
    return o;
  }
  public static string AutoHide() {
    var d = new APPBARDATA(); d.cbSize = (uint)Marshal.SizeOf(typeof(APPBARDATA)); d.hWnd = FindWindow("Shell_TrayWnd", null);
    if (d.hWnd == IntPtr.Zero) return "sem barra";
    return (((ulong)SHAppBarMessage(4, ref d)) & 1) != 0 ? "ligado" : "desligado";
  }

  // --- amostrador: a área de trabalho e o retângulo de uma janela, a cada ~2 ms; só as mudanças ficam guardadas
  static Thread th; static volatile bool stop; static Stopwatch sw = new Stopwatch();
  public static List<long[]> Seen = new List<long[]>();   // ms, fundo da área de trabalho, fundo da janela
  public static List<long> Pokes = new List<long>();
  public static void Start(IntPtr watch) {
    timeBeginPeriod(1); Seen.Clear(); Pokes.Clear(); stop = false; sw.Restart();
    th = new Thread(() => {
      long lw = long.MinValue, lb = long.MinValue;
      while (!stop) {
        RECT w; SystemParametersInfo(0x0030, 0, out w, 0); RECT b; GetWindowRect(watch, out b);
        if (w.B != lw || b.B != lb) { lw = w.B; lb = b.B; lock (Seen) Seen.Add(new long[] { sw.ElapsedMilliseconds, lw, lb }); }
        Thread.Sleep(2);
      }
    });
    th.IsBackground = true; th.Start();
  }
  public static long Stop() { stop = true; th.Join(); return sw.ElapsedMilliseconds; }
  // quanto tempo a coluna `col` (1: área de trabalho, 2: janela) passou abaixo de `held`: total, o trecho mais longo, quantos trechos
  public static long[] Over(int col, long held, long end) {
    long total = 0, longest = 0, n = 0, since = -1;
    foreach (var s in Seen) {
      bool over = s[col] > held;
      if (over && since < 0) { since = s[0]; n++; }
      if (!over && since >= 0) { long d = s[0] - since; total += d; if (d > longest) longest = d; since = -1; }
    }
    if (since >= 0) { long d = end - since; total += d; if (d > longest) longest = d; }
    return new long[] { total, longest, n };
  }

  // --- o cutucão: uma barra de ferramentas de `px` de espessura entra no topo da tela e sai 60 ms depois. O Explorer recalcula a área
  // de trabalho a cada mudança das barras registradas (e avisa as outras barras), como faz por conta própria quando a barra dele sai
  // do esconderijo. Com espessura zero ele não recalcula nada: a 1ª medição saiu sem valor por isso. Só o FUNDO da área de trabalho
  // é comparado, então a faixa do topo não entra na conta; os 60 ms em que ela existe entram (o dock não mexe na área enquanto há
  // barra de outro programa), iguais nos dois lados.
  static System.Windows.Forms.Form form;
  static void Pump(int ms) { var t = Stopwatch.StartNew(); while (t.ElapsedMilliseconds < ms) { System.Windows.Forms.Application.DoEvents(); Thread.Sleep(5); } }
  public static void Poke(int times, int gapMs, int px) {
    if (form == null) { form = new System.Windows.Forms.Form(); var h = form.Handle; }
    var b = System.Windows.Forms.Screen.PrimaryScreen.Bounds;
    for (int i = 0; i < times; i++) {
      var d = new APPBARDATA(); d.cbSize = (uint)Marshal.SizeOf(typeof(APPBARDATA)); d.hWnd = form.Handle; d.uCallbackMessage = 0x0400 + 77;
      lock (Seen) Pokes.Add(sw.ElapsedMilliseconds);
      SHAppBarMessage(0, ref d);
      d.uEdge = 1; d.rc.L = b.Left; d.rc.T = b.Top; d.rc.R = b.Right; d.rc.B = b.Top + px;
      SHAppBarMessage(3, ref d);
      Pump(60);
      SHAppBarMessage(1, ref d);
      Pump(gapMs);
    }
  }
}
'@
[D]::SetProcessDPIAware() | Out-Null

function Shot($name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $bmp.Save("$env:OUT\$name.jpg", [System.Drawing.Imaging.ImageFormat]::Jpeg)
  $g.Dispose(); $bmp.Dispose()
}
function State($label) {
  Say "[$label] área de trabalho [$([D]::Work() -join ',')], ocultar automaticamente: $([D]::AutoHide())"
  [D]::Bars() | ForEach-Object { Say "    $_" }
}
# CPU do processo e das threads que mais gastaram em $secs s (devolve os ms de CPU por minuto)
function Measure-Cpu($p, $label, $secs) {
  $a = [D]::Snap($p); $cpu0 = $p.TotalProcessorTime; $t0 = Get-Date
  Start-Sleep $secs
  $b = [D]::Snap($p); $p.Refresh(); $el = ((Get-Date) - $t0).TotalSeconds
  $ms = ($p.TotalProcessorTime - $cpu0).TotalMilliseconds * 60 / $el
  Say "[$label] $([math]::Round($ms)) ms de CPU por minuto ($([math]::Round($ms / 600, 2)) % de um núcleo), $($b.Count) threads, $($p.HandleCount) handles, memória $([math]::Round($p.WorkingSet64 / 1MB)) MB (privada $([math]::Round($p.PrivateMemorySize64 / 1MB)) MB)"
  $rows = foreach ($id in $b.Keys) {
    $before = if ($a.ContainsKey($id)) { $a[$id].Item2 } else { 0 }
    [pscustomobject]@{ nome = $b[$id].Item1; ms = [math]::Round(($b[$id].Item2 - $before) / 10000 * 60 / $el, 1) }
  }
  Say ($rows | Where-Object { $_.ms -gt 0 } | Sort-Object ms -Descending | Select-Object -First 25 | Format-Table -AutoSize | Out-String -Width 200)
  [math]::Round($ms)
}

@"
language = "pt-BR"
dock_enabled = true
dock_reserve = true
dock_thin_when_maximized = true
dock_own_control_centre = true
shell_hide_taskbar = true
shell_tray_host = true
"@ | Set-Content -Encoding UTF8 "$env:RENANDOCK_CONFIG_DIR\settings.toml"

$mon = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
Say "=== $($env:DIAG_REF): monitor $($mon.Width)x$($mon.Height), $([Environment]::ProcessorCount) núcleos"
State 'antes do dock'

# 1) subida: do processo criado à 1ª janela visível
$dock = Start-Process $exe -ArgumentList '--dock' -NoNewWindow -PassThru -RedirectStandardError "$env:OUT\dock.log"
$startup = [D]::WaitVisible($dock.Id, 60000)
Say "[subida] 1ª janela em $startup ms"
Start-Sleep 20
State 'dock de pé, antes do 1º recálculo'
# um recálculo do Explorer antes de medir: num runner o dock fica com a faixa onde estava antes de a barra se esconder, e o controle
# da área de trabalho nem começa (o registro diz "another toolbar reserves room")
[D]::Poke(1, 10000, 2)
State 'dock de pé'
Shot '1-dock'

# 2) parado, sem janela nenhuma
$idle = Measure-Cpu $dock '2 parado' 60

# 3) parado, com uma janela maximizada (o dock fino)
$max = Start-Process powershell -WindowStyle Hidden -PassThru -ArgumentList '-NoProfile', '-Command', 'Add-Type -AssemblyName System.Windows.Forms; $f = New-Object Windows.Forms.Form; $f.Text = ''diag-max''; $f.WindowState = ''Maximized''; [Windows.Forms.Application]::Run($f)'
$hwnd = [D]::WaitWindow('diag-max', 20000)
Start-Sleep 8
State 'janela maximizada'
Say "    janela [$([D]::Rect($hwnd) -join ',')]"
Shot '2-maximizada'
$idleMax = Measure-Cpu $dock '3 parado com janela maximizada' 60

# 4) o Explorer recalcula a área de trabalho: 10 vezes com 2,5 s entre elas (um episódio como os do registro do notebook) e 30 vezes
#    em seguida. Mede-se quanto tempo a área de trabalho e a janela maximizada passaram por cima da faixa do dock.
$held = [D]::Work()[3]
# (a janela maximizada passa da área de trabalho pela moldura invisível, uns 8 px: a referência dela é o fundo dela em repouso, não
# o da área de trabalho; contra este ela estaria "por cima" o tempo todo, nos dois lados da comparação)
$heldJanela = [D]::Rect($hwnd)[3]
$reserva = $held -lt $mon.Bottom
Say "[4] faixa do dock: área de trabalho até $held de $($mon.Bottom), janela em repouso até $heldJanela$(if (-not $reserva) { ' (SEM RESERVA: o teste da área de trabalho não vale)' })"
[D]::Start($hwnd)
Start-Sleep 1
[D]::Poke(10, 2500, 2)
[D]::Poke(30, 250, 2)
Start-Sleep 6
$end = [D]::Stop()
$w = [D]::Over(1, $held, $end); $j = [D]::Over(2, $heldJanela, $end)
Say "[4] $([D]::Pokes.Count) recálculos em $end ms"
Say "[4] área de trabalho por cima da faixa: $($w[0]) ms no total, trecho mais longo $($w[1]) ms, $($w[2]) vezes"
Say "[4] janela maximizada por cima do dock: $($j[0]) ms no total, trecho mais longo $($j[1]) ms, $($j[2]) vezes"
Say "[4] ao fim: área de trabalho [$([D]::Work() -join ',')], janela [$([D]::Rect($hwnd) -join ',')]"
"cutucões (ms): $([D]::Pokes -join ' ')" | Add-Content "$env:OUT\amostras.txt"
[D]::Seen | ForEach-Object { "$($_[0]) ms: área até $($_[1]), janela até $($_[2])" } | Add-Content "$env:OUT\amostras.txt"
Shot '3-depois-dos-recalculos'
State 'depois dos recálculos'

# 5) saída: a barra e a área de trabalho de volta
Stop-Process -Id $max.Id -Force -ErrorAction SilentlyContinue
& $say stop
Start-Sleep 8
State 'dock fechado'
if (-not $dock.HasExited) { Say 'o dock não saiu com "stop"; encerrado pelo PID'; Stop-Process -Id $dock.Id -Force -ErrorAction SilentlyContinue }
Say '--- avisos do dock sobre a barra e a área de trabalho'
Get-Content "$env:OUT\dock.log" -ErrorAction SilentlyContinue | Select-String 'taskbar|work area|dock:' | Select-Object -First 80 | ForEach-Object { Say "    $($_.Line)" }

$log = Get-Content "$env:OUT\dock.log" -ErrorAction SilentlyContinue
$retomadas = @($log | Select-String 'took the work area back').Count
$emprestada = @($log | Select-String 'registers its band with it again').Count -gt 0
$desfeitos = @($log | Select-String 'gives its registration up again').Count
$borda = @($log | Select-String 'another toolbar reserves room').Count -eq 0 -or $retomadas -gt 0 -or $emprestada
Say "[registro] retomadas pelo Explorer: $retomadas; faixa emprestada: $emprestada; empréstimos desfeitos: $desfeitos; dock no controle da área: $borda"
[pscustomobject]@{
  dock_no_controle = $borda; retomadas = $retomadas; faixa_emprestada = $emprestada; emprestimos_desfeitos = $desfeitos
  ref = $env:DIAG_REF; subida_ms = $startup; cpu_parado_ms_min = $idle; cpu_maximizada_ms_min = $idleMax
  reserva = $reserva; recalculos = [D]::Pokes.Count
  area_por_cima_ms = $w[0]; area_trecho_ms = $w[1]; area_vezes = $w[2]
  janela_por_cima_ms = $j[0]; janela_trecho_ms = $j[1]; janela_vezes = $j[2]
} | ConvertTo-Json | Set-Content -Encoding UTF8 "$env:OUT\resumo.json"
Get-Content "$env:OUT\resumo.json"
