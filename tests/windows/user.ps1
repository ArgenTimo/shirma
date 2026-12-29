# Makes an ordinary user with a Cyrillic name, without administrator rights and without any network,
# and runs a check as that user. Usage: user.ps1 fresh.py [arguments]
param([string]$Check, [string[]]$Rest = @())
$ErrorActionPreference = "Stop"
$name = -join [char[]](0x410,0x43D,0x43D,0x430,0x20,0x401,0x43B,0x43A,0x438,0x43D,0x430)
$pass = ConvertTo-SecureString ("Aa1!" + [guid]::NewGuid().ToString("N").Substring(0, 20)) -AsPlainText -Force
New-LocalUser $name -Password $pass -PasswordNeverExpires | Out-Null
Add-LocalGroupMember -SID "S-1-5-32-545" -Member $name -ErrorAction SilentlyContinue
$sid = (Get-LocalUser $name).SID.Value
# The computer itself (127.0.0.1) is not filtered by Windows; everything else is closed for this user.
New-NetFirewallRule -DisplayName "offline user" -Direction Outbound -Action Block -LocalUser "D:(A;;CC;;;$sid)" | Out-Null
Set-NetFirewallProfile -All -Enabled True
$k = "HKLM:\Software\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments"
New-Item -Force $k | Out-Null
Set-ItemProperty $k "shirma.exe" "--remote-debugging-port=9222"

$t = "C:\check"
New-Item -ItemType Directory -Force $t, "$t\shots" | Out-Null
Copy-Item -Recurse -Force tests $t
if (Test-Path files) { Move-Item files $t }
icacls $t /grant "*S-1-5-32-545:(OI)(CI)M" /T /Q | Out-Null
$python = (Get-Command python).Source
$cred = [pscredential]::new("$env:COMPUTERNAME\$name", $pass)
Remove-Item Env:\GITHUB_TOKEN -ErrorAction SilentlyContinue
$p = Start-Process $python (@("-X", "utf8", "-u", "tests\windows\$Check") + $Rest) -Credential $cred -LoadUserProfile -WorkingDirectory $t `
  -RedirectStandardOutput "$t\out.log" -RedirectStandardError "$t\err.log" -PassThru
$null = $p.Handle
$shown = 0
do {
  $done = $p.WaitForExit(3000)
  $lines = @(Get-Content "$t\out.log" -Encoding utf8 -ErrorAction SilentlyContinue)
  if ($lines.Count -gt $shown) { $lines[$shown..($lines.Count - 1)]; $shown = $lines.Count }
} until ($done)
Get-Content "$t\err.log" -Encoding utf8 -Tail 40
Copy-Item -Recurse -Force "$t\shots" .
exit $p.ExitCode
