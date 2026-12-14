# Prova de UI: o add-on HyperTask na página Configurações → Add-ons. Sem o add-on, o cartão "Abrir HyperTask em vez do Gerenciador
# de Tarefas do Windows" não aparece; com o add-on instalado (o zip do addons.json, conferido pelo SHA-256), aparece. Depois abre o
# HyperTask como o dock abre (--theme, --lang e RUSTYFILES_CONFIG_DIR na pasta de configurações) e registra a linha de comando.
# Chamado por .github/workflows/ui-proof.yml com $env:OUT e $env:RENANDOCK_CONFIG_DIR. Salvo em UTF-8 com BOM.
$ErrorActionPreference = 'Continue'
New-Item -ItemType Directory -Force $env:OUT, $env:RENANDOCK_CONFIG_DIR | Out-Null
$exe = Resolve-Path target\debug\renandock.exe
# a lista do próprio branch, não a da main
$env:RENANDOCK_ADDONS_MANIFEST = (Resolve-Path addons.json).Path
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
function Shot($name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $bmp.Save("$env:OUT\$name.png", [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $bmp.Dispose(); "shot $name"
}
function Settings($toml) { "language = `"pt-BR`"`n$toml" | Set-Content -Encoding UTF8 "$env:RENANDOCK_CONFIG_DIR\settings.toml" }
function Addons-Page($name) {
  $p = Start-Process $exe -ArgumentList '--settings=addons' -PassThru -RedirectStandardError "$env:OUT\renandock-$name.log"
  # (a lista é lida fora da UI: espera a janela e a lista)
  Start-Sleep 12
  Shot $name
  Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue; Start-Sleep 2
}

# 1. sem o add-on: só a linha do HyperTask, sem o cartão
Settings 'hypertask_for_task_manager = true'
Addons-Page '30-addons-sem-hypertask'

# 2. o add-on instalado como a página instala: o zip conferido pelo SHA-256 do addons.json, em addons\hypertask\<versão>
$info = (Get-Content -Raw addons.json | ConvertFrom-Json).addons | Where-Object id -eq 'hypertask'
$file = $info.files.x64
$zip = "D:\hypertask.zip"
Invoke-WebRequest -UseBasicParsing $file.url -OutFile $zip
$sha = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
"sha256 do zip: $sha (addons.json: $($file.sha256)) igual: $($sha -eq $file.sha256)" | Tee-Object -Append "$env:OUT\hypertask.txt"
$dir = "$env:RENANDOCK_CONFIG_DIR\addons\hypertask"
Expand-Archive -Force $zip "$dir\$($info.version)"
"{`"version`": `"$($info.version)`", `"exe`": `"hypertask.exe`"}" | Set-Content -Encoding ASCII "$dir\installed.json"
Addons-Page '31-addons-com-hypertask'

# 3. o HyperTask aberto como o dock abre: tema e idioma do RenanDock, configurações na pasta dele (sem janela de console)
Settings "hypertask_for_task_manager = true`ntheme = `"dark`""
$ht = "$dir\$($info.version)\hypertask.exe"
$env:RUSTYFILES_CONFIG_DIR = $env:RENANDOCK_CONFIG_DIR
$h = Start-Process $ht -ArgumentList '--theme', 'dark', '--lang', 'pt-BR' -WorkingDirectory (Split-Path $ht) -PassThru
Remove-Item Env:RUSTYFILES_CONFIG_DIR
Start-Sleep 8
Shot '32-hypertask-aberto'
Get-CimInstance Win32_Process -Filter "ProcessId = $($h.Id)" | ForEach-Object { "linha de comando: $($_.CommandLine)" } | Tee-Object -Append "$env:OUT\hypertask.txt"
Get-CimInstance Win32_Process -Filter "ParentProcessId = $($h.Id) AND Name = 'conhost.exe'" | ForEach-Object { "console aberto pelo HyperTask: $($_.ProcessId)" } | Tee-Object -Append "$env:OUT\hypertask.txt"
# (só o processo que este roteiro abriu, pelo PID)
Stop-Process -Id $h.Id -Force -ErrorAction SilentlyContinue
