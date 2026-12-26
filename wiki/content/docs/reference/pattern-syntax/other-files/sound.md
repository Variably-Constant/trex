---
title: Sound
linkTitle: Sound
weight: 7
---

TREX reads a recording as samples. A sample is the strength of the sound at one moment, and a recording usually has
thousands of them for each second. TREX also divides a recording into parts, such as silence.

The example file `talk.wav` has 8,000 samples for each second. It has half a second of a tone, a pause, and the tone
again. This example finds the pause:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens talk.wav | head -3
[0..1] sample 128 x=0 y=0 bit=0 width=8 (input 44..45)
[1..2] sample 158 x=0 y=1 bit=8 width=8 (input 45..46)
[2..3] sample 185 x=0 y=2 bit=16 width=8 (input 46..47)
$ trex tokens --super talk.wav | head -4
[0..4000] moving tokens=4000
[4000..8801] silence tokens=4801
[8801..12800] moving tokens=3999
[19..37] wave tokens=18
$ trex tokens --super talk.wav | trex silence
[4000..8801] silence tokens=4801
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let bytes = std::fs::read("tests/documented/talk.wav").expect("the recording");
let sound = read(&bytes, &parse("wav samples").expect("a lens")).expect("a WAV file");
let pause = trex::parse(r"(@super:silence{>500ms} \{sample})+").expect("a pattern");
let found = scan_reading(&pause, &sound).expect("a pattern for sound");
let seconds = |sample: usize| sample as f64 / 8000.0;
assert_eq!(found.len(), 1);
assert_eq!((seconds(found[0].range().start), seconds(found[0].range().end)), (0.5, 1.100125));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> parts = trex.tokens(path="talk.wav", super=True)
>>> [(p.start / 8000, p.end / 8000) for p in parts if p.role == "silence"]
[(0.5, 1.100125)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $parts = Get-TrexToken -Path ./talk.wav -Supertokens
PS> $parts | Where-Object Role -eq 'silence' | ForEach-Object { $_.Start / 8000; $_.Length / 8000 }
0.5
0.600125
```
{{< /tab >}}
{{< /tabs >}}

The places count samples. The pause starts at sample 4,000, which is after 0.5 seconds, and it is 0.6 seconds long. The
patterns below run in Rust. For the other tools, see
[Which tools use these patterns](../#which-tools-use-these-patterns).

## Parts of a recording

| Pattern | What it matches | In this recording |
|---|---|---|
| `@super:silence \{sample}` | A sample in a silent part. | The pause. |
| `@super:silence{>500ms} \{sample}` | The same, for a part longer than 500 ms. | The pause. |
| `@super:moving \{sample}` | A sample in a part with sound. | Both tones. |
| `@super:clip \{sample}` | A sample in a part that is too loud for the format, so its peaks are cut. | None. |
| `@super:steady \{sample}` | A sample in a part whose value does not change, but is not silent. | None. |
| `(@super:silence \{sample})+` | A whole silent part, as one match. | One match. |

A part is silent when it stays below a thousandth of the largest value (-60 dB) for at least 25 ms. A length takes `s`,
`ms` or `f`. An `f` is one moment with a sample for each channel, so `@super:silence{>=4800f}` is a part with 4,800 or more
moments.

## Loudness and time

| Pattern | What it matches | In this recording |
|---|---|---|
| `\{sample}{abs>-6dB}` | A loud sample, in decibels. 0 dB is the largest possible value. | Samples of both tones. |
| `\{sample}{abs>0.5fs}` | The same, as a part of the largest value (full scale). | The same samples. |
| `\{sample}{>200}` | The stored value. | The upper peaks of both tones. |
| `\{sample}{t>1.5s}` | A sample after the first 1.5 seconds. | The end of the second tone. |
| `\{sample}{t<10ms}` | A sample in the first 10 ms. | The first 80 samples. |
| `\{sample}{ch=0}` | A sample of the first channel. In stereo, 0 is left and 1 is right. | All samples. |
| `@frame \{sample}` | The first sample of each moment. A stereo recording has two for each moment. | All samples. |

The stored values depend on the file. With 8 bits, they are 0 to 255, and 128 is silence. With 16 bits, they are -32,768
to 32,767, and 0 is silence. `abs` compares the distance from silence, so it works for both.

## Waves

A tone is a wave that repeats. `@super:wave` is a position inside one repetition:

| Pattern | What it matches | In this recording |
|---|---|---|
| `@super:wave{period>400Hz} \{sample}` | A sample of a tone above 400 Hz. | Both tones, which have 440 Hz. |
| `@super:wave{period<2.5ms} \{sample}` | The same, by the length of one repetition. | Both tones. |
| `@super:wave{fit>0.9} \{sample}` | A wave with a shape close to a pure tone. 1 is a pure tone. | Both tones. |
| `@super:wave{peak>-6dB} \{sample}` | A wave with a loud peak. | Both tones and the pause. |
| `@super:wave{rms>0.1fs} \{sample}` | A wave with a high average loudness. | Both tones. |

The pause is a part of one long wave, which starts with the end of the first tone. Use `fit` or `rms` to leave it out.

## Kinds of recordings

| Recording | How to read it in Rust |
|---|---|
| WAV, AIFF or FLAC | `parse("detect")`, or the name of the format, as in `wav samples`. |
| Samples without a header | `parse("samples{bits=16,channels=2,little,signed,rate=44100}")` |
| An unknown number of samples for each second | `f` works for a length. `s`, `ms` and `Hz` are an error. |
