---
title: Rewrite files
linkTitle: Files
weight: 3
---

TREX can show the changes in all files of a folder, and then write them. This example gives a function a new name:

```console
$ cat src/main.rs
fn main() {
    old_call(42);
}
$ cat src/notes.md
The function old_call() is described in the guide.
```

## Show the changes

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '"old_call"' new_call src/ --dry-run
--- src/main.rs
+++ src/main.rs
@@ -1,3 +1,3 @@
 fn main() {
-    old_call(42);
+    new_call(42);
 }
--- src/notes.md
+++ src/notes.md
@@ -1,1 +1,1 @@
-The function old_call() is described in the guide.
+The function new_call() is described in the guide.
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"fn main() {\n    old_call(42);\n}\n";
let pattern = trex::parse(r#""old_call""#).expect("valid pattern");
let template = trex::Template::parse("new_call", &pattern.capture_names()).expect("valid template");
let changes = trex::rewrite::edits(&pattern, &template, text);
let diff = trex::files::unified_diff("src/main.rs", text, &changes, 3);
assert_eq!(diff, "--- src/main.rs\n+++ src/main.rs\n@@ -1,3 +1,3 @@\n fn main() {\n-    old_call(42);\n+    new_call(42);\n }\n");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> pattern = trex.Pattern('"old_call"')
>>> print(pattern.diff("new_call", "src/"), end="")
--- src/main.rs
+++ src/main.rs
@@ -1,3 +1,3 @@
 fn main() {
-    old_call(42);
+    new_call(42);
 }
--- src/notes.md
+++ src/notes.md
@@ -1,1 +1,1 @@
-The function old_call() is described in the guide.
+The function new_call() is described in the guide.
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Edit-TrexText '"old_call"' new_call -Path ./src -Diff
--- C:\Temp\demo\src\main.rs
+++ C:\Temp\demo\src\main.rs
@@ -1,3 +1,3 @@
 fn main() {
-    old_call(42);
+    new_call(42);
 }

--- C:\Temp\demo\src\notes.md
+++ C:\Temp\demo\src\notes.md
@@ -1,1 +1,1 @@
-The function old_call() is described in the guide.
+The function new_call() is described in the guide.
```
{{< /tab >}}
{{< /tabs >}}

The output is a diff: `-` marks an old line, and `+` a new one. `git apply -p0` can write it to the files.

If the new text of a file is the same as the old one, there is no diff for it. The command prints
`trex: the new text of src/main.rs is the same, so there is no diff`, and the PowerShell cmdlet writes a warning.

## Write the changes

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '"old_call"' new_call src/ --in-place
src/main.rs: 1 replacement
src/notes.md: 1 replacement
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
let folder = std::env::temp_dir().join(format!("trex-files-{}", std::process::id()));
std::fs::create_dir_all(folder.join("src")).expect("the folder is made");
std::env::set_current_dir(&folder).expect("the folder is there");
std::fs::write("src/main.rs", "fn main() {\n    old_call(42);\n}\n").expect("the file is written");

let pattern = trex::parse(r#""old_call""#).expect("valid pattern");
let template = trex::Template::parse("new_call", &pattern.capture_names()).expect("valid template");
let (files, _) = trex::files::collect(&["src/".to_string()], &trex::files::WalkOptions::default());
for file in &files {
    let raw = trex::files::read_source(file).expect("a readable file");
    let text = trex::encoding::text_of(&raw).into_owned();
    let changes = trex::rewrite::edits(&pattern, &template, &text);
    let written = trex::files::written(&raw, &changes, trex::files::ReadAs::Decoded);
    std::fs::write(file.name(), written).expect("the file is written");
}
assert_eq!(std::fs::read_to_string("src/main.rs").expect("a file"), "fn main() {\n    new_call(42);\n}\n");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> pattern.rewrite_file("new_call", "src/")
2
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Edit-TrexText '"old_call"' new_call -Path ./src -InPlace
PS> Get-Content -Path ./src/notes.md
The function new_call() is described in the guide.
```
{{< /tab >}}
{{< /tabs >}}

- TREX writes only the files that have a match. Every other byte of a file stays the same, also its encoding.
- TREX keeps no copy of the old file.
- For a single file, the command prints the whole new text without `--dry-run` and `--in-place`. For several files, it needs
  one of the two.
- `rewrite_file` in Python returns the number of changes.
- If no file has a match, the command prints `no match in 2 files, so nothing is changed`. The PowerShell cmdlet writes it as
  a warning.

## Options

| Command line | Python | PowerShell | Effect |
|---|---|---|---|
| `--dry-run` | `diff` | `-Diff` | Prints the changes. |
| `--in-place` | `rewrite_file` | `-InPlace` | Writes the changes. |
| `-C 1` | `context=1` | `-Context 1` | Prints one unchanged line around each change. The default is 3. |
| `-m 2` | `max_count=2` | `-MaxCount 2` | Changes the first two matches of each file. |
| `--head 100`, `--tail 100`, `--lines 5..9` | `head`, `tail`, `lines` | `-Head`, `-Tail`, `-Lines` | Changes only this [part of each file](../../parts-of-a-file/). |
| `--hidden`, `--no-ignore` | `hidden`, `no_ignore` | `-Hidden`, `-NoIgnore` | Also changes hidden or ignored files. |
| `--binary` | `binary` | `-Binary` | Also changes files with zero bytes. |
| `--require-match` | | | The exit status is not 0 when nothing matches. |

In PowerShell, `-WhatIf` prints which files would be written, and `-Confirm` waits for your decision for each file.

The guide [Rename across files](../../../how-to/read-and-change-code/rename-across-files/) shows more examples.
