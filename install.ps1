$ErrorActionPreference = "Stop"

if ($PSVersionTable.PSVersion.Major -lt 6) {
  [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
}
if (-not [Environment]::Is64BitOperatingSystem) {
  throw "The Nexa installer requires 64-bit Windows."
}

$repository = "pigeonmal/nexa"
$release = Invoke-RestMethod -Headers @{ "User-Agent" = "nexa-installer" } -Uri "https://api.github.com/repos/$repository/releases/latest"
$version = [string]$release.tag_name
if ($version.StartsWith("v")) { $version = $version.Substring(1) }
if ($version -notmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') {
  throw "GitHub returned an invalid Nexa version: $version"
}

$customHome = [bool]$env:NEXA_HOME
if ($customHome) {
  $nexaHome = $env:NEXA_HOME
} else {
  $nexaHome = Join-Path $env:LOCALAPPDATA "Nexa"
}
$target = "x86_64-pc-windows-msvc"
$filename = "nexa-$version-$target.exe"
$releaseUrl = "https://github.com/$repository/releases/download/v$version/$filename"
$toolchainDir = Join-Path $nexaHome "toolchains/$version/$target"
$binDir = Join-Path $nexaHome "bin"
New-Item -ItemType Directory -Force -Path $toolchainDir, $binDir | Out-Null

$binaryTemp = Join-Path $toolchainDir "nexa.exe.download"
$checksumTemp = Join-Path $toolchainDir "nexa.exe.sha256.download"
try {
  Invoke-WebRequest -Headers @{ "User-Agent" = "nexa-installer" } -Uri $releaseUrl -OutFile $binaryTemp
  Invoke-WebRequest -Headers @{ "User-Agent" = "nexa-installer" } -Uri "$releaseUrl.sha256" -OutFile $checksumTemp
  $expected = ((Get-Content -Raw $checksumTemp).Trim() -split '\s+')[0].ToLowerInvariant()
  if ($expected -notmatch '^[0-9a-f]{64}$') { throw "The Nexa release has an invalid SHA-256 checksum." }
  $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $binaryTemp).Hash.ToLowerInvariant()
  if ($actual -ne $expected) { throw "Nexa checksum verification failed." }

  $toolchainBinary = Join-Path $toolchainDir "nexa.exe"
  $launcher = Join-Path $binDir "nexa.exe"
  Move-Item -Force $binaryTemp $toolchainBinary
  Copy-Item -Force $toolchainBinary "$launcher.download"
  Move-Item -Force "$launcher.download" $launcher
  Set-Content -NoNewline -Encoding ascii -Path (Join-Path $nexaHome "default-version") -Value $version
} finally {
  Remove-Item -Force -ErrorAction SilentlyContinue $binaryTemp, $checksumTemp
}

if ($customHome) {
  [Environment]::SetEnvironmentVariable("NEXA_HOME", $nexaHome, "User")
}
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
$entries = @($userPath -split ';' | Where-Object { $_ -and $_.TrimEnd('\') -ne $binDir.TrimEnd('\') })
$entries += $binDir
[Environment]::SetEnvironmentVariable("Path", ($entries -join ';'), "User")
Write-Host "Installed Nexa $version for $target in $nexaHome. Open a new terminal to use nexa."
