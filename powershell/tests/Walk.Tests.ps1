BeforeAll {
    . (Join-Path $PSScriptRoot 'Common.ps1')
    Import-TrexModule
}

Describe 'Get-TrexFile' {
    BeforeAll {
        $tree = Join-Path $TestDrive 'walked'
        New-Item -ItemType Directory -Path $tree | Out-Null
        Write-TrexTestFile -Path (Join-Path $tree 'main.rs') -Text "fn main() { let x = 42; }`n"
        Write-TrexTestFile -Path (Join-Path $tree 'notes.md') -Text "the answer is 42`n"
        $bytes = [byte[]]::new(9000)
        [System.Random]::new(7).NextBytes($bytes)
        Write-TrexTestFile -Path (Join-Path $tree 'payload.b64') -Text ([Convert]::ToBase64String($bytes))
        $cache = New-Item -ItemType Directory -Path (Join-Path $tree '.cache')
        Write-TrexTestFile -Path (Join-Path $cache.FullName 'kept.txt') -Text "x`n"
        function Get-Leaf { process { Split-Path $_.Path -Leaf } }
    }

    It 'lists the files a walk finds, skipping hidden ones, with no texture read' {
        $files = Get-TrexFile $tree
        $files | Should -BeOfType ([Trex.File])
        $files | Get-Leaf | Sort-Object | Should -Be @('main.rs', 'notes.md', 'payload.b64')
        $files | Where-Object { $null -ne $_.Texture } | Should -BeNullOrEmpty
    }

    It 'lists hidden files with -Hidden' {
        Get-TrexFile $tree -Hidden | Get-Leaf | Should -Contain 'kept.txt'
    }

    It 'leaves a binary file out, named or found, as a scan leaves it unread, unless -Binary asks for it' {
        $mixed = Join-Path $TestDrive 'mixed'
        New-Item -ItemType Directory -Path $mixed | Out-Null
        Write-TrexTestFile -Path (Join-Path $mixed 'a.txt') -Text "hello`n"
        [System.IO.File]::WriteAllBytes((Join-Path $mixed 'b.bin'), [byte[]](0x61, 0x62, 0x00, 0x63))
        Get-TrexFile $mixed -WarningVariable quiet | Get-Leaf | Should -Be 'a.txt'
        $quiet | Should -BeNullOrEmpty
        Get-TrexFile $mixed -Binary | Get-Leaf | Should -Be @('a.txt', 'b.bin')
        Get-TrexFile (Join-Path $mixed 'b.bin') -WarningVariable said -WarningAction SilentlyContinue | Should -BeNullOrEmpty
        "$said" | Should -BeLike '*b.bin holds a NUL byte and is binary; -Binary lists it'
        Get-TrexFile (Join-Path $mixed 'b.bin') -Binary | Get-Leaf | Should -Be 'b.bin'
    }

    It 'keeps the walked files of a type or a glob, and a file named outright whatever they say' {
        Get-TrexFile $tree -FileType rust | Get-Leaf | Should -Be 'main.rs'
        Get-TrexFile $tree -Include '*.md' | Get-Leaf | Should -Be 'notes.md'
        Get-TrexFile (Join-Path $tree 'notes.md') -FileType rust | Get-Leaf | Should -Be 'notes.md'
    }

    It 'reads each file''s texture with -Classify, and -Texture keeps the files read as one' {
        $read = Get-TrexFile $tree -Classify
        ($read | Where-Object Path -Like '*payload.b64').Texture | Should -Be ([Trex.RegionKind]::Blob)
        $blobs = $read | Where-Object Texture -EQ ([Trex.RegionKind]::Blob) | ForEach-Object Path
        (Get-TrexFile $tree -Texture Blob).Path | Should -Be $blobs
        Get-TrexFile $tree -ExcludeTexture Blob | Where-Object Path -Like '*payload.b64' | Should -BeNullOrEmpty
    }

    It 'orders the files with -Sort, and -Descending reverses them' {
        Get-TrexFile $tree -Sort Path | Get-Leaf | Should -Be @('main.rs', 'notes.md', 'payload.b64')
        Get-TrexFile $tree -Sort Path -Descending | Get-Leaf | Should -Be @('payload.b64', 'notes.md', 'main.rs')
        { Get-TrexFile $tree -Descending -ErrorAction Stop } | Should -Throw '*give -Sort*'
    }

    It 'pipes into the file cmdlets by its Path' {
        Get-TrexFile $tree -FileType rust | Get-Content | Should -Be 'fn main() { let x = 42; }'
    }

    It 'lists the members of an archive as files of their own, and the archive as one file with -NoOpen' {
        $inner = Join-Path $TestDrive 'inner'
        New-Item -ItemType Directory -Path (Join-Path $inner 'docs') -Force | Out-Null
        Write-TrexTestFile -Path (Join-Path (Join-Path $inner 'docs') 'a.txt') -Text "alpha 10`nbeta 20`n"
        Write-TrexTestFile -Path (Join-Path $inner 'b.txt') -Text "gamma 300`n"
        $packed = Join-Path $TestDrive 'packed'
        New-Item -ItemType Directory -Path $packed | Out-Null
        Compress-Archive -Path (Join-Path $inner '*') -DestinationPath (Join-Path $packed 'bundle.zip')
        Write-TrexTestFile -Path (Join-Path $packed 'plain.log') -Text "delta 4000`n"
        $root = $packed.Replace('\', '/')
        $listed = Get-TrexFile $packed | ForEach-Object { $_.Path.Replace('\', '/') } | Sort-Object
        $listed | Should -Be @("$root/bundle.zip/b.txt", "$root/bundle.zip/docs/a.txt", "$root/plain.log")
        Get-TrexFile $packed -NoOpen | Get-Leaf | Should -Be 'plain.log'
        Get-TrexFile $packed -NoOpen -Binary | Get-Leaf | Should -Be @('bundle.zip', 'plain.log')
        $found = Select-TrexMatch '\N{>=20}' -Path $packed | ForEach-Object { $_.Path.Replace('\', '/') } | Sort-Object
        $found | Should -Be @("$root/bundle.zip/b.txt", "$root/bundle.zip/docs/a.txt", "$root/plain.log")
        { Edit-TrexText '\N{>=20}' 'X' -Path (Join-Path $packed 'bundle.zip') -InPlace -ErrorAction Stop } |
            Should -Throw '*a member of an archive is read, not written*'
    }
}

Describe 'A compressed file, a program and a database given to a cmdlet' {
    BeforeAll {
        $script:documented = Join-Path (Split-Path (Split-Path $PSScriptRoot)) 'tests/documented'
        $script:text = "day 1 start`nday 1 ERROR disk 7`nday 1 end`n"
        $script:logs = Join-Path $TestDrive 'logs'
        New-Item -ItemType Directory -Path $logs | Out-Null
        $script:plain = Join-Path $logs 'a.log'
        $script:packed = Join-Path $logs 'b.log.gz'
        Write-TrexTestFile -Path $plain -Text $text
        $made = [System.IO.File]::Create($packed)
        $gzip = [System.IO.Compression.GZipStream]::new($made, [System.IO.Compression.CompressionMode]::Compress)
        $bytes = [System.Text.Encoding]::ASCII.GetBytes($text)
        $gzip.Write($bytes, 0, $bytes.Length)
        $gzip.Dispose()
        $made.Dispose()
    }

    It 'reads a compressed file as the text in it' {
        (Get-TrexFile $logs).Path | Should -Be @($plain, $packed)
        (Get-TrexFile $logs -NoOpen).Path | Should -Be $plain
        $found = Select-TrexMatch 'ERROR' -Path $logs
        $found.Path | Should -Be @($plain, $packed)
        $found.LineNumber | Should -Be @(2, 2)
        foreach ($file in $plain, $packed) {
            (Select-TrexMatch 'ERROR' -Path $file).Start | Should -Be $text.IndexOf('ERROR')
            Test-TrexMatch 'ERROR' -Path $file | Should -BeTrue
            (Group-TrexMatch '\W' -Key '${0}' -Path $file -SortBy Key).Key | Should -Be @('ERROR', 'day', 'disk', 'end', 'start')
            (Get-TrexLine -Path $file -Tail 1).Text | Should -Be 'day 1 end'
            Protect-TrexText '\N' -Path $file | Should -Be ($text -replace '\d', '*')
            (New-TrexInput -Path $file).Bytes | Should -Be $text.Length
            (Measure-TrexContext -Path $file).Tokens | Should -Be (Measure-TrexContext $text).Tokens
        }
        { Edit-TrexText 'ERROR' 'X' -Path $packed -InPlace -ErrorAction Stop } | Should -Throw '*b.log.gz: a compressed file is read, not written*'
        (Get-TrexDetection -Path $packed).Types[0].Name | Should -Be 'gzip'
        (New-TrexInput -Path $packed -Map).Bytes | Should -Be (Get-Item $packed).Length
    }

    It 'searches the parts of a program and of a database that are named' {
        $found = Select-TrexMatch 'connection' -Path (Join-Path $documented 'libreport.so')
        $found.Path.Replace('\', '/') | Should -BeLike '*/libreport.so/.rodata'
        $row = Select-TrexMatch 'refunded' -Path (Join-Path $documented 'shop.db')
        $row.Path.Replace('\', '/') | Should -BeLike '*/shop.db/orders'
        $row.LineNumber | Should -Be 2
        $domains = Group-TrexMatch '\{email}:e' -Key '${e:domain}' -Path (Join-Path $documented 'shop.db') -SortBy Key
        $domains.Key | Should -Be @('example.com', 'example.org')
        @($domains | ForEach-Object { $_.Count }) | Should -Be @(2, 1)
        (Get-TrexLine -Path (Join-Path $documented 'shop.db/customers') -Head 1).Text | Should -Be "1`tAnna Berg`tanna@example.com"
    }

    It 'passes over a program in a folder, and edits no part of one' {
        $folder = Join-Path $TestDrive 'programs'
        New-Item -ItemType Directory -Path $folder | Out-Null
        Copy-Item -LiteralPath (Join-Path $documented 'libreport.so') -Destination $folder
        Select-TrexMatch 'connection' -Path $folder | Should -BeNullOrEmpty
        Select-TrexMatch 'connection' -Path $folder -Binary | Should -Not -BeNullOrEmpty
        Protect-TrexText 'connection' -Path (Join-Path $folder 'libreport.so') | Should -BeNullOrEmpty
    }
}

Describe 'Get-TrexFileType' {
    It 'lists ripgrep''s types with their globs' {
        $rust = Get-TrexFileType rust
        $rust | Should -BeOfType ([Trex.FileType])
        $rust.Globs | Should -Contain '*.rs'
        (Get-TrexFileType py*).Name | Should -Contain 'py'
    }
}
