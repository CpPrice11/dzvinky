$ErrorActionPreference = 'Stop'
$updater = Join-Path $PSScriptRoot '../updater.ps1'
$repo = 'CpPrice11/dzvinky'
$root = Join-Path $env:TEMP ('dzvinky-feed-test-' + [guid]::NewGuid())
$project = Join-Path $root 'project'
$cache = Join-Path $project 'updates'
$nested = Join-Path $project 'target/release'
$null = New-Item -ItemType Directory -Path $nested,$cache,(Join-Path $project 'data') -Force
$exe = Join-Path $project 'dzvinky.exe'
$other = Join-Path $nested 'dzvinky.exe'
$schedule = Join-Path $project 'data/schedule.json'
foreach ($path in @($exe,$other,$schedule,(Join-Path $project 'Cargo.toml'),(Join-Path $project 'start.bat'))) {
    [IO.File]::WriteAllText($path, 'original')
}
$fixture = Join-Path $root 'fixture.exe'
[IO.File]::WriteAllText($fixture, 'new executable fixture')
$global:DzvinkyUpdateFixture = @{
    repo = $repo
    tag = 'v0.2.1'
    payload = $fixture
    digest = (Get-FileHash -LiteralPath $fixture).Hash
}
function Invoke-RestMethod {
    param($Uri,[switch]$UseBasicParsing,$TimeoutSec,$Headers)
    $mock = $global:DzvinkyUpdateFixture
    if ($Uri -ne "https://api.github.com/repos/$($mock.repo)/releases/latest") { throw 'Incorrect metadata URL' }
    [pscustomobject]@{
        tag_name = $mock.tag
        assets = @([pscustomobject]@{
            name = 'dzvinky-windows-x64.exe'
            size = (Get-Item -LiteralPath $mock.payload).Length
            digest = "sha256:$($mock.digest)"
            browser_download_url = "https://github.com/$($mock.repo)/releases/download/$($mock.tag)/dzvinky-windows-x64.exe"
        })
    }
}
function Invoke-WebRequest {
    param($Uri,[switch]$UseBasicParsing,$TimeoutSec,$OutFile)
    $mock = $global:DzvinkyUpdateFixture
    if ($Uri -ne "https://github.com/$($mock.repo)/releases/download/$($mock.tag)/dzvinky-windows-x64.exe") { throw 'Incorrect asset URL' }
    [IO.File]::Copy($mock.payload, $OutFile)
}
function Read-State($name) {
    Get-Content -LiteralPath (Join-Path $cache $name) -Raw | ConvertFrom-Json
}

try {
    & $updater -Action Check -Repository $repo -Current '0.2.0' -Directory $cache
    if ((Read-State 'status.json').state -ne 'ready') { throw ((Read-State 'status.json').message) }
    $ready = Read-State 'ready.json'
    if ($ready.version -ne '0.2.1') { throw 'Version was not prepared' }
    $staged = Join-Path $cache "$($ready.version)-$($ready.digest).exe"

    [IO.File]::WriteAllText($staged, 'modified fixture')
    & $updater -Action Install -Repository $repo -Current '0.2.0' -Directory $cache -Executable $other
    if ((Read-State 'status.json').state -ne 'error' -or [IO.File]::ReadAllText($other) -ne 'original') {
        throw 'Modified executable passed validation'
    }
    & $updater -Action Check -Repository $repo -Current '0.2.0' -Directory $cache
    & $updater -Action Install -Repository $repo -Current '0.2.0' -Directory $cache -Executable $other
    if ((Read-State 'status.json').state -ne 'installed') { throw ((Read-State 'status.json').message) }
    foreach ($path in @($exe,$other)) {
        if ((Get-FileHash -LiteralPath $path).Hash -ne $ready.digest) { throw 'Executable was not replaced' }
    }
    if ([IO.File]::ReadAllText($schedule) -ne 'original') { throw 'Schedule was modified' }
    & $updater -Action Check -Repository $repo -Current '0.2.1' -Directory $cache
    if ((Read-State 'status.json').state -ne 'current') { throw 'Same-version update was not rejected' }
    Write-Output 'Updater smoke test passed'
    exit 0
} finally {
    Remove-Variable -Scope Global -Name DzvinkyUpdateFixture
}
