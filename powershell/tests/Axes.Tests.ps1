BeforeAll {
    . (Join-Path $PSScriptRoot 'Common.ps1')
    Import-TrexModule
}

Describe 'Measure-TrexMagnitude' {
    It 'marks the jumps of more than three orders and the peak' {
        # log10: 0, 6, 0.3, so both steps move more than three orders.
        $r = Measure-TrexMagnitude '1 1000000 2'
        $r.Tokens | Should -Be 3
        $r.Peak.Text | Should -BeExactly '1000000'
        $r.Peak.Offset | Should -Be 2
        $r.Jumps.Text | Should -Be @('1000000', '2')
        $r.Frames.Count | Should -Be 0
    }

    It 'shows a frame inside its report as its text and its offset' {
        $r = Measure-TrexMagnitude '1 1000000 2'
        "$($r.Peak)" | Should -BeExactly '1000000 at 2'
        ($r | Format-List Peak | Out-String) | Should -Match 'Peak : 1000000 at 2'
        "$((Measure-TrexStress '[1, [2]]').Peaks[0])" | Should -Match '^\S+ at \d+, depth \d+$'
    }

    It 'adds every token frame with -Detail' {
        (Measure-TrexMagnitude '1 1000000 2' -Detail).Frames.Text | Should -Be @('1', '1000000', '2')
    }

    It 'reads what the numbers share below their values with -Numbers' {
        # 0.05, 1.00 and 2.35 are all whole multiples of 0.05, the largest
        # value they are.
        $n = (Measure-TrexMagnitude 'price 0.05 then 1.00 and 2.35' -Numbers).Numbers
        $n.Count | Should -Be 3
        $n.Unread | Should -Be 0
        $n.Zeros | Should -Be 0
        $n.Decimals | Should -Be 2
        $n.Finest | Should -Be -2
        $n.Step | Should -BeExactly '0.05'
        $n.Leading | Should -Be @(1, 1, 0, 0, 1, 0, 0, 0, 0)
        $n.LawDistance | Should -BeGreaterThan 0.0985
        $n.LawDistance | Should -BeLessThan 0.0987
        "$n" | Should -BeExactly '3 numbers, step 0.05'
        (Measure-TrexMagnitude '1 2').Numbers | Should -BeNullOrEmpty
        (Measure-TrexMagnitude '1e999999 0.001' -Numbers).Numbers.Step | Should -BeExactly '0.001'
        $held = New-TrexInput ('12 18 30 ' * 1000)
        (Measure-TrexMagnitude -Input $held -Numbers).Numbers.Step | Should -BeExactly '6'
    }

    It 'reads the numbers of a lens with -Lens' {
        # 16-bit samples 0, 0, 8, -16, 24 and 500, whose magnitudes set bits 2
        # to 8 between them.
        $pcm = [byte[]](0, 0, 0, 0, 8, 0, 0xF0, 0xFF, 24, 0, 0xF4, 1)
        $file = Join-Path $TestDrive 'pcm.bin'
        [System.IO.File]::WriteAllBytes($file, $pcm)
        $lens = 'samples{bits=16,channels=1}'
        $r = Measure-TrexMagnitude -Path $file -Numbers -Lens $lens
        $r.Path | Should -BeExactly $file
        $r.Length | Should -Be 12
        $r.NumberTiles | Should -BeNullOrEmpty
        $n = $r.Numbers
        $n.Count | Should -Be 6
        $n.Zeros | Should -Be 2
        $n.Step | Should -BeExactly '4'
        $n.Leading | Should -Be @(1, 1, 0, 0, 1, 0, 0, 1, 0)
        $n.Kinds.sample | Should -Be 6
        $n.Kinds.Count | Should -Be 1
        $n.OrBits | Should -Be 0x1FC
        $n.LowZeroBits | Should -Be 2
        $n.HighBits | Should -Be 9
        $n.Width | Should -Be 16
        # A walk passes over a binary file no lens reads, and the lens reads a
        # file's own bytes, those of a UTF-16 mark among them.
        Measure-TrexMagnitude -Path $file -Numbers | Should -BeNullOrEmpty
        $marked = Join-Path $TestDrive 'marked.bin'
        [System.IO.File]::WriteAllBytes($marked, [byte[]](0xFF, 0xFE, 8, 0, 16, 0))
        (Measure-TrexMagnitude -Path $marked -Numbers -Lens $lens).Numbers.Count | Should -Be 3
        # Each supertoken of the reading gives the numbers of its tile, the
        # tiles end to end.
        $tiles = (Measure-TrexMagnitude -Path $file -Numbers -Lens $lens -Grain Super).NumberTiles
        $tiles[0].Start | Should -Be 0
        ($tiles | Measure-Object Length -Sum).Sum | Should -Be 6
        ($tiles | Measure-Object Count -Sum).Sum | Should -Be 6
        ($tiles | Measure-Object Zeros -Sum).Sum | Should -Be 2
        # A Trex.Input keeps the lens's reading, and reads the same numbers.
        $text = 'abcdefgh'
        $bytes = 'samples{bits=8,channels=1,unsigned}'
        $held = New-TrexInput $text
        1..2 | ForEach-Object { (Measure-TrexMagnitude -Input $held -Numbers -Lens $bytes).Numbers.Count | Should -Be 8 }
        (Measure-TrexMagnitude $text -Numbers -Lens $bytes).Numbers.OrBits | Should -Be 0x6F
        # A text's numbers are of no unit but text.
        $plain = (Measure-TrexMagnitude 'a 8' -Numbers).Numbers
        $plain.Kinds.Count | Should -Be 0
        $plain.OrBits | Should -BeNullOrEmpty
        $plain.Width | Should -BeNullOrEmpty
    }

    It 'refuses a lens it cannot read the numbers through' {
        $text = 'abcdef'
        { Measure-TrexMagnitude $text -Lens standard } | Should -Throw '*-Lens reads the numbers, which -Numbers asks for*'
        { Measure-TrexMagnitude $text -Numbers -Lens 'samples{bits=16' } | Should -Throw '*is not closed*'
        { Measure-TrexMagnitude $text -Numbers -Lens 'bits{width=12}' -Grain Super } |
            Should -Throw '*the bits cut makes no supertokens, so -Grain Super has none to read; -Grain Byte or Token reads it*'
        (Measure-TrexMagnitude $text -Numbers -Lens 'bits{width=12}').Numbers.Kinds.atom | Should -Be 4
        # A file the lens does not read is an error record, and the rest are
        # still read.
        $good = Join-Path $TestDrive 'good.txt'
        $bad = Join-Path $TestDrive 'bad.txt'
        Write-TrexTestFile -Path $good -Text 'MTIgMzQ='
        Write-TrexTestFile -Path $bad -Text '!!!'
        $read = @(Measure-TrexMagnitude -Path $bad, $good -Numbers -Lens 'base64 standard' -ErrorVariable failed -ErrorAction SilentlyContinue)
        $read.Path | Should -BeExactly $good
        $read[0].Numbers.Leading | Should -Be @(1, 0, 1, 0, 0, 0, 0, 0, 0)
        $failed.Count | Should -Be 1
        $failed[0].FullyQualifiedErrorId | Should -Match '^TrexLens'
        $failed[0].Exception.Message | Should -BeLike "${bad}: *"
    }

    It 'lexes with the atoms in force' {
        Unregister-TrexAtom -All
        Register-TrexAtom ticket -Shape '[A-Z]{2,4}-\d{1,4}'
        $r = Measure-TrexMagnitude 'see AB-12' -Detail
        $r.Frames.Text | Should -Be @('see', 'AB-12')
        Unregister-TrexAtom -All
    }

    It 'reads each supertoken over its tile with -Grain Super' {
        # Three supertokens, a line each, one number apiece: log10 of 1, 10^6
        # and 2.
        $text = "1`n1000000`n2"
        $r = Measure-TrexMagnitude $text -Grain Super -Numbers
        $r.Grain | Should -Be 'Super'
        $tiles = '0 1 1 0 1|2 1000000 1 6 1|10 2 1 0.301 1'
        ($r.Supertokens | ForEach-Object { "$($_.Offset) $($_.Text) $($_.Tokens) $([math]::Round($_.Mean, 3)) $($_.Numbers)" }) -join '|' | Should -BeExactly $tiles
        (Measure-TrexMagnitude $text).Supertokens | Should -BeNullOrEmpty
        $held = New-TrexInput $text
        $kept = Measure-TrexMagnitude -Input $held -Grain Super -Numbers
        ($kept.Supertokens | ForEach-Object { "$($_.Offset) $($_.Text) $($_.Tokens) $([math]::Round($_.Mean, 3)) $($_.Numbers)" }) -join '|' | Should -BeExactly $tiles
    }
}

Describe 'Measure-TrexStress' {
    It 'reads the depth, the load and where a nested structure begins to close' {
        $r = Measure-TrexStress '{"a": [1, {"b": [2, 3]}]}'
        $r.MaxDepth | Should -Be 4
        # Open spans at the innermost 3: 12 + 9 + 6 + 3 tokens.
        $r.PeakLoad.Load | Should -Be 30
        $r.Fractures.Offset | Should -Be @(21)
        $r.Fractures[0].Text | Should -BeExactly ']'
        $r.Peaks.Text | Should -Contain '2'
    }

    It 'reads a file named with -Path and names it in the report' {
        $file = Join-Path $TestDrive 'nested.json'
        Write-TrexTestFile -Path $file -Text '[[[1]]]'
        $r = Measure-TrexStress -Path $file
        $r.Path | Should -BeExactly $file
        $r.MaxDepth | Should -Be 3
    }

    It 'reads files piped from Get-ChildItem' {
        Write-TrexTestFile -Path (Join-Path $TestDrive 'a.txt') -Text '(x)'
        Write-TrexTestFile -Path (Join-Path $TestDrive 'b.txt') -Text '((x))'
        $reports = Get-ChildItem $TestDrive -Filter '?.txt' | Measure-TrexStress
        ($reports | Sort-Object Path).MaxDepth | Should -Be @(1, 2)
    }

    It 'reads the nesting the lines'' indentation writes with -Indentation' {
        # Two levels open and one closes, four spaces a level.
        $text = "def f(x):`n    if x:`n        return 1`n`n    return 2`n"
        $i = (Measure-TrexStress $text -Indentation).Indentation
        $i.Lines | Should -Be 5
        $i.Blank | Should -Be 1
        $i.Indented | Should -Be 3
        $i.Step | Should -Be 4
        $i.Widest | Should -Be 8
        $i.Deepest | Should -Be 2
        $i.Rise | Should -Be 8
        $i.Fall | Should -Be 4
        "$i" | Should -BeExactly '5 lines, 3 indented, step 4'
        (Measure-TrexStress $text).Indentation | Should -BeNullOrEmpty
    }

    It 'reads the brackets the lexer left unpaired with -Unpaired' {
        # A document cut short leaves its first brace and its square bracket open.
        $u = (Measure-TrexStress '{"a": [1, 2, {"b": 3}' -Unpaired).Unpaired
        $u.Count | Should -Be 2
        $u.Brackets | Should -Be 4
        "$u" | Should -BeExactly '2 of 4 brackets unpaired'
        $u.Kinds.Kind | Should -Be @('()', '[]', '{}')
        $u.Kinds.UnpairedOpens | Should -Be @(0, 1, 1)
        $u.Kinds.UnmetOpens | Should -Be @(0, 1, 1)
        $u.At.Offset | Should -Be @(0, 6)
        $u.At.Text | Should -Be @('{', '[')
        (Measure-TrexStress 'a (b').Unpaired | Should -BeNullOrEmpty
    }

    It 'keeps both readings in a Trex.Input' {
        $held = New-TrexInput '{"a": [1, 2, {"b": 3}'
        (Measure-TrexStress -Input $held -Unpaired -Indentation).Unpaired.Count | Should -Be 2
        $held.Kept | Should -BeGreaterThan 0
    }

    It 'reads each supertoken over its tile with -Grain Super' {
        # Under the role cut, named since detection reads these lines as prose,
        # the bracket pair splits the first line into red and blue; the closing
        # bracket is in the next tile, and a bracket's depth is the depth
        # outside its pair.
        $text = "red (blue)`nred green`nblue red"
        $r = Measure-TrexStress $text -Grain Super -Layer Role -Unpaired
        $r.Grain | Should -Be 'Super'
        $tiles = '0 red 1 0 0|5 blue 2 1 0.5|11 red green 3 0 0|21 blue red 2 0 0'
        ($r.Supertokens | ForEach-Object { "$($_.Offset) $($_.Text) $($_.Tokens) $($_.MaxDepth) $($_.MeanDepth)" }) -join '|' | Should -BeExactly $tiles
        ($r.Supertokens | Measure-Object -Property Tokens -Sum).Sum | Should -Be $r.Tokens
        $r.Supertokens.Unpaired | Should -Be @(0, 0, 0, 0)
        $r.Supertokens[0].Lines | Should -BeNullOrEmpty
        (Measure-TrexStress $text).Supertokens | Should -BeNullOrEmpty
        $kept = Measure-TrexStress -Input (New-TrexInput $text) -Grain Super -Layer Role
        ($kept.Supertokens | ForEach-Object { "$($_.Offset) $($_.Text) $($_.Tokens) $($_.MaxDepth) $($_.MeanDepth)" }) -join '|' | Should -BeExactly $tiles
    }
}

Describe 'Measure-TrexFlow' {
    It 'reads the trend of the magnitude and where it turns' {
        $r = Measure-TrexFlow '1 10 100 1000 10 1'
        $r.Signal | Should -Be 'Magnitude'
        $r.PeakMomentum.Direction | Should -Be 'Rising'
        $r.Reversals.Count | Should -BeGreaterThan 0
        $r.Reversals[0].Offset | Should -BeGreaterThan 9
    }

    It 'reads the signal -Signal names' {
        (Measure-TrexFlow 'a bb ccc dddd' -Signal Length).Signal | Should -Be 'Length'
    }
}

Describe 'Measure-TrexObservation' {
    It 'contests the border between a uniform run and a mixed one' {
        $text = ('a' * 40) + 'a1 b2 c3 d4 e5 f6 g7 h8 i9 j0 k1 l2 m3'
        $r = Measure-TrexObservation $text
        $r.Contested.Count | Should -BeGreaterThan 0
        $r.Peak.Disagreement | Should -BeGreaterOrEqual 0.2
        $r.Length | Should -Be $text.Length
    }

    It 'adds a frame a byte with -Detail' {
        (Measure-TrexObservation 'abc 123' -Detail).Frames.Count | Should -Be 7
    }

    It 'gives a byte inside a character the character''s offset' {
        (Measure-TrexObservation "$([char]0xE9)a" -Detail).Frames.Offset | Should -Be @(0, 0, 1)
    }
}

Describe 'Measure-TrexEcho' {
    It 'counts what recurs, and the period of a regular recurrence' {
        # alpha at 0, 11 and 23: lags of 11 and 12, a period of 11.5 bytes.
        $r = Measure-TrexEcho 'alpha beta alpha gamma alpha'
        $r.Keyed | Should -Be 5
        $r.Distinct | Should -Be 3
        $r.Echoed | Should -Be 3
        $r.Echoes[0].Key | Should -BeExactly 'alpha'
        $r.Echoes[0].Count | Should -Be 3
        $r.Echoes[0].Offset | Should -Be 0
        $r.Echoes[0].Period | Should -Be 11.5
    }

    It 'reads how far the gaps between occurrences spread' {
        # alpha's lags of 11 and 12 spread 0.043 of their mean: a beat.
        $r = Measure-TrexEcho 'alpha beta alpha gamma alpha'
        [math]::Round($r.Echoes[0].Dispersion, 3) | Should -Be 0.043
        $r.Echoes[0].Recurrence | Should -BeExactly 'beat'
        # With one lag there is no spread to read.
        $once = (Measure-TrexEcho 'alpha beta alpha').Echoes[0]
        $once.Dispersion | Should -BeNullOrEmpty
        $once.Recurrence | Should -BeNullOrEmpty
    }

    It 'points each occurrence at the one before with -Detail' {
        $frames = (Measure-TrexEcho 'alpha beta alpha gamma alpha' -Detail).Frames
        $last = $frames | Where-Object Offset -eq 23
        $last.Nth | Should -Be 3
        $last.Previous | Should -Be 11
        ($frames | Where-Object Offset -eq 0).Previous | Should -BeNullOrEmpty
    }

    It 'reads keys under the group -Group names' {
        $r = Measure-TrexEcho 'Error ERROR error' -Group case
        $r.Distinct | Should -Be 1
        $r.Echoes[0].Count | Should -Be 3
    }

    It 'adds the structures that recur with -Structure' {
        $text = "alpha: one`nbravo: two`ncharlie: three`ndelta: four`n"
        (Measure-TrexEcho $text).Structures.Count | Should -Be 0
        (Measure-TrexEcho $text -Structure).Structures.Count | Should -BeGreaterThan 0
        (Measure-TrexEcho $text -Structure).Structures[0].Dispersion | Should -BeNullOrEmpty
    }

    It 'refuses a group it does not know' {
        { Measure-TrexEcho 'a a' -Group nothing -ErrorAction Stop } | Should -Throw '*names no group*'
    }

    It 'reads each supertoken over its tile with -Grain Super' {
        # Under the role cut, named since detection reads these lines as prose,
        # red and blue are new in the first line, green in the second, and
        # every red and blue recurs; the tiles' counts add up to the input's.
        $text = "red blue`nred green`nblue red"
        $r = Measure-TrexEcho $text -Grain Super -Layer Role
        $r.Grain | Should -Be 'Super'
        ($r.Supertokens | ForEach-Object { "$($_.Offset) $($_.Text) $($_.Tokens) $($_.Novel) $($_.Echoed)" }) -join '|' |
            Should -BeExactly '0 red blue 2 2 2|9 red green 2 1 1|19 blue red 2 0 2'
        ($r.Supertokens | Measure-Object -Property Novel -Sum).Sum | Should -Be $r.Novel
        ($r.Supertokens | Measure-Object -Property Echoed -Sum).Sum | Should -Be $r.Echoed
        # Under a group the keys fold first: Red and red are one key.
        (Measure-TrexEcho "Red blue`nred green" -Grain Super -Layer Role -Group case).Supertokens.Novel | Should -Be @(2, 1)
        (Measure-TrexEcho $text).Supertokens | Should -BeNullOrEmpty
    }
}

Describe 'Measure-TrexSiblings' {
    BeforeAll {
        # Three files that match on their first line, differ in a number on
        # the second and in a word on the third; the third is a byte longer.
        $set = Join-Path $TestDrive 'set'
        $null = New-Item -ItemType Directory -Path $set
        Write-TrexTestFile -Path (Join-Path $set 'a.txt') -Text "start`nalpha 1`nbeta`n"
        Write-TrexTestFile -Path (Join-Path $set 'b.txt') -Text "start`nalpha 2`nbeta`n"
        Write-TrexTestFile -Path (Join-Path $set 'c.txt') -Text "start`nalpha 1`ngamma`n"
    }

    It 'compares a set of files position by position' {
        $s = Measure-TrexSiblings -Path (Join-Path $set '*.txt')
        $s.Siblings | Should -Be 3
        $read = { param($a) @($a.Positions, $a.InTwoOrMore, $a.Matching, $a.Differing, $a.MatchingFromStart, $a.LongestRun) -join ',' }
        & $read $s.Bytes | Should -BeExactly '20,19,13,6,12,12'
        & $read $s.Lines | Should -BeExactly '3,3,1,2,1,1'
        & $read $s.Tokens | Should -BeExactly '4,4,2,2,2,2'
        & $read $s.Kinds | Should -BeExactly '4,4,4,0,4,4'
        $s.Kinds.MatchingShare | Should -Be 1
    }

    It 'reads the files piped in as one set, and refuses a set of one' {
        (Get-ChildItem -LiteralPath $set -Filter '*.txt' | Measure-TrexSiblings).Siblings | Should -Be 3
        { Measure-TrexSiblings -Path (Join-Path $set 'a.txt') -ErrorAction Stop } | Should -Throw '*two files or more*'
    }

    It 'names a binary file in an error and reads the rest of the set' {
        $bin = Join-Path $TestDrive 'd.bin'
        [System.IO.File]::WriteAllBytes($bin, [byte[]](115, 116, 0, 10))
        $s = Measure-TrexSiblings -LiteralPath (Join-Path $set 'a.txt'), (Join-Path $set 'b.txt'), $bin -ErrorVariable failed -ErrorAction SilentlyContinue
        $s.Siblings | Should -Be 2
        "$failed" | Should -BeLike '*d.bin holds a NUL byte and is binary*'
    }

    It 'reads each supertoken of the first file over its tile with -Grain Super' {
        # Two files that differ only in the number of their second line.
        $pair = Join-Path $TestDrive 'pair'
        $null = New-Item -ItemType Directory -Path $pair
        Write-TrexTestFile -Path (Join-Path $pair 'a.txt') -Text "id=1 ok`nid=2 ok`n"
        Write-TrexTestFile -Path (Join-Path $pair 'b.txt') -Text "id=1 ok`nid=3 ok`n"
        $files = (Join-Path $pair 'a.txt'), (Join-Path $pair 'b.txt')
        $s = Measure-TrexSiblings -LiteralPath $files -Grain Super
        "$($s.Grain)" | Should -BeExactly 'Super'
        # A supertoken runs to the line's end, so each line is one.
        ($s.Supertokens | ForEach-Object { "$($_.Offset):$($_.Text)" }) -join '|' | Should -BeExactly '0:id=1 ok|8:id=2 ok'
        ($s.Supertokens | ForEach-Object { "$($_.Tokens.Positions),$($_.Tokens.Matching),$($_.Tokens.Differing)" }) -join ' ' | Should -BeExactly '4,4,0 4,3,1'
        ($s.Supertokens | ForEach-Object { $_.Tokens.Positions } | Measure-Object -Sum).Sum | Should -Be $s.Tokens.Positions
        @((Measure-TrexSiblings -LiteralPath $files).Supertokens).Count | Should -Be 0
    }

    It 'pairs the files by content with -By Content, the tokens over the whole streams with -Exact' {
        # The second file has a comment line the first does not, and a host
        # whose digit differs: by content the lines after the comment still
        # pair, the comment a position of the second file alone.
        $conf = Join-Path $TestDrive 'conf'
        $null = New-Item -ItemType Directory -Path $conf
        Write-TrexTestFile -Path (Join-Path $conf 'one.conf') -Text "start`nport = 8080`nhost = web1`nend`n"
        Write-TrexTestFile -Path (Join-Path $conf 'two.conf') -Text "start`n# a note`nport = 8080`nhost = web2`nend`n"
        $files = (Join-Path $conf 'one.conf'), (Join-Path $conf 'two.conf')
        $read = { param($a) @($a.Positions, $a.InTwoOrMore, $a.Matching, $a.Differing, $a.MatchingFromStart, $a.LongestRun) -join ',' }
        $s = Measure-TrexSiblings -LiteralPath $files -By Content
        $s | Should -BeOfType ([Trex.PairedSiblingsReport])
        ($s.Siblings, $s.Pairing) -join ',' | Should -BeExactly '2,top-down'
        & $read $s.Lines | Should -BeExactly '5,4,3,1,1,1'
        & $read $s.Tokens | Should -BeExactly '11,8,7,1,1,5'
        & $read $s.Supertokens | Should -BeExactly '5,4,3,1,1,1'
        @($s.Tiles).Count | Should -Be 0
        $exact = Measure-TrexSiblings -LiteralPath $files -By Content -Exact
        $exact.Pairing | Should -BeExactly 'exact'
        & $read $exact.Tokens | Should -BeExactly '11,8,7,1,1,5'
        $tiles = (Measure-TrexSiblings -LiteralPath $files -By Content -Grain Super).Tiles
        ($tiles | ForEach-Object { "$($_.Offset):$($_.Text)" }) -join '|' | Should -BeExactly '0:start|6:port = 8080|18:host = web1|30:end'
        ($tiles | ForEach-Object { "$($_.Tokens.Positions),$($_.Tokens.Matching),$($_.Tokens.Differing)" }) -join ' ' | Should -BeExactly '1,1,0 6,3,0 3,2,1 1,1,0'
        ($tiles | ForEach-Object { "$($_.Lines.Positions),$($_.Lines.Matching),$($_.Lines.Differing)" }) -join ' ' | Should -BeExactly '1,1,0 2,1,0 1,0,1 1,1,0'
        # By position the comment moves every line after it.
        $byPosition = Measure-TrexSiblings -LiteralPath $files
        $byPosition | Should -BeOfType ([Trex.SiblingsReport])
        & $read $byPosition.Lines | Should -BeExactly '5,4,1,3,1,1'
        { Measure-TrexSiblings -LiteralPath $files -Exact -ErrorAction Stop } | Should -Throw '*give -By Content*'
    }

    It 'pairs a text layer''s units by content, each file cut alone, and refuses a partition there' {
        # Each file is cut into its sentences alone: two of the first file's
        # three sentences are in the second.
        $fish = Join-Path $TestDrive 'fish'
        $null = New-Item -ItemType Directory -Path $fish
        Write-TrexTestFile -Path (Join-Path $fish 'one.txt') -Text "One fish. Two fish. Red fish.`n"
        Write-TrexTestFile -Path (Join-Path $fish 'two.txt') -Text "One fish. Blue fish. Red fish.`n"
        $files = (Join-Path $fish 'one.txt'), (Join-Path $fish 'two.txt')
        $s = Measure-TrexSiblings -LiteralPath $files -By Content -Grain Super -Layer Sentence
        $s.Layer | Should -BeExactly 'Sentence'
        ($s.Tiles | ForEach-Object { $_.Text }) -join '|' | Should -BeExactly 'One fish.|Two fish.|Red fish.'
        ($s.Supertokens.InTwoOrMore, $s.Supertokens.Matching) -join ',' | Should -BeExactly '2,2'
        { Measure-TrexSiblings -LiteralPath $files -By Content -Grain Super -Partition 0, 9 -ErrorAction Stop } | Should -Throw '*name a text layer*'
    }
}

Describe 'Measure-TrexOrbit' {
    It 'counts with -Fields the records that differ only in the order of their fields' {
        # The second line has the first's two fields the other way round, the
        # third is the first again, and the fourth has one field.
        $text = "a=1, b=2`nb=2, a=1`na=1, b=2`nc=3`n"
        $f = (Measure-TrexOrbit $text -Group identity -Fields).Fields
        @($f.Records, $f.MultiField, $f.DistinctWritten) -join ',' | Should -BeExactly '4,3,3'
        @($f.DistinctInOrder, $f.DistinctAnyOrder, $f.OrderOnly) -join ',' | Should -BeExactly '3,2,1'
        (Measure-TrexOrbit $text).Fields | Should -BeNullOrEmpty
        $held = New-TrexInput $text
        (Measure-TrexOrbit -Input $held -Group identity -Fields).Fields.OrderOnly | Should -Be 1
        $held.Kept | Should -BeGreaterThan 0
    }

    It 'lists each supertoken''s records over its tile with -Fields -Grain Super' {
        # Three records: a semicolon cuts a line into supertokens, so the
        # first and third lines' records are read by their first
        # supertokens, the third's after its indent.
        $text = "a=1; b=2`nc=3`n  d=4; e=5`n"
        $o = Measure-TrexOrbit $text -Group identity -Fields -Grain Super
        "$($o.Grain)" | Should -BeExactly 'Super'
        ($o.Supertokens | ForEach-Object { "$($_.Offset):$($_.Text):$($_.Records)" }) -join ' ' | Should -BeExactly '0:a=1:1 5:b=2:0 9:c=3:1 15:d=4:1 20:e=5:0'
        ($o.Supertokens | Measure-Object -Property Records -Sum).Sum | Should -Be $o.Fields.Records
        { Measure-TrexOrbit $text -Grain Super -ErrorAction Stop } | Should -Throw '*-Fields*'
    }

    It 'folds the forms of one orbit under the group' {
        $r = Measure-TrexOrbit 'Cat cat CAT dog' -Group case
        $r.Tokens | Should -Be 4
        $r.Forms | Should -Be 4
        $r.Orbits | Should -Be 2
        ($r.Classes | Where-Object { $_.Forms.Count -eq 3 }).Forms | Should -Be @('CAT', 'Cat', 'cat')
    }

    It 'lists the tokens in the orbit of -SameAs' {
        (Measure-TrexOrbit 'Cat cat CAT dog' -Group case -SameAs cAt).Matches.Text | Should -Be @('Cat', 'cat', 'CAT')
    }

    It 'folds the case group at the width after the slash' {
        # The long s folds to s by the line "017F; C; 0073" of Unicode's
        # CaseFolding.txt, under simple and full folding, and the sharp s to ss
        # by "00DF; F; 0073 0073", under full folding alone. Lowercase leaves
        # the long s and the sharp s as they are, and writes two capital
        # sigmas as a sigma and a final sigma.
        # Each character past ASCII is written by its code point, since Windows
        # PowerShell reads a script with no byte order mark in the ANSI code page.
        $long = "i$([char]0x17F)"
        $sharp = "stra$([char]0xDF)e"
        $text = "is IS $long STRASSE $sharp"
        $joined = {
            param($group)
            (Measure-TrexOrbit $text -Group $group).Classes | Where-Object { $_.Forms.Count -gt 1 } | ForEach-Object { $_.Forms -join ' ' }
        }
        & $joined 'case/ascii' | Should -Be @('IS is')
        & $joined 'case' | Should -Be @("IS is $long")
        & $joined 'case/full' | Should -Be @("IS is $long", "STRASSE $sharp")
        & $joined 'case/lower' | Should -Be @('IS is')
        $sigmas = "$([char]0x3A3)$([char]0x3A3) $([char]0x3C3)$([char]0x3C3)"
        (Measure-TrexOrbit $sigmas -Group case).Orbits | Should -Be 1
        (Measure-TrexOrbit $sigmas -Group case/lower).Orbits | Should -Be 2
        (Measure-TrexOrbit $text -Group case/full).Group | Should -BeExactly 'case/full'
        { Measure-TrexOrbit 'a' -Group case/simple -ErrorAction Stop } | Should -Throw '*names no group*'
    }

    It 'takes each width of the case group in a pattern, and (?i) and (?ia) in a byte-pattern' {
        $long = "i$([char]0x17F)"
        $sharp = "stra$([char]0xDF)e"
        $text = "is IS $long STRASSE $sharp"
        Select-TrexMatch '(?orbit:case/ascii "is")' -InputObject $text -Raw | Should -Be @('is', 'IS')
        Select-TrexMatch '(?orbit:case "is")' -InputObject $text -Raw | Should -Be @('is', 'IS', $long)
        Select-TrexMatch '(?orbit:case/full "strasse")' -InputObject $text -Raw | Should -Be @('STRASSE', $sharp)
        Select-TrexMatch '\W:w =case/full w' -InputObject "STRASSE $sharp" -Raw | Should -Be @("STRASSE $sharp")
        Select-TrexMatch '`(?i)is`' -InputObject $text -Raw | Should -Be @('is', 'IS', $long)
        Select-TrexMatch '`(?ia)is`' -InputObject $text -Raw | Should -Be @('is', 'IS')
        { Select-TrexMatch '`(?a)is`' -InputObject $text -ErrorAction Stop } | Should -Throw '*the flag a narrows the fold of i to the ASCII letters*'
        { Select-TrexMatch '(?orbit:case/simple "is")' -InputObject $text -ErrorAction Stop } | Should -Throw '*the case rung folds at ascii, full or lower after a slash*'
    }

    It 'reads consonant and vowel shapes by default' {
        $r = Measure-TrexOrbit 'cat dog bat'
        $r.Group | Should -BeExactly 'shape'
        $r.Orbits | Should -Be 1
    }

    It 'covers the input with its runs of one kind with -Detail' {
        $r = Measure-TrexOrbit 'ab 12 cd' -Detail
        ($r.Segments.Text -join '') | Should -BeExactly 'ab 12 cd'
        $r.Frames.Count | Should -Be 3
    }
}

Describe 'Measure-TrexShape' {
    It 'finds the period of a repeated record' {
        $text = (1..40 | ForEach-Object { "alpha $_ beta" }) -join "`n"
        $r = Measure-TrexShape $text
        $r.DominantPeriod | Should -Be 3
        $r.Regions.Count | Should -BeGreaterThan 0
    }

    It 'gives each frame the strength its period repeats at with -Detail' {
        $r = Measure-TrexShape "id=1 ok`nid=2 ok`nid=3 fail`nid=4 ok" -Detail
        $strongest = ($r.Frames | Where-Object Period -gt 0 | Measure-Object PeriodStrength -Maximum).Maximum
        $strongest | Should -Be $r.DominantStrength
        $r.Frames[0].PeriodStrength | Should -Be 0
    }

    It 'lists each supertoken''s shape classes over its tile with -Grain Super' {
        # The classes run as the frames give them, whitespace left out, and
        # the first two records are one shape token for token.
        $r = Measure-TrexShape "id=1 ok`nid=2 ok`nid=3 fail" -Grain Super -Detail
        $r.Grain | Should -Be 'Super'
        $r.Supertokens.Text | Should -Be @('id=1 ok', 'id=2 ok', 'id=3 fail')
        $r.Supertokens.Offset | Should -Be @(0, 8, 16)
        @($r.Supertokens | ForEach-Object { $_.Classes }) | Should -Be @($r.Frames.Class)
        "$($r.Supertokens[0].Classes)" | Should -BeExactly "$($r.Supertokens[1].Classes)"
    }
}

Describe 'Measure-TrexGravity' {
    It 'reads every later unit and no strain or bound at the first' {
        $r = Measure-TrexGravity 'let x = f(a) ; let y = g(b) ; print x' -Detail
        $r.Grain | Should -Be 'Token'
        $r.Units | Should -Be 18
        $r.Frames.Count | Should -Be 18
        $r.Frames[0].Text | Should -BeExactly 'let'
        $r.Frames[0].Strain | Should -BeNullOrEmpty
        $r.Frames[0].Bound | Should -BeNullOrEmpty
        @($r.Frames | Select-Object -Skip 1 | Where-Object { $null -eq $_.Strain }).Count | Should -Be 0
    }

    It 'lists the most strained units and the weakest cuts in order' {
        $r = Measure-TrexGravity 'let x = f(a) ; let y = g(b) ; print x' -Top 3
        $r.Strained.Count | Should -Be 3
        $r.Strained[0].Strain | Should -BeGreaterOrEqual $r.Strained[1].Strain
        $r.Weakest[0].Bound | Should -BeLessOrEqual $r.Weakest[1].Bound
        $r.Strained[0].Offset | Should -Be 4
        $r.Weakest[0].Offset | Should -Be 36
    }

    It 'gives a byte inside a character the character''s offset and refuses atoms at the byte grain' {
        @((Measure-TrexGravity "$([char]0xe9)a" -Grain Byte -Detail).Frames.Offset) | Should -Be @(0, 0, 1)
        { Measure-TrexGravity 'x' -Grain Byte -Library (New-TrexLibrary) -ErrorAction Stop } | Should -Throw '*byte grain reads bytes*'
    }

    It 'types the tokens by their text under -Group' {
        $text = 'alpha beta alpha gamma alpha beta'
        # By kind every word is one type; by its text under identity, three.
        (Measure-TrexGravity $text).Types | Should -Be 1
        $r = Measure-TrexGravity $text -Group identity
        $r.Units | Should -Be 6
        $r.Types | Should -Be 3
        (Measure-TrexGravity 'Alpha alpha ALPHA beta' -Group case).Types | Should -Be 2
        { Measure-TrexGravity $text -Grain Byte -Group identity -ErrorAction Stop } | Should -Throw '*which the Token grain reads*'
        { Measure-TrexGravity $text -Group nope -ErrorAction Stop } | Should -Throw '*names no group*'
    }
}

Describe 'Measure-TrexContext' {
    BeforeAll {
        $script:Latency = 'latency = 100 ; latency = 120 ; size = 5000000 ; latency = 90 ; latency = 12000 ;'
    }

    It 'reads the record period and the supertokens' {
        $r = Measure-TrexContext $script:Latency
        $r.Fold | Should -Be 'Window'
        $r.Tokens | Should -Be 20
        $r.Units | Should -Be 5
        $r.Period | Should -Be 4
        @($r.LivePeriods) | Should -Be @(4, 8)
        $r.Frames.Count | Should -Be 0
        # Read without the folds, the alignment is the one read with them.
        $d = Measure-TrexContext $script:Latency -Detail
        $r.Alignment.Regime | Should -Be $d.Alignment.Regime
        $r.Alignment.Shape | Should -Be $d.Alignment.Shape
        $r.Alignment.Seam | Should -Be $d.Alignment.Seam
    }

    It 'holds the values a key predicate compares with in the Key fold' {
        $r = Measure-TrexContext $script:Latency -Fold Key -Detail
        $last = @($r.Frames | Where-Object Text -eq 'latency')[-1]
        $last.Offset | Should -Be 64
        $last.Over | Should -Be 3
        [math]::Round($last.Magnitude.Mean, 2) | Should -Be 2.01
        $r.Frames[0].Over | Should -Be 0
        $r.Frames[0].Magnitude | Should -BeNullOrEmpty
        @($r.Agreement.Role | Select-Object -Unique) | Should -Be @('assign')
    }

    It 'refuses a window that folds nothing' {
        { Measure-TrexContext 'x' -TokenWindow 0 -ErrorAction Stop } | Should -Throw '*at least one unit*'
    }
}

Describe 'Measure-TrexRelation' {
    It 'writes the alpha-equivalence form with -Canonical' {
        $r = Measure-TrexRelation '[ x ( x ) ]' -Canonical
        $r.Canonical | Should -BeExactly '[ # ( ^0 ) ]'
        $r.MaxDepth | Should -Be 2
        $r.BoundaryClosed | Should -BeTrue
    }

    It 'reads an unbalanced bracket as an open boundary' {
        (Measure-TrexRelation '( x').BoundaryClosed | Should -BeFalse
    }

    It 'adds the edges with -Detail' {
        $r = Measure-TrexRelation 'f(a, b)' -Detail
        ($r.Edges | Where-Object Kind -eq 'Encloses').Count | Should -Be $r.Encloses
        ($r.Edges | Where-Object Kind -eq 'Adjacent').Count | Should -Be $r.Adjacencies
    }

    It 'reads the numbers that name a length elsewhere with -References' {
        # Two netstrings, each length ending where the next record's digits
        # start.
        $n = (Measure-TrexRelation '5:hello,5:world,' -References).References
        $n.Numbers | Should -Be 2
        $n.Lengths | Should -Be 2
        $n.Links | Should -Be 1
        $n.Longest | Should -Be 2
        $n.LengthsByChance | Should -Be 1.125
        $n.OffsetsMade | Should -Be 2
        $n.Offsets | Should -Be 0
        $n.Chains.Count | Should -Be 1
        "$($n.Chains[0])" | Should -BeExactly '2 records at 0'
        "$n" | Should -BeExactly '2 numbers, 2 lengths matched, 1 links'
        (Measure-TrexRelation '5:hello,5:world,').References | Should -BeNullOrEmpty
        # A Trex.Input keeps the references it reads, and reads them alike.
        $held = New-TrexInput '5:hello,5:world,'
        "$((Measure-TrexRelation -Input $held -References).References)" | Should -BeExactly "$n"
        $held.Kept | Should -BeGreaterThan 0
    }

    It 'reads each supertoken''s references over its tile with -Grain Super' {
        # Two netstrings, a line each; the tiles' references add up to the
        # input's.
        $text = "5:hello,`n5:world,"
        $r = Measure-TrexRelation $text -Grain Super -References
        $r.Grain | Should -Be 'Super'
        $r.Supertokens.Text | Should -Be @('5:hello,', '5:world,')
        $r.Supertokens.Numbers | Should -Be @(1, 1)
        foreach ($name in 'Numbers', 'Lengths', 'Offsets', 'Counts', 'Links') {
            ($r.Supertokens | Measure-Object -Property $name -Sum).Sum | Should -Be $r.References.$name -Because $name
        }
        { Measure-TrexRelation $text -Grain Super -ErrorAction Stop } | Should -Throw '*add -References*'
    }
}

Describe 'Measure-TrexSpectral' {
    It 'reads prose as prose and orders its entropy readings' {
        $text = 'the quick brown fox jumps over the lazy dog ' * 20
        $r = Measure-TrexSpectral $text
        $r.Timeline.Texture | Should -Contain 'Prose'
        $r.EntropyMinimum | Should -BeLessOrEqual $r.EntropyMean
        $r.EntropyMean | Should -BeLessOrEqual $r.EntropyMaximum
        ($r.Timeline | Measure-Object Length -Sum).Sum | Should -Be $text.Length
    }

    It 'classifies regions with -Classify' {
        $r = Measure-TrexSpectral ('the quick brown fox jumps over the lazy dog ' * 20) -Classify
        $r.Regions.Count | Should -BeGreaterThan 0
        $r.Regions[0].Kind | Should -BeOfType ([Trex.RegionKind])
    }

    It 'gives a frame whose last byte is inside a character the character''s offset' {
        # Twelve three-byte characters: the frames end on bytes 15, 31 and 35.
        (Measure-TrexSpectral ([string][char]0x6211 * 12) -Detail).Frames.Offset | Should -Be @(5, 10, 11)
    }

    It 'reads each supertoken over its tile with -Grain Super' {
        # The role cut's lines, named since detection reads them as prose.
        $text = "red blue`nred green`nblue red"
        $r = Measure-TrexSpectral $text -Grain Super -Layer Role
        $r.Grain | Should -Be 'Super'
        ($r.Supertokens | ForEach-Object { "$($_.Offset) $($_.Text) $($_.Tokens)" }) -join '|' | Should -BeExactly '0 red blue 2|9 red green 2|19 blue red 2'
        $r.Supertokens.MeanEntropy | ForEach-Object { $_ | Should -BeGreaterOrEqual 0; $_ | Should -BeLessOrEqual 1 }
        $kept = Measure-TrexSpectral -Input (New-TrexInput $text) -Grain Super -Layer Role
        "$($kept.Supertokens.MeanEntropy)" | Should -BeExactly "$($r.Supertokens.MeanEntropy)"
        (Measure-TrexSpectral $text).Supertokens | Should -BeNullOrEmpty
    }
}

Describe 'Measure-TrexSeam' {
    It 'divides a spaceless text into segments that cover it' {
        $text = 'thequickbrownfoxjumpsoverthelazydog'
        $r = Measure-TrexSeam $text -English
        $r.Segments.Count | Should -BeGreaterThan 1
        ($r.Segments.Text -join '') | Should -BeExactly $text
    }

    It 'adds a frame a byte with -Detail' {
        (Measure-TrexSeam 'abc def' -Detail).Frames.Count | Should -Be 7
        $frames = (Measure-TrexSeam "$([char]0xE9)a" -Detail).Frames
        $frames.Offset | Should -Be @(0, 0, 1)
        $frames.Text | Should -Be @([string][char]0xE9, '', 'a')
    }

    It 'refuses an order of 0' {
        { Measure-TrexSeam 'abc' -Order 0 -ErrorAction Stop } | Should -Throw '*1 or more*'
    }

    It 'reads each supertoken over its tile with -Grain Super' {
        # The role cut's lines, named since detection reads them as prose.
        $text = "red blue`nred green`nblue red"
        $r = Measure-TrexSeam $text -Grain Super -Layer Role
        $r.Grain | Should -Be 'Super'
        ($r.Supertokens | ForEach-Object { "$($_.Offset) $($_.Text) $($_.Tokens)" }) -join '|' | Should -BeExactly '0 red blue 2|9 red green 2|19 blue red 2'
        $r.Supertokens | ForEach-Object { $_.Cuts | Should -BeLessOrEqual $_.Tokens; $_.Strongest | Should -Not -BeNullOrEmpty }
        $kept = Measure-TrexSeam -Input (New-TrexInput $text) -Grain Super -Layer Role
        "$($kept.Supertokens.Cuts) $($kept.Supertokens.Forward)" | Should -BeExactly "$($r.Supertokens.Cuts) $($r.Supertokens.Forward)"
        (Measure-TrexSeam $text).Supertokens | Should -BeNullOrEmpty
    }

    It 'reads the lean over the bytes and over the tokens with -Lean' {
        $lean = (Measure-TrexSeam 'alpha beta alpha gamma alpha' -Lean).Lean
        $lean.Bytes.Units | Should -Be 28
        ($lean.Bytes.Ahead + $lean.Bytes.Behind + $lean.Bytes.Even) | Should -Be 28
        $lean.Tokens.Units | Should -Be 5
        $lean.Tokens.Turns | Should -BeLessOrEqual 4
        # One word has no step to turn on.
        (Measure-TrexSeam 'thequickbrownfox' -Lean).Lean.Tokens.Persistence | Should -BeNullOrEmpty
        (Measure-TrexSeam -Input (New-TrexInput 'alpha beta alpha gamma alpha') -Lean).Lean.Tokens.Units | Should -Be 5
        # The lean is read only where it is asked for.
        (Measure-TrexSeam 'alpha beta alpha gamma alpha').Lean | Should -BeNullOrEmpty
    }
}

Describe 'Measure-TrexMemory' {
    It 'reads how far bytes and tokens depend on the ones before them' {
        # Four values that each name the next: a byte tells two bits of the next.
        $m = Measure-TrexMemory ('abcd' * 500)
        $m.Bytes.Units | Should -Be 2000
        $m.Tokens.Units | Should -Be 1
        $m.Bytes.Information[0].Distance | Should -Be 1
        [math]::Abs($m.Bytes.Information[0].Bits - 2.0) | Should -BeLessThan 0.01
        ($m.Bytes.Information | ForEach-Object Distance) -join ',' | Should -BeExactly '1,2,4,8,16,32,64,128,256'
        $m.Bytes.Remembers | Should -Be 256
        $m.Bytes.Hurst | Should -Not -BeNullOrEmpty
        $m.Tokens.Hurst | Should -BeNullOrEmpty
    }

    It 'reads no distance and no exponent of a short text' {
        $short = Measure-TrexMemory 'ab'
        $short.Bytes.Information | Should -BeNullOrEmpty
        $short.Bytes.Remembers | Should -BeNullOrEmpty
        $short.Bytes.Hurst | Should -BeNullOrEmpty
    }

    It 'keeps the reading a Trex.Input reads' {
        $held = New-TrexInput ('abcd' * 500)
        (Measure-TrexMemory -Input $held).Bytes.Remembers | Should -Be 256
        $held.Kept | Should -BeGreaterThan 0
    }

    It 'reads each supertoken over its tile with -Grain Super' {
        # The role cut's three supertokens, a line each, named with -Layer Role,
        # since detection reads these lines as prose and their one sentence
        # would be the unit: each tile runs back to the end of the one before,
        # the first from the input's start and the last to its end.
        $text = "abcdabcd`nefghefgh`nabcdabcd"
        $whole = Measure-TrexMemory $text
        $m = Measure-TrexMemory $text -Grain Super -Layer Role
        $m.Grain | Should -Be 'Super'
        $m.Layer | Should -Be 'Role'
        $whole.Grain | Should -Be 'Byte'
        $whole.Layer | Should -BeNullOrEmpty
        $whole.Supertokens | Should -BeNullOrEmpty
        # The whole input reads the same at every grain.
        ($m.Bytes.Information | ForEach-Object Bits) -join ',' | Should -BeExactly (($whole.Bytes.Information | ForEach-Object Bits) -join ',')
        # With -Layer Role, memory reads the units redundancy reads.
        $shown = ((Measure-TrexRedundancy $text -Grain Super -Layer Role).Supertokens | ForEach-Object { "$($_.Offset) $($_.Text)" }) -join '|'
        ($m.Supertokens | ForEach-Object { "$($_.Offset) $($_.Text)" }) -join '|' | Should -BeExactly $shown
        # Each byte and each significant token is read by one tile, and a
        # tile's pairs are those of its own bytes.
        ($m.Supertokens | ForEach-Object { $_.Bytes.Units } | Measure-Object -Sum).Sum | Should -Be $whole.Bytes.Units
        ($m.Supertokens | ForEach-Object { $_.Tokens.Units } | Measure-Object -Sum).Sum | Should -Be $whole.Tokens.Units
        $first = $m.Supertokens[0]
        $alone = (Measure-TrexMemory $text.Substring(0, $first.Offset + $first.Text.Length)).Bytes
        ($first.Bytes.Information | ForEach-Object { "$($_.Distance) $($_.Bits)" }) -join '|' | Should -BeExactly (($alone.Information | ForEach-Object { "$($_.Distance) $($_.Bits)" }) -join '|')
        $first.Bytes.Chance | Should -Be $alone.Chance
        # A Trex.Input reads the same supertokens.
        $kept = Measure-TrexMemory -Input (New-TrexInput $text) -Grain Super -Layer Role
        $each = { "$($_.Offset) $($_.Bytes.Units) $($_.Bytes.Chance) $($_.Bytes.Hurst) $($_.Tokens.Units) $($_.Tokens.Chance)" }
        ($kept.Supertokens | ForEach-Object $each) -join '|' | Should -BeExactly (($m.Supertokens | ForEach-Object $each) -join '|')
        # A layer named reads its own units, here the text's three lines; a
        # Trex.Input joins each line's reading from its kept chunks, to the
        # same reading.
        $lines = Measure-TrexMemory $text -Grain Super -Layer Line
        $lines.Layer | Should -Be 'Line'
        ($lines.Supertokens | ForEach-Object Offset) -join ',' | Should -Be '0,9,18'
        $keptLines = Measure-TrexMemory -Input (New-TrexInput $text) -Grain Super -Layer Line
        ($keptLines.Supertokens | ForEach-Object $each) -join '|' | Should -BeExactly (($lines.Supertokens | ForEach-Object $each) -join '|')
        { Measure-TrexMemory $text -Layer Line -ErrorAction Stop } | Should -Throw '*read the Super grain*'
    }
}

Describe 'Measure-TrexRedundancy' {
    It 'reads the greedy parse over each byte''s longest earlier copy' {
        # One copy of six bytes, from the start.
        $r = Measure-TrexRedundancy 'abcabcabc' -Detail
        $r.Bytes | Should -Be 9
        $r.Copied | Should -Be 6
        $r.Phrases | Should -Be 4
        $r.Copies | Should -Be 1
        $r.DistanceBits | Should -Be 2
        $r.Longest | Should -Be 6
        "$r" | Should -BeExactly '6 of 9 bytes copied'
        $r.Repeats.Count | Should -Be 1
        "$($r.Repeats[0])" | Should -BeExactly '6 at 3 from 0'
        (Measure-TrexRedundancy 'abcabcabc').Repeats | Should -BeNullOrEmpty
    }

    It 'places a copy in UTF-16 code units' {
        $e = "$([char]0xE9)abc$([char]0xE9)abc"
        "$((Measure-TrexRedundancy $e -Detail).Repeats[0])" | Should -BeExactly '4 at 4 from 0'
    }

    It 'keeps the copies a Trex.Input reads' {
        $held = New-TrexInput 'abcabcabc'
        (Measure-TrexRedundancy -Input $held).Copied | Should -Be 6
        $held.Kept | Should -BeGreaterThan 0
    }

    It 'reads with -Surprisal what the bytes cost in bits' {
        # Two bytes, each the only byte after its context, each left out of its
        # own count: -log2(0.5 / 128) = 8 bits apiece.
        $r = Measure-TrexRedundancy 'xy' -Surprisal
        $r.SurprisalBits | Should -Be 16
        $r.SurprisalBitsAByte | Should -Be 8
        (Measure-TrexRedundancy 'xy').SurprisalBits | Should -BeNullOrEmpty
        $held = New-TrexInput 'abcabcabc'
        (Measure-TrexRedundancy -Input $held -Surprisal).SurprisalBits | Should -Be (Measure-TrexRedundancy 'abcabcabc' -Surprisal).SurprisalBits
    }

    It 'reads each supertoken over its tile with -Grain Super' {
        # The role cut's three supertokens, a line each, named since detection
        # reads these lines as prose; each tile runs back to the end of the one
        # before: 0..3, 3..7 and 7..11. The copy at byte 4 runs to the end and
        # starts in the second tile.
        $text = "abc`nabc`nabc"
        $r = Measure-TrexRedundancy $text -Grain Super -Layer Role
        $r.Grain | Should -Be 'Super'
        $tiles = '0 abc 3 0 0 3|4 abc 4 3 1 2|8 abc 4 4 0 0'
        ($r.Supertokens | ForEach-Object { "$($_.Offset) $($_.Text) $($_.Bytes) $($_.Copied) $($_.Copies) $($_.Phrases)" }) -join '|' | Should -BeExactly $tiles
        ($r.Supertokens | Measure-Object -Property Copied -Sum).Sum | Should -Be $r.Copied
        (Measure-TrexRedundancy $text).Supertokens | Should -BeNullOrEmpty
        $held = New-TrexInput $text
        $kept = Measure-TrexRedundancy -Input $held -Grain Super -Layer Role
        ($kept.Supertokens | ForEach-Object { "$($_.Offset) $($_.Text) $($_.Bytes) $($_.Copied) $($_.Copies) $($_.Phrases)" }) -join '|' | Should -BeExactly $tiles
    }
}

Describe 'Measure-TrexClock' {
    BeforeAll {
        # Six timestamps in UTC: forward a second, to the same time, forward
        # three, back two, forward three. The a-umlaut is two bytes and one
        # code unit.
        $clockText = (@(
                "2026-11-22T10:00:00Z st$([char]0xE4)rt", '2026-11-22T10:00:01Z a', '2026-11-22T10:00:01Z b',
                '2026-11-22T10:00:04Z c', '2026-11-22T10:00:02Z d', '2026-11-22T10:00:05Z e'
            ) -join "`n") + "`n"
    }

    It 'counts how the timestamps of the lines move' {
        $c = Measure-TrexClock $clockText
        @($c.Length, $c.Stamps, $c.Undated) -join ',' | Should -BeExactly '142,6,0'
        $w = $c.Whole
        @($w.Start, $w.End, $w.Forward, $w.SameTime, $w.Back) -join ',' | Should -BeExactly '0,142,3,1,1'
        [math]::Abs($w.MeanGapMs - 7000 / 3) | Should -BeLessThan 1e-6
        [math]::Abs($w.GapVariation - [math]::Sqrt(8 / 49)) | Should -BeLessThan 1e-9
        @($w.LongestGapMs, $w.LongestGapLine, $w.LargestBackMs, $w.LargestBackLine) -join ',' | Should -BeExactly '3000,4,2000,5'
        $w.SpanSeconds | Should -Be 5
        $w.PerSecond | Should -Be 1.2
        $c.Spans | Should -BeNullOrEmpty
    }

    It 'reads each supertoken over its tile with -Grain Super' {
        # Each line is a supertoken whose tile holds the one line that starts
        # in it; the offsets count code units, and the tiles' timestamps add up
        # to the input's.
        $r = Measure-TrexClock $clockText -Grain Super
        $r.Grain | Should -Be 'Super'
        ($r.Supertokens | ForEach-Object { '{0}:{1}/{2}/{3}/{4}' -f $_.Offset, $_.Stamps, $_.Forward, $_.SameTime, $_.Back }) -join ' ' |
            Should -BeExactly '0:1/0/0/0 27:1/0/0/0 50:1/0/0/0 73:1/0/0/0 96:1/0/0/0 119:1/0/0/0'
        $r.Supertokens[0].Text | Should -BeExactly "2026-11-22T10:00:00Z st$([char]0xE4)rt"
        ($r.Supertokens | Measure-Object -Property Stamps -Sum).Sum | Should -Be $r.Stamps
        $kept = Measure-TrexClock -Input (New-TrexInput $clockText) -Grain Super
        "$($kept.Supertokens.Offset)" | Should -BeExactly "$($r.Supertokens.Offset)"
        (Measure-TrexClock $clockText).Supertokens | Should -BeNullOrEmpty
    }

    It 'counts each of -Spans equal spans of the bytes, its bounds in code units' {
        $halves = (Measure-TrexClock $clockText -Spans 2).Spans
        $read = $halves | ForEach-Object { '{0}-{1}:{2}/{3}/{4}/{5}' -f $_.Start, $_.End, $_.Stamps, $_.Forward, $_.SameTime, $_.Back }
        $read -join ' ' | Should -BeExactly '0-70:3/1/1/0 70-142:3/1/0/1'
        $halves[0].LargestBackMs | Should -BeNullOrEmpty
        $halves[1].LongestGapLine | Should -Be 6
        $halves[1].LargestBackLine | Should -Be 5
    }

    It 'keeps the reading a Trex.Input reads, and counts nothing in a text with no timestamp' {
        $held = New-TrexInput $clockText
        (Measure-TrexClock -Input $held).Whole.Back | Should -Be 1
        $held.Kept | Should -BeGreaterThan 0
        $none = (Measure-TrexClock "no stamp here`n").Whole
        $none.Stamps | Should -Be 0
        $none.MeanGapMs | Should -BeNullOrEmpty
        $none.SpanSeconds | Should -BeNullOrEmpty
    }
}

Describe 'The layer the Super grain reads' {
    BeforeAll {
        # Three sentences in two paragraphs.
        $layered = "One is here. Two is there.`n`nThree is apart.`n"
        $sentences = 'One is here.|Two is there.|Three is apart.'
    }

    It 'reads the layer detection reads the input at where no -Layer is named, and names no layer at another grain' {
        $r = Measure-TrexMagnitude $layered -Grain Super
        $r.Layer | Should -BeExactly 'Sentence'
        $r.Supertokens.Text -join '|' | Should -BeExactly $sentences
        $log = -join (1..20 | ForEach-Object { "2026-12-10 08:{0:D2}:01 INFO server listening on port 80{0:D2}`n2026-12-10 08:{0:D2}:30 WARN request from 10.0.0.{0:D2} took 1{0:D2} ms`n" -f $_ })
        (Measure-TrexMagnitude $log -Grain Super).Layer | Should -BeExactly 'Line'
        (Measure-TrexMagnitude "fn add(a: i32, b: i32) -> i32 {`n    a + b`n}`n" -Grain Super).Layer | Should -BeExactly 'Role'
        (Measure-TrexMagnitude $layered -Grain Super -Layer Role).Layer | Should -BeExactly 'Role'
        (Measure-TrexMagnitude $layered).Layer | Should -BeExactly ''
    }

    It 'reads the units of the layer -Layer names on every axis' {
        $readings = @(
            { param($l) Measure-TrexMagnitude $layered -Grain Super -Layer $l }
            { param($l) Measure-TrexStress $layered -Grain Super -Layer $l }
            { param($l) Measure-TrexClock $layered -Grain Super -Layer $l }
            { param($l) Measure-TrexSpectral $layered -Grain Super -Layer $l }
            { param($l) Measure-TrexSeam $layered -Grain Super -Layer $l }
            { param($l) Measure-TrexRedundancy $layered -Grain Super -Layer $l }
            { param($l) Measure-TrexEcho $layered -Grain Super -Layer $l }
            { param($l) Measure-TrexShape $layered -Grain Super -Layer $l }
            { param($l) Measure-TrexRelation $layered -Grain Super -References -Layer $l }
            { param($l) Measure-TrexOrbit $layered -Grain Super -Fields -Layer $l }
        )
        foreach ($reading in $readings) {
            $r = & $reading Sentence
            $r.Layer | Should -BeExactly 'Sentence'
            $r.Supertokens.Text -join '|' | Should -BeExactly $sentences
            (& $reading Paragraph).Supertokens.Count | Should -Be 2
        }
        foreach ($r in @(
                (Measure-TrexFlow $layered -Grain Super -Layer Sentence)
                (Measure-TrexObservation $layered -Grain Super -Layer Sentence)
                (Measure-TrexGravity $layered -Grain Super -Layer Sentence)
            )) {
            $r.Layer | Should -BeExactly 'Sentence'
            $r.Units | Should -Be 3
        }
        $c = Measure-TrexContext $layered -Fold Unit -Layer Sentence -Detail
        $c.Layer | Should -BeExactly 'Sentence'
        $c.Units | Should -Be 3
        $c.Agreement.Text -join '|' | Should -BeExactly $sentences
        (Measure-TrexContext $layered).Layer | Should -BeExactly 'Sentence'
    }

    It 'reads a text layer through a Trex.Input as from its text, on every reading' {
        $held = New-TrexInput $layered
        foreach ($pass in 1, 2) {
            (Measure-TrexStress -Input $held -Grain Super -Layer Sentence).Supertokens.Text -join '|' | Should -BeExactly $sentences
            (Measure-TrexSpectral -Input $held -Grain Super -Layer Sentence).Supertokens.Text -join '|' | Should -BeExactly $sentences
            (Measure-TrexSeam -Input $held -Grain Super -Layer Sentence).Supertokens.Text -join '|' | Should -BeExactly $sentences
            (Measure-TrexRedundancy -Input $held -Grain Super -Layer Sentence -Surprisal).Supertokens.Count | Should -Be 3
            foreach ($measure in 'Measure-TrexMagnitude', 'Measure-TrexStress', 'Measure-TrexSpectral', 'Measure-TrexSeam', 'Measure-TrexClock') {
                $kept = & $measure -Input $held -Grain Super -Layer Sentence
                $plain = & $measure $layered -Grain Super -Layer Sentence
                ($kept.Supertokens | ConvertTo-Json -Compress) | Should -BeExactly ($plain.Supertokens | ConvertTo-Json -Compress) -Because $measure
            }
        }
    }

    It 'ends a sentence and a clause by the rules named' {
        (Measure-TrexMagnitude 'Is it? yes it is.' -Grain Super -Layer Sentence).Supertokens.Count | Should -Be 1
        (Measure-TrexMagnitude 'Is it? yes it is.' -Grain Super -Layer Sentence -SentenceMarks Marks).Supertokens.Text -join '|' | Should -BeExactly 'Is it?|yes it is.'
        (Measure-TrexMagnitude 'P. Smith is here. He left.' -Grain Super -Layer Sentence -SentenceMarks NotAbbreviated).Supertokens.Text -join '|' | Should -BeExactly 'P. Smith is here.|He left.'
        (Measure-TrexMagnitude "first line`nSecond line" -Grain Super -Layer Sentence).Supertokens.Count | Should -Be 2
        (Measure-TrexMagnitude "first line`nSecond line" -Grain Super -Layer Sentence -LineEnds Never).Supertokens.Count | Should -Be 1
        (Measure-TrexMagnitude 'red, green; blue' -Grain Super -Layer Clause).Supertokens.Text -join '|' | Should -BeExactly 'red,|green;|blue'
        (Measure-TrexMagnitude 'red, green; blue' -Grain Super -Layer Clause -ClauseMarks Strong).Supertokens.Text -join '|' | Should -BeExactly 'red, green;|blue'
    }

    It 'reads the records of the cut detection reads the input through with -Layer Record' {
        $r = Measure-TrexStress "name,age`nann,31`nbob,42`n" -Grain Super -Layer Record
        $r.Layer | Should -BeExactly 'Record'
        ($r.Supertokens | ForEach-Object { "$($_.Offset) $($_.Text)" }) -join '|' | Should -BeExactly '9 ann,31|16 bob,42'
        { Measure-TrexStress "a,b`n1,2`n" -Grain Super -Layer Record -SentenceMarks Marks -ErrorAction Stop } | Should -Throw '*the record layer reads none*'
    }

    It 'reads the caller''s own units from -Partition, in UTF-16 code units' {
        # The e with its accent is one code unit and two bytes. It is written by
        # its code point, so Windows PowerShell, which reads a file with no byte
        # order mark in the system code page, sees the same text as pwsh.
        $e = [string][char]0xE9
        $r = Measure-TrexMagnitude "$e b c d" -Grain Super -Partition 0, 3, 4, 7
        $r.Layer | Should -BeExactly 'Partition'
        ($r.Supertokens | ForEach-Object { "$($_.Offset) $($_.Text)" }) -join '|' | Should -BeExactly "0 $e b|4 c d"
        (Measure-TrexMagnitude "$e b c d" -Grain Super -Layer Partition -Partition 0, 3, 4, 7).Supertokens.Count | Should -Be 2
    }

    It 'refuses a layer at another grain, a rule a layer reads none by, and a partition out of order' {
        { Measure-TrexMagnitude $layered -Layer Sentence -ErrorAction Stop } | Should -Throw '*give -Grain Super*'
        { Measure-TrexMagnitude $layered -Grain Super -Layer Line -SentenceMarks Marks -ErrorAction Stop } | Should -Throw '*the line layer reads none*'
        { Measure-TrexMagnitude $layered -Grain Super -Layer Sentence -ClauseMarks Strong -ErrorAction Stop } | Should -Throw '*the sentence layer reads none*'
        { Measure-TrexMagnitude $layered -Grain Super -Layer Partition -ErrorAction Stop } | Should -Throw '*give them as a partition*'
        { Measure-TrexMagnitude $layered -Grain Super -Layer Sentence -Partition 0, 3 -ErrorAction Stop } | Should -Throw '*give -Layer Partition or no -Layer*'
        { Measure-TrexMagnitude $layered -Grain Super -Partition 0, 3, 4 -ErrorAction Stop } | Should -Throw '*each unit''s start and end in turn*'
        { Measure-TrexMagnitude $layered -Grain Super -Partition 0, 5, 3, 8 -ErrorAction Stop } | Should -Throw '*before the one before it ends*'
        { Measure-TrexMagnitude $layered -Grain Super -Partition 0, 500 -ErrorAction Stop } | Should -Throw '*outside the input*'
    }

    It 'reads the first file''s units of the layer in Measure-TrexSiblings' {
        $pair = Join-Path $TestDrive 'layered'
        $null = New-Item -ItemType Directory -Path $pair
        Write-TrexTestFile -Path (Join-Path $pair 'a.txt') -Text "One is here. Two is there.`n"
        Write-TrexTestFile -Path (Join-Path $pair 'b.txt') -Text "One is here. Two is near.`n"
        $files = (Join-Path $pair 'a.txt'), (Join-Path $pair 'b.txt')
        $s = Measure-TrexSiblings -LiteralPath $files -Grain Super -Layer Sentence
        $s.Layer | Should -BeExactly 'Sentence'
        ($s.Supertokens | ForEach-Object { "$($_.Offset) $($_.Text) $($_.Tokens.Matching) $($_.Tokens.Differing)" }) -join '|' | Should -BeExactly '0 One is here. 4 0|13 Two is there. 3 1'
    }
}

Describe 'Measure-TrexUnits' {
    BeforeAll {
        $lines = "Stop here.`nGo on.`nSTOP HERE.`nStop here.`nGo  on."
    }

    It 'reads each unit against the earlier units of its key and of its shape' {
        $r = Measure-TrexUnits $lines -Layer Line
        $r.Layer | Should -BeExactly 'Line'
        $r.Below | Should -BeExactly ''
        $r.Key | Should -Be ([Trex.UnitKey]::Text)
        $r.Group | Should -BeExactly ''
        ($r.Units | ForEach-Object { "$($_.Index) $($_.Offset) $($_.Length) $($_.Text)" }) -join '|' | Should -BeExactly '0 0 10 Stop here.|1 11 6 Go on.|2 18 10 STOP HERE.|3 29 10 Stop here.|4 40 7 Go  on.'
        ($r.Units | ForEach-Object { "$($_.Echo):$($_.Echoes)" }) -join ' ' | Should -BeExactly ':0 :0 :0 0:1 :0'
        ($r.Units | ForEach-Object { "$($_.Shape):$($_.Shapes)" }) -join ' ' | Should -BeExactly ':0 0:1 :0 1:2 3:3'
        $r.Echoed | Should -Be 1
        $r.Shaped | Should -Be 3
        $r.Units[0].Seam | Should -BeNullOrEmpty
        @($r.Units | Select-Object -Skip 1 | Where-Object { $null -eq $_.Seam }).Count | Should -Be 0
        $r.Units[4].Bound | Should -BeNullOrEmpty
        @($r.Units | Select-Object -First 4 | Where-Object { $null -eq $_.Bound }).Count | Should -Be 0
        @($r.Units | Where-Object { $null -ne $_.Holds }).Count | Should -Be 0
    }

    It 'keys a unit by its folded text or by its tokens under -Group' {
        ((Measure-TrexUnits $lines -Layer Line -Key Folded).Units | ForEach-Object { "$($_.Echo)" }) -join ' ' | Should -BeExactly '  0 2 '
        $tokens = Measure-TrexUnits $lines -Layer Line -Key Orbit
        $tokens.Group | Should -BeExactly 'identity'
        ($tokens.Units | ForEach-Object { "$($_.Echo)" }) -join ' ' | Should -BeExactly '   0 1'
        ((Measure-TrexUnits $lines -Layer Line -Key Orbit -Group case).Units | ForEach-Object { "$($_.Echo)" }) -join ' ' | Should -BeExactly '  0 2 1'
    }

    It 'reads what each unit holds of the layer -Below names' {
        $r = Measure-TrexUnits "One, two. Three.`n`nFour, five six." -Layer Paragraph -Below Clause
        $r.Below | Should -BeExactly 'Clause'
        ($r.Units | ForEach-Object { $h = $_.Holds; "$($h.Units) $($h.Crossing) $($h.Fewest) $($h.Most) $($h.Mean)" }) -join '|' | Should -BeExactly '3 0 2 2 2|2 0 2 3 2.5'
        $spans = Measure-TrexUnits 'One, two. Three.' -Partition 0, 6, 6, 16 -Below Clause
        $spans.Layer | Should -BeExactly 'Partition'
        ($spans.Units | ForEach-Object { "$($_.Holds.Units) $($_.Holds.Crossing)" }) -join '|' | Should -BeExactly '1 1|1 0'
        $strong = Measure-TrexUnits 'red, green; blue. Next one.' -Layer Sentence -Below Clause -ClauseMarks Strong
        ($strong.Units | ForEach-Object { $_.Holds.Units }) -join ' ' | Should -BeExactly '2 1'
    }

    It 'reads the units a Trex.Input holds' {
        $kept = New-TrexInput $lines
        ((Measure-TrexUnits $kept -Layer Line).Units | ForEach-Object { "$($_.Echo)" }) -join ' ' | Should -BeExactly '   0 '
    }

    It 'refuses a group beside another key, a partition below, and a rule neither layer reads by' {
        { Measure-TrexUnits $lines -Group case -ErrorAction Stop } | Should -Throw '*give -Key Orbit*'
        { Measure-TrexUnits $lines -Below Partition -ErrorAction Stop } | Should -Throw '*not the layer below it*'
        { Measure-TrexUnits $lines -Layer Line -ClauseMarks Strong -ErrorAction Stop } | Should -Throw '*neither layer read is one*'
        { Measure-TrexUnits $lines -Layer Line -Partition 0, 4 -ErrorAction Stop } | Should -Throw '*name the partition layer or none*'
        { Measure-TrexUnits $lines -Key Orbit -Group nosuch -ErrorAction Stop } | Should -Throw '*nosuch*'
    }
}
