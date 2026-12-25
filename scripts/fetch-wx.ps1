# 下载 agent-wechat 的 wx.exe（微信协议 daemon），放到 src-tauri/binaries/wx-x86_64-pc-windows-msvc.exe
# 该文件体积约 105MB，不提交进 git；CI 构建和本地构建前执行本脚本即可。
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$dir = Join-Path $root 'src-tauri\binaries'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$dest = Join-Path $dir 'wx-x86_64-pc-windows-msvc.exe'

if ((Test-Path $dest) -and ((Get-Item $dest).Length -gt 50MB)) {
    Write-Host "wx.exe 已存在: $dest"
    exit 0
}

$urls = @(
    'https://github.com/thisnick/agent-wechat/releases/download/v4.16.0/wx-v4.16.0-win32-x64.exe',
    'https://gh-proxy.com/https://github.com/thisnick/agent-wechat/releases/download/v4.16.0/wx-v4.16.0-win32-x64.exe'
)

foreach ($u in $urls) {
    try {
        Write-Host "下载 $u"
        Invoke-WebRequest -Uri $u -OutFile $dest -UseBasicParsing -TimeoutSec 600
        if ((Test-Path $dest) -and ((Get-Item $dest).Length -gt 50MB)) {
            Write-Host ("完成: {0} ({1:N0} 字节)" -f $dest, (Get-Item $dest).Length)
            exit 0
        }
        Write-Host '文件不完整，重试下一个地址'
    } catch {
        Write-Host "下载失败: $_"
    }
}

throw '下载 wx.exe 失败，请检查网络后重试'