# Installs HUD on this PC, or replaces the installed one with the newest version:
#
#   irm https://github.com/__REPO__/releases/latest/download/install.ps1 | iex
#
# It downloads the newest release into a new folder, runs the installer in it, and removes that folder again. The program
# then keeps itself up to date. To remove it: Settings, Apps, HUD.
#
# $env:HUD_FROM names another place to download from.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue' # drawing it makes the download many times slower
    if (-not [Environment]::Is64BitOperatingSystem) { throw 'HUD needs a 64-bit Windows.' }
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    $from = if ($env:HUD_FROM) { $env:HUD_FROM } else { 'https://github.com/__REPO__/releases/latest/download' }
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ('hud-app-' + [guid]::NewGuid())
    New-Item -ItemType Directory $tmp | Out-Null
    try {
        Write-Host 'Downloading HUD...'
        Invoke-WebRequest "$from/hud-windows.zip" -OutFile "$tmp\hud.zip" -UseBasicParsing
        Expand-Archive "$tmp\hud.zip" "$tmp\app"
        $p = Start-Process "$tmp\app\hud-app.exe" '--install' -PassThru
        $null = $p.Handle # or its exit code is lost
        $p.WaitForExit() # not -Wait: that also waits for the HUD it starts
        if ($p.ExitCode -ne 0) { throw 'The installer of HUD reported a problem.' }
    }
    finally {
        Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }
}
