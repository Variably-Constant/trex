---
title: Enumerations
linkTitle: Enumerations
weight: 6
---

An enumeration is a fixed list of names. A parameter accepts such a name as text, for example `-Grain Super`:

| Enumeration | Values | Used for |
|---|---|---|
| `AtomForm` | `Shape`, `ShapeAfter`, `Kind`, `Pattern`, `Rule` | The form of a [name](../rules-and-names/#atom). |
| `Backend` | `Auto`, `Cpu`, `Gpu` | `-Backend` |
| `ClauseMarks` | `Every`, `Strong` | `-ClauseMarks` |
| `ColorDepth` | `None`, `Ansi16`, `Ansi256`, `TrueColor` | `-ColorDepth` |
| `ContextFold` | `Window`, `Unit`, `Units`, `Enclosing`, `Echo`, `Regime`, `Phase`, `Key` | `-Fold` |
| `DateOrder` | `DayFirst`, `MonthFirst` | `-DateOrder` |
| `DurationUnit` | `Nanoseconds`, `Milliseconds`, `Seconds` | `-DurationUnit` |
| `FilterKind` | `Bloom`, `Cuckoo`, `Xor` | `-Filter` |
| `FlowDirection` | `Steady`, `Rising`, `Falling` | The direction in a flow report. |
| `FlowSignal` | `Magnitude`, `Stress`, `Length` | `-Signal` |
| `Grain` | `Byte`, `Token`, `Super` | `-Grain` |
| `GroupOrder` | `Count`, `Key` | `-SortBy` |
| `Layer` | `Role`, `Line`, `Sentence`, `Clause`, `Paragraph`, `Document`, `Partition`, `Record` | `-Layer`, `-Below` |
| `LineEnds` | `Never`, `NoLowercase` | `-LineEnds` |
| `PercentileMethod` | `Nearest`, `Linear`, `Lower`, `Hybrid` | `-PercentileMethod` |
| `RegionKind` | `Table`, `Blob`, `Prose`, `Numeric`, `Code`, `Mixed` | `-Texture`, and the result of `-Classify`. |
| `RelationKind` | `Encloses`, `Operator`, `Adjacent` | The kind of a pair in a relation report. |
| `SentenceMarks` | `Marks`, `NoLowercase`, `NotAbbreviated` | `-SentenceMarks` |
| `Severity` | `Warning`, `Error`, `Note` | The severity of a rule. |
| `SiblingComparison` | `Position`, `Content` | `-By` |
| `SortKey` | `Path`, `Modified`, `Accessed`, `Created` | `-Sort` |
| `Texture` | `Prose`, `Code`, `Math`, `Data`, `Mixed` | The kind of text in a [spectral](../../../axes/spectral/) report. |
| `UnitKey` | `Text`, `Folded`, `Orbit` | `-Key` |
| `ValueSpelling` | `Exact`, `Natural`, `Tagged` | `-ValueSpelling` |

In a script, the full name is `[Trex.Grain]::Super`.
