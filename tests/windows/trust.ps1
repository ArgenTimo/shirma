# What Windows itself says about an unsigned installer from the internet. Facts only: nothing here fails the job.
param([string]$Setup)
$ErrorActionPreference = "Continue"
New-Item -ItemType Directory -Force shots | Out-Null
$os = Get-CimInstance Win32_OperatingSystem
"$($os.Caption) $($os.BuildNumber), $env:PROCESSOR_ARCHITECTURE"
"--- Smart App Control (0 off, 1 on, 2 evaluation)"
(Get-ItemProperty HKLM:\SYSTEM\CurrentControlSet\Control\CI\Policy -ErrorAction SilentlyContinue).VerifiedAndReputablePolicyState
"--- signature"
Get-AuthenticodeSignature $Setup | Select-Object Status, StatusMessage | Format-List
"--- Defender"
Get-MpComputerStatus | Select-Object AMRunningMode, AntivirusEnabled, RealTimeProtectionEnabled, AntivirusSignatureVersion, AntivirusSignatureLastUpdated | Format-List
$pref = Get-MpPreference
"exclusions: $($pref.ExclusionPath -join ', ')"
foreach ($x in $pref.ExclusionPath) { Remove-MpPreference -ExclusionPath $x }
$mp = Get-ChildItem "$env:ProgramData\Microsoft\Windows Defender\Platform\*\MpCmdRun.exe", "$env:ProgramFiles\Windows Defender\MpCmdRun.exe" -ErrorAction SilentlyContinue | Select-Object -Last 1
"$mp"
if ($mp) {
  & $mp -SignatureUpdate | Select-Object -Last 2
  # A control: a scanner that does not see the standard harmless test file proves nothing.
  New-Item -ItemType Directory -Force C:\control | Out-Null
  [IO.File]::WriteAllText("C:\control\eicar.com", 'X5O!P%@AP[4\PZX54(P^)7CC)7}$EIC' + 'AR-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*')
  & $mp -Scan -ScanType 3 -File C:\control -DisableRemediation | Select-Object -Last 12; "control exit code $LASTEXITCODE (2 = found)"
  & $mp -Scan -ScanType 3 -File (Resolve-Path $Setup).Path -DisableRemediation | Select-Object -Last 5; "installer exit code $LASTEXITCODE"
  $p = Start-Process $Setup "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART" -PassThru -Wait
  "setup exit code $($p.ExitCode)"
  & $mp -Scan -ScanType 3 -File "$env:LOCALAPPDATA\Programs\Shirma" -DisableRemediation | Select-Object -Last 5; "program folder exit code $LASTEXITCODE"
}
"--- a file from the internet"
$k = "HKLM:\Software\Policies\Microsoft\Windows\System"
New-Item -Force $k | Out-Null
Set-ItemProperty $k EnableSmartScreen 1 -Type DWord
Set-ItemProperty $k ShellSmartScreenLevel Warn
$d = "$env:USERPROFILE\Downloads"; New-Item -ItemType Directory -Force $d | Out-Null
$f = "$d\Shirma-Setup.exe"; Copy-Item $Setup $f
Set-Content $f -Stream Zone.Identifier "[ZoneTransfer]`r`nZoneId=3`r`nHostUrl=https://example.com/Shirma-Setup.exe"
# The first-day questions of Windows 11 would cover the screen.
Get-Process WWAHost, CloudExperienceHost*, UserOOBEBroker, SystemPropertiesPerformance -ErrorAction SilentlyContinue | Stop-Process -Force
if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer; Start-Sleep 5 }
Start-Process explorer.exe "`"$f`""
Start-Sleep 20
python -X utf8 -c @"
import sys; sys.path.insert(0, 'tests/windows')
import window as w
w.screen('smartscreen')
for h, o, t in w.windows():
    print('window:', w.psutil.Process(o).name(), '|', w.texts_of(h)[:700])
"@
Get-Process smartscreen, consent, Shirma* -ErrorAction SilentlyContinue | Select-Object Name, StartTime
"--- More info, Run anyway"
python -X utf8 -c @"
import sys, time; sys.path.insert(0, 'tests/windows')
import window as w
from pywinauto import Desktop
import win32gui
for name in ('More info', 'Run anyway'):
    done = False
    for x in Desktop(backend='uia').windows():
        try:
            for c in x.descendants():
                if c.window_text() == name and not done:
                    c.click_input(); done = True
        except Exception as e:
            pass
    print(name, 'pressed' if done else 'not found', flush=True)
    time.sleep(3); w.screen('smartscreen-' + name.replace(' ', '-'))
time.sleep(5); w.screen('smartscreen-after')
print([w.texts_of(h)[:300] for h, _, t in w.windows() if 'Установ' in t])
"@
"--- blocked files in the log (3076, 3077)"
Get-WinEvent -FilterHashtable @{LogName = 'Microsoft-Windows-CodeIntegrity/Operational'; Id = 3076, 3077 } -MaxEvents 10 -ErrorAction SilentlyContinue | ForEach-Object Message
exit 0
