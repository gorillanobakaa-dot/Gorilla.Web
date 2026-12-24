# Installs the Windows setup.exe for real, checks each item of the installer checklist, uninstalls it and checks again.
# Writes {id: true} to $env:FIELDKIT_CHECKS and fails when one item is not proven. Runs on a clean GitHub machine only.
$ErrorActionPreference = 'Stop'
$checks = [ordered]@{}
$script:failed = 0
function Mark($id, $ok, $why) {
  if ($ok) { $checks[$id] = $true; Write-Host "PASS $id" } else { $script:failed++; Write-Host "FAIL $id : $why" }
}
$dir = Join-Path $env:LOCALAPPDATA 'Programs\Gorilla.Web'
$cli = Join-Path $dir 'gorilla-web.exe'
$window = Join-Path $dir 'gorilla-web-window.exe'
$startLnk = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Gorilla.Web.lnk'
$deskLnk = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Gorilla.Web.lnk'
$uninstKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{5D0C6E0B-7B0E-4B57-9C55-6F1B7F0E6A21}_is1'
function UserPath { (Get-Item 'HKCU:\Environment').GetValue('Path', '', 'DoNotExpandEnvironmentNames') }
function Test-Shortcut($path) {
  if (-not (Test-Path -LiteralPath $path)) { return $false }
  $lnk = (New-Object -ComObject WScript.Shell).CreateShortcut($path)
  return ($lnk.TargetPath -ieq $window) -and (($lnk.IconLocation -split ',')[0] -ieq $window)
}

if (Test-Path -LiteralPath $dir) { throw "$dir exists before the install: this machine is not clean" }
# An older copy on PATH, which the installer must move aside.
$old = Join-Path $env:RUNNER_TEMP 'old-copy'
New-Item -ItemType Directory $old | Out-Null
Set-Content (Join-Path $old 'gorilla-web.exe') 'old'
$env:Path = "$old;$env:Path"

$setup = Start-Process -FilePath $env:FIELDKIT_INSTALLER -ArgumentList '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait -PassThru
if ($setup.ExitCode) { throw "the installer ended with $($setup.ExitCode)" }

Mark 'install_dir' ((Test-Path $cli) -and (Test-Path $window)) "the programs are not in $dir"
$said = & $cli --version
if ($said -cne "gorilla-web $env:FIELDKIT_VERSION") { throw "the installed program says '$said'" }
& $cli fetch https://example.com --js off | Out-Host
if ($LASTEXITCODE) { throw 'the installed program could not read a page' }
Mark 'start_menu' (Test-Shortcut $startLnk) 'the Start menu entry is missing or wrong'
Mark 'desktop_shortcut' (Test-Shortcut $deskLnk) 'the Desktop shortcut is missing or wrong'
Mark 'on_path' (((UserPath) -split ';') -contains $dir) 'the program folder is not on the user PATH'
$newPath = "$old;" + [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + (UserPath)
$found = @([Environment]::ExpandEnvironmentVariables($newPath) -split ';' | Where-Object { $_ } |
  ForEach-Object { Join-Path $_ 'gorilla-web.exe' } | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -Unique)
$aside = Test-Path (Join-Path $old "gorilla-web.exe.replaced-by-$env:FIELDKIT_VERSION")
Mark 'no_shadow_copy' (($found.Count -eq 1) -and ($found[0] -ieq $cli) -and $aside) "found: $($found -join ', '); old copy aside: $aside"
Add-Type -Namespace Fk -Name Icons -MemberDefinition '[System.Runtime.InteropServices.DllImport("shell32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)] public static extern uint ExtractIconEx(string file, int index, System.IntPtr[] large, System.IntPtr[] small, uint n);'
$icons = @($cli, $window) | ForEach-Object { [Fk.Icons]::ExtractIconEx($_, -1, $null, $null, 0) }
Mark 'exe_icon' (($icons | Measure-Object -Minimum).Minimum -ge 1) 'a program has no icon'
$entry = Get-ItemProperty -LiteralPath $uninstKey -ErrorAction SilentlyContinue
Mark 'apps_entry' ($entry -and $entry.UninstallString -and $entry.DisplayName -like 'Gorilla.Web*') 'no entry in Settings > Apps'
$hint = Get-Content -Raw 'packaging/windows/pin-hint.txt'
$iss = Get-Content -Raw 'packaging/windows/gorilla-web.iss'
Mark 'pin_hint' (($hint -match 'Pin to taskbar') -and ($iss -match 'InfoAfterFile=pin-hint\.txt')) 'the last page does not say how to pin'

$un = Start-Process -FilePath (Join-Path $dir 'unins000.exe') -ArgumentList '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait -PassThru
Start-Sleep -Seconds 3
$left = @($cli, $window, $startLnk, $deskLnk, $uninstKey) | Where-Object { Test-Path -LiteralPath $_ }
$onPath = ((UserPath) -split ';') -contains $dir
Mark 'uninstall_clean' (($un.ExitCode -eq 0) -and -not $left -and -not $onPath) "left: $($left -join ', '); on PATH: $onPath"
if ($env:FIELDKIT_CHECKS) { $checks | ConvertTo-Json -Compress | Set-Content -LiteralPath $env:FIELDKIT_CHECKS -Encoding ascii }
exit $script:failed
