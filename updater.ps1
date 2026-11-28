param(
    [Parameter(Mandatory=$true)][ValidateSet('Check','Install')][string]$Action,
    [Parameter(Mandatory=$true)][string]$Repository,
    [Parameter(Mandatory=$true)][string]$Current,
    [Parameter(Mandatory=$true)][string]$Directory,
    [string]$Executable,
    [int]$ParentId
)

$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
if ($Repository -notmatch '^[a-zA-Z0-9][a-zA-Z0-9-]*/[a-zA-Z0-9_.-]+$') {
    throw 'Invalid GitHub repository'
}
$null = New-Item -ItemType Directory -Path $Directory -Force
$readyPath = Join-Path $Directory 'ready.json'
$statusPath = Join-Path $Directory 'status.json'
$assetName = 'dzvinky-windows-x64.exe'
$api = "repos/$Repository/releases/latest"

function Write-State($path, $value) {
    $temporary = "$path.$([guid]::NewGuid().ToString('N')).tmp"
    try {
        [IO.File]::WriteAllText($temporary, ($value | ConvertTo-Json -Compress), [Text.UTF8Encoding]::new($false))
        if ([IO.File]::Exists($path)) {
            [IO.File]::Replace($temporary, $path, [NullString]::Value)
        } else {
            [IO.File]::Move($temporary, $path)
        }
    } finally {
        if ([IO.File]::Exists($temporary)) { [IO.File]::Delete($temporary) }
    }
}

function Test-Digest($path, $expected) {
    if (-not [IO.File]::Exists($path) -or $expected -notmatch '^[0-9a-fA-F]{64}$') { return $false }
    return (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash -eq $expected
}

function Find-Update {
    $release = Invoke-RestMethod -Uri "https://api.github.com/$api" -UseBasicParsing -TimeoutSec 25 -Headers @{
        Accept = 'application/vnd.github+json'
        'User-Agent' = 'Dzvinky-Updater'
    }
    $tag = [string]$release.tag_name
    if ($release.draft -or $release.prerelease -or $tag -notmatch '^v(\d{1,6}\.\d{1,6}\.\d{1,6})$') {
        throw 'Unexpected release version'
    }
    $version = $Matches[1]
    if ([version]$version -le [version]$Current) {
        Write-State $statusPath @{ state = 'current' }
        return
    }
    $asset = @($release.assets | Where-Object name -CEQ $assetName)
    if ($asset.Count -ne 1 -or $asset[0].size -lt 1 -or $asset[0].size -gt 40000000 -or
        $asset[0].digest -notmatch '^sha256:([a-fA-F0-9]{64})$') {
        throw 'Release asset or SHA-256 digest missing'
    }
    $digest = $Matches[1]
    $url = "https://github.com/$Repository/releases/download/$tag/$assetName"
    if (-not [string]::Equals($asset[0].browser_download_url, $url, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Unexpected download URL'
    }

    $destination = Join-Path $Directory "$version-$digest.exe"
    if (-not (Test-Digest $destination $digest)) {
        $temporary = "$destination.$([guid]::NewGuid().ToString('N')).tmp"
        try {
            Invoke-WebRequest -Uri $url -UseBasicParsing -TimeoutSec 120 -OutFile $temporary
            if ((Get-Item -LiteralPath $temporary).Length -ne $asset[0].size -or
                -not (Test-Digest $temporary $digest)) {
                throw 'Downloaded executable did not match its SHA-256 digest'
            }
            if ([IO.File]::Exists($destination)) {
                [IO.File]::Replace($temporary, $destination, [NullString]::Value)
            } else {
                [IO.File]::Move($temporary, $destination)
            }
        } finally {
            if ([IO.File]::Exists($temporary)) { [IO.File]::Delete($temporary) }
        }
    }
    Write-State $readyPath @{ version = $version; digest = $digest; repository = $Repository }
    Write-State $statusPath @{ state = 'ready'; version = $version }
}

function Install-Update {
    if ($ParentId -gt 0) {
        $parentProcess = Get-Process -Id $ParentId -ErrorAction SilentlyContinue
        if ($parentProcess -and -not $parentProcess.WaitForExit(120000)) {
            throw 'Application did not exit in time'
        }
    }
    if (-not [IO.File]::Exists($readyPath)) { return }
    $ready = Get-Content -LiteralPath $readyPath -Raw | ConvertFrom-Json
    if ($ready.repository -ine $Repository -or $ready.version -notmatch '^\d{1,6}\.\d{1,6}\.\d{1,6}$' -or
        $ready.digest -notmatch '^[a-fA-F0-9]{64}$' -or [version]$ready.version -le [version]$Current) {
        return
    }
    $payload = Join-Path $Directory "$($ready.version)-$($ready.digest).exe"
    if (-not (Test-Digest $payload $ready.digest)) { throw 'Stored update did not match its SHA-256 digest' }

    $file = [IO.FileInfo]::new($Executable)
    if ($file.Name -ine 'dzvinky.exe' -or -not $file.Exists) { throw 'Invalid application path' }
    $files = @($file.FullName)
    $root = $file.Directory
    if ($root.Name -ieq 'release' -and $root.Parent -and $root.Parent.Name -ieq 'target') {
        $root = $root.Parent.Parent
    }
    if ($root -and [IO.File]::Exists((Join-Path $root.FullName 'Cargo.toml')) -and
        [IO.File]::Exists((Join-Path $root.FullName 'start.bat'))) {
        $files = @($files + @((Join-Path $root.FullName 'dzvinky.exe'), (Join-Path $root.FullName 'target\release\dzvinky.exe')) |
            Where-Object { [IO.File]::Exists($_) } | Select-Object -Unique)
    }

    $staged = @()
    $applied = @()
    try {
        foreach ($target in $files) {
            $id = [guid]::NewGuid().ToString('N')
            $entry = @{ Target = $target; New = "$target.$id.updating"; Old = "$target.$id.previous" }
            $staged += $entry
            [IO.File]::Copy($payload, $entry.New)
            if (-not (Test-Digest $entry.New $ready.digest)) { throw 'Update staging failed verification' }
        }
        foreach ($entry in $staged) {
            [IO.File]::Replace($entry.New, $entry.Target, $entry.Old)
            $applied += $entry
        }
    } catch {
        foreach ($entry in $applied) {
            try { [IO.File]::Replace($entry.Old, $entry.Target, [NullString]::Value) } catch {}
        }
        throw
    } finally {
        foreach ($entry in $staged) {
            if ([IO.File]::Exists($entry.New)) { [IO.File]::Delete($entry.New) }
        }
    }
    foreach ($entry in $applied) {
        try { [IO.File]::Delete($entry.Old) } catch {}
    }
    [IO.File]::Delete($readyPath)
    [IO.File]::Delete($payload)
    Write-State $statusPath @{ state = 'installed'; version = $ready.version }
}

try {
    if ($Action -eq 'Check') { Find-Update } else { Install-Update }
} catch {
    Write-State $statusPath @{ state = 'error'; message = $_.Exception.Message }
    exit 1
}
