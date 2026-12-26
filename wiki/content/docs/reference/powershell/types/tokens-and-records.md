---
title: Tokens and records
linkTitle: Tokens and records
weight: 2
---

These are the objects of the cmdlets for [records and tokens](../../records/).

## Token

One token from [Get-TrexToken](../../records/#get-trextoken):

```powershell
PS> Get-TrexToken '{"port": 8080}' -Lens json | Format-Table Kind, Text, Value, Path

Kind   Text   Value Path
----   ----   ----- ----
name   "port" port  /port
number 8080   8080  /port
```

| Property | Type | Contents |
|---|---|---|
| `Kind` | `string` | The kind, such as `number`, `word` or `ip`, or one of your own [names](../../atoms/). |
| `Text` | `string` | The text of the token. |
| `Value` | `object` | The typed value, or `$null`. See [the types of values](../../objects-and-values/#the-types-of-values). |
| `Start`, `Length` | `long` | The position in the text, in characters. |
| `SourceStart`, `SourceLength` | `long` | The position before a lens decoded the data. For a file, it counts bytes. |

Tokens of structured data have more properties:

| Property | Type | Contents |
|---|---|---|
| `Path` | `string` | The place in JSON, YAML, XML or a table, such as `/port`. |
| `Member` | `string` | The part of an archive or a program, such as `docs/a.txt`. |
| `Row`, `Column` | `string` | The row and the column in a database. |
| `Fields` | Hash table | More values, for example the pitch of a note in a MIDI file. |

## Unit

One supertoken from `Get-TrexToken -Supertokens`. A supertoken is a group of tokens that TREX reads as one unit, such as a row of a
table:

| Property | Type | Contents |
|---|---|---|
| `Layer` | `string` | The layer, such as `rows` or `cells`. |
| `Role` | `string` | What the unit is, such as `row`. |
| `Start`, `Length` | `long` | The position, in characters for a text and in bytes for a file. |
| `Fields` | Hash table | More values, such as the number of cells. |
| `Member` | `string` | The part of an archive or a program. |

## Detection

The result of [Get-TrexDetection](../../records/#get-trexdetection):

| Property | Type | Contents |
|---|---|---|
| `Path` | `string` | The file, or `$null` for a text. |
| `Length` | `long` | The size, in characters for a text and in bytes for a file. |
| `Types` | [DetectedType](#detectedtype)`[]` | The types of the whole input. The strongest type is first. |
| `Regions` | [DetectedRegion](#detectedregion)`[]` | The parts with a type of their own. |
| `Lines` | `string[]` | The lines that `trex detect` prints. |

## DetectedType

One type of a file, a text or a part:

| Property | Type | Contents |
|---|---|---|
| `Name` | `string` | The type, such as `png` or `json`. |
| `What` | `string` | A short description. |
| `Category` | `string` | The [category](../../../detection/results/), such as `image`. |
| `Strength` | `string` | How certain the result is: `read`, `confirmed`, `signature`, `measured` or `structure`. |
| `Evidence` | `string[]` | The reasons for the result. |
| `Fields` | Hash table | Values from the file, such as the width of a picture. |
| `Lens` | `string` | The [lens](../../../records/list-of-lenses/) for this type, or `$null`. |
| `Inner` | [Detection](#detection) | What is inside encoded or compressed data. |

## DetectedRegion

One part of an input:

| Property | Type | Contents |
|---|---|---|
| `Start`, `Length` | `long` | The position. |
| `Types` | [DetectedType](#detectedtype)`[]` | The types of the part. |
| `Regions` | [DetectedRegion](#detectedregion)`[]` | Smaller parts inside this one. |

## Record

One record from [Get-TrexRecord](../../records/#get-trexrecord). `Text` is its text, and `Start` and `Length` are its position in
characters.

## RecordHit

One record from [Find-TrexRecord](../../records/#find-trexrecord):

| Property | Type | Contents |
|---|---|---|
| `Path` | `string` | The file. It is empty for text. |
| `LineNumber` | `long` | The first line of the record. |
| `Start`, `Length` | `long` | The position. |
| `Text` | `string` | The text of the record. |
| `Patterns` | `string[]` | The patterns that the record has. |
| `Bytes` | `byte[]` | The bytes of the record, with `-Bytes`. |

## RecordShape

One form of the lines, from [Get-TrexRecordShape](../../records/#get-trexrecordshape):

| Property | Type | Contents |
|---|---|---|
| `Count` | `long` | The number of lines with this form. |
| `Readable` | `string` | The form, with a kind in place of each part that changes. |
| `Pattern` | `string` | A TREX pattern for these lines. |
| `Rare` | `bool` | `$true` if the form is rare. |
| `Novel` | `bool` | `$true` if the files in `-Against` do not have the form. |
| `Records` | `long[]` | The numbers of the lines, from 0. |
| `Covered` | `long` | The number of lines that have a form. |

## BuiltPattern

The result of [ConvertTo-TrexPattern](../../records/#convertto-trexpattern) for examples with marks:

| Property | Type | Contents |
|---|---|---|
| `Pattern` | `string` | The pattern. |
| `Fields` | [BuiltField](#builtfield)`[]` | The marked values. |
| `Shapes` | [BuiltShape](#builtshape)`[]` | The different forms of the lines. |
| `Rows` | `object[]` | The values of each line. |
| `Records` | `object[]` | The values of each object, if a mark starts one. |
| `Format` | `string` | A report template with all values. |
| `File` | `string` | The text of a [pattern file](../../../building-patterns/save-a-pattern/) for this pattern. |
| `Declarations` | `string[]` | The names that `-MintShapes` made. |
| `Suggestions` | `string[]` | [Names in TREX](../../../pattern-files/shipped-names/) that fit a value. |

## BuiltField

One marked value:

| Property | Type | Contents |
|---|---|---|
| `Name` | `string` | The name. |
| `TypeName` | `string` | The type in the mark, such as `int` in `{[int]age:6}`. |
| `Accessor` | `string` | The part of a token, such as `host` of a URL. |
| `StartsRecord` | `bool` | `$true` if the value starts a new object, as in `{id*:17}`. |
| `List`, `Repeats` | `bool` | `$true` if a line can have several values, or several objects with this value. |
| `Parent` | `string` | The marked value that contains this one. |
| `Template` | `string` | The value in a report template. |

## BuiltShape

One form of the lines:

| Property | Type | Contents |
|---|---|---|
| `Pattern` | `string` | The pattern for this form. |
| `Lines` | `long[]` | The numbers of the lines, from 0. |
| `Reach` | Hash table | Where each value comes from: `marked`, `missing`, or the number of another form. |

[Marked values](../../../building-patterns/marked-values/) explains several forms of lines with examples.
