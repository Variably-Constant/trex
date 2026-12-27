---
title: Review each change
linkTitle: Review
weight: 4
---

With `--interactive` or `-i`, TREX shows one change after the other and waits for a letter. In this example, `printf` writes
the letters `n` and `y`:

```console
$ cat levels.log
alpha 10
beta 20
gamma 300
delta 4000
epsilon 5
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ printf 'n\ny\n' | trex rewrite '\N{>=100}' '[${0}]' levels.log --interactive
--- levels.log
+++ levels.log
@@ -1,5 +1,5 @@
 alpha 10
 beta 20
-gamma 300
+gamma [300]
 delta 4000
 epsilon 5
  template: number (1 later change shares it)
[1/2] accept, skip or edit this change, all of this template, none of it, accept all, or quit [y/n/e/t/T/a/q]? --- levels.log
+++ levels.log
@@ -1,5 +1,5 @@
 alpha 10
 beta 20
 gamma 300
-delta 4000
+delta [4000]
 epsilon 5
  template: number (0 later changes share it)
[2/2] accept, skip or edit this change, all of this template, none of it, accept all, or quit [y/n/e/t/T/a/q]? levels.log: 1 replacement
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::review::{Answer, Queued, review};

let text = b"alpha 10\nbeta 20\ngamma 300\ndelta 4000\nepsilon 5\n";
let pattern = trex::parse(r"\N{>=100}").expect("valid pattern");
let template = trex::Template::parse("[${0}]", &pattern.capture_names()).expect("valid template");
let changes = trex::rewrite::edits(&pattern, &template, text);
let queue = [Queued { name: "levels.log", text, edits: &changes }];

let mut answers = [Answer::Skip, Answer::Accept].into_iter();
let reviewed = review(&queue, |_| Ok::<_, std::convert::Infallible>(answers.next().expect("one for each change")))
    .expect("no error")
    .expect("the review was not stopped");
assert_eq!(reviewed.kept[0].len(), 1);
assert_eq!(reviewed.kept[0][0].replacement, b"[4000]");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> answers = iter([False, True])
>>> trex.Pattern(r"\N{>=100}").rewrite_file("[${0}]", "levels.log", review=lambda change: next(answers))
1
>>> print(trex.read("levels.log"), end="")
alpha 10
beta 20
gamma 300
delta [4000]
epsilon 5
```
{{< /tab >}}
{{< /tabs >}}

The first change was refused and the second one accepted. TREX writes the files after the last letter. If you stop before it,
nothing is written.

| Command line | PowerShell | Python | Rust | Effect |
|---|---|---|---|---|
| `y` | `Y` | `True` | `Accept` | Makes this change. |
| `n` | `N` | `False` | `Skip` | Leaves this place as it is. |
| `e` | `E` | A text | `Replace` | Writes another text. |
| `t` | `T` | `"template"` | `AcceptTemplate` | Makes all changes of the same form. |
| `T` | `S` | `"skip template"` | `SkipTemplate` | Leaves all places of the same form as they are. |
| `a` | `A` | `"all"` | `AcceptAll` | Makes this change and all later ones. |
| `q` | `Q` | `"quit"` | `Quit` | Stops, and writes nothing. |

- The form of a match is the kinds of its tokens. The output shows it after `template`, with the number of later changes
  that have the same form.
- `e` opens the editor from the variable `VISUAL` or `EDITOR`. Without them, you write the text in the terminal.
- `-U` makes all changes and waits for nothing.
- Where the new text is the same as the old one, TREX prints the text and its position in place of the diff.
- `--show-skipped` lists the places that `T` left out, and `--explain` prints why each match fits.
- In PowerShell, use `-Interactive`. It needs a console, so it does not work in a script without one.

A [redaction](../../redaction/) has the same options.
