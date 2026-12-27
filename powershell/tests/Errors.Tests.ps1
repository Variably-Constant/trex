BeforeAll {
    . (Join-Path $PSScriptRoot 'Common.ps1')
    Import-TrexModule
}

Describe 'The .NET exception each error reaches a script as' {
    It 'raises an argument the caller can fix as an ArgumentException, its id, category and message as they were' {
        $e = try { Select-TrexMatch '\N{' -InputObject 'x' -ErrorAction Stop } catch { $_ }
        $e.Exception.GetType().FullName | Should -BeExactly 'System.ArgumentException'
        $e.FullyQualifiedErrorId | Should -BeLike 'TrexPatternError,*'
        $e.CategoryInfo.Category | Should -Be 'InvalidArgument'
        $e.CategoryInfo.Reason | Should -BeExactly 'ArgumentException'
        $e.Exception.Message | Should -BeLike 'pattern error at byte 3 of*'
        $e.Exception.Data['PwrsErrorId'] | Should -BeExactly 'TrexPatternError'
        # A terminating error is caught by its type, whatever place the clause
        # has in the try.
        $held = New-TrexInput 'a 1'
        $ran = try { $null = $held | New-TrexInput } catch [System.Management.Automation.RuntimeException] { 'runtime' } catch [System.ArgumentException] { 'argument' }
        $ran | Should -BeExactly 'argument'
    }

    It 'gives the place of a mistake in <Pattern>, what is wrong there, and what to write' -TestCases @(
        @{ Pattern = '\W =who'; Says = '3 of ''\W =who'': no text is saved as who before =who; save one with :who, as in \W:who; for the character, write "="' }
        @{ Pattern = '\{emial}'; Says = '2 of ''\{emial}'': unknown name \{emial}; did you mean \{email}?' }
        @{ Pattern = '\{bookshelf}'; Says = '2 of ''\{bookshelf}'': unknown name \{bookshelf}; TREX has no kind or unit of this name, and nothing declares one' }
    ) {
        param($Pattern, $Says)
        $named = try { New-TrexPattern $Pattern -Tokens -ErrorAction Stop } catch { $_ }
        $named.Exception.Message | Should -BeExactly "pattern error at byte $Says"
        # Without -Tokens the error also names the way to a regular expression,
        # which each of these is valid as.
        $inferred = try { New-TrexPattern $Pattern -ErrorAction Stop } catch { $_ }
        $inferred.Exception.Message | Should -BeExactly ("pattern error at byte $Says" + "`n" +
            'This is read as a TREX pattern; for a regular expression, give -Bytes or write it /PATTERN/')
        (New-TrexPattern $Pattern -Bytes).Reading | Should -BeExactly 'bytes'
    }

    It 'names a mistake that both kinds of pattern refuse once, with the pattern for the text itself: <Pattern>' -TestCases @(
        @{ Pattern = '(a'; Quoted = '"(a"'; Says = '2 of ''(a'': expected '')''' }
        @{ Pattern = 'a{3,1}'; Quoted = '"a{3,1}"'; Says = '1 of ''a{3,1}'': the count {3,1} has its numbers in the wrong order; write {1,3}' }
        @{ Pattern = '\R{>1s'; Quoted = '"\\R{>1s"'; Says = '6 of ''\R{>1s'': expected ''}'' to close the condition' }
    ) {
        param($Pattern, $Quoted, $Says)
        $e = try { New-TrexPattern $Pattern -ErrorAction Stop } catch { $_ }
        $e.Exception.Message | Should -BeExactly ("pattern error at byte $Says" + "`n" + "To find this text itself, put it in quotes: $Quoted")
        Test-TrexMatch $Quoted "a $Pattern b" | Should -BeTrue
    }

    It 'raises a pattern for another kind of file as an ArgumentException that names the file and Get-TrexToken' {
        foreach ($pattern in '\{member}{name=age}', '\{string}', '@super:member \N') {
            $e = try { Select-TrexMatch $pattern -InputObject '{"user": {"age": 30}}' -ErrorAction Stop } catch { $_ }
            $e.Exception.GetType().FullName | Should -BeExactly 'System.ArgumentException'
            $e.FullyQualifiedErrorId | Should -BeLike 'TrexPatternReadsALayout,*'
            $e.Exception.Message | Should -BeExactly 'the pattern is for structured data, such as JSON, and the input is read as text; Get-TrexToken lists the contents of such a file'
        }
        # Piped strings join through the stream scanner, which reads them alike.
        $piped = try { '{"age": 30}' | Select-TrexMatch '\{member}{name=age}' -ErrorAction Stop } catch { $_ }
        $piped.FullyQualifiedErrorId | Should -BeLike 'TrexPatternReadsALayout,*'
        @(Select-TrexMatch '\N' -InputObject 'a 7').Count | Should -Be 1
    }

    It 'raises a file the system refuses to write as an UnauthorizedAccessException, which no catch of IOException takes' {
        $file = Join-Path $TestDrive 'readonly.txt'
        [IO.File]::WriteAllText($file, "alpha 1`n")
        (Get-Item -LiteralPath $file).IsReadOnly = $true
        try {
            $ran = try {
                try { Edit-TrexText '"alpha"' 'beta' -Path $file -InPlace -Confirm:$false -ErrorAction Stop } catch [System.IO.IOException] { 'io' }
            } catch [System.UnauthorizedAccessException] { 'unauthorized' }
            $ran | Should -BeExactly 'unauthorized'
        } finally {
            (Get-Item -LiteralPath $file).IsReadOnly = $false
        }
    }

    # A handle that shares nothing keeps another open from reading the file on
    # Windows alone; elsewhere a share mode binds only the process that set it.
    It 'raises a file it cannot read as an IOException' -Skip:(-not ($PSVersionTable.PSEdition -eq 'Desktop' -or $IsWindows)) {
        $file = Join-Path $TestDrive 'locked.txt'
        [IO.File]::WriteAllText($file, "alpha 1`n")
        $lock = [IO.File]::Open($file, 'Open', 'ReadWrite', 'None')
        try {
            $e = try { Select-TrexMatch 'alpha' -Path $file -ErrorAction Stop } catch [System.IO.IOException] { $_ }
            $e.Exception.GetType().FullName | Should -BeExactly 'System.IO.IOException'
            $e.CategoryInfo.Category | Should -Be 'ReadError'
        } finally {
            $lock.Dispose()
        }
    }

    It 'raises a push after the stream is finished as an ObjectDisposedException, which a catch of InvalidOperationException takes too' {
        $s = [Trex.StreamScanner]::new('\N')
        $null = $s.Finish()
        $e = try { $null = $s.Push('1') } catch [System.ObjectDisposedException] { $_ }
        $e.Exception.GetType().FullName | Should -BeExactly 'System.ObjectDisposedException'
        $e.Exception.Message | Should -BeExactly '[TrexStreamFinished] the stream is finished; begin another scanner'
        $ran = try { $null = $s.Push('2') } catch [System.InvalidOperationException] { 'operation' }
        $ran | Should -BeExactly 'operation'
    }

    It 'raises a raw scanner fed two kinds of chunk as an InvalidOperationException' {
        $s = New-TrexStreamScanner 'ab' -Bytes
        $null = $s.Push('a')
        $e = try { $null = $s.Push([byte[]](0x61)) } catch [System.InvalidOperationException] { $_ }
        $e.Exception.GetType().FullName | Should -BeExactly 'System.InvalidOperationException'
    }

    It 'raises text a grammar does not parse in full as an InvalidDataException' {
        $g = New-TrexGrammar ('expr := <expr> "+" <term> | <term>' + "`n" + 'term := number')
        $e = try { Invoke-TrexGrammar $g '2 +' -ErrorAction Stop } catch { $_ }
        $e.Exception.GetType().FullName | Should -BeExactly 'System.IO.InvalidDataException'
        $e.CategoryInfo.Category | Should -Be 'InvalidData'
    }

    It 'leaves the record -RequireMatch writes on purpose as it was' {
        $e = try { Select-TrexMatch '"zzz"' -InputObject 'abc' -RequireMatch -ErrorAction Stop } catch { $_ }
        $e.FullyQualifiedErrorId | Should -BeLike 'TrexNoMatch,*'
        $e.Exception.GetType().Name | Should -BeExactly 'PwrsException'
    }
}
