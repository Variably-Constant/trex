---
title: Architecture
linkTitle: Architecture
weight: 40
---

## Module map

Every public module of the `trex` crate.

| Module | Responsibility |
|---|---|
| `action` | The action reading: the magnitude energy `sum(m^2)` and the stress load `sum(depth)` combined over a span. |
| `ast` | The pattern AST the parser emits and the engines consume, with quantifier normalization and the predicates the streaming, pipeline and device paths route on. |
| `bpe` | Learned subword tokenization (byte-pair encoding). |
| `builder` | A pattern built with its readings named, rather than parsed. |
| `byte_dfa` | The determinizer over a byte-grain automaton, built as it is walked. |
| `byte_lex` | The lexer's recognizers as byte automata. |
| `byte_nfa` | A byte-grain nondeterministic automaton and the simulation that reads it. |
| `byte_search` | A raw search: a byte-pattern matched anywhere in an input's bytes, one pass giving the leftmost-first matches and each one's leftmost-longest end. Also what `trex grep` reads lines with: the scout that finds where a match can start by a byte search, the line search that says which lines have one, and the end search that gives a printed match's end. |
| `byte_simd` | SIMD substring search (x86-64-v4, v3, v1 or scalar, chosen at run time, each returning the scalar path's position) under the content guard. |
| `bytepat` | Byte-patterns, read in one of two places: between backticks, matching a token's bytes whole, and as a raw search, matching anywhere in the input. |
| `canon` | The canonical representative of a symmetry orbit. |
| `captures` | A capture buffer the caller owns and refills, and the pattern properties fixed before any input is seen. |
| `context` | The [rolling context](../../reference/axes/context/): every axis folded over a sliding window at the token and unit grains, and the agreement of the grains' boundaries. |
| `cursor` | Matches taken one at a time, and the operations that stop before the end. |
| `curvature` | For each edge of the relation graph, how many neighbors its two ends share: positive in a dense region, negative at a bridge. |
| `custom` | The declarations a lex and a parse share: token shapes, token kinds declared from patterns over the stream, and the named sub-patterns `\{name}` inlines. |
| `decoded` | The decoded content of an encoded token: a base64 blob's bytes, a JSON Web Token's header and payload. |
| `dual_grain` | Lexing and matching on two threads as a producer and a consumer ([dual-grain scanning](../dual-grain/)). |
| `e8` | The E8 root lattice and its Weyl group, the symmetry under the deepest `orbit` rung. |
| `echo` | The [echo axis](../../reference/axes/echo/): whether each token's content occurs elsewhere, how often, how far away and how regularly. |
| `edit` | Edit distance over whole tokens: whether one text is within `k` character insertions, deletions or substitutions of another. |
| `encoding` | Input transcoding: UTF-32, UTF-16 or UTF-8 selected by a byte-order mark, BOM-less UTF-16 detected by a strict decode, and UTF-16 read only where the decoded text reads as text by `measured`. UTF-16 is decoded as a lattice reading in `encoding::utf16`: its 2 KB chunks are read across the cores and joined, a surrogate pair cut at a chunk's edge is settled by the join, the strict checks are read from the same pass, and a map back to the units is kept a chunk at a time. |
| `ends_simd` | The leftmost, non-overlapping selection: the first anchor in a range whose longest match ends past it, found a vector at a time. |
| `engine` | The set-reachability engine with its register environment, for the patterns the single-pass engine routes away. |
| `entanglement` | The count of enclosure, operator and reuse edges crossing each cut of the token stream. A cut with none splits two independent parts. |
| `explain` | What a match is made of, for `--explain`: the kinds of its tokens, the guard each passed, every axis the pattern read there, and the rung that answered. |
| `files` | The inputs a command reads: a tree walk under ignore rules, the binary check, the line and column of a byte offset, and a unified diff of a rewrite's edits. |
| `flow` | The [flow axis](../../reference/axes/flow/): the windowed slope, direction, momentum and reversals of any per-token signal. |
| `follow` | Files followed as they grow: the bytes appended to each, and a note where one was truncated, replaced or removed. |
| `gauge` | A term with each bound name replaced by its de Bruijn index, so terms that differ only by renaming compare equal. |
| `geodesic` | The shortest-path distance between two tokens through the relation graph, read against their distance in the stream. |
| `gpu` | The CUDA SIMT scan backend (the default `gpu` feature), which detects the device at run time and runs on the CPU where there is none. Also `gpu::places`: where a pattern can start in the files a resident keeps in device memory, and the line feeds of each of their chunks. |
| `grammar` | A parser generator over the typed tokens: named rules, left recursion as precedence, EBNF quantifiers and groups, and a semiring chart. |
| `gravity` | The pull the input shows one unit type to have on another at a gap, and the readings taken from it. |
| `holography` | Whether the sequence of open and close bracket events alone reconstructs the lexer's bracket pairing. |
| `index` | An index over a tree that says which files a pattern cannot match, so a scan never opens them. |
| `infer` | Pattern inference: the most specific pattern every example matches, read off an alignment of their token sequences. |
| `isa` | Which instruction-set rung this CPU can run, and which extensions beside it, resolved once. |
| `kind_route` | A pattern that is a fixed sequence of token kinds, such as `\W \N`, answered over the lexer's chunk parts in place. Also an open run of one kind then such a sequence, such as `\W+ \N`, answered one run at a time: over the runs of the kind stream, each stretch of tokens of one kind in a row read as one entry, where an input keeps them because they are long enough, and a token at a time otherwise. |
| `lattice` | The monoid lattice: an input's readings (its byte cuts, token presence, restart points, kept lex, axis profiles and content key) on one 2 KB chunk grid, each made on first need across the cores and kept within the memory limit. Every reading obeys one law: the reading of two pieces placed end to end is the join of their readings, at any byte. So the tuple of an input's readings is itself a monoid under concatenation, any span is a few joins, and a reading made in pieces on any cores, lanes or device is the reading made in one pass. `Input` carries bytes with their lattice, `Pyramid` keeps a reading of each chunk and of each run of chunks, `ContentKey` tells the bytes a lattice was made of from a buffer changed since, `plain` keeps a plain call's lex for a later call over the same buffer, and `lenses` keeps the whole reading of the input through each lens expression asked for, so a second operation through the same lens decodes and cuts nothing again. |
| `lexer` | Bytes to typed tokens with bracket pairing. A multi-byte letter joins its word, and a CJK run is one token. |
| `library` | The shipped library: named token kinds with a shape and, where a standard defines one, a checksum guard, and named sub-patterns. |
| `magnitude` | The [magnitude axis](../../reference/axes/magnitude/): each token's order of magnitude, with its energy and gradient. |
| `measured` | The measured detectors: pixel rows, PCM streams, machine code, random bytes and logs read from the bytes' structure by rules measured on real data, and the fused reading that tells text a UTF-16 decode made from data decoded. |
| `nfa` | The single-pass engine, a Pike-style virtual machine over the token stream, and the device's bit-NFA tables. |
| `observation` | The [observation axis](../../reference/axes/observation/): byte-class entropy read from past-only, future-only and centered windows, and where they disagree. |
| `orbit` | The [orbit axis](../../reference/axes/orbit/): a token's class under a symmetry such as case, shape or notation. |
| `paint` | Color for reports: the depth a console renders, the roles a report paints, and the overrides `--colors` spells. |
| `parallel_lex` | Tokenization across cores, byte-identical to the serial lexer. |
| `parser` | A pattern string parsed into a pattern AST. |
| `pattern_set` | Many patterns matched against one input from one lex. |
| `posix` | Grep's basic and extended regular expressions, read as GNU grep reads them under a UTF-8 locale and written as the raw search that finds the same lines, the line being the whole input. |
| `prefilter` | Approximate-membership filters over a corpus's n-grams (Bloom, Cuckoo, Xor) answering whether a literal might occur, with no false negatives. |
| `prior_cache` | The baked prior laid out on disk as the coder's tables and mapped rather than decoded (the `compress` feature). |
| `profile` | The per-axis monoid that lifts a token reading to any unit above it. |
| `quantity` | Physical quantities: a number with a unit symbol, compared within the unit's family after normalizing to its base unit. |
| `records` | The units a record query (`--all`, `--any`, `--none`, `--at-least`) tests: lines, paragraphs, runs between matches, or regions an axis finds. |
| `relation` | The [relation axis](../../reference/axes/relation/): enclosure, operator, adjacency and reuse edges between tokens. |
| `report` | The text of a scan's report for every surface: a match, its registers and an explanation as JSON, and lines with their matches painted. |
| `resident` | The process a large `trex grep` leaves behind it, which the searches after it ask through a folder of mapped files, frame rings and doorbells so they start no worker pool of their own. It starts detached, with none of the run's handles, and on Windows from a copy of the binary. |
| `resonator` | A bank of complex-pole resonators over any symbol stream: period and phase at byte, token and unit grain. |
| `rewrite` | Template substitution over matches: match, render, splice. |
| `route_table` | The routes a scan through an input can take, by name, down which a measurement sends a scan one route at a time. Also what an input's lattice keeps when a scan reads it, and a file's stamp, its length and write time, by which a keeper tells a changed file from the one it kept. |
| `rule_scan` | The rules of pattern files scanned over an input, each finding reported under its rule with its message, severity and fix. |
| `seam` | The [seam axis](../../reference/axes/seam/): segmentation where the stream stops predicting itself, read in both directions. |
| `shape` | The [shape axis](../../reference/axes/shape/): each token's shape, the period at which shapes repeat, and the regions that repeat like a table. |
| `spectral` | The [spectral axis](../../reference/axes/spectral/): the texture, entropy and period of the byte stream at each position. |
| `streaming` | Chunk-fed scanning that recovers exactly the matches a whole-input scan produces. |
| `stress` | The [stress axis](../../reference/axes/stress/): nesting depth, how long open spans stay open, and where a deep structure closes. |
| `supertoken` | The unit above the token: a run of tokens collapsed to a role-tagged unit, with no grammar. |
| `tandem` | CPU and GPU batch dispatch through the scheduler's hybrid join (the default `tandem` feature, which implies `gpu`). |
| `templates` | Log-template mining: lines grouped by token-kind silhouette, and the rarity of each line's template. |
| `token` | The typed-token contract the lexer and the engines share: kinds, spans, bracket mates, kind codes. |
| `tokutil` | Token utilities the axes share: significant-token lexing, a hasher for pre-hashed keys, and the identifier-shape classifier. |
| `topology` | The relation graph's components, independent cycles `b1 = E - V + b0`, and Euler characteristic. |
| `trace` | Which rung of a ladder answered a call. |
| `typed` | Typed value predicates: a kind atom's `{...}` body compared in the type's own units. |
| `window` | The part of an input a head, a tail or a line range selects, and readers that fetch only that much. |

## Supertokens

A supertoken is a run of tokens read as one unit with a structural role. A run ends at a `;`, a
newline or a paired bracket, and is at the depth of the brackets around it, so the arguments
of a call are a supertoken one level deeper than the call's name. Its role is read from its
punctuation and its brackets, never from a language's keywords, as the first of these it fits:

| Role | Which runs take it |
|---|---|
| `call` | A run that ends in a word an opening bracket follows. |
| `assign` | A run that has a lone `=`. |
| `kv` | A run that opens with a word and a `:`. |
| `list` | A run that has two or more commas. |
| `numeric` | A run that has a number, and at least as many numbers as words. |
| `plain` | A run that is none of these. |

It is the chunk of shallow parsing, a run read as one phrase with no grammar, except that the
brackets nest it. `x = 1` and `let x = 1` are both assignments and `foo(a, b)` is a call whatever
the language, so one reading holds for code, configuration, logs and prose:

```console
$ trex scan '@super .' --format '${0} | ${@super.role} | depth ${@super.depth}' --text $'x = 1\nlet x = 1\nx: 1\nfoo(a, b)\nred, green, blue\n12 34 5\nhello world'
x | assign | depth 0
let | assign | depth 0
x | kv | depth 0
foo | call | depth 0
a | plain | depth 1
red | list | depth 0
12 | numeric | depth 0
hello | plain | depth 0
```

`@super` and `@super:ROLE` anchor a pattern on supertokens
([pattern syntax](../../reference/pattern-syntax/#axis-predicates-and-anchors)), `--record unit`
and `unit:ROLE` make each one a record ([record units](../../reference/records/#record-units)),
and `${@super}` reads the supertoken a match is in. Seam, observation, flow, gravity and context read
supertokens as a grain of their own, and echo's `--structure` keys them by role.

## Execution surfaces

The same pattern and the same matches are reachable through several backends, chosen by the
caller. Each returns exactly what a plain whole-input scan returns.

| Surface | Entry | What it adds |
|---|---|---|
| Whole-input scan | `scan` | The default: a route where one answers, then the single-pass engine, then the set-reachability engine ([the engine](../the-engine/)). |
| Streaming | `scan_chunked` / `StreamScanner` | Feeds the input in chunks of any size and recovers the whole-input match set. A match commits only once no later byte can change it, which for an unbounded pattern means once no attempt still running reaches back over the cut. |
| Parallel tokenization | `parallel_lex::lex_parallel` | Lexes a large input across cores, stitched byte-identical to the serial lexer. |
| Dual-grain pipeline | `scan_dual_grain` | Runs lexing and matching on two threads as a producer and a consumer. |
| Device backend | `scan_gpu`, `GpuTokens` | Maps the all-starts scan onto a GPU for the alternation-free subset: typed atoms, magnitude tests, literals, byte classes, spectral tests against a per-token reading of the field the host builds, and one-token back-references with host-resolved captures (a bind and a spectral test do not share a device pattern). `GpuTokens` keeps the tokens and their properties on the device across scans, and `upload_with_spectral` keeps the spectral reading there too. It falls back to the engine for any other pattern, and when no device is present. |
| Rewrite | `rewrite` / `rewrite_with_backend` | Replaces each match with a rendered template. |

The device backend compiles its kernel to PTX at build time and loads it through the driver at
runtime, so a deployed binary needs only the graphics driver, not a full toolkit. Its
eligibility gate keeps the device and the engine from ever disagreeing: a pattern the device
cannot represent runs on the engine instead. The automatic router of `scan_with_backend`, which
the bindings' automatic backend calls, places a pattern that reads only each token's kind by what
has been measured on this host at the input's size: the engine alone, or the input's anchors split
between the cores and the device at once, the share set by each side's measured cost. The first
two calls at a size race both sides and store what they measure, so later calls at that size read
the answer, and a scan the engine is measured to win never starts the device. A pattern that
reads a property stays on the cores. A command does not race: `trex scan`, `trex rewrite` and the
commands built on them run their scans on the engine unless `--gpu` forces a device attempt, as
the library's plain scan does, so a command never starts the device in its own process; a
resident answering a command reaches the device by the fixed order's route for a file it holds
on the device. `--cpu` forces the engine.

## Regex parity

On the subset TREX shares with a regular expression - literals, `\N`, `\W`, `.`, sequence,
`|`, and the greedy and lazy quantifiers - the single-pass engine reports the spans the `regex`
crate reports. The measurement is `tests/conformance.rs`: it generates a pattern as one abstract
tree, renders it to both syntaxes so the two are equivalent by construction, and compares spans
over generated corpora against the crate's PikeVM, its reference machine. The test runs 20,000
cases at depth 6 by default, and `TREX_CONFORMANCE_CASES` and `TREX_CONFORMANCE_DEPTH` widen it:

| Cases | Depth | Comparisons | Single-pass engine disagrees | Set-reachability engine disagrees |
|---|---|---|---|---|
| 20,000 | 6 | 118,520 | 0 | 73 |
| 50,000 | 6 | 296,592 | 0 | 172 |
| 6,000 | 10 | 35,992 | 0 | 54 |

The engine lays a loop out as the crate's compiler does, so the two rank the same derivations
the same way: a loop head is a plain split, a thread that returns to a head it already reached
at this position is dropped, and a star over a body that can match empty is laid out as
`(P+)?`. Where Perl and the crate differ - a loop iteration that matched empty ends the loop in
Perl and is dropped as a duplicate in the crate, which then tries the body's other alternatives
before the exit - TREX follows the crate.

The set-reachability engine, which runs only the constructs the single-pass engine routes away,
is compared on the same cases. Its disagreements are nested quantifiers with a lazy inner, where
it returns several shorter matches in place of one: `(((\N \W . | .) (\N*){2,3}? . | \N*? | \W+?))+ .`
over `792 foo 313 baz` is the one match `[0..15]` on the single-pass engine and the PikeVM, and
`[0..11]`, `[12..15]` on the set-reachability engine. The test prints every such case on each
run.
