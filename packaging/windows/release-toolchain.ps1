# The Visual Studio installation version is independent of the selected MSVC toolset.
function Get-ReleaseVisualStudio {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    $instance = & $vswhere -latest -products '*' -version '[17.0,19.0)' -property installationPath
    if (-not $instance) { throw 'Visual Studio 2022 or 2026 is required.' }
    $instance
}

function Get-ReleaseMsvcTargets([string]$Instance, [string]$HostArch) {
    $toolsets = Get-ChildItem (Join-Path $Instance 'VC/Tools/MSVC') -Directory -Filter '14.44.*'
    foreach ($target in @('arm64', 'x64')) {
        foreach ($toolset in $toolsets) {
            $bin = Join-Path $toolset.FullName "bin/Host$HostArch/$target"
            if ((Test-Path (Join-Path $bin 'cl.exe')) -and
                (Test-Path (Join-Path $bin 'link.exe')) -and
                (Test-Path (Join-Path $toolset.FullName "lib/$target/libcmt.lib"))) {
                $target
                break
            }
        }
    }
}
