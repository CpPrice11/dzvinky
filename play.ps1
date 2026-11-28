param(
  [Parameter(Mandatory = $true)][string]$FilePath,
  [int]$Volume = 85,
  [int]$MaxSeconds = 900
)

$ErrorActionPreference = 'Stop'
if (-not (Test-Path -LiteralPath $FilePath -PathType Leaf)) {
  exit 2
}

Add-Type -AssemblyName PresentationCore
Add-Type -AssemblyName WindowsBase

$script:exitCode = $null
$script:opened = $false
$player = New-Object System.Windows.Media.MediaPlayer
$player.Volume = [Math]::Max(0.0, [Math]::Min(1.0, $Volume / 100.0))
$player.add_MediaOpened({
    $script:opened = $true
    if (-not $player.HasAudio) {
      $script:exitCode = 3
    }
  })
$player.add_MediaFailed({ $script:exitCode = 3 })
$player.add_MediaEnded({
    if ($null -eq $script:exitCode) {
      $script:exitCode = 0
    }
  })

$sw = [System.Diagnostics.Stopwatch]::StartNew()
$frame = New-Object System.Windows.Threading.DispatcherFrame
$timer = New-Object System.Windows.Threading.DispatcherTimer
$timer.Interval = [TimeSpan]::FromMilliseconds(150)

$timer.add_Tick({
    $elapsed = $sw.Elapsed.TotalSeconds
    if ($null -eq $script:exitCode) {
      if (-not $script:opened -and $elapsed -gt 8) {
        $script:exitCode = 3
      }
      elseif ($elapsed -gt $MaxSeconds) {
        $script:exitCode = 4
      }
    }
    if ($null -ne $script:exitCode) {
      $timer.Stop()
      $frame.Continue = $false
    }
  })

try {
  $player.Open([Uri]::new((Resolve-Path -LiteralPath $FilePath).Path))
  $player.Play()
  $timer.Start()
  [System.Windows.Threading.Dispatcher]::PushFrame($frame)
}
finally {
  $timer.Stop()
  $player.Close()
}
exit $script:exitCode
