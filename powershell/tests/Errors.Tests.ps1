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

    It 'raises a pattern that reads a layout as an ArgumentException naming the reading, a pattern here reading text through no cut' {
        $e = try { Select-TrexMatch '\{member}{name=age}' -InputObject '{"user": {"age": 30}}' -ErrorAction Stop } catch { $_ }
        $e.Exception.GetType().FullName | Should -BeExactly 'System.ArgumentException'
        $e.FullyQualifiedErrorId | Should -BeLike 'TrexPatternReadsALayout,*'
        $e.Exception.Message | Should -BeLike '*a JSON text*'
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
