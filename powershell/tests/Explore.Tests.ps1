BeforeAll {
    . (Join-Path $PSScriptRoot 'Common.ps1')
    Import-TrexModule
    # The test corpus: the folder TREX_CORPUS names, as the Rust suites read
    # it, else target\corpus in this checkout.
    $Corpus = if ($env:TREX_CORPUS) { $env:TREX_CORPUS } else { Join-Path $PSScriptRoot '..\..\target\corpus' }
}

Describe 'Get-TrexToken' {
    It 'writes each significant token with its kind and value' {
        $toks = Get-TrexToken 'retry 3 times in 1500ms'
        $toks.Kind | Should -Be @('word', 'number', 'word', 'word', 'duration')
        $toks[1].Value | Should -Be 3
        $toks[4].Value | Should -BeOfType ([TimeSpan])
        $toks[4].Value.TotalMilliseconds | Should -Be 1500
    }

    It 'names a declared shape by its name' {
        Unregister-TrexAtom -All
        Register-TrexAtom ticket -Shape '[A-Z]{2,4}-\d{1,4}'
        (Get-TrexToken 'see AB-12').Kind | Should -Be @('word', 'ticket')
        Unregister-TrexAtom -All
    }

    It 'writes the whitespace with -IncludeWhitespace' {
        (Get-TrexToken 'a b' -IncludeWhitespace).Count | Should -Be 3
    }

    It 'passes over a binary file unless -Binary asks for it, warning of one named outright' {
        $dir = Join-Path $TestDrive 'tokens'
        New-Item -ItemType Directory -Path $dir | Out-Null
        $bin = Join-Path $dir 'd.bin'
        [System.IO.File]::WriteAllBytes($bin, [byte[]](0x78, 0x20, 0x33, 0x00, 0x0A))
        @(Get-TrexToken -Path $bin -WarningVariable said -WarningAction SilentlyContinue).Count | Should -Be 0
        "$said" | Should -BeLike '*d.bin reads as binary data, which holds a NUL byte; -Binary reads it'
        (Get-TrexToken -Path $bin -Binary)[0..1].Kind | Should -Be @('word', 'number')
        @(Get-TrexToken -Path $dir -WarningVariable quiet -WarningAction SilentlyContinue).Count | Should -Be 0
        $quiet | Should -BeNullOrEmpty
    }

    It 'reads the input through a lens with -Lens, the positions in the text its cut read' {
        $toks = Get-TrexToken 'TTEuNSAtLjU=' -Lens 'base64? compress'
        $toks.Text | Should -Be @('M', '1.5', '-.5')
        $toks.Start | Should -Be @(0, 1, 5)
        (Get-TrexToken 'M628.24 5.68c-.6' -Lens compress).Text | Should -Be @('M', '628.24', '5.68', 'c', '-.6')
        $dir = Join-Path $TestDrive 'lens'
        New-Item -ItemType Directory -Path $dir | Out-Null
        $file = Join-Path $dir 'p.b64'
        [System.IO.File]::WriteAllText($file, "TTEuNSAtLjU=`n")
        (Get-TrexToken -Path $file -Lens 'base64? compress').Text | Should -Be @('M', '1.5', '-.5')
        $lib = New-TrexLibrary
        Register-TrexAtom swatch -Shape '#\h{6}' -Library $lib
        (Get-TrexToken 'fill #6e2b0f' -Lens compress -Library $lib).Kind | Should -Be @('word', 'swatch')
    }

    It 'refuses a lens it does not know, and warns when a lens cannot read the input' {
        { Get-TrexToken 'x' -Lens gzipped -ErrorAction Stop } | Should -Throw '*there is no lens named gzipped*'
        $toks = Get-TrexToken 'a-b c' -Lens base64 -WarningVariable said -WarningAction SilentlyContinue
        "$said" | Should -Be '-Lens base64: no way through the lens expression reads this input: base64: not a base64 payload: a character outside the alphabet, or a length no payload has, so the input is read through detection'
        $toks.Text | Should -Be @('a', '-', 'b', 'c')
    }

    It 'raises what stops a reading by its kind: a setting it does not take as an ArgumentException, a spill store or memory the system refused as an IOException or an InsufficientMemoryException' {
        # Each case runs in a PowerShell of its own, so a setting or a memory
        # bound reaches that process alone. The child writes one line: the
        # exception's type, the record's category and id, and the message.
        $child = @'
Import-Module (Join-Path $env:PWRS_MODULE 'Trex.psd1')
$text = '{"a": [1, 2], "b": "x"}'
if ($env:TREX_REFUSAL_ZEROS) {
    # The gzip as base64 text, a string input that detection reads through
    # base64 and then gzip, bounded to 512 MB past the memory this process uses.
    $text = [Convert]::ToBase64String([System.IO.File]::ReadAllBytes($env:TREX_REFUSAL_ZEROS))
    Add-Type -TypeDefinition @"
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
public static class TrexRefusalBound {
    [StructLayout(LayoutKind.Sequential)] struct Basic { public long PerProcessUserTimeLimit; public long PerJobUserTimeLimit; public uint LimitFlags; public UIntPtr MinimumWorkingSetSize; public UIntPtr MaximumWorkingSetSize; public uint ActiveProcessLimit; public UIntPtr Affinity; public uint PriorityClass; public uint SchedulingClass; }
    [StructLayout(LayoutKind.Sequential)] struct Counters { public ulong Reads; public ulong Writes; public ulong Others; public ulong ReadBytes; public ulong WriteBytes; public ulong OtherBytes; }
    [StructLayout(LayoutKind.Sequential)] struct Extended { public Basic Limits; public Counters Io; public UIntPtr ProcessMemoryLimit; public UIntPtr JobMemoryLimit; public UIntPtr PeakProcessMemoryUsed; public UIntPtr PeakJobMemoryUsed; }
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern IntPtr CreateJobObjectW(IntPtr attributes, string name);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool SetInformationJobObject(IntPtr job, int kind, ref Extended info, uint size);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
    [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
    public static void Bound(long more) {
        long held = System.Diagnostics.Process.GetCurrentProcess().PrivateMemorySize64;
        IntPtr job = CreateJobObjectW(IntPtr.Zero, null);
        if (job == IntPtr.Zero) throw new Win32Exception();
        Extended limits = new Extended();
        limits.Limits.LimitFlags = 0x100;
        limits.ProcessMemoryLimit = new UIntPtr((ulong)(held + more));
        if (!SetInformationJobObject(job, 9, ref limits, (uint)Marshal.SizeOf(typeof(Extended)))) throw new Win32Exception();
        if (!AssignProcessToJobObject(job, GetCurrentProcess())) throw new Win32Exception();
    }
}
"@
    [TrexRefusalBound]::Bound(512MB)
}
try {
    $null = Get-TrexToken $text -ErrorAction Stop
    'none'
} catch {
    '{0}|{1}|{2}|{3}' -f $_.Exception.GetType().FullName, $_.CategoryInfo.Category, ($_.FullyQualifiedErrorId -split ',')[0], $_.Exception.Message
}
'@
        $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($child))
        $run = {
            param([hashtable] $Settings)
            $start = [System.Diagnostics.ProcessStartInfo]::new((Get-Process -Id $PID).Path, "-NoProfile -NonInteractive -EncodedCommand $encoded")
            $start.UseShellExecute = $false
            $start.CreateNoWindow = $true
            $start.RedirectStandardInput = $true
            $start.RedirectStandardOutput = $true
            $start.RedirectStandardError = $true
            foreach ($name in $Settings.Keys) {
                $start.EnvironmentVariables[$name] = $Settings[$name]
            }
            $shell = [System.Diagnostics.Process]::Start($start)
            $shell.StandardInput.Close()
            $out = $shell.StandardOutput.ReadToEndAsync()
            $err = $shell.StandardError.ReadToEndAsync()
            if (-not $shell.WaitForExit(300000)) {
                $shell.Kill()
                throw "the PowerShell started with $($Settings.Keys -join ' and ') set did not end within five minutes, and was stopped"
            }
            $lines = @($out.Result -split "`r?`n" | Where-Object { $_ })
            if ($lines.Count -eq 0) {
                throw "the PowerShell started with $($Settings.Keys -join ' and ') set wrote nothing and ended with $($shell.ExitCode): $($err.Result)"
            }
            $lines[-1] -split '\|', 4
        }

        $type, $category, $id, $words = & $run @{ TREX_SPILL = 'sometimes' }
        $type | Should -BeExactly 'System.ArgumentException'
        $category | Should -BeExactly 'InvalidArgument'
        $id | Should -BeExactly 'TrexLens'
        $words | Should -BeLike '*TREX_SPILL is sometimes, and the one value it takes is always*'

        $missing = Join-Path $TestDrive 'missing'
        $type, $category, $id, $words = & $run @{ TREX_SPILL = 'always'; TREX_SPILL_DIR = $missing }
        $type | Should -BeExactly 'System.IO.IOException'
        $category | Should -BeExactly 'ResourceUnavailable'
        $id | Should -BeExactly 'TrexLens'
        $words.StartsWith('no way through the lens expression reads this input: ') | Should -BeTrue
        $words.Contains("the system refused the spill store at $missing") | Should -BeTrue
        Test-Path -LiteralPath $missing | Should -BeFalse

        # A gigabyte of zero bytes in a megabyte of gzip, read under a job
        # object's memory limit, which Windows alone has.
        if ($PSVersionTable.PSEdition -eq 'Desktop' -or $IsWindows) {
            $zeros = Join-Path $TestDrive 'zeros.gz'
            $file = [System.IO.File]::Create($zeros)
            $packer = [System.IO.Compression.GZipStream]::new($file, [System.IO.Compression.CompressionLevel]::Optimal)
            $block = [byte[]]::new(1MB)
            for ($i = 0; $i -lt 1024; $i++) {
                $packer.Write($block, 0, $block.Length)
            }
            $packer.Dispose()
            $type, $category, $id, $words = & $run @{ TREX_REFUSAL_ZEROS = $zeros }
            $type | Should -BeExactly 'System.InsufficientMemoryException'
            $category | Should -BeExactly 'ResourceUnavailable'
            $id | Should -BeExactly 'TrexLens'
            $words | Should -BeLike '*the system refused * bytes of memory*'
        }
    }

    It 'reads the input through detection when given no lens, naming its lenses under -Verbose' {
        $all = Get-TrexToken 'TTEuNSAtLjU=' -Verbose 4>&1
        $notes = @($all | Where-Object { $_ -is [System.Management.Automation.VerboseRecord] })
        $toks = @($all | Where-Object { $_ -isnot [System.Management.Automation.VerboseRecord] })
        $toks.Text | Should -Be @('M1', '.', '5', '-', '.', '5')
        # Each token gives its span in the input: a decoded byte comes from
        # the two base64 characters holding its bits.
        $toks.SourceStart | Should -Be @(0, 2, 4, 6, 8, 9)
        $toks.SourceLength | Should -Be @(3, 2, 2, 2, 2, 2)
        "$($notes.Message)" | Should -Be 'detection read the input through base64'
        @(Get-TrexToken 'TTEuNSAtLjU=' 4>&1 | Where-Object { $_ -is [System.Management.Automation.VerboseRecord] }).Count | Should -Be 0
        (Get-TrexToken 'TTEuNSAtLjU=' -Lens standard).Text | Should -Be @('TTEuNSAtLjU', '=')
        $dir = Join-Path $TestDrive 'detect'
        New-Item -ItemType Directory -Path $dir | Out-Null
        # UTF-16 with no byte order mark holds NUL bytes, and reads as text,
        # here a table the csv cut reads after the text lens.
        $csv = Join-Path $dir 'hosts.csv'
        [System.IO.File]::WriteAllBytes($csv, [System.Text.Encoding]::Unicode.GetBytes("id,host`n1,a`n"))
        $csvTokens = @(Get-TrexToken -Path $csv)
        $csvTokens.Kind | Should -Be @('name', 'name', 'string', 'number', 'string', 'word')
        $csvTokens.Text | Should -Be @('id', 'host', '1', '1', 'a', 'a')
        # A file's own spans count its bytes, two for each UTF-16 character.
        $csvTokens[0..2].SourceStart | Should -Be @(0, 6, 16)
        $csvTokens[0..2].SourceLength | Should -Be @(4, 8, 2)
        # An archive is read as its members, so an empty one lists no token
        # and says nothing.
        $zip = Join-Path $dir 'empty.zip'
        [System.IO.File]::WriteAllBytes($zip, [byte[]](@(0x50, 0x4B, 0x05, 0x06) + @(0) * 18))
        @(Get-TrexToken -Path $zip -WarningVariable zipped -WarningAction SilentlyContinue).Count | Should -Be 0
        "$zipped" | Should -Be ''
        # A file named outright whose bytes, as the cut reads them, hold a NUL
        # is named in a warning with the format detection names.
        $png = Join-Path $dir 'dot.b64'
        [System.IO.File]::WriteAllText($png, "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVQI12P4z8AAAAMBAQAYHY2wAAAAAElFTkSuQmCC`n")
        @(Get-TrexToken -Path $png -WarningVariable pictured -WarningAction SilentlyContinue).Count | Should -Be 0
        "$pictured" | Should -BeLike '*dot.b64 reads as a PNG image, which holds a NUL byte; -Binary reads it'
        # A walk passes over both without a word.
        (Get-TrexToken -Path $dir -WarningVariable walked -WarningAction SilentlyContinue).Text | Should -Be @('id', 'host', '1', '1', 'a', 'a')
        $walked | Should -BeNullOrEmpty
    }

    It 'reads machine code through the instructions cut, and a member path names a member of a container' {
        $dir = Join-Path $TestDrive 'code'
        New-Item -ItemType Directory -Path $dir | Out-Null
        # Machine code reads as one token an instruction, its Value the
        # mnemonic with its numbers.
        $code = Join-Path $dir 'code.bin'
        [System.IO.File]::WriteAllBytes($code, [byte[]](0x55, 0x48, 0x89, 0xE5, 0x48, 0x83, 0xEC, 0x20, 0xC3))
        $toks = Get-TrexToken -Path $code -Lens 'instructions{arch=x86-64}'
        $toks.Kind | Should -Be @('instruction', 'instruction', 'instruction', 'instruction')
        $toks.Value | Should -Be @('push', 'mov', 'sub imm=0x20', 'ret')
        $toks.Member | Should -Be @('', '', '', '')
        $arm = Join-Path $dir 'arm.bin'
        [System.IO.File]::WriteAllBytes($arm, [byte[]](0xC0, 0x03, 0x5F, 0xD6))
        (Get-TrexToken -Path $arm -Lens 'instructions{arch=arm64}').Value | Should -Be @('ret')
        # A path naming a member of a container reads that member, each
        # token naming it; the container itself reads as every member; a
        # member it does not have is refused naming the ones it has.
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $zip = Join-Path $dir 'bundle.zip'
        $archive = [System.IO.Compression.ZipFile]::Open($zip, [System.IO.Compression.ZipArchiveMode]::Create)
        $writer = [System.IO.StreamWriter]::new($archive.CreateEntry('docs/a.txt').Open())
        $writer.Write("hello 7`n")
        $writer.Dispose()
        $archive.Dispose()
        $toks = Get-TrexToken -Path "$zip/docs/a.txt"
        $toks.Text | Should -Be @('hello', '7')
        $toks.Member | Should -Be @('docs/a.txt', 'docs/a.txt')
        (Get-TrexToken -Path $zip).Text | Should -Be @('hello', '7')
        { Get-TrexToken -Path "$zip/docs/b.txt" -ErrorAction Stop } | Should -Throw '*no member docs/b.txt; its members are docs/a.txt*'
    }

    It 'reads a database as its tables, each token in its row and column, and -Super lists the units' {
        # The corpus's Chinook database, fetched by tools/fetch_corpus.py;
        # absent, the test fails naming the step rather than passing over it.
        $db = Join-Path $Corpus 'chinook-v1.4.5\Chinook_Sqlite.sqlite'
        if (-not (Test-Path $db)) { throw "$db is absent: run python tools/fetch_corpus.py" }
        $toks = Get-TrexToken -Path "$db/Artist"
        $toks[0].Kind | Should -Be 'rowid'
        $toks[0].Value | Should -Be 1
        $toks[0].Row | Should -Be '1'
        $toks[0].Column | Should -Be ''
        $toks[2].Kind | Should -Be 'text'
        $toks[2].Value | Should -Be 'AC/DC'
        $toks[2].Column | Should -Be 'Name'
        $toks[2].Member | Should -Be 'Artist'
        $toks[3].Text | Should -Be 'AC'
        $units = Get-TrexToken -Path "$db/Artist" -Super
        $units[0].Layer | Should -Be 'supertokens'
        $units[0].Role | Should -Be 'row'
        $units[0].Fields['rowid'] | Should -Be '1'
        $units[0].Fields['cells'] | Should -Be '2'
        $name = @($units | Where-Object { $_.Role -eq 'cell' -and $_.Fields['column'] -eq 'Name' })
        $name[0].Fields['value'] | Should -Be '"AC/DC"'
        ($units.Role | Sort-Object -Unique) | Should -Contain 'page'
        ($units.Role | Sort-Object -Unique) | Should -Contain 'subtree'
        # The database itself lists every member's tokens, each naming its
        # table.
        $members = (Get-TrexToken -Path $db).Member | Sort-Object -Unique
        $members | Should -Contain 'sqlite_schema'
        $members | Should -Contain 'Album'
    }

    It 'reads a MIDI file as its events with their track, tick and time, and -Super lists the bars, beats, chords and notes' {
        # The corpus's Mutopia prelude, fetched by tools/fetch_corpus.py;
        # absent, the test fails naming the step rather than passing over it.
        $mid = Join-Path $Corpus 'mutopia-bwv846-5\wtk1-prelude1.mid'
        if (-not (Test-Path $mid)) { throw "$mid is absent: run python tools/fetch_corpus.py" }
        $toks = Get-TrexToken -Path $mid
        $toks[0].Kind | Should -Be 'track_name'
        $toks[0].Value | Should -Be 'control track'
        $toks[0].Fields['track'] | Should -Be 1
        $toks[0].Fields['len'] | Should -Be 13
        $toks[0].Fields['time'] | Should -Be 0
        $toks[1].Kind | Should -Be 'word'
        $toks[1].Text | Should -Be 'control'
        $toks[1].Fields['track'] | Should -Be 1
        $tempo = @($toks | Where-Object Kind -eq 'tempo')[0]
        $tempo.Value | Should -Be 60
        $tempo.Fields['tempo'] | Should -Be 1000000
        $note = @($toks | Where-Object Kind -eq 'note_on')[0]
        @($note.Fields.Keys) | Should -Be @('track', 'channel', 'pitch', 'velocity', 'tick', 'time')
        $units = Get-TrexToken -Path $mid -Super
        $units[0].Layer | Should -Be 'supertokens'
        $units[0].Role | Should -Be 'measure'
        $units[0].Fields['number'] | Should -Be '1'
        $units[0].Fields['meter'] | Should -Be '4/4'
        ($units.Role | Sort-Object -Unique) | Should -Contain 'chord'
        ($units.Role | Sort-Object -Unique) | Should -Contain 'note'
        # A track as a member, by its number and by its name.
        @(Get-TrexToken -Path "$mid/2" | ForEach-Object { $_.Fields['track'] } | Sort-Object -Unique) | Should -Be @(2)
        @(Get-TrexToken -Path "$mid/upper:" | ForEach-Object { $_.Fields['track'] } | Sort-Object -Unique) | Should -Be @(3)
        (Get-TrexToken 'retry 3')[0].Fields.Count | Should -Be 0
    }

    It 'reads a JSON text as its values, each with its path, and -Super lists the objects, arrays and members' {
        $dir = Join-Path $TestDrive 'json'
        New-Item -ItemType Directory -Path $dir | Out-Null
        $data = Join-Path $dir 'data.json'
        [System.IO.File]::WriteAllText($data, '{"user": {"name": "alice smith", "tags": ["a", "b"], "age": 30, "ok": true, "x": null}}')
        # One token a value or a member's name, a string's words after its
        # head, each with its path.
        $toks = Get-TrexToken -Path $data
        $toks[0].Kind | Should -Be 'name'
        $toks[0].Value | Should -Be 'user'
        $toks[0].Path | Should -Be '/user'
        $toks[2].Kind | Should -Be 'string'
        $toks[2].Value | Should -Be 'alice smith'
        $toks[2].Path | Should -Be '/user/name'
        $toks[3].Kind | Should -Be 'word'
        $toks[3].Text | Should -Be 'alice'
        $toks[3].Path | Should -Be '/user/name'
        $age = @($toks | Where-Object Kind -eq 'number')[0]
        $age.Value | Should -Be 30
        $age.Path | Should -Be '/user/age'
        @($toks | Where-Object Kind -eq 'boolean')[0].Path | Should -Be '/user/ok'
        @($toks | Where-Object Kind -eq 'null')[0].Path | Should -Be '/user/x'
        $units = Get-TrexToken -Path $data -Super
        $units[0].Layer | Should -Be 'supertokens'
        $units[0].Role | Should -Be 'object'
        $units[0].Fields['keys'] | Should -Be '1'
        $member = @($units | Where-Object { $_.Role -eq 'member' -and $_.Fields['name'] -eq 'name' })
        $member[0].Fields['path'] | Should -Be '/user/name'
        $member[0].Fields['type'] | Should -Be 'string'
        ($units.Role | Sort-Object -Unique) | Should -Contain 'array'
        # One record a line: each path is led by its line.
        $lines = Join-Path $dir 'data.jsonl'
        [System.IO.File]::WriteAllText($lines, "{`"id`": 1}`n{`"id`": 2}`n")
        (Get-TrexToken -Path $lines).Path | Should -Be @('/1/id', '/1/id', '/2/id', '/2/id')
        # A line that is not a JSON text, as a log cut short ends with, is a
        # record of its own read as text, its tokens the standard cut's.
        $cut = Join-Path $dir 'cut.jsonl'
        [System.IO.File]::WriteAllText($cut, "{`"id`": 1}`n{`"id`": 2}`n{`"id`": 3, `"na")
        $last = @(Get-TrexToken -Path $cut -Lens jsonl)[-1]
        $last.Kind | Should -Be 'word'
        $last.Text | Should -Be 'na'
        $last.Path | Should -Be '/3'
        $record = @(Get-TrexToken -Path $cut -Lens jsonl -Super | Where-Object Role -eq 'record')[-1]
        $record.Fields['type'] | Should -Be 'text'
        $record.Fields['path'] | Should -Be '/3'
        (Get-TrexToken 'retry 3')[0].Path | Should -Be ''
    }

    It 'reads a table as records of members, each field at its row and column path' {
        $dir = Join-Path $TestDrive 'csv'
        New-Item -ItemType Directory -Path $dir | Out-Null
        $data = Join-Path $dir 'people.csv'
        [System.IO.File]::WriteAllText($data, "id,name,email`n1,alice,alice@example.org`n2,bob,bob@example.org`n")
        # A header field is a name and any other field a string with its
        # words after it, each at its row and column, the header as row 1.
        $toks = Get-TrexToken -Path $data
        $toks[0].Kind | Should -Be 'name'
        $toks[0].Path | Should -Be '/1/id'
        $toks[3].Kind | Should -Be 'string'
        $toks[3].Value | Should -Be '1'
        $toks[3].Path | Should -Be '/2/id'
        @($toks | Where-Object Kind -eq 'email').Path | Should -Be @('/2/email', '/3/email')
        $records = @(Get-TrexToken -Path $data -Super | Where-Object Role -eq 'record')
        $records.Count | Should -Be 2
        $records[1].Fields['path'] | Should -Be '/3'
        (Get-TrexDetection -Path $data).Types[0].Fields['header'] | Should -Be $true
    }

    It 'reads an XML document as records of members, each value at its XPath and each entity reference kept as written' {
        $dir = Join-Path $TestDrive 'xml'
        New-Item -ItemType Directory -Path $dir | Out-Null
        $data = Join-Path $dir 'catalog.xml'
        [System.IO.File]::WriteAllText($data, "<!DOCTYPE c [<!ENTITY e 'two words'>]><c><b id='&e;'>x</b><b/><!--note--></c>")
        # A name for each start tag and attribute, an end tag's name of its
        # own kind, a string head for each value, an entity's reference kept
        # as written and a token of its own whose value is the entity's name, each at
        # its XPath; a warning names the entity with the bytes its text would
        # take.
        $toks = Get-TrexToken -Path $data -WarningVariable said -WarningAction SilentlyContinue
        $names = @($toks | Where-Object Kind -eq 'name')
        $names.Value | Should -Be @('c', 'b', 'id', 'b')
        $names.Path | Should -Be @('/c', '/c/b[1]', '/c/b[1]/@id', '/c/b[2]')
        $strings = @($toks | Where-Object Kind -eq 'string')
        $strings.Value | Should -Be @('&e;', 'x')
        $strings.Path | Should -Be @('/c/b[1]/@id', '/c/b[1]/text()')
        $reference = @($toks | Where-Object Kind -eq 'reference')
        $reference.Count | Should -Be 1
        $reference[0].Value | Should -Be 'e'
        $reference[0].Path | Should -Be '/c/b[1]/@id'
        @($toks | Where-Object Kind -eq 'endtag').Path | Should -Be @('/c/b[1]', '/c')
        $comment = @($toks | Where-Object Kind -eq 'comment')[0]
        $comment.Value | Should -Be 'note'
        $comment.Path | Should -Be '/c/comment()'
        @($said).Count | Should -Be 1
        "$said" | Should -BeLike '*catalog.xml: the entity &e; is kept as written; replaced, it would take 9 bytes'
        $units = @(Get-TrexToken -Path $data -Super -WarningAction SilentlyContinue)
        $records = @($units | Where-Object Role -eq 'record')
        $records.Count | Should -Be 3
        $records[0].Fields['name'] | Should -Be 'c'
        $records[0].Fields['len'] | Should -Be '2'
        $kept = @($units | Where-Object Role -eq 'reference')
        $kept.Count | Should -Be 1
        $kept[0].Fields['name'] | Should -Be 'e'
        $kept[0].Fields['replaced'] | Should -Be '9'
        (Get-TrexDetection -Path $data).Types[0].Name | Should -Be 'xml'
    }

    It 'reads an XML entity whose text is outside the file as written, and names it in a warning' {
        $dir = Join-Path $TestDrive 'xml-entity'
        New-Item -ItemType Directory -Path $dir | Out-Null
        $data = Join-Path $dir 'page.xml'
        [System.IO.File]::WriteAllText($data, "<!DOCTYPE p SYSTEM 'p.dtd'><p>&nbsp;</p>")
        $toks = Get-TrexToken -Path $data -WarningVariable said -WarningAction SilentlyContinue
        @($toks | Where-Object Kind -eq 'string').Count | Should -Be 0
        $reference = @($toks | Where-Object Kind -eq 'reference')
        $reference.Value | Should -Be 'nbsp'
        $reference.Path | Should -Be '/p/reference()'
        @($said).Count | Should -Be 1
        "$said" | Should -BeLike '*page.xml: the entity &nbsp; is declared nowhere TREX reads, so its references are kept as written'
    }

    It 'reads a YAML stream as documents of members, each value at its path and a trailing comment in its mapping' {
        $dir = Join-Path $TestDrive 'yaml'
        New-Item -ItemType Directory -Path $dir | Out-Null
        $data = Join-Path $dir 'config.yaml'
        [System.IO.File]::WriteAllText($data, "a: x y`nb: &n 1`nc: *n`nd: !!str 2 # c`n---`n- z`n")
        # A key's name, a head for each value, an anchor by its name, an alias
        # by the anchor it names and a tag as it resolves, each at its path,
        # led by its document's number.
        $toks = Get-TrexToken -Path $data
        $names = @($toks | Where-Object Kind -eq 'name')
        $names.Value | Should -Be @('a', 'b', 'c', 'd')
        $names.Path | Should -Be @('/0/a', '/0/b', '/0/c', '/0/d')
        $strings = @($toks | Where-Object Kind -eq 'string')
        $strings.Value | Should -Be @('x y', '2', 'z')
        $strings.Path | Should -Be @('/0/a', '/0/d', '/1/0')
        @($toks | Where-Object Kind -eq 'anchor')[0].Value | Should -Be 'n'
        @($toks | Where-Object Kind -eq 'alias')[0].Path | Should -Be '/0/c'
        @($toks | Where-Object Kind -eq 'tag')[0].Value | Should -Be 'tag:yaml.org,2002:str'
        @($toks | Where-Object Kind -eq 'comment')[0].Path | Should -Be '/0'
        $records = @(Get-TrexToken -Path $data -Super | Where-Object Role -eq 'record')
        $records.Count | Should -Be 2
        $records[0].Fields['tail'] | Should -Be '4'
        $records[1].Fields['line'] | Should -Be '5'
        (Get-TrexDetection -Path $data).Types[0].Name | Should -Be 'yaml'
    }

    It 'reads a mesh as its values, and -Super lists its faces and vertices with their fields by name' {
        $dir = Join-Path $TestDrive 'mesh'
        New-Item -ItemType Directory -Path $dir | Out-Null
        $ply = Join-Path $dir 'tri.ply'
        [System.IO.File]::WriteAllText($ply, "ply`nformat ascii 1.0`nelement vertex 3`nproperty float x`nproperty float y`nproperty float z`nproperty uchar red`nelement face 1`nproperty list uchar int vertex_indices`nend_header`n0 0 0 255`n1 0 0 0`n0 1 0 9`n3 0 1 2`n")
        # A PLY's records are its units, each read by its properties' names.
        $units = @(Get-TrexToken -Path $ply -Super)
        $units.Role | Should -Be @('vertex', 'vertex', 'vertex', 'face')
        $units[2].Fields['red'] | Should -Be '9'
        $units[3].Fields['corners'] | Should -Be '3'
        $found = (Get-TrexDetection -Path $ply).Types[0]
        @($found.Name, $found.Category, $found.Lens) | Should -Be @('ply', 'model', 'ply')
        $found.Fields['vertices'] | Should -Be 3
        # A binary STL's numbers are values, its facet a unit with its corners
        # as a layer of vertices.
        $stl = Join-Path $dir 'facet.stl'
        $bytes = [System.Collections.Generic.List[byte]]::new()
        $bytes.AddRange([System.Text.Encoding]::ASCII.GetBytes('made in a test'.PadRight(80)))
        $bytes.AddRange([System.BitConverter]::GetBytes([uint32]1))
        foreach ($v in @(0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0)) { $bytes.AddRange([System.BitConverter]::GetBytes([single]$v)) }
        $bytes.AddRange([System.BitConverter]::GetBytes([uint16]7))
        [System.IO.File]::WriteAllBytes($stl, $bytes.ToArray())
        $values = @(Get-TrexToken -Path $stl | Where-Object Kind -eq 'value')
        $values.Count | Should -Be 14
        $units = @(Get-TrexToken -Path $stl -Super)
        $units[0].Role | Should -Be 'face'
        $units[0].Fields['nz'] | Should -Be '1'
        $units[0].Fields['attribute'] | Should -Be '7'
        @($units | Where-Object Layer -eq 'vertices').Count | Should -Be 3
        (Get-TrexDetection -Path $stl).Types[0].Category | Should -Be 'model'
    }

    It 'reads a DICOM file through the dicom lens, each token at its element''s keyword, or a private tag''s hex digits' {
        # The element's keyword where the data dictionary has one, else its
        # tag's eight hex digits, as PS3.18 writes a private tag; each element
        # a member named by the same step and typed by its VR.
        $ct = Join-Path $Corpus 'pydicom-20aa4b7\src\pydicom\data\test_files\CT_small.dcm'
        $toks = @(Get-TrexToken -Path $ct -Lens dicom)
        @($toks | Where-Object Path -eq '/PatientName').Text | Should -Contain 'CompressedSamples'
        @($toks | Where-Object Path -eq '/00091002').Text | Should -Contain 'CT01'
        @($toks | Where-Object Path -eq '/00100010').Count | Should -Be 0
        $members = @(Get-TrexToken -Path $ct -Lens dicom -Super | Where-Object Role -eq 'member')
        $name = @($members | Where-Object { $_.Fields['path'] -eq '/PatientName' })
        @($name[0].Fields['name'], $name[0].Fields['type']) | Should -Be @('PatientName', 'PN')
        $private = @($members | Where-Object { $_.Fields['path'] -eq '/00091002' })
        @($private[0].Fields['name'], $private[0].Fields['type']) | Should -Be @('00091002', 'SH')
    }
}

Describe 'Get-TrexDetection' {
    It 'names what a string is, with its evidence and what its lens unwraps' {
        $found = Get-TrexDetection 'TTEuNSAtLjU='
        $found.Types.Name | Should -Be @('base64', 'text')
        $found.Types[0].Strength | Should -Be 'read'
        $found.Types[0].Lens | Should -Be 'base64'
        $found.Types[0].Inner.Types[0].Name | Should -Be 'text'
        # Every type is of a category and carries the fields its header or
        # its structure gives, as an ordered dictionary.
        $found.Types[0].Category | Should -Be 'encoded'
        @($found.Types[0].Fields.Keys) | Should -Be @('decoded_bytes')
        $found.Types[0].Fields.decoded_bytes | Should -Be 8
        $found.Types[1].Category | Should -Be 'text'
        @($found.Types[1].Fields.Keys)[0..2] | Should -Be @('encoding', 'lines', 'line_ending')
        $found.Types[1].Fields.lines | Should -Be 1
        $found.Lines[0] | Should -BeLike '`[0..12`] encoded/base64 (read) decoded_bytes=8: *'
    }

    It 'partitions a string into regions counted in UTF-16 code units' {
        $text = [string][char]0xE9 + ' {"a": 1}'
        $found = Get-TrexDetection $text
        $found.Regions.Types.Name | Should -Be @('text', 'json')
        $region = $found.Regions[1]
        $text.Substring($region.Start, $region.Length) | Should -Be '{"a": 1}'
        # A payload inside an object is inside the object's region.
        $nested = Get-TrexDetection 'x {"k": "aGVsbG8gd29ybGQhIQ=="} y'
        $nested.Regions[1].Regions.Types.Name | Should -Be 'base64'
        $nested.Regions[1].Regions[0].Start | Should -Be 9
    }

    It 'reads a file as its bytes, binary included' {
        $dir = Join-Path $TestDrive 'detect'
        New-Item -ItemType Directory -Path $dir | Out-Null
        $file = Join-Path $dir 'notes.gz'
        $stream = [System.IO.File]::Create($file)
        $packer = [System.IO.Compression.GZipStream]::new($stream, [System.IO.Compression.CompressionMode]::Compress)
        $bytes = [System.Text.Encoding]::UTF8.GetBytes("retry 3 times in 1500ms`n")
        $packer.Write($bytes, 0, $bytes.Length)
        $packer.Dispose()
        $stream.Dispose()
        $found = Get-TrexDetection -Path $file
        $found.Path | Should -Be $file
        $found.Types[0].Name | Should -Be 'gzip'
        $found.Types[-1].Name | Should -Be 'data'
    }

    It 'reads a tar member named by its path as that member, the detection the archive''s walk gives it' {
        # The corpus's file-type fixtures, fetched by tools/fetch_corpus.py;
        # absent, the test fails naming the step rather than passing over it.
        $fixtures = Join-Path $Corpus 'file-type-7702ad1\fixture'
        if (-not (Test-Path $fixtures)) { throw "$fixtures is absent: run python tools/fetch_corpus.py" }
        $tar = Join-Path $fixtures 'fixture.tar'
        # A path naming a member of the archive reads that member alone, as
        # trex detect reads it, the detection led by the member's path.
        $named = @(Get-TrexDetection -Path "$tar/test.jpg")
        $named.Count | Should -Be 1
        $named[0].Path | Should -BeLike '*fixture.tar/test.jpg'
        $named[0].Types[0].Name | Should -Be 'jpeg'
        $named[0].Types[0].Fields.process | Should -Be 'baseline'
        $named[0].Types[0].Fields.decoded_bytes | Should -Be 12675
        # Walked, the archive is itself, then its member, which reads as the
        # member's own path reads it.
        $walked = @(Get-TrexDetection -Path $tar)
        $walked.Count | Should -Be 2
        $walked[0].Types[0].Name | Should -Be 'tar'
        $walked[1].Path | Should -Be $named[0].Path
        $walked[1].Lines | Should -Be $named[0].Lines
        # A member the archive does not have is refused, naming the ones it
        # has.
        { Get-TrexDetection -Path "$tar/test.png" -ErrorAction Stop } | Should -Throw '*no member test.png; its members are test.jpg*'
    }

    It 'names the formats the registry knows, with its identifier as a field' {
        # The corpus's file-type fixtures, fetched by tools/fetch_corpus.py;
        # absent, the test fails naming the step rather than passing over it.
        $fixtures = Join-Path $Corpus 'file-type-7702ad1\fixture'
        if (-not (Test-Path $fixtures)) { throw "$fixtures is absent: run python tools/fetch_corpus.py" }
        # A Word document is named by the registry's container signature over
        # the members of the ZIP archive it is packed as, before the archive.
        $word = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.docx') -NoOpen
        @($word.Types.Name)[0..1] | Should -Be @('docx', 'zip')
        $word.Types[0].Category | Should -Be 'document'
        $word.Types[0].Strength | Should -Be 'confirmed'
        $word.Types[0].Fields.puid | Should -Be 'fmt/412'
        $word.Types[0].Fields.name | Should -Be 'Microsoft Word for Windows'
        # A Compound File: the registry's OLE2 container signature over its
        # streams names the Excel workbook before the Compound File itself.
        $book = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.xls.cfb') -NoOpen
        @($book.Types.Name)[0..1] | Should -Be @('xls', 'cfb')
        $book.Types[0].Fields.puid | Should -Be 'fmt/61'
        $book.Types[1].Category | Should -Be 'archive'
        $book.Types[1].Fields.streams | Should -Be 5
        $book.Types[1].Fields.root_clsid | Should -Be '00020810-0000-0000-c000-000000000046'
        # Opened, the file is its streams, each a member named by its path.
        $members = (Get-TrexToken -Path (Join-Path $fixtures 'fixture.xls.cfb') -Binary).Member | Sort-Object -Unique
        $members | Should -Contain 'Workbook'
        $members | Should -Contain 'CompObj'
        # A PNG reads through its lens, the pixels decoded; an animated PNG
        # counts its frames whole and is its frames opened.
        $picture = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.png') -NoOpen
        $picture.Types[0].Name | Should -Be 'png'
        $picture.Types[0].Lens | Should -Be 'png'
        $picture.Types[0].Fields.decoded_bytes | Should -Be 79800
        $animation = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.apng') -NoOpen
        $animation.Types[0].Fields.frames | Should -Be 20
        $frames = (Get-TrexToken -Path (Join-Path $fixtures 'fixture.apng') -Binary).Member | Sort-Object -Unique
        $frames.Count | Should -Be 20
        # A GIF reads through its lens, the LZW codes decoded into the stored
        # indexes with the color table after them; one of several images
        # counts its frames whole and is its frames opened, each a GIF of its
        # own.
        $gif = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.gif') -NoOpen
        $gif.Types[0].Name | Should -Be 'gif'
        $gif.Types[0].Lens | Should -Be 'gif'
        $gif.Types[0].Fields.decoded_bytes | Should -Be (200 * 133 + 128 * 4)
        $gif.Types[0].Fields.puid | Should -Be 'fmt/4'
        $welcome = Join-Path $Corpus 'giflib-5.2.2\pic\welcome2.gif'
        $animation = Get-TrexDetection -Path $welcome -NoOpen
        $animation.Types[0].Fields.frames | Should -Be 6
        $animation.Types[0].Fields.loops | Should -Be 1000
        $frames = (Get-TrexToken -Path $welcome -Binary).Member | Sort-Object -Unique
        $frames.Count | Should -Be 6
        # A JPEG reads through its lens whatever its coding process: the
        # fixture's baseline scan and a JPEG-LS file.
        $jpeg = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.jpg')
        $jpeg.Types[0].Name | Should -Be 'jpeg'
        $jpeg.Types[0].Lens | Should -Be 'jpeg'
        $jpeg.Types[0].Fields.process | Should -Be 'baseline'
        $jpeg.Types[0].Fields.decoded_bytes | Should -Be 79800
        $lossless = Get-TrexDetection -Path (Join-Path $fixtures 'fixture-hp1.jls')
        $lossless.Types[0].Fields.process | Should -Be 'jpeg_ls'
        $lossless.Types[0].Fields.decoded_bytes | Should -Be 151875
        # A TIFF reads through its lens, and a raw photo of four directories
        # has each directory as a member.
        $tiff = Get-TrexDetection -Path (Join-Path $fixtures 'fixture-little-endian.tif')
        $tiff.Types[0].Name | Should -Be 'tiff'
        $tiff.Types[0].Lens | Should -Be 'tiff'
        $tiff.Types[0].Fields.compression | Should -Be 'none'
        $tiff.Types[0].Fields.decoded_bytes | Should -Be 79800
        $raw = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.cr2') -NoOpen
        $raw.Types[0].Fields.directories | Should -Be 4
        # Opened, the raw photo is itself first, then each directory.
        $members = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.cr2')
        $members.Count | Should -Be 5
        $members[0].Path | Should -BeLike '*fixture.cr2'
        $members[0].Types[0].Fields.directories | Should -Be 4
        ($members[1..4].Path | ForEach-Object { $_.Split('/')[-1] }) | Should -Be @('1', '2', '3', '4')
        # A compressed stream reads through its lens; a 7z archive walks to
        # its member; a brotli stream is named by a whole decode.
        $xz = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.tar.xz') -NoOpen
        $xz.Types[0].Name | Should -Be 'xz'
        $xz.Types[0].Lens | Should -Be 'xz'
        $xz.Types[0].Fields.decoded_bytes | Should -Be 10240
        $seven = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.7z') -NoOpen
        $seven.Types[0].Name | Should -Be '7z'
        $seven.Types[0].Fields.method | Should -Be 'LZMA,BCJ'
        $walked = @(Get-TrexDetection -Path (Join-Path $fixtures 'fixture.7z'))
        $walked.Count | Should -Be 2
        $walked[0].Types[0].Name | Should -Be '7z'
        $walked[1].Path.Split('/')[-1] | Should -Be 'test.jpg'
        $walked[1].Types[0].Name | Should -Be 'jpeg'
        $brotli = Get-TrexDetection -Path (Join-Path (Join-Path $fixtures '..\..') 'brotli-v1.0.9\quickfox.compressed')
        $brotli.Types[0].Name | Should -Be 'brotli'
        $brotli.Types[0].Fields.decoded_bytes | Should -Be 43
        # An AIFF-C and a FLAC read through their lenses; the A-law AIFF-C is
        # unwrapped with its encoding named, and the FLAC's samples are
        # detected as PCM inside it.
        $aiff = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.aif')
        $aiff.Types[0].Name | Should -Be 'aiff'
        $aiff.Types[0].Lens | Should -Be 'aiff'
        $aiff.Types[0].Fields.encoding | Should -Be 'alaw'
        $aiff.Types[0].Fields.decoded_bytes | Should -Be 46986
        $flac = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.flac')
        $flac.Types[0].Lens | Should -Be 'flac'
        $flac.Types[0].Fields.decoded_bytes | Should -Be 216096
        $flac.Types[0].Inner.Types[0].Name | Should -Be 'pcm'
        # The containers detect through TREX's own readers with their fields.
        $mkv = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.mkv') -NoOpen
        $mkv.Types[0].Name | Should -Be 'mkv'
        $mkv.Types[0].Category | Should -Be 'video'
        $mkv.Types[0].Fields.encoding | Should -Be 'h264'
        $mkv.Types[0].Fields.puid | Should -Be 'fmt/569'
        $avi = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.avi') -NoOpen
        $avi.Types[0].Category | Should -Be 'video'
        $avi.Types[0].Fields.audio_encoding | Should -Be 'adpcm_ms'
        # Opened, a container is itself, then its streams, each a member named
        # by its kind and typed by the container's header.
        $streams = @(Get-TrexDetection -Path (Join-Path $fixtures 'fixture.mkv'))
        $streams.Count | Should -Be 3
        $streams[0].Path | Should -BeLike '*fixture.mkv'
        $streams[0].Types[0].Name | Should -Be 'mkv'
        $streams[1].Path | Should -BeLike '*fixture.mkv/video'
        $streams[1].Types[0].Name | Should -Be 'h264'
        $streams[1].Types[0].Strength | Should -Be 'structure'
        $streams[1].Types[0].Fields.kind | Should -Be 'video'
        $streams[1].Types[0].Fields.width | Should -Be 640
        $streams[2].Types[0].Name | Should -Be 'aac'
        $members = (Get-TrexToken -Path (Join-Path $fixtures 'fixture.mkv') -Binary).Member | Sort-Object -Unique
        $members | Should -Be @('audio', 'video')
        # An MP4 carries the movie's fields beside its brands, and a QuickTime
        # movie with no file type box is read by its box walk.
        $m4v = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.m4v') -NoOpen
        $m4v.Types[0].Fields.brand | Should -Be 'M4V'
        $m4v.Types[0].Fields.streams | Should -Be 2
        $m4v.Types[0].Fields.audio_encoding | Should -Be 'aac'
        $quicktime = Get-TrexDetection -Path (Join-Path $fixtures 'fixture-mjpeg.mov') -NoOpen
        $quicktime.Types[0].Name | Should -Be 'mp4'
        $quicktime.Types[0].Strength | Should -Be 'confirmed'
        $quicktime.Types[0].Fields.encoding | Should -Be 'mjpeg'
        $mp3 = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.mp3')
        $mp3.Types[0].Name | Should -Be 'mp3'
        $mp3.Types[0].Fields.bitrate | Should -Be 128
        # A format TREX has no reader of its own for is a type at the
        # signature strength, named by its extension.
        $mpeg = Get-TrexDetection -Path (Join-Path $fixtures 'fixture.ps.mpg')
        $mpeg.Types[0].Name | Should -Be 'mpeg'
        $mpeg.Types[0].Category | Should -Be 'video'
        $mpeg.Types[0].Fields.puid | Should -Be 'x-fmt/385'
    }
}

Describe 'Get-TrexRecord' {
    It 'splits text into the records a unit names' {
        $recs = Get-TrexRecord "a 1`nb 2`n`nc 3`n" -Record paragraph
        @($recs).Count | Should -Be 2
    }

    It 'refuses a unit it does not know' {
        { Get-TrexRecord 'x' -Record nothing -ErrorAction Stop } | Should -Throw
    }
}

Describe 'Get-TrexRecordShape' {
    It 'writes each record shape once with its count, most frequent first' {
        $shapes = Get-TrexRecordShape "a 1`na 2`na 3`nb x y`n"
        $shapes[0].Count | Should -Be 3
        $shapes[0].Pattern | Should -Not -BeNullOrEmpty
        $shapes[0].Novel | Should -BeNullOrEmpty
    }

    It 'reads every string piped in as one stream' {
        $shapes = 'a 1', 'a 2', 'a 3', 'b x y' | Get-TrexRecordShape
        $shapes[0].Count | Should -Be 3
        $shapes[0].Records | Should -Be @(0, 1, 2)
    }

    It 'reads the records -Record names in place of lines' {
        $paragraphs = Get-TrexRecordShape "a 1`na 2`n`nb x`n" -Record paragraph
        @($paragraphs).Count | Should -Be 2
        $paragraphs | ForEach-Object Count | Should -Be @(1, 1)
    }

    It 'names the tokens that the session or -Library declares' {
        Unregister-TrexAtom -All
        $log = "OPS-1203 opened for anna`nOPS-1204 opened for ben`n"
        (Get-TrexRecordShape $log).Readable | Should -BeExactly 'OPS-<number> opened for <word>'
        $names = New-TrexLibrary
        Register-TrexAtom ticket -Shape 'OPS-\d{1,6}' -Library $names
        $shape = Get-TrexRecordShape $log -Library $names
        $shape.Readable | Should -BeExactly '<ticket> opened for <word>'
        $shape.Pattern | Should -BeExactly '\{ticket} "opened" "for" \W'
        @(Select-TrexMatch $shape.Pattern $log -Library $names).Count | Should -Be 2
        Register-TrexAtom ticket -Shape 'OPS-\d{1,6}'
        (Get-TrexRecordShape $log).Readable | Should -BeExactly '<ticket> opened for <word>'
        Unregister-TrexAtom -All
    }

    It 'marks a shape novel where the other input has none that accepts its records' {
        $old = Join-Path $TestDrive 'old.log'
        Write-TrexTestFile -Path $old -Text "GET /a 200`nGET /b 404`n"
        $new = Join-Path $TestDrive 'new.log'
        Write-TrexTestFile -Path $new -Text "GET /c 200`npanic at 0x1f`n"
        $shapes = Get-TrexRecordShape -Path $new -Against $old
        @($shapes | Where-Object Novel -EQ $true).Count | Should -Be 1
        @($shapes | Where-Object Novel -EQ $false).Count | Should -Be 1
        (Get-TrexRecordShape -Path $new -Against $old -Novel).Readable | Should -BeLike '*panic*'
        { Get-TrexRecordShape -Path $new -Novel -ErrorAction Stop } | Should -Throw '*give -Against*'
    }

    It 'carries the records that had a shape, which a filter leaves in place' {
        $text = "a 1`na 2`na 3`nb x y`n"
        (Get-TrexRecordShape $text).Covered | Should -Be @(4, 4)
        (Get-TrexRecordShape $text -Rare -Cut 2).Covered | Should -Be 4
    }

    It 'passes over a binary file unless -Binary asks for it, warning of one named outright' {
        $dir = Join-Path $TestDrive 'shapes'
        New-Item -ItemType Directory -Path $dir | Out-Null
        $bin = Join-Path $dir 'd.log'
        [System.IO.File]::WriteAllBytes($bin, [byte[]](0x61, 0x20, 0x31, 0x00, 0x0A))
        @(Get-TrexRecordShape -Path $bin -WarningVariable said -WarningAction SilentlyContinue).Count | Should -Be 0
        "$said" | Should -BeLike '*d.log holds a NUL byte and is binary; -Binary reads it'
        $against = @(Get-TrexRecordShape 'a 1' -Against $bin -WarningVariable other -WarningAction SilentlyContinue)
        "$other" | Should -BeLike '*d.log holds a NUL byte and is binary; -Binary reads it'
        $against.Novel | Should -Be $true
        (Get-TrexRecordShape -Path $bin -Binary).Count | Should -Be 1
        @(Get-TrexRecordShape -Path $dir -WarningVariable quiet -WarningAction SilentlyContinue).Count | Should -Be 0
        $quiet | Should -BeNullOrEmpty
    }
}

Describe 'ConvertTo-TrexPattern' {
    BeforeAll {
        $script:Titles = @(
            '2023-10 Cumulative Update for Windows 11 Version 22H2 for x64-based Systems (KB5031354)'
            '2020-01 Security Monthly Quality Rollup for Windows 7 for x64-based Systems (KB4534310)'
            'Cumulative Update for Windows 10 Version 1607 for x64-based Systems (KB4103720)'
        )
        $script:MarkedTitle = '{month:2023-10} Cumulative Update for Windows {[int]os:11} Version {version:22H2} for x64-based Systems ({kb:KB5031354})'
    }

    It 'infers a pattern every example matches' {
        $pattern = 'GET /a 200', 'POST /b 404' | ConvertTo-TrexPattern
        $pattern | Should -BeOfType ([string])
        Test-TrexMatch $pattern 'GET /a 200' | Should -BeTrue
        Test-TrexMatch $pattern 'POST /b 404' | Should -BeTrue
    }

    It 'builds a pattern for the fields a marked line names, over every shape' {
        $built = $Titles | ConvertTo-TrexPattern -Marked $MarkedTitle
        $built.PSObject.TypeNames[0] | Should -Be 'Trex.BuiltPattern'
        "$built" | Should -BeExactly $built.Pattern
        $built.Fields.Name | Should -Be @('month', 'os', 'version', 'kb')
        $built.Fields[1].TypeName | Should -Be 'int'
        $built.Format | Should -BeExactly '${month}\t${os}\t${version}\t${kb}'
        $built.Rows[2].Values.month | Should -BeNullOrEmpty
        $built.Rows[2].Values.version | Should -Be '1607'
        $built.Rows[1].Values.version | Should -BeNullOrEmpty
        @($built.Shapes).Count | Should -Be 2
        @(Select-TrexMatch $built.Pattern -InputObject ($Titles -join "`n") | ForEach-Object { $_.Captures.kb }) |
            Should -Be @('KB5031354', 'KB4534310', 'KB4103720')
    }

    It 'names a field by value, an ordered dictionary keeping its order' {
        ($Titles | ConvertTo-TrexPattern -Field @{ kb = 'KB5031354' }).Rows.Values.kb |
            Should -Be @('KB5031354', 'KB4534310', 'KB4103720')
        ($Titles | ConvertTo-TrexPattern -Field ([ordered]@{ kb = 'KB5031354'; os = '11' })).Fields.Name |
            Should -Be @('kb', 'os')
        { 'a 1 b 1' | ConvertTo-TrexPattern -Field @{ n = '1' } -ErrorAction Stop } | Should -Throw '*more than once*'
    }

    It 'spells a word field whose values share a constant part as its byte shape, unless -NoMint' {
        $minted = $Titles | ConvertTo-TrexPattern -Marked $MarkedTitle
        $plain = $Titles | ConvertTo-TrexPattern -Marked $MarkedTitle -NoMint
        $minted.Pattern.Contains('(`KB[0-9]{7}`):kb') | Should -BeTrue
        $plain.Pattern.Contains('(\W):kb') | Should -BeTrue
        $near = '2023-10 Cumulative Update for Windows 11 Version 22H2 for x64-based Systems (KB50313541)'
        @($near | ConvertFrom-TrexText $minted).Count | Should -Be 0
        @($near | ConvertFrom-TrexText $plain).kb | Should -Be 'KB50313541'
        @($Titles | ConvertFrom-TrexText -Marked $MarkedTitle -NoMint).kb | Should -Be @('KB5031354', 'KB4534310', 'KB4103720')
        $shaped = $Titles | ConvertTo-TrexPattern -Marked $MarkedTitle -MintShapes
        $shaped.Declarations | Should -Be @('shape kb = `KB[0-9]{7}`')
        $shaped.Pattern.Contains('(\{kb}):kb') | Should -BeTrue
        @($Titles | ConvertFrom-TrexText $shaped).kb | Should -Be @('KB5031354', 'KB4534310', 'KB4103720')
        @($Titles | ConvertFrom-TrexText -Marked $MarkedTitle -MintShapes).kb | Should -Be @('KB5031354', 'KB4534310', 'KB4103720')
        { $Titles | ConvertTo-TrexPattern -Marked $MarkedTitle -NoMint -MintShapes -ErrorAction Stop } | Should -Throw '*opposite spellings*'
    }

    It 'suggests a library value class until a -NotExample needs it' {
        ('WARN disk 7' | ConvertTo-TrexPattern -Marked '{level:ERROR} disk {n:5}').Suggestions | Should -Be @('level: \{log_level}')
        $refused = 'WARN disk 7' | ConvertTo-TrexPattern -Marked '{level:ERROR} disk {n:5}' -NotExample 'HELLO disk 9'
        $refused.Pattern.Contains('(\{log_level}):level') | Should -BeTrue
        @($refused.Suggestions).Count | Should -Be 0
    }

    It 'reads marks inside the examples with -MarksInLines' {
        $built = 'GET /a {status:200}', 'GET /b 204' | ConvertTo-TrexPattern -MarksInLines -NotExample 'GET /c 500'
        $built.Pattern | Should -BeLike '*\N{200..299}*'
        $built.Rows.Values.status | Should -Be @('200', '204')
    }

    It 'lexes the lines under -Library in place of the session''s atoms' {
        $tickets = New-TrexLibrary -Declaration 'shape ticket = `[A-Z]{2,4}-\d{1,4}`'
        (ConvertTo-TrexPattern -Example 'see XYZ-9 now' -Marked 'see {t:AB-12} now').Pattern |
            Should -BeExactly '^ "see" (\W "-" \N):t "now" ~<($ .)'
        (ConvertTo-TrexPattern -Example 'see XYZ-9 now' -Marked 'see {t:AB-12} now' -Library $tickets).Pattern |
            Should -BeExactly '^ "see" (\{ticket}):t "now" ~<($ .)'
        { 'see XYZ-9 now' | ConvertTo-TrexPattern -Library $tickets -ErrorAction Stop } |
            Should -Throw '*give -Marked, -Field or -MarksInLines*'
    }
}

Describe 'ConvertFrom-TrexText' {
    It 'writes an object per line a built pattern reads, typed as its marks say' {
        $titles = @(
            '2023-10 Cumulative Update for Windows 11 Version 22H2 for x64-based Systems (KB5031354)'
            'Cumulative Update for Windows 10 Version 1607 for x64-based Systems (KB4103720)'
        )
        $built = $titles | ConvertTo-TrexPattern -Marked '{month:2023-10} Cumulative Update for Windows {[int]os:11} Version {version:22H2} for x64-based Systems ({kb:KB5031354})'
        $objects = @('2023-11 Cumulative Update for Windows 11 Version 23H2 for x64-based Systems (KB5032190)', 'no title here' |
                ConvertFrom-TrexText -Pattern $built)
        $objects.Count | Should -Be 1
        $objects[0].PSObject.Properties.Name | Should -Be @('month', 'os', 'version', 'kb')
        $objects[0].os | Should -BeOfType ([int])
        $objects[0].os | Should -Be 11
        $objects[0].version | Should -Be '23H2'
        $objects[0].kb | Should -Be 'KB5032190'
    }

    It 'builds from marked lines and converts every line piped in, as ConvertFrom-String -TemplateContent does' {
        $stock = 'apples 42', 'pears 7', 'plums 1300' | ConvertFrom-TrexText -Marked '{fruit:apples} {[int]qty:42}'
        $stock.fruit | Should -Be @('apples', 'pears', 'plums')
        $stock.qty | Should -Be @(42, 7, 1300)
    }

    It 'writes an object per record a starred field begins, the lines after it joining it across strings' {
        $template = "Name: {Name*:Phoebe Cat}`r`nPhone: {phone:425-123-6789}`r`n`r`nName: {Name*:Lucky Shot}`r`nPhone: {phone:206-987-4321}"
        $text = "Phone: 111-222-3333`nName: Phoebe Cat`nPhone: 425-123-6789`nPhone: 425-000-1111`n`nName: Lucky Shot`n`nName: Elephant Wise`nPhone: 425-888-7766"
        foreach ($given in @(, $text), ($text -split "`n")) {
            $pets = @($given | ConvertFrom-TrexText -Marked $template)
            $pets.Name | Should -Be @('Phoebe Cat', 'Lucky Shot', 'Elephant Wise')
            $pets[0].phone | Should -Be '425-123-6789'
            $pets[1].PSObject.Properties.Name | Should -Contain 'phone'
            $pets[1].phone | Should -BeNullOrEmpty
        }
        $built = $text -split "`n" | ConvertTo-TrexPattern -Marked $template
        $built.Fields.StartsRecord | Should -Be @($true, $false)
        # The input has every line of the template's first record, and not the
        # phone number of its second one.
        $built.Records.Values.phone | Should -Be @('206-987-4321', '425-123-6789', $null, '425-888-7766')
        @($text -split "`n" | ConvertFrom-TrexText $built).Count | Should -Be 3
    }

    It 'casts and assembles records as ConvertFrom-String does' -Skip:($PSVersionTable.PSEdition -ne 'Desktop') {
        $template = "{[int]i*:6} {[long]l:70000000000} {[decimal]d:1.5} {[double]f:2.25} {[bool]b:true} {[datetime]t:2023-10-01} {[string]s:abc}`n" +
            '{[int]i*:12} {[long]l:8} {[decimal]d:3.25} {[double]f:4.5} {[bool]b:false} {[datetime]t:2024-01-15} {[string]s:xyz}'
        $text = "6 70000000000 1.5 2.25 true 2023-10-01 abc`n12 8 3.25 4.5 false 2024-01-15 xyz`n40 9 7.75 1.125 false 2025-02-03 qq"
        $cfs = @($text | ConvertFrom-String -TemplateContent $template)
        $trex = @($text | ConvertFrom-TrexText -Marked $template)
        $trex.Count | Should -Be $cfs.Count
        for ($i = 0; $i -lt $cfs.Count; $i++) {
            foreach ($p in $cfs[$i].PSObject.Properties) {
                $mine = $trex[$i].($p.Name)
                $mine | Should -Be $p.Value -Because "$($p.Name) of record $i"
                $mine.GetType() | Should -Be $p.Value.GetType() -Because "$($p.Name) of record $i"
            }
        }
    }

    It 'writes a field marked twice in a line as an array of all its values, each cast' {
        $built = 'from 10.0.0.7 -> 10.0.0.8 -> 10.0.0.9 ok', 'from 10.0.0.3 ok' |
            ConvertTo-TrexPattern -Marked 'from {ip:10.0.0.1} -> {ip:10.0.0.2} ok'
        $built.Fields.List | Should -Be @($true)
        $built.Format | Should -BeExactly '${ip[*]}'
        $row = $built.Rows | Where-Object Text -EQ 'from 10.0.0.7 -> 10.0.0.8 -> 10.0.0.9 ok'
        $row.Values.ip | Should -Be @('10.0.0.7', '10.0.0.8', '10.0.0.9')
        $hops = @('from 1.1.1.1 -> 2.2.2.2 ok', 'from 3.3.3.3 ok' | ConvertFrom-TrexText $built)
        $hops[0].ip | Should -Be @('1.1.1.1', '2.2.2.2')
        , $hops[1].ip | Should -BeOfType ([object[]])
        $hops[1].ip | Should -Be @('3.3.3.3')
        $ports = @('ports 22 open', 'ports 8080, 8443, 9000 open' |
                ConvertFrom-TrexText -Marked 'ports {[int]port:80}, {[int]port:443} open')
        $ports[1].port | Should -Be @(8080, 8443, 9000)
        $ports[1].port[0] | Should -BeOfType ([int])
        $ports[0].port | Should -Be @(22)
        (ConvertFrom-TrexText '(\W:k "=" \N:v ";")+' 'a = 1; b = 2;').k | Should -Be @('a', 'b')
    }

    It 'writes an object per record a line repeats, each carrying the line''s other fields, as ConvertFrom-String does' {
        $template = 'day {day:Mon}: {Name*:Phoebe Cat} ({[int]age:6}); {Name*:Lucky Shot} ({[int]age:12}) end'
        $people = @('day Tue: Wise Owl (87) end', 'day Wed: Elmo Red (3); Oscar Grouch (9) end' | ConvertFrom-TrexText -Marked $template)
        $people.Name | Should -Be @('Wise Owl', 'Elmo Red', 'Oscar Grouch')
        $people.day | Should -Be @('Tue', 'Wed', 'Wed')
        $people[2].age | Should -BeOfType ([int])
        $people[2].age | Should -Be 9
        $built = 'Wise Owl, 87; Big Bird, 5' | ConvertTo-TrexPattern -Marked '{Name*:Phoebe Cat}, {[int]age:6}; {Name*:Lucky Shot}, {[int]age:12}'
        $built.Fields.Repeats | Should -Be @($true, $true)
        @('Elmo Red, 3; Oscar Grouch, 9' | ConvertFrom-TrexText $built).Name | Should -Be @('Elmo Red', 'Oscar Grouch')
        # The fields and the records can have the same separator.
        $commas = @('Carla, 6, Dan, 5' | ConvertFrom-TrexText -Marked '{Name*:Ann Lee}, {[int]age:6}, {Name*:Bob}, {[int]age:12}')
        $commas.Name | Should -Be @('Carla', 'Dan')
        $commas.age | Should -Be @(6, 5)
        { 'Carla, 6, Dan, 5' | ConvertTo-TrexPattern -Marked '{name:Ann}, {age:6}, {name:Bob}, {age:12}' } |
            Should -Throw '*marks age between two values of name; if each name starts a new record*'
    }

    It 'writes a mark inside a mark as a property of an object holding the outer text, each cast' {
        $pages = @('5 of 9', '6 of 9' | ConvertFrom-TrexText -Marked '{Line:{[int]n:1} of {[int]m:3}}')
        $pages.Count | Should -Be 2
        $pages[0].PSObject.Properties.Name | Should -Be @('Line')
        $pages[0].Line.Text | Should -Be '5 of 9'
        $pages[0].Line.n | Should -BeOfType ([int])
        $pages[0].Line.m | Should -Be 9
        $built = '5 of 9' | ConvertTo-TrexPattern -Marked '{Line:{[int]n:1} of {[int]m:3}}'
        $built.Fields.Parent | Should -Be @($null, 'Line', 'Line')
        $built.Rows[1].Values.Line.Text | Should -Be '5 of 9'
        $built.Rows[1].Values.Line.n | Should -Be '5'
        $pair = ConvertFrom-TrexText '(\W:k "=" \N:v):pair' 'x = 1'
        $pair.pair.Text | Should -Be 'x = 1'
        $pair.pair.v | Should -Be '1'
    }

    It 'writes a starred mark spanning lines as an object per record of the lines it spans' {
        $template = "{Person*:Name: {Name:Phoebe Cat}`r`nPhone: {Phone:425-123-6789}}"
        $people = @("Name: Wise Owl`nPhone: 425-888-7766`nName: Big Bird`nPhone: 206-555-0100" | ConvertFrom-TrexText -Marked $template)
        $people.Count | Should -Be 2
        $people[0].PSObject.Properties.Name | Should -Be @('Person')
        $people.Person.Name | Should -Be @('Wise Owl', 'Big Bird')
        $people.Person.Phone | Should -Be @('425-888-7766', '206-555-0100')
        $people[1].Person.Text | Should -BeExactly "Name: Big Bird`nPhone: 206-555-0100"
        $built = 'Name: Wise Owl', 'Phone: 425-888-7766' | ConvertTo-TrexPattern -Marked $template
        $built.Fields.StartsRecord | Should -Be @($false, $true, $false)
        $built.Fields.Parent | Should -Be @($null, 'Person', 'Person')
    }

    It 'reads a saved build again without building it: its file keeps each field''s type, record start, order and accessor' {
        $titles = '2023-10 Cumulative Update for Windows 11 Version 22H2 for x64-based Systems (KB5031354)', '2020-01 Security Monthly Quality Rollup for Windows 7 for x64-based Systems (KB4534310)'
        $built = $titles | ConvertTo-TrexPattern -Marked '{month:2023-10} Cumulative Update for Windows {[int]os:11} Version {version:22H2} for x64-based Systems ({kb:KB5031354})'
        "$built" | Should -BeExactly $built.Pattern
        $built.File.Contains('fields extract {month} {[int]os} {version} {kb}') | Should -BeTrue
        $path = Join-Path $TestDrive 'updates.trex'
        Set-Content -LiteralPath $path -Value $built.File
        $lib = New-TrexLibrary
        Import-TrexAtom $path -Library $lib
        $rows = @($titles | ConvertFrom-TrexText '\{extract}' -Library $lib)
        $rows[0].PSObject.Properties.Name | Should -Be @('month', 'os', 'version', 'kb')
        $rows[0].os | Should -BeOfType ([int])
        $rows[1].os | Should -Be 7
        $rows[1].version | Should -BeNullOrEmpty
        $pets = 'Name: Wise Owl', 'Phone: 425-888-7766' | ConvertTo-TrexPattern -Marked "Name: {Name*:Phoebe Cat}`nPhone: {phone:425-123-6789}"
        $petsPath = Join-Path $TestDrive 'pets.trex'
        Set-Content -LiteralPath $petsPath -Value $pets.File
        $petsLib = New-TrexLibrary
        Import-TrexAtom $petsPath -Library $petsLib
        $read = @("Name: Big Bird`nPhone: 206-555-0100`nName: Elmo Red" | ConvertFrom-TrexText '\{extract}' -Library $petsLib)
        $read.Name | Should -Be @('Big Bird', 'Elmo Red')
        $read[0].phone | Should -Be '206-555-0100'
        $hosts = 'GET https://trex.dev/b 404' | ConvertTo-TrexPattern -Marked 'GET https://{host:example.com}/a {[int]code:200}'
        $hostsPath = Join-Path $TestDrive 'hosts.trex'
        Set-Content -LiteralPath $hostsPath -Value $hosts.File
        $hostsLib = New-TrexLibrary
        Import-TrexAtom $hostsPath -Library $hostsLib
        $hit = 'GET https://example.org/x 500' | ConvertFrom-TrexText '\{extract}' -Library $hostsLib
        $hit.host | Should -BeExactly 'example.org'
        $hit.code | Should -Be 500
    }

    It 'reads a pattern''s registers as the fields and a part of a token through its accessor' {
        (ConvertFrom-TrexText '\W:verb \N:code' 'GET 200').code | Should -Be '200'
        $hosts = 'GET https://example.com/a 200', 'GET https://trex.dev/b 404' |
            ConvertFrom-TrexText -Marked 'GET https://{host:example.com}/a 200'
        $hosts.host | Should -Be @('example.com', 'trex.dev')
    }
}

Describe 'ConvertTo-TrexLiteral' {
    It 'escapes a text so a pattern matches it literally' {
        $literal = ConvertTo-TrexLiteral 'x (y)'
        (Select-TrexMatch $literal -InputObject 'a x (y) b').Text | Should -BeExactly 'x (y)'
    }
}
