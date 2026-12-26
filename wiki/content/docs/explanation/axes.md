---
title: The axes
linkTitle: The axes
weight: 15
---

An axis measures one property at every place of a text, such as the size of a number or the depth of the brackets. The
[reference](../../reference/axes/) shows how to use each axis. This page explains what they compare, and how similar axes differ.

## Which units an axis reads

Each axis has a usual unit:

| Usual unit | Axes |
|---|---|
| Bytes | Spectral, observation, seam, redundancy, memory, siblings |
| Tokens | Magnitude, flow, context, echo, orbit, shape, stress, relation, gravity |
| Times | Clock |
| Lines, sentences and paragraphs | Units |

- Bytes are useful for data that has no words, such as a picture, or a text without spaces.
- Tokens are useful for logs, tables and code. A number is one token, no matter how many digits it has.

Most axes have the option `--grain` for another unit: `byte`, `token` or `super`. A *supertoken* is a group of tokens that TREX reads as
one unit, such as a call or a list.

## How far an axis looks

| Axis | Compares a place with |
|---|---|
| Magnitude | The numbers directly before it. |
| Clock | The time before it. |
| Flow, spectral | The text shortly before it. |
| Observation, seam | The text on both sides. |
| Context | The earlier values that you choose, such as those with the same name. |
| Stress | The brackets that are open at this place. |
| Shape | The tokens at regular distances from it. |
| Gravity | The tokens before it, with counts from the whole text. |
| Echo, units, redundancy, relation, orbit | All places of the text. |
| Memory | Places at growing distances, up to a quarter of the text. |
| Siblings | The same place in other files. |

So echo finds a word again after any distance. Spectral shows only that the text changes at a place.

## Which axis for a number

| Question | Axis |
|---|---|
| Is this number much larger than the one before? | Magnitude |
| Is it large for this name or this column? | Context |
| Do several numbers in a row rise or fall? | Flow |

The number 95000 is a jump after 1200, but it is normal for a column with sizes in bytes. In such a file, use context.

## Which axis for repeated text

| What is repeated | Axis |
|---|---|
| A word or a value | Echo |
| A whole line, sentence or paragraph | Units |
| Any row of bytes, also a part of a line | Redundancy |
| The same value in another spelling | Orbit |
| The form of the lines, with other values | Shape |

## Which axis for a change in the text

| Question | Axis |
|---|---|
| What kind of text is each part, such as code or prose? | Spectral |
| At which place does another kind of text start? | Observation |
| Where does a text without spaces divide into words or records? | Seam |
| Which token does not fit the ones before it? | Gravity |

Spectral reads only the text before a place, so it shows a change some characters late. Observation compares both sides, so it finds the
place itself.

## Which axis for the length of a record

| Data | Axis |
|---|---|
| Every record has the same number of bytes | Spectral |
| Every record has the same tokens, but values of different lengths | Shape |
| Unknown data | Memory |

## Two axes in one pattern

Many axes are conditions in a pattern, and one pattern can use several axes. This is the log of a queue:

```console
$ cat queue.log
2026-03-02 08:00:00 queue 3 jobs
2026-03-02 08:00:10 queue 4 jobs
2026-03-02 08:00:20 queue 3 jobs
2026-03-02 08:04:20 queue 41000 jobs
2026-03-02 08:04:30 queue 4 jobs
2026-03-02 08:09:30 queue 5 jobs
```

It has two pauses and one large number. This pattern finds the place where both occur together:

```console
$ trex scan '\T:before [^\T]*? \T{>+1m:before}:after "queue" \N{>+1:phase}:jobs' queue.log --format '${after}: ${jobs} jobs'
2026-03-02 08:04:20: 41000 jobs
```

| Part | Meaning |
|---|---|
| `\T:before [^\T]*?` | A time, and the rest of its line. |
| `\T{>+1m:before}:after` | The next time, if it is more than one minute later. |
| `\N{>+1:phase}:jobs` | A number that is at least ten times as large as the usual one at this place in the line. |

[Conditions on measurements](../../reference/pattern-syntax/axis-conditions/) lists the conditions of all axes.

## One axis for the values of another

Flow can also measure the depth of the brackets, and echo can compare words without regard to upper and lower case:

| Command | Shows |
|---|---|
| `trex flow --signal stress FILE` | Where the nesting of brackets grows and shrinks. |
| `trex flow --signal length FILE` | Where the tokens become longer or shorter. |
| `trex echo --group case FILE` | Repeated words, with `ERROR` and `error` as the same word. |
| `trex shape --group case FILE` | The form of the lines, without regard to case. |
