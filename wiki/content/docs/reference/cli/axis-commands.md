---
title: Axis commands
linkTitle: Axis commands
weight: 10
---

An axis is one property that TREX can measure at every place of a text, such as its nesting depth. Each command below
measures one axis and prints a summary:

```console
$ trex stress --text 'f(a, g(b, h(c)))'
trex stress: 16 bytes, 14 tokens, max depth 3, 2 peak(s), 1 fracture(s)
  peak load: 16 (depth 2, strain 6)
```

Each command accepts a `FILE` or `--text TEXT`, except for `trex siblings`, which compares two or more files. The page of each axis
describes its options and its output.

In a compressed file, such as `app.log.gz`, a command measures the text inside. A path such as `release.zip/startup.log`
names a file in an archive. For the bytes of the compressed file itself, add `--no-open`.

## Commands

| Command | What it measures |
|---|---|
| [`trex spectral`](../../axes/spectral/) | The kind of text, and how evenly the bytes are used. |
| [`trex seam`](../../axes/seam/) | The places where a text divides into parts. |
| [`trex redundancy`](../../axes/redundancy/) | Copies of earlier text. |
| [`trex memory`](../../axes/memory/) | How much one place of a file shows about later places. |
| [`trex shape`](../../axes/shape/) | The forms of lines and tokens, and tables. |
| [`trex orbit`](../../axes/orbit/) | Different spellings of one value. |
| [`trex magnitude`](../../axes/magnitude/) | The size of numbers, and unusual ones. |
| [`trex stress`](../../axes/stress/) | How deep brackets are nested. |
| [`trex flow`](../../axes/flow/) | Whether values rise or fall. |
| [`trex clock`](../../axes/clock/) | How the times in a log move. |
| [`trex observe`](../../axes/observation/) | Places where one kind of text ends and another one starts. |
| [`trex echo`](../../axes/echo/) | Repeated words and values. |
| [`trex relation`](../../axes/relation/) | Tokens that belong to each other. |
| [`trex gravity`](../../axes/gravity/) | How well each token fits the tokens around it. |
| [`trex siblings`](../../axes/siblings/) | What several files have in common. |
| [`trex context`](../../axes/context/) | The values that a token is compared with. |
| [`trex units`](../../axes/units/) | Units such as lines and sentences, compared with earlier ones. |

## Options of most commands

| Option | Effect |
|---|---|
| `--grain byte`, `token`, `super` | Measures bytes, tokens or supertokens. A supertoken is a group of tokens. |
| `--field` | Prints the value at each place. |
| `--limit N` | Prints at most N lines of a list. `observe` does not have it. |
| `--json` | Prints JSON, for `spectral`, `seam` and `shape`. |
| `--lib`, `--kind`, `--shape`, `--shape-after`, `--let`, `--declare` | [Declarations](../scan/#declarations). |

`--field` works with `context`, `echo`, `flow`, `gravity`, `magnitude`, `observe`, `relation`, `seam` and `stress`.

A list that `--limit` cuts ends with a line that gives the number of the entries it left out.

`clock`, `redundancy`, `seam`, `siblings` and `spectral` accept no declarations. `observe` and `gravity` accept them with
`--grain token` and `--grain super`.

## The units of `--grain super`

`--layer NAME` chooses the units. It also works with `context` and `units`, which always measure units.

| Name | One unit is |
|---|---|
| `role` | A supertoken with one function, such as a call or a list. |
| `line` | A line. |
| `sentence`, `clause`, `paragraph`, `document` | A part of a text. |
| `record` | A row of a table, or a record of a JSON Lines file. |
| `partition` | A part that you give with `--partition FILE`, one on each line, as its start and its end in bytes. |

Without `--layer`, a log uses `line`, a prose text uses `sentence`, and any other text uses `role`.

With `--grain super`, `orbit` also needs `--fields`, and `relation` needs `--references`.

All commands except `flow`, `gravity` and `observe` then list the supertokens. If there are 48 or more, the list is a selection of
24 to 36 supertokens at equal distances. The line above the list gives the distance:

| Above the list | Meaning |
|---|---|
| `all 9` | The list has all 9 supertokens. |
| `every 6 of 149` | The list has the first supertoken, the seventh, the thirteenth, and so on. |
| `the first 5 of 149` | The list has the first five, because of `--limit 5`. |

Python and PowerShell always return all supertokens.

## Where a sentence ends

`--sentence-marks` gives the signs that end a sentence:

| Value | A sentence ends |
|---|---|
| `marks` | At each `.`, `!` or `?` before a space. |
| `no_lowercase` | The same, but not if the next word starts with a small letter. This is the default. |
| `not_abbreviated` | The same as `no_lowercase`, but not after an abbreviation or a single capital letter. |

`--line-ends` gives the effect of the end of a line:

| Value | Effect |
|---|---|
| `no_lowercase` | It ends a sentence, but not if the next line starts with a small letter. This is the default. |
| `never` | It does not end a sentence. |

`--clause-marks` gives the signs that end a clause, which is a part of a sentence:

| Value | A clause ends |
|---|---|
| `every` | At `,`, `;`, `:` or a dash. This is the default. |
| `strong` | The same, but not at a comma. |

An empty line always ends a sentence, a clause and a paragraph.

## `trex seam` with the compress feature

These options are only in a build with `--features compress`. They are for people who develop compression models.

| Option | Effect |
|---|---|
| `--compress` | Prints the estimated size under each model. |
| `--warm-file FILE`, `--warm-bytes N` | Lets the model read this text first. |
| `--bench-coder`, `--chunks N` | Measures the speed. |
| `--archive-dir FOLDER` | Compares single files with one stream of all files. |
| `--build-model TEXT OUT` | Makes a model from a text, and writes it. |
| `--model-vigilance R`, `--model-topk N` | Leaves out parts of the model that add little, and keeps the N most frequent. |
| `--merge-model A B WEIGHT OUT` | Adds model B to model A. |
| `--prune-model IN OUT R` | Makes a model smaller. |
