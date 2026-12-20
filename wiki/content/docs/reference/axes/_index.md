---
title: Property axes
linkTitle: Axes
weight: 30
sidebar:
  open: true
---

An axis is one reading taken at every position of the input: a token has a scale, a nesting
depth and a texture at once, and each axis reads one of them.

{{< cards >}}
  {{< card link="spectral/" title="Spectral" subtitle="Byte-class mix, entropy, byte period and novelty at every byte, and where they change." >}}
  {{< card link="seam/" title="Seam" subtitle="Cuts where the bytes before a point stop predicting the bytes after it." >}}
  {{< card link="redundancy/" title="Redundancy" subtitle="Each byte's longest earlier copy, and how much of the input the copy parse repeats." >}}
  {{< card link="shape/" title="Shape" subtitle="Each token's silhouette, the period it repeats at, and the regions that repeat like a table." >}}
  {{< card link="orbit/" title="Orbit" subtitle="Each token as its representative under case, notation or word-shape folding." >}}
  {{< card link="magnitude/" title="Magnitude" subtitle="Each token's order of magnitude, its change, the window's energy, and the outliers." >}}
  {{< card link="stress/" title="Stress" subtitle="Bracket depth at each token, how long it has been held open, and where the depth drops." >}}
  {{< card link="flow/" title="Flow" subtitle="The slope, direction and momentum of a per-token signal, and where it reverses." >}}
  {{< card link="observation/" title="Observation" subtitle="Byte-class entropy of the past, the future and both, and where past and future disagree." >}}
  {{< card link="echo/" title="Echo" subtitle="Whether each token's content recurs, how often, how far away and how regularly." >}}
  {{< card link="relation/" title="Relation" subtitle="The graph of enclosure, binding, adjacency and reuse between tokens, and its loops." >}}
  {{< card link="gravity/" title="Gravity" subtitle="Which types pull each other closer than chance or push apart, where a unit's past pushes it away, and where the input holds together least." >}}
  {{< card link="context/" title="Context" subtitle="Every axis folded over the window, column, scope or key history a token is read against." >}}
  {{< card link="units/" title="Units" subtitle="Each unit of a layer against the earlier units it repeats, the cuts on either side of it, and the layer below." >}}
  {{< card link="memory/" title="Memory" subtitle="How many bits a byte or a token tells of the one 1, 2, 4, ... places on, and the Hurst exponent." >}}
  {{< card link="clock/" title="Clock" subtitle="How the timestamps of a file's lines move: forward, repeated or backward, how far, and how many each second." >}}
  {{< card link="siblings/" title="Siblings" subtitle="Where a set of files of one kind match and where they differ, position by position." >}}
{{< /cards >}}

## The taxonomy

| Family | Question | Axes |
|---|---|---|
| Boundary | Where to cut? | Seam |
| Character | What is here? | Spectral (bytes), shape (tokens) |
| Identity | What is the same? | Orbit (one input), siblings (across files) |
| Scale | How much? | Magnitude |
| Load | How deep? | Stress |
| Dynamics | Which way, how fast? | Flow (tokens), clock (timestamps) |
| Vantage | Do the past and the future agree? | Observation |
| Recurrence | Does it return? | Echo (tokens), redundancy (bytes) |
| Persistence | How far back does it depend? | Memory |
| Arrangement | How are two positions related? | Relation |
| Affinity | What pulls together, and what pushes apart? | Gravity |
| Context | Against what? | Context |
| Composition | What does a unit repeat, and what does it contain? | Units |

## Where each axis is read

| Axis | Command | Cmdlet | Python | Rust | In a pattern |
|---|---|---|---|---|---|
| Spectral | `trex spectral` | `Measure-TrexSpectral` | `trex.axes.spectral` | `trex::spectral` | `\F{...}` |
| Seam | `trex seam` | `Measure-TrexSeam` | `trex.axes.seam` | `trex::seam` | `@seam` |
| Redundancy | `trex redundancy` | `Measure-TrexRedundancy` | `trex.axes.redundancy` | `trex::redundancy` | |
| Shape | `trex shape` | `Measure-TrexShape` | `trex.axes.shape` | `trex::shape` | |
| Orbit | `trex orbit` | `Measure-TrexOrbit` | `trex.axes.orbit` | `trex::orbit` | `(?orbit:G ...)` |
| Magnitude | `trex magnitude` | `Measure-TrexMagnitude` | `trex.axes.magnitude` | `trex::magnitude` | `\M{>k}` |
| Stress | `trex stress` | `Measure-TrexStress` | `trex.axes.stress` | `trex::stress` | `@nested>k` |
| Flow | `trex flow` | `Measure-TrexFlow` | `trex.axes.flow` | `trex::flow` | |
| Observation | `trex observe` | `Measure-TrexObservation` | `trex.axes.observation` | `trex::observation` | `@ambiguous` |
| Echo | `trex echo` | `Measure-TrexEcho` | `trex.axes.echo` | `trex::echo` | `@novel`, `@echoed`, `@echo` |
| Relation | `trex relation` | `Measure-TrexRelation` | `trex.axes.relation` | `trex::relation` | |
| Gravity | `trex gravity` | `Measure-TrexGravity` | `trex.axes.gravity` | `trex::gravity` | `@strain`, `@bound`, `@kin`, `=kin` |
| Context | `trex context` | `Measure-TrexContext` | `trex.axes.context` | `trex::context` | `\N{>+1:...}`, `@phase` |
| Memory | `trex memory` | `Measure-TrexMemory` | `trex.axes.memory` | `trex::dependence` | |
| Clock | `trex clock` | `Measure-TrexClock` | `trex.axes.clock` | `trex::event_time` | |
| Siblings | `trex siblings` | `Measure-TrexSiblings` | `trex.axes.siblings` | `trex::siblings` | |
| Units | `trex units` | `Measure-TrexUnits` | `trex.axes.units` | `trex::supertoken::unit_relations` | |

A cmdlet and a Python function give the same report: its summary readings, the points it marks
as frames, and every frame on request. Offsets are UTF-16 code units in PowerShell and the
input's units in Python, characters of a str and bytes of bytes.
