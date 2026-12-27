# Every PowerShell example the README and the wiki show, run against the
# module this build produced and compared with the output the page shows,
# as tests/wiki_examples.rs holds the console examples to the trex binary.
#
# The pages show what pwsh 7 writes on Windows, so the examples run there;
# Windows PowerShell 5.1 formats tables and truncation differently.

BeforeDiscovery {
    $repo = [System.IO.Path]::GetFullPath((Join-Path (Join-Path $PSScriptRoot '..') '..'))
    $wiki = Join-Path (Join-Path $repo 'wiki') 'content'
    $candidates = @(Join-Path $repo 'README.md') + @(Get-ChildItem -LiteralPath $wiki -Recurse -Filter '*.md' | ForEach-Object { $_.FullName })
    $pages = @(foreach ($candidate in $candidates) {
            if (Select-String -LiteralPath $candidate -Pattern '^PS> ' -CaseSensitive -Quiet) {
                @{ Page = $candidate.Substring($repo.Length + 1); Full = $candidate }
            }
        })
}

BeforeAll {
    . (Join-Path $PSScriptRoot 'Common.ps1')
    . (Join-Path $PSScriptRoot 'Documentation.ps1')
    Import-TrexModule

    # The session as a new PowerShell process has it: no atoms declared, the
    # system clock, UTC, and slash dates read day first.
    function Reset-TrexDocumentedSession {
        Unregister-TrexAtom -All -Confirm:$false
        Set-TrexClock -SystemClock -TimeZoneOffset 0 -DateOrder DayFirst -Confirm:$false
    }
}

Describe 'Documented examples' -Skip:(-not ($PSVersionTable.PSEdition -eq 'Core' -and $IsWindows)) {
    It 'finds a tabbed page among the pages it runs' {
        $repo = [System.IO.Path]::GetFullPath((Join-Path (Join-Path $PSScriptRoot '..') '..'))
        $tabbed = Join-Path $repo 'wiki/content/docs/how-to/search-files/the-default-command.md'
        @(Read-TrexDocumentedPage -Path $tabbed | Where-Object Kind -eq 'Example').Count | Should -BeGreaterThan 0
    }

    It 'reads every PS> line of <Page> as a command' -ForEach $pages {
        $read = @(Read-TrexDocumentedPage -Path $Full | ForEach-Object { $_.Line })
        $prompts = @(Select-String -LiteralPath $Full -Pattern '^PS> ' -CaseSensitive | ForEach-Object { $_.LineNumber })
        $unread = @($prompts | Where-Object { $read -notcontains $_ })
        $unread -join ', ' | Should -BeNullOrEmpty -Because 'a PS> line outside a block that begins with one is an example nothing runs'
    }

    It 'shows what <Page> runs' -ForEach $pages {
        # An example must also work in a script with strict mode, where reading
        # a property of an empty result is an error.
        Set-StrictMode -Version Latest
        Reset-TrexDocumentedSession
        try {
            $root = Join-Path $TestDrive ([System.Guid]::NewGuid().ToString('N'))
            $failures = @(Invoke-TrexDocumentedPage -Path $Full -Root $root)
            $failures -join "`n`n" | Should -BeNullOrEmpty
        } finally {
            Reset-TrexDocumentedSession
        }
    }
}

Describe 'Help links' {
    It 'opens the section of the reference that documents each cmdlet' {
        $repo = [System.IO.Path]::GetFullPath((Join-Path (Join-Path $PSScriptRoot '..') '..'))
        $reference = Join-Path (Join-Path (Join-Path (Join-Path (Join-Path $repo 'wiki') 'content') 'docs') 'reference') 'powershell'
        $site = 'https://wiki.variablyconstant.com/trex/reference/powershell/'
        $cmdlets = @(Get-Command -Module Trex -CommandType Cmdlet)
        $cmdlets.Count | Should -BeGreaterOrEqual 55
        $wrong = foreach ($cmdlet in $cmdlets) {
            $section = "/#$($cmdlet.Name.ToLowerInvariant())"
            $uri = [string] $cmdlet.HelpUri
            if (-not ($uri.StartsWith($site) -and $uri.EndsWith($section))) {
                "$($cmdlet.Name): $uri"
                continue
            }
            $page = Join-Path $reference ($uri.Substring($site.Length, $uri.Length - $site.Length - $section.Length) + '.md')
            if (-not (Select-String -LiteralPath $page -Pattern "^## $($cmdlet.Name)$" -CaseSensitive -Quiet)) {
                "$($cmdlet.Name): no heading in $page"
            }
        }
        @($wrong) | Should -BeNullOrEmpty
    }
}

Describe 'Script files' {
    It 'have a byte order mark where they have a character past ASCII' {
        # Windows PowerShell 5.1 reads a script without a mark in the code page
        # of the system.
        $files = @(Get-ChildItem -LiteralPath $PSScriptRoot, $env:PWRS_MODULE -Recurse -File |
                Where-Object { $_.Extension -in '.ps1', '.psm1', '.psd1' })
        $files.Count | Should -BeGreaterThan 20
        $latin = [System.Text.Encoding]::GetEncoding(28591)
        $wrong = foreach ($file in $files) {
            $text = $latin.GetString([System.IO.File]::ReadAllBytes($file.FullName))
            $marked = $text.StartsWith($latin.GetString([byte[]](0xEF, 0xBB, 0xBF)), [System.StringComparison]::Ordinal)
            if (-not $marked -and $text -match '[\x80-\xFF]') { $file.FullName }
        }
        @($wrong) | Should -BeNullOrEmpty
    }
}
