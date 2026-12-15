# Write DoGit's winget manifests (step 27) for one release, for
# `wingetcreate submit`. release.yml runs it after building the installer.
#
#   pwsh packaging/windows/winget.ps1 -Version 0.2.0 -Installer target\installer\DoGit-0.2.0-setup-x64.exe -OutDir target\winget
#
# The installer URL is where the GitHub Release puts it; the checksum is the
# file's. One installer, offered per user (the default, no admin) and for
# all users (`/ALLUSERS`, which asks for an administrator itself).
param(
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string] $Installer,
    [Parameter(Mandatory)] [string] $OutDir
)
$ErrorActionPreference = 'Stop'

$id = 'Doolooper.DoGit'
$repo = 'https://github.com/Doolooper/DoGit'
$url = "$repo/releases/download/v$Version/$(Split-Path $Installer -Leaf)"
$sha = (Get-FileHash $Installer -Algorithm SHA256).Hash
# Inno Setup's uninstall entry: the AppId in dogit.iss, then `_is1`.
$productCode = '{71ED1285-653D-4585-93F1-E6BC532A0A43}_is1'
$schema = '1.9.0'
$head = "# yaml-language-server: `$schema=https://aka.ms/winget-manifest"

$dir = Join-Path $OutDir "manifests/d/Doolooper/DoGit/$Version"
New-Item -ItemType Directory -Force $dir | Out-Null

@"
$head.version.$schema.schema.json
PackageIdentifier: $id
PackageVersion: $Version
DefaultLocale: en-US
ManifestType: version
ManifestVersion: $schema
"@ | Set-Content -Encoding utf8NoBOM (Join-Path $dir "$id.yaml")

@"
$head.installer.$schema.schema.json
PackageIdentifier: $id
PackageVersion: $Version
InstallerType: inno
InstallModes:
- interactive
- silent
- silentWithProgress
UpgradeBehavior: install
# DoGit runs the git command line for status and every write.
Dependencies:
  PackageDependencies:
  - PackageIdentifier: Git.Git
ProductCode: '$productCode'
ReleaseDate: $(Get-Date -Format 'yyyy-MM-dd')
Installers:
- Architecture: x64
  Scope: user
  InstallerUrl: $url
  InstallerSha256: $sha
  InstallerSwitches:
    Custom: /CURRENTUSER
- Architecture: x64
  Scope: machine
  InstallerUrl: $url
  InstallerSha256: $sha
  ElevationRequirement: elevatesSelf
  InstallerSwitches:
    Custom: /ALLUSERS
ManifestType: installer
ManifestVersion: $schema
"@ | Set-Content -Encoding utf8NoBOM (Join-Path $dir "$id.installer.yaml")

@"
$head.defaultLocale.$schema.schema.json
PackageIdentifier: $id
PackageVersion: $Version
PackageLocale: en-US
Publisher: Doolooper
PublisherUrl: https://github.com/Doolooper
PublisherSupportUrl: $repo/issues
PackageName: DoGit
PackageUrl: $repo
License: MIT
LicenseUrl: $repo/blob/main/LICENSE
ShortDescription: A small, fast desktop Git GUI.
Description: |-
  DoGit shows a repository's history as a commit graph, its diffs and blame
  with syntax highlighting, and covers the everyday work: staging,
  committing, branches, stashes, conflicts, fetch, pull and push. It reads
  with gitoxide and writes through the git command line, so your git
  config, hooks and credentials apply. Needs Git for Windows.
Moniker: dogit
Tags:
- git
- git-client
- git-gui
- version-control
ReleaseNotesUrl: $repo/releases/tag/v$Version
ManifestType: defaultLocale
ManifestVersion: $schema
"@ | Set-Content -Encoding utf8NoBOM (Join-Path $dir "$id.locale.en-US.yaml")

Get-ChildItem $dir | ForEach-Object { "--- $($_.Name)"; Get-Content $_ }
