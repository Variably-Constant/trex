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
        Get-TrexFile $mixed | Get-Leaf | Should -Be 'a.txt'
        Get-TrexFile $mixed -Binary | Get-Leaf | Should -Be @('a.txt', 'b.bin')
        Get-TrexFile (Join-Path $mixed 'b.bin') | Should -BeNullOrEmpty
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

Describe 'Get-TrexFileType' {
    It 'lists ripgrep''s types with their globs' {
        $rust = Get-TrexFileType rust
        $rust | Should -BeOfType ([Trex.FileType])
        $rust.Globs | Should -Contain '*.rs'
        (Get-TrexFileType py*).Name | Should -Contain 'py'
    }
}
