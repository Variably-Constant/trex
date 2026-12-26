---
title: Token recipes
linkTitle: Token recipes
weight: 2
aliases:
  - /docs/how-to/custom-atom-recipes/
---

This page has declarations that you can copy: the lines of web server and system logs, stack traces, secret keys,
personal numbers, postcodes and medical codes. Each recipe shows the declaration and what it finds in a file.
[Declare your own tokens](../declare-your-own-tokens/) explains how to write one yourself.

## Names that TREX already has

These names need no declaration. `trex lib` prints the full list with a description of each:

| For | Names |
|---|---|
| Keys and tokens | `\{awskey}` `\{github_token}` `\{slack_token}` `\{stripe_key}` `\{private_key}` |
| Numbers with a check digit | `\{iban}` `\{isbn}` `\{imei}` `\{ean13}` |
| Software | `\{cve}` `\{git_sha}` `\{docker_image}` `\{k8s_name}` |
| Web servers | `\{http_method}` `\{http_4xx}` `\{http_5xx}` |
| Logs and networks | `\{log_level}` `\{ip_private}` `\{ip_loopback}` |

For example, `\{iban}` finds the number of a bank account:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{iban}' --text 'pay to GB82 WEST 1234 5698 7654 32 by Friday'
[7..34] "GB82 WEST 1234 5698 7654 32"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "pay to GB82 WEST 1234 5698 7654 32 by Friday";
let account = trex::parse(r"\{iban}").expect("valid pattern");
let found: Vec<&str> = trex::scan(&account, text.as_bytes()).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["GB82 WEST 1234 5698 7654 32"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> trex.Pattern(r"\{iban}").find("pay to GB82 WEST 1234 5698 7654 32 by Friday").text
'GB82 WEST 1234 5698 7654 32'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\{iban}' -InputObject 'pay to GB82 WEST 1234 5698 7654 32 by Friday' -Raw
GB82 WEST 1234 5698 7654 32
```
{{< /tab >}}
{{< /tabs >}}

## The lines of a web server log

Apache and nginx write one line for each request. Save this declaration in a file:

```console
$ cat web.trex
let access = ^ (?bytes:[\w.:-]+):client . .:user "[" \T:time "]" \Q:request \N:status .:bytes \Q:referrer \Q:agent
$ cat access.log
10.0.0.7 - - [02/Mar/2026:09:14:02 +0100] "GET /cart HTTP/1.1" 200 2326 "https://shop.example.com/" "Mozilla/5.0"
2001:db8::7 - ann [02/Mar/2026:09:14:05 +0100] "POST /login HTTP/1.1" 302 - "-" "curl/8.4.0"
web-07.example.com - bob [02/Mar/2026:09:15:31 +0100] "GET /missing HTTP/1.1" 404 512 "-" "Mozilla/5.0"
```

Then use the name with `--lib`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{access}' --lib web.trex access.log --format '${status} ${client} ${request}'
200 10.0.0.7 "GET /cart HTTP/1.1"
302 2001:db8::7 "POST /login HTTP/1.1"
404 web-07.example.com "GET /missing HTTP/1.1"

$ trex top '\{access}' '${status}' --lib web.trex access.log
200  1
302  1
404  1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = r#"10.0.0.7 - - [02/Mar/2026:09:14:02 +0100] "GET /cart HTTP/1.1" 200 2326 "https://shop.example.com/" "Mozilla/5.0"
2001:db8::7 - ann [02/Mar/2026:09:14:05 +0100] "POST /login HTTP/1.1" 302 - "-" "curl/8.4.0"
web-07.example.com - bob [02/Mar/2026:09:15:31 +0100] "GET /missing HTTP/1.1" 404 512 "-" "Mozilla/5.0"
"#;
let recipe = r#"let access = ^ (?bytes:[\w.:-]+):client . .:user "[" \T:time "]" \Q:request \N:status .:bytes \Q:referrer \Q:agent
"#;
let mut names = trex::ShapeSet::new();
names.declare_text(recipe).expect("valid declarations");
let access = trex::parser::parse_with_shapes(r"\{access}", &names).expect("valid pattern");
let found = trex::scan_with_shapes(&access, log.as_bytes(), &names);
let status: Vec<&[u8]> = trex::captures_with_shapes(&access, log.as_bytes(), &names, &found)
    .iter()
    .map(|m| m.group("status", log.as_bytes()).expect("a status"))
    .collect();
assert_eq!(status, [&b"200"[..], b"302", b"404"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> access = trex.Pattern(r"\{access}", lib="web.trex")
>>> for m in access.scan(open("access.log").read()):
...     print(m["status"], m["client"], m["request"])
200 10.0.0.7 "GET /cart HTTP/1.1"
302 2001:db8::7 "POST /login HTTP/1.1"
404 web-07.example.com "GET /missing HTTP/1.1"
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $web = New-TrexLibrary -Path ./web.trex
PS> Get-Content ./access.log | ConvertFrom-TrexText '\{access}' -Library $web | Format-Table status, client, request

status client             request
------ ------             -------
200    10.0.0.7           "GET /cart HTTP/1.1"
302    2001:db8::7        "POST /login HTTP/1.1"
404    web-07.example.com "GET /missing HTTP/1.1"
```
{{< /tab >}}
{{< /tabs >}}

A `let` declaration is a pattern with a name. It keeps the saved names inside it, here `client`, `user`, `time`,
`request`, `status`, `bytes`, `referrer` and `agent`. All the recipes below work in the same way in each language.

## The lines of a system log

This recipe reads the start of each line that `syslog` or `systemd` writes, with both of the usual forms of the time:

```console
$ cat system.trex
let syslog = ^ \T:time (?bytes:[\w.-]+):host (?bytes:[\w./-]+):program ("[" \N:pid "]")? ":"
$ cat auth.log
Oct  8 18:46:03 web-01 sshd[4121]: Failed password for root from 10.0.0.9 port 22 ssh2
Oct  8 18:46:09 web-01 sshd[4121]: Failed password for root from 10.0.0.9 port 22 ssh2
Oct  8 18:47:30 web-01 sudo: ann : TTY=pts/0 ; PWD=/home/ann ; USER=root ; COMMAND=/bin/ls
2026-10-08T18:48:01.123456+02:00 web-02 postfix/smtpd[880]: connect from mail.example.com
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{syslog}' --lib system.trex auth.log --fields
record  lines  time                              host    program        pid
1       1      Oct  8 18:46:03                   web-01  sshd           4121
2       2      Oct  8 18:46:09                   web-01  sshd           4121
3       3      Oct  8 18:47:30                   web-01  sudo           -
4       4      2026-10-08T18:48:01.123456+02:00  web-02  postfix/smtpd  880
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = b"Oct  8 18:46:03 web-01 sshd[4121]: Failed password for root from 10.0.0.9 port 22 ssh2
Oct  8 18:46:09 web-01 sshd[4121]: Failed password for root from 10.0.0.9 port 22 ssh2
Oct  8 18:47:30 web-01 sudo: ann : TTY=pts/0 ; PWD=/home/ann ; USER=root ; COMMAND=/bin/ls
2026-10-08T18:48:01.123456+02:00 web-02 postfix/smtpd[880]: connect from mail.example.com
";
let mut names = trex::ShapeSet::new();
names.declare_text(r#"let syslog = ^ \T:time (?bytes:[\w.-]+):host (?bytes:[\w./-]+):program ("[" \N:pid "]")? ":"
"#).expect("valid declarations");
let entry = trex::parser::parse_with_shapes(r"\{syslog}", &names).expect("valid pattern");
let row = trex::Template::parse_report("${host} ${program} ${pid}", &entry.capture_names()).expect("valid template");
let found = trex::captures_with_shapes(&entry, log, &names, &trex::scan_with_shapes(&entry, log, &names));
let rows: Vec<String> = found.iter().map(|m| row.render(m, log)).collect();
assert_eq!(rows, ["web-01 sshd 4121", "web-01 sshd 4121", "web-01 sudo ", "web-02 postfix/smtpd 880"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for m in trex.Pattern(r"\{syslog}", lib="system.trex").scan(open("auth.log").read()):
...     print(m["time"], m["host"], m["program"], m["pid"])
Oct  8 18:46:03 web-01 sshd 4121
Oct  8 18:46:09 web-01 sshd 4121
Oct  8 18:47:30 web-01 sudo None
2026-10-08T18:48:01.123456+02:00 web-02 postfix/smtpd 880
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $system = New-TrexLibrary -Path ./system.trex
PS> Get-Content ./auth.log | ConvertFrom-TrexText '\{syslog}' -Library $system | Format-Table time, host, program, pid

time                             host   program       pid
----                             ----   -------       ---
Oct  8 18:46:03                  web-01 sshd          4121
Oct  8 18:46:09                  web-01 sshd          4121
Oct  8 18:47:30                  web-01 sudo
2026-10-08T18:48:01.123456+02:00 web-02 postfix/smtpd 880
```
{{< /tab >}}
{{< /tabs >}}

## Stack traces

These two recipes find the file, the line number and the function in the errors of Python and Java:

```console
$ cat traces.trex
let python_frame = "File" \Q:file "," "line" \N:lineno "," "in" (\W | "<" \W ">"):function
let java_frame = "at" (?bytes:[\w.$<>]+):method "(" (?bytes:[\w.]+):file ":" \N:lineno ")"
$ cat python.log
Traceback (most recent call last):
  File "/srv/shop/app.py", line 42, in <module>
    main()
  File "/srv/shop/cart.py", line 7, in total
    return sum(prices)
$ cat java.log
java.lang.NullPointerException: price is null
	at com.shop.Cart.total(Cart.java:42)
	at com.shop.Order.<init>(Order.java:17)
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{python_frame}' --lib traces.trex python.log --fields
record  lines  file                 lineno  function
1       2      "/srv/shop/app.py"   42      <module>
2       4      "/srv/shop/cart.py"  7       total

$ trex scan '\{java_frame}' --lib traces.trex java.log --fields
record  lines  method                 file        lineno
1       2      com.shop.Cart.total    Cart.java   42
2       3      com.shop.Order.<init>  Order.java  17
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let trace = br#"Traceback (most recent call last):
  File "/srv/shop/app.py", line 42, in <module>
    main()
  File "/srv/shop/cart.py", line 7, in total
    return sum(prices)
"#;
let mut names = trex::ShapeSet::new();
names.declare_text(r#"let python_frame = "File" \Q:file "," "line" \N:lineno "," "in" (\W | "<" \W ">"):function
let java_frame = "at" (?bytes:[\w.$<>]+):method "(" (?bytes:[\w.]+):file ":" \N:lineno ")"
"#).expect("valid declarations");
let frame = trex::parser::parse_with_shapes(r"\{python_frame}", &names).expect("valid pattern");
let row = trex::Template::parse_report("${file} ${lineno} ${function}", &frame.capture_names()).expect("valid template");
let found = trex::captures_with_shapes(&frame, trace, &names, &trex::scan_with_shapes(&frame, trace, &names));
let rows: Vec<String> = found.iter().map(|m| row.render(m, trace)).collect();
assert_eq!(rows, [r#""/srv/shop/app.py" 42 <module>"#, r#""/srv/shop/cart.py" 7 total"#]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for m in trex.Pattern(r"\{python_frame}", lib="traces.trex").scan(open("python.log").read()):
...     print(m["file"], m["lineno"], m["function"])
"/srv/shop/app.py" 42 <module>
"/srv/shop/cart.py" 7 total
>>> for m in trex.Pattern(r"\{java_frame}", lib="traces.trex").scan(open("java.log").read()):
...     print(m["method"], m["file"], m["lineno"])
com.shop.Cart.total Cart.java 42
com.shop.Order.<init> Order.java 17
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $traces = New-TrexLibrary -Path ./traces.trex
PS> Get-Content ./python.log | ConvertFrom-TrexText '\{python_frame}' -Library $traces

file                lineno function
----                ------ --------
"/srv/shop/app.py"  42     <module>
"/srv/shop/cart.py" 7      total

PS> Get-Content ./java.log | ConvertFrom-TrexText '\{java_frame}' -Library $traces

method                file       lineno
------                ----       ------
com.shop.Cart.total   Cart.java  42
com.shop.Order.<init> Order.java 17
```
{{< /tab >}}
{{< /tabs >}}

## Secret keys

TREX does not have names for the keys of GitLab, npm and Hugging Face. This file declares them, and adds a rule that
reports each key:

```console
$ cat secrets.trex
shape gitlab_token = `glpat-[\w-]{20}`
kind npm_token = `npm_[A-Za-z0-9]{36}`
kind hf_token = `hf_[A-Za-z]{34}`
rule secret error "a secret key that starts with ${0:first8}" = \{gitlab_token} | \{npm_token} | \{hf_token}
$ cat deploy.env
GITLAB_TOKEN=glpat-xxxxxxxxxxxxxxxxxxxx
NPM_TOKEN=npm_aaaaaaaaaabbbbbbbbbbcccccccccc012345
HF_TOKEN=hf_aaaaaaaaaabbbbbbbbbbccccccccccdddd
REGION=us-east-1
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --rules secrets.trex deploy.env
deploy.env:1:14: error: a secret key that starts with glpat-xx [secret]
deploy.env:2:11: error: a secret key that starts with npm_aaaa [secret]
deploy.env:3:10: error: a secret key that starts with hf_aaaaa [secret]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let settings = b"GITLAB_TOKEN=glpat-xxxxxxxxxxxxxxxxxxxx
NPM_TOKEN=npm_aaaaaaaaaabbbbbbbbbbcccccccccc012345
HF_TOKEN=hf_aaaaaaaaaabbbbbbbbbbccccccccccdddd
REGION=us-east-1
";
let mut names = trex::ShapeSet::new();
names.declare_text(r#"shape gitlab_token = `glpat-[\w-]{20}`
kind npm_token = `npm_[A-Za-z0-9]{36}`
kind hf_token = `hf_[A-Za-z]{34}`
rule secret error "a secret key that starts with ${0:first8}" = \{gitlab_token} | \{npm_token} | \{hf_token}
"#).expect("valid declarations");
let check = trex::rule_scan::RuleScan::new(names).expect("valid rules");
let lines = trex::files::LineIndex::new(settings);
let found = check.findings(Some("deploy.env"), settings, &lines, None).expect("findings");
assert_eq!(found.len(), 3);
assert_eq!(found[1].message, "a secret key that starts with npm_aaaa");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> for f in trex.Library.load("secrets.trex").check(path="deploy.env"):
...     print(f.line, f.severity, f.message)
1 error a secret key that starts with glpat-xx
2 error a secret key that starts with npm_aaaa
3 error a secret key that starts with hf_aaaaa
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Invoke-TrexRule -Path ./deploy.env -RuleFile ./secrets.trex | Format-Table Severity, Region, Message

Severity Region Message
-------- ------ -------
   Error 1:14   a secret key that starts with glpat-xx
   Error 2:11   a secret key that starts with npm_aaaa
   Error 3:10   a secret key that starts with hf_aaaaa
```
{{< /tab >}}
{{< /tabs >}}

The message has only the first eight characters of a key, so the report does not show the whole key.
[Check files with rules](../../read-and-change-code/check-files-with-rules/) shows how to run it for each change.

## Personal numbers and postcodes

This file has four declarations. The example uses two of them: it masks the social security numbers of a list, and
extracts the ZIP codes:

```console
$ cat people.trex
kind ssn = [`\d{3}` -- `000|666|9\d\d`] "-" [`\d{2}` -- `00`] "-" [`\d{4}` -- `0000`]
shape uk_postcode = `[A-Z]{1,2}\d[A-Z\d]? \d[A-Z]{2}`
shape ca_postcode = `[A-Z]\d[A-Z] \d[A-Z]\d`
let us_zip = `[A-Z]{2}`:state `\d{5}`:zip ("-" `\d{4}`)?
$ cat clients.txt
Ann, 123-45-6789, Austin, TX 78701
Bob, 912-34-5678, Reno, NV 89501
Cleo, order 12345, London SW1A 1AA
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '\{ssn}' --lib people.trex clients.txt
Ann, ***********, Austin, TX 78701
Bob, 912-34-5678, Reno, NV 89501
Cleo, order 12345, London SW1A 1AA

$ trex scan '\{us_zip}' --lib people.trex clients.txt --fields
record  lines  state  zip
1       1      TX     78701
2       2      NV     89501
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::rewrite::{Mask, redactions_with_shapes};

let clients = b"Ann, 123-45-6789, Austin, TX 78701
Bob, 912-34-5678, Reno, NV 89501
Cleo, order 12345, London SW1A 1AA
";
let mut names = trex::ShapeSet::new();
names.declare_text(r#"kind ssn = [`\d{3}` -- `000|666|9\d\d`] "-" [`\d{2}` -- `00`] "-" [`\d{4}` -- `0000`]
shape uk_postcode = `[A-Z]{1,2}\d[A-Z\d]? \d[A-Z]{2}`
shape ca_postcode = `[A-Z]\d[A-Z] \d[A-Z]\d`
let us_zip = `[A-Z]{2}`:state `\d{5}`:zip ("-" `\d{4}`)?
"#).expect("valid declarations");

let ssn = trex::parser::parse_with_shapes(r"\{ssn}", &names).expect("valid pattern");
let found = trex::scan_with_shapes(&ssn, clients, &names);
let mut mask = Mask::parse("*").expect("a valid mask");
let edits = redactions_with_shapes(clients, &found, &[], &mut mask, &ssn, &names);
let masked = trex::files::written(clients, &edits, trex::files::ReadAs::Decoded);
assert!(masked.starts_with(b"Ann, ***********, Austin, TX 78701\nBob, 912-34-5678"));

let place = trex::parser::parse_with_shapes(r"\{us_zip}", &names).expect("valid pattern");
let found = trex::captures_with_shapes(&place, clients, &names, &trex::scan_with_shapes(&place, clients, &names));
assert_eq!(found.len(), 2);
assert_eq!(found[1].group("zip", clients), Some(&b"89501"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> clients = open("clients.txt").read()
>>> print(trex.Pattern(r"\{ssn}", lib="people.trex").redact(clients), end="")
Ann, ***********, Austin, TX 78701
Bob, 912-34-5678, Reno, NV 89501
Cleo, order 12345, London SW1A 1AA
>>> [(m["state"], m["zip"]) for m in trex.Pattern(r"\{us_zip}", lib="people.trex").scan(clients)]
[('TX', '78701'), ('NV', '89501')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $people = New-TrexLibrary -Path ./people.trex
PS> Protect-TrexText '\{ssn}' -Path ./clients.txt -Library $people
Ann, ***********, Austin, TX 78701
Bob, 912-34-5678, Reno, NV 89501
Cleo, order 12345, London SW1A 1AA

PS> Get-Content ./clients.txt | ConvertFrom-TrexText '\{us_zip}' -Library $people

state zip
----- ---
TX    78701
NV    89501
```
{{< /tab >}}
{{< /tabs >}}

| Name | What it finds |
|---|---|
| `ssn` | A social security number of the USA. `[A -- B]` means A but not B: no number starts with 000, 666 or 9. |
| `uk_postcode` | A British postcode, such as `SW1A 1AA`. |
| `ca_postcode` | A Canadian postcode, such as `K1A 0B1`. |
| `us_zip` | A state and a ZIP code. Without the state, each number with five digits, such as an order number, is a match. |

## Medical codes

Diagnoses have ICD-10 codes such as `J45.909`. Masking them with `pseudonym` hides the diagnosis, and still shows
which entries have the same one:

```console
$ cat medical.trex
shape icd10 = `[A-Z]\d[\dA-Z](\.[\dA-Z]{1,4})?`
$ cat visits.txt
2026-03-02 patient 1: J45.909, E11.9
2026-03-02 patient 2: I10
2026-03-03 patient 1: J45.909
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '\{icd10}' --mask pseudonym --lib medical.trex visits.txt
2026-03-02 patient 1: ICD10_1, ICD10_2
2026-03-02 patient 2: ICD10_3
2026-03-03 patient 1: ICD10_1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::rewrite::{Mask, redactions_with_shapes};

let visits = b"2026-03-02 patient 1: J45.909, E11.9
2026-03-02 patient 2: I10
2026-03-03 patient 1: J45.909
";
let mut names = trex::ShapeSet::new();
names.declare_text(r"shape icd10 = `[A-Z]\d[\dA-Z](\.[\dA-Z]{1,4})?`
").expect("valid declarations");
let code = trex::parser::parse_with_shapes(r"\{icd10}", &names).expect("valid pattern");
let found = trex::scan_with_shapes(&code, visits, &names);
let mut mask = Mask::parse("pseudonym").expect("a valid mask");
let edits = redactions_with_shapes(visits, &found, &[], &mut mask, &code, &names);
let masked = trex::files::written(visits, &edits, trex::files::ReadAs::Decoded);
assert!(masked.ends_with(b"patient 2: ICD10_3\n2026-03-03 patient 1: ICD10_1\n"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> codes = trex.Pattern(r"\{icd10}", lib="medical.trex")
>>> print(codes.redact(open("visits.txt").read(), mask="pseudonym"), end="")
2026-03-02 patient 1: ICD10_1, ICD10_2
2026-03-02 patient 2: ICD10_3
2026-03-03 patient 1: ICD10_1
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $medical = New-TrexLibrary -Path ./medical.trex
PS> Protect-TrexText '\{icd10}' -Mask pseudonym -Path ./visits.txt -Library $medical
2026-03-02 patient 1: ICD10_1, ICD10_2
2026-03-02 patient 2: ICD10_3
2026-03-03 patient 1: ICD10_1
```
{{< /tab >}}
{{< /tabs >}}

## Hashtags

This recipe finds a `#` with a word after it. The example counts each hashtag of a message:

```console
$ cat social.trex
kind hashtag = "#" `\a\w*`
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex top '\{hashtag}' '${0}' --lib social.trex --text 'loving #rust and #regex, more #rust; not #1'
#rust   2
#regex  1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "loving #rust and #regex, more #rust; not #1";
let mut names = trex::ShapeSet::new();
names.declare_kind(r##"hashtag = "#" `\a\w*`"##).expect("valid declaration");
let hashtag = trex::parser::parse_with_shapes(r"\{hashtag}", &names).expect("valid pattern");
let found: Vec<&str> = trex::scan_with_shapes(&hashtag, text.as_bytes(), &names).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["#rust", "#regex", "#rust"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> text = "loving #rust and #regex, more #rust; not #1"
>>> trex.Pattern(r"\{hashtag}", lib="social.trex").count_by("${0}", text, order="count")
[('#rust', 2), ('#regex', 1)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $social = New-TrexLibrary -Path ./social.trex
PS> 'loving #rust and #regex, more #rust; not #1' | Group-TrexMatch '\{hashtag}' -Key '${0}' -Library $social

Key    Count
---    -----
#rust      2
#regex     1
```
{{< /tab >}}
{{< /tabs >}}

`\a` is a letter, so `#1` is not a hashtag.

## Common mistakes

### A recipe finds too much

Some codes look like ordinary text. `B12` is a medical code, a vitamin and the name of a gate at an airport. Use such
a recipe only on files that have the codes, or add the word before the code: `"diagnosis" ":" \{icd10}`.

## Next steps

- [Declare your own tokens](../declare-your-own-tokens/) explains `kind` and `shape`.
- [Test your declarations](../test-your-declarations/) checks a recipe against your own examples.
- [Mask private data](../../work-with-logs/mask-private-data/) has more about `trex redact`.
