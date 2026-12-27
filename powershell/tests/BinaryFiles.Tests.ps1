BeforeAll {
    . (Join-Path $PSScriptRoot 'Common.ps1')
    Import-TrexModule
    $script:documented = Join-Path (Split-Path (Split-Path $PSScriptRoot)) 'tests/documented'

    # What the trex command prints as JSON for a file with NUL bytes, one
    # object at a time.
    function Get-CliJson {
        param([Parameter(Mandatory)][string] $Arguments)
        $json = Invoke-TrexCliInput -Arguments "$Arguments --binary --json" -Text '' | ConvertFrom-Json
        $json | ForEach-Object { $_ }
    }

    # A copy of a sample file, for a test that edits it.
    function Copy-Sample {
        param([string] $Name, [string] $As)
        $to = Join-Path $TestDrive $As
        Copy-Item -LiteralPath (Join-Path $documented $Name) -Destination $to -Force
        $to
    }

    function Get-Base64 {
        param([string] $Path)
        [Convert]::ToBase64String([System.IO.File]::ReadAllBytes($Path))
    }

    # A text file with a byte alone, the start of a character without its end,
    # and two bytes that no character has, and the text that shows it.
    $script:broken = [byte[]](
        [System.Text.Encoding]::ASCII.GetBytes('caf') + 0xE9 +
        [System.Text.Encoding]::ASCII.GetBytes(" 10 20 x`n") + 0xE4 + 0xB8 +
        [System.Text.Encoding]::ASCII.GetBytes(' (alpha ') + 0xFF + 0xFE +
        [System.Text.Encoding]::ASCII.GetBytes(" beta) 30`n") + 0x80 +
        [System.Text.Encoding]::ASCII.GetBytes(" end = 40`n")
    )
    $unread = [char]0xFFFD
    $script:shown = "caf$unread 10 20 x`n$unread (alpha $unread$unread beta) 30`n$unread end = 40`n"
    $script:brokenFile = Join-Path $TestDrive 'broken.txt'
    [System.IO.File]::WriteAllBytes($brokenFile, $broken)
}

Describe 'A binary file given to a cmdlet without -Binary' {
    BeforeAll {
        $script:folder = Join-Path $TestDrive 'mixed'
        New-Item -ItemType Directory -Path $folder | Out-Null
        $script:text = Join-Path $folder 'a.txt'
        Write-TrexTestFile -Path $text -Text "alpha 1 beta 22`ngamma 333 delta`n"
        $script:bin = Join-Path $folder 'd.bin'
        [System.IO.File]::WriteAllBytes($bin, [byte[]]((0x61, 0x62, 0x20, 0x31, 0x00, 0x0A) * 8))
        $script:notice = '*d.bin holds a NUL byte and is binary; -Input (New-TrexInput -Path FILE -Map) reads its bytes'
    }

    It 'Measure-Trex<Axis> warns for a file it is given by name, passes over one in a folder, and reads a mapped one' -TestCases @(
        'Clock', 'Context', 'Echo', 'Flow', 'Gravity', 'Magnitude', 'Memory', 'Observation', 'Orbit', 'Redundancy',
        'Relation', 'Seam', 'Shape', 'Spectral', 'Stress', 'Units' | ForEach-Object { @{ Axis = $_ } }
    ) {
        param($Axis)
        $command = "Measure-Trex$Axis"
        & $command -Path $bin -WarningVariable said -WarningAction SilentlyContinue | Should -BeNullOrEmpty
        "$said" | Should -BeLike $notice
        $walked = & $command -Path $folder -WarningVariable quiet -WarningAction SilentlyContinue
        ($walked.Path, $walked.Length) | Should -Be @($text, 32)
        $quiet | Should -BeNullOrEmpty
        (& $command -Input (New-TrexInput -Path $bin -Map)).Length | Should -Be 48
    }

    It '<Command> warns for a file it is given by name, and passes over one in a folder' -TestCases @(
        @{ Command = 'Find-TrexRecord'; With = @{ Pattern = '\N' } }
        @{ Command = 'New-TrexBpe'; With = @{} }
        @{ Command = 'New-TrexPrefilter'; With = @{} }
        @{ Command = 'Test-TrexMatch'; With = @{ Pattern = '\N' } }
    ) {
        param($Command, $With)
        $null = & $Command @With -Path $bin -WarningVariable said -WarningAction SilentlyContinue
        "$said" | Should -BeLike $notice
        $null = & $Command @With -Path $folder -WarningVariable quiet -WarningAction SilentlyContinue
        $quiet | Should -BeNullOrEmpty
    }

    It 'Invoke-TrexGrammar warns for a file it is given by name' {
        $grammar = New-TrexGrammar 's := number'
        $null = Invoke-TrexGrammar $grammar -Path $bin -WarningVariable said -WarningAction SilentlyContinue
        "$said" | Should -BeLike $notice
    }

    It 'Test-TrexMatch warns for a byte[], and names -Bytes' {
        Test-TrexMatch '\N' -InputBytes ([System.IO.File]::ReadAllBytes($bin)) -WarningVariable said -WarningAction SilentlyContinue |
            Should -BeFalse
        "$said" | Should -BeExactly '-InputBytes holds a NUL byte and is binary; -Bytes reads it, with the pattern read as a regular expression'
    }
}

Describe 'A binary file under -Binary' {
    It 'gives the matches of <Pattern> in <Name> that the trex command finds' -TestCases @(
        foreach ($name in 'downloads/vault.img', 'firmware.bin') {
            foreach ($pattern in '\W', '\N', '\Y') { @{ Name = $name; Pattern = $pattern } }
        }
    ) {
        param($Name, $Pattern)
        $file = Join-Path $documented $Name
        $cli = @(Get-CliJson "scan $Pattern `"$file`"")
        $found = @(Select-TrexMatch $Pattern -Path $file -Binary)
        $found.Count | Should -Be $cli.Count
        ($found | ForEach-Object Text) | Should -Be ($cli | ForEach-Object text)
    }

    It 'groups the matches under the keys the trex command counts' {
        $file = Join-Path $documented 'downloads/vault.img'
        $cli = Get-CliJson "count-by \W `"`${0}`" `"$file`""
        $groups = Group-TrexMatch '\W' -Key '${0}' -Path $file -Binary -SortBy Key
        ($groups | ForEach-Object Key) | Should -Be ($cli | ForEach-Object key)
        ($groups | ForEach-Object Count) | Should -Be ($cli | ForEach-Object count)
    }

    It 'changes the bytes the trex command changes, with <Command>' -TestCases @(
        @{ Command = 'Edit-TrexText'; With = @{ Pattern = '\N'; Template = 'N' }; Arguments = 'rewrite \N N' }
        @{ Command = 'Protect-TrexText'; With = @{ Pattern = '\W' }; Arguments = 'redact \W' }
    ) {
        param($Command, $With, $Arguments)
        $ours = Copy-Sample 'downloads/vault.img' 'ours.img'
        $theirs = Copy-Sample 'downloads/vault.img' 'theirs.img'
        $before = Get-Base64 $ours
        $null = & $Command @With -Path $ours -Binary -InPlace -Confirm:$false
        $null = Invoke-TrexCliInput -Arguments "$Arguments `"$theirs`" --binary --in-place" -Text ''
        Get-Base64 $ours | Should -BeExactly (Get-Base64 $theirs)
        Get-Base64 $ours | Should -Not -BeExactly $before
    }
}

Describe 'A text file with bytes that are no UTF-8' {
    It 'places a match in the text that shows it' {
        $found = Select-TrexMatch '\W' -Path $brokenFile
        $found.Text | Should -Be @('caf', 'x', 'alpha', 'beta', 'end')
        foreach ($m in $found) { $shown.Substring($m.Start, $m.Length) | Should -BeExactly $m.Text }
        $found.LineNumber | Should -Be @(1, 1, 2, 2, 3)
    }

    It 'places each token in the text that shows it and in the bytes of the file' {
        $tokens = Get-TrexToken -Path $brokenFile
        foreach ($t in $tokens | Where-Object Text -match '^\w+$') {
            $shown.Substring($t.Start, $t.Length) | Should -BeExactly $t.Text
            [System.Text.Encoding]::ASCII.GetString($broken, $t.SourceStart, $t.SourceLength) | Should -BeExactly $t.Text
        }
    }

    It 'places a frame of Measure-Trex<Axis> in the text that shows it' -TestCases @(
        'Context', 'Echo', 'Flow', 'Gravity', 'Magnitude', 'Orbit', 'Relation', 'Shape', 'Stress' | ForEach-Object { @{ Axis = $_ } }
    ) {
        param($Axis)
        $report = & "Measure-Trex$Axis" -Path $brokenFile -Detail
        $report.Length | Should -Be $shown.Length
        $report.Frames.Count | Should -BeGreaterThan 0
        foreach ($frame in $report.Frames) {
            $shown.Substring($frame.Offset, $frame.Text.Length) | Should -BeExactly $frame.Text
        }
    }

    It 'keeps every byte that an edit does not name' {
        $file = Join-Path $TestDrive 'edited.txt'
        [System.IO.File]::WriteAllBytes($file, $broken)
        $diff = Edit-TrexText '\N' 'N' -Path $file -Diff
        ($diff -join "`n") | Should -BeLike ("*-caf" + [char]0xFFFD + " 10 20 x*")
        Edit-TrexText '\N' 'N' -Path $file -InPlace -Confirm:$false
        $latin = [System.Text.Encoding]::GetEncoding(28591)
        $latin.GetString([System.IO.File]::ReadAllBytes($file)) | Should -BeExactly ($latin.GetString($broken) -replace '\d+', 'N')
    }
}
