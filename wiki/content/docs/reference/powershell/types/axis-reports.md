---
title: Reports of the axes
linkTitle: Axis reports
weight: 5
---

Each `Measure-` cmdlet returns one report object for a text or a file. The page of each axis describes the values of its report. The
names there have the Python spelling, such as `longest_gap_ms`. In PowerShell, the same value is `LongestGapMs`.

`Get-Member` lists the properties of any object:

```powershell
PS> Measure-TrexStress 'f(g(1))' | Get-Member -MemberType Property | Select-Object -First 4 | Format-Table Name, Definition

Name        Definition
----        ----------
Fractures   Trex.StressFrame[] Fractures {get;set;}
Frames      Trex.StressFrame[] Frames {get;set;}
Grain       Trex.Grain Grain {get;set;}
Indentation System.Object Indentation {get;set;}
```

## Properties of all reports

| Property | Contents |
|---|---|
| `Path` | The file. It is empty for text. `Measure-TrexSiblings` has `Paths`. |
| `Length` | The size of the text in characters. |
| `Tokens` | The number of tokens. |
| `Units` | The number of units that the cmdlet measured. |
| `Grain`, `Layer` | What the cmdlet measured, as in the [parameters](../../common-parameters/#units-of-the-axes) `-Grain` and `-Layer`. |
| `Group` | The [orbit rule](../../../axes/orbit/#rules) of `-Group`. |
| `Frames` | One object for each token, with `-Detail`. |
| `Supertokens` | One object for each unit, with `-Grain Super`. |

Each of these smaller objects has `Offset`, its position, and `Text`.

A report has only the properties that its axis needs. For example, a clock report has no `Tokens`.

## The types

| Values | Report | Other types |
|---|---|---|
| [Clock](../../../axes/clock/#fields-of-the-report) | `ClockReport` | `ClockSpan`, `ClockSupertoken` |
| [Context](../../../axes/context/#fields-of-the-report) | `ContextReport` | `ContextFrame`, `ContextAgreement`, `ContextAlignment`, `ContextEcho`, `ContextFlow`, `ContextMagnitude`, `ContextObservation`, `ContextSeam`, `ContextSpectral`, `ContextStress` |
| [Echo](../../../axes/echo/#fields-of-the-report) | `EchoReport` | `Echo`, `EchoFrame`, `EchoSupertoken` |
| [Flow](../../../axes/flow/#fields-of-the-report) | `FlowReport` | `FlowFrame`, `AnalyticFrame` |
| [Gravity](../../../axes/gravity/#fields-of-the-report) | `GravityReport` | `GravityFrame`, `GravityClass` |
| [Magnitude](../../../axes/magnitude/#fields-of-the-report) | `MagnitudeReport` | `MagnitudeFrame`, `MagnitudeSupertoken`, `NumberReport`, `NumberTile` |
| [Memory](../../../axes/memory/#fields-of-the-report) | `MemoryReport` | `Dependence`, `Information`, `MemorySupertoken` |
| [Observation](../../../axes/observation/#fields-of-the-report) | `ObservationReport` | `ObservationFrame` |
| [Orbit](../../../axes/orbit/#fields-of-the-report) | `OrbitReport` | `OrbitClass`, `OrbitToken`, `FieldReading`, `OrbitSupertoken` |
| [Redundancy](../../../axes/redundancy/#fields-of-the-report) | `RedundancyReport` | `Repeat`, `RedundancySupertoken` |
| [Relation](../../../axes/relation/#fields-of-the-report) | `RelationReport` | `RelationFrame`, `RelationEdge`, `RelationChord`, `ReferenceReport`, `ReferenceChain`, `ReferenceSupertoken` |
| [Seam](../../../axes/seam/#fields-of-the-report) | `SeamReport` | `Segment`, `SeamFrame`, `SeamLean`, `Lean`, `SeamSupertoken` |
| [Shape](../../../axes/shape/#fields-of-the-report) | `ShapeReport` | `ShapeFrame`, `ShapeRegion`, `ShapeSupertoken` |
| [Siblings](../../../axes/siblings/#fields-of-the-report) | `SiblingsReport`, `PairedSiblingsReport` | `SiblingAgreement`, `SiblingsSupertoken`, `PairedSiblingsSupertoken` |
| [Spectral](../../../axes/spectral/#fields-of-the-report) | `SpectralReport` | `SpectralFrame`, `SpectralPeriod`, `TextureRegion`, `ClassifiedRegion`, `SpectralSupertoken` |
| [Stress](../../../axes/stress/#fields-of-the-report) | `StressReport` | `StressFrame`, `StressSupertoken`, `Indentation`, `UnpairedBrackets`, `Brackets` |
| [Units](../../../axes/units/#fields-of-the-report) | `UnitsReport` | `UnitRelations`, `UnitHolds` |
