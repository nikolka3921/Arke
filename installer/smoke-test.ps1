# Installs the setup as a user would, for this user and silently, starts the program and removes it
# again. A stand-in for an installed Arke (its files, settings, shortcut and list entry) must come
# through all of it unchanged. For a throwaway PC such as a CI runner: it writes to the profile.
param([Parameter(Mandatory)][string]$Setup)

$ErrorActionPreference = 'Stop'

function Assert($Condition, $What) {
    if (-not $Condition) { throw "failed: $What" }
    Write-Output "ok: $What"
}

$uninstall = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$arkeKey = "$uninstall\{3593FF9D-559F-4CAF-98F5-21A310C846D4}_is1"
$linzaKey = "$uninstall\{167394A0-0B6A-4B2D-B0FB-326698EABA66}_is1"
$startMenu = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs"
$arkeFiles = "$env:LOCALAPPDATA\Programs\Arke\arke.exe", "$env:APPDATA\Arke\settings.json",
    "$env:LOCALAPPDATA\Arke\index.bin", "$startMenu\Arke.lnk"
$dir = "$env:LOCALAPPDATA\Programs\Linza"
$exe = "$dir\linza.exe"

Assert (-not (Test-Path $arkeKey) -and -not (Test-Path $linzaKey)) 'neither is installed here yet'
foreach ($file in $arkeFiles) {
    New-Item -ItemType Directory -Force (Split-Path $file) | Out-Null
    Set-Content -Path $file -Value "Arke's own"
}
New-Item -Force $arkeKey | Out-Null
Set-ItemProperty $arkeKey DisplayName 'Arke'

function Assert-ArkeUntouched($When) {
    foreach ($file in $arkeFiles) {
        Assert ((Get-Content $file -ErrorAction SilentlyContinue) -eq "Arke's own") "$When, $file is as it was"
    }
    Assert ((Get-ItemProperty $arkeKey).DisplayName -eq 'Arke') "$When, Arke is still listed"
}

$log = Join-Path $env:TEMP 'linza-setup.log'
$run = Start-Process $Setup -Wait -PassThru -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES',
    '/NORESTART', '/CURRENTUSER', "/LOG=$log"
if ($run.ExitCode -ne 0) { Get-Content $log }
Assert ($run.ExitCode -eq 0) 'setup succeeded'
Assert (Test-Path $exe) 'the program is installed'
Assert ((Get-Item $exe).VersionInfo.ProductName -eq 'Linza') 'it calls itself Linza'
Assert (Test-Path "$startMenu\Linza.lnk") 'it is in the Start menu'
Assert ((Get-ItemProperty $linzaKey).DisplayName -eq 'Linza') 'it is in the list of apps'
Assert-ArkeUntouched 'after the install'

$app = Start-Process $exe -PassThru
Start-Sleep -Seconds 15
$app.Refresh()
$running = @(Get-Process linza -ErrorAction SilentlyContinue)
Assert ($running.Count -gt 0) 'it starts and keeps running'
Assert (@($running | Where-Object MainWindowTitle -like '*Linza*').Count -gt 0) 'its window is open'
Assert (Test-Path "$env:LOCALAPPDATA\Linza") 'its data is in a folder of its own'
Assert-ArkeUntouched 'after it ran'

$run = Start-Process "$dir\unins000.exe" -Wait -PassThru -ArgumentList '/VERYSILENT',
    '/SUPPRESSMSGBOXES', '/NORESTART', '/REMOVESETTINGS'
Assert ($run.ExitCode -eq 0) 'uninstall succeeded'
# The uninstaller goes on from a copy of itself for a moment.
for ($i = 0; $i -lt 30 -and (Test-Path $exe); $i++) { Start-Sleep -Seconds 1 }
Assert (-not (Test-Path $exe)) 'the program is gone'
Assert (-not (Test-Path $linzaKey)) 'it is off the list of apps'
Assert (-not (Test-Path "$startMenu\Linza.lnk")) 'it is off the Start menu'
Assert (-not (Test-Path "$env:APPDATA\Linza")) 'its settings are gone, as asked'
Assert-ArkeUntouched 'after the uninstall'
