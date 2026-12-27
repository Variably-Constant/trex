BeforeAll {
    . (Join-Path $PSScriptRoot 'Common.ps1')
    Import-TrexModule
}

AfterAll {
    Set-TrexClock -SystemClock -TimeZoneOffset '00:00' -DateOrder DayFirst -Confirm:$false
    Set-TrexLatticeMemory -Share 16 -Confirm:$false
}

Describe 'The clock' {
    It 'fixes now, and a typed predicate reads it' {
        Set-TrexClock -Now ([DateTimeOffset]::new(2026, 9, 27, 0, 0, 0, [TimeSpan]::Zero)) -Confirm:$false
        $clock = Get-TrexClock
        $clock.Fixed | Should -BeTrue
        $clock.Now.UtcDateTime | Should -Be ([datetime]::new(2026, 9, 27, 0, 0, 0, [DateTimeKind]::Utc))
        Test-TrexMatch '\T{age<24h}' 'at 2026-09-26T12:00:00Z' | Should -BeTrue
        Test-TrexMatch '\T{age<24h}' 'at 2026-09-20T12:00:00Z' | Should -BeFalse
    }

    It 'returns to the system clock' {
        Set-TrexClock -SystemClock -Confirm:$false
        (Get-TrexClock).Fixed | Should -BeFalse
    }

    It 'sets the zone offset and the date order' {
        $clock = Set-TrexClock -TimeZoneOffset '-04:00' -DateOrder MonthFirst -PassThru -Confirm:$false
        $clock.TimeZoneOffset | Should -Be ([TimeSpan]::FromHours(-4))
        $clock.DateOrder | Should -Be ([Trex.DateOrder]::MonthFirst)
    }
}

Describe 'Get-TrexInfo' {
    It 'writes the engine version' {
        (Get-TrexInfo).Version | Should -Match '^\d+\.\d+\.\d+'
    }
}

Describe 'The variables of the environment' {
    It 'fail the import where <Name> has a value it does not take' -ForEach @(
        @{ Name = 'TREX_CPU_MAX'; Value = 'fast'; Words = 'TREX_CPU_MAX is "fast"; it takes scalar*' }
        @{ Name = 'TREX_CPU_EXTRAS'; Value = 'some'; Words = 'TREX_CPU_EXTRAS is "some"; it takes none or native' }
        @{ Name = 'TREX_LATTICE_MEMORY'; Value = 'lots'; Words = 'TREX_LATTICE_MEMORY: "lots" is not a size; it takes a size such as 2GB*' }
    ) {
        $child = @'
try {
    Import-Module (Join-Path $env:PWRS_MODULE 'Trex.psd1') -ErrorAction Stop
    'imported'
} catch {
    '{0}|{1}' -f ($_.FullyQualifiedErrorId -split ',')[0], $_.Exception.Message
}
'@
        $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($child))
        $start = [System.Diagnostics.ProcessStartInfo]::new((Get-Process -Id $PID).Path, "-NoProfile -NonInteractive -EncodedCommand $encoded")
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        $start.RedirectStandardOutput = $true
        $start.EnvironmentVariables[$Name] = $Value
        $shell = [System.Diagnostics.Process]::Start($start)
        $lines = @($shell.StandardOutput.ReadToEnd() -split "`r?`n" | Where-Object { $_ })
        $shell.WaitForExit()
        $lines.Count | Should -Be 1
        $id, $message = $lines[0] -split '\|', 2
        $id | Should -BeExactly 'TrexVariable'
        $message | Should -BeLike $Words
    }
}

Describe 'The lattice memory' {
    It 'takes a size or a share' {
        { Set-TrexLatticeMemory -Bytes 4GB -Confirm:$false } | Should -Not -Throw
        { Set-TrexLatticeMemory -Bytes 0 -Confirm:$false } | Should -Not -Throw
        { Set-TrexLatticeMemory -Share 16 -Confirm:$false } | Should -Not -Throw
    }

    It 'refuses both, neither, and a share of no parts, naming why' {
        { Set-TrexLatticeMemory -Bytes 1MB -Share 16 -Confirm:$false } | Should -Throw '*give one*'
        { Set-TrexLatticeMemory -Confirm:$false } | Should -Throw '*-Bytes or -Share*'
        { Set-TrexLatticeMemory -Share 0 -Confirm:$false } | Should -Throw '*one part or more*'
    }

    It 'leaves a scan finding what it found' {
        Set-TrexLatticeMemory -Bytes 0 -Confirm:$false
        $none = @(Select-TrexMatch '\N' -InputObject 'a 1 b 22 c 333').Count
        Set-TrexLatticeMemory -Share 16 -Confirm:$false
        @(Select-TrexMatch '\N' -InputObject 'a 1 b 22 c 333').Count | Should -Be $none
        $none | Should -Be 3
    }
}
