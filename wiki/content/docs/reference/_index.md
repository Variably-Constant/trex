---
title: Reference
linkTitle: Reference
weight: 3
sidebar:
  open: true
---

The complete specification. Every command, every atom and operator, every property axis, the
Rust library API, and the Python and PowerShell modules.

{{< cards >}}
  {{< card link="cli/" title="Command reference" subtitle="Every command, its flags, and verified output." icon="terminal" >}}
  {{< card link="pattern-syntax/" title="Pattern syntax" subtitle="Every token atom, operator, binding form, lens, axis predicate, and anchor." icon="code" >}}
  {{< card link="axes/" title="Property axes" subtitle="One page per axis: spectral, seam, shape, orbit, magnitude, stress, flow, observation, echo." icon="chart-bar" >}}
  {{< card link="rust/" title="Rust" subtitle="The crate's items by task, each linking its examples." icon="cube" >}}
  {{< card link="python/" title="Python" subtitle="The trex module: patterns, matches, sets, streams, and the command line's questions as calls." icon="code" >}}
  {{< card link="powershell/" title="PowerShell" subtitle="The Trex module: 61 cmdlets over the whole command line, with every type they write." icon="terminal" >}}
  {{< card link="matching/" title="Matching" subtitle="Finding a pattern's matches in text, files and directory trees, and the reports a scan writes about them." >}}
  {{< card link="windows/" title="Windows" subtitle="The first lines of an input, its last, or a range, read from the nearer end, for any scan, rewrite or table." >}}
  {{< card link="rewriting/" title="Rewriting" subtitle="Replacing each match with a rendered template or a function's result, spliced into the input." >}}
  {{< card link="redaction/" title="Redaction" subtitle="Masking every match while keeping the fields named, with guarded kinds deciding what is masked." >}}
  {{< card link="aggregates/" title="Aggregates" subtitle="Grouping matches by a rendered key, counting each group, and totaling a register's typed values." >}}
  {{< card link="records/" title="Records" subtitle="Cutting an input into records, from lines to units found with no delimiter, and querying which patterns each has." >}}
  {{< card link="detection/" title="Detection" subtitle="What an input is: the types its bytes read as, with the evidence and the lens for each, and its regions." >}}
  {{< card link="building-patterns/" title="Building patterns" subtitle="Patterns written from text: a log's templates, the pattern a set of examples shares, and field extractors." >}}
  {{< card link="pattern-files/" title="Pattern files" subtitle="Declarations of named atoms, kinds, shapes and fields, and the rules a scan reports findings for." >}}
  {{< card link="tools/" title="Tools" subtitle="Tree indexes, scans of input in pieces, token grammars, byte-pair encoders, presence filters and the compressor." >}}
{{< /cards >}}
