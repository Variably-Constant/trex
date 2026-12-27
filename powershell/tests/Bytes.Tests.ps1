BeforeAll {
    . (Join-Path $PSScriptRoot 'Common.ps1')
    Import-TrexModule

    # A pattern that prefers `a` where `a b` also reads.
    $script:ShortFirst = '"a" | "a" "b"'
    $script:Split = '*a span starts or ends inside a character*-InputBytes*-Path*'

    # Written by code point, since Windows PowerShell reads a script with no
    # byte order mark in the ANSI code page: two bytes of UTF-8 in one UTF-16
    # unit, and four bytes in two.
    $script:Acute = [string][char]0xE9
    $script:Smile = [char]::ConvertFromUtf32(0x1F600)

    function New-Bytes {
        param([Parameter(ValueFromRemainingArguments)][int[]] $Value)
        , [byte[]] $Value
    }

    function Get-ScratchFile {
        param([string] $Name, [byte[]] $Bytes)
        $path = Join-Path $TestDrive $Name
        [System.IO.File]::WriteAllBytes($path, $Bytes)
        $path
    }

    function Get-Hex {
        param([byte[]] $Bytes)
        ($Bytes | ForEach-Object { '{0:X2}' -f $_ }) -join ' '
    }
}

Describe 'A raw search' {
    It 'matches inside a token, which a token pattern does not' {
        (Select-TrexMatch -Bytes 'rror' -InputObject 'an error').Text | Should -BeExactly 'rror'
        (Select-TrexMatch -Bytes 'rror' -InputObject 'an error').Start | Should -Be 4
        Select-TrexMatch '"rror"' -InputObject 'an error' | Should -BeNullOrEmpty
    }

    It 'leaves Bytes $null on a token pattern and fills it under -Bytes' {
        (Select-TrexMatch '"error"' -InputObject 'an error').Bytes | Should -BeNullOrEmpty
        $m = Select-TrexMatch -Bytes '(?P<r>rr)' -InputObject 'an error'
        Get-Hex $m.Bytes | Should -BeExactly '72 72'
        Get-Hex $m.Groups[0].Bytes | Should -BeExactly '72 72'
        ($m.Bytes).GetType().FullName | Should -BeExactly 'System.Byte[]'
    }

    It 'compiles under New-TrexPattern -Bytes and keeps how it reads a file' {
        $f = Get-ScratchFile 'marked.txt' (New-Bytes 0xEF 0xBB 0xBF 0x68 0x69 0x0A)
        $p = New-TrexPattern -Bytes 'hi'
        (Select-TrexMatch $p -Path $f).Start | Should -Be 3
        (Select-TrexMatch (New-TrexPattern -Bytes -Decode 'hi') -Path $f).Start | Should -Be 0
    }

    It 'refuses what it cannot take, naming why' {
        { New-TrexPattern 'a' -Decode } | Should -Throw '*goes with -Bytes*'
        { New-TrexPattern 'a' -Bytes -Library (New-TrexLibrary) } | Should -Throw '*-Bytes takes no -Library*'
        { New-TrexPattern 'a' -Library (New-TrexLibrary -Bytes) } | Should -Throw '*has regular expressions*'
        { Select-TrexMatch (New-TrexPattern '"a"') -Bytes -InputObject 'a' } | Should -Throw '*TREX pattern*New-TrexPattern -Bytes*'
        { New-TrexLibrary -Bytes -FromSession } | Should -Throw '*-Bytes takes no -FromSession*'
        { Select-TrexMatch -Bytes 'a' -Path $PSScriptRoot -Index } | Should -Throw '*-Bytes takes no -Index*'
    }
}

Describe 'A byte-pattern in a token pattern' {
    It 'runs a span between tokens, and a named group in it binds' {
        $m = Select-TrexMatch '\W \{bytes:\s+(?<sep>-)\s+} \W' -InputObject 'a  -  b'
        $m.Text | Should -BeExactly 'a  -  b'
        ($m.Groups | Where-Object Name -eq 'sep').Text | Should -BeExactly '-'
    }

    It 'opens on whitespace where the span takes it' {
        (Select-TrexMatch '\{bytes:\s+-}' -InputObject 'a  - b').Start | Should -Be 1
    }

    It 'binds part of a token' {
        $m = Select-TrexMatch '`(?<word>[a-z]+)(?<num>\d+)`' -InputObject 'abc123'
        ($m.Groups | Where-Object Name -eq 'word').Text | Should -BeExactly 'abc'
        ($m.Groups | Where-Object Name -eq 'num').Text | Should -BeExactly '123'
        'abc123' | Edit-TrexText '`(?<word>[a-z]+)(?<num>\d+)`' '${2}${1}' | Should -BeExactly '123abc'
    }
}

Describe 'A span inside a character of a string' {
    It '<Name> raises, naming -Path and -InputBytes' -TestCases @(
        @{ Name = 'Select-TrexMatch'; Call = { Select-TrexMatch -Bytes '\xA9' -InputObject $Acute } }
        @{ Name = 'Select-TrexMatch -Raw'; Call = { Select-TrexMatch -Bytes '\xA9' -InputObject $Acute -Raw } }
        @{ Name = 'Select-TrexMatch -Format'; Call = { Select-TrexMatch -Bytes '\xA9' -InputObject $Acute -Format '${0}' } }
        @{ Name = 'Select-TrexMatch -Json'; Call = { Select-TrexMatch -Bytes '\xA9' -InputObject $Acute -Json } }
        @{ Name = 'a string piped in'; Call = { $Acute | Select-TrexMatch -Bytes '\xA9' } }
        @{ Name = 'a register'; Call = { Select-TrexMatch -Bytes '(\xC3)\xA9' -InputObject $Acute } }
        @{ Name = 'a named group between backticks'; Call = { Select-TrexMatch '`(?<c>\xC3)\xA9`' -InputObject $Acute } }
        @{ Name = 'a named group in a span'; Call = { Select-TrexMatch '\{bytes:(?<c>\xC3)\xA9}' -InputObject $Acute } }
        @{ Name = 'a longest end'; Call = { Select-TrexMatch -Bytes 'a|a\xC3' -InputObject "a$Acute" -LongestEnd } }
        @{ Name = 'Edit-TrexText'; Call = { $Acute | Edit-TrexText -Bytes '\xA9' 'x' } }
        @{ Name = 'Edit-TrexText -ScriptBlock'; Call = { $Acute | Edit-TrexText -Bytes '\xA9' -ScriptBlock { 'x' } } }
        @{ Name = 'Protect-TrexText'; Call = { $Acute | Protect-TrexText -Bytes '\xA9' } }
        @{ Name = 'Group-TrexMatch'; Call = { $Acute | Group-TrexMatch -Bytes '\xA9' -Key '${0}' } }
        @{ Name = 'Find-TrexRecord'; Call = { $Acute | Find-TrexRecord -Bytes '\xA9' -RecordSpan '\xA9' } }
        @{ Name = 'a pattern''s Find'; Call = { (New-TrexPattern -Bytes '\xA9').Find($Acute) } }
        @{ Name = 'a pattern''s FindAll'; Call = { (New-TrexPattern -Bytes '\xA9').FindAll($Acute) } }
        @{ Name = 'a pattern''s Replace'; Call = { (New-TrexPattern -Bytes '\xA9').Replace($Acute, 'x') } }
        @{ Name = 'a pattern''s Split'; Call = { (New-TrexPattern -Bytes '\xA9').Split($Acute) } }
        @{ Name = 'a scanner''s Push'; Call = { $s = New-TrexStreamScanner -Bytes '\xA9'; $s.Push($Acute); $s.Finish() } }
    ) {
        param($Name, $Call)
        $Call | Should -Throw $Split
    }

    It 'does not raise where nothing reports its offset' {
        (New-TrexPattern -Bytes '\xA9').IsMatch($Acute) | Should -BeTrue
        Test-TrexMatch -Bytes '\xA9' -InputObject $Acute | Should -BeTrue
        (Select-TrexMatch -Bytes '\xA9' -InputObject $Acute -CountMatches).Count | Should -Be 1
        Select-TrexMatch -Bytes '\xA9' -InputObject $Acute -Quiet | Should -BeTrue
    }

    It 'reads over the same text''s bytes, at byte offsets' {
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($Acute)
        $m = Select-TrexMatch -Bytes '\xA9' -InputBytes $bytes
        ($m.Start, $m.Length) | Should -Be @(1, 1)
        Get-Hex $m.Bytes | Should -BeExactly 'A9'
        $m.Text | Should -BeExactly ([string][char]0xFFFD)
    }

    It 'counts UTF-16 units over a string' {
        $text = "${Smile}x"
        $m = Select-TrexMatch -Bytes '[\x80-\xFF]+x' -InputObject $text
        ($m.Start, $m.Length) | Should -Be @(0, 3)
        $text.Substring($m.Start, $m.Length) | Should -BeExactly $m.Text
    }
}

Describe '-InputBytes' {
    It 'reads an array as -Path reads a file holding those bytes, with <Name>' -TestCases @(
        @{ Name = 'a token pattern over UTF-8'; Bytes = (0x62, 0x6F, 0x62, 0x40, 0x78, 0x2E, 0x63, 0x6F, 0x6D); Pattern = '\E:e'; Raw = $false }
        @{ Name = 'a token pattern over UTF-16'; Bytes = (0xFF, 0xFE, 0x68, 0x00, 0x69, 0x00); Pattern = '"hi"'; Raw = $false }
        @{ Name = 'a token pattern over a mark'; Bytes = (0xEF, 0xBB, 0xBF, 0x68, 0x69); Pattern = '"hi"'; Raw = $false }
        @{ Name = 'a raw search over a stray byte'; Bytes = (0x61, 0xFF, 0x62); Pattern = 'a.b'; Raw = $true }
        @{ Name = 'a raw search over a mark'; Bytes = (0xEF, 0xBB, 0xBF, 0x68, 0x69); Pattern = 'hi'; Raw = $true }
        @{ Name = 'a raw search over a NUL byte'; Bytes = (0x61, 0x00, 0x62); Pattern = 'a\x00b'; Raw = $true }
    ) {
        param($Name, $Bytes, $Pattern, $Raw)
        $array = [byte[]] $Bytes
        $f = Get-ScratchFile 'same.bin' $array
        $reading = @{}
        if ($Raw) { $reading.Bytes = $true }
        $fromArray = @(Select-TrexMatch $Pattern -InputBytes $array @reading)
        $fromFile = @(Select-TrexMatch $Pattern -Path $f @reading)
        $fromArray.Count | Should -Be 1
        $fromFile.Count | Should -Be 1
        $properties = 'Start', 'Length', 'Text', 'LineNumber', 'Column'
        foreach ($property in $properties) {
            $fromArray[0].$property | Should -Be $fromFile[0].$property -Because $property
        }
        Get-Hex $fromArray[0].Bytes | Should -BeExactly (Get-Hex $fromFile[0].Bytes)
    }

    It 'leaves Bytes $null for a token pattern' {
        (Select-TrexMatch '"hi"' -InputBytes ([System.Text.Encoding]::UTF8.GetBytes('hi'))).Bytes | Should -BeNullOrEmpty
    }

    It 'decodes under -Decode as a file reads' {
        $utf16 = New-Bytes 0xFF 0xFE 0x68 0x00 0x69 0x00
        (Select-TrexMatch -Bytes 'hi' -InputBytes $utf16) | Should -BeNullOrEmpty
        (Select-TrexMatch -Bytes -Decode 'hi' -InputBytes $utf16).Start | Should -Be 0
    }

    It 'takes a window, placed as a file''s is' {
        $bytes = [System.Text.Encoding]::UTF8.GetBytes("one`ntwo`n")
        $m = Select-TrexMatch -Bytes 'two' -InputBytes $bytes -Tail 1
        ($m.Start, $m.LineNumber) | Should -Be @(4, 2)
    }

    It 'names itself in a warning for a binary array a token pattern reads, as a file named outright is' {
        $bytes = New-Bytes 0x61 0x00 0x62
        Select-TrexMatch '"a"' -InputBytes $bytes -WarningVariable said -WarningAction SilentlyContinue | Should -BeNullOrEmpty
        "$said" | Should -BeLike '-InputBytes holds a NUL byte*'
        (Select-TrexMatch '"a"' -InputBytes $bytes -Binary).Text | Should -BeExactly 'a'
    }

    It 'reads an empty array as an empty file: no line to report' {
        Select-TrexMatch -Bytes 'x' -InputBytes ([byte[]]@()) -NotMatch | Should -BeNullOrEmpty
        (Select-TrexMatch -Bytes 'x' -InputObject '' -NotMatch).LineNumber | Should -Be 1
    }

    It '<Command> takes it by name' -TestCases @(
        @{ Command = 'Test-TrexMatch'; Arguments = @{ Pattern = 'rr'; Bytes = $true } ; Expected = $true }
    ) {
        param($Command, $Arguments, $Expected)
        & $Command @Arguments -InputBytes ([System.Text.Encoding]::UTF8.GetBytes('error')) | Should -Be $Expected
    }

    It 'still takes -Input for -InputObject' {
        (Select-TrexMatch '"a"' -Input 'a').Text | Should -BeExactly 'a'
    }

    It 'is what piping an array is not: a piped array reads each byte as the text of a number' {
        $bytes = New-Bytes 0x61 0xFF 0x62
        ($bytes | Select-TrexMatch '"255"').Text | Should -BeExactly '255'
        (Select-TrexMatch -Bytes '\xFF' -InputBytes $bytes).Start | Should -Be 1
    }
}

Describe 'A pattern''s methods' {
    It '<Name> reads a byte[] as bytes, not as the text of its numbers' -TestCases @(
        @{ Name = 'IsMatch'; Call = { param($p, $b) $p.IsMatch($b) }; Expected = $false }
        @{ Name = 'FindAll'; Call = { param($p, $b) @($p.FindAll($b)).Count }; Expected = 0 }
    ) {
        param($Name, $Call, $Expected)
        & $Call (New-TrexPattern '"255"') (New-Bytes 0x61 0xFF 0x62) | Should -Be $Expected
    }

    It 'read a byte[] under -Bytes at byte offsets, and a string at UTF-16 offsets' {
        $p = New-TrexPattern -Bytes '\xFF'
        $bytes = New-Bytes 0x61 0xFF 0x62
        $p.IsMatch($bytes) | Should -BeTrue
        $p.Find($bytes).Start | Should -Be 1
        Get-Hex $p.FindAll($bytes)[0].Bytes | Should -BeExactly 'FF'
        $s = New-TrexPattern -Bytes 'b'
        $s.Find("${Smile}b").Start | Should -Be 2
    }

    It 'write a string where a byte[] is rewritten, a stray byte read as U+FFFD' {
        $p = New-TrexPattern -Bytes 'b'
        $p.Replace((New-Bytes 0xFF 0x62), 'x') | Should -BeExactly ([string][char]0xFFFD + 'x')
        $p.Split((New-Bytes 0x61 0x62 0x63)) | Should -Be @('a', 'c')
    }

    It 'decode a byte[] for a token pattern, as a file is' {
        $p = New-TrexPattern '"hi"'
        $p.Find((New-Bytes 0xFF 0xFE 0x68 0x00 0x69 0x00)).Start | Should -Be 0
    }

    It 'still read anything else as the string it converts to' {
        (New-TrexPattern '\N').IsMatch(12) | Should -BeTrue
        (New-TrexPattern '"a"').IsMatch($null) | Should -BeFalse
    }

    It 'read bytes a pipeline gathered into an object[]' {
        $f = Get-ScratchFile 'gathered.bin' (New-Bytes 0x61 0xFF 0x62)
        $gathered = @([System.IO.File]::ReadAllBytes($f) | ForEach-Object { $_ })
        $gathered.GetType().FullName | Should -BeExactly 'System.Object[]'
        (New-TrexPattern -Bytes '\xFF').Find($gathered).Start | Should -Be 1
    }

    It 'refuse any other array, whose string is the text of its items' {
        { (New-TrexPattern '"97"').IsMatch(@(97, 255)) } | Should -Throw '*reads a string or a byte*given a System.Object*'
        { (New-TrexPattern '"97"').IsMatch([int[]](97, 255)) } | Should -Throw '*reads a string or a byte*given a System.Int32*'
    }
}

Describe 'A longest end' {
    It 'is $null unless asked for' {
        (Select-TrexMatch $ShortFirst -InputObject 'a b').LongestEnd | Should -BeNullOrEmpty
    }

    It 'is filled under -LongestEnd, in the units Start counts' {
        (Select-TrexMatch $ShortFirst -InputObject "$Smile a b" -LongestEnd).LongestEnd | Should -Be 6
        $m = Select-TrexMatch -Bytes 'a|ab' -InputBytes ([System.Text.Encoding]::UTF8.GetBytes('ab')) -LongestEnd
        ($m.Length, $m.LongestEnd) | Should -Be @(1, 2)
    }

    It 'places a window at the input''s own offset' {
        (Select-TrexMatch $ShortFirst -InputObject "$Acute`na b`n" -Tail 1 -LongestEnd).LongestEnd | Should -Be 5
    }

    It 'is read by a -Format template, which asks for it by itself' {
        Select-TrexMatch $ShortFirst -InputObject "$Smile a b" -Format '${longest_end} ${0:longest} ${0:longest:upper}' |
            Should -BeExactly '6 a b A B'
    }

    It 'is written on -Json and -Color as the trex command writes it' {
        (Select-TrexMatch $ShortFirst -InputObject 'a b' -LongestEnd -Json | ConvertFrom-Json)[0].longest_end | Should -Be 3
        Select-TrexMatch $ShortFirst -InputObject 'a b' -LongestEnd -Color -ColorDepth None | Should -BeLike '*longest_end=3*'
    }

    It 'gathers strings piped in, since it reads past the match' {
        ('a b', 'a c' | Select-TrexMatch $ShortFirst -LongestEnd).LongestEnd | Should -Be @(3, 5)
    }

    It 'gives a set''s members each their own' {
        $found = Select-TrexMatch $ShortFirst, '"c"' -InputObject 'c a b' -LongestEnd
        $found.LongestEnd | Should -Be @(1, 5)
    }

    It 'is refused where nothing writes it' {
        { Select-TrexMatch '"a"' -InputObject 'a' -LongestEnd -Count } | Should -Throw '*-LongestEnd writes each match*'
        { Select-TrexMatch '"a"' -InputObject 'a' -LongestEnd -Raw } | Should -Throw '*-LongestEnd writes each match*'
        { Select-TrexMatch '"a"' -InputObject 'a' -LongestEnd -NotMatch } | Should -Throw '*-LongestEnd writes each match*'
        { Select-TrexMatch '"a"' -InputObject 'a' -NotMatch -Format '${longest_end}' } | Should -Throw '*-NotMatch*no longest end*'
    }

    It 'is refused on a followed file, which never ends' {
        $f = Get-ScratchFile 'log.txt' ([System.Text.Encoding]::UTF8.GetBytes("a b`n"))
        { Select-TrexMatch '"a"' -Path $f -Follow -LongestEnd } | Should -Throw '*never ends*'
        { Select-TrexMatch '"a"' -Path $f -Follow -Format '${0:longest}' } | Should -Throw '*never ends*'
    }

    It 'is found by a table''s key by itself' {
        (Group-TrexMatch $ShortFirst -Key '${0:longest}' -InputObject 'a b a c' -SortBy Key).Key | Should -Be @('a', 'a b')
        ("$Smile a b" | Group-TrexMatch $ShortFirst -Key '${longest_end}').Key | Should -BeExactly '6'
    }

    It 'is found by a rewrite by itself' {
        'a b a c' | Edit-TrexText $ShortFirst '<${0:longest}>' | Should -BeExactly '<a b> b <a> c'
    }

    It 'is carried on a finding under -LongestEnd' {
        $lib = New-TrexLibrary -Declaration 'rule r note "m" = "a" | "a" "b"'
        (Invoke-TrexRule -Library $lib -InputObject 'a b').LongestEnd | Should -BeNullOrEmpty
        (Invoke-TrexRule -Library $lib -InputObject 'a b' -LongestEnd).LongestEnd | Should -Be 3
        (Invoke-TrexRule -Library $lib -InputObject 'a b' -LongestEnd -Json | ConvertFrom-Json)[0].longest_end | Should -Be 3
        Invoke-TrexRule -Library $lib -InputObject 'a b' -Format '${longest_end}' | Should -BeExactly '3'
        { Invoke-TrexRule -Library $lib -InputObject 'a b' -LongestEnd -Count } | Should -Throw '*-LongestEnd writes each finding*'
    }
}

Describe 'A file under -Bytes' {
    It 'is read as its own bytes, a mark among them, and -Decode reads it decoded' {
        $f = Get-ScratchFile 'marked.txt' (New-Bytes 0xEF 0xBB 0xBF 0x68 0x69 0x0A)
        (Select-TrexMatch -Bytes 'hi' -Path $f).Start | Should -Be 3
        (Select-TrexMatch -Bytes -Decode 'hi' -Path $f).Start | Should -Be 0
    }

    It 'is read when it holds a NUL byte, with no -Binary' {
        $f = Get-ScratchFile 'a.bin' (New-Bytes 0x61 0x00 0x62 0xFF 0x63 0x0A)
        (Select-TrexMatch -Bytes '\xFF' -Path $f).Start | Should -Be 3
        (Test-TrexMatch -Bytes '\xFF' -Path $f) | Should -BeTrue
    }

    It 'is walked with file archives opened alone' {
        $dir = Join-Path $TestDrive 'walk'
        New-Item -ItemType Directory -Path (Join-Path $dir 'inside') | Out-Null
        Set-Content -LiteralPath (Join-Path $dir 'inside/note.txt') -Value 'needle' -NoNewline
        Compress-Archive -LiteralPath (Join-Path $dir 'inside/note.txt') -DestinationPath (Join-Path $dir 'bundle.zip')
        $paths = (Select-TrexMatch -Bytes 'needle' -Path $dir).Path
        @($paths | Where-Object { $_ -like '*bundle.zip*note.txt' }).Count | Should -Be 1
    }

    It 'places a tail at the file''s byte offset, and a following line at its own' {
        $f = Get-ScratchFile 'tail.txt' ([byte[]](0x6F, 0x6E, 0x65, 0x0A, 0xEF, 0xBB, 0xBF, 0x74, 0x77, 0x6F, 0x0A))
        $m = Select-TrexMatch -Bytes 'two' -Path $f -Tail 1
        ($m.Start, $m.LineNumber) | Should -Be @(7, 2)
    }

    It 'names its stray bytes in -Json as base64 beside the text' {
        $f = Get-ScratchFile 'stray.bin' (New-Bytes 0x61 0xFF 0x62)
        $o = (Select-TrexMatch -Bytes 'a.b' -Path $f -Json | ConvertFrom-Json)[0]
        $o.bytes | Should -BeExactly 'Yf9i'
    }

    It 'writes -Raw and -Format as strings, a stray byte read as U+FFFD' {
        $f = Get-ScratchFile 'stray.bin' (New-Bytes 0x61 0xFF 0x62)
        $shown = 'a' + [char]0xFFFD + 'b'
        Select-TrexMatch -Bytes 'a.b' -Path $f -Raw | Should -BeExactly $shown
        Select-TrexMatch -Bytes 'a.b' -Path $f -Format '${0}|${start}' | Should -BeExactly "$shown|0"
    }

    It 'follows a file as its own bytes' {
        $f = Get-ScratchFile 'log.bin' (New-Bytes 0xEF 0xBB 0xBF 0x61 0xFF 0x62 0x0A)
        $m = Select-TrexMatch -Bytes '\xFF' -Path $f -Follow -MaxCount 1
        ($m.Start, (Get-Hex $m.Bytes)) | Should -Be @(4, 'FF')
    }

    It 'reads strings piped in as lines, at UTF-16 offsets' {
        $found = "a$Smile", 'b' | Select-TrexMatch -Bytes 'b'
        ($found.Start, $found.LineNumber) | Should -Be @(4, 2)
    }
}

Describe 'A rewrite under -Bytes' {
    It 'writes the same bytes around its change' {
        $f = Get-ScratchFile 'a.bin' (New-Bytes 0xEF 0xBB 0xBF 0x61 0x62 0xFF 0x63 0x64 0x0A)
        Edit-TrexText -Bytes '\xFF' '-' -Path $f -Diff | Should -Not -BeNullOrEmpty
        Edit-TrexText -Bytes '\xFF' '-' -Path $f -InPlace
        Get-Hex ([System.IO.File]::ReadAllBytes($f)) | Should -BeExactly 'EF BB BF 61 62 2D 63 64 0A'
    }

    It 'keeps a stray byte it was not asked to change' {
        $f = Get-ScratchFile 'b.bin' (New-Bytes 0xFF 0x61 0xFE 0x0A)
        Edit-TrexText -Bytes 'a' 'bc' -Path $f -InPlace
        Get-Hex ([System.IO.File]::ReadAllBytes($f)) | Should -BeExactly 'FF 62 63 FE 0A'
    }

    It 'takes bytes from a script block, whole or enumerated' {
        $f = Get-ScratchFile 'c.bin' (New-Bytes 0x61 0xFF 0x62 0x0A)
        Edit-TrexText -Bytes '\xFF' -ScriptBlock { $_.Bytes } -Path $f -InPlace
        Get-Hex ([System.IO.File]::ReadAllBytes($f)) | Should -BeExactly '61 FF 62 0A'
        Edit-TrexText -Bytes '\xFF' -ScriptBlock { , [byte[]](0xFE, 0xFD) } -Path $f -InPlace
        Get-Hex ([System.IO.File]::ReadAllBytes($f)) | Should -BeExactly '61 FE FD 62 0A'
        Edit-TrexText -Bytes '\xFE\xFD' -ScriptBlock { $Acute } -Path $f -InPlace
        Get-Hex ([System.IO.File]::ReadAllBytes($f)) | Should -BeExactly '61 C3 A9 62 0A'
    }

    It 'gives a token pattern''s script block its last output, as it does today' {
        'a 1' | Edit-TrexText '\N' -ScriptBlock { 1; 2 } | Should -BeExactly 'a 2'
    }

    It 'writes its text out as a string, a stray byte read as U+FFFD' {
        $f = Get-ScratchFile 'd.bin' (New-Bytes 0xFF 0x61)
        Edit-TrexText -Bytes 'a' 'b' -Path $f | Should -BeExactly ([string][char]0xFFFD + 'b')
        Edit-TrexText -Bytes 'a' 'b' -InputBytes (New-Bytes 0xFF 0x61) | Should -BeExactly ([string][char]0xFFFD + 'b')
    }

    It 'copies matched bytes through a template verbatim into a file' {
        $f = Get-ScratchFile 'e.bin' (New-Bytes 0x78 0xFF 0x79)
        Edit-TrexText -Bytes 'x(?P<b>.)y' '<${b}>' -Path $f -InPlace
        Get-Hex ([System.IO.File]::ReadAllBytes($f)) | Should -BeExactly '3C FF 3E'
    }

    It 'masks in place, keeping the bytes around each mask' {
        $f = Get-ScratchFile 'f.bin' (New-Bytes 0xFF 0x61 0x62 0xFE 0x0A)
        Protect-TrexText -Bytes 'ab' -Path $f -InPlace
        Get-Hex ([System.IO.File]::ReadAllBytes($f)) | Should -BeExactly 'FF 2A 2A FE 0A'
        Protect-TrexText -Bytes 'b' -InputBytes (New-Bytes 0xFF 0x62) | Should -BeExactly ([string][char]0xFFFD + '*')
    }

    It 'confines itself to the part a window names, by bytes' {
        $f = Get-ScratchFile 'g.bin' (New-Bytes 0xFF 0x61 0x0A 0xFE 0x61 0x0A)
        Edit-TrexText -Bytes 'a' 'b' -Path $f -Tail 1 -InPlace
        Get-Hex ([System.IO.File]::ReadAllBytes($f)) | Should -BeExactly 'FF 61 0A FE 62 0A'
    }

    It 'follows a file, writing each line as a string' {
        $f = Get-ScratchFile 'h.bin' (New-Bytes 0xFF 0x61 0x0A 0x62 0x0A)
        Edit-TrexText -Bytes 'a' 'x' -Path $f -Follow -MaxCount 1 -ErrorAction Stop | Select-Object -First 1 |
            Should -BeExactly ([string][char]0xFFFD + 'x')
    }
}

Describe 'A table under -Bytes' {
    It 'keeps keys apart by their bytes, each showing the same Key' {
        $bytes = New-Bytes 0xFF 0xFE 0xFF
        $groups = @(Group-TrexMatch -Bytes '[\x80-\xFF]' -Key '${0}' -InputBytes $bytes -SortBy Key)
        $groups.Count | Should -Be 2
        ($groups.Key | Sort-Object -Unique) | Should -BeExactly ([string][char]0xFFFD)
        Get-Hex $groups[0].Bytes | Should -BeExactly 'FE'
        Get-Hex $groups[1].Bytes | Should -BeExactly 'FF'
        ($groups.Count, $groups[1].Count) | Should -Be @(2, 2)
    }

    It 'leaves a token pattern''s group as it was, with no Bytes to show' {
        $group = 'a a' | Group-TrexMatch '\W' -Key '${0}'
        $group.Bytes | Should -BeNullOrEmpty
        $group.PSObject.Properties.Name | Should -Be @('Key', 'Count')
    }

    It 'reads a file as a raw search reads it' {
        $f = Get-ScratchFile 'marked.bin' (New-Bytes 0xEF 0xBB 0xBF 0x61 0x62 0x00 0x0A)
        (Group-TrexMatch -Bytes 'ab' -Key '${start}' -Path $f).Key | Should -BeExactly '3'
    }

    It 'can write one string twice under -Unique, one for each key''s bytes' {
        @(Group-TrexMatch -Bytes '[\x80-\xFF]' -Key '${0}' -InputBytes (New-Bytes 0xFF 0xFE) -Unique).Count | Should -Be 2
    }
}

Describe 'Records under -Bytes' {
    It 'reads a file as its own bytes, each record''s Bytes holding them' {
        $f = Get-ScratchFile 'a.log' ([System.Text.Encoding]::UTF8.GetBytes("error`nfine`n"))
        $hit = Find-TrexRecord -Bytes 'rror' -Path $f
        ($hit.Text, $hit.LineNumber) | Should -Be @('error', 1)
        Get-Hex $hit.Bytes | Should -BeExactly '65 72 72 6F 72 0A'.Substring(0, 14)
    }

    It 'reads an array, a stray byte kept' {
        $hit = Find-TrexRecord -Bytes 'b' -InputBytes (New-Bytes 0xFF 0x62 0x0A 0x63 0x0A)
        Get-Hex $hit.Bytes | Should -BeExactly 'FF 62'
    }

    It 'leaves a token query''s Bytes $null' {
        (Find-TrexRecord '"a"' -InputObject 'a').Bytes | Should -BeNullOrEmpty
    }

    It 'pages as it does for a token query' {
        @(Find-TrexRecord -Bytes 'a' -InputObject "a`na`na" -First 2).Count | Should -Be 2
    }
}

Describe 'Rules under -Bytes' {
    BeforeAll {
        $script:RuleFile = Join-Path $TestDrive 'r.trex'
        [System.IO.File]::WriteAllText($RuleFile, "rule inside note `"m`" = rror`n")
    }

    It 'reads every rule''s pattern as a raw search' {
        $found = Invoke-TrexRule -Bytes -RuleFile $RuleFile -InputBytes ([System.Text.Encoding]::UTF8.GetBytes('an error'))
        ($found.Text, $found.Start) | Should -Be @('rror', 4)
        Get-Hex $found.Bytes | Should -BeExactly '72 72 6F 72'
    }

    It 'leaves a token rule''s Bytes $null' {
        $lib = New-TrexLibrary -Declaration 'rule r note "m" = "a"'
        (Invoke-TrexRule -Library $lib -InputObject 'a').Bytes | Should -BeNullOrEmpty
    }

    It 'reads a library made with -Bytes as -Bytes reads a file' {
        $lib = New-TrexLibrary -Bytes -Declaration 'rule stray note "a stray byte" = \xFF'
        $f = Get-ScratchFile 'a.bin' (New-Bytes 0xEF 0xBB 0xBF 0x61 0xFF 0x62 0x00 0x0A)
        (Invoke-TrexRule -Library $lib -Path $f).Start | Should -Be 4
    }

    It 'refuses a shape or a kind in a library made with -Bytes' {
        { New-TrexLibrary -Bytes -Declaration 'kind k = "a"' } | Should -Throw '*reads bytes, not tokens*'
    }

    It 'writes a fix into the same bytes' {
        $lib = New-TrexLibrary -Bytes -Declaration 'rule stray note "m" = \xFF', 'fix stray = -'
        $f = Get-ScratchFile 'fix.bin' (New-Bytes 0xEF 0xBB 0xBF 0x61 0xFF 0x62 0x0A)
        Invoke-TrexRule -Library $lib -Path $f -Fix
        Get-Hex ([System.IO.File]::ReadAllBytes($f)) | Should -BeExactly 'EF BB BF 61 2D 62 0A'
    }

    It 'raises over a string where a finding splits a character' {
        $lib = New-TrexLibrary -Bytes -Declaration 'rule half note "half a character" = \xA9'
        { Invoke-TrexRule -Library $lib -InputObject $Acute } | Should -Throw $Split
        (Invoke-TrexRule -Library $lib -InputBytes ([System.Text.Encoding]::UTF8.GetBytes($Acute))).Start | Should -Be 1
        (Invoke-TrexRule -Library $lib -InputObject $Acute -Count).Count | Should -Be 1
    }

    It 'follows a raw rule, a finding leaving once its bytes are final' {
        $f = Get-ScratchFile 'log.bin' (New-Bytes 0xEF 0xBB 0xBF 0x61 0xFF 0x62 0x0A)
        $lib = New-TrexLibrary -Bytes -Declaration 'rule stray note "m" = \xFF'
        $found = @(Invoke-TrexRule -Library $lib -Path $f -Follow -MaxCount 1)
        $found.Count | Should -Be 1
        $found[0].Start | Should -Be 4
    }
}

Describe 'A stream scanner under -Bytes' {
    It 'reads byte[] chunks as they are, at byte offsets' {
        $s = New-TrexStreamScanner -Bytes '\xFF\xFE'
        @($s.Push((New-Bytes 0x61 0xFF))) | Should -BeNullOrEmpty
        $found = @($s.Push((New-Bytes 0xFE 0x62))) + @($s.Finish())
        $found.Count | Should -Be 1
        $found[0].Start | Should -Be 1
        Get-Hex $found[0].Bytes | Should -BeExactly 'FF FE'
    }

    It 'reads strings at UTF-16 offsets' {
        $s = New-TrexStreamScanner -Bytes 'b'
        $found = @($s.Push("${Smile}b")) + @($s.Finish())
        $found[0].Start | Should -Be 2
    }

    It 'takes one kind of chunk' {
        $s = New-TrexStreamScanner -Bytes 'b'
        $s.Push('a') | Out-Null
        { $s.Push((New-Bytes 0x61)) } | Should -Throw '*one kind of chunk*'
    }

    It 'leaves a token scanner''s Bytes $null, and decodes a byte[] as a file is' {
        $s = New-TrexStreamScanner '"hi"'
        $found = @($s.Push((New-Bytes 0xFF 0xFE 0x68 0x00))) + @($s.Push((New-Bytes 0x69 0x00 0x20 0x00))) + @($s.Finish())
        $found.Count | Should -Be 1
        $found[0].Text | Should -BeExactly 'hi'
        $found[0].Bytes | Should -BeNullOrEmpty
    }
}

Describe 'A set under -Bytes' {
    It 'reads each pattern as a raw search' {
        (Select-TrexMatch -Bytes 'rr', 'o' -InputObject 'error').Text | Should -Be @('rr', 'o')
    }

    It 'reads a pattern file''s members as raw searches, and refuses a kind' {
        $members = Join-Path $TestDrive 'set.trex'
        [System.IO.File]::WriteAllText($members, "let inner = rr`n")
        (Select-TrexMatch -Bytes -PatternFile $members -InputObject 'error').Text | Should -BeExactly 'rr'
        [System.IO.File]::WriteAllText($members, "kind k = `"a`"`n")
        { Select-TrexMatch -Bytes -PatternFile $members -InputObject 'a' } | Should -Throw '*reads bytes, not tokens*'
    }

    It 'reads a record pattern as a raw search' {
        $found = Select-TrexMatch -Bytes 'x' -InputObject "ax`nb" -Context record -RecordSpan 'a.'
        $found.Text | Should -BeExactly 'x'
    }

    It 'follows a set of raw searches, each match in the order a whole scan gives' {
        $f = Get-ScratchFile 'log.txt' ([System.Text.Encoding]::UTF8.GetBytes("a b`n"))
        (Select-TrexMatch -Bytes 'b', 'a' -Path $f -Follow -MaxCount 2).Text | Should -Be @('a', 'b')
    }
}

Describe 'A span of bytes in a followed file' {
    It 'reports a match once no later byte can change it' {
        $f = Get-ScratchFile 'span.log' ([System.Text.Encoding]::UTF8.GetBytes("a 1`nb 2`n"))
        (Select-TrexMatch '\{bytes:(?-s)a.*}' -Path $f -Follow -MaxCount 1).Text | Should -BeExactly 'a 1'
    }

    It 'follows a set holding a raw search beside a span' {
        $members = Join-Path $TestDrive 'mixed.trex'
        [System.IO.File]::WriteAllText($members, "let first_part = \W`nlet second_part = \{bytes:\d+}`n")
        $f = Get-ScratchFile 'mixed.log' ([System.Text.Encoding]::UTF8.GetBytes("a 1`nb`n"))
        (Select-TrexMatch -PatternFile $members -Path $f -Follow -MaxCount 2).Text | Should -Be @('a', '1')
    }

    It 'still refuses a span beside a token assertion' {
        $f = Get-ScratchFile 'guarded.log' ([System.Text.Encoding]::UTF8.GetBytes("a 1`n"))
        { Select-TrexMatch '\{bytes:a} ~>2(\N)' -Path $f -Follow } | Should -Throw 'a condition on the text around a match needs the whole input, and a followed file has no end; *'
    }
}
