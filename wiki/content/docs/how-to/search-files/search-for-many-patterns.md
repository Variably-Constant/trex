---
title: Search for many patterns at once
linkTitle: Search for many patterns
weight: 5
aliases:
  - /docs/how-to/scan-many-patterns-at-once/
---

A support ticket goes to another company, and it must not contain private data. That means a search
for email addresses, card numbers, phone numbers and server addresses. This guide does it in one
search and shows which pattern found each match.

## The ticket

```console
$ cat ticket.txt
Ticket 4821, opened by ann@y.org
I paid with card 4111 1111 1111 1111 and the page stayed empty.
Please call me at +1 425 555 0134 after 17:00.
The error page showed the address 10.0.0.7.
My colleague bob@x.com has the same problem.
```

## Four searches give four lists

You can run one command for each kind of value. Then TREX reads the file four times, and you have to
combine four lists. With a long list of patterns, that takes too much work.

## Give several patterns to one command

`-e` comes before each pattern. A line is printed when at least one of them matches. The other languages take the
patterns as a list:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n -e '\E' -e '\{card}' ticket.txt
1:Ticket 4821, opened by ann@y.org
2:I paid with card 4111 1111 1111 1111 and the page stayed empty.
5:My colleague bob@x.com has the same problem.
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let ticket = "Ticket 4821, opened by ann@y.org
I paid with card 4111 1111 1111 1111 and the page stayed empty.
Please call me at +1 425 555 0134 after 17:00.
The error page showed the address 10.0.0.7.
My colleague bob@x.com has the same problem.
";
let patterns = [r"\E", r"\{card}"].map(|p| trex::parse(p).expect("valid pattern"));
let set = trex::PatternSet::new(patterns.to_vec());
let found: Vec<(usize, &str)> = set.scan(ticket.as_bytes()).iter().map(|(which, m)| (*which, &ticket[m.range()])).collect();
assert_eq!(found, [(0, "ann@y.org"), (1, "4111 1111 1111 1111"), (0, "bob@x.com")]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> ticket = open("ticket.txt").read()
>>> for which, m in trex.PatternSet([r"\E", r"\{card}"]).scan(ticket):
...     print(which, m.text)
0 ann@y.org
1 4111 1111 1111 1111
0 bob@x.com
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\E', '\{card}' -Path ./ticket.txt | Format-Table LineNumber, Pattern, Text

LineNumber Pattern Text
---------- ------- ----
         1 \E      ann@y.org
         2 \{card} 4111 1111 1111 1111
         5 \E      bob@x.com
```
{{< /tab >}}
{{< /tabs >}}

On the command line, the patterns can be of different kinds. In the next command the first is a word, the second is a
regular expression and the third is a TREX pattern. In a list, all patterns have the same kind, so the regular
expression becomes a TREX pattern there:

```console
$ cat app.log
09:14:02 GET /orders 200 took 120ms
09:14:05 GET /orders 502 took 2400ms
09:14:09 payment refused for ann@y.org
09:14:11 GET /cart 200 took 95ms
09:14:15 GET /orders 504 took 5000ms
09:14:20 db timeout, retry 1 of 3
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -n -e refused -e '\d+ of \d+' -e '\R{>2s}' app.log
2:09:14:05 GET /orders 502 took 2400ms
3:09:14:09 payment refused for ann@y.org
5:09:14:15 GET /orders 504 took 5000ms
6:09:14:20 db timeout, retry 1 of 3
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "09:14:02 GET /orders 200 took 120ms
09:14:05 GET /orders 502 took 2400ms
09:14:09 payment refused for ann@y.org
09:14:11 GET /cart 200 took 95ms
09:14:15 GET /orders 504 took 5000ms
09:14:20 db timeout, retry 1 of 3
";
let patterns = [r#""refused""#, r#"\N "of" \N"#, r"\R{>2s}"].map(|p| trex::parse(p).expect("valid pattern"));
let set = trex::PatternSet::new(patterns.to_vec());
let found: Vec<(usize, &str)> = set.scan(log.as_bytes()).iter().map(|(which, m)| (*which, &log[m.range()])).collect();
assert_eq!(found, [(2, "2400ms"), (0, "refused"), (2, "5000ms"), (1, "1 of 3")]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> log = open("app.log").read()
>>> for which, m in trex.PatternSet(['"refused"', r'\N "of" \N', r"\R{>2s}"]).scan(log):
...     print(which, m.text)
2 2400ms
0 refused
2 5000ms
1 1 of 3
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"refused"', '\N "of" \N', '\R{>2s}' -Path ./app.log | Format-Table LineNumber, Pattern, Text

LineNumber Pattern    Text
---------- -------    ----
         2 \R{>2s}    2400ms
         3 "refused"  refused
         5 \R{>2s}    5000ms
         6 \N "of" \N 1 of 3
```
{{< /tab >}}
{{< /tabs >}}

## Put the patterns in a file

`-f` reads the patterns from a file with one pattern on each line. `-o` prints only the text that
matched:

```console
$ cat private.txt
\E
\{card}
\{phone}
\I
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -on -f private.txt ticket.txt
1:ann@y.org
2:4111 1111 1111 1111
3:+1 425 555 0134
4:10.0.0.7
5:bob@x.com
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let file = r"\E
\{card}
\{phone}
\I
";
let ticket = "Ticket 4821, opened by ann@y.org
I paid with card 4111 1111 1111 1111 and the page stayed empty.
Please call me at +1 425 555 0134 after 17:00.
The error page showed the address 10.0.0.7.
My colleague bob@x.com has the same problem.
";
let set = trex::PatternSet::new(file.lines().map(|p| trex::parse(p).expect("valid pattern")).collect());
let found: Vec<&str> = set.scan(ticket.as_bytes()).iter().map(|(_, m)| &ticket[m.range()]).collect();
assert_eq!(found, ["ann@y.org", "4111 1111 1111 1111", "+1 425 555 0134", "10.0.0.7", "bob@x.com"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> patterns = open("private.txt").read().split()
>>> [m.text for _, m in trex.PatternSet(patterns).scan(ticket)]
['ann@y.org', '4111 1111 1111 1111', '+1 425 555 0134', '10.0.0.7', 'bob@x.com']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch (Get-Content -Path ./private.txt) -Path ./ticket.txt | Format-Table LineNumber, Text

LineNumber Text
---------- ----
         1 ann@y.org
         2 4111 1111 1111 1111
         3 +1 425 555 0134
         4 10.0.0.7
         5 bob@x.com
```
{{< /tab >}}
{{< /tabs >}}

The list has every private value in the ticket. It does not name the pattern that found each one.

## Give each pattern a name

A pattern file has the ending `.trex`. A line `let NAME = PATTERN` gives a pattern a name, and a line
that starts with `#` is a comment:

```console
$ cat private.trex
# Private data that must not leave the company.
let customer_mail = \E
let customer_card = \{card}
let customer_phone = \{phone}
let server_address = \I
```

`trex scan --patterns` searches for all of them and prints the name after each match:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --patterns private.trex ticket.txt -H
ticket.txt:1:24: "ann@y.org"  pattern: customer_mail
ticket.txt:2:18: "4111 1111 1111 1111"  pattern: customer_card
ticket.txt:3:19: "+1 425 555 0134"  pattern: customer_phone
ticket.txt:4:35: "10.0.0.7"  pattern: server_address
ticket.txt:5:14: "bob@x.com"  pattern: customer_mail
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let file = r"# Private data that must not leave the company.
let customer_mail = \E
let customer_card = \{card}
let customer_phone = \{phone}
let server_address = \I
";
let ticket = "Ticket 4821, opened by ann@y.org
I paid with card 4111 1111 1111 1111 and the page stayed empty.
Please call me at +1 425 555 0134 after 17:00.
The error page showed the address 10.0.0.7.
My colleague bob@x.com has the same problem.
";
let mut declared = trex::ShapeSet::new();
let patterns = trex::PatternSet::from_text(file, &mut declared).expect("a valid pattern file");
let found: Vec<(String, &str)> = patterns.scan(ticket.as_bytes()).iter().map(|(which, m)| (patterns.name(*which), &ticket[m.range()])).collect();
assert_eq!(found[1], ("customer_card".to_string(), "4111 1111 1111 1111"));
assert_eq!(found.len(), 5);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> patterns = trex.PatternSet.from_file("private.trex")
>>> for which, m in patterns.scan(open("ticket.txt").read()):
...     print(patterns.names[which], m.text)
customer_mail ann@y.org
customer_card 4111 1111 1111 1111
customer_phone +1 425 555 0134
server_address 10.0.0.7
customer_mail bob@x.com
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch -PatternFile ./private.trex -Path ./ticket.txt | Format-Table LineNumber, Pattern, Text

LineNumber Pattern        Text
---------- -------        ----
         1 customer_mail  ann@y.org
         2 customer_card  4111 1111 1111 1111
         3 customer_phone +1 425 555 0134
         4 server_address 10.0.0.7
         5 customer_mail  bob@x.com
```
{{< /tab >}}
{{< /tabs >}}

TREX reads the file once for any number of patterns. At each place in the text it tries every
pattern, and it prints the matches in the order of the text.

### List only the patterns that match

`--single-match` prints the first match of each pattern and no other. The result has one line for each
kind of private data in the ticket:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --patterns private.trex ticket.txt --single-match -H
ticket.txt:1:24: "ann@y.org"  pattern: customer_mail
ticket.txt:2:18: "4111 1111 1111 1111"  pattern: customer_card
ticket.txt:3:19: "+1 425 555 0134"  pattern: customer_phone
ticket.txt:4:35: "10.0.0.7"  pattern: server_address
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let file = r"let customer_mail = \E
let customer_card = \{card}
let customer_phone = \{phone}
let server_address = \I
";
let ticket = "Ticket 4821, opened by ann@y.org
I paid with card 4111 1111 1111 1111 and the page stayed empty.
Please call me at +1 425 555 0134 after 17:00.
The error page showed the address 10.0.0.7.
My colleague bob@x.com has the same problem.
";
let mut declared = trex::ShapeSet::new();
let patterns = trex::PatternSet::from_text(file, &mut declared).expect("a valid pattern file");
let mut names: Vec<String> = patterns.scan(ticket.as_bytes()).iter().map(|(which, _)| patterns.name(*which)).collect();
names.sort();
names.dedup();
assert_eq!(names, ["customer_card", "customer_mail", "customer_phone", "server_address"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> sorted({patterns.names[which] for which, _ in patterns.scan(ticket)})
['customer_card', 'customer_mail', 'customer_phone', 'server_address']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch -PatternFile ./private.trex -Path ./ticket.txt -SingleMatch | Format-Table LineNumber, Pattern, Text

LineNumber Pattern        Text
---------- -------        ----
         1 customer_mail  ann@y.org
         2 customer_card  4111 1111 1111 1111
         3 customer_phone +1 425 555 0134
         4 server_address 10.0.0.7
```
{{< /tab >}}
{{< /tabs >}}

## Choose between the three ways

| Option | Use it for |
|---|---|
| `-e PATTERN` | Two or three patterns that you type once. |
| `-f FILE` | A long list without names, such as a list of words. Add `-F` if they are exact text. |
| `--patterns FILE` | A list that you use again, when the name of each pattern matters. |

## A second example: a health check for a log

The same kind of file can describe what a healthy log does not contain. This one has a slow request, a
status code for a server error and a refused payment:

```console
$ cat health.trex
let slow = \R{>2s}
let server_error = \N{500..599}
let refused = "refused"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --patterns health.trex app.log -H
app.log:2:22: "502"  pattern: server_error
app.log:2:31: "2400ms"  pattern: slow
app.log:3:18: "refused"  pattern: refused
app.log:5:22: "504"  pattern: server_error
app.log:5:31: "5000ms"  pattern: slow
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let file = r#"let slow = \R{>2s}
let server_error = \N{500..599}
let refused = "refused"
"#;
let log = "09:14:02 GET /orders 200 took 120ms
09:14:05 GET /orders 502 took 2400ms
09:14:09 payment refused for ann@y.org
09:14:11 GET /cart 200 took 95ms
09:14:15 GET /orders 504 took 5000ms
09:14:20 db timeout, retry 1 of 3
";
let mut declared = trex::ShapeSet::new();
let checks = trex::PatternSet::from_text(file, &mut declared).expect("a valid pattern file");
let found: Vec<(String, &str)> = checks.scan(log.as_bytes()).iter().map(|(which, m)| (checks.name(*which), &log[m.range()])).collect();
assert_eq!(found[1], ("slow".to_string(), "2400ms"));
assert_eq!(found.len(), 5);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> checks = trex.PatternSet.from_file("health.trex")
>>> for which, m in checks.scan(log):
...     print(checks.names[which], m.text)
server_error 502
slow 2400ms
refused refused
server_error 504
slow 5000ms
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch -PatternFile ./health.trex -Path ./app.log | Format-Table LineNumber, Pattern, Text

LineNumber Pattern      Text
---------- -------      ----
         2 server_error 502
         2 slow         2400ms
         3 refused      refused
         5 server_error 504
         5 slow         5000ms
```
{{< /tab >}}
{{< /tabs >}}

`\N{500..599}` matches a number from 500 to 599. Both requests that failed with a server error were
also slow, which the names make easy to see.

## Common mistakes

### The name is already in use

TREX has patterns of its own with names such as `email`, `card` and `phone`. A file that uses one of
these names is refused with this error:

```text
trex: private.trex: line 2: that name belongs to a built-in atom; pick another
```

Choose a longer name, such as `customer_mail`.

### A line has to match all the patterns

`-e` prints a line when any one of the patterns matches. To find the entries that match every pattern
or no pattern, use [query log entries](../../work-with-logs/query-log-entries/).

## Next steps

- [Mask private data](../../work-with-logs/mask-private-data/) to hide the values that were found.
- [Check files with rules](../../read-and-change-code/check-files-with-rules/) to add a message and a fix to each pattern.
- [Pattern files](../../../reference/pattern-files/) for everything that a `.trex` file can contain.
