[CmdletBinding()]
param(
    [ValidateSet('x86_64-pc-windows-msvc')]
    [string]$Target = 'x86_64-pc-windows-msvc',
    [string]$OutputDirectory = 'dist',
    [string]$Python = 'python',
    [switch]$SkipBuild
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskPreviousFlags = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $taskRoot
try {
    $taskMetadata = (& cargo metadata --locked --offline --format-version 1 --filter-platform $Target) | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'Cannot read package metadata; fetch locked dependencies first' }
    if (-not $SkipBuild) {
        if ($env:RUSTFLAGS -and -not $taskPreviousFlags) {
            throw 'Use CARGO_ENCODED_RUSTFLAGS for custom release flags so path remapping can be appended safely'
        }
        $taskFlags = @()
        if ($taskPreviousFlags) { $taskFlags += $taskPreviousFlags.Split([char]31) }
        $taskFlags += "--remap-path-prefix=$taskRoot=/mixdock"
        foreach ($taskRegistry in @($taskMetadata.packages | Where-Object source -Like 'registry+*' | ForEach-Object {
            ([IO.DirectoryInfo](Split-Path -Parent $_.manifest_path)).Parent.Parent.Parent.FullName
        } | Sort-Object -Unique)) {
            $taskFlags += "--remap-path-prefix=$taskRegistry=/cargo-registry"
        }
        $env:CARGO_ENCODED_RUSTFLAGS = $taskFlags -join [char]31
        & cargo build --locked --release --workspace --target $Target
        if ($LASTEXITCODE -ne 0) { throw 'Release build failed' }
    }
    $taskVersion = ($taskMetadata.packages | Where-Object name -eq 'mixdock').version
    if ($taskVersion -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') { throw 'Invalid package version' }
    $taskOutput = [IO.Path]::GetFullPath((Join-Path $taskRoot $OutputDirectory))
    New-Item -ItemType Directory -Path $taskOutput -Force | Out-Null
    $taskName = "MixDock-$taskVersion-windows-x86_64"
    # A fresh staging directory prevents stale or private files entering archives.
    $taskStaging = Join-Path $taskRoot "target/package/$([Guid]::NewGuid().ToString('N'))"
    $taskPackage = Join-Path $taskStaging $taskName
    New-Item -ItemType Directory -Path $taskPackage -Force | Out-Null
    foreach ($taskExecutable in @('mixdock.exe', 'mixdock-vst-worker.exe')) {
        Copy-Item -LiteralPath "target/$Target/release/$taskExecutable" -Destination $taskPackage
    }
    foreach ($taskFile in @('README.md', 'LICENSE', 'NOTICE')) {
        Copy-Item -LiteralPath $taskFile -Destination $taskPackage
    }
    New-Item -ItemType Directory -Path "$taskPackage/docs" -Force | Out-Null
    foreach ($taskDoc in @('usage.md', 'releasing.md')) {
        Copy-Item -LiteralPath "docs/$taskDoc" -Destination "$taskPackage/docs"
    }
    New-Item -ItemType Directory -Path "$taskPackage/assets/fonts" -Force | Out-Null
    foreach ($taskFile in @('Inter-OFL.txt', 'NotoSansJP-OFL.txt')) {
        Copy-Item -LiteralPath "assets/fonts/$taskFile" -Destination "$taskPackage/assets/fonts"
    }
    New-Item -ItemType Directory -Path "$taskPackage/assets/licenses" -Force | Out-Null
    Copy-Item -LiteralPath 'assets/licenses/MPL-2.0.txt' -Destination "$taskPackage/assets/licenses"
    & $Python scripts/generate_notices.py --target $Target --output $taskPackage
    if ($LASTEXITCODE -ne 0) { throw 'Third-party notices are incomplete' }
    $taskRevision = (& git rev-parse HEAD).Trim()
    if ($LASTEXITCODE -ne 0) { throw 'Cannot identify source revision' }
    $taskRust = (& rustc --version).Trim()
    [ordered]@{ name = 'MixDock'; version = $taskVersion; target = $Target;
        revision = $taskRevision; source_dirty = [bool](& git status --porcelain);
        rustc = $taskRust; signed = $false;
        vendor_binaries_included = $false } | ConvertTo-Json | Set-Content -LiteralPath "$taskPackage/BUILD.json" -Encoding utf8
    $taskZip = Join-Path $taskOutput "$taskName.zip"
    if (Test-Path -LiteralPath $taskZip) { throw "Archive already exists: $taskZip" }
    Compress-Archive -LiteralPath $taskPackage -DestinationPath $taskZip -CompressionLevel Optimal
    $taskHash = (Get-FileHash -LiteralPath $taskZip -Algorithm SHA256).Hash.ToLowerInvariant()
    "$taskHash  $taskName.zip" | Set-Content -LiteralPath "$taskZip.sha256" -Encoding ascii
    & $Python scripts/check_package.py $taskZip
    if ($LASTEXITCODE -ne 0) { throw 'Release archive checks failed' }
    Write-Output "Created $taskName.zip and SHA-256 checksum"
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $taskPreviousFlags
    Pop-Location
}
