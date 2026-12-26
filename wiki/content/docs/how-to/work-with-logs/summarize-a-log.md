---
title: Summarize a log
linkTitle: Summarize a log
weight: 1
aliases:
  - /docs/how-to/summarize-a-log-by-templates/
---

You have a log that you have never read before, and you do not know which words to search for. This guide
groups the lines of the log by their form and counts each group. Then it finds the lines of one group, and
the groups that are not in an older log.

## The log

This server log has ten lines. The same commands work on a log with millions of lines:

```console
$ cat server.log
2026-03-02 21:58:12 INFO GET /cart from 10.0.0.5 took 120ms
2026-03-02 21:58:14 INFO GET /shop from 10.0.0.9 took 95ms
2026-03-02 21:58:15 INFO order 4711 paid by ann@example.com
2026-03-02 21:58:19 INFO POST /cart from 10.0.0.7 took 130ms
2026-03-02 21:58:21 WARN disk /var/log is 91% full
2026-03-02 21:58:22 INFO order 4712 paid by ben@example.com
2026-03-02 21:58:25 INFO GET /help from 10.0.0.5 took 88ms
2026-03-02 21:58:31 ERROR db timeout after 5000ms on db-01
2026-03-02 21:58:33 INFO GET /shop from 10.0.0.4 took 101ms
2026-03-02 21:58:36 INFO order 4713 paid by kim@example.com
```

## Group the lines

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex templates server.log
5  <timestamp> INFO <word> <path> from <ip> took <duration>
3  <timestamp> INFO order <number> paid by <email>
1  2026-03-02 21:58:21 WARN disk /var/log is 91% full
1  2026-03-02 21:58:31 ERROR db timeout after 5000ms on db-01
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02 21:58:12 INFO GET /cart from 10.0.0.5 took 120ms
2026-03-02 21:58:14 INFO GET /shop from 10.0.0.9 took 95ms
2026-03-02 21:58:15 INFO order 4711 paid by ann@example.com
2026-03-02 21:58:19 INFO POST /cart from 10.0.0.7 took 130ms
2026-03-02 21:58:21 WARN disk /var/log is 91% full
2026-03-02 21:58:22 INFO order 4712 paid by ben@example.com
2026-03-02 21:58:25 INFO GET /help from 10.0.0.5 took 88ms
2026-03-02 21:58:31 ERROR db timeout after 5000ms on db-01
2026-03-02 21:58:33 INFO GET /shop from 10.0.0.4 took 101ms
2026-03-02 21:58:36 INFO order 4713 paid by kim@example.com
";
let groups = trex::templates::Mining::mine(log).templates;
assert_eq!(groups.len(), 4);
assert_eq!(groups[1].count(), 3);
assert_eq!(groups[1].readable(), "<timestamp> INFO order <number> paid by <email>");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for group in trex.templates(path="server.log"):
...     print(group["count"], group["readable"])
5 <timestamp> INFO <word> <path> from <ip> took <duration>
3 <timestamp> INFO order <number> paid by <email>
1 2026-03-02 21:58:21 WARN disk /var/log is 91% full
1 2026-03-02 21:58:31 ERROR db timeout after 5000ms on db-01
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexRecordShape -Path ./server.log | Select-Object Count, Readable

Count Readable
----- --------
    5 <timestamp> INFO <word> <path> from <ip> took <duration>
    3 <timestamp> INFO order <number> paid by <email>
    1 2026-03-02 21:58:21 WARN disk /var/log is 91% full
    1 2026-03-02 21:58:31 ERROR db timeout after 5000ms on db-01
```
{{< /tab >}}
{{< /tabs >}}

The log has four kinds of line. The number is the count of the lines, and a name such as `<path>` is a
value that changes. The last two groups are the interesting ones: a disk is nearly full, and a database
did not respond.

## How TREX groups the lines

TREX divides each line into tokens. A token is one unit of text, such as a word, a number or an address.
Lines with the same kinds of token in the same order are one group. These are the values in the first
group:

| Values in the five lines | In the summary |
|---|---|
| `21:58:12`, `21:58:14`, `21:58:19`, `21:58:25`, `21:58:33` | `<timestamp>` |
| `INFO` in every line | `INFO` |
| `GET`, `GET`, `POST`, `GET`, `GET` | `<word>` |
| `/cart`, `/shop`, `/cart`, `/help`, `/shop` | `<path>` |

Text that is the same in every line is printed as it is. Text that changes is printed as the name of its
kind.

## Search for the lines of one group

`--pattern` prints each group as a TREX pattern:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex templates server.log --pattern
5  \T "INFO" \W \L "from" \I "took" \R
3  \T "INFO" "order" \N "paid" "by" \E
1  "2026-03-02 21:58:21" "WARN" "disk" "/var/log" "is" "91%" "full"
1  "2026-03-02 21:58:31" "ERROR" "db" "timeout" "after" "5000ms" "on" "db" "-" "01"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02 21:58:12 INFO GET /cart from 10.0.0.5 took 120ms
2026-03-02 21:58:14 INFO GET /shop from 10.0.0.9 took 95ms
2026-03-02 21:58:15 INFO order 4711 paid by ann@example.com
2026-03-02 21:58:19 INFO POST /cart from 10.0.0.7 took 130ms
2026-03-02 21:58:21 WARN disk /var/log is 91% full
2026-03-02 21:58:22 INFO order 4712 paid by ben@example.com
2026-03-02 21:58:25 INFO GET /help from 10.0.0.5 took 88ms
2026-03-02 21:58:31 ERROR db timeout after 5000ms on db-01
2026-03-02 21:58:33 INFO GET /shop from 10.0.0.4 took 101ms
2026-03-02 21:58:36 INFO order 4713 paid by kim@example.com
";
let groups = trex::templates::Mining::mine(log).templates;
assert_eq!(groups[0].pattern(), r#"\T "INFO" \W \L "from" \I "took" \R"#);
assert_eq!(groups[1].pattern(), r#"\T "INFO" "order" \N "paid" "by" \E"#);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for group in trex.templates(path="server.log"):
...     print(group["count"], group["pattern"])
5 \T "INFO" \W \L "from" \I "took" \R
3 \T "INFO" "order" \N "paid" "by" \E
1 "2026-03-02 21:58:21" "WARN" "disk" "/var/log" "is" "91%" "full"
1 "2026-03-02 21:58:31" "ERROR" "db" "timeout" "after" "5000ms" "on" "db" "-" "01"
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexRecordShape -Path ./server.log | ForEach-Object { "$($_.Count) $($_.Pattern)" }
5 \T "INFO" \W \L "from" \I "took" \R
3 \T "INFO" "order" \N "paid" "by" \E
1 "2026-03-02 21:58:21" "WARN" "disk" "/var/log" "is" "91%" "full"
1 "2026-03-02 21:58:31" "ERROR" "db" "timeout" "after" "5000ms" "on" "db" "-" "01"
```
{{< /tab >}}
{{< /tabs >}}

Copy one of the patterns into a search, and add a condition. This search finds the requests that took more
than 100 milliseconds:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\T "INFO" \W \L "from" \I "took" \R{>100ms}' server.log
2026-03-02 21:58:12 INFO GET /cart from 10.0.0.5 took 120ms
2026-03-02 21:58:19 INFO POST /cart from 10.0.0.7 took 130ms
2026-03-02 21:58:33 INFO GET /shop from 10.0.0.4 took 101ms
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"2026-03-02 21:58:12 INFO GET /cart from 10.0.0.5 took 120ms
2026-03-02 21:58:14 INFO GET /shop from 10.0.0.9 took 95ms
2026-03-02 21:58:15 INFO order 4711 paid by ann@example.com
2026-03-02 21:58:19 INFO POST /cart from 10.0.0.7 took 130ms
2026-03-02 21:58:21 WARN disk /var/log is 91% full
2026-03-02 21:58:22 INFO order 4712 paid by ben@example.com
2026-03-02 21:58:25 INFO GET /help from 10.0.0.5 took 88ms
2026-03-02 21:58:31 ERROR db timeout after 5000ms on db-01
2026-03-02 21:58:33 INFO GET /shop from 10.0.0.4 took 101ms
2026-03-02 21:58:36 INFO order 4713 paid by kim@example.com
";
let requests = trex::templates::Mining::mine(log).templates[0].pattern();
assert_eq!(requests, r#"\T "INFO" \W \L "from" \I "took" \R"#);
let slow = trex::parse(&requests.replace(r"\R", r"\R{>100ms}")).expect("valid pattern");
assert_eq!(trex::scan(&slow, log).len(), 3);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> requests = trex.templates(path="server.log")[0]["pattern"]
>>> slow = trex.Pattern(requests.replace(r"\R", r"\R{>100ms}"))
>>> for line in slow.grep(path="server.log"):
...     print(line.text)
2026-03-02 21:58:12 INFO GET /cart from 10.0.0.5 took 120ms
2026-03-02 21:58:19 INFO POST /cart from 10.0.0.7 took 130ms
2026-03-02 21:58:33 INFO GET /shop from 10.0.0.4 took 101ms
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $requests = (Get-TrexRecordShape -Path ./server.log)[0].Pattern
PS> Select-TrexMatch $requests.Replace('\R', '\R{>100ms}') -Path ./server.log -Raw
2026-03-02 21:58:12 INFO GET /cart from 10.0.0.5 took 120ms
2026-03-02 21:58:19 INFO POST /cart from 10.0.0.7 took 130ms
2026-03-02 21:58:33 INFO GET /shop from 10.0.0.4 took 101ms
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it finds |
|---|---|
| `\T` | A time. |
| `"INFO"` | The word `INFO`. |
| `\W` | Any word, here `GET` or `POST`. |
| `\L` | A path, such as `/cart`. |
| `\I` | An IP address. |
| `\R{>100ms}` | A duration over 100 milliseconds. |

## A second example: compare with an older log

The server worked well yesterday. `--against` compares the groups with another log, and `--novel` prints
only the groups that the other log does not have:

```console
$ cat yesterday.log
2026-03-01 21:50:01 INFO GET /shop from 10.0.0.9 took 99ms
2026-03-01 21:51:14 INFO GET /cart from 10.0.0.5 took 91ms
2026-03-01 21:51:15 INFO POST /cart from 10.0.0.5 took 91ms
2026-03-01 21:52:15 INFO order 4650 paid by ann@example.com
2026-03-01 21:53:02 INFO order 4651 paid by sue@example.com
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex templates server.log --against yesterday.log --novel
novel   1  2026-03-02 21:58:21 WARN disk /var/log is 91% full
novel   1  2026-03-02 21:58:31 ERROR db timeout after 5000ms on db-01
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::templates::Mining;

let today = Mining::mine(b"2026-03-02 21:58:12 INFO GET /cart from 10.0.0.5 took 120ms
2026-03-02 21:58:14 INFO GET /shop from 10.0.0.9 took 95ms
2026-03-02 21:58:15 INFO order 4711 paid by ann@example.com
2026-03-02 21:58:19 INFO POST /cart from 10.0.0.7 took 130ms
2026-03-02 21:58:21 WARN disk /var/log is 91% full
2026-03-02 21:58:22 INFO order 4712 paid by ben@example.com
2026-03-02 21:58:25 INFO GET /help from 10.0.0.5 took 88ms
2026-03-02 21:58:31 ERROR db timeout after 5000ms on db-01
2026-03-02 21:58:33 INFO GET /shop from 10.0.0.4 took 101ms
2026-03-02 21:58:36 INFO order 4713 paid by kim@example.com
");
let yesterday = Mining::mine(b"2026-03-01 21:50:01 INFO GET /shop from 10.0.0.9 took 99ms
2026-03-01 21:51:14 INFO GET /cart from 10.0.0.5 took 91ms
2026-03-01 21:51:15 INFO POST /cart from 10.0.0.5 took 91ms
2026-03-01 21:52:15 INFO order 4650 paid by ann@example.com
2026-03-01 21:53:02 INFO order 4651 paid by sue@example.com
");
let shared = today.shared_with(&yesterday);
let new: Vec<String> = today.templates.iter().zip(&shared).filter(|(_, shared)| !**shared).map(|(group, _)| group.readable()).collect();
assert_eq!(new.len(), 2);
assert!(new[0].contains("WARN") && new[1].contains("ERROR"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import pathlib
>>> for group in trex.templates(path="server.log", against=pathlib.Path("yesterday.log"), novel=True):
...     print(group["count"], group["readable"])
1 2026-03-02 21:58:21 WARN disk /var/log is 91% full
1 2026-03-02 21:58:31 ERROR db timeout after 5000ms on db-01
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexRecordShape -Path ./server.log -Against ./yesterday.log -Novel | Select-Object Count, Readable

Count Readable
----- --------
    1 2026-03-02 21:58:21 WARN disk /var/log is 91% full
    1 2026-03-02 21:58:31 ERROR db timeout after 5000ms on db-01
```
{{< /tab >}}
{{< /tabs >}}

The times, orders and addresses in the two logs are different. They do not count as new, because they
change from line to line in the older log too.

## Choose the options

| Option | What it does |
|---|---|
| `--pattern` | Prints each group as a pattern. |
| `--rare` | Prints only the groups that have few lines. |
| `--cut 5` | With `--rare`, prints the groups with fewer than five lines. |
| `--against FILE` | Marks each group as `shared` with the other log or `novel`. |
| `--novel` | With `--against`, prints only the groups marked `novel`. |
| `--record paragraph` | Groups paragraphs in place of lines. |

## Common mistakes

### A usual line is marked as novel

The older log has the same warning about the disk, with another percentage. TREX marks the line as `novel`:

```console
$ cat older/sunday.log
2026-03-01 20:58:21 WARN disk /var/log is 90% full
$ cat older/saturday.log
2026-02-28 20:58:21 WARN disk /var/log is 89% full
$ cat now.log
2026-03-02 21:58:21 WARN disk /var/log is 91% full
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex templates now.log --against older/sunday.log
novel   1  2026-03-02 21:58:21 WARN disk /var/log is 91% full
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::templates::Mining;

let now = Mining::mine(b"2026-03-02 21:58:21 WARN disk /var/log is 91% full\n");
let sunday = Mining::mine(b"2026-03-01 20:58:21 WARN disk /var/log is 90% full\n");
assert_eq!(now.shared_with(&sunday), [false]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for group in trex.templates(path="now.log", against=pathlib.Path("older/sunday.log")):
...     print(group["novel"], group["readable"])
True 2026-03-02 21:58:21 WARN disk /var/log is 91% full
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexRecordShape -Path ./now.log -Against ./older/sunday.log | Select-Object Novel, Readable

Novel Readable
----- --------
 True 2026-03-02 21:58:21 WARN disk /var/log is 91% full
```
{{< /tab >}}
{{< /tabs >}}

The older log has only one line of this form, so TREX cannot detect that the percentage changes. Compare
with more than one older log. `--against` also accepts a folder:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex templates now.log --against older/
shared  1  2026-03-02 21:58:21 WARN disk /var/log is 91% full
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::templates::Mining;

let now = Mining::mine(b"2026-03-02 21:58:21 WARN disk /var/log is 91% full\n");
let older = Mining::mine(b"2026-02-28 20:58:21 WARN disk /var/log is 89% full
2026-03-01 20:58:21 WARN disk /var/log is 90% full
");
assert_eq!(now.shared_with(&older), [true]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> older = open("older/saturday.log").read() + open("older/sunday.log").read()
>>> for group in trex.templates(path="now.log", against=older):
...     print(group["novel"], group["readable"])
False 2026-03-02 21:58:21 WARN disk /var/log is 91% full
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexRecordShape -Path ./now.log -Against ./older | Select-Object Novel, Readable

Novel Readable
----- --------
False 2026-03-02 21:58:21 WARN disk /var/log is 91% full
```
{{< /tab >}}
{{< /tabs >}}

### Similar lines are in two groups

A name such as `web-01` is three tokens, and `mail` is one token. The lines then have different forms:

```console
$ cat hosts.txt
web-01 up
web-02 up
db-01 up
mail up
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex templates hosts.txt
3  <word>-<number> up
1  mail up
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let hosts = b"web-01 up\nweb-02 up\ndb-01 up\nmail up\n";
let groups = trex::templates::Mining::mine(hosts).templates;
assert_eq!((groups[0].count(), groups[0].readable()), (3, "<word>-<number> up".to_string()));
assert_eq!((groups[1].count(), groups[1].readable()), (1, "mail up".to_string()));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for group in trex.templates(path="hosts.txt"):
...     print(group["count"], group["readable"])
3 <word>-<number> up
1 mail up
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexRecordShape -Path ./hosts.txt | Select-Object Count, Readable

Count Readable
----- --------
    3 <word>-<number> up
    1 mail up
```
{{< /tab >}}
{{< /tabs >}}

To count such lines together, search for the word that they share: `trex -c up hosts.txt` prints 4.

## Next steps

- [Count and rank matches](../count-and-rank-matches/) counts the values in the lines, such as the most frequent address.
- [Find rare lines and out-of-order times](../find-rare-lines-and-out-of-order-times/) prints the unusual lines themselves.
- [Search log entries of several lines](../query-log-entries/) is for logs with error reports that have more than one line.
