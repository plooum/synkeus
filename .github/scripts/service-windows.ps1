# Installateurs et service système de Windows, sur une machine de test
# (administrateur). Le serveur relais tourne déjà sur 127.0.0.1:8443, et les
# installateurs ont été construits par `tauri build --debug`.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$root = (Resolve-Path "$PSScriptRoot/../..").Path
$server = '127.0.0.1:8443'
$bureau = "$root\target\debug\examples\bureau.exe"
$setup = (Get-Item "$root\target\debug\bundle\nsis\*-setup.exe").FullName
$msi = (Get-Item "$root\target\debug\bundle\msi\*.msi").FullName
$exe = 'C:\Program Files\Synkeus\synkeus.exe'
$statusFile = 'C:\ProgramData\Synkeus\status.json'
$settings = "$env:TEMP\reglages.json"
$script:failed = 0

function Check($what, $ok, $detail = '') {
  if ($ok) { "OK     $what $detail" } else { "ÉCHEC  $what $detail"; $script:failed++ }
}
function Run($file, $arguments) {
  $p = Start-Process -FilePath $file -ArgumentList $arguments -PassThru
  # `-Wait` attendrait aussi les programmes laissés en route (service…).
  if (-not $p.WaitForExit(180000)) { throw "$file $arguments ne se termine pas" }
  $p.ExitCode
}
function WaitFor($what, $seconds, [scriptblock]$test) {
  for ($i = 0; $i -lt $seconds; $i++) {
    try { if (& $test) { return $true } } catch {}
    Start-Sleep 1
  }
  "       délai dépassé : $what" | Out-Host
  $false
}
function Agent { Get-Content -Raw -Encoding utf8 $statusFile | ConvertFrom-Json }
function Service { Get-Service Synkeus -ErrorAction SilentlyContinue }
function InstallService {
  $code = Run $exe "--install-system-service `"$settings`""
  Check 'installation du service' ($code -eq 0) "code $code"
  $ok = WaitFor 'service connecté' 40 { (Agent).status -eq 'connected' -and (Agent).id }
  Check 'service connecté' $ok (Get-Content -Raw $statusFile)
}
# Le service redémarre après une mise à jour : nouvel agent, connecté.
function Restarted($what, $since) {
  $ok = WaitFor $what 40 {
    (Service).Status -eq 'Running' -and (Agent).status -eq 'connected' -and (Get-Item $statusFile).LastWriteTime -gt $since
  }
  Check $what $ok "$((Service).Status)"
}

& $bureau $server --reglages $settings
Check 'réglages' ($LASTEXITCODE -eq 0)

'---- installateur .exe'
$code = Run $setup '/S'
Check 'installation' ($code -eq 0 -and (Test-Path $exe)) "code $code"
InstallService
$id = (Agent).id

'---- application : une seule instance'
Start-Process $exe
Start-Sleep 8
$gui = { @(Get-CimInstance Win32_Process -Filter "Name='synkeus.exe'" | Where-Object CommandLine -NotMatch '--service|--agent').Count }
Check 'application lancée' ((& $gui) -eq 1) "$(& $gui) processus"
Start-Process $exe
Start-Sleep 5
Check 'relancée, toujours une seule' ((& $gui) -eq 1) "$(& $gui) processus"

'---- contrôle par le service'
$env:SYNKEUS_BUREAU_IMAGES = "$env:SYNKEUS_BUREAU_IMAGES\service"
& $bureau $server $id 'motdepasse-test'
Check 'contrôle par le service' ($LASTEXITCODE -eq 0) "code $LASTEXITCODE"

'---- mise à jour (.exe)'
$since = Get-Date
$code = Run $setup '/S'
Check 'mise à jour' ($code -eq 0) "code $code"
Restarted 'service redémarré après la mise à jour' $since
Check 'même numéro' ((Agent).id -eq $id) "$((Agent).id)"

'---- désinstallation (.exe)'
Run 'C:\Program Files\Synkeus\uninstall.exe' '/S' | Out-Null
Check 'application retirée' (WaitFor 'désinstallation' 60 { -not (Test-Path $exe) })
Check 'service retiré' (WaitFor 'service retiré' 20 { -not (Service) })

'---- installateur .msi'
$log = "$env:TEMP\msi.log"
$code = Run 'msiexec.exe' "/i `"$msi`" /qn /norestart /l*v `"$log`""
Check 'installation (msi)' ($code -eq 0 -and (Test-Path $exe)) "code $code"
if ($code -ne 0) { Get-Content $log -Tail 60 }
InstallService
Check 'numéro retrouvé' ((Agent).id -eq $id) "$((Agent).id)"
$since = Get-Date
$code = Run 'msiexec.exe' "/fa `"$msi`" /qn /norestart"
Check 'réinstallation (msi)' ($code -eq 0) "code $code"
Restarted 'service redémarré après la réinstallation' $since
$code = Run 'msiexec.exe' "/x `"$msi`" /qn /norestart"
Check 'désinstallation (msi)' ($code -eq 0 -and -not (Test-Path $exe)) "code $code"
Check 'service retiré (msi)' (WaitFor 'service retiré' 20 { -not (Service) })

"$script:failed échec(s)"
exit [Math]::Min($script:failed, 1)
