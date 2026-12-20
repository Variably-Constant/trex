# Runs every session the README and the wiki show against tools built from
# the tree this script is in, through the project's own runners, and says
# whether each page's output is what the page shows:
#
#   console     tests/wiki_examples.rs, against the trex binary its build makes
#   python      python/tests/test_wiki_examples.py, against the trex package
#               built here
#   powershell  powershell/tests/Documentation.Tests.ps1, against the module
#               built here
#
# All three run whatever the others answer. The script exits with 0 when all
# three pass and with 1 when any fails, naming each one that did.
#
# It runs on Windows and needs, outside the tree: cargo, Python 3.11 or later
# as `python`, cargo-pwrs, and Pester 5.7.1, or the Pester module that
# PWRS_PESTER_PATH names. The Python sessions run in a virtual environment of
# their own under target\wiki-examples, with pytest installed into it.
#
# The console runner reads the corpus's file-type fixtures from the folder
# TREX_CORPUS names, else from target\corpus. Where TREX_CORPUS is not set and
# VC_SITE_REPO names a folder with a target\corpus in it, as the wiki host's
# examples check sets it to the repository's own folder, the corpus there is
# read.
#
# usage: pwsh -NoProfile -NonInteractive -File tools/Invoke-WikiExamples.ps1

[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if (-not $IsWindows) {
    Write-Output 'Invoke-WikiExamples: the sessions the pages show are what pwsh 7 and the tools write on Windows, and the script runs there alone'
    exit 1
}

$repo = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$work = Join-Path $repo 'target\wiki-examples'
New-Item -ItemType Directory -Force -Path $work | Out-Null

if (-not $env:TREX_CORPUS -and $env:VC_SITE_REPO) {
    $corpus = Join-Path $env:VC_SITE_REPO 'target\corpus'
    if (Test-Path -LiteralPath $corpus -PathType Container) {
        $env:TREX_CORPUS = $corpus
    }
}
Write-Output ('corpus: {0}' -f $(if ($env:TREX_CORPUS) { $env:TREX_CORPUS } else { Join-Path $repo 'target\corpus' }))

# Runs `$File` with `$Arguments` in `$Folder`, the command and its output
# written to the host as they come, and answers its exit status alone.
function Invoke-Native([string] $Folder, [string] $File, [string[]] $Arguments) {
    Write-Host ('> {0} {1}' -f $File, ($Arguments -join ' '))
    Push-Location -LiteralPath $Folder
    try {
        & $File @Arguments | Out-Host
        $LASTEXITCODE
    } finally {
        Pop-Location
    }
}

$failed = [System.Collections.Generic.List[string]]::new()

# The console sessions: the test builds the trex binary and runs each page's
# commands with it.
Write-Output '== console'
if ((Invoke-Native $repo 'cargo' @('test', '-p', 'trex-re', '--profile', 'release-test', '--test', 'wiki_examples')) -ne 0) {
    $failed.Add('console (tests/wiki_examples.rs)')
}

# The Python sessions: the package's native module built by cargo goes where
# maturin's mixed layout puts it, beside the package's source in python\trex,
# and pytest runs from python\, so the package there is the one imported.
Write-Output '== python'
$pythonFailed = $true
if ((Invoke-Native $repo 'cargo' @('build', '-p', 'trex-py', '--profile', 'release-test')) -eq 0) {
    Copy-Item -Force -LiteralPath (Join-Path $repo 'target\release-test\trex_py.dll') -Destination (Join-Path $repo 'python\trex\trex.pyd')
    $venv = Join-Path $work 'venv'
    $python = Join-Path $venv 'Scripts\python.exe'
    if ((Test-Path -LiteralPath $python -PathType Leaf) -or (Invoke-Native $repo 'python' @('-m', 'venv', $venv)) -eq 0) {
        if ((Invoke-Native $repo $python @('-m', 'pip', 'install', '--quiet', '--disable-pip-version-check', 'pytest')) -eq 0) {
            $pythonFailed = (Invoke-Native (Join-Path $repo 'python') $python @('-m', 'pytest', '-q', '-p', 'no:cacheprovider', 'tests/test_wiki_examples.py')) -ne 0
        }
    }
}
if ($pythonFailed) {
    $failed.Add('python (python/tests/test_wiki_examples.py)')
}

# The PowerShell sessions: the module builds as the README says, with link
# time optimization off and its code in many units so a fresh tree builds it
# sooner; the code it runs is the same.
Write-Output '== powershell'
$env:CARGO_PROFILE_RELEASE_LTO = 'off'
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '256'
$powershellFailed = $true
if ((Invoke-Native (Join-Path $repo 'powershell') 'cargo' @('pwrs', 'build', '--release')) -eq 0) {
    $env:PWRS_MODULE = Join-Path $repo 'powershell\target\pwrs\Trex'
    if ($env:PWRS_PESTER_PATH) {
        Import-Module -Force $env:PWRS_PESTER_PATH
    } else {
        Import-Module -Force Pester -RequiredVersion 5.7.1
    }
    $config = New-PesterConfiguration
    $config.Run.Path = Join-Path $repo 'powershell\tests\Documentation.Tests.ps1'
    $config.Run.PassThru = $true
    $config.Output.Verbosity = 'Normal'
    $result = Invoke-Pester -Configuration $config
    $powershellFailed = $result.Result -ne 'Passed'
}
if ($powershellFailed) {
    $failed.Add('powershell (powershell/tests/Documentation.Tests.ps1)')
}

if ($failed.Count -gt 0) {
    Write-Output ('Invoke-WikiExamples: {0} of 3 runners failed: {1}' -f $failed.Count, ($failed -join '; '))
    exit 1
}
Write-Output 'Invoke-WikiExamples: every console, Python and PowerShell session shows what its page shows'
exit 0
