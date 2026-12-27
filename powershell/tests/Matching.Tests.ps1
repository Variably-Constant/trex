BeforeAll {
    . (Join-Path $PSScriptRoot 'Common.ps1')
    Import-TrexModule
}

Describe 'Select-TrexMatch over text' {
    It 'writes a match with its span, text and registers' {
        $m = Select-TrexMatch '\E:e' -InputObject 'ping bob@x.com'
        $m | Should -BeOfType ([Trex.Match])
        $m.Start | Should -Be 5
        $m.Length | Should -Be 9
        $m.Text | Should -BeExactly 'bob@x.com'
        $m.Captures.e | Should -BeExactly 'bob@x.com'
        $m.Groups[0].Name | Should -BeExactly 'e'
        $m.Groups[0].Kind | Should -BeExactly 'email'
    }

    It 'gives $null for a register that took no part, an empty text for one that matched nothing, and lists in Groups only those that took part' {
        # The first group of (a)|(b) takes no part in a match of b; the group
        # of (a*)b takes part and matches nothing.
        $m = Select-TrexMatch (New-TrexPattern -Bytes '(a)|(b)') -InputObject 'b'
        $m.Captures.ContainsKey('1') | Should -BeTrue
        $null -eq $m.Captures['1'] | Should -BeTrue
        $m.Captures['2'] | Should -BeExactly 'b'
        @($m.Groups.Name) | Should -Be @('2')
        $m = Select-TrexMatch (New-TrexPattern -Bytes '(a*)b') -InputObject 'b'
        $null -eq $m.Captures['1'] | Should -BeFalse
        $m.Captures['1'] | Should -BeExactly ''
        @($m.Groups.Name) | Should -Be @('1')
        # A token pattern's branch the match does not take, the same way.
        $m = Select-TrexMatch '\W:k | \N:v' -InputObject 'abc'
        $m.Captures.k | Should -BeExactly 'abc'
        $null -eq $m.Captures.v | Should -BeTrue
        @($m.Groups.Name) | Should -Be @('k')
    }

    It 'reads the strings piped in as the lines of one input, and each on its own under -PerString' {
        $lines = 'ping bob@x.com', 'nothing here', 'and ann@y.org'
        $found = $lines | Select-TrexMatch '\E'
        @($found).Count | Should -Be 2
        $found[1].Text | Should -BeExactly 'ann@y.org'
        $found.LineNumber | Should -Be @(1, 3)
        $found.Start | Should -Be @(5, 32)
        $whole = Select-TrexMatch '\E' -InputObject (($lines -join "`n") + "`n")
        $found.Start | Should -Be $whole.Start
        $found.LineNumber | Should -Be $whole.LineNumber
        $each = $lines | Select-TrexMatch '\E' -PerString
        $each.Text | Should -Be $found.Text
        $each.LineNumber | Should -Be @(1, 1)
        $each.Start | Should -Be @(5, 4)
    }

    It 'numbers the lines of strings piped in as Select-String numbers them' {
        $lines = 'a 1', 'no digits', 'b 2', '', 'c 3'
        ($lines | Select-TrexMatch '\N').LineNumber | Should -Be @(($lines | Select-String '\d').LineNumber)
    }

    It 'finds a match that runs from one string piped in into the next' {
        $found = 'call(a,', 'b)', 'next(c)' | Select-TrexMatch '\W\B(.*)'
        $found.Text | Should -Be @("call(a,`nb)", 'next(c)')
        $found.LineNumber | Should -Be @(1, 3)
        ('call(a,', 'b)', 'next(c)' | Select-TrexMatch '\W\B(.*)' -PerString).Text | Should -Be @('next(c)')
    }

    It 'treats the strings piped in as lines for -Context and -NotMatch' {
        $m = 'x', 'y 1', 'z' | Select-TrexMatch '\N' -Context 1
        $m.PreContext | Should -Be @('x')
        $m.PostContext | Should -Be @('z')
        ('x', 'y 1', 'z' | Select-TrexMatch '\N' -NotMatch).LineNumber | Should -Be @(1, 3)
    }

    It 'reads strings piped in as -Path reads a file holding the same lines' {
        $lines = 'alpha 10', 'beta 2.5', 'gamma', 'delta 4000'
        $file = Join-Path $TestDrive 'lines.txt'
        Write-TrexTestFile -Path $file -Text (($lines -join "`n") + "`n")
        foreach ($asked in @{}, @{ MaxCount = 2 }, @{ Tail = 2 }) {
            $piped = @($lines | Select-TrexMatch '\N' @asked)
            $read = @(Select-TrexMatch '\N' -Path $file @asked)
            $piped.Text | Should -Be $read.Text
            $piped.Start | Should -Be $read.Start
            $piped.LineNumber | Should -Be $read.LineNumber
        }
    }

    It 'requires a closing tag equal to the opening one' {
        $m = Select-TrexMatch '<\W:t>.*</=t>' -InputObject '<div>hi</div> <p>x</q>'
        @($m).Count | Should -Be 1
        $m.Captures.t | Should -BeExactly 'div'
    }

    It 'matches a quoted text of several tokens as it is written' {
        $text = 'x = 5, y  = 6 -> z'
        (Select-TrexMatch '"->"' -InputObject $text).Text | Should -BeExactly '->'
        # One space in the quotes is exactly one space of the text.
        (Select-TrexMatch '" = "' -InputObject $text).Start | Should -Be 1
        (Select-TrexMatch '\W "=" \N' -InputObject $text).Start | Should -Be @(0, 7)
        $m = Select-TrexMatch '"x = ":left \N' -InputObject $text
        $m.Text | Should -BeExactly 'x = 5'
        $m.Captures.left | Should -BeExactly 'x = '
        $text | Edit-TrexText '"x = "' 'x: ' | Should -BeExactly 'x: 5, y  = 6 -> z'
        { Select-TrexMatch '"disk full"~1' -InputObject $text -ErrorAction Stop } | Should -Throw '*takes no ~ with a number*'
        # A text that is no pattern of either kind is one in quotes, as
        # ConvertTo-TrexLiteral writes it.
        { Select-TrexMatch '{{ user }}' -InputObject $text -ErrorAction Stop } |
            Should -Throw '*To find this text itself, put it in quotes: "{{ user }}"*'
        ConvertTo-TrexLiteral 'say "hi" \o' | Should -BeExactly '"say \"hi\" \\o"'
        (Select-TrexMatch (ConvertTo-TrexLiteral '{{ user }}') -InputObject 'hello {{ user }}').Start | Should -Be 6
    }

    It 'reports offsets in UTF-16 code units, so Substring is the match' {
        # An e with its accent and a G clef, one code unit and two, written by
        # their code points so Windows PowerShell reads the same text as pwsh.
        $text = "$([char]0xE9) $([char]::ConvertFromUtf32(0x1D11E)) at bob@x.com"
        $m = Select-TrexMatch '\E' -InputObject $text
        $text.Substring($m.Start, $m.Length) | Should -BeExactly 'bob@x.com'
    }

    It 'writes the matched text with -Raw' {
        Select-TrexMatch '\N' -InputObject 'a 1 b 22' -Raw | Should -Be @('1', '22')
    }

    It 'writes the first match of each input with -List' {
        @(Select-TrexMatch '\N' -InputObject 'a 1 b 22' -List).Count | Should -Be 1
    }

    It 'writes one boolean with -Quiet' {
        'x', 'y 3' | Select-TrexMatch '\N' -Quiet | Should -BeTrue
        'x', 'y' | Select-TrexMatch '\N' -Quiet | Should -BeFalse
    }

    It 'refuses a pattern that does not parse, naming the byte' {
        { Select-TrexMatch '\N{' -InputObject 'x' -ErrorAction Stop } | Should -Throw '*pattern error at byte*'
    }
}

Describe 'Typed values' {
    It 'reads a whole number as a long and a fraction as a decimal' {
        $m = Select-TrexMatch '\N:a \N:b' -InputObject '42 2.50'
        ($m.Groups | Where-Object Name -eq 'a').Value | Should -BeOfType ([long])
        ($m.Groups | Where-Object Name -eq 'a').Value | Should -Be 42
        ($m.Groups | Where-Object Name -eq 'b').Value | Should -BeOfType ([decimal])
        ($m.Groups | Where-Object Name -eq 'b').Value | Should -Be 2.50
    }

    It 'reads a duration as a TimeSpan' {
        $m = Select-TrexMatch '\R:d' -InputObject 'took 1500ms'
        $m.Groups[0].Value | Should -BeOfType ([TimeSpan])
        $m.Groups[0].Value.TotalMilliseconds | Should -Be 1500
    }

    It 'reads an instant as a UTC DateTimeOffset' {
        $m = Select-TrexMatch '\T:t' -InputObject 'at 2026-09-27T01:02:03Z ok'
        $m.Groups[0].Value | Should -BeOfType ([DateTimeOffset])
        $m.Groups[0].Value.UtcDateTime | Should -Be ([datetime]::new(2026, 9, 27, 1, 2, 3, [DateTimeKind]::Utc))
    }

    It 'reads an address as its canonical text' {
        (Select-TrexMatch '\I:ip' -InputObject 'from 10.0.0.1 in').Groups[0].Value | Should -BeExactly '10.0.0.1'
    }

    It 'reads a number in any notation as one token, by its value' {
        $text = 'a 1e3 b 0x3e8 c 50 d 1_000 e 2.5e-4 f 6.02e23 g 0b1010 h 0x1.8p+7'
        Select-TrexMatch '\N{>100}' -InputObject $text -Raw | Should -Be @('1e3', '0x3e8', '1_000', '6.02e23', '0x1.8p+7')
        $hex = (Select-TrexMatch '\N:n' -InputObject 'x 0x3e8').Groups[0].Value
        $hex | Should -BeOfType ([long])
        $hex | Should -Be 1000
        $float = (Select-TrexMatch '\N:n' -InputObject 'x 0x1.8p-1').Groups[0].Value
        $float | Should -BeOfType ([decimal])
        $float | Should -Be 0.75
        $big = (Select-TrexMatch '\N:n' -InputObject 'x 1e22').Groups[0].Value
        $big | Should -BeOfType ([decimal])
        $big | Should -Be ([decimal]::Parse('10000000000000000000000'))
        (Get-TrexToken '1,000 1e3a').Text | Should -Be @('1', ',', '000', '1', 'e3a')
    }
}

Describe 'Select-TrexMatch over files' {
    BeforeAll {
        $logs = Join-Path $TestDrive 'logs'
        New-Item -ItemType Directory -Path $logs | Out-Null
        Write-TrexTestFile -Path (Join-Path $logs 'a.log') -Text "alpha 10`nbeta 20`ngamma 300`ndelta 4000`nepsilon 5`n"
        Write-TrexTestFile -Path (Join-Path $logs 'b.log') -Text "size 12000`n" -Encoding Utf16
        [System.IO.File]::WriteAllBytes((Join-Path $logs 'c.bin'), [byte[]](0x31, 0x30, 0x30, 0x30, 0x30, 0x00))
    }

    It 'walks a directory and reports each match with its path, line and column' {
        $found = Select-TrexMatch '\N{>=1000}' -Path $logs | Sort-Object Path
        @($found).Count | Should -Be 2
        $found[0].Path | Should -BeLike '*a.log'
        $found[0].LineNumber | Should -Be 4
        $found[0].Column | Should -Be 7
        $found[0].Text | Should -BeExactly '4000'
    }

    It 'reads a UTF-16 file as its text' {
        $m = Select-TrexMatch '\N' -Path (Join-Path $logs 'b.log')
        $m.Text | Should -BeExactly '12000'
    }

    It 'skips a binary file unless -Binary is given, warning for a file named in -Path but not for one found in a directory' {
        $bin = Join-Path $logs 'c.bin'
        @(Select-TrexMatch '\N' -Path $bin -WarningVariable said -WarningAction SilentlyContinue).Count | Should -Be 0
        "$said" | Should -BeLike '*c.bin holds a NUL byte and is binary; -Binary reads it'
        @(Select-TrexMatch '\N' -Path $bin -Binary -WarningVariable said -WarningAction SilentlyContinue).Count | Should -Be 1
        $said | Should -BeNullOrEmpty
        Select-TrexMatch '\N' -Path $logs -WarningVariable walked -WarningAction SilentlyContinue | Out-Null
        $walked | Should -BeNullOrEmpty
    }

    It 'keeps only the walked files a glob matches' {
        @(Select-TrexMatch '\N' -Path $logs -Include '*.log' -Binary | Where-Object Path -like '*c.bin').Count | Should -Be 0
    }
}

Describe 'Select-TrexMatch reporting' {
    BeforeAll {
        [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', 'text', Justification = 'the It blocks below read it')]
        param()
        $text = "alpha 10`nbeta 20`ngamma 300`ndelta 4000`nepsilon 5"
    }

    It 'adds the lines around each match with -Context' {
        $m = Select-TrexMatch '\N{>=1000}' -InputObject $text -Context 1
        $m.PreContext | Should -Be @('gamma 300')
        $m.PostContext | Should -Be @('epsilon 5')
        $wide = Select-TrexMatch '\N{>=1000}' -InputObject $text -Context 2, 0
        $wide.PreContext | Should -Be @('beta 20', 'gamma 300')
        $wide.PostContext.Count | Should -Be 0
    }

    It 'adds the rest of the record a unit names, on a side or both, with -Context' {
        $paragraphs = "intro`n`nalpha`nbeta 1`ngamma`n`nend"
        $m = Select-TrexMatch '\N' -InputObject $paragraphs -Context paragraph
        $m.PreContext | Should -Be @('alpha')
        $m.PostContext | Should -Be @('gamma')
        $ahead = Select-TrexMatch '\N' -InputObject $paragraphs -Context paragraph, 0
        $ahead.PreContext | Should -Be @('alpha')
        $ahead.PostContext.Count | Should -Be 0
        $mixed = Select-TrexMatch '\N' -InputObject $paragraphs -Context 3, paragraph
        $mixed.PreContext | Should -Be @('intro', '', 'alpha')
        $mixed.PostContext | Should -Be @('gamma')
    }

    It 'adds the record -RecordStart defines with -Context record' {
        $log = "2026-01-01T00:00:00Z start`n  detail`n  code 42`n2026-01-01T00:00:01Z next`n  more"
        $m = Select-TrexMatch '"code" \N' -InputObject $log -Context record -RecordStart '\T'
        $m.PreContext | Should -Be @('2026-01-01T00:00:00Z start', '  detail')
        $m.PostContext.Count | Should -Be 0
        { Select-TrexMatch '\N' -InputObject $log -Context record -ErrorAction Stop } | Should -Throw '*-Context record names*'
        { Select-TrexMatch '\N' -InputObject $log -Context 1 -Record paragraph -ErrorAction Stop } | Should -Throw '*-Record, -RecordStart and -RecordSpan*'
    }

    It 'writes the lines no match touches with -NotMatch' {
        $lines = Select-TrexMatch '\N{>=100}' -InputObject $text -NotMatch
        $lines.Text | Should -Be @('alpha 10', 'beta 20', 'epsilon 5')
        $lines.LineNumber | Should -Be @(1, 2, 5)
    }

    It 'writes the context around each line -NotMatch selects, as the trex command''s -v does' {
        $numbered = "a 1`nb`nc 2`nd 3`ne`n"
        Select-TrexMatch '\N' -InputObject $numbered -NotMatch -Context 1, 0 -Color -ColorDepth None |
            Should -Be @('a 1', 'b', '--', 'd 3', 'e')
        $found = Select-TrexMatch '\N' -InputObject $numbered -NotMatch -Context 1, 0
        $found.LineNumber | Should -Be @(2, 5)
        $found[1].PreContext | Should -Be @('d 3')
        $cli = Get-TrexCli
        $file = Join-Path $TestDrive 'numbered.txt'
        Write-TrexTestFile -Path $file -Text $numbered
        Select-TrexMatch '\N' -Path $file -NotMatch -Context 1, 0 -Color -ColorDepth None |
            Should -Be (& $cli scan -v '\N' $file -B 1)
    }

    It 'keeps a match only where it covers its line with -WholeLine' {
        $found = Select-TrexMatch '\W \N' -InputObject "  alpha 10  `nsee beta 20" -WholeLine
        @($found).Text | Should -Be @('alpha 10')
    }

    It 'writes at most -MaxCount matches of each input' {
        @(Select-TrexMatch '\N' -InputObject $text -MaxCount 2).Text | Should -Be @('10', '20')
    }

    It 'writes a report template rendered at each match with -Format' {
        Select-TrexMatch '\W:w \N:n' -InputObject $text -Format '${line}:${w}=${n}' -MaxCount 2 |
            Should -Be @('1:alpha=10', '2:beta=20')
    }

    It 'writes a template''s offsets in UTF-16 code units, as a match''s Start counts' {
        $placed = "$([char]0xE9)$([char]::ConvertFromUtf32(0x1F600)) abc 12"
        $m = Select-TrexMatch '\W:w \N' -InputObject $placed
        ($m.Start, $m.Length, $m.Column) | Should -Be @(4, 6, 4)
        Select-TrexMatch '\W:w \N' -InputObject $placed -Format '${start}..${end} ${col}' | Should -BeExactly '4..10 4'
        $placed.Substring($m.Start, $m.Length) | Should -BeExactly 'abc 12'
        ($placed | Group-TrexMatch '\W:w \N' -Key '${start}').Key | Should -BeExactly '4'
        # The line no match touches starts after the first line's 10 units and its newline.
        Select-TrexMatch '\W' -InputObject "$placed`n42" -NotMatch -Format '${start}..${end}' | Should -BeExactly '11..13'
    }

    It 'says what a match is made of with -Explain' {
        $m = Select-TrexMatch '\W \N' -InputObject 'alpha 10' -Explain
        $m.Explanation | Should -BeOfType ([Trex.Explanation])
        $m.Explanation.Tokens.Kind | Should -Be @('word', 'number')
        (Select-TrexMatch '\W \N' -InputObject 'alpha 10').Explanation | Should -BeNullOrEmpty
    }

    It 'writes an error after the last input when none matched, with -RequireMatch' {
        { 'none here', 'nor here' | Select-TrexMatch '\E' -RequireMatch -ErrorAction Stop } | Should -Throw '*no input holds a match*'
        { 'none here', 'bob@x.com' | Select-TrexMatch '\E' -RequireMatch -Quiet -ErrorAction Stop } | Should -Not -Throw
    }

    It 'refuses a -Context of more than two counts' {
        { Select-TrexMatch '\N' -InputObject 'a 1' -Context 1, 2, 3 -ErrorAction Stop } | Should -Throw '*one count*'
    }
}

Describe 'Pattern sets' {
    BeforeAll {
        $setFile = Join-Path $TestDrive 'set.trex'
        Write-TrexTestFile -Path $setFile -Text "let mail = \E`nlet addr = \I`n"
    }

    It 'scans several patterns as one set, each match naming its pattern' {
        $found = Select-TrexMatch '\E', '\I' -InputObject 'bob@x.com from 10.0.0.1'
        $found.Text | Should -Be @('bob@x.com', '10.0.0.1')
        $found.Pattern | Should -Be @('\E', '\I')
    }

    It 'reads the members of a pattern file under their names' {
        $found = Select-TrexMatch -PatternFile $setFile -InputObject 'bob@x.com from 10.0.0.1'
        $found.Pattern | Should -Be @('mail', 'addr')
    }

    It 'writes a member''s name in a report template as ${pattern}' {
        Select-TrexMatch -PatternFile $setFile -InputObject 'bob@x.com from 10.0.0.1' -Format '${pattern}' |
            Should -Be @('mail', 'addr')
    }

    It 'keeps each member''s first match with -SingleMatch' {
        $found = Select-TrexMatch '\E', '\I' -InputObject 'bob@x.com 10.0.0.1 ann@y.org 10.0.0.2' -SingleMatch
        $found.Text | Should -Be @('bob@x.com', '10.0.0.1')
        { Select-TrexMatch '\E' -InputObject 'bob@x.com' -SingleMatch -ErrorAction Stop } | Should -Throw '*-SingleMatch keeps*'
    }

    It 'tests a pattern file as one set' {
        Test-TrexMatch -PatternFile $setFile -InputObject 'from 10.0.0.1' | Should -BeTrue
        'nothing here' | Test-TrexMatch -PatternFile $setFile | Should -BeFalse
    }

    It 'refuses -Pattern and -PatternFile together, and neither' {
        { Select-TrexMatch '\N' -PatternFile $setFile -InputObject 'a 1' -ErrorAction Stop } | Should -Throw '*give one*'
        { Select-TrexMatch -InputObject 'a 1' -ErrorAction Stop } | Should -Throw '*pattern is required*'
    }
}

Describe 'Select-TrexMatch walk filters' {
    BeforeAll {
        $tree = Join-Path $TestDrive 'tree'
        New-Item -ItemType Directory -Path $tree | Out-Null
        Write-TrexTestFile -Path (Join-Path $tree 'main.rs') -Text "fn main() { let x = 42; }`n"
        Write-TrexTestFile -Path (Join-Path $tree 'notes.md') -Text "the answer is 42`n"
    }

    It 'keeps the walked files of a type with -FileType' {
        (Select-TrexMatch '\N' -Path $tree -FileType rust).Path | Should -BeLike '*main.rs'
        (Select-TrexMatch '\N' -Path $tree -ExcludeFileType rust).Path | Should -BeLike '*notes.md'
    }

    It 'refuses a file type it does not know' {
        { Select-TrexMatch '\N' -Path $tree -FileType nosuchtype -ErrorAction Stop } | Should -Throw
    }

    # The handle below keeps another open from reading the file on Windows
    # alone; elsewhere a share mode binds only the process that set it.
    It 'writes an error for a walked file it cannot read under -Texture, and scans the others' -Skip:(-not ($PSVersionTable.PSEdition -eq 'Desktop' -or $IsWindows)) {
        $held = Join-Path $TestDrive 'held'
        New-Item -ItemType Directory -Path $held | Out-Null
        $bytes = [byte[]]::new(9000)
        [System.Random]::new(7).NextBytes($bytes)
        Write-TrexTestFile -Path (Join-Path $held 'payload.b64') -Text ([Convert]::ToBase64String($bytes))
        $locked = Join-Path $held 'locked.txt'
        Write-TrexTestFile -Path $locked -Text "the answer is 42`n"
        # A handle that shares nothing keeps every other open from reading the file.
        # With -NoOpen the walk reads no file's head to find an archive, so the
        # texture's read is the first to meet the file and the scan's own read
        # writes the error.
        $handle = [System.IO.File]::Open($locked, 'Open', 'Read', 'None')
        try {
            $found = @(Select-TrexMatch '.' -Path $held -Texture Blob -NoOpen -ErrorVariable failed -ErrorAction SilentlyContinue)
        } finally {
            $handle.Dispose()
        }
        @($failed).Count | Should -Be 1
        $failed[0].FullyQualifiedErrorId | Should -BeLike 'TrexRead*'
        "$($failed[0])" | Should -BeLike '*locked.txt*'
        @($found | Where-Object Path -Like '*payload.b64').Count | Should -BeGreaterThan 0
        @($found | Where-Object Path -Like '*locked.txt').Count | Should -Be 0
    }
}

Describe 'Select-TrexMatch counts, file lists and statistics' {
    BeforeAll {
        $tree = Join-Path $TestDrive 'counted'
        New-Item -ItemType Directory -Path $tree | Out-Null
        Write-TrexTestFile -Path (Join-Path $tree 'a.log') -Text "from 10.0.0.1 to 10.0.0.2`nno ip here`n  10.0.0.3  `n"
        Write-TrexTestFile -Path (Join-Path $tree 'b.txt') -Text "alpha 1`nbeta`n"
    }

    It 'counts the lines of each file holding a match with -Count, and the matches with -CountMatches' {
        $lines = Select-TrexMatch '\I' -Path $tree -Count
        $lines | Should -BeOfType ([Trex.MatchCount])
        @($lines).Count | Should -Be 1
        $lines.Path | Should -BeLike '*a.log'
        $lines | ForEach-Object Count | Should -Be 2
        Select-TrexMatch '\I' -Path $tree -CountMatches | ForEach-Object Count | Should -Be 3
    }

    It 'counts the lines no match touches with -Count -NotMatch, to -MaxCount at most' {
        Select-TrexMatch '\I' -Path $tree -Count -NotMatch | Sort-Object Path | ForEach-Object Count | Should -Be @(1, 2)
        Select-TrexMatch '\N' -InputObject "a 1`nb`nc" -Count -NotMatch -MaxCount 1 | ForEach-Object Count | Should -Be 1
    }

    It 'counts every string piped in as one input, written after the last' {
        $counted = 'a 1', 'b', 'c 2 3' | Select-TrexMatch '\N' -Count
        @($counted).Count | Should -Be 1
        $counted.Path | Should -BeExactly ''
        $counted | ForEach-Object Count | Should -Be 2
        'a 1', 'b', 'c 2 3' | Select-TrexMatch '\N' -CountMatches | ForEach-Object Count | Should -Be 3
        'x' | Select-TrexMatch '\N' -Count | ForEach-Object Count | Should -Be 0
    }

    It 'counts the records -Record names in place of lines' {
        $text = "a 1`nb 2`n`nc`n"
        Select-TrexMatch '\N' -InputObject $text -Count | ForEach-Object Count | Should -Be 2
        Select-TrexMatch '\N' -InputObject $text -Count -Record paragraph | ForEach-Object Count | Should -Be 1
        Select-TrexMatch '\N' -InputObject $text -Count -NotMatch -Record paragraph | ForEach-Object Count | Should -Be 1
    }

    It 'writes the paths of the files with a match, or with none' {
        Select-TrexMatch '\I' -Path $tree -FilesWithMatches | Should -BeLike '*a.log'
        Select-TrexMatch '\I' -Path $tree -FilesWithoutMatch | Should -BeLike '*b.txt'
        @(Select-TrexMatch '\I' -Path $tree -FilesWithMatches -NotMatch).Count | Should -Be 2
    }

    It 'orders the files read with -Sort, and -Descending reverses it' {
        Select-TrexMatch '\W' -Path $tree -FilesWithMatches -Sort Path | Split-Path -Leaf | Should -Be @('a.log', 'b.txt')
        Select-TrexMatch '\W' -Path $tree -FilesWithMatches -Sort Path -Descending | Split-Path -Leaf |
            Should -Be @('b.txt', 'a.log')
        { Select-TrexMatch '\W' -Path $tree -Descending -ErrorAction Stop } | Should -Throw '*give -Sort*'
    }

    It 'adds a Trex.ScanStats after the report with -Stats' {
        $out = Select-TrexMatch '\I' -Path $tree -Stats
        @($out | Where-Object { $_ -is [Trex.Match] }).Count | Should -Be 3
        $stats = $out[-1]
        $stats | Should -BeOfType ([Trex.ScanStats])
        $stats.Matches | Should -Be 3
        $stats.MatchedLines | Should -Be 2
        $stats.FilesWithMatches | Should -Be 1
        $stats.FilesSearched | Should -Be 2
        $bytes = (Get-ChildItem -LiteralPath $tree -File | Measure-Object Length -Sum).Sum
        $stats.BytesSearched | Should -Be $bytes
        $stats.Searching | Should -BeOfType ([TimeSpan])
        $stats.Elapsed | Should -BeGreaterOrEqual $stats.Searching
        $text = ('a 1', 'b 2 3' | Select-TrexMatch '\N' -Stats)[-1]
        $text.FilesSearched | Should -Be 1
        $text.Matches | Should -Be 3
        ('a 1', 'b 2 3' | Select-TrexMatch '\N' -Stats -PerString)[-1].FilesSearched | Should -Be 2
    }

    It 'reads the rungs that answered and the lexing from the trace under -Stats, and the route under -Explain' {
        $out = @(Select-TrexMatch '\I' -InputObject 'from 10.0.0.1 to 10.0.0.2' -Stats -Explain)
        $stats = $out[-1]
        $stats.TokensLexed | Should -BeOfType ([long])
        $stats.Lexing | Should -BeOfType ([TimeSpan])
        $stats.Matching | Should -BeLessOrEqual $stats.Searching
        @($stats.Routes).Count | Should -BeGreaterThan 0
        $stats.Routes[0] | Should -BeOfType ([Trex.ScanRoute])
        $stats.Routes.Inputs | ForEach-Object { $_ | Should -Be 1 }
        $out[0].Explanation.Route | Should -BeIn @($stats.Routes.Rung)
        # Each input may be answered on a different rung, so the two inputs
        # are counted across every rung.
        $again = @('a 1', 'b 2' | Select-TrexMatch '\N' -Stats -PerString)[-1]
        $read = ($again.Routes | ForEach-Object { '{0}={1}' -f $_.Rung, $_.Inputs }) -join '; '
        ($again.Routes | Measure-Object -Property Inputs -Sum).Sum | Should -Be 2 -Because "the routes read $read"
    }

    It 'shows a register inside its match as its name and its text' {
        $m = Select-TrexMatch '\E:e' -InputObject 'ping bob@x.com'
        "$($m.Groups[0])" | Should -BeExactly 'e=bob@x.com'
    }

    It 'refuses two switches that each choose the output, and a switch the chosen output cannot take' {
        { Select-TrexMatch '\N' -InputObject 'a 1' -Count -Raw -ErrorAction Stop } | Should -Throw '*give one*'
        { Select-TrexMatch '\N' -InputObject 'a 1' -Count -Context 1 -ErrorAction Stop } | Should -Throw '*-Context adds lines*'
        { Select-TrexMatch '\N' -InputObject 'a 1' -Raw -Explain -ErrorAction Stop } | Should -Throw '*-Explain says*'
        { Select-TrexMatch '\N' -InputObject 'a 1' -Record paragraph -ErrorAction Stop } | Should -Throw '*-Record, -RecordStart and -RecordSpan*'
    }
}

Describe 'Select-TrexMatch over a log whose entries run several lines' {
    BeforeAll {
        [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', 'cli', Justification = 'the It blocks below read it')]
        param()
        # A banner line, then thirty stamped entries, every seventh with two
        # trace lines under its stamped line: 41 lines in 31 records, and a
        # 42 only in the last line of each of the five traced entries.
        $lines = [System.Collections.Generic.List[string]]::new()
        $lines.Add('=== container log ===')
        foreach ($i in 0..29) {
            $lines.Add(('2015-10-17 16:52:{0:00},{1:000} INFO [main] Task {2} started' -f [math]::Floor($i / 3), (($i % 3) * 300), $i))
            if ($i % 7 -eq 0) {
                $lines.Add('java.io.IOException: retry')
                $lines.Add("`tat org.example.Task.run(Task.java:42)")
            }
        }
        $root = Join-Path $TestDrive 'entries'
        New-Item -ItemType Directory -Path $root | Out-Null
        $log = Join-Path $root 'container.log'
        Write-TrexTestFile -Path $log -Text (($lines -join "`n") + "`n")
        $cli = Get-TrexCli
    }

    It 'writes -Passthru, -NotMatch -Color and -Context -Color over the entries as the trex command prints them' {
        Select-TrexMatch '\N{42..42}' -Path $root -Passthru -ColorDepth None | Should -Be (& $cli scan '\N{42..42}' $root --passthru)
        Select-TrexMatch '\N{42..42}' -Path $log -NotMatch -Color -ColorDepth None | Should -Be (& $cli scan -v '\N{42..42}' $log)
        Select-TrexMatch '\N{42..42}' -Path $log -Context 1 -Color -ColorDepth None | Should -Be (& $cli scan '\N{42..42}' $log -C 1)
    }

    It 'selects every line of an entry a match is in, and under -NotMatch the entries no match touches' {
        $untouched = Select-TrexMatch '\N{42..42}' -Path $log -NotMatch
        @($untouched).Count | Should -Be 26
        $untouched.LineNumber | Should -Not -Contain 2
        $untouched.LineNumber | Should -Not -Contain 3
        $untouched[0].Text | Should -BeExactly '=== container log ==='
        $found = @(Select-TrexMatch '\N{42..42}' -Path $log -Context 1)
        $found.Count | Should -Be 5
        $found[0].LineNumber | Should -Be 4
        $found[0].PreContext | Should -Be @('=== container log ===', '2015-10-17 16:52:00,000 INFO [main] Task 0 started', 'java.io.IOException: retry')
        $found[0].PostContext | Should -Be @('2015-10-17 16:52:00,300 INFO [main] Task 1 started')
    }

    It 'counts the entries holding a match with -Count, and the lines where -Record line names them' {
        Select-TrexMatch '\W' -Path $log -Count | ForEach-Object Count | Should -Be 31
        Select-TrexMatch '\W' -Path $log -Count | ForEach-Object Count | Should -Be ([int](& $cli scan '\W' $log --count))
        Select-TrexMatch '\N{42..42}' -Path $log -Count -NotMatch | ForEach-Object Count | Should -Be 26
        Select-TrexMatch '\W' -Path $log -Count -Record line | ForEach-Object Count | Should -Be 41
    }
}

Describe 'Select-TrexMatch engines' {
    BeforeAll {
        [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', 'text', Justification = 'the It blocks below read it')]
        param()
        $text = (1..400 | ForEach-Object { "line $_ from 10.0.0.$($_ % 250) by bob$_@x.com" }) -join "`n"
    }

    It 'finds the same matches on every engine' {
        $plain = (Select-TrexMatch '\I' -InputObject $text).Text
        @($plain).Count | Should -Be 400
        (Select-TrexMatch '\I' -InputObject $text -Backend Cpu).Text | Should -Be $plain
        (Select-TrexMatch '\I' -InputObject $text -Backend Gpu).Text | Should -Be $plain
        (Select-TrexMatch '\I' -InputObject $text -DualGrain).Text | Should -Be $plain
        (Select-TrexMatch '\I' -InputObject $text -ChunkSize 64).Text | Should -Be $plain
    }

    It 'says how the scan ran as verbose output' {
        $notes = Select-TrexMatch '\I' -InputObject $text -DualGrain -Verbose 4>&1 |
            Where-Object { $_ -is [System.Management.Automation.VerboseRecord] }
        $notes.Message | Should -BeLike 'text: dual grain:*'
    }

    It 'refuses two engine choices, one for a set, and a chunk of no bytes' {
        { Select-TrexMatch '\I' -InputObject 'x' -DualGrain -ChunkSize 8 -ErrorAction Stop } | Should -Throw '*give one*'
        { Select-TrexMatch '\I', '\E' -InputObject 'x' -DualGrain -ErrorAction Stop } | Should -Throw '*take no -Backend Gpu*'
        { Select-TrexMatch '\I' -InputObject 'x' -ChunkSize 0 -ErrorAction Stop } | Should -Throw '*1 or more*'
    }
}

Describe 'Test-TrexMatch' {
    It 'answers whether the pattern matches' {
        Test-TrexMatch '\E' 'ping bob@x.com' | Should -BeTrue
        Test-TrexMatch '\E' 'no address' | Should -BeFalse
        'a', 'bob@x.com' | Test-TrexMatch '\E' | Should -BeTrue
    }
}

Describe 'New-TrexPattern' {
    BeforeAll {
        [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', 'p', Justification = 'the It blocks below read it')]
        param()
        $p = New-TrexPattern '\E:e'
    }

    It 'compiles once and matches through its methods' {
        $p | Should -BeOfType ([Trex.Pattern])
        $p.Source | Should -BeExactly '\E:e'
        $p.CaptureNames | Should -Be @('e')
        $p.IsMatch('ping bob@x.com') | Should -BeTrue
        $p.Find('ping bob@x.com').Captures.e | Should -BeExactly 'bob@x.com'
        $p.Find('none') | Should -BeNullOrEmpty
        @($p.FindAll('a@b.com c@d.org')).Count | Should -Be 2
    }

    It 'replaces each match with a rendered template' {
        $p.Replace('mail bob@x.com now', '[${e:domain}]') | Should -BeExactly 'mail [x.com] now'
    }

    It 'splits on the matches' {
        (New-TrexPattern '\P').Split('a, b; c') | Should -Be @('a', ' b', ' c')
    }

    It 'constructs from script as [Trex.Pattern]::new' {
        ([Trex.Pattern]::new('\N')).IsMatch('x 1') | Should -BeTrue
    }

    It 'is taken by Select-TrexMatch in place of source text' {
        (Select-TrexMatch $p -InputObject 'ping bob@x.com').Captures.e | Should -BeExactly 'bob@x.com'
    }
}

Describe 'New-TrexInput' {
    BeforeAll {
        [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', 'text', Justification = 'the It blocks below read it')]
        [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', 'p', Justification = 'the It blocks below read it')]
        param()
        # A character outside ASCII and one outside the basic plane come first, so a match's Start
        # differs in UTF-16 units, in characters and in bytes.
        $text = "$([char]0xE9)$([char]::ConvertFromUtf32(0x1F600)) alpha 12`nbeta 345`n`ngamma 6 delta 78`nno number here`nomega 9`n"
        $p = New-TrexPattern '\W:w \N:n'
    }

    It 'holds a string given by position or by name, and names itself as text' {
        $held = New-TrexInput $text
        $held | Should -BeOfType ([Trex.Input])
        "$held" | Should -BeExactly "Trex.Input of $([Text.Encoding]::UTF8.GetByteCount($text)) bytes"
        $held.ToString() | Should -BeExactly "$held"
        '{0:G}' -f $held | Should -BeExactly "$held"
        New-TrexInput -InputObject 'a 1' | Should -BeOfType ([Trex.Input])
        "$(New-TrexInput '')" | Should -BeExactly 'Trex.Input of 0 bytes'
        "$([Trex.Input]::new('a 1'))" | Should -BeExactly 'Trex.Input of 3 bytes'
        "$(New-TxInput 'a 1')" | Should -BeExactly 'Trex.Input of 3 bytes'
    }

    It 'reads a file once and holds its text, by -Path, by -LiteralPath and from Get-Item' {
        $file = Join-Path $TestDrive 'held.txt'
        [IO.File]::WriteAllText($file, $text, [Text.UTF8Encoding]::new($false))
        $held = New-TrexInput -Path $file
        $held | Should -BeOfType ([Trex.Input])
        $held.Bytes | Should -Be ([Text.Encoding]::UTF8.GetByteCount($text))
        $p.FindAll($held).Text | Should -Be $p.FindAll($text).Text
        $p.FindAll($held).Start | Should -Be $p.FindAll($text).Start
        # A match found through it names no file, as one found over a string names none.
        @((Select-TrexMatch $p -Input $held).Path | Where-Object { $_ }) | Should -BeNullOrEmpty
        @((Select-TrexMatch $p -Path $file).Path | Sort-Object -Unique) | Should -Be $file
        # What is written to the file afterwards changes nothing the input reads.
        [IO.File]::WriteAllText($file, 'other 1')
        $p.FindAll($held).Text | Should -Be $p.FindAll($text).Text
        $p.FindAll((New-TrexInput -LiteralPath $file)).Text | Should -BeExactly 'other 1'
        (Get-Item -LiteralPath $file | New-TrexInput | ForEach-Object { $p.FindAll($_).Text }) | Should -BeExactly 'other 1'
        # A wildcard that names one file names it.
        (New-TrexInput -Path (Join-Path $TestDrive 'hel?.txt')).Bytes | Should -Be 7
    }

    It 'holds a file''s text as a scan decodes it, and answers as text whatever the pattern' {
        # A file whose text is not its bytes: a byte order mark, and a character of two bytes.
        $marked = Join-Path $TestDrive 'marked.txt'
        [IO.File]::WriteAllBytes($marked, [byte[]](0xEF, 0xBB, 0xBF) + [Text.Encoding]::UTF8.GetBytes("caf$([char]0xE9) error 42`nplain error 7`n"))
        $held = New-TrexInput -Path $marked
        # The mark is not part of the text: 29 bytes of text in a file of 32.
        $held.Bytes | Should -Be 29
        # A raw search through the input reads its text and counts in UTF-16 units, where the same
        # search over the file by -Path reads the file's bytes and counts in them.
        $raw = New-TrexPattern -Bytes 'error'
        $raw.FindAll($held).Start | Should -Be @(5, 20)
        (Select-TrexMatch $raw -Input $held).Start | Should -Be @(5, 20)
        (Select-TrexMatch $raw -Path $marked).Start | Should -Be @(9, 24)
        $wide = Join-Path $TestDrive 'wide.txt'
        [IO.File]::WriteAllBytes($wide, [byte[]](0xFF, 0xFE) + [Text.Encoding]::Unicode.GetBytes("alpha 12`n"))
        $p.FindAll((New-TrexInput -Path $wide)).Text | Should -BeExactly 'alpha 12'
    }

    It 'refuses a path that names no file, more than one, or a file that is not text' {
        $one = Join-Path $TestDrive 'one.log'
        $two = Join-Path $TestDrive 'two.log'
        [IO.File]::WriteAllText($one, 'a 1')
        [IO.File]::WriteAllText($two, 'b 2')
        { New-TrexInput -Path (Join-Path $TestDrive 'absent.log') -ErrorAction Stop } | Should -Throw
        { New-TrexInput -Path (Join-Path $TestDrive '*.log') -ErrorAction Stop } | Should -Throw '*names more than one file*'
        { New-TrexInput -LiteralPath $TestDrive -ErrorAction Stop } | Should -Throw '*names more than one file*'
        $binary = Join-Path $TestDrive 'held.bin'
        [IO.File]::WriteAllBytes($binary, [byte[]](0x61, 0x00, 0x31))
        { New-TrexInput -Path $binary -ErrorAction Stop } | Should -Throw '*holds a NUL byte and is binary*'
        # A byte[] is not a string: an input has a string or a file's text.
        { New-TrexInput -InputObject ([byte[]](0x61, 0x20, 0x31)) -ErrorAction Stop } | Should -Throw
        { New-TrexInput ([byte[]](0x61, 0x20, 0x31)) -ErrorAction Stop } | Should -Throw
    }

    It 'maps a file with -Map, and every call reads its bytes as they are then, counted in bytes' {
        $file = Join-Path $TestDrive 'mapped.txt'
        [IO.File]::WriteAllText($file, $text, [Text.UTF8Encoding]::new($false))
        $bytes = [IO.File]::ReadAllBytes($file)
        $mapped = New-TrexInput -Path $file -Map
        $mapped | Should -BeOfType ([Trex.Input])
        $mapped.Bytes | Should -Be $bytes.Length
        # A map answers as bytes: Start and Length count bytes, and each match holds the bytes it
        # matched, where the same scan over the string counts UTF-16 units.
        $overText = $p.FindAll($text)
        $inBytes = @($overText | ForEach-Object { [Text.Encoding]::UTF8.GetByteCount($text.Substring(0, $_.Start)) })
        $found = $p.FindAll($mapped)
        $found.Text | Should -Be $overText.Text
        $found.Start | Should -Be $inBytes
        $found[0].Bytes | Should -Be ([Text.Encoding]::UTF8.GetBytes('alpha 12'))
        $selected = Select-TrexMatch $p -Input $mapped
        $selected.Start | Should -Be $inBytes
        $selected[0].Bytes | Should -Be ([Text.Encoding]::UTF8.GetBytes('alpha 12'))
        $selected.LineNumber | Should -Be (Select-TrexMatch $p -InputObject $text).LineNumber
        # The calls that read no pattern count bytes too.
        (Measure-TrexMagnitude -Input $mapped).Length | Should -Be $bytes.Length
        (Get-TrexDetection -Input $mapped).Length | Should -Be $bytes.Length
        (Get-TrexToken -Input $mapped | Where-Object Text -EQ 'alpha').Start | Should -Be $inBytes[0]
        (Get-TrexRecord -Input $mapped)[1].Start | Should -Be ([Text.Encoding]::UTF8.GetByteCount($text.Substring(0, $text.IndexOf('beta'))))
        # What is written to the file between two calls shows in the second.
        $changed = [byte[]]$bytes.Clone()
        [Text.Encoding]::ASCII.GetBytes('kappa').CopyTo($changed, $inBytes[0])
        $stream = [IO.File]::Open($file, 'Open', 'Write', 'ReadWrite')
        try { $stream.Write($changed, 0, $changed.Length) } finally { $stream.Dispose() }
        $p.FindAll($mapped)[0].Text | Should -BeExactly 'kappa 12'
        (Select-TrexMatch $p -Input $mapped)[0].Bytes | Should -Be ([Text.Encoding]::UTF8.GetBytes('kappa 12'))
        $mapped.Dispose()
        # -Map takes -Path and -LiteralPath, a file of no bytes among them, and refuses a path that names
        # no file.
        $empty = Join-Path $TestDrive 'empty.txt'
        [IO.File]::WriteAllBytes($empty, [byte[]]@())
        (New-TrexInput -LiteralPath $empty -Map).Bytes | Should -Be 0
        { New-TrexInput -Path (Join-Path $TestDrive 'absent.txt') -Map -ErrorAction Stop } | Should -Throw
        # A member of an archive has no file of its own to map; without -Map its text is read.
        $member = Join-Path $TestDrive 'member.txt'
        [IO.File]::WriteAllText($member, 'alpha 12')
        $zip = Join-Path $TestDrive 'bundle.zip'
        Compress-Archive -LiteralPath $member -DestinationPath $zip
        { New-TrexInput -LiteralPath $zip -Map -ErrorAction Stop } | Should -Throw '*member of an archive*'
        (New-TrexInput -LiteralPath $zip).Bytes | Should -Be 8
    }

    It 'writes a map''s rewritten and masked bytes as a byte[], its lines with their bytes, and reads its fields as text' {
        $file = Join-Path $TestDrive 'mapped-out.txt'
        # A byte that is not text, 0xFF, among the lines, which a byte[] keeps and a string reads as U+FFFD.
        $bytes = [Text.Encoding]::UTF8.GetBytes("alpha 12`n") + [byte[]](0xFF) + [Text.Encoding]::UTF8.GetBytes(" beta 345`n")
        [IO.File]::WriteAllBytes($file, $bytes)
        $mapped = New-TrexInput -Path $file -Map
        $rewritten = Edit-TrexText $p '${w}=${n}' -Input $mapped
        $rewritten.GetType() | Should -Be ([byte[]])
        $rewritten | Should -Be ([Text.Encoding]::UTF8.GetBytes("alpha=12`n") + [byte[]](0xFF) + [Text.Encoding]::UTF8.GetBytes(" beta=345`n"))
        # A script block reads each match placed in bytes, with its bytes, and may write bytes.
        $byBlock = Edit-TrexText $p -ScriptBlock { [byte[]]($_.Bytes | Select-Object -First 1) } -Input $mapped
        $byBlock | Should -Be ([byte[]](0x61, 0x0A, 0xFF, 0x20, 0x62, 0x0A))
        $masked = Protect-TrexText '\N' -Input $mapped
        $masked.GetType() | Should -Be ([byte[]])
        $masked | Should -Be ([Text.Encoding]::UTF8.GetBytes("alpha **`n") + [byte[]](0xFF) + [Text.Encoding]::UTF8.GetBytes(" beta ***`n"))
        # -InputBytes keeps its string, a byte that is not text read as U+FFFD.
        (Edit-TrexText $p '${w}=${n}' -InputBytes $bytes).GetType() | Should -Be ([string])
        # A map's lines have their bytes exactly; a string's have none.
        $lines = Get-TrexLine -Input $mapped -Head 2
        $lines[1].Bytes | Should -Be ([byte[]](0xFF) + [Text.Encoding]::UTF8.GetBytes(' beta 345'))
        $lines[1].Text | Should -BeExactly "$([char]0xFFFD) beta 345"
        (Get-TrexLine -InputObject "a 1`nb 2" -Head 1).Bytes | Should -BeNullOrEmpty
        # The fields a conversion reads are the map's bytes read as text.
        $rows = ConvertFrom-TrexText -Pattern '\W:word \N:number' -Input $mapped
        $rows.word | Should -Be @('alpha', 'beta')
        @($rows.number | ForEach-Object { "$_" }) | Should -Be @('12', '345')
        $mapped.Dispose()
    }

    It 'reads the strings piped in as the lines of one input, as Select-TrexMatch reads them' {
        $lines = 'alpha 12', 'beta 345', '', "gamma 6`n", 'omega 9'
        $held = @($lines | New-TrexInput)
        $held.Count | Should -Be 1
        $held[0] | Should -BeOfType ([Trex.Input])
        # Each string ends a line, where it does not end with a newline of its own.
        $joined = "alpha 12`nbeta 345`n`ngamma 6`nomega 9`n"
        $held[0].Bytes | Should -Be $joined.Length
        $p.FindAll($held[0]).Text | Should -Be $p.FindAll($joined).Text
        $p.FindAll($held[0]).Start | Should -Be $p.FindAll($joined).Start
        $piped = $lines | Select-TrexMatch $p
        (Select-TrexMatch $p -Input $held[0]).Start | Should -Be $piped.Start
        (Select-TrexMatch $p -Input $held[0]).LineNumber | Should -Be $piped.LineNumber
        # One string piped in is one line, and a string by position or by name is held as it is.
        ('a 1' | New-TrexInput).Bytes | Should -Be 4
        (New-TrexInput 'a 1').Bytes | Should -Be 3
        (New-TrexInput -InputObject 'a 1').Bytes | Should -Be 3
        ('' | New-TrexInput).Bytes | Should -Be 1
        # An empty pipe makes no input.
        @(@() | New-TrexInput).Count | Should -Be 0
    }

    It 'joins a file''s lines by line feeds, so a match''s offset is the joined text''s where the file ends its lines in CR LF' {
        $file = Join-Path $TestDrive 'crlf.txt'
        [IO.File]::WriteAllText($file, "alpha 12`r`nbeta 345`r`n")
        $piped = Get-Content -LiteralPath $file | New-TrexInput
        $whole = New-TrexInput -Path $file
        $piped.Bytes | Should -Be 18
        $whole.Bytes | Should -Be 20
        $p.FindAll($piped).Start | Should -Be @(0, 9)
        $p.FindAll($whole).Start | Should -Be @(0, 10)
        # A file piped in is read as -LiteralPath reads it and makes an input of its own, and the
        # strings piped before and after it are the lines of one input, written at the end.
        $both = @('x 1', (Get-Item -LiteralPath $file), 'omega 9' | New-TrexInput)
        $both.Bytes | Should -Be @(20, 12)
        $p.FindAll($both[1]).Text | Should -Be @('x 1', 'omega 9')
    }

    It 'refuses a Trex.Input handed to it by position, by name or piped in, and makes no input of the lines piped beside it' {
        $held = New-TrexInput 'a 1'
        { New-TrexInput $held -ErrorAction Stop } | Should -Throw '*New-TrexInput reads a string and was handed a Trex.Input*'
        { New-TrexInput -InputObject $held -ErrorAction Stop } | Should -Throw '*New-TrexInput reads a string and was handed a Trex.Input*'
        { $held | New-TrexInput } | Should -Throw '*New-TrexInput reads a string and was handed a Trex.Input*'
        $made = @(try { 'b 2', $held, 'c 3' | New-TrexInput } catch { 'refused' })
        $made | Should -Be @('refused')
    }

    It 'leaves no pipe waiting at a prompt: in a PowerShell that cannot prompt, each pipe into it ends and none lacks a parameter' {
        $file = Join-Path $TestDrive 'piped.txt'
        [IO.File]::WriteAllText($file, "alpha 12`nbeta 345`n")
        # A PowerShell that cannot prompt fails a command that would ask for a parameter, and names the
        # parameter it lacks; one that can prompt waits. Each pipe below runs in one that cannot, with
        # nothing to read on its standard input, and writes a line: its name, how many inputs it made,
        # their sizes, and the errors it met.
        $pipes = @'
Import-Module (Join-Path $env:PWRS_MODULE 'Trex.psd1')
$file = $env:TREX_PIPED_FILE
$held = New-TrexInput 'a 1'
$pipes = [ordered]@{
    'two strings' = { 'a 1', 'b 2' | New-TrexInput }
    'one string' = { 'a 1' | New-TrexInput }
    'an empty string' = { '' | New-TrexInput }
    'nothing' = { @() | New-TrexInput }
    'null' = { $null | New-TrexInput }
    'numbers' = { 1, 2 | New-TrexInput }
    'an object' = { [pscustomobject]@{ a = 1 } | New-TrexInput }
    'the lines of a file' = { Get-Content -LiteralPath $file | New-TrexInput }
    'a file' = { Get-Item -LiteralPath $file | New-TrexInput }
    'a string and a file' = { 'a 1', (Get-Item -LiteralPath $file) | New-TrexInput }
    'an input' = { $held | New-TrexInput }
    'a string beside -InputObject' = { 'a 1' | New-TrexInput -InputObject 'b 2' }
    'a string beside -Path' = { 'a 1' | New-TrexInput -Path $file }
}
foreach ($name in $pipes.Keys) {
    $wrote = @(try { & $pipes[$name] 2>&1 } catch { $_ })
    $made = @($wrote | Where-Object { $_ -is [Trex.Input] })
    $met = @($wrote | Where-Object { $_ -is [System.Management.Automation.ErrorRecord] } | ForEach-Object { ($_.FullyQualifiedErrorId -split ',')[0] })
    '{0}|{1}|{2}|{3}' -f $name, $made.Count, (@($made | ForEach-Object { $_.Bytes }) -join ','), ($met -join ',')
}
'every pipe ended'
'@
        $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($pipes))
        $start = [System.Diagnostics.ProcessStartInfo]::new((Get-Process -Id $PID).Path, "-NoProfile -NonInteractive -EncodedCommand $encoded")
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        $start.RedirectStandardInput = $true
        $start.RedirectStandardOutput = $true
        $start.RedirectStandardError = $true
        $start.EnvironmentVariables['TREX_PIPED_FILE'] = $file
        $shell = [System.Diagnostics.Process]::Start($start)
        $shell.StandardInput.Close()
        $out = $shell.StandardOutput.ReadToEndAsync()
        $null = $shell.StandardError.ReadToEndAsync()
        if (-not $shell.WaitForExit(180000)) {
            $shell.Kill()
            throw 'a pipe into New-TrexInput did not end within three minutes, and the PowerShell started for it was stopped'
        }
        $lines = @($out.Result -split "`r?`n" | Where-Object { $_ })
        $lines[-1] | Should -BeExactly 'every pipe ended'
        $ran = @{}
        foreach ($line in $lines | Select-Object -SkipLast 1) {
            $name, $count, $sizes, $met = $line -split '\|'
            $ran[$name] = [pscustomobject]@{ Made = [int] $count; Sizes = $sizes; Met = $met }
        }
        $ran.Count | Should -Be 13
        @($ran.Keys | Where-Object { $ran[$_].Met -match 'MissingMandatoryParameter' }) | Should -BeNullOrEmpty
        $ran['two strings'] | ForEach-Object { $_.Made, $_.Sizes, $_.Met } | Should -Be @(1, '8', '')
        $ran['one string'] | ForEach-Object { $_.Made, $_.Sizes, $_.Met } | Should -Be @(1, '4', '')
        $ran['an empty string'] | ForEach-Object { $_.Made, $_.Sizes, $_.Met } | Should -Be @(1, '1', '')
        $ran['nothing'] | ForEach-Object { $_.Made, $_.Sizes, $_.Met } | Should -Be @(0, '', '')
        $ran['null'] | ForEach-Object { $_.Made, $_.Sizes, $_.Met } | Should -Be @(0, '', 'ParameterArgumentValidationErrorNullNotAllowed')
        $ran['numbers'] | ForEach-Object { $_.Made, $_.Sizes, $_.Met } | Should -Be @(1, '4', '')
        # An object that is not a string is read as the text it turns into, here `@{a=1}`, as a line.
        $ran['an object'] | ForEach-Object { $_.Made, $_.Sizes, $_.Met } | Should -Be @(1, '7', '')
        $ran['the lines of a file'] | ForEach-Object { $_.Made, $_.Sizes, $_.Met } | Should -Be @(1, '18', '')
        $ran['a file'] | ForEach-Object { $_.Made, $_.Sizes, $_.Met } | Should -Be @(1, '18', '')
        $ran['a string and a file'] | ForEach-Object { $_.Made, $_.Sizes, $_.Met } | Should -Be @(2, '18,4', '')
        $ran['an input'] | ForEach-Object { $_.Made, $_.Sizes, $_.Met } | Should -Be @(0, '', 'TrexInput')
        $ran['a string beside -InputObject'] | ForEach-Object { $_.Made, $_.Sizes, $_.Met } | Should -Be @(0, '', 'InputObjectNotBound')
        $ran['a string beside -Path'] | ForEach-Object { $_.Made, $_.Sizes, $_.Met } | Should -Be @(0, '', 'InputObjectNotBound')
    }

    It 'is read by a pattern''s methods as the string it was made from' {
        $held = New-TrexInput $text
        $want = $p.FindAll($text)
        $want.Text | Should -Be @('alpha 12', 'beta 345', 'gamma 6', 'delta 78', 'omega 9')
        # The first scan makes the lex the input keeps, and the later ones read it.
        foreach ($call in 1..3) {
            $got = $p.FindAll($held)
            $got.Text | Should -Be $want.Text
            $got.Start | Should -Be $want.Start
            $got.Length | Should -Be $want.Length
            @($got | ForEach-Object { $_.Captures.w }) | Should -Be @($want | ForEach-Object { $_.Captures.w })
            @($got | ForEach-Object { $_.Groups[1].Start }) | Should -Be @($want | ForEach-Object { $_.Groups[1].Start })
            @($got | ForEach-Object { $_.Groups[1].Value }) | Should -Be @($want | ForEach-Object { $_.Groups[1].Value })
        }
        $p.IsMatch($held) | Should -BeTrue
        (New-TrexPattern '\N \N \N').IsMatch($held) | Should -BeFalse
        $p.Find($held).Text | Should -BeExactly 'alpha 12'
        $p.Find($held).Start | Should -Be $p.Find($text).Start
        (New-TrexPattern '\N \N \N').Find($held) | Should -BeNullOrEmpty
        $p.Replace($held, '<${n}>') | Should -BeExactly $p.Replace($text, '<${n}>')
        $p.Split($held) | Should -Be $p.Split($text)
    }

    It 'is read by a second pattern through the lex the first one''s scan kept' {
        $held = New-TrexInput $text
        $p.FindAll($held).Count | Should -Be 5
        $numbers = New-TrexPattern '\N'
        $numbers.FindAll($held).Text | Should -Be $numbers.FindAll($text).Text
        $numbers.FindAll($held).Start | Should -Be $numbers.FindAll($text).Start
    }

    It 'is read by a pattern compiled with declared atoms as its string is' {
        Register-TrexAtom kb -Shape 'KB[0-9]{7}'
        try {
            $shaped = New-TrexPattern '\{kb}:k'
            $article = 'see KB5031354 and KB5031355'
            $held = New-TrexInput $article
            $shaped.FindAll($held).Text | Should -Be $shaped.FindAll($article).Text
            $shaped.FindAll($held).Start | Should -Be @(4, 18)
        }
        finally {
            Unregister-TrexAtom kb
        }
    }

    It 'is read by a raw search as its string is' {
        $raw = New-TrexPattern -Bytes 'eta|lta'
        $held = New-TrexInput $text
        $raw.FindAll($held).Text | Should -Be $raw.FindAll($text).Text
        $raw.FindAll($held).Start | Should -Be $raw.FindAll($text).Start
    }

    It 'lets go of its text when disposed, and a method handed it then fails' {
        $held = New-TrexInput 'a 1'
        $p.FindAll($held).Count | Should -Be 1
        $held.Dispose()
        { $p.FindAll($held) } | Should -Throw
        { $p.IsMatch($held) } | Should -Throw
    }

    It 'says how many bytes of text it has, and how many the readings kept of it take now' {
        $held = New-TrexInput $text
        $held.Bytes | Should -BeOfType ([long])
        $held.Bytes | Should -Be ([Text.Encoding]::UTF8.GetByteCount($text))
        (New-TrexInput '').Bytes | Should -Be 0
        # Nothing is kept until an operation keeps a reading; each reading kept adds to the count.
        $held.Kept | Should -BeOfType ([long])
        $held.Kept | Should -Be 0
        $p.FindAll($held).Count | Should -Be 5
        $afterScan = $held.Kept
        $afterScan | Should -BeGreaterThan 0
        # A second scan reads the lex the first kept and keeps nothing more.
        $p.FindAll($held).Count | Should -Be 5
        $held.Kept | Should -Be $afterScan
        $null = Measure-TrexMagnitude -Input $held
        $held.Kept | Should -BeGreaterThan $afterScan
        # The text's size does not change with what is kept.
        $held.Bytes | Should -Be ([Text.Encoding]::UTF8.GetByteCount($text))
        # Neither is a script's to set.
        { $held.Bytes = 1 } | Should -Throw
        { $held.Kept = 1 } | Should -Throw
    }

    It 'counts the bytes of its string as UTF-8 before an operation reads it, an unpaired surrogate as U+FFFD' {
        $odd = 'caf' + [char]0xE9 + ' ' + [char]::ConvertFromUtf32(0x1D11E) + ' ' + [char]0xD800 + ' end 12'
        $bytes = [Text.Encoding]::UTF8.GetByteCount($odd)
        $held = New-TrexInput $odd
        $held.Bytes | Should -Be $bytes
        "$held" | Should -BeExactly "Trex.Input of $bytes bytes"
        $held.Kept | Should -Be 0
        (New-TrexPattern '\N').FindAll($held).Text | Should -Be @('12')
        $held.Bytes | Should -Be $bytes
        $made = [Trex.Input]::new($odd)
        "$made" | Should -BeExactly "Trex.Input of $bytes bytes"
        (New-TrexPattern '\N').FindAll($made).Text | Should -Be @('12')
    }

    It 'shows Bytes and Kept at the prompt, in a table and in a list' {
        $held = New-TrexInput 'a 1 b 22'
        $shown = @(($held | Out-String) -split "`r?`n" | ForEach-Object { $_.TrimEnd() } | Where-Object { $_ })
        $shown[0] | Should -Match '^\s*Bytes\s+Kept$'
        $shown[2] | Should -Match '^\s*8\s+0$'
        $listed = $held | Format-List | Out-String
        $listed | Should -Match '(?m)^Bytes\s+: 8\s*$'
        $listed | Should -Match '(?m)^Kept\s+: 0\s*$'
        ($held | Select-Object Bytes, Kept | ConvertTo-Json -Compress) | Should -BeExactly '{"Bytes":8,"Kept":0}'
    }
}

Describe 'The registers of a match' {
    BeforeAll {
        [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', 'text', Justification = 'the It blocks below read it')]
        [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', 'found', Justification = 'the It blocks below read it')]
        [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', 'sorted', Justification = 'the It blocks below read it')]
        param()
        # The pattern writes its registers in an order that is not the order of their names.
        $p = New-TrexPattern '\W:zeta \N:alpha \W:mid \N:Beta'
        $text = "one 1 two 2`nthree 3 four 4`n"
        $found = $p.FindAll($text)
        $sorted = @('Beta', 'alpha', 'mid', 'zeta')
    }

    It 'lists Groups sorted by name, capitals ahead of small letters, and the pattern''s CaptureNames in the order it writes them' {
        $p.CaptureNames | Should -Be @('zeta', 'alpha', 'mid', 'Beta')
        $found.Count | Should -Be 2
        $found[0].Groups.Name | Should -Be $sorted
        $found[1].Groups.Name | Should -Be $sorted
        $found[1].Groups.Text | Should -Be @('4', '3', 'four', 'three')
    }

    It 'gives Captures as a hashtable a script reads by name, tests as one and hands on as one' {
        $c = $found[0].Captures
        $c -is [hashtable] | Should -BeTrue
        $c -is [System.Collections.IDictionary] | Should -BeTrue
        $c.Count | Should -Be 4
        $c.zeta | Should -BeExactly 'one'
        $c['alpha'] | Should -BeExactly '1'
        $c.ContainsKey('mid') | Should -BeTrue
        $c.Contains('Beta') | Should -BeTrue
        $c.ContainsValue('two') | Should -BeTrue
        # A name is matched by its case, and a position is not a name.
        $c.ContainsKey('beta') | Should -BeFalse
        $c[2] | Should -BeNullOrEmpty
        & { param([hashtable] $table) $table.Count } $c | Should -Be 4
        & { param([System.Collections.IDictionary] $table) $table.Count } $c | Should -Be 4
        $copy = $c.Clone()
        $copy -is [hashtable] | Should -BeTrue
        $copy.Count | Should -Be 4
        ($c + @{ extra = 'x' }).Count | Should -Be 5
        $names = [string[]] @($c.Keys)
        [Array]::Sort($names, [StringComparer]::Ordinal)
        $names | Should -Be $sorted
        # A line written under -NotMatch binds nothing, and its Captures is the same hashtable, empty.
        $line = Select-TrexMatch '\N' -InputObject "no number`n" -NotMatch
        $line.Captures -is [hashtable] | Should -BeTrue
        $line.Captures.Count | Should -Be 0
        $line.Captures.GetType() | Should -Be $c.GetType()
    }

    It 'reads the names of Captures back sorted by name, on every scan and on both PowerShells' {
        # PowerShell 7's own ordered hashtable, and on Windows PowerShell 5.1, which has none, the PWRS runtime's.
        $ordered = if ($PSVersionTable.PSVersion.Major -ge 7) { 'System.Management.Automation.OrderedHashtable' } else { 'Pwrs.OrderedHashtable' }
        $found[0].Captures.GetType().FullName | Should -BeExactly $ordered
        foreach ($scan in 1..50) {
            foreach ($m in $p.FindAll($text)) {
                @($m.Captures.Keys) | Should -Be $sorted
            }
        }
        @($found[1].Captures.Keys) | Should -Be @($found[1].Groups.Name)
        @($found[1].Captures.Values) | Should -Be @('4', '3', 'four', 'three')
        @($found[0].Captures.GetEnumerator() | ForEach-Object { $_.Key }) | Should -Be $sorted
        ($found[0].Captures | ConvertTo-Json -Compress) | Should -BeExactly '{"Beta":"2","alpha":"1","mid":"two","zeta":"one"}'
        @(([pscustomobject] $found[0].Captures).PSObject.Properties.Name) | Should -Be $sorted
        @($found[0].Captures.Clone().Keys) | Should -Be $sorted
        # A name a script sets anew comes last.
        $own = $p.Find($text).Captures
        $own.added = 'x'
        @($own.Keys) | Should -Be ($sorted + 'added')
        # The matches a cmdlet writes and the findings of a rule carry the same hashtable.
        @((Select-TrexMatch $p -InputObject $text)[0].Captures.Keys) | Should -Be $sorted
        $rules = Join-Path $TestDrive 'registers.trex'
        Write-TrexTestFile -Path $rules -Text "rule pair warning `"a pair`" = \W:zeta \N:alpha`n"
        $finding = @(Invoke-TrexRule -RuleFile $rules -InputObject $text)[0]
        $finding.Captures.GetType().FullName | Should -BeExactly $ordered
        @($finding.Captures.Keys) | Should -Be @('alpha', 'zeta')
    }
}

Describe 'A string handed again' {
    BeforeAll {
        [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', 'p', Justification = 'the It blocks below read it')]
        param()
        # A pattern the single-pass engine answers, whose rung says whether
        # the scan read a kept lex; a route answers a word and a number alike
        # either way.
        $p = New-TrexPattern '\M{>6}'

        # A new string object longer than one chunk of the library's
        # readings, 2048 bytes, so the module notes it: 300 lines, each a
        # word and a number of magnitude above 6.
        function New-LongText([string] $Tag) {
            -join (1..300 | ForEach-Object { "$Tag 9000000$_`n" })
        }

        # The rung the scan of the string took, as -Explain reads it.
        function Get-Route([string] $Text) {
            @(Select-TrexMatch $p -InputObject $Text -Explain)[0].Explanation.Route
        }
    }

    It 'keeps nothing for a string read once, makes an input of its own at the second call and reads its kept lex at the third' {
        $text = New-LongText 'thrice'
        $want = @(Select-TrexMatch $p -InputObject ([string]::new($text.ToCharArray())) | ForEach-Object { '{0}+{1}' -f $_.Start, $_.Length })
        $routes = foreach ($call in 1..3) { Get-Route $text }
        # The first call kept nothing, so the second lexes the whole text
        # again, through the input it makes, which keeps that lex.
        $routes[0] | Should -Not -Match 'kept'
        $routes[1] | Should -Not -Match 'kept'
        $routes[2] | Should -Match 'kept'
        @(Select-TrexMatch $p -InputObject $text | ForEach-Object { '{0}+{1}' -f $_.Start, $_.Length }) | Should -Be $want
    }

    It 'shares what it keeps between the cmdlets and a pattern''s methods, and reads an equal copy anew' {
        $text = New-LongText 'shared'
        $null = Measure-TrexMagnitude -InputObject $text
        $p.FindAll($text).Count | Should -Be 300
        Get-Route $text | Should -Match 'kept'
        $copy = [string]::new($text.ToCharArray())
        Get-Route $copy | Should -Not -Match 'kept'
    }

    It 'reads a string shorter than a chunk as a plain call does on every call' {
        $short = 'alpha 90000001 beta 90000002'
        foreach ($call in 1..3) {
            Get-Route $short | Should -Not -Match 'kept'
        }
    }

    It 'keeps no string alive once the script lets go of it' {
        function Read-AndForget {
            $text = New-LongText "forgotten $([guid]::NewGuid())"
            $null = Select-TrexMatch $p -InputObject $text -CountMatches
            $null = Select-TrexMatch $p -InputObject $text -CountMatches
            [WeakReference]::new($text)
        }
        $weak = Read-AndForget
        [GC]::Collect()
        [GC]::WaitForPendingFinalizers()
        [GC]::Collect()
        $weak.IsAlive | Should -BeFalse
    }

    It 'notes 64 strings at the most, and forgets a string seen once first' {
        # The table is the process's, so the strings run in a PowerShell of
        # their own, where no other test has noted any.
        $script = @'
Import-Module (Join-Path $env:PWRS_MODULE 'Trex.psd1')
$p = New-TrexPattern '\M{>6}'
function New-LongText([string] $Tag) { -join (1..300 | ForEach-Object { "$Tag 9000000$_`n" }) }
function Get-Route([string] $Text) { @(Select-TrexMatch $p -InputObject $Text -Explain)[0].Explanation.Route }
$kept = New-LongText 'kept'
$null = Get-Route $kept
$null = Get-Route $kept
$once = foreach ($n in 1..63) { New-LongText "once$n" }
foreach ($text in $once) { $null = Get-Route $text }
$last = New-LongText 'last'
$null = Get-Route $last
'kept|{0}' -f (Get-Route $kept)
$null = Get-Route $once[1]
'second seen once|{0}' -f (Get-Route $once[1])
$null = Get-Route $once[0]
'first seen once|{0}' -f (Get-Route $once[0])
'every string read'
'@
        $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($script))
        $start = [System.Diagnostics.ProcessStartInfo]::new((Get-Process -Id $PID).Path, "-NoProfile -NonInteractive -EncodedCommand $encoded")
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        $start.RedirectStandardInput = $true
        $start.RedirectStandardOutput = $true
        $start.RedirectStandardError = $true
        $shell = [System.Diagnostics.Process]::Start($start)
        $shell.StandardInput.Close()
        $out = $shell.StandardOutput.ReadToEndAsync()
        $said = $shell.StandardError.ReadToEndAsync()
        if (-not $shell.WaitForExit(180000)) {
            $shell.Kill()
            throw 'the PowerShell started for the 65 strings did not end within three minutes, and was stopped'
        }
        $lines = @($out.Result -split "`r?`n" | Where-Object { $_ })
        $lines[-1] | Should -BeExactly 'every string read' -Because $said.Result
        $routes = @{}
        foreach ($line in $lines | Select-Object -SkipLast 1) {
            $name, $route = $line -split '\|', 2
            $routes[$name] = $route
        }
        # The string with an input stays when the 65th is noted.
        $routes['kept'] | Should -Match 'kept'
        # The second string seen once stays noted: its call above made its
        # input, and the next read that input's lex.
        $routes['second seen once'] | Should -Match 'kept'
        # The first, read least recently, was forgotten: its call above
        # noted it anew, and the next made its input and lexed the text.
        $routes['first seen once'] | Should -Not -Match 'kept'
    }
}

Describe 'New-TrexPattern readings' {
    It 'reads a pattern given no switch by inference and says why' {
        $edges = New-TrexPattern '[A-Z][a-z]+ed\b'
        $edges.Reading | Should -Be 'bytes'
        $edges.Reason | Should -Match 'of a regular expression'
        $edges.Reason | Should -Match '-Tokens'
        $edges.Find('xWalked').Text | Should -Be 'Walked'
        (New-TrexPattern '\W \N').Reading | Should -Be 'tokens'
        (New-TrexPattern 'alpha').Reason | Should -Match 'one word matches that whole word'
        (New-TrexPattern '/ab/i').IsMatch('xABy') | Should -BeTrue
    }

    It 'reads the pattern as the kind that -Bytes or -Tokens names, whatever its form' {
        (New-TrexPattern '[A-Z][a-z]+ed\b' -Tokens).Reading | Should -Be 'tokens'
        $raw = New-TrexPattern 'alpha' -Bytes
        $raw.Reading | Should -Be 'bytes'
        $raw.Reason | Should -Match '^-Bytes is given; for a TREX pattern, give -Tokens$'
        { New-TrexPattern 'alpha' -Bytes -Tokens } | Should -Throw '*two kinds of pattern*'
    }

    It 'finds the whole word for a pattern of one word, in every cmdlet that takes a pattern' {
        $line = 'ERROR order 4413 failed'
        $word = New-TrexPattern 'ERROR'
        $word.Source | Should -BeExactly 'ERROR'
        $word.Find($line).Text | Should -BeExactly 'ERROR'
        # The longer word is another token.
        $word.IsMatch('ERRORS counted') | Should -BeFalse
        $word.Replace($line, 'WARN') | Should -BeExactly 'WARN order 4413 failed'

        @($line, 'ERRORS counted' | Select-TrexMatch 'ERROR').Text | Should -BeExactly 'ERROR'
        Test-TrexMatch 'failed' $line | Should -BeTrue
        $line | Edit-TrexText 'ERROR' 'WARN' | Should -BeExactly 'WARN order 4413 failed'
        $line | Protect-TrexText 'ERROR' | Should -BeExactly '***** order 4413 failed'
        ($line | Group-TrexMatch 'ERROR' -Key '${0}').Key | Should -BeExactly 'ERROR'
        (Find-TrexRecord 'ERROR' "$line`nINFO order 4414 paid").Text | Should -BeExactly $line
    }

    It 'finds the whole word beside a library' {
        $library = New-TrexLibrary -Declaration 'kind ticket = "OPS" "-" \N'
        (Select-TrexMatch 'ERROR' 'ERROR OPS-12' -Library $library).Text | Should -BeExactly 'ERROR'
    }
}
