# Windows smoke test of the CLI from PowerShell. Usage: smoke.ps1 <path to rhumbly.exe>
param([Parameter(Mandatory)][string]$Binary)

$ErrorActionPreference = 'Stop'
$Binary = (Resolve-Path -LiteralPath $Binary).Path
$base = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [IO.Path]::GetTempPath() }
$root = Join-Path $base "rhumbly smoke pwsh $(Get-Random)"
$repository = Join-Path $root 'temp repo'
$script:failed = 0

function Invoke-Git {
    $output = git @args
    if ($LASTEXITCODE -ne 0) { throw "git $args failed with exit code $LASTEXITCODE" }
    $output
}

function Test-Command([string]$Name, [string]$Expected, [string[]]$Arguments) {
    $output = & $Binary @Arguments 2>&1 | Out-String
    $problems = @()
    if ($LASTEXITCODE -ne 0) { $problems += "exit code $LASTEXITCODE" }
    if (-not $output.Contains($Expected)) { $problems += "expected '$Expected'" }
    if ($output.Contains('\\?\')) { $problems += 'output contains \\?\' }
    if ($problems) {
        $script:failed++
        Write-Host "FAIL ${Name}: $($problems -join ', ')`n$output"
    } else {
        Write-Host "PASS $Name"
    }
}

New-Item -ItemType Directory -Path (Join-Path $repository 'src') | Out-Null
Push-Location -LiteralPath $repository
try {
    Invoke-Git init -q
    Invoke-Git config core.autocrlf true
    Set-Content -Path src/main.rs -Value 'fn helper() -> u32 { 1 }', 'fn main() { let _ = helper(); }'
    Invoke-Git add src/main.rs
    Invoke-Git -c user.name=smoke -c user.email=smoke@example.invalid commit -q -m fixture
    Remove-Item src/main.rs
    Invoke-Git checkout -q -- src/main.rs
    # Without CRLF on disk and a clean tree, the impact check would prove nothing.
    $endings = Invoke-Git ls-files --eol src/main.rs
    if ($endings -notmatch 'i/lf\s+w/crlf') { throw "fixture is not a CRLF checkout: $endings" }
    if (Invoke-Git status --porcelain) { throw 'fixture checkout is not clean' }

    Test-Command 'init' 'init:' 'init'
    Test-Command 'index' 'generation 1' 'index'
    Test-Command 'symbol' 'function helper' 'symbol', 'helper'
    Test-Command 'callers' 'main:' 'callers', 'helper'
    Test-Command 'search' 'src/main.rs:' 'search', 'helper'
    Test-Command 'context' 'function helper' 'context', 'change helper'
    Test-Command 'status' 'status: fresh' 'status'
    Test-Command 'impact-clean-checkout' '"changed_files": []' '--format', 'json', 'impact', '--base', 'HEAD'
    Test-Command 'ast-backslash-path' 'rhumbly.ast.v1' 'ast', 'src\main.rs'
    Test-Command 'help' 'Usage:' 'help'
} finally {
    Pop-Location
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}

if ($script:failed) {
    Write-Host "$script:failed check(s) failed"
    exit 1
}
exit 0
