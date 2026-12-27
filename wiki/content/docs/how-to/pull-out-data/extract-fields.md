---
title: Extract fields
linkTitle: Extract fields
weight: 1
aliases:
  - /docs/how-to/extract-fields/
---

A payment service writes one line for each payment. The support team needs a table of the refused
payments, with the order number, the amount and the reason. This guide takes those values out of the
log and writes the table.

## The log

```console
$ cat payments.log
2026-03-02 09:14:02 paid    order=1042 amount=$25.00 user=ann@y.org
2026-03-02 09:14:31 refused order=1043 amount=$310.50 user=bob@x.com reason="card expired"
2026-03-02 09:15:08 paid    order=1044 amount=$8.75 user=ted@z.net
2026-03-02 09:16:45 refused order=1045 user=eve@x.com amount=$99.00 reason="no funds"
2026-03-02 09:17:20 refused order=1046 amount=$12.00 user=kim@y.org
```

The refused lines are not all the same. In line 4 the user comes before the amount, and line 5 has no
reason.

## A search gives whole lines

The default command finds the refused payments:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex refused payments.log
2026-03-02 09:14:31 refused order=1043 amount=$310.50 user=bob@x.com reason="card expired"
2026-03-02 09:16:45 refused order=1045 user=eve@x.com amount=$99.00 reason="no funds"
2026-03-02 09:17:20 refused order=1046 amount=$12.00 user=kim@y.org
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = r#"2026-03-02 09:14:02 paid    order=1042 amount=$25.00 user=ann@y.org
2026-03-02 09:14:31 refused order=1043 amount=$310.50 user=bob@x.com reason="card expired"
2026-03-02 09:15:08 paid    order=1044 amount=$8.75 user=ted@z.net
2026-03-02 09:16:45 refused order=1045 user=eve@x.com amount=$99.00 reason="no funds"
2026-03-02 09:17:20 refused order=1046 amount=$12.00 user=kim@y.org
"#;
let refused = trex::parse(r#""refused""#).expect("valid pattern");
let numbers: Vec<usize> = (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&refused, line.as_bytes())).map(|(n, _)| n).collect();
assert_eq!(numbers, [2, 4, 5]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern('"refused"').grep(path="payments.log"):
...     print(line.text)
2026-03-02 09:14:31 refused order=1043 amount=$310.50 user=bob@x.com reason="card expired"
2026-03-02 09:16:45 refused order=1045 user=eve@x.com amount=$99.00 reason="no funds"
2026-03-02 09:17:20 refused order=1046 amount=$12.00 user=kim@y.org
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./payments.log | Where-Object { Test-TrexMatch '"refused"' $_ }
2026-03-02 09:14:31 refused order=1043 amount=$310.50 user=bob@x.com reason="card expired"
2026-03-02 09:16:45 refused order=1045 user=eve@x.com amount=$99.00 reason="no funds"
2026-03-02 09:17:20 refused order=1046 amount=$12.00 user=kim@y.org
```
{{< /tab >}}
{{< /tabs >}}

This is the right search to read the lines. For a table you need three values from each line. The text of a match is only
one piece:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex -o 'order=\d+' payments.log
order=1042
order=1043
order=1044
order=1045
order=1046
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = r#"2026-03-02 09:14:02 paid    order=1042 amount=$25.00 user=ann@y.org
2026-03-02 09:14:31 refused order=1043 amount=$310.50 user=bob@x.com reason="card expired"
2026-03-02 09:15:08 paid    order=1044 amount=$8.75 user=ted@z.net
2026-03-02 09:16:45 refused order=1045 user=eve@x.com amount=$99.00 reason="no funds"
2026-03-02 09:17:20 refused order=1046 amount=$12.00 user=kim@y.org
"#;
let order = trex::parse_bytes(r"order=\d+").expect("valid pattern");
let found: Vec<&str> = trex::scan(&order, log.as_bytes()).iter().map(|s| &log[s.range()]).collect();
assert_eq!(found, ["order=1042", "order=1043", "order=1044", "order=1045", "order=1046"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> log = open("payments.log").read()
>>> [m.text for m in trex.Pattern(r"order=\d+").scan(log)]
['order=1042', 'order=1043', 'order=1044', 'order=1045', 'order=1046']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch 'order=\d+' -Path ./payments.log -Raw
order=1042
order=1043
order=1044
order=1045
order=1046
```
{{< /tab >}}
{{< /tabs >}}

## Save parts of the match under names

In a TREX pattern, `:name` after a part saves the text that this part matched. `trex scan --fields`
prints the saved values as a table:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"refused" "order" "=" \N:order [^\T]*? "amount" "=" \$:amount' payments.log --fields
record  lines  order  amount
1       2      1043   $310.50
2       4      1045   $99.00
3       5      1046   $12.00
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = r#"2026-03-02 09:14:02 paid    order=1042 amount=$25.00 user=ann@y.org
2026-03-02 09:14:31 refused order=1043 amount=$310.50 user=bob@x.com reason="card expired"
2026-03-02 09:15:08 paid    order=1044 amount=$8.75 user=ted@z.net
2026-03-02 09:16:45 refused order=1045 user=eve@x.com amount=$99.00 reason="no funds"
2026-03-02 09:17:20 refused order=1046 amount=$12.00 user=kim@y.org
"#;
let bytes = log.as_bytes();
let refused = trex::parse(r#""refused" "order" "=" \N:order [^\T]*? "amount" "=" \$:amount"#).expect("valid pattern");
let mut table = String::new();
for m in trex::captures(&refused, bytes, &trex::scan(&refused, bytes)) {
    let field = |name| m.group(name, bytes).map_or("", |value| std::str::from_utf8(value).expect("UTF-8 text"));
    table += &format!("{} {}\n", field("order"), field("amount"));
}
assert_eq!(table, "1043 $310.50\n1045 $99.00\n1046 $12.00\n");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> refused = trex.Pattern(r'"refused" "order" "=" \N:order [^\T]*? "amount" "=" \$:amount')
>>> for m in refused.scan(log):
...     print(m["order"], m["amount"])
1043 $310.50
1045 $99.00
1046 $12.00
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $refused = '"refused" "order" "=" \N:order [^\T]*? "amount" "=" \$:amount'
PS> Get-Content ./payments.log | ConvertFrom-TrexText $refused

order amount
----- ------
1043  $310.50
1045  $99.00
1046  $12.00
```
{{< /tab >}}
{{< /tabs >}}

The column `lines` is the line number in the log.

## How the pattern works

TREX divides the text into tokens. A token is one word, one number, one sign or one value such as an
amount of money. These are the tokens of a part of line 4:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --text 'refused order=1045 user=eve@x.com amount=$99.00'
[0..7] word "refused"
[8..13] word "order"
[13..14] punct "="
[14..18] number "1045"
[19..23] word "user"
[23..24] punct "="
[24..33] email "eve@x.com"
[34..40] word "amount"
[40..41] punct "="
[41..47] money "$99.00"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "refused order=1045 user=eve@x.com amount=$99.00";
let kinds: Vec<&str> = trex::lexer::lex(text.as_bytes())
    .iter()
    .filter(|token| token.is_significant())
    .map(|token| token.kind.name())
    .collect();
assert_eq!(kinds, ["word", "word", "punct", "number", "word", "punct", "email", "word", "punct", "money"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for t in trex.tokens("refused order=1045 user=eve@x.com amount=$99.00"):
...     print(t.kind, t.text)
word refused
word order
punct =
number 1045
word user
punct =
email eve@x.com
word amount
punct =
money $99.00
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-TrexToken 'refused order=1045 user=eve@x.com amount=$99.00' | Select-Object Kind, Text

Kind   Text
----   ----
word   refused
word   order
punct  =
number 1045
word   user
punct  =
email  eve@x.com
word   amount
punct  =
money  $99.00
```
{{< /tab >}}
{{< /tabs >}}

The pattern lists the tokens in order. Spaces in the log and in the pattern make no difference:

| Part | What it does here |
|---|---|
| `"refused"` | Matches the word `refused`. The paid orders do not match. |
| `"order" "="` | Matches `order=`, also with a space before the `=`. `"order="` matches only the text without a space. |
| `\N:order` | Matches a number and saves it as `order`. |
| `[^\T]*?` | Skips tokens that are not a time, as few as possible. |
| `"amount" "="` | Matches `amount=`. |
| `\$:amount` | Matches an amount of money and saves it as `amount`. |

In line 4, `[^\T]*?` skips the three tokens of `user=eve@x.com`. In lines 2 and 5 the amount follows
directly, so it skips nothing.

## Add a field that some lines do not have

Put the optional part in parentheses, followed by `?`. Line 5 stays in the table, with an empty reason:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"refused" "order" "=" \N:order [^\T]*? "amount" "=" \$:amount ([^\T]*? "reason" "=" \Q:reason)?' payments.log --fields
record  lines  order  amount   reason
1       2      1043   $310.50  "card expired"
2       4      1045   $99.00   "no funds"
3       5      1046   $12.00   -
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = r#"2026-03-02 09:14:02 paid    order=1042 amount=$25.00 user=ann@y.org
2026-03-02 09:14:31 refused order=1043 amount=$310.50 user=bob@x.com reason="card expired"
2026-03-02 09:15:08 paid    order=1044 amount=$8.75 user=ted@z.net
2026-03-02 09:16:45 refused order=1045 user=eve@x.com amount=$99.00 reason="no funds"
2026-03-02 09:17:20 refused order=1046 amount=$12.00 user=kim@y.org
"#;
let bytes = log.as_bytes();
let refused = trex::parse(r#""refused" "order" "=" \N:order [^\T]*? "amount" "=" \$:amount ([^\T]*? "reason" "=" \Q:reason)?"#).expect("valid pattern");
let found = trex::captures(&refused, bytes, &trex::scan(&refused, bytes));
let reasons: Vec<&[u8]> = found.iter().map(|m| m.group("reason", bytes).expect("a saved name")).collect();
assert_eq!(reasons, [&br#""card expired""#[..], br#""no funds""#, b""]);
assert!(found[2].capture_named("reason").is_none());
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> refused = trex.Pattern(r'"refused" "order" "=" \N:order [^\T]*? "amount" "=" \$:amount ([^\T]*? "reason" "=" \Q:reason)?')
>>> for m in refused.scan(log):
...     print(m["order"], m["amount"], m["reason"])
1043 $310.50 "card expired"
1045 $99.00 "no funds"
1046 $12.00 None
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $refused = '"refused" "order" "=" \N:order [^\T]*? "amount" "=" \$:amount ([^\T]*? "reason" "=" \Q:reason)?'
PS> Get-Content ./payments.log | ConvertFrom-TrexText $refused

order amount  reason
----- ------  ------
1043  $310.50 "card expired"
1045  $99.00  "no funds"
1046  $12.00
```
{{< /tab >}}
{{< /tabs >}}

`\Q` is text in quotes. The quotes are a part of the saved value.

## Write the values in another form

`--format` prints one line for each match. `${name}` is a saved value, and `${line}` is the line number:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"refused" "order" "=" \N:order [^\T]*? "amount" "=" \$:amount' payments.log --format '${line},${order},${amount}'
2,1043,$310.50
4,1045,$99.00
5,1046,$12.00
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = r#"2026-03-02 09:14:02 paid    order=1042 amount=$25.00 user=ann@y.org
2026-03-02 09:14:31 refused order=1043 amount=$310.50 user=bob@x.com reason="card expired"
2026-03-02 09:15:08 paid    order=1044 amount=$8.75 user=ted@z.net
2026-03-02 09:16:45 refused order=1045 user=eve@x.com amount=$99.00 reason="no funds"
2026-03-02 09:17:20 refused order=1046 amount=$12.00 user=kim@y.org
"#;
let bytes = log.as_bytes();
let refused = trex::parse(r#""refused" "order" "=" \N:order [^\T]*? "amount" "=" \$:amount"#).expect("valid pattern");
let row = trex::Template::parse_report("${order},${amount}", &refused.capture_names()).expect("valid template");
let found = trex::captures(&refused, bytes, &trex::scan(&refused, bytes));
let rows: Vec<String> = found.iter().map(|m| row.render(m, bytes)).collect();
assert_eq!(rows, ["1043,$310.50", "1045,$99.00", "1046,$12.00"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for m in refused.scan(log):
...     print(m.format("${line},${order},${amount}", log))
2,1043,$310.50
4,1045,$99.00
5,1046,$12.00
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $refused = '"refused" "order" "=" \N:order [^\T]*? "amount" "=" \$:amount'
PS> Select-TrexMatch $refused -Path ./payments.log -Format '${line},${order},${amount}'
2,1043,$310.50
4,1045,$99.00
5,1046,$12.00
```
{{< /tab >}}
{{< /tabs >}}

You can also print one piece of a value. `${time:hour}` is the hour of a time and `${user:domain}` is
the domain of an email address:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\T:time "refused" .*? \E:user' payments.log --format '${time:hour}:${time:minute} ${user:domain}'
09:14 x.com
09:16 x.com
09:17 y.org
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = r#"2026-03-02 09:14:02 paid    order=1042 amount=$25.00 user=ann@y.org
2026-03-02 09:14:31 refused order=1043 amount=$310.50 user=bob@x.com reason="card expired"
2026-03-02 09:15:08 paid    order=1044 amount=$8.75 user=ted@z.net
2026-03-02 09:16:45 refused order=1045 user=eve@x.com amount=$99.00 reason="no funds"
2026-03-02 09:17:20 refused order=1046 amount=$12.00 user=kim@y.org
"#;
let bytes = log.as_bytes();
let refused = trex::parse(r#"\T:time "refused" .*? \E:user"#).expect("valid pattern");
let row = trex::Template::parse_report("${time:hour}:${time:minute} ${user:domain}", &refused.capture_names()).expect("valid template");
let found = trex::captures(&refused, bytes, &trex::scan(&refused, bytes));
let rows: Vec<String> = found.iter().map(|m| row.render(m, bytes)).collect();
assert_eq!(rows, ["09:14 x.com", "09:16 x.com", "09:17 y.org"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for m in trex.Pattern(r'\T:time "refused" .*? \E:user').scan(log):
...     print(m.format("${time:hour}:${time:minute} ${user:domain}", log))
09:14 x.com
09:16 x.com
09:17 y.org
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\T:time "refused" .*? \E:user' -Path ./payments.log -Format '${time:hour}:${time:minute} ${user:domain}'
09:14 x.com
09:16 x.com
09:17 y.org
```
{{< /tab >}}
{{< /tabs >}}

| You need | What to use |
|---|---|
| A table to read | `--fields` |
| CSV, or your own form | `--format '${order},${amount}'` |
| Data for another program | `--json` |
| Values in Python | `m["order"]` for the text, `m.value("order")` for a number. |
| A CSV file in PowerShell | `ConvertFrom-TrexText $refused \| Export-Csv refused.csv` |

[Report templates](../../../reference/matching/report-templates/) lists everything that `--format` can
print.

## Choose how to skip text between two fields

| Part | What it skips | When to use it |
|---|---|---|
| Nothing | Only spaces. | The fields are next to each other. |
| `.{0,5}?` | At most five tokens. | The next field is always close. |
| `[^\T]*?` | Everything up to the next time. | Every line starts with a time. |
| `.*?` | Everything, on later lines too. | The next field is in every line. |

Start with the shortest one that works on your file.

## A second example: every setting in a file

Here you do not know the names of the fields in advance. The pattern saves both the name and the value:

```console
$ cat mail.conf
# Mail server
host     = "smtp.example.com"
port     = 587
from     = ops@example.com
retry    = 30s
greeting = Hello and welcome
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '^ \W:name "=" (.*? $ .):value' mail.conf --fields
record  lines  name      value
1       2      host      "smtp.example.com"
2       3      port      587
3       4      from      ops@example.com
4       5      retry     30s
5       6      greeting  Hello and welcome
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = r#"# Mail server
host     = "smtp.example.com"
port     = 587
from     = ops@example.com
retry    = 30s
greeting = Hello and welcome
"#;
let bytes = text.as_bytes();
let setting = trex::parse(r#"^ \W:name "=" (.*? $ .):value"#).expect("valid pattern");
let settings: Vec<(&[u8], &[u8])> = trex::captures(&setting, bytes, &trex::scan(&setting, bytes))
    .iter()
    .map(|m| (m.group("name", bytes).expect("a name"), m.group("value", bytes).expect("a value")))
    .collect();
assert_eq!(settings.len(), 5);
assert_eq!(settings[4], (&b"greeting"[..], &b"Hello and welcome"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> setting = trex.Pattern(r'^ \W:name "=" (.*? $ .):value')
>>> {m["name"]: m["value"] for m in setting.scan(open("mail.conf").read())}
{'host': '"smtp.example.com"', 'port': '587', 'from': 'ops@example.com', 'retry': '30s', 'greeting': 'Hello and welcome'}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./mail.conf | ConvertFrom-TrexText '^ \W:name "=" (.*? $ .):value'

name     value
----     -----
host     "smtp.example.com"
port     587
from     ops@example.com
retry    30s
greeting Hello and welcome
```
{{< /tab >}}
{{< /tabs >}}

| Part | What it does here |
|---|---|
| `^` | The match starts at the first token of a line. |
| `\W:name` | Matches a word and saves it. |
| `(.*? $ .):value` | Matches everything up to the end of the line and saves it. |

`$` is a place in the line, just before the last token. The `.` after it matches that last token.

## Common mistakes

### A value comes from the wrong line

`.*?` can skip to a later line. In the first search below, the paid order 1042 gets the reason of the next order. The
second search has `[^\T]*?`, which stops at the time that starts the next line:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"order" "=" \N:order .*? "reason" "=" \Q:reason' payments.log --format '${order},${reason}'
1042,"card expired"
1044,"no funds"

$ trex scan '"order" "=" \N:order [^\T]*? "reason" "=" \Q:reason' payments.log --format '${order},${reason}'
1043,"card expired"
1045,"no funds"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = r#"2026-03-02 09:14:02 paid    order=1042 amount=$25.00 user=ann@y.org
2026-03-02 09:14:31 refused order=1043 amount=$310.50 user=bob@x.com reason="card expired"
2026-03-02 09:15:08 paid    order=1044 amount=$8.75 user=ted@z.net
2026-03-02 09:16:45 refused order=1045 user=eve@x.com amount=$99.00 reason="no funds"
2026-03-02 09:17:20 refused order=1046 amount=$12.00 user=kim@y.org
"#;
let bytes = log.as_bytes();
let orders = |pattern: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    let row = trex::Template::parse_report("${order}", &pattern.capture_names()).expect("valid template");
    trex::captures(&pattern, bytes, &trex::scan(&pattern, bytes)).iter().map(|m| row.render(m, bytes)).collect()
};
assert_eq!(orders(r#""order" "=" \N:order .*? "reason" "=" \Q:reason"#), ["1042", "1044"]);
assert_eq!(orders(r#""order" "=" \N:order [^\T]*? "reason" "=" \Q:reason"#), ["1043", "1045"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for skip in [".*?", r"[^\T]*?"]:
...     reasons = trex.Pattern(r'"order" "=" \N:order ' + skip + r' "reason" "=" \Q:reason')
...     print([(m["order"], m["reason"]) for m in reasons.scan(log)])
[('1042', '"card expired"'), ('1044', '"no funds"')]
[('1043', '"card expired"'), ('1045', '"no funds"')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content ./payments.log -Raw | ConvertFrom-TrexText '"order" "=" \N:order .*? "reason" "=" \Q:reason'

order reason
----- ------
1042  "card expired"
1044  "no funds"

PS> Get-Content ./payments.log -Raw | ConvertFrom-TrexText '"order" "=" \N:order [^\T]*? "reason" "=" \Q:reason'

order reason
----- ------
1043  "card expired"
1045  "no funds"
```
{{< /tab >}}
{{< /tabs >}}

### Nothing matches

Print the tokens of a line with `trex tokens`, as above. Often a value has another kind than the one in the pattern:
`$99.00` is an amount of money, so `\N` does not match it. Then compare the spaces. `"order="` does not find `order = 1042`,
and `"order" "="` does.

### `expected a name after '='`

This error means that the pattern has `=` without quotes. Write `"="`, as the message shows. Without
quotes, `=name` has a meaning of its own: it matches a saved value again.

### The names are empty in the output

In Bash and PowerShell, use single quotes around the text after `--format`. In double quotes, the shell
replaces `${order}` before TREX runs.

## Next steps

- [Build a pattern from an example](../build-a-pattern-from-an-example/) writes such a pattern for you.
- [Filter by value](../filter-by-value/) keeps only the matches over an amount.
- [Count and rank matches](../../work-with-logs/count-and-rank-matches/) counts the refused payments by reason.
