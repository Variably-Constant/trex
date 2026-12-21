---
title: PowerShell
linkTitle: PowerShell
weight: 60
sidebar:
  open: true
---

The engine is a PowerShell module, `Trex`, built from the repository's `powershell/` directory
with [PWRS](https://github.com/Variably-Constant/PWRS). Its 61 cmdlets cover what the command
line does. Each takes text from the pipeline or files by path, writes objects a pipeline can
sort, group and select, and answers to a second name with the `Tx` prefix: `Select-TxMatch` is
`Select-TrexMatch`. A string given by position or by name binds to `-InputObject`, held as the
caller's own string; a string piped in binds to `-PipedLine`, a parameter hidden from the syntax
that PowerShell fills from each record as text. It runs in PowerShell 7 on Windows x64, Linux x64 and macOS
arm64, and in Windows PowerShell 5.1, from one module; its Pester suites pass on each. The
examples are on the task pages, under each one's PowerShell tab.

`Trex` installs from the PowerShell Gallery:

```powershell
Install-Module Trex
```

Its manifest, scripts and Windows libraries carry an Authenticode signature by Variably
Constant, and `Trex.cat`, signed the same way, covers every file of the module, the Linux and
macOS libraries among them.

A checkout builds the module with PWRS 1.1.0 from crates.io and `cargo pwrs` 1.2.0, which
builds a module on that release:

```text
cargo install cargo-pwrs --version 1.2.0
cd powershell
cargo pwrs build --release
Import-Module ./target/pwrs/Trex
```

Built from `powershell/`, the module's library targets the baseline CPU of its architecture,
x86-64 (apple-a14 on macOS), whatever `target-cpu` the host's cargo config names; TREX picks its
AVX2 and AVX-512 kernels at run time. `cargo pwrs test --release` runs the module's Rust tests and
then its Pester suites in PowerShell 7 and in Windows PowerShell 5.1. The report suites compare
the module's output with the command's, so `TREX_CLI` names a `trex` binary built from the same
tree.

## How the cmdlets read and write

| Concern | Behavior |
|---|---|
| Patterns | TREX source text inside single quotes, so PowerShell leaves `$` and backslashes alone, or a `Trex.Pattern` from `New-TrexPattern`, compiled against the atoms in force. Several patterns scan as one set. |
| Text | `-InputObject`, or strings piped in, each read on its own; `Group-TrexMatch`, `Get-TrexRecordShape`, `New-TrexBpe`, `New-TrexPrefilter` and `Test-TrexPrefilter` read every string piped in as one input. A string of 2048 characters or more handed again, the same object, is read through an input of the module's own from its second call, so its third call reads what the second kept, as through `New-TrexInput`: the first call over a string notes it and keeps nothing, at most 64 strings are noted, a string seen once giving way first, and what the module keeps of them stays under the limit `Set-TrexLatticeMemory` sets. A string the script lets go of is not kept alive. |
| Held text | `New-TrexInput` keeps a string, the caller's own object, with the readings TREX keeps of it, and `-Input` takes it by name, from the pipeline, or by position where the cmdlet takes its text there: on `Select-TrexMatch`, `Test-TrexMatch`, `Group-TrexMatch`, `Find-TrexRecord`, `Invoke-TrexRule`, `Edit-TrexText`, `Protect-TrexText`, `Get-TrexLine`, `Get-TrexDetection`, and every Measure-Trex cmdlet but `Measure-TrexSiblings`, which reads files. A `Trex.Pattern`'s methods take it too. Each reads it as the string it was made from, and a later call through the same input reads what an earlier one kept. |
| Files | `-Path` expands wildcards; `-LiteralPath` takes a path as written and binds the `Path` of what `Get-ChildItem` pipes. A directory is walked under `.gitignore` and `.ignore` rules with hidden files and files with a NUL byte skipped, which `-Hidden`, `-NoIgnore` and `-Binary` widen. A file in UTF-16 or UTF-32 with a byte-order mark reads as its text. A relative `@file` a pattern names is read from the current location. |
| Offsets | `Start` and `Length` count UTF-16 code units, so `$text.Substring($m.Start, $m.Length)` is the match. `LineNumber` and `Column` count from 1. |
| Values | A register's `Value` is the .NET type of its kind: a number a `long` or a `decimal`, a duration a `TimeSpan`, a timestamp a `DateTimeOffset`, an address or a version its canonical text. |
| Atoms | `Register-TrexAtom` and `Import-TrexAtom` declare atoms for the session, kept in `$TrexSession`. `-Library` hands a cmdlet a `Trex.Library` in their place. |
| Changes | Every cmdlet that writes a file takes `-WhatIf` and `-Confirm`, as do `Set-TrexClock`, `Set-TrexLatticeMemory` and `Unregister-TrexAtom`. |
| Refusals | Parameters that contradict each other stop the cmdlet with an error that names them. |
| Errors | Each error a cmdlet writes or throws, and each one a method throws, is the .NET exception a `catch` names: an `ArgumentException` for an argument the caller can fix; an `IOException` for a file not read, walked, followed or written, a `FileNotFoundException` or an `UnauthorizedAccessException` in its place where the system says the file is not there or refuses access; an `InvalidOperationException` for an operation the object or the input cannot take; an `ObjectDisposedException` for a `Trex.StreamScanner` used after it finished; an `InvalidDataException` for text that does not read as asked; and for a reading the system refused memory or a spill store, an `InsufficientMemoryException` or an `IOException`. The record keeps its id and category, and the exception's `Data` has `PwrsErrorId` and `PwrsErrorCategory`. `-RequireMatch`'s record of no match, and a rule run's of no finding, are written as they were. |

{{< cards >}}
  {{< card link="matching/" title="Matching" subtitle="Select-TrexMatch, Test-TrexMatch, compiled patterns, file walks and indexes." >}}
  {{< card link="rewriting/" title="Rewriting" subtitle="Edit-TrexText and Protect-TrexText." >}}
  {{< card link="grouping/" title="Grouping" subtitle="Group-TrexMatch." >}}
  {{< card link="records/" title="Records and tokens" subtitle="Tokens, records, record shapes, record queries and built patterns." >}}
  {{< card link="rules/" title="Rules" subtitle="Get-TrexRule, Invoke-TrexRule and ConvertTo-TrexSarif." >}}
  {{< card link="atoms/" title="Atoms and settings" subtitle="Atoms for the session or a library, their tests, the clock, and the memory limit for kept readings." >}}
  {{< card link="axes/" title="Property axes" subtitle="The sixteen Measure-Trex cmdlets." >}}
  {{< card link="streams/" title="Streams and grammars" subtitle="Stream scanners, token grammars, byte-pair encoders and presence filters." >}}
  {{< card link="types/" title="Types" subtitle="Every class and enumeration the cmdlets write and take." >}}
{{< /cards >}}

## Every cmdlet

| Cmdlet | Does |
|---|---|
| [Select-TrexMatch](matching/#select-trexmatch) | Finds every match of a TREX pattern in text, files or directories and writes each as a Trex.Match. |
| [Test-TrexMatch](matching/#test-trexmatch) | Tells whether a TREX pattern matches text or the files named. |
| [Get-TrexLine](matching/#get-trexline) | Writes an input's first lines, its last, or a range of them, as the `trex` command's head, tail and lines print them. |
| [New-TrexPattern](matching/#new-trexpattern) | Compiles a TREX pattern against the atoms in force, for reuse across commands and as an object with IsMatch, Find, FindAll, Replace and Split methods. |
| [New-TrexInput](matching/#new-trexinput) | Holds a text with the readings TREX keeps of it, for a script that reads one text more than once. |
| [Get-TrexFile](matching/#get-trexfile) | Lists the files a scan of the paths would read, without scanning them. |
| [Get-TrexFileType](matching/#get-trexfiletype) | Lists the file types -FileType and -ExcludeFileType take, each with the globs a file of it matches: ripgrep's types, under ripgrep's names. |
| [New-TrexIndex](matching/#new-trexindex) | Writes the index of each tree named at its root, so every later scan of the tree opens only the files that can match. |
| [Get-TrexIndex](matching/#get-trexindex) | Writes what the index at each tree's root holds. |
| [Edit-TrexText](rewriting/#edit-trextext) | Replaces each match of a TREX pattern with a rendered template or with what a script block returns for it. |
| [Protect-TrexText](rewriting/#protect-trextext) | Masks each match of a TREX pattern, keeping the fields named. |
| [Group-TrexMatch](grouping/#group-trexmatch) | Groups the matches of a TREX pattern by a rendered key, with the count of each and aggregates over a register's typed values. |
| [Get-TrexToken](records/#get-trextoken) | Lists the tokens TREX reads an input as, with each token's kind and its value parsed as that kind. |
| [Get-TrexDetection](records/#get-trexdetection) | Reports what an input is: the types its bytes read as, strongest first, each with its evidence and the lens that reads it, and the regions inside it that read as a type of their own. |
| [Get-TrexRecord](records/#get-trexrecord) | Splits an input into records: lines, paragraphs, blocks, or the other units TREX reads a record as. |
| [Get-TrexRecordShape](records/#get-trexrecordshape) | Lists the record shapes an input repeats, most frequent first: each distinct sequence of token kinds once, with how many records have it. |
| [Find-TrexRecord](records/#find-trexrecord) | Finds the records of an input that hold all, any, none or at least some number of the patterns given, and none of the patterns -Not gives. |
| [ConvertTo-TrexPattern](records/#convertto-trexpattern) | Infers the most specific TREX pattern every example matches, verified against each. |
| [ConvertFrom-TrexText](records/#convertfrom-trextext) | Converts lines of text to objects, one per line a pattern reads, with a property per field, as ConvertFrom-String does from a template. |
| [ConvertTo-TrexLiteral](records/#convertto-trexliteral) | Escapes a text so a TREX pattern matches it literally. |
| [Get-TrexRule](rules/#get-trexrule) | Lists the rules declared for the session, in a library, or in the rule files named, in declaration order. |
| [Invoke-TrexRule](rules/#invoke-trexrule) | Scans the rules declared in pattern files over text, files or directories, and writes each finding as a Trex.Finding. |
| [ConvertTo-TrexSarif](rules/#convertto-trexsarif) | Renders findings as one SARIF 2.1.0 document, for a CI system or an editor that reads one. |
| [Register-TrexAtom](atoms/#register-trexatom) | Declares an atom a pattern reads by name as `\{name}`: a byte shape, a kind fused from a pattern, or a named sub-pattern. |
| [Import-TrexAtom](atoms/#import-trexatom) | Declares every atom the pattern files say: their `let`, `kind`, `shape`, `shape-after`, `rule` and `test` lines, with a relative `@file` set read from beside each file. A directory reads as every `.trex` file under it, in path order. |
| [Get-TrexAtom](atoms/#get-trexatom) | Lists the atoms declared for this session, in a library, or shipped with TREX, in declaration order. |
| [Test-TrexAtom](atoms/#test-trexatom) | Runs the `test` lines declared for the session, a library, or the atoms TREX ships, and writes one result per line. |
| [Unregister-TrexAtom](atoms/#unregister-trexatom) | Removes atoms from the session or a library: by name, by the pattern file that declared them, by a directory files were imported from under, or all of them. |
| [New-TrexLibrary](atoms/#new-trexlibrary) | Makes a library: a set of atoms held in an object, passed to a cmdlet with -Library, which reads it in place of the session's atoms. |
| [Register-TrexLens](atoms/#register-trexlens) | Declares a lens a lens expression reads by name: an expression over the lenses TREX ships and the ones declared before it, as a `lens NAME = EXPR` line declares one. |
| [Get-TrexLens](atoms/#get-trexlens) | Lists the lenses a lens expression can name: the ones TREX ships, then the ones the session or a library declares, each with its kind, its source and what it reads. |
| [Get-TrexClock](atoms/#get-trexclock) | Writes the clock typed predicates read: the instant `now` is, whether it is fixed, the offset a timestamp with no zone is read at, and the order of a slash date's fields. |
| [Set-TrexClock](atoms/#set-trexclock) | Sets the clock typed predicates read, for every later scan in this PowerShell process. |
| [Get-TrexInfo](atoms/#get-trexinfo) | Writes the TREX engine's version and whether a CUDA device is present. |
| [Set-TrexLatticeMemory](atoms/#set-trexlatticememory) | Sets how much memory this PowerShell process may use for kept readings. |
| [Measure-TrexMagnitude](axes/#measure-trexmagnitude) | Reads the magnitude axis: each token's order of magnitude, its change from the token before, and the energy of the window behind it. |
| [Measure-TrexStress](axes/#measure-trexstress) | Reads the stress axis: how deeply the paired brackets nest at each token, how long the innermost has been held open, and how long all of them together. |
| [Measure-TrexFlow](axes/#measure-trexflow) | Reads the flow axis: the trend of a per-token signal, the magnitude by default, how long it has run one way, and where it reverses. |
| [Measure-TrexObservation](axes/#measure-trexobservation) | Reads the observation axis: the entropy of the classes behind each unit, ahead of it and around it, and the points where behind and ahead differ most. |
| [Measure-TrexEcho](axes/#measure-trexecho) | Reads the echo axis: which words, numbers and literals recur, how many times, and whether they recur at a regular distance. |
| [Measure-TrexOrbit](axes/#measure-trexorbit) | Reads the orbit axis: each token as the representative of its orbit under a symmetry, and how far the symmetry folds the input's vocabulary. |
| [Measure-TrexShape](axes/#measure-trexshape) | Reads the shape axis: each token's shape, the period at which the shapes repeat, and the regions that repeat like a table or a list of records. |
| [Measure-TrexRelation](axes/#measure-trexrelation) | Reads the relation axis: the graph an input's brackets, binding punctuation, adjacency and repeated content make, and what that graph's tree and its loops measure. |
| [Measure-TrexSpectral](axes/#measure-trexspectral) | Reads the spectral axis: the entropy, byte period, novelty and class mix of an input's bytes along its length, where they change, and the texture of each stretch between, prose, code, mathematics, data or mixed. |
| [Measure-TrexSeam](axes/#measure-trexseam) | Reads the seam axis: where an input divides into units, found where the text before a point stops predicting the text after it, read in both directions, with no dictionary. |
| [Measure-TrexMemory](axes/#measure-trexmemory) | Reads the memory axis: how far an input's bytes and its significant tokens depend on the ones before them. |
| [Measure-TrexRedundancy](axes/#measure-trexredundancy) | Reads the redundancy axis: how much of an input repeats bytes before it. |
| [Measure-TrexClock](axes/#measure-trexclock) | Reads the clock axis: how the timestamps of an input's lines move, in the order the file writes them. |
| [Measure-TrexSiblings](axes/#measure-trexsiblings) | Reads the siblings axis: where a set of files of one kind match and where they differ, position by position or with their units paired by content. |
| [Measure-TrexGravity](axes/#measure-trexgravity) | Reads the pair field: how much more or less often each type of unit follows another at each gap than chance alone would, and three readings taken from it. |
| [Measure-TrexContext](axes/#measure-trexcontext) | Reads the context axis: each token read against what surrounds it. |
| [New-TrexStreamScanner](streams/#new-trexstreamscanner) | Begins a scan of input that arrives in pieces: a Trex.StreamScanner whose Push method takes each chunk and gives back the matches no later chunk can change, and whose Finish method gives back the rest. |
| [New-TrexGrammar](streams/#new-trexgrammar) | Compiles a token grammar for Invoke-TrexGrammar and as an object with Parse, Test, CountParses, BestProbability, TotalProbability, Segment, CountSegmentations and BestSegmentationProbability methods. |
| [Invoke-TrexGrammar](streams/#invoke-trexgrammar) | Parses text against a token grammar and writes the parse tree, or with -Count, -Best or -Probability a value over every derivation. |
| [New-TrexBpe](streams/#new-trexbpe) | Learns a byte-pair encoder from a corpus. |
| [Import-TrexBpe](streams/#import-trexbpe) | Reads a byte-pair encoder from a model file, one Export-TrexBpe or the `trex` command's `bpe train` wrote. |
| [Export-TrexBpe](streams/#export-trexbpe) | Writes a byte-pair encoder's model to a file, one merge a line with its two symbols separated by a tab, which Import-TrexBpe and the `trex` command's `bpe encode --model` read. |
| [ConvertTo-TrexBpe](streams/#convertto-trexbpe) | Splits text into a byte-pair encoder's subwords, writing each subword. |
| [New-TrexPrefilter](streams/#new-trexprefilter) | Builds a presence filter over a corpus, as an object whose MightContain method answers whether a literal might occur in it. |
| [Test-TrexPrefilter](streams/#test-trexprefilter) | Tests literals against a presence filter built over a corpus, or with -Verify every filter's contract over it. |
