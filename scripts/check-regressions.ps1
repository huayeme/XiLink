# Cargo exits successfully when a test is deleted, disabled or ignored.
# Require an actual passing result in each profile, not just a nonzero test count.
$ErrorActionPreference = 'Stop'
$required = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'required-tests.txt') |
    Where-Object { $_.Trim() }
if (!$required) { throw 'The required regression test list is empty.' }

$originalTarget = $env:CARGO_TARGET_DIR
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    if (!$originalTarget) {
        $env:CARGO_TARGET_DIR = Join-Path ([IO.Path]::GetTempPath()) 'xilink-build'
    }
    foreach ($profile in 'debug', 'release') {
        $arguments = @('test', '--locked', '--workspace')
        if ($profile -eq 'release') { $arguments += '--release' }
        $passed = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        & cargo @arguments -- --format pretty --color never | ForEach-Object {
            if ($_ -cmatch '^test (\S+) \.\.\. ok$') {
                [void]$passed.Add($Matches[1])
            }
            $_
        }
        if ($LASTEXITCODE -ne 0) { throw "Cargo tests failed ($profile)." }
        $missing = $required | Where-Object { !$passed.Contains($_) }
        if ($missing) { throw "Required tests did not pass ($profile): $($missing -join ', ')" }
        Write-Host "Verified $($required.Count) required regression tests ($profile)."
    }
}
finally {
    Pop-Location
    $env:CARGO_TARGET_DIR = $originalTarget
}
