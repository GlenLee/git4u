# Git4U 宣传片配音：按 promo/vo.json 生成配音（MiMo-V2.5-TTS，无 Key 时回落到本机 Yaoyao），
# 混入轻柔底垫后写回 promo/git4u-promo.mp4（视频流直接复制，不重渲）。
# 用法：
#   powershell -ExecutionPolicy Bypass -File scripts/voice.ps1
#   powershell -ExecutionPolicy Bypass -File scripts/voice.ps1 -AudioOnly -Out C:\tmp\vo.wav
param(
  [switch]$AudioOnly,
  [string]$Out,
  [string]$Video
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$promo = Join-Path $root 'promo'
if (-not $Out) { $Out = Join-Path $env:TEMP 'git4u-promo-audio.wav' }
if (-not $Video) { $Video = Join-Path $promo 'git4u-promo.mp4' }
$voDir = Join-Path $env:TEMP 'git4u-vo'

$cfg = Get-Content (Join-Path $promo 'vo.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$lines = @($cfg.lines)
$total = [double]$cfg.duration

# MIMO_API_KEY: 真实环境变量优先，其次 promo/.env（不入库）
$envFile = Join-Path $promo '.env'
if (-not $env:MIMO_API_KEY -and (Test-Path $envFile)) {
  $line = Get-Content $envFile -Encoding UTF8 | Where-Object { $_ -match '^\s*MIMO_API_KEY\s*=' } | Select-Object -First 1
  if ($line) { $env:MIMO_API_KEY = ($line -split '=', 2)[1].Trim().Trim('"').Trim("'") }
}

if (Test-Path $voDir) { Remove-Item $voDir -Recurse -Force }
New-Item -ItemType Directory -Path $voDir | Out-Null

# ---------------- voice-over ----------------
if ($env:MIMO_API_KEY) {
  Write-Host 'voice: MiMo-V2.5-TTS'
  node (Join-Path $PSScriptRoot 'tts.mjs') $voDir
  if ($LASTEXITCODE -ne 0) { throw 'MiMo TTS failed' }
} else {
  Write-Host 'voice: local Yaoyao (set MIMO_API_KEY for MiMo-V2.5-TTS)'
  Add-Type -AssemblyName System.Runtime.WindowsRuntime
  $asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
      $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
    })[0]
  function Await($op, $t) {
    $task = $asTask.MakeGenericMethod($t).Invoke($null, @($op))
    $task.Wait(-1) | Out-Null
    $task.Result
  }
  $null = [Windows.Media.SpeechSynthesis.SpeechSynthesizer, Windows.Media, ContentType = WindowsRuntime]
  $null = [Windows.Storage.Streams.DataReader, Windows.Storage.Streams, ContentType = WindowsRuntime]
  $synth = [Windows.Media.SpeechSynthesis.SpeechSynthesizer]::new()

  for ($i = 0; $i -lt $lines.Count; $i++) {
    $ssml = '<speak version="1.0" xmlns="http://www.w3.org/2001/10/synthesis" xml:lang="zh-CN"><voice name="Microsoft Yaoyao"><prosody rate="0%" pitch="-2%">' + $lines[$i].text + '</prosody></voice></speak>'
    $stream = Await ($synth.SynthesizeSsmlToStreamAsync($ssml)) ([Windows.Media.SpeechSynthesis.SpeechSynthesisStream])
    $reader = [Windows.Storage.Streams.DataReader]::new($stream)
    $size = [uint32]$stream.Size
    Await ($reader.LoadAsync($size)) ([uint32]) | Out-Null
    $bytes = New-Object byte[] $size
    $reader.ReadBytes($bytes)
    [IO.File]::WriteAllBytes((Join-Path $voDir ("vo{0}.wav" -f ($i + 1))), $bytes)
  }
}

# ---------------- 逐句时长与电平 ----------------
$speechChain = 'highpass=f=90,equalizer=f=220:t=q:w=1:g=2,equalizer=f=3200:t=q:w=1.2:g=-1.5,acompressor=threshold=-18dB:ratio=3:attack=8:release=120'
function Get-SpeechPeak([string]$file) {
  $log = Join-Path $env:TEMP ('vo-peak-' + [guid]::NewGuid().ToString('N') + '.log')
  & cmd /c "ffmpeg -hide_banner -i `"$file`" -af `"$speechChain,volumedetect`" -f null - 2> `"$log`""
  $line = Select-String -Path $log -Pattern 'max_volume: (-?[0-9.]+) dB'
  Remove-Item $log -Force -ErrorAction SilentlyContinue
  if ($line) { [double]$line.Matches[0].Groups[1].Value } else { -12.0 }
}
$gains = @()
for ($i = 0; $i -lt $lines.Count; $i++) {
  $file = Join-Path $voDir ("vo{0}.wav" -f ($i + 1))
  $dur = [double](& ffprobe -v error -show_entries format=duration -of csv=p=0 $file)
  $next = if ($i + 1 -lt $lines.Count) { [double]$lines[$i + 1].at } else { $total }
  if ([double]$lines[$i].at + $dur -gt $next - 0.15) {
    throw ("配音第 {0} 句 {1:N2}s，会压到下一句（{2}s 开始）" -f ($i + 1), $dur, $next)
  }
  $peak = Get-SpeechPeak $file
  $gain = [Math]::Round([Math]::Pow(10, ((-4.0 - $peak) / 20)), 3)
  $gains += [Math]::Max(0.2, [Math]::Min(6.0, $gain))
  "vo{0}: {1:N2}s @ {2}s, peak {3:N1} dB -> gain {4}" -f ($i + 1), $dur, $lines[$i].at, $peak, $gains[$i] | Write-Host
}

# ---------------- 底垫 + 人声 ----------------
$padSrc = "aevalsrc=0.05*sin(2*PI*110*t)+0.045*sin(2*PI*164.81*t)+0.035*sin(2*PI*220*t)+0.03*sin(2*PI*329.63*t):s=48000:d=$total"

$graph = @()
for ($i = 0; $i -lt $lines.Count; $i++) {
  $ms = [int]([double]$lines[$i].at * 1000)
  $graph += "[$($i + 1)]adelay=${ms}:all=1,$speechChain,volume=$($gains[$i])[v$($i + 1)]"
}
$voMixIn = (1..$lines.Count | ForEach-Object { "[v$_]" }) -join ''
$graph += "$voMixIn" + "amix=inputs=$($lines.Count):normalize=0,alimiter=limit=0.95,asplit=2[voKey][voMix]"
$graph += "[0]lowpass=f=1500,afade=t=in:st=0:d=2,afade=t=out:st=$($total - 3):d=3[pad]"
$graph += '[pad][voKey]sidechaincompress=threshold=0.02:ratio=8:attack=12:release=400[padDuck]'
$graph += '[padDuck][voMix]amix=inputs=2:normalize=0,volume=1.2,alimiter=limit=0.95,apad=whole_dur=' + $total + '[mix]'

$ffArgs = @('-y', '-loglevel', 'error', '-f', 'lavfi', '-i', $padSrc)
foreach ($i in 1..$lines.Count) { $ffArgs += @('-i', (Join-Path $voDir "vo$i.wav")) }
$ffArgs += @('-filter_complex', ($graph -join ';'), '-map', '[mix]', '-t', "$total", '-ac', '2', '-c:a', 'pcm_s16le', $Out)

& ffmpeg @ffArgs
if ($LASTEXITCODE -ne 0) { throw 'audio build failed' }

if ($AudioOnly) {
  Write-Host "audio: $Out"
  return
}

# ---------------- 写回视频（音频重编码，视频流复制） ----------------
if (-not (Test-Path $Video)) { throw "找不到视频：$Video" }
$tmpMp4 = Join-Path ([IO.Path]::GetDirectoryName($Video)) ('.' + [IO.Path]::GetFileNameWithoutExtension($Video) + '.new.mp4')
& ffmpeg -y -loglevel error -i $Video -i $Out -map '0:v:0' -map '1:a:0' `
  -c:v copy -c:a aac -b:a 192k -movflags +faststart $tmpMp4
if ($LASTEXITCODE -ne 0) {
  Remove-Item $tmpMp4 -Force -ErrorAction SilentlyContinue
  throw 'remux failed'
}

# 播放器占用时退到 -v2，避免覆盖失败
$bak = Join-Path $promo 'git4u-promo-silent.mp4'
$moved = $false
for ($i = 0; $i -lt 6; $i++) {
  try { Move-Item $Video $bak -ErrorAction Stop; $moved = $true; break } catch { Start-Sleep -Milliseconds 800 }
}
if (-not $moved) {
  $alt = Join-Path $promo 'git4u-promo-v2.mp4'
  Move-Item $tmpMp4 $alt
  Write-Host "视频正在被占用，新片写到：$alt"
  Get-Item $alt | Select-Object FullName, @{n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } }
  return
}
Move-Item $tmpMp4 $Video
Write-Host "silent backup: $bak"
Get-Item $Video | Select-Object FullName, @{n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } }, LastWriteTime
