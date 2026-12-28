# Installs a codevello release on Windows. No administrator rights needed.
#
#   irm https://raw.githubusercontent.com/niccasWilliams/codevello/main/install.ps1 | iex
#
# CODEVELLO_VERSION      release to install, e.g. 0.3.1 (default: latest)
# CODEVELLO_INSTALL_DIR  target directory (default: %LOCALAPPDATA%\Programs\codevello)

# The script block keeps the preferences set below from leaking into the caller's session.
& {
    $ErrorActionPreference = 'Stop'
    # The progress bar of Windows PowerShell 5.1 slows a download down many times over.
    $ProgressPreference = 'SilentlyContinue'

    $repo = 'niccasWilliams/codevello'
    $version = if ($env:CODEVELLO_VERSION) { $env:CODEVELLO_VERSION } else { 'latest' }
    $installDir = if ($env:CODEVELLO_INSTALL_DIR) { $env:CODEVELLO_INSTALL_DIR }
                  else { Join-Path $env:LOCALAPPDATA 'Programs\codevello' }

    # Windows on ARM runs the x64 build through emulation.
    $archive = 'codevello-x86_64-pc-windows-msvc.zip'
    $base = if ($version -eq 'latest') { "https://github.com/$repo/releases/latest/download" }
            else { "https://github.com/$repo/releases/download/v$($version.TrimStart('v'))" }

    $tmp = Join-Path ([IO.Path]::GetTempPath()) "codevello-$([Guid]::NewGuid())"
    New-Item -ItemType Directory -Path $tmp | Out-Null
    $protocols = [Net.ServicePointManager]::SecurityProtocol
    try {
        # Windows PowerShell 5.1 does not offer TLS 1.2 unless asked to. Added to what the
        # session allows and taken back afterwards, so nothing else in it changes.
        [Net.ServicePointManager]::SecurityProtocol = $protocols -bor [Net.SecurityProtocolType]::Tls12

        Write-Host "Downloading $archive ($version)"
        Invoke-WebRequest -UseBasicParsing "$base/$archive" -OutFile (Join-Path $tmp $archive)
        Invoke-WebRequest -UseBasicParsing "$base/SHA256SUMS" -OutFile (Join-Path $tmp 'SHA256SUMS')

        $entry = Get-Content (Join-Path $tmp 'SHA256SUMS') | Where-Object { $_ -match "\s$([regex]::Escape($archive))$" }
        if (-not $entry) { throw "$archive is not listed in SHA256SUMS" }
        $expected = ($entry -split '\s+')[0]
        $actual = (Get-FileHash (Join-Path $tmp $archive) -Algorithm SHA256).Hash
        if ($expected -ne $actual) { throw "Checksum mismatch for $archive" }

        Expand-Archive (Join-Path $tmp $archive) -DestinationPath $tmp -Force
        New-Item -ItemType Directory -Force -Path $installDir | Out-Null
        Copy-Item (Join-Path $tmp 'codevello.exe') (Join-Path $installDir 'codevello.exe') -Force
    }
    finally {
        [Net.ServicePointManager]::SecurityProtocol = $protocols
        Remove-Item -Recurse -Force $tmp
    }

    $installed = & (Join-Path $installDir 'codevello.exe') --version
    if ($LASTEXITCODE -ne 0) { throw "$installDir\codevello.exe does not run on this system" }
    Write-Host "Installed $installed to $installDir"

    # Read and written through the registry: the .NET call returns entries such as
    # %USERPROFILE%\bin already expanded and would store them back as fixed paths.
    $environment = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    $unexpanded = [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames
    $userPath = [string]$environment.GetValue('Path', '', $unexpanded)
    if (($userPath -split ';') -notcontains $installDir) {
        $newPath = (@($userPath.TrimEnd(';'), $installDir) | Where-Object { $_ }) -join ';'
        $environment.SetValue('Path', $newPath, [Microsoft.Win32.RegistryValueKind]::ExpandString)
        # Removing a variable that does not exist changes nothing, but tells running programs
        # that the environment changed, which a plain registry write does not.
        [Environment]::SetEnvironmentVariable('CODEVELLO_PATH_NOTICE', $null, 'User')
        $env:Path = "$env:Path;$installDir"
        Write-Host "Added $installDir to your user PATH. Open a new terminal to run 'codevello' from anywhere."
    }
    $environment.Close()
}
