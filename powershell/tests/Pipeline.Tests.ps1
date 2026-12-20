BeforeAll {
    . (Join-Path $PSScriptRoot 'Common.ps1')
    Import-TrexModule
}

Describe 'Text piped in' {
    It '<Command> reads a string piped in as the text it is given by position' -TestCases @(
        @{ Command = 'Get-TrexToken'; Text = 'retry 3 times in 1500ms' }
        @{ Command = 'Get-TrexRecordShape'; Text = "a 1`na 2`na 3`nb x y`n" }
        @{ Command = 'ConvertTo-TrexLiteral'; Text = 'x (y)' }
        @{ Command = 'Measure-TrexMagnitude'; Text = '1 1000000 2' }
        @{ Command = 'Measure-TrexStress'; Text = '{"a": [1, {"b": [2, 3]}]}' }
        @{ Command = 'Measure-TrexFlow'; Text = '1 10 100 1000 10 1' }
        @{ Command = 'Measure-TrexEcho'; Text = 'alpha beta alpha gamma alpha' }
        @{ Command = 'Measure-TrexOrbit'; Text = 'Cat cat CAT dog' }
        @{ Command = 'Measure-TrexShape'; Text = "k=1 v=2`nk=3 v=4`nk=5 v=6`n" }
        @{ Command = 'Measure-TrexRelation'; Text = 'f(a, [b])' }
        @{ Command = 'Measure-TrexGravity'; Text = 'let x = f(a) ; let y = g(b) ; print x' }
        @{ Command = 'Measure-TrexContext'; Text = 'latency = 100 ; latency = 120 ; latency = 90 ;' }
    ) {
        param($Command, $Text)
        $piped = $Text | & $Command
        $given = & $Command $Text
        @($piped).Count | Should -BeGreaterThan 0
        ($piped | ConvertTo-Json -Depth 6 -Compress) | Should -BeExactly ($given | ConvertTo-Json -Depth 6 -Compress)
    }

    It 'Find-TrexRecord reads a string piped in as -InputObject' {
        $text = "error disk full`nwarn slow`ninfo ok"
        ($text | Find-TrexRecord '"error"', '"warn"').LineNumber | Should -Be @(1, 2)
    }

    It 'ConvertTo-TrexBpe splits each string piped in on its own' {
        $bpe = 'low low low lower' | New-TrexBpe -Merges 3
        $piped = 'low', 'lower' | ConvertTo-TrexBpe $bpe
        $piped | Should -Be (@(ConvertTo-TrexBpe $bpe 'low') + @(ConvertTo-TrexBpe $bpe 'lower'))
    }

    It 'New-TrexPrefilter and Test-TrexPrefilter read the strings piped in as one corpus' {
        $seen = 'GET /login', 'POST /logout' | New-TrexPrefilter
        $seen.Bytes | Should -Be ([Text.Encoding]::UTF8.GetByteCount("GET /login`nPOST /logout"))
        $seen.MightContain('logout') | Should -BeTrue
        ('GET /login', 'POST /logout' | Test-TrexPrefilter -Literal 'logout').Occurs | Should -BeTrue
    }
}

Describe 'Blank lines piped in' {
    BeforeAll {
        # A log as Get-Content yields it: three of its seven lines are blank.
        $script:LogLines = @('ERROR disk full', '', 'warn slow', '', '', 'ERROR again ERROR', 'info ok')
        $script:Bpe = 'low low low lower' | New-TrexBpe -Merges 3
        $script:Words = New-TrexGrammar 's := <s> ident | ident'
        $script:RuleFile = Join-Path $TestDrive 'blank.trex'
        Write-TrexTestFile -Path $script:RuleFile -Text "rule todo warning `"a todo left`" = `"TODO`"`n"
    }

    It 'declares every string -InputObject able to take an empty string' {
        $checked = @(Get-Command -Module Trex -CommandType Cmdlet | Where-Object {
                $_.Parameters.ContainsKey('InputObject') -and $_.Parameters['InputObject'].ParameterType -eq [string]
            })
        $refusing = @($checked | Where-Object {
                -not ($_.Parameters['InputObject'].Attributes | Where-Object { $_ -is [System.Management.Automation.AllowEmptyStringAttribute] })
            } | ForEach-Object Name)
        $checked.Count | Should -BeGreaterOrEqual 27
        $refusing | Should -BeNullOrEmpty
    }

    It '<Command> reads a blank line piped between two others' -TestCases @(
        @{ Command = 'ConvertFrom-TrexText'; Run = { $args[0] | ConvertFrom-TrexText '\W:w \N:n' } }
        @{ Command = 'ConvertTo-TrexPattern'; Run = { $args[0] | ConvertTo-TrexPattern -Marked '{w:x} {n:1}' } }
        @{ Command = 'ConvertTo-TrexBpe'; Run = { $args[0] | ConvertTo-TrexBpe $script:Bpe } }
        @{ Command = 'ConvertTo-TrexLiteral'; Run = { $args[0] | ConvertTo-TrexLiteral } }
        @{ Command = 'Edit-TrexText'; Run = { $args[0] | Edit-TrexText '\N' '<n>' } }
        @{ Command = 'Find-TrexRecord'; Run = { $args[0] | Find-TrexRecord '"x"' } }
        @{ Command = 'Get-TrexLine'; Run = { $args[0] | Get-TrexLine -Head 1 } }
        @{ Command = 'Get-TrexRecord'; Run = { $args[0] | Get-TrexRecord } }
        @{ Command = 'Get-TrexRecordShape'; Run = { $args[0] | Get-TrexRecordShape } }
        @{ Command = 'Get-TrexToken'; Run = { $args[0] | Get-TrexToken } }
        @{ Command = 'Group-TrexMatch'; Run = { $args[0] | Group-TrexMatch '\W:w' -Key '${w}' } }
        @{ Command = 'Invoke-TrexRule'; Run = { $args[0] | Invoke-TrexRule -RuleFile $script:RuleFile } }
        @{ Command = 'Measure-TrexContext'; Run = { $args[0] | Measure-TrexContext } }
        @{ Command = 'Measure-TrexEcho'; Run = { $args[0] | Measure-TrexEcho } }
        @{ Command = 'Measure-TrexFlow'; Run = { $args[0] | Measure-TrexFlow } }
        @{ Command = 'Measure-TrexGravity'; Run = { $args[0] | Measure-TrexGravity } }
        @{ Command = 'Measure-TrexMagnitude'; Run = { $args[0] | Measure-TrexMagnitude } }
        @{ Command = 'Measure-TrexObservation'; Run = { $args[0] | Measure-TrexObservation } }
        @{ Command = 'Measure-TrexOrbit'; Run = { $args[0] | Measure-TrexOrbit } }
        @{ Command = 'Measure-TrexRelation'; Run = { $args[0] | Measure-TrexRelation } }
        @{ Command = 'Measure-TrexSeam'; Run = { $args[0] | Measure-TrexSeam } }
        @{ Command = 'Measure-TrexShape'; Run = { $args[0] | Measure-TrexShape } }
        @{ Command = 'Measure-TrexSpectral'; Run = { $args[0] | Measure-TrexSpectral } }
        @{ Command = 'Measure-TrexStress'; Run = { $args[0] | Measure-TrexStress } }
        @{ Command = 'New-TrexBpe'; Run = { $args[0] | New-TrexBpe -Merges 2 } }
        @{ Command = 'New-TrexPrefilter'; Run = { $args[0] | New-TrexPrefilter } }
        @{ Command = 'Protect-TrexText'; Run = { $args[0] | Protect-TrexText '\N' } }
        @{ Command = 'Select-TrexMatch'; Run = { $args[0] | Select-TrexMatch '\N' } }
        @{ Command = 'Test-TrexMatch'; Run = { $args[0] | Test-TrexMatch '\N' } }
        @{ Command = 'Test-TrexPrefilter'; Run = { $args[0] | Test-TrexPrefilter -Literal 'x' } }
    ) {
        param($Command, $Run)
        { $ErrorActionPreference = 'Stop'; & $Run @('x 1', '', 'y 2') } | Should -Not -Throw
    }

    It 'Invoke-TrexGrammar parses a blank line, which the grammar refuses rather than the binder' {
        { '' | Invoke-TrexGrammar $script:Words -ErrorAction Stop } | Should -Throw '*does not parse in full*'
    }

    It 'Select-TrexMatch counts the matches of a log with blank lines as Select-String does' {
        # -SimpleMatch leaves a MatchInfo's Matches empty, so the reference is
        # the same literal as a pattern.
        $trex = ($LogLines | Select-TrexMatch '"ERROR"' -CountMatches).Count
        $trex | Should -Be (@($LogLines | Select-String 'ERROR' -CaseSensitive -AllMatches).Matches.Count)
        $trex | Should -Be 3
    }

    It 'Select-TrexMatch writes the blank lines no match touches with -NotMatch, as Select-String does' {
        $trex = @($LogLines | Select-TrexMatch '"ERROR"' -NotMatch)
        $string = @($LogLines | Select-String 'ERROR' -CaseSensitive -NotMatch)
        $trex.Text | Should -Be $string.Line
        ($LogLines | Select-TrexMatch '"ERROR"' -Count -NotMatch).Count | Should -Be 5
        ($LogLines | Select-TrexMatch '"ERROR"' -Count -NotMatch).Count | Should -Be $string.Count
        ('' | Select-TrexMatch '"ERROR"' -Count).Count | Should -Be 0
    }

    It 'reads an empty file as no lines and an empty string as one blank line' {
        $empty = Join-Path $TestDrive 'empty.txt'
        [System.IO.File]::WriteAllBytes($empty, [byte[]]@())
        @(Select-TrexMatch '"x"' -Path $empty -NotMatch).Count | Should -Be 0
        @(Select-TrexMatch '"x"' -Path $empty -NotMatch -Count).Count | Should -Be 0
        @(Get-TrexLine -Path $empty -Head 3).Count | Should -Be 0
        $blank = @(Select-TrexMatch '"x"' -InputObject '' -NotMatch)
        $blank.Count | Should -Be 1
        $blank[0].Text | Should -BeExactly ''
        @('' | Select-TrexMatch '"x"' -NotMatch).Count | Should -Be 1
        @('' | Get-TrexLine -Head 3).Count | Should -Be 1
        (Select-TrexMatch '"x"' -InputObject '' -NotMatch -Count).Count | Should -Be 1
    }

    It 'Edit-TrexText and Protect-TrexText write a blank line back as the blank line it was' {
        $edited = @($LogLines | Edit-TrexText '"ERROR"' 'E')
        $edited | Should -Be @('E disk full', '', 'warn slow', '', '', 'E again E', 'info ok')
        @($LogLines | Protect-TrexText '"ERROR"' -Mask '#') | Should -Be @('##### disk full', '', 'warn slow', '', '', '##### again #####', 'info ok')
    }
}

Describe 'Paths piped in' {
    BeforeAll {
        $script:Piped = Join-Path $TestDrive 'piped.log'
        Write-TrexTestFile -Path $script:Piped -Text "alpha 1 f(x)`nbeta 20 g(y)`nalpha 300 h(z)`n"
    }

    It 'Get-TrexFile walks a directory piped in' {
        $tree = Join-Path $TestDrive 'piped'
        New-Item -ItemType Directory -Path $tree | Out-Null
        Write-TrexTestFile -Path (Join-Path $tree 'a.txt') -Text "x`n"
        ($tree | Get-TrexFile).Path | Should -BeLike '*a.txt'
    }

    It '<Command> reads a file piped in as it reads the file named' -TestCases @(
        @{ Command = 'Get-TrexFile'; Given = @{} }
        @{ Command = 'Get-TrexLine'; Given = @{ Head = 1 } }
        @{ Command = 'Edit-TrexText'; Given = @{ Pattern = '\N'; Template = '#'; Diff = $true } }
        @{ Command = 'Protect-TrexText'; Given = @{ Pattern = '\N'; Diff = $true } }
        @{ Command = 'Group-TrexMatch'; Given = @{ Pattern = '\W:w'; Key = '${w}' } }
        @{ Command = 'Get-TrexRecordShape'; Given = @{} }
        @{ Command = 'Find-TrexRecord'; Given = @{ Pattern = @('"alpha"') } }
        @{ Command = 'Measure-TrexMagnitude'; Given = @{} }
        @{ Command = 'Measure-TrexFlow'; Given = @{} }
        @{ Command = 'Measure-TrexObservation'; Given = @{} }
        @{ Command = 'Measure-TrexGravity'; Given = @{} }
        @{ Command = 'Measure-TrexContext'; Given = @{} }
        @{ Command = 'Measure-TrexEcho'; Given = @{} }
        @{ Command = 'Measure-TrexOrbit'; Given = @{} }
        @{ Command = 'Measure-TrexShape'; Given = @{} }
        @{ Command = 'Measure-TrexRelation'; Given = @{} }
        @{ Command = 'Measure-TrexSpectral'; Given = @{} }
        @{ Command = 'Measure-TrexSeam'; Given = @{} }
        @{ Command = 'New-TrexPrefilter'; Given = @{} }
        @{ Command = 'Test-TrexPrefilter'; Given = @{ Literal = 'alpha' } }
    ) {
        param($Command, $Given)
        $named = & $Command @Given -LiteralPath $script:Piped
        $piped = Get-Item -LiteralPath $script:Piped | & $Command @Given
        @($piped).Count | Should -BeGreaterThan 0
        ($piped | Out-String) | Should -BeExactly ($named | Out-String)
    }

    It 'Invoke-TrexRule reads a file piped in as it reads the file named' {
        $rules = Join-Path $TestDrive 'piped.trex'
        Write-TrexTestFile -Path $rules -Text "rule num warning `"a number`" = \N`n"
        $named = Invoke-TrexRule -RuleFile $rules -LiteralPath $script:Piped
        $piped = Get-Item -LiteralPath $script:Piped | Invoke-TrexRule -RuleFile $rules
        @($piped).Count | Should -Be 3
        ($piped | Out-String) | Should -BeExactly ($named | Out-String)
    }

    It 'Invoke-TrexGrammar parses a file piped in as it parses the file named' {
        $words = Join-Path $TestDrive 'words.txt'
        Write-TrexTestFile -Path $words -Text "a b c`n"
        $grammar = New-TrexGrammar 's := <s> ident | ident'
        $named = Invoke-TrexGrammar $grammar -LiteralPath $words
        $piped = Get-Item -LiteralPath $words | Invoke-TrexGrammar $grammar
        @($piped).Count | Should -BeGreaterThan 0
        ($piped | Out-String) | Should -BeExactly ($named | Out-String)
    }

    It 'New-TrexBpe and ConvertTo-TrexBpe read a file piped in as they read the file named' {
        $named = New-TrexBpe -LiteralPath $script:Piped -Merges 3
        $piped = Get-Item -LiteralPath $script:Piped | New-TrexBpe -Merges 3
        ($piped | Out-String) | Should -BeExactly ($named | Out-String)
        $split = Get-Item -LiteralPath $script:Piped | ConvertTo-TrexBpe $named
        @($split).Count | Should -BeGreaterThan 0
        $split | Should -Be (ConvertTo-TrexBpe $named -LiteralPath $script:Piped)
    }

    It 'Import-TrexBpe reads the path piped in' {
        $file = Join-Path $TestDrive 'merges.bpe'
        $bpe = 'low low low lower' | New-TrexBpe -Merges 3
        $bpe | Export-TrexBpe $file
        ($file | Import-TrexBpe | Out-String) | Should -BeExactly (Import-TrexBpe $file | Out-String)
    }

    It 'New-TrexIndex and Get-TrexIndex take the directory piped in' {
        $tree = Join-Path $TestDrive 'indexed'
        New-Item -ItemType Directory -Path $tree | Out-Null
        Write-TrexTestFile -Path (Join-Path $tree 'a.txt') -Text "x 1`n"
        @($tree | New-TrexIndex).Count | Should -Be 1
        $read = $tree | Get-TrexIndex
        @($read).Count | Should -Be 1
        ($read | Out-String) | Should -BeExactly (Get-TrexIndex -Path $tree | Out-String)
    }

    It 'Import-TrexAtom imports a pattern file piped in' {
        $defs = Join-Path $TestDrive 'piped-atoms.trex'
        Write-TrexTestFile -Path $defs -Text "let piped_rhs = \N`n"
        try {
            (Get-Item -LiteralPath $defs | Import-TrexAtom -PassThru).Name | Should -Be 'piped_rhs'
        }
        finally {
            Unregister-TrexAtom -All
        }
    }
}

Describe 'Values piped in' {
    It 'New-TrexPattern compiles the source piped in' {
        ('\N' | New-TrexPattern | Out-String) | Should -BeExactly (New-TrexPattern '\N' | Out-String)
    }

    It 'New-TrexGrammar reads the source piped in' {
        $source = 's := <s> ident | ident'
        ($source | New-TrexGrammar | Out-String) | Should -BeExactly (New-TrexGrammar $source | Out-String)
    }

    It 'Get-TrexDetection reads a string piped in' {
        $text = '{"a": [1, 2]}'
        ($text | Get-TrexDetection | Out-String) | Should -BeExactly (Get-TrexDetection $text | Out-String)
    }
}

Describe 'A Trex.Input handed in' {
    BeforeDiscovery {
        [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', 'taking', Justification = 'the It blocks below take it as their cases')]
        param()
        # Each cmdlet that takes -Input, with what else a call of it is given. Given is a script
        # block where it names something the run makes. ByPosition says the cmdlet takes its text
        # by position, and PerInput that it writes for each input as the input arrives. Text is
        # the text handed in where the one every other case reads would not do, and AsText says
        # what the cmdlet writes is compared as the console shows it, where it writes an object
        # that holds a model.
        $taking = @(
            @{ Command = 'Select-TrexMatch'; Asked = 'two registers'; Given = @{ Pattern = '\W:w \N:n' }; ByPosition = $true }
            @{ Command = 'Select-TrexMatch'; Asked = 'a range of lines'; Given = @{ Pattern = '\N'; Lines = '2..4' }; ByPosition = $true }
            @{ Command = 'Select-TrexMatch'; Asked = 'the last lines'; Given = @{ Pattern = '\N'; Tail = 2 }; ByPosition = $true }
            @{ Command = 'Select-TrexMatch'; Asked = 'a count'; Given = @{ Pattern = '\N'; Count = $true }; ByPosition = $true }
            @{ Command = 'Select-TrexMatch'; Asked = 'the lines without a match'; Given = @{ Pattern = '\N'; NotMatch = $true }; ByPosition = $true }
            @{ Command = 'Select-TrexMatch'; Asked = 'a set of patterns'; Given = @{ Pattern = @('\N', '"alpha"') }; ByPosition = $true }
            @{ Command = 'Select-TrexMatch'; Asked = 'a raw search'; Given = @{ Pattern = 'eta|lta'; Bytes = $true }; ByPosition = $true }
            @{ Command = 'Test-TrexMatch'; Asked = 'a match'; Given = @{ Pattern = '\W \N' }; ByPosition = $true }
            @{ Command = 'Group-TrexMatch'; Asked = 'a tally'; Given = @{ Pattern = '\W:w'; Key = '${w}' } }
            @{ Command = 'Find-TrexRecord'; Asked = 'the records'; Given = @{ Pattern = @('"alpha"') }; ByPosition = $true; PerInput = $true }
            @{ Command = 'Invoke-TrexRule'; Asked = 'the findings'; Given = { @{ RuleFile = $script:HeldRules } }; ByPosition = $true; PerInput = $true }
            @{ Command = 'Edit-TrexText'; Asked = 'a template'; Given = @{ Pattern = '\N'; Template = '#' }; PerInput = $true }
            @{ Command = 'Edit-TrexText'; Asked = 'a script block'; Given = @{ Pattern = '\N'; ScriptBlock = { [int] $_.Text * 2 } }; PerInput = $true }
            @{ Command = 'Protect-TrexText'; Asked = 'a mask'; Given = @{ Pattern = '\N' }; PerInput = $true }
            @{ Command = 'Get-TrexLine'; Asked = 'a range of lines'; Given = @{ Lines = '2..4' }; PerInput = $true }
            @{ Command = 'Get-TrexLine'; Asked = 'the last lines'; Given = @{ Tail = 2 }; PerInput = $true }
            @{ Command = 'Get-TrexDetection'; Asked = 'what it holds'; Given = @{}; ByPosition = $true; PerInput = $true }
            @{ Command = 'Measure-TrexMagnitude'; Asked = 'the field'; Given = @{}; ByPosition = $true; PerInput = $true }
            @{ Command = 'Measure-TrexStress'; Asked = 'the field'; Given = @{}; ByPosition = $true; PerInput = $true }
            @{ Command = 'Measure-TrexFlow'; Asked = 'the field'; Given = @{}; ByPosition = $true; PerInput = $true }
            @{ Command = 'Measure-TrexObservation'; Asked = 'the field'; Given = @{}; ByPosition = $true; PerInput = $true }
            @{ Command = 'Measure-TrexShape'; Asked = 'the field'; Given = @{}; ByPosition = $true; PerInput = $true }
            @{ Command = 'Measure-TrexSpectral'; Asked = 'the field'; Given = @{}; ByPosition = $true; PerInput = $true }
            @{ Command = 'Measure-TrexSeam'; Asked = 'the field'; Given = @{}; ByPosition = $true; PerInput = $true }
            @{ Command = 'Measure-TrexGravity'; Asked = 'the field'; Given = @{}; ByPosition = $true; PerInput = $true }
            @{ Command = 'Measure-TrexContext'; Asked = 'the field'; Given = @{}; ByPosition = $true; PerInput = $true }
            @{ Command = 'Measure-TrexEcho'; Asked = 'the field'; Given = @{}; ByPosition = $true; PerInput = $true }
            @{ Command = 'Measure-TrexOrbit'; Asked = 'the field'; Given = @{}; ByPosition = $true; PerInput = $true }
            @{ Command = 'Measure-TrexRelation'; Asked = 'the field'; Given = @{}; ByPosition = $true; PerInput = $true }
            @{ Command = 'Get-TrexToken'; Asked = 'the tokens'; Given = @{}; ByPosition = $true; PerInput = $true }
            @{ Command = 'Get-TrexToken'; Asked = 'the supertokens'; Given = @{ Supertokens = $true }; ByPosition = $true; PerInput = $true }
            @{ Command = 'Get-TrexRecord'; Asked = 'the lines'; Given = @{}; ByPosition = $true; PerInput = $true }
            @{ Command = 'Get-TrexRecord'; Asked = 'the paragraphs'; Given = @{ Record = 'paragraph' }; ByPosition = $true; PerInput = $true }
            @{ Command = 'Get-TrexRecordShape'; Asked = 'the shapes'; Given = @{}; ByPosition = $true; Text = "a 1`na 2`na 3`nb x y`n" }
            @{ Command = 'Get-TrexRecordShape'; Asked = 'the shapes of its last lines'; Given = @{ Tail = 3 }; ByPosition = $true; Text = "a 1`na 2`na 3`nb x y`n" }
            @{ Command = 'ConvertFrom-TrexText'; Asked = 'an object a line'; Given = @{ Pattern = '\W:w \N:n' }; ByPosition = $true; PerInput = $true }
            @{ Command = 'Invoke-TrexGrammar'; Asked = 'a parse'; Given = { @{ Grammar = $script:HeldWords } }; ByPosition = $true; Text = 'a b c' }
            @{ Command = 'New-TrexBpe'; Asked = 'an encoder'; Given = @{ Merges = 3 }; Text = 'low low low lower'; AsText = $true }
            @{ Command = 'ConvertTo-TrexBpe'; Asked = 'the subwords'; Given = { @{ Bpe = $script:HeldBpe } }; ByPosition = $true; PerInput = $true }
            @{ Command = 'New-TrexPrefilter'; Asked = 'a filter'; Given = @{}; AsText = $true }
            @{ Command = 'Test-TrexPrefilter'; Asked = 'a literal'; Given = @{ Literal = 'alpha' } }
        )
    }

    BeforeAll {
        # A character outside ASCII and one outside the basic plane come first, so an offset
        # differs in UTF-16 units, in characters and in bytes.
        $script:HeldText = "$([char]0xE9)$([char]::ConvertFromUtf32(0x1F600)) alpha 12 f(x)`nbeta 345 g(y)`n`nalpha 6 delta 78`nerror: no number here`nomega 9 [1, 2]`n"
        $script:HeldRules = Join-Path $TestDrive 'held.trex'
        Write-TrexTestFile -Path $script:HeldRules -Text "rule num warning `"a number`" = \N`n"
        $script:HeldWords = New-TrexGrammar 's := <s> ident | ident'
        $script:HeldBpe = 'low low low lower' | New-TrexBpe -Merges 3
        $script:TakingAnInput = @(Get-Command -Module Trex -CommandType Cmdlet | Where-Object { $_.Parameters.ContainsKey('Input') })

        # What a cmdlet wrote, as one string two runs are compared by: every member in the order
        # the cmdlet gave it, the names of a match's Captures among them.
        function Show-TrexWritten {
            param($Written, $AsText)
            if ($AsText) { return ($Written | Out-String) }
            # A depth of 6 cuts short some of what these cmdlets write, with a warning a call.
            ConvertTo-Json -InputObject @($Written) -Depth 24 -Compress
        }
    }

    It '<Command> asked for <Asked> answers through -Input what it answers over the string' -TestCases $taking {
        param($Command, $Given, $ByPosition, $Text, $AsText)
        if ($Given -is [scriptblock]) { $Given = & $Given }
        if ($null -eq $Text) { $Text = $script:HeldText }
        $over = @(& $Command @Given -InputObject $Text)
        $over.Count | Should -BeGreaterThan 0
        $want = Show-TrexWritten $over $AsText
        $held = New-TrexInput $Text
        # The first call makes the readings the input keeps, and the second reads them.
        foreach ($call in 1..2) {
            Show-TrexWritten (& $Command @Given -Input $held) $AsText | Should -BeExactly $want
        }
        Show-TrexWritten ($held | & $Command @Given) $AsText | Should -BeExactly $want
        if ($ByPosition) {
            Show-TrexWritten (& $Command @Given $held) $AsText | Should -BeExactly $want
        }
        # A string handed to -Input is held for the one call.
        Show-TrexWritten (& $Command @Given -Input $Text) $AsText | Should -BeExactly $want
    }

    It '<Command> asked for <Asked> refuses an input handed to -InputObject, where it would read as its name' -TestCases $taking {
        param($Command, $Given)
        if ($Given -is [scriptblock]) { $Given = & $Given }
        $held = New-TrexInput $script:HeldText
        { & $Command @Given -InputObject $held -ErrorAction Stop } | Should -Throw '*-InputObject reads a string and was handed a Trex.Input*'
    }

    It '<Command> asked for <Asked> reads a string piped after an input as the string, and an input after a string as the input' -TestCases @($taking | Where-Object { $_.PerInput }) {
        param($Command, $Given)
        if ($Given -is [scriptblock]) { $Given = & $Given }
        $after = "zeta 100 h(z)`nlast 7`n"
        $ofInput = @(& $Command @Given -InputObject $script:HeldText)
        $ofString = @(& $Command @Given -InputObject $after)
        $held = New-TrexInput $script:HeldText
        Show-TrexWritten @($held, $after | & $Command @Given) | Should -BeExactly (Show-TrexWritten @($ofInput + $ofString))
        Show-TrexWritten @($after, $held | & $Command @Given) | Should -BeExactly (Show-TrexWritten @($ofString + $ofInput))
    }

    It '<Command> reads the inputs and the strings piped in as one corpus' -TestCases @(
        @{ Command = 'New-TrexBpe'; Given = @{ Merges = 3 }; AsText = $true }
        @{ Command = 'New-TrexPrefilter'; Given = @{}; AsText = $true }
        @{ Command = 'Test-TrexPrefilter'; Given = @{ Literal = 'lower', 'zeta' } }
        @{ Command = 'Get-TrexRecordShape'; Given = @{} }
    ) {
        param($Command, $Given, $AsText)
        $first, $second = "low low 1`nlow lower 2`n", "lower low 3`nlow 4`n"
        $ofStrings = @($first, $second | & $Command @Given)
        $ofStrings.Count | Should -BeGreaterThan 0
        $apart = Show-TrexWritten $ofStrings $AsText
        Show-TrexWritten ((New-TrexInput $first), $second | & $Command @Given) $AsText | Should -BeExactly $apart
        Show-TrexWritten ($first, (New-TrexInput $second) | & $Command @Given) $AsText | Should -BeExactly $apart
        Show-TrexWritten ((New-TrexInput $first), (New-TrexInput $second) | & $Command @Given) $AsText | Should -BeExactly $apart
    }

    It '<Command> refuses an input given by position, which names -Path' -TestCases @(
        @{ Command = 'Get-TrexLine'; Given = @{ Head = 1 } }
        @{ Command = 'New-TrexBpe'; Given = @{ Merges = 3 } }
        @{ Command = 'New-TrexPrefilter'; Given = @{} }
        @{ Command = 'Test-TrexPrefilter'; Given = @{ Literal = 'alpha' } }
    ) {
        param($Command, $Given)
        $held = New-TrexInput $script:HeldText
        { & $Command @Given $held -ErrorAction Stop } | Should -Throw '*-Path reads a string and was handed a Trex.Input*'
    }

    It 'Select-TrexMatch scans each input piped in as it arrives, and the strings piped beside it as the lines of one input' {
        $held = New-TrexInput $script:HeldText
        $ofInput = @(Select-TrexMatch '\N' -InputObject $script:HeldText)
        $found = @('x 7', $held, 'y 8' | Select-TrexMatch '\N')
        $found.Count | Should -Be ($ofInput.Count + 2)
        # The input holds no 7 and no 8, so those two are the strings' matches, on the two lines
        # of the one input the strings are.
        $ofStrings = @($found | Where-Object { $_.Text -in '7', '8' })
        $ofStrings.Text | Should -Be @('7', '8')
        $ofStrings.LineNumber | Should -Be @(1, 2)
        $ofStrings.Start | Should -Be @(2, 6)
        $rest = @($found | Where-Object { $_.Text -notin '7', '8' })
        $rest.Text | Should -Be $ofInput.Text
        $rest.Start | Should -Be $ofInput.Start
        $rest.LineNumber | Should -Be $ofInput.LineNumber
    }

    It 'Test-TrexMatch and Group-TrexMatch read the inputs and the strings piped in together' {
        $held = New-TrexInput $script:HeldText
        'none', $held | Test-TrexMatch '\N' | Should -BeTrue
        $held, 'none' | Test-TrexMatch '"zeta"' | Should -BeFalse
        $both = $held, 'alpha beta' | Group-TrexMatch '\W:w' -Key '${w}'
        $apart = $script:HeldText, 'alpha beta' | Group-TrexMatch '\W:w' -Key '${w}'
        ($both | ConvertTo-Json -Depth 6 -Compress) | Should -BeExactly ($apart | ConvertTo-Json -Depth 6 -Compress)
    }

    It 'types -Input Trex.Input in a set of its own, at the position -InputObject has in its set, gives -InputObject no other name, and takes a piped string through a hidden parameter of its own' {
        $script:TakingAnInput.Count | Should -BeGreaterOrEqual 30
        foreach ($command in $script:TakingAnInput) {
            $typed = $command.Parameters['Input']
            $text = $command.Parameters['InputObject']
            $piped = $command.Parameters['PipedLine']
            $typed.ParameterType.FullName | Should -BeExactly 'Trex.Input' -Because $command.Name
            $text.ParameterType | Should -Be ([string]) -Because $command.Name
            $piped.ParameterType | Should -Be ([string]) -Because $command.Name
            $text.Aliases | Should -Not -Contain 'Input' -Because $command.Name
            @($typed.ParameterSets.get_Keys() | Where-Object { $text.ParameterSets.ContainsKey($_) }) | Should -BeNullOrEmpty -Because $command.Name
            @($piped.ParameterSets.get_Keys() | Where-Object { $text.ParameterSets.ContainsKey($_) -or $typed.ParameterSets.ContainsKey($_) }) | Should -BeNullOrEmpty -Because $command.Name
            $where = { param($parameter) @($parameter.ParameterSets.get_Values() | ForEach-Object { '{0} {1}' -f $_.Position, $_.IsMandatory } | Sort-Object -Unique) }
            (& $where $typed) | Should -Be (& $where $text) -Because $command.Name
            @($typed.ParameterSets.get_Values() | Where-Object { -not $_.ValueFromPipeline }) | Should -BeNullOrEmpty -Because $command.Name
            @($text.ParameterSets.get_Values() | Where-Object { $_.ValueFromPipeline }) | Should -BeNullOrEmpty -Because $command.Name
            @($piped.ParameterSets.get_Values() | Where-Object { -not ($_.ValueFromPipeline -and $_.IsMandatory) }) | Should -BeNullOrEmpty -Because $command.Name
            @($piped.Attributes | Where-Object { $_ -is [System.Management.Automation.ParameterAttribute] -and -not $_.DontShow }) | Should -BeNullOrEmpty -Because $command.Name
        }
        $called = @(Get-Command -Module Trex -CommandType Cmdlet | Where-Object {
                $_.Parameters.ContainsKey('InputObject') -and $_.Parameters['InputObject'].Aliases -contains 'Input'
            } | ForEach-Object Name)
        $called | Should -BeNullOrEmpty
    }

    It 'gives each set that takes -Input the parameters a set that takes -InputObject has, as that set has them, but -PerString' {
        $common = [System.Management.Automation.PSCmdlet]::CommonParameters + [System.Management.Automation.PSCmdlet]::OptionalCommonParameters
        # A set's parameters but the ones named and the common ones, each with what binding reads of it.
        $read = {
            param($set, [string[]] $without)
            @($set.Parameters | Where-Object { $without -notcontains $_.Name -and $common -notcontains $_.Name } | ForEach-Object {
                    '{0} {1} {2} {3} {4} {5}' -f $_.Name, $_.ParameterType.FullName, $_.IsMandatory, $_.Position, $_.ValueFromPipeline, $_.ValueFromPipelineByPropertyName
                } | Sort-Object) -join '; '
        }
        $sets = 0
        foreach ($command in $script:TakingAnInput) {
            # -PerString says whether strings piped in are lines of one input, and each input piped in is one.
            $left = if ($command.Name -eq 'Select-TrexMatch') { 'InputObject', 'PerString' } else { , 'InputObject' }
            $over = @($command.ParameterSets | Where-Object { $_.Parameters.Name -contains 'InputObject' } | ForEach-Object { & $read $_ $left })
            foreach ($with in $command.ParameterSets | Where-Object { $_.Parameters.Name -contains 'Input' }) {
                $over | Should -Contain (& $read $with 'Input') -Because "$($command.Name), the set $($with.Name)"
                $sets++
            }
        }
        $sets | Should -BeGreaterOrEqual 31
    }

    It 'refuses -Inp and -Inpu, which name -Input and -InputObject alike, and -InputBytes on the seven cmdlets that take one' {
        foreach ($command in $script:TakingAnInput) {
            foreach ($short in 'Inp', 'Inpu') {
                $begun = @($command.Parameters.get_Keys() | Where-Object { $_ -like "$short*" } | Sort-Object)
                # A table handed in whole names its parameter as a script's own -Inp would.
                $named = @{ $short = 'a 1' }
                $refusal = { & $command @named } | Should -Throw -PassThru
                $refusal.FullyQualifiedErrorId | Should -BeLike 'AmbiguousParameter,*' -Because "$($command.Name) -$short"
                $possible = @([regex]::Matches($refusal.Exception.Message, '-(\w+)') | ForEach-Object { $_.Groups[1].Value } | Sort-Object)
                $possible | Should -Be $begun -Because "$($command.Name) -$short"
            }
        }
        $beginning = { param($name) @((Get-Command $name).Parameters.get_Keys() | Where-Object { $_ -like 'Inp*' } | Sort-Object) }
        foreach ($name in 'Select-TrexMatch', 'Test-TrexMatch', 'Group-TrexMatch', 'Find-TrexRecord', 'Invoke-TrexRule') {
            (& $beginning $name) | Should -Be @('Input', 'InputBytes', 'InputObject') -Because $name
        }
        # The two that rewrite a file take -InPlace as well, which -Inp named beside -InputObject
        # before there was an -Input.
        foreach ($name in 'Edit-TrexText', 'Protect-TrexText') {
            (& $beginning $name) | Should -Be @('InPlace', 'Input', 'InputBytes', 'InputObject') -Because $name
        }
        foreach ($command in $script:TakingAnInput | Where-Object { -not $_.Parameters.ContainsKey('InputBytes') }) {
            (& $beginning $command.Name) | Should -Be @('Input', 'InputObject') -Because $command.Name
        }
    }

    It 'binds a string given by position or piped in to -InputObject, and a string handed to -Input to -Input' {
        # -InputObject refuses a string that reads as an input's name and -Input holds it as any
        # other text, so what comes back tells which of the two a string reached.
        $named = "$(New-TrexInput 'a 1')"
        $named | Should -BeExactly 'Trex.Input of 3 bytes'
        { Select-TrexMatch '\N' $named -ErrorAction Stop } | Should -Throw '*-InputObject reads a string and was handed a Trex.Input*'
        { $named | Select-TrexMatch '\N' -ErrorAction Stop } | Should -Throw '*-InputObject reads a string and was handed a Trex.Input*'
        (Select-TrexMatch '\N' -Input $named).Text | Should -BeExactly '3'
        { Measure-TrexMagnitude $named -ErrorAction Stop } | Should -Throw '*-InputObject reads a string and was handed a Trex.Input*'
        { $named | Measure-TrexMagnitude -ErrorAction Stop } | Should -Throw '*-InputObject reads a string and was handed a Trex.Input*'
        Measure-TrexMagnitude -Input $named | Should -Not -BeNullOrEmpty
    }

    It 'fails on an input that was disposed' {
        $held = New-TrexInput $script:HeldText
        (Select-TrexMatch '\N' -Input $held).Count | Should -Be 7
        $held.Dispose()
        { Select-TrexMatch '\N' -Input $held -ErrorAction Stop } | Should -Throw
        { $held | Measure-TrexMagnitude -ErrorAction Stop } | Should -Throw
    }
}

Describe 'Paging' {
    BeforeAll {
        $script:Pages = Join-Path $TestDrive 'pages'
        New-Item -ItemType Directory -Path $script:Pages | Out-Null
        foreach ($name in 'a', 'b', 'c') {
            Write-TrexTestFile -Path (Join-Path $script:Pages "$name.log") -Text "$name 1`n$name 2`n"
        }
    }

    It 'Get-TrexToken pages across the strings piped in' {
        $tokens = 'one two', 'three four' | Get-TrexToken -Skip 1 -First 2
        $tokens.Text | Should -Be @('two', 'three')
    }

    It 'Get-TrexToken writes the same tokens -Skip and -First leave as Select-Object does' {
        $text = 'a b c d e f g'
        (Get-TrexToken $text -Skip 2 -First 3).Text | Should -Be ((Get-TrexToken $text | Select-Object -Skip 2 -First 3).Text)
    }

    It 'Get-TrexToken writes the total -IncludeTotalCount asks for, past the page' {
        $written = @(Get-TrexToken 'a b c d' -First 1 -IncludeTotalCount)
        $written.Count | Should -Be 2
        $written[0].Text | Should -Be 'a'
        [uint64] $written[1] | Should -Be 4
        $written[1].Accuracy | Should -Be 1.0
    }

    It 'Get-TrexFile counts -First across the files of a walk' {
        $all = @(Get-TrexFile -Path $script:Pages -Sort Path)
        $all.Count | Should -Be 3
        (Get-TrexFile -Path $script:Pages -Sort Path -Skip 1 -First 1).Path | Should -Be $all[1].Path
        [uint64] @(Get-TrexFile -Path $script:Pages -First 1 -IncludeTotalCount)[-1] | Should -Be 3
    }

    It 'Find-TrexRecord counts -First across the inputs, past each one''s -MaxCount' {
        @(Find-TrexRecord '\N' -Path $script:Pages -First 3).Count | Should -Be 3
        @(Find-TrexRecord '\N' -Path $script:Pages -MaxCount 1 -First 2).Count | Should -Be 2
        [uint64] @(Find-TrexRecord '\N' -Path $script:Pages -First 1 -IncludeTotalCount)[-1] | Should -Be 6
    }

    It 'writes nothing under -First 0 and still counts the total' {
        @(Get-TrexToken 'a b' -First 0).Count | Should -Be 0
        $written = @(Get-TrexToken 'a b' -First 0 -IncludeTotalCount)
        $written.Count | Should -Be 1
        [uint64] $written[0] | Should -Be 2
    }

    It 'Select-TrexMatch, Invoke-TrexRule and Get-TrexLine keep -First as the first lines of each input' {
        foreach ($name in 'Select-TrexMatch', 'Invoke-TrexRule', 'Get-TrexLine') {
            $command = Get-Command $name
            $command.Parameters['Head'].Aliases | Should -Contain 'First'
            $command.Parameters.ContainsKey('Skip') | Should -BeFalse
        }
    }
}

Describe 'Runspaces' {
    It 'keeps working here after parallel runspaces that imported the module close' -Skip:($PSVersionTable.PSVersion.Major -lt 7) {
        $manifest = (Get-Module Trex).Path
        $found = 1..2 | ForEach-Object -Parallel {
            Import-Module $using:manifest
            (Select-TrexMatch '\N' -InputObject "a $_").Text
        }
        ($found | Sort-Object) | Should -Be @('1', '2')
        (Select-TrexMatch '\N' -InputObject 'b 3').Text | Should -Be '3'
        Get-Module Trex | Should -Not -BeNullOrEmpty
    }
}

Describe 'Parameter names' {
    # A command's parameters are a dictionary, and a parameter named Keys or
    # Values would hide the dictionary's own Keys or Values from code that
    # lists them, as $PSBoundParameters.Values in a wrapper does.
    It 'names no parameter Keys or Values' {
        $hiding = foreach ($command in Get-Command -Module Trex -CommandType Cmdlet) {
            foreach ($name in $command.Parameters.get_Keys()) {
                if ($name -in 'Keys', 'Values') { '{0} -{1}' -f $command.Name, $name }
            }
        }
        @($hiding) | Should -BeNullOrEmpty
        $scan = Get-Command Select-TrexMatch
        @($scan.Parameters.Values).Count | Should -Be $scan.Parameters.get_Count()
    }

    # Unregister-TrexAtom -Path names files already imported, as written.
    It 'says a -Path takes wildcards wherever it expands them' {
        $unmarked = foreach ($command in Get-Command -Module Trex -CommandType Cmdlet) {
            $path = $command.Parameters['Path']
            if ($null -eq $path -or $path.ParameterType -ne [string[]] -or $command.Name -eq 'Unregister-TrexAtom') {
                continue
            }
            if (-not ($path.Attributes | Where-Object { $_ -is [System.Management.Automation.SupportsWildcardsAttribute] })) {
                $command.Name
            }
        }
        @($unmarked) | Should -BeNullOrEmpty
    }
}
