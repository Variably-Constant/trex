BeforeAll {
    . (Join-Path $PSScriptRoot 'Common.ps1')
    Import-TrexModule
}

Describe 'Edit-TrexText' {
    It 'renders a template with a typed slice in place of each match' {
        'mail bob@x.com now' | Edit-TrexText '\E:e' '[${e:domain}]' | Should -BeExactly 'mail [x.com] now'
    }

    It 'writes the letters of a template in any script' {
        $before = 'f' + [char]0xFC + 'r '
        'mail bob@x.com now' | Edit-TrexText '\E:e' ($before + '${e:user}') | Should -BeExactly ('mail ' + $before + 'bob now')
    }

    It 'refuses a part that the kind of the register does not have, in every template' {
        $says = '*kind number, which has no part ``host``;*'
        { 'a 1' | Edit-TrexText '\N:n' '${n:host}' -ErrorAction Stop } | Should -Throw $says
        { (New-TrexPattern '\N:n').Replace('a 1', '${n:host}') } | Should -Throw $says
        { 'a 1' | Select-TrexMatch '\N:n' -Format '${n:host}' -ErrorAction Stop } | Should -Throw $says
        { 'a 1' | Group-TrexMatch '\N:n' -Key '${n:host}' -ErrorAction Stop } | Should -Throw $says
    }

    It 'replaces each match with what a script block returns for $_' {
        'a 1 b 22' | Edit-TrexText '\N' -ScriptBlock { [int]$_.Text * 2 } | Should -BeExactly 'a 2 b 44'
    }

    It 'gives the script block the match as its first argument too' {
        'a 1 b 22' | Edit-TrexText '\N:n' -ScriptBlock { param($m) "<$($m.Captures.n)>" } | Should -BeExactly 'a <1> b <22>'
    }

    It 'replaces only the first matches with -MaxCount' {
        'a 1 b 22' | Edit-TrexText '\N' 'X' -MaxCount 1 | Should -BeExactly 'a X b 22'
    }

    It 'rewrites a file in place, and leaves it under -WhatIf' {
        $file = Join-Path $TestDrive 'mail.txt'
        Write-TrexTestFile -Path $file -Text "mail bob@x.com now`n"
        Edit-TrexText '\E' '<m>' -Path $file -InPlace -WhatIf
        [System.IO.File]::ReadAllText($file) | Should -BeExactly "mail bob@x.com now`n"
        Edit-TrexText '\E' '<m>' -Path $file -InPlace -Confirm:$false
        [System.IO.File]::ReadAllText($file) | Should -BeExactly "mail <m> now`n"
    }

    It 'writes the unified diff a file would take with -Diff' {
        $file = Join-Path $TestDrive 'diff.txt'
        Write-TrexTestFile -Path $file -Text "a 1`nb 2`n"
        $diff = Edit-TrexText '\N' 'X' -Path $file -Diff
        $diff | Should -Match '@@'
        $diff | Should -Match '\+a X'
        [System.IO.File]::ReadAllText($file) | Should -BeExactly "a 1`nb 2`n"
    }

    It 'warns once, at the end, where no file has a match' {
        $dir = Join-Path $TestDrive 'unmatched'
        New-Item -ItemType Directory -Path $dir | Out-Null
        foreach ($name in 'a.txt', 'b.txt') {
            Write-TrexTestFile -Path (Join-Path $dir $name) -Text "a 1`n"
        }
        $quiet = @{ WarningVariable = 'said'; WarningAction = 'SilentlyContinue' }
        foreach ($mode in @{ Diff = $true }, @{ InPlace = $true; Confirm = $false }, @{ Interactive = $true }) {
            Edit-TrexText 'nowhere' 'X' -Path $dir @mode @quiet | Should -BeNullOrEmpty
            "$said" | Should -BeExactly 'no match in 2 files, so nothing is changed'
            Protect-TrexText 'nowhere' -Path $dir @mode @quiet | Should -BeNullOrEmpty
            "$said" | Should -BeExactly 'no match in 2 files, so nothing is changed'
        }
        Get-ChildItem -LiteralPath $dir | Edit-TrexText 'nowhere' 'X' -InPlace -Confirm:$false @quiet
        "$said" | Should -BeExactly 'no match in 2 files, so nothing is changed'
        Edit-TrexText 'nowhere' 'X' -Path (Join-Path $dir 'a.txt') @quiet | Should -BeExactly "a 1`n"
        "$said" | Should -BeLike 'no match in *a.txt, so nothing is changed'
        Edit-TrexText '\N' 'X' -Path $dir -InPlace -Confirm:$false @quiet
        $said | Should -BeNullOrEmpty
    }

    It 'puts each change to the person with -Interactive, writing nothing where the host cannot ask' {
        $file = Join-Path $TestDrive 'review.txt'
        Write-TrexTestFile -Path $file -Text "an old word`n"
        { Edit-TrexText '"old"' 'new' -Path $file -Interactive -ErrorAction Stop } | Should -Throw '*NonInteractive*'
        [System.IO.File]::ReadAllText($file) | Should -BeExactly "an old word`n"
    }

    It 'warns of a binary file named outright and passes over one a walk finds' {
        $dir = Join-Path $TestDrive 'bins'
        New-Item -ItemType Directory -Path $dir | Out-Null
        $bin = Join-Path $dir 'b.bin'
        [System.IO.File]::WriteAllBytes($bin, [byte[]](0x61, 0x62, 0x00, 0x63))
        foreach ($mode in @{ Diff = $true }, @{ InPlace = $true; Confirm = $false }, @{}) {
            Edit-TrexText '"ab"' 'XY' -Path $bin @mode -WarningVariable said -WarningAction SilentlyContinue | Should -BeNullOrEmpty
            "$said" | Should -BeLike '*b.bin holds a NUL byte and is binary; -Binary reads it'
        }
        [System.IO.File]::ReadAllBytes($bin) | Should -Be ([byte[]](0x61, 0x62, 0x00, 0x63))
        Edit-TrexText '"ab"' 'XY' -Path $dir -Diff -WarningVariable walked -WarningAction SilentlyContinue | Should -BeNullOrEmpty
        $walked | Should -BeNullOrEmpty
    }

    It 'refuses two of -InPlace, -Diff and -Interactive, and -ShowSkipped or -Explain without a review' {
        $file = Join-Path $TestDrive 'both.txt'
        Write-TrexTestFile -Path $file -Text "a 1`n"
        { Edit-TrexText '\N' 'X' -Path $file -InPlace -Diff -ErrorAction Stop } | Should -Throw '*give one*'
        { Edit-TrexText '\N' 'X' -Path $file -Diff -ShowSkipped -ErrorAction Stop } | Should -Throw '*only -Interactive*'
        { Edit-TrexText '\N' 'X' -Path $file -InPlace -Explain -ErrorAction Stop } | Should -Throw '*give -Interactive*'
    }

    It 'finds the matches with the engine -Backend names, the device saying when it cannot take them' {
        $file = Join-Path $TestDrive 'engine.txt'
        Write-TrexTestFile -Path $file -Text "a 1`nb 22`n"
        Edit-TrexText '\N' 'X' -Path $file -Diff -Backend Cpu | Should -Match '\+b X'
        $diff = Edit-TrexText '\N' 'X' -Path $file -Diff -Backend Gpu -Verbose 4>&1
        ($diff | Where-Object { $_ -is [string] }) | Should -Match '\+b X'
        @($diff | Where-Object { $_ -is [System.Management.Automation.VerboseRecord] }).Count | Should -Be 1
        'a 1 b 22' | Edit-TrexText '\N' 'X' -Backend Gpu -MaxCount 1 | Should -BeExactly 'a X b 22'
    }
}

Describe 'Protect-TrexText' {
    It 'masks each match and keeps the fields named' {
        'mail bob@x.com now' | Protect-TrexText '\E:e' -Keep e:domain | Should -BeExactly 'mail ****x.com now'
    }

    It 'masks with the character given' {
        'mail bob@x.com now' | Protect-TrexText '\E' -Mask '#' | Should -BeExactly 'mail ######### now'
    }

    It 'keeps every character but letters and digits with -Mask shape' {
        $masked = 'mail bob@x.com now' | Protect-TrexText '\E' -Mask shape
        $masked.Length | Should -Be 'mail bob@x.com now'.Length
        $masked.Substring(8, 1) | Should -BeExactly '@'
        $masked | Should -Not -Match 'bob'
    }

    It 'leaves no letter and no digit of any script readable with -Mask shape' {
        $name = 'J' + [char]0xFC + 'rgen K' + [char]0xF6 + 'hler 7'
        $name | Protect-TrexText '\W:first \W:last \N:n' -Mask shape | Should -BeExactly 'aaaaaa aaaaaa 0'
    }

    It 'masks an address with letters of any script whole, and no text beside it' {
        $name = 'j' + [char]0xFC + 'rgen@m' + [char]0xFC + 'ller.de'
        $contact = "$([char]0x8054)$([char]0x7CFB)"
        "mail $name, ${contact}ann@example.com$contact" | Protect-TrexText '\E' |
            Should -BeExactly ('mail ' + '*' * 16 + ", $contact" + '*' * 15 + $contact)
        (Select-TrexMatch '\E' -InputObject "$contact$name").Text | Should -BeExactly $name
    }

    It 'refuses a -Keep naming a register the pattern does not bind' {
        { 'x' | Protect-TrexText '\E:e' -Keep 'z:domain' -ErrorAction Stop } | Should -Throw '*-Keep error*'
    }

    It 'refuses a -Keep naming a part that the kind of the register does not have' {
        $file = Join-Path $TestDrive 'card.txt'
        Write-TrexTestFile -Path $file -Text "4111 1111 1111 1111`n"
        { '4111 1111 1111 1111' | Protect-TrexText '\{creditcard}:card' -Keep 'card:host' -ErrorAction Stop } |
            Should -Throw '*kind creditcard, which has no part ``host``;*'
        { Protect-TrexText '\{creditcard}:card' -Keep 'card:host' -Path $file -InPlace -Confirm:$false -ErrorAction Stop } |
            Should -Throw '*has no part ``host``;*'
        [System.IO.File]::ReadAllText($file) | Should -BeExactly "4111 1111 1111 1111`n"
    }

    It 'masks all of a value that does not have the kept part, and warns once' {
        $said = $null
        $masked = 'ann@example.com 4111', '5222 77' |
            Protect-TrexText '(\E | \N):v' -Keep 'v:domain' -WarningVariable said -WarningAction SilentlyContinue
        $masked | Should -Be @('****example.com ****', '**** **')
        @($said).Count | Should -Be 1
        "$said" | Should -BeExactly '-Keep v:domain: a value does not have this part, so all of the value is masked'
        $said = $null
        'ann@example.com' | Protect-TrexText '(\E | \N):v' -Keep 'v:domain' -WarningVariable said -WarningAction SilentlyContinue |
            Should -BeExactly '****example.com'
        $said | Should -BeNullOrEmpty
    }

    It 'masks a file in place, and leaves it under -WhatIf' {
        $file = Join-Path $TestDrive 'mask.txt'
        Write-TrexTestFile -Path $file -Text "mail bob@x.com now`n"
        Protect-TrexText '\E' -Path $file -InPlace -WhatIf
        [System.IO.File]::ReadAllText($file) | Should -BeExactly "mail bob@x.com now`n"
        Protect-TrexText '\E' -Path $file -InPlace -Confirm:$false
        [System.IO.File]::ReadAllText($file) | Should -BeExactly "mail ********* now`n"
    }

    It 'masks a value inside quotes too, in a string and in a file' {
        $record = '{"email":"ann@example.com","note":"to \"bob@example.com\""}'
        $masked = $record -replace '(ann|bob)@example\.com', ('*' * 15)
        Select-TrexMatch '\E' -InputObject $record | Should -BeNullOrEmpty
        $record | Protect-TrexText '\E' | Should -BeExactly $masked
        '"ann@x.com"' | Protect-TrexText '\E:e' -Keep e:domain | Should -BeExactly '"****x.com"'
        $file = Join-Path $TestDrive 'quoted.json'
        Write-TrexTestFile -Path $file -Text "$record`n"
        Protect-TrexText '\E' -Path $file -Diff | Should -Match ([regex]::Escape("+$masked"))
        Protect-TrexText '\E' -Path $file -InPlace -Confirm:$false
        [System.IO.File]::ReadAllText($file) | Should -BeExactly "$masked`n"
    }

    It 'leaves the text inside quotes under a condition on the whole input, and warns once' {
        $said = $null
        $masked = 'ann@x.com "ann@x.com"', '"eve@x.com"' |
            Protect-TrexText '@novel \E' -WarningVariable said -WarningAction SilentlyContinue
        $masked | Should -Be @('********* "ann@x.com"', '"eve@x.com"')
        @($said).Count | Should -Be 1
        "$said" | Should -BeExactly '@novel compares with the rest of the input, so the text inside quotes is not searched; without this condition it is'
    }

    It 'puts each masking to the person with -Interactive, writing nothing where the host cannot ask' {
        $file = Join-Path $TestDrive 'review-mask.txt'
        Write-TrexTestFile -Path $file -Text "mail bob@x.com now`n"
        { Protect-TrexText '\E' -Path $file -Interactive -Explain -ErrorAction Stop } | Should -Throw '*NonInteractive*'
        [System.IO.File]::ReadAllText($file) | Should -BeExactly "mail bob@x.com now`n"
        { Protect-TrexText '\E' -Path $file -InPlace -Interactive -ErrorAction Stop } | Should -Throw '*give one*'
        { Protect-TrexText '\E' -Path $file -Diff -ShowSkipped -ErrorAction Stop } | Should -Throw '*only -Interactive*'
        { Protect-TrexText '\E' -Path $file -Diff -Explain -ErrorAction Stop } | Should -Throw '*give -Interactive*'
    }
}
