param([switch]$SkipBuild, [string]$OutputDirectory = 'artifacts')
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path $PSScriptRoot -Parent
Push-Location $projectRoot
try {
    if (-not $SkipBuild) {
        & cargo build --manifest-path native/Cargo.toml --release --target x86_64-pc-windows-msvc
        if ($LASTEXITCODE -ne 0) { throw 'Rust release build failed' }
    }
    $source = Join-Path $projectRoot 'native/target/x86_64-pc-windows-msvc/release/HomeNAS.exe'
    # Inspect PE imports without depending on dumpbin or Python on the build machine.
    $bytes = [IO.File]::ReadAllBytes($source)
    $pe = [BitConverter]::ToInt32($bytes, 0x3c)
    if ([BitConverter]::ToUInt16($bytes, $pe + 4) -ne 0x8664) { throw 'Expected x64 PE' }
    $optional = $pe + 24
    if ([BitConverter]::ToUInt16($bytes, $optional) -ne 0x20b) { throw 'Expected PE32+' }
    $sectionCount = [BitConverter]::ToUInt16($bytes, $pe + 6)
    $sectionTable = $optional + [BitConverter]::ToUInt16($bytes, $pe + 20)
    function Resolve-Rva([uint32]$rva) {
        for ($i = 0; $i -lt $sectionCount; $i++) {
            $s = $sectionTable + 40 * $i
            $va = [BitConverter]::ToUInt32($bytes, $s + 12)
            $size = [Math]::Max([BitConverter]::ToUInt32($bytes, $s + 8), [BitConverter]::ToUInt32($bytes, $s + 16))
            if ($rva -ge $va -and $rva -lt ($va + $size)) {
                return [int]($rva - $va + [BitConverter]::ToUInt32($bytes, $s + 20))
            }
        }
        throw "Invalid PE RVA $rva"
    }
    function Read-PeString([uint32]$rva) {
        $start = Resolve-Rva $rva
        $end = $start
        while ($bytes[$end] -ne 0) { $end++ }
        [Text.Encoding]::ASCII.GetString($bytes, $start, $end - $start)
    }
    $imports = @()
    $rva = [BitConverter]::ToUInt32($bytes, $optional + 120)
    if ($rva) {
        $offset = Resolve-Rva $rva
        while ([BitConverter]::ToUInt32($bytes, $offset + 12)) {
            $imports += Read-PeString ([BitConverter]::ToUInt32($bytes, $offset + 12))
            $offset += 20
        }
    }
    $delayRva = [BitConverter]::ToUInt32($bytes, $optional + 112 + 13 * 8)
    if ($delayRva) { throw 'Unexpected delay imports: manual audit required' }
    $allowed = @('kernel32.dll','ntdll.dll','user32.dll','shell32.dll','advapi32.dll','bcrypt.dll','bcryptprimitives.dll','crypt32.dll','ws2_32.dll','iphlpapi.dll','userenv.dll','secur32.dll','ole32.dll','oleaut32.dll','gdi32.dll','comctl32.dll','shlwapi.dll','propsys.dll','runtimeobject.dll','netapi32.dll','ncrypt.dll','psapi.dll','dbghelp.dll','dwmapi.dll','winmm.dll','version.dll','msvcrt.dll','normaliz.dll')
    foreach ($dll in $imports) {
        if ($dll.ToLowerInvariant() -notin $allowed -and $dll -notmatch '^api-ms-win-') { throw "Unexpected runtime DLL: $dll" }
        if ($dll -match '^(vcruntime|msvcp|concrt|ucrtbase)') { throw "Non-static CRT dependency: $dll" }
    }
    $artifacts = New-Item -ItemType Directory -Force (Join-Path $projectRoot $OutputDirectory)
    $destination = Join-Path $artifacts.FullName 'HomeNAS.exe'
    Copy-Item -LiteralPath $source -Destination $destination -Force
    $hash = (Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  HomeNAS.exe" | Set-Content -Encoding ascii (Join-Path $artifacts.FullName 'HomeNAS.exe.sha256')
    $version = [Diagnostics.FileVersionInfo]::GetVersionInfo($destination)
    [ordered]@{ name='HomeNAS'; version=$version.ProductVersion; target='x86_64-pc-windows-msvc'; builtAt=[DateTime]::UtcNow.ToString('o'); sha256=$hash; bytes=(Get-Item $destination).Length; imports=$imports; acceptance='candidate: clean Windows and interactive acceptance pending' } |
        ConvertTo-Json -Depth 4 | Set-Content -Encoding utf8 (Join-Path $artifacts.FullName 'HomeNAS.version.json')
    Write-Host "Packaged $destination"
    Write-Host "SHA-256 $hash"
} finally { Pop-Location }
