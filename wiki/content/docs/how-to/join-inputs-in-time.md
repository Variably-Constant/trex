---
title: Join inputs in time
linkTitle: Join inputs in time
weight: 24
---

Find what happens in one input while something happens in another: the caption words shown while
the audio is silent, the requests a database deadlock came within a second of, the log lines a
talk's pause came near. A [time assertion](../../reference/pattern-syntax/#time) names a second
input, a stream, after `@`, and a relation in time between the two.

## Caption words shown over silence

`~during(@talk.wav: A) \W` matches a word whose cue is inside a unit of the stream `talk.wav`
where `A` matches. Over a WAV, `@super:silence \{sample}` matches each silent sample, and a
WAV's units are the stretches of frames its matches cover, so the silent samples read as the
silent runs:

```console
$ cat talk.vtt
WEBVTT

00:00:00.100 --> 00:00:00.400
hello there

00:00:00.600 --> 00:00:01.000
[pause]

00:00:01.200 --> 00:00:01.500
goodbye now
```

talk.wav plays a tone from 0 to 0.5 s and again from 1.1 s, and is silent between. The captions
and the audio both count from the media's start, so they meet as they are written.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '~during(@talk.wav: @super:silence \{sample}) \W' talk.vtt
[82..87] "pause"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let wav = std::fs::read("tests/documented/talk.wav").expect("the WAV, which tests/documented holds");
let captions = "WEBVTT\n\n00:00:00.100 --> 00:00:00.400\nhello there\n\n00:00:00.600 --> 00:00:01.000\n[pause]\n\n00:00:01.200 --> 00:00:01.500\ngoodbye now\n";
let pat = trex::parser::parse_with_inputs(r"~during(@talk.wav: @super:silence \{sample}) \W", &trex::ShapeSet::new(), &[("talk.wav", wav.as_slice())]).expect("valid pattern");
let found: Vec<&str> = trex::scan(&pat, captions.as_bytes()).iter().map(|s| &captions[s.range()]).collect();
assert_eq!(found, ["pause"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"~during(@talk.wav: @super:silence \{sample}) \W").scan(open("talk.vtt").read())]
['pause']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '~during(@talk.wav: @super:silence \{sample}) \W' -Path ./talk.vtt -Raw
pause
```
{{< /tab >}}
{{< /tabs >}}

## Requests near another log's events, each log in its own zone

Two logs meet at the instants their stamps write. A stamp with no zone is read at the zone
written for its stream, so a database that writes its local time two hours east of UTC is read
so:

```console
$ cat app.log
2026-09-15T08:00:01Z order 41 placed
2026-09-15T08:00:05Z order 42 failed
2026-09-15T08:00:09Z order 43 placed
$ cat db.log
2026-09-15 10:00:05 deadlock on orders
2026-09-15 10:00:12 vacuum done
```

The order a deadlock came within a second of:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '~within{1s}(@db.log{zone=+02:00}: "deadlock") "order" \N' app.log
[58..66] "order 42"

$ trex scan '~within{1s}(@db.log: "deadlock") "order" \N' app.log
no match
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let db: &[u8] = b"2026-09-15 10:00:05 deadlock on orders\n2026-09-15 10:00:12 vacuum done\n";
let app = "2026-09-15T08:00:01Z order 41\n2026-09-15T08:00:05Z order 42\n2026-09-15T08:00:09Z order 43\n";
let pat = trex::parser::parse_with_inputs(r#"~within{1s}(@db.log{zone=+02:00}: "deadlock") "order" \N"#, &trex::ShapeSet::new(), &[("db.log", db)]).expect("valid pattern");
let found: Vec<&str> = trex::scan(&pat, app.as_bytes()).iter().map(|s| &app[s.range()]).collect();
assert_eq!(found, ["order 42"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r'~within{1s}(@db.log{zone=+02:00}: "deadlock") "order" \N').scan(open("app.log").read())]
['order 42']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '~within{1s}(@db.log{zone=+02:00}: "deadlock") "order" \N' -Path ./app.log -Raw
order 42
```
{{< /tab >}}
{{< /tabs >}}

Read at UTC, with no zone written, the deadlock comes two hours after every order, and nothing
matches.

## Captions placed on a log

A cue file counts from its media's start and a log's stamps are instants, so the two share no
clock until an offset places one of them. Joined with none, the assertion holds nowhere and the
scan says why on standard error. An offset written as an instant puts the cue file's zero there:
here the talk began at 08:00:00 UTC.

```console
$ cat deploy.log
2026-09-15T08:00:00Z deploy started
2026-09-15T08:00:01Z deploy failed
```

The deploy lines less than half a second from the pause:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '~within{<500ms}(@talk.vtt{offset=2026-09-15T08:00:00Z}: "pause") "deploy" \W' deploy.log
[57..70] "deploy failed"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let captions: &[u8] = b"WEBVTT\n\n00:00:00.100 --> 00:00:00.400\nhello there\n\n00:00:00.600 --> 00:00:01.000\n[pause]\n\n00:00:01.200 --> 00:00:01.500\ngoodbye now\n";
let deploys = "2026-09-15T08:00:00Z deploy started\n2026-09-15T08:00:01Z deploy failed\n";
let pat = trex::parser::parse_with_inputs(r#"~within{<500ms}(@talk.vtt{offset=2026-09-15T08:00:00Z}: "pause") "deploy" \W"#, &trex::ShapeSet::new(), &[("talk.vtt", captions)]).expect("valid pattern");
let found: Vec<&str> = trex::scan(&pat, deploys.as_bytes()).iter().map(|s| &deploys[s.range()]).collect();
assert_eq!(found, ["deploy failed"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r'~within{<500ms}(@talk.vtt{offset=2026-09-15T08:00:00Z}: "pause") "deploy" \W').scan(open("deploy.log").read())]
['deploy failed']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '~within{<500ms}(@talk.vtt{offset=2026-09-15T08:00:00Z}: "pause") "deploy" \W' -Path ./deploy.log -Raw
deploy failed
```
{{< /tab >}}
{{< /tabs >}}

An offset written as a duration moves a stream instead: `@talk.vtt{offset=1300ms}` plays the
captions 1.3 s later than they are written. A log's stamps place it, so a log moves by a duration
only.
