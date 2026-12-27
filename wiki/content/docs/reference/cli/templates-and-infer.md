---
title: trex templates and trex infer
linkTitle: templates, infer
weight: 7
---

## `trex templates`

```text
trex templates [FILE|FOLDER|-]... [OPTION]...
```

`trex templates` lists the forms of the lines in a file, with the number of lines for each form:

```console
$ cat jobs.log
job 17 started on web1
job 17 done in 420ms
job 18 started on web2
job 18 done in 95ms
$ trex templates jobs.log
2  job <number> done in <duration>
2  job <number> started on <word>
```

| Option | Effect |
|---|---|
| `--pattern` | Prints each form as a TREX pattern. |
| `--rare` | Prints only the rare forms. |
| `--cut N`, `--cut N%` | The number or the share of lines below which a form is rare. |
| `--against FILE` | Marks each form as `shared` or `novel`, compared with another file or folder. |
| `--novel` | With `--against`, prints only the forms that the other file does not have. |
| `--record UNIT`, `--record-start PATTERN`, `--record-span PATTERN` | Uses records of several lines in place of lines. |
| `--json` | Prints the forms as JSON. |
| `--text TEXT` | Reads this text. |
| `--head N`, `--tail N`, `--lines A..B` | Reads only this part of each file. |
| `--lib`, `--kind`, `--shape`, `--shape-after`, `--let`, `--declare` | [Declarations](../scan/#declarations). A form then has the names of [your tokens](../../building-patterns/templates/#declared-tokens). |
| `--hidden`, `--no-ignore`, `--binary`, `--no-open` | The files to read, as in [`trex scan`](../scan/#files). |

Each form in the JSON output has these parts:

| Name | Meaning |
|---|---|
| `count` | The number of lines. |
| `readable`, `pattern` | The form for a reader, and as a pattern. |
| `rare` | Whether the form is rare. |
| `novel` | Whether the other file does not have it, or `null` without `--against`. |

## `trex infer`

```text
trex infer EXAMPLE EXAMPLE... [OPTION]...
trex infer --mark LINE... [LINE...] [OPTION]...
```

`trex infer` makes a pattern that fits every example:

```console
$ trex infer 'job 17 done in 420ms' 'job 18 done in 95ms'
"job" \N "done" "in" \R
```

With `--mark`, you mark the values in a line, and the pattern saves them under these names:

```console
$ trex infer --mark 'job {id:17} done in {time:420ms}' 'job 18 done in 95ms' --pattern
^ "job" (\N):id "done" "in" (\R):time ~<($ .)
```

| Option | Effect |
|---|---|
| `-f FILE` | Reads the examples from a file. |
| `--not EXAMPLE` | Gives an example that the pattern must not match. |
| `--anchored`, `--unanchored` | The pattern matches whole lines, or parts of a line. |
| `--mark LINE`, `--marks FILE` | Lines with marked values, such as `{id:17}`. |
| `--field NAME=VALUE` | Names a value in place of a mark. |
| `--marked` | Also reads marks in the other lines. |
| `--no-mint`, `--mint-shapes` | For a value that is no kind of token: describes it by its nearest kind, or by its characters. |
| `--lib`, `--kind`, `--shape`, `--shape-after`, `--let`, `--declare` | [Declarations](../scan/#declarations). |
| `--pattern`, `--json`, `--lib-file` | Prints only the pattern, a report as JSON, or a pattern file. |

[Building patterns](../../building-patterns/) describes both commands in detail.
