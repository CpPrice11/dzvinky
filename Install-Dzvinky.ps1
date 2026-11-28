[CmdletBinding()]
param(
    [string]$Destination = (Join-Path $env:LOCALAPPDATA 'Programs\ShkilniDzvinky'),
    [string]$MenuDirectory = (Join-Path ([Environment]::GetFolderPath('Programs')) 'ShkilniDzvinky')
)

$ErrorActionPreference = 'Stop'
$source = Join-Path $PSScriptRoot 'dzvinky.exe'
$target = Join-Path ([IO.Path]::GetFullPath($Destination)) 'dzvinky.exe'
if (-not (Test-Path -LiteralPath $source -PathType Leaf)) {
    throw 'Extract the entire update archive before running the installer.'
}
if ($source -eq $target) {
    throw 'Open the installer from the extracted update folder.'
}
if (Get-Process -Name 'dzvinky' -ErrorAction SilentlyContinue | Where-Object Path -EQ $target) {
    throw 'Close Dzvinky from the Windows notification area before updating.'
}

[void][IO.Directory]::CreateDirectory((Split-Path -Parent $target))
$temp = "$target.$([guid]::NewGuid().ToString('N')).tmp"
try {
    [IO.File]::Copy($source, $temp)
    if (Test-Path -LiteralPath $target -PathType Leaf) {
        [IO.File]::Replace($temp, $target, [NullString]::Value)
    } else {
        [IO.File]::Move($temp, $target)
    }
} finally {
    if ([IO.File]::Exists($temp)) { [IO.File]::Delete($temp) }
}

[void][IO.Directory]::CreateDirectory($MenuDirectory)
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut((Join-Path $MenuDirectory 'Dzvinky.lnk'))
$shortcut.TargetPath = $target
$shortcut.WorkingDirectory = Split-Path -Parent $target
$shortcut.IconLocation = "$target,0"
$shortcut.Save()
Write-Output "Installed: $target"
