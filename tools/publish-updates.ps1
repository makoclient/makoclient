param(
  [ValidateSet("stable", "experimental")]
  [string]$Channel = "stable",
  [string]$Version,
  [string]$BaseUrl = "https://updates.makoclient.com"
)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$root = Split-Path $PSScriptRoot -Parent
if (-not $Version) {
  $Version = (Get-Content (Join-Path $root "crates\mako-launcher\tauri.conf.json") -Raw | ConvertFrom-Json).version
}
# Releases of the Slint launcher, from tools/package-launcher-slint.py. The Tauri releases up to 0.1.x were in
# .local\release, so an old one can never be published from here by mistake.
$releases = Join-Path $root ".local\release-slint"
$release = Join-Path $releases "$Channel\$Version"
$tested = Join-Path $releases "experimental\$Version"
if ($Channel -eq "stable" -and (Test-Path (Join-Path $tested "latest.json"))) {
  # Everybody gets the very files that Experimental has tried. Only the addresses in latest.json change.
  if (Test-Path $release) { Remove-Item $release -Recurse -Force }
  New-Item -ItemType Directory -Force (Split-Path $release) | Out-Null
  Copy-Item $tested $release -Recurse
  $manifest = Join-Path $release "latest.json"
  $text = [IO.File]::ReadAllText($manifest).Replace("$BaseUrl/experimental/", "$BaseUrl/stable/")
  [IO.File]::WriteAllText($manifest, $text)
}
if (-not (Test-Path (Join-Path $release "latest.json"))) {
  throw "No release in $release. Build it first: python tools\package-launcher-slint.py windows --release --channel $Channel"
}
if (Get-ChildItem $release -Recurse -File | Where-Object { $_.Name -match "(?i)(^|[-_. ])dev([-_. ]|$)" }) {
  throw "$release contains a Dev build. Dev builds are never published."
}

function Invoke-Wrangler {
  param([string[]]$Arguments)
  & npx --yes wrangler@4 @Arguments
  if ($LASTEXITCODE -ne 0) { throw "wrangler $($Arguments -join ' ') failed with exit code $LASTEXITCODE" }
}

# Where a file of the live channel goes in the site folder. The address comes from the update server, so it may only
# name a plain path below the site: no "..", no hidden files, no drive.
function Get-SiteFile {
  param([string]$Url, [string]$What)
  if (-not $Url.StartsWith("$BaseUrl/", [StringComparison]::Ordinal)) { throw "Unexpected $What URL in a live channel: $Url" }
  $parts = $Url.Substring($BaseUrl.Length + 1).Split("/")
  foreach ($part in $parts) {
    if ($part -notmatch "\A[A-Za-z0-9_-][A-Za-z0-9._-]*\z") { throw "Unexpected $What URL in a live channel: $Url" }
  }
  return Join-Path $site ($parts -join "\")
}

function Test-Older {
  param([string]$Candidate, [string]$Than)
  $candidateBase, $candidatePre = $Candidate.Split("-", 2)
  $thanBase, $thanPre = $Than.Split("-", 2)
  $order = ([version]$candidateBase).CompareTo([version]$thanBase)
  if ($order -ne 0) { return $order -lt 0 }
  return [bool]$candidatePre -and -not $thanPre
}

# The number of the key in a signature (base64 of a minisign file).
function Get-KeyId {
  param([string]$Signature)
  $lines = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($Signature)).Split("`n")
  return [BitConverter]::ToString([Convert]::FromBase64String($lines[1].Trim()), 2, 8)
}

function Get-Live {
  param([string]$Name)
  try {
    return Invoke-RestMethod "$BaseUrl/$Name/latest.json" -TimeoutSec 20
  } catch {
    # A deploy replaces the whole site. Going on without a channel that only did not answer would delete it.
    if ([int]$_.Exception.Response.StatusCode -ne 404) { throw "Cannot read the live $Name channel, so nothing was published: $_" }
    return $null
  }
}

$new = Get-Content (Join-Path $release "latest.json") -Raw | ConvertFrom-Json
if ($new.version -ne $Version) { throw "$release holds version $($new.version), not $Version." }
$installer = $new.platforms.'windows-x86_64-nsis'
if (-not $installer) { throw "latest.json in $release has no windows-x86_64-nsis entry." }
foreach ($platform in $new.platforms.PSObject.Properties) {
  $url = $platform.Value.url
  if (-not $url.StartsWith("$BaseUrl/$Channel/$Version/", [StringComparison]::Ordinal)) { throw "Wrong address in latest.json: $url" }
  if (-not (Test-Path (Join-Path $release $url.Substring($url.LastIndexOf("/") + 1)))) { throw "$url is not in $release." }
}
$stable = Get-Live "stable"
$signed = $stable.platforms.'windows-x86_64-nsis'.signature
if ($signed -and (Get-KeyId $signed) -ne (Get-KeyId $installer.signature)) {
  throw "This release is signed with another key than the live one. No installed launcher would accept it."
}

& npx --yes wrangler@4 whoami *> $null
if ($LASTEXITCODE -ne 0) { throw "Not logged in to Cloudflare. Run: npx wrangler login" }

$site = Join-Path $root ".local\updates-site"
if (Test-Path $site) { Remove-Item $site -Recurse -Force }
New-Item -ItemType Directory -Force $site | Out-Null

$liveVersions = @{}
foreach ($other in @("stable", "experimental") | Where-Object { $_ -ne $Channel }) {
  $live = Get-Live $other
  if (-not $live) {
    Write-Host "No live $other channel yet."
    continue
  }
  $liveVersions[$other] = $live.version
  $dir = Join-Path $site $other
  New-Item -ItemType Directory -Force $dir | Out-Null
  $live | ConvertTo-Json -Depth 8 | Set-Content (Join-Path $dir "latest.json") -Encoding utf8
  foreach ($platform in $live.platforms.PSObject.Properties) {
    $url = $platform.Value.url
    $file = Get-SiteFile $url "artifact"
    if (-not (Test-Path $file)) {
      New-Item -ItemType Directory -Force (Split-Path $file) | Out-Null
      Invoke-WebRequest $url -OutFile $file -TimeoutSec 600
    }
    $files = $platform.Value.files
    if ($files) {
      $listFile = Get-SiteFile $files.url "file list"
      if (-not (Test-Path $listFile)) {
        New-Item -ItemType Directory -Force (Split-Path $listFile) | Out-Null
        Invoke-WebRequest $files.url -OutFile $listFile -TimeoutSec 60
      }
      foreach ($entry in (Get-Content $listFile -Raw | ConvertFrom-Json).files) {
        if ($entry.url -notmatch "^file-[0-9a-f]{64}$") { throw "Unexpected file URL in $($files.url): $($entry.url)" }
        $entryFile = Join-Path (Split-Path $listFile) $entry.url
        if (-not (Test-Path $entryFile)) {
          $entryUrl = $files.url.Substring(0, $files.url.LastIndexOf("/") + 1) + $entry.url
          Invoke-WebRequest $entryUrl -OutFile $entryFile -TimeoutSec 600
        }
      }
    }
  }
}

$target = Join-Path $site "$Channel\$Version"
New-Item -ItemType Directory -Force $target | Out-Null
# The zip is only for the GitHub release. It is larger than the host allows.
Get-ChildItem $release -File | Where-Object { $_.Name -ne "latest.json" -and $_.Extension -ne ".zip" } | ForEach-Object {
  if ($_.Length -gt 25MB) { throw "$($_.Name) is larger than 25 MiB, the most the update host takes per file." }
  Copy-Item $_.FullName $target
}
Copy-Item (Join-Path $release "latest.json") (Join-Path $site "$Channel\latest.json")

if ($Channel -eq "stable") {
  $experimental = $liveVersions["experimental"]
  if (-not $experimental -or (Test-Older $experimental $Version)) {
    New-Item -ItemType Directory -Force (Join-Path $site "experimental") | Out-Null
    Copy-Item (Join-Path $release "latest.json") (Join-Path $site "experimental\latest.json") -Force
    Write-Host "The experimental channel also gets $Version."
  }
}

@"
/*/latest.json
  Cache-Control: no-cache
/*
  X-Content-Type-Options: nosniff
"@ | Set-Content (Join-Path $site "_headers") -Encoding ascii

Invoke-Wrangler @("deploy", "--config", (Join-Path $root "tools\updates-worker\wrangler.jsonc"))

Write-Host ""
Write-Host "Published $Version to the $Channel channel: $BaseUrl/$Channel/latest.json"

if ($Channel -eq "stable") {
  $repo = "makoclient/makoclient"
  $assets = "MakoClient-$Version-windows-x64-setup.exe", "MakoClient-$Version-windows-x64.zip", "SHA256SUMS-windows" |
    ForEach-Object { Join-Path $release $_ }
  & gh release view "v$Version" --repo $repo --json tagName | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "No GitHub release v$Version, so the x64 files are not on GitHub. Create it, then run this script again." }
  & gh release upload "v$Version" @assets --repo $repo --clobber
  if ($LASTEXITCODE -ne 0) { throw "Upload of the x64 files to GitHub release v$Version failed" }
  Write-Host "Added the x64 files to GitHub release v$Version."
}
