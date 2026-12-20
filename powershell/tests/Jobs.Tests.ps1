# -AsJob on Select-TrexMatch, Invoke-TrexRule, New-TrexIndex and
# Get-TrexDetection: each takes every input, starts one RustJob once its input
# ends and writes the job, whose output is what the cmdlet writes without
# -AsJob. Every case waits for the job with Wait-Job before Receive-Job, since
# Receive-Job -Wait -AutoRemoveJob races with a job that ends at once.
BeforeAll {
    . (Join-Path $PSScriptRoot 'Common.ps1')
    Import-TrexModule

    # Removes every job a case left, running or not.
    function Remove-TrexJob {
        Get-Job | Where-Object PSJobTypeName -eq 'RustJob' | Remove-Job -Force
    }

    # Waits a minute at most for $Job to end.
    function Wait-TrexJob($Job) {
        $null = Wait-Job $Job -Timeout 60
        $Job.State | Should -BeIn @('Completed', 'Failed', 'Stopped')
    }

    # A tree of three logs, each with one error line.
    function New-TrexLogTree($Name) {
        $tree = Join-Path $TestDrive $Name
        $null = New-Item -ItemType Directory -Path $tree
        foreach ($i in 1..3) {
            Write-TrexTestFile -Path (Join-Path $tree "app$i.log") -Text "ok $i`nerror $i`ndone`n"
        }
        $tree
    }
}

Describe 'Select-TrexMatch -AsJob' {
    BeforeAll {
        $tree = New-TrexLogTree 'logs'
    }

    AfterEach { Remove-TrexJob }

    It 'writes from a job what it writes in place' {
        $inPlace = Select-TrexMatch '"error"' -Path $tree | ForEach-Object { '{0}:{1}' -f (Split-Path -Leaf $_.Path), $_.LineNumber }
        $job = Select-TrexMatch '"error"' -Path $tree -AsJob
        $job.PSJobTypeName | Should -Be 'RustJob'
        $job.Name | Should -Be 'TrexMatch'
        Wait-TrexJob $job
        $job.State | Should -Be 'Completed'
        $fromJob = Receive-Job $job | ForEach-Object { '{0}:{1}' -f (Split-Path -Leaf $_.Path), $_.LineNumber }
        $fromJob | Should -Be $inPlace
        @($fromJob).Count | Should -Be 3
    }

    It 'scans the strings piped in as one input and writes their count after them' {
        $inPlace = 'a error', 'b', 'error c' | Select-TrexMatch '"error"' -Count
        $job = 'a error', 'b', 'error c' | Select-TrexMatch '"error"' -Count -AsJob
        Wait-TrexJob $job
        (Receive-Job $job).Count | Should -Be $inPlace.Count
        $inPlace.Count | Should -Be 2
    }

    It 'stores an error record the scan writes, and ends Completed' {
        $job = Select-TrexMatch '"absent"' -Path $tree -RequireMatch -AsJob
        Wait-TrexJob $job
        $job.State | Should -Be 'Completed'
        $errors = $null
        @(Receive-Job $job -ErrorAction SilentlyContinue -ErrorVariable errors).Count | Should -Be 0
        @($errors).Count | Should -Be 1
        "$($errors[0])" | Should -BeLike '*no input holds a match*'
    }

    It 'ends Stopped when Stop-Job asks, with part of what it would write' {
        # A million matches, each written as an object, take the job seconds,
        # so it is still running when Stop-Job asks 300 ms after it starts.
        $lines = [string[]]::new(1000000)
        for ($i = 0; $i -lt $lines.Length; $i++) { $lines[$i] = "error $i" }
        $job = $lines | Select-TrexMatch '"error"' -PerString -AsJob
        Start-Sleep -Milliseconds 300
        Stop-Job $job
        $job.State | Should -Be 'Stopped'
        @(Receive-Job $job).Count | Should -BeLessThan $lines.Length
    }

    It 'refuses -Follow and -Index beside -AsJob' {
        { Select-TrexMatch '"error"' -Path $tree -Follow -AsJob -ErrorAction Stop } | Should -Throw '*-AsJob takes no -Follow or -Index*'
        { Select-TrexMatch '"error"' -Path $tree -Index -AsJob -ErrorAction Stop } | Should -Throw '*-AsJob takes no -Follow or -Index*'
    }
}

Describe 'Invoke-TrexRule -AsJob' {
    BeforeAll {
        $ruleFile = Join-Path $TestDrive 'app.trex'
        $lines = @(
            'rule cardnum error "card number ending ${card:last4}" = \{card}:card'
            'fix cardnum = ****'
            'rule legacy note "a legacy call" = "legacy"'
        )
        Write-TrexTestFile -Path $ruleFile -Text (($lines -join "`n") + "`n")
        $conf = Join-Path $TestDrive 'app.conf'
        Write-TrexTestFile -Path $conf -Text "host = 10.0.0.5`npay 4111 1111 1111 1111 now`n# legacy rotate`n"
    }

    BeforeEach { Unregister-TrexAtom -All }

    AfterEach { Remove-TrexJob }

    It 'writes from a job the findings it writes in place' {
        $inPlace = Invoke-TrexRule -Path $conf -RuleFile $ruleFile | ForEach-Object { '{0}@{1}' -f $_.Rule, $_.Region.Line }
        $job = Invoke-TrexRule -Path $conf -RuleFile $ruleFile -AsJob
        $job.Name | Should -Be 'TrexRule'
        Wait-TrexJob $job
        $job.State | Should -Be 'Completed'
        Receive-Job $job | ForEach-Object { '{0}@{1}' -f $_.Rule, $_.Region.Line } | Should -Be $inPlace
        $inPlace | Should -Be @('cardnum@2', 'legacy@3')
    }

    It 'shows the fixes as a diff from a job, and refuses -Fix without -Diff' {
        $inPlace = Invoke-TrexRule -Path $conf -RuleFile $ruleFile -Diff
        $job = Invoke-TrexRule -Path $conf -RuleFile $ruleFile -Diff -AsJob
        Wait-TrexJob $job
        Receive-Job $job | Should -Be $inPlace
        "$inPlace" | Should -BeLike '*4111 1111 1111 1111*'
        { Invoke-TrexRule -Path $conf -RuleFile $ruleFile -Fix -AsJob -ErrorAction Stop } | Should -Throw '*no -Fix without -Diff*'
        Get-Content -LiteralPath $conf -Raw | Should -BeLike '*4111 1111 1111 1111*'
    }
}

Describe 'New-TrexIndex -AsJob' {
    AfterEach { Remove-TrexJob }

    It 'writes the index from a job once it is confirmed' {
        $tree = New-TrexLogTree 'indexed'
        $job = New-TrexIndex $tree -AsJob
        $job.Name | Should -Be 'TrexIndex'
        Wait-TrexJob $job
        $job.State | Should -Be 'Completed'
        (Receive-Job $job).Files | Should -Be 3
        (Get-TrexIndex $tree).Files | Should -Be 3
    }

    It 'starts no job where -WhatIf confirms no tree' {
        $tree = New-TrexLogTree 'unindexed'
        New-TrexIndex $tree -AsJob -WhatIf | Should -BeNullOrEmpty
        { Get-TrexIndex $tree -ErrorAction Stop } | Should -Throw '*holds no index*'
    }
}

Describe 'Get-TrexDetection -AsJob' {
    AfterEach { Remove-TrexJob }

    It 'detects from a job what it detects in place' {
        $tree = New-TrexLogTree 'detected'
        $inPlace = Get-TrexDetection -Path $tree | ForEach-Object { '{0}={1}' -f (Split-Path -Leaf $_.Path), $_.Types[0].Name }
        $job = Get-TrexDetection -Path $tree -AsJob
        $job.Name | Should -Be 'TrexDetection'
        Wait-TrexJob $job
        $job.State | Should -Be 'Completed'
        Receive-Job $job | ForEach-Object { '{0}={1}' -f (Split-Path -Leaf $_.Path), $_.Types[0].Name } | Should -Be $inPlace
        @($inPlace).Count | Should -Be 3
    }

    It 'detects the strings piped in, each on its own' {
        $inPlace = 'TTEuNSAtLjU=', '{"a": 1}' | Get-TrexDetection | ForEach-Object { $_.Types[0].Name }
        $job = 'TTEuNSAtLjU=', '{"a": 1}' | Get-TrexDetection -AsJob
        Wait-TrexJob $job
        Receive-Job $job | ForEach-Object { $_.Types[0].Name } | Should -Be $inPlace
        @($inPlace).Count | Should -Be 2
    }
}
