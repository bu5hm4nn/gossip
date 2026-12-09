# The Visual Studio installation version is independent of the selected MSVC toolset.
function Get-ReleaseVisualStudio([string]$HostArch, [string]$Target) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere -PathType Leaf)) {
        throw 'Visual Studio 2022 or 2026 is required.'
    }
    $instances = & $vswhere -products '*' -version '[17.0,19.0)' -format json | Out-String | ConvertFrom-Json
    foreach ($instance in ($instances | Sort-Object { [version]$_.installationVersion } -Descending)) {
        $path = $instance.installationPath
        if (Test-ReleaseMsvcTarget $path $HostArch $Target) { return $path }
    }
    throw "Visual Studio 2022 or 2026 with MSVC 14.44 ($HostArch host, $Target target) is required."
}

function Test-ReleaseMsvcTarget([string]$Instance, [string]$HostArch, [string]$Target) {
    $toolsetRoot = Join-Path $Instance 'VC/Tools/MSVC'
    if (-not (Test-Path -LiteralPath $toolsetRoot -PathType Container)) { return $false }
    $hostDirectory = if ($HostArch -eq 'amd64') { 'x64' } else { $HostArch }
    foreach ($toolset in (Get-ChildItem -LiteralPath $toolsetRoot -Directory -Filter '14.44.*')) {
        $bin = Join-Path $toolset.FullName "bin/Host$hostDirectory/$Target"
        if ((Test-Path -LiteralPath (Join-Path $bin 'cl.exe') -PathType Leaf) -and
            (Test-Path -LiteralPath (Join-Path $bin 'link.exe') -PathType Leaf) -and
            (Test-Path -LiteralPath (Join-Path $toolset.FullName "lib/$Target/libcmt.lib") -PathType Leaf)) {
            return $true
        }
    }
    return $false
}
