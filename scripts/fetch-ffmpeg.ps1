# 下载 Windows 版 FFmpeg / FFprobe，放到 src-tauri/binaries/ 作为 sidecar 一起打进安装包。
# wx.exe 发送语音、视频消息时需要用到它们（转码），不打包的话用户还得自己装 FFmpeg。
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$dir = Join-Path $root 'src-tauri\binaries'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$ff = Join-Path $dir 'ffmpeg-x86_64-pc-windows-msvc.exe'
$fp = Join-Path $dir 'ffprobe-x86_64-pc-windows-msvc.exe'

if ((Test-Path $ff) -and (Test-Path $fp) -and ((Get-Item $ff).Length -gt 30MB) -and ((Get-Item $fp).Length -gt 30MB)) {
    Write-Host "ffmpeg / ffprobe 已存在: $dir"
    exit 0
}

$urls = @(
    'https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip',
    'https://gh-proxy.com/https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip'
)
$zip = Join-Path $env:TEMP 'wxbot-ffmpeg-win64.zip'
$tmp = Join-Path $env:TEMP 'wxbot-ffmpeg-win64'

foreach ($u in $urls) {
    try {
        Write-Host "下载 $u"
        Invoke-WebRequest -Uri $u -OutFile $zip -UseBasicParsing -TimeoutSec 900
        if (-not (Test-Path $zip) -or ((Get-Item $zip).Length -lt 30MB)) { Write-Host '文件不完整，换下一个地址'; continue }
        if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
        Expand-Archive -Path $zip -DestinationPath $tmp -Force
        $ffSrc = Get-ChildItem -Path $tmp -Recurse -Filter 'ffmpeg.exe' | Select-Object -First 1
        $fpSrc = Get-ChildItem -Path $tmp -Recurse -Filter 'ffprobe.exe' | Select-Object -First 1
        if (-not $ffSrc -or -not $fpSrc) { throw '压缩包里找不到 ffmpeg.exe / ffprobe.exe' }
        Copy-Item $ffSrc.FullName $ff -Force
        Copy-Item $fpSrc.FullName $fp -Force
        Write-Host ('完成: {0} ({1:N0} 字节)' -f $ff, (Get-Item $ff).Length)
        Write-Host ('完成: {0} ({1:N0} 字节)' -f $fp, (Get-Item $fp).Length)
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
        Remove-Item -Force $zip -ErrorAction SilentlyContinue
        exit 0
    } catch {
        Write-Host "下载失败: $_"
    }
}

throw '下载 ffmpeg 失败，请检查网络后重试'
