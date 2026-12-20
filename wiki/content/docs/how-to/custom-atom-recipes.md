---
title: Custom atom recipes
linkTitle: Custom atom recipes
weight: 72
---

Declare atoms for codes, ids, secrets and log formats that TREX does not ship, each one tested and
used on every surface. The recipes cover what people often search logs and data for, from regex
libraries, secret scanners, PII detectors and Logstash's Grok patterns. [Your own
atoms](../../tutorial/your-own-atoms/) teaches the declarations step by step, and [pattern
files](../../reference/pattern-files/) lists them all.

## Diagnosis codes in clinical notes

An ICD-10-CM code is a letter, two characters and an optional decimal part, `J45.909`, and the
lexer reads one as a word, a dot and a number. A shape makes each code one token. A pseudonym mask
replaces each distinct code with the same stand-in everywhere, so a masked note still shows which
entries share a diagnosis:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '\{icd10}' --shape 'icd10 = `[A-Z][0-9][0-9A-Z](\.[0-9A-Z]{1,4})?`' --mask pseudonym --text 'pt 1: J45.909, E11.9; pt 2: J45.909'
pt 1: ICD10_1, ICD10_2; pt 2: ICD10_1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut lib = trex::ShapeSet::new();
lib.declare_text("shape icd10 = `[A-Z][0-9][0-9A-Z](\\.[0-9A-Z]{1,4})?`").expect("a declaration that parses");
let pat = trex::parser::parse_with_shapes(r"\{icd10}", &lib).expect("valid pattern");
let note = b"pt 1: J45.909, E11.9; pt 2: J45.909";
let matches = trex::captures_with_shapes(&pat, note, &lib, &trex::scan_with_shapes(&pat, note, &lib));
let mut mask = trex::Mask::parse("pseudonym").expect("a mask");
let names: Vec<Vec<u8>> = trex::redactions_with_shapes(note, &matches, &[], &mut mask, &pat, &lib)
    .into_iter()
    .map(|e| e.replacement)
    .collect();
assert_eq!(names, [b"ICD10_1".to_vec(), b"ICD10_2".to_vec(), b"ICD10_1".to_vec()]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> clinical = trex.Library()
>>> clinical.shape("icd10", r"[A-Z][0-9][0-9A-Z](\.[0-9A-Z]{1,4})?")
>>> trex.Pattern(r"\{icd10}", lib=clinical).redact("pt 1: J45.909, E11.9; pt 2: J45.909", mask="pseudonym")
'pt 1: ICD10_1, ICD10_2; pt 2: ICD10_1'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $clinical = New-TrexLibrary
PS> Register-TrexAtom icd10 -Shape '[A-Z][0-9][0-9A-Z](\.[0-9A-Z]{1,4})?' -Library $clinical
PS> 'pt 1: J45.909, E11.9; pt 2: J45.909' | Protect-TrexText '\{icd10}' -Mask pseudonym -Library $clinical
pt 1: ICD10_1, ICD10_2; pt 2: ICD10_1
```
{{< /tab >}}
{{< /tabs >}}

## US ZIP codes beside a state

A ZIP code is five digits, so a shape would make every five-digit number a ZIP code, order numbers
included. A `let` reads the state before the code instead, and captures both:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{zip}' --let 'zip = `[A-Z]{2}`:state `[0-9]{5}`:zip5 ("-" `[0-9]{4}`)?' --text 'Austin, TX 78701-1234; Reno, NV 89501; order 12345' --format '${state} ${zip5}'
TX 78701
NV 89501
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut lib = trex::ShapeSet::new();
lib.declare_text("let zip = `[A-Z]{2}`:state `[0-9]{5}`:zip5 (\"-\" `[0-9]{4}`)?").expect("a declaration that parses");
let pat = trex::parser::parse_with_shapes(r"\{zip}", &lib).expect("valid pattern");
let text = b"Austin, TX 78701-1234; Reno, NV 89501; order 12345";
let found: Vec<(&[u8], &[u8])> = trex::captures_with_shapes(&pat, text, &lib, &trex::scan_with_shapes(&pat, text, &lib))
    .iter()
    .map(|m| (m.group("state", text).expect("bound"), m.group("zip5", text).expect("bound")))
    .collect();
assert_eq!(found, [(&b"TX"[..], &b"78701"[..]), (b"NV", b"89501")]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> places = trex.Library()
>>> places.let("zip", r'`[A-Z]{2}`:state `[0-9]{5}`:zip5 ("-" `[0-9]{4}`)?')
>>> [(m["state"], m["zip5"]) for m in trex.Pattern(r"\{zip}", lib=places).scan("Austin, TX 78701-1234; Reno, NV 89501; order 12345")]
[('TX', '78701'), ('NV', '89501')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $places = New-TrexLibrary
PS> Register-TrexAtom zip -Pattern '`[A-Z]{2}`:state `[0-9]{5}`:zip5 ("-" `[0-9]{4}`)?' -Library $places
PS> Select-TrexMatch '\{zip}' -InputObject 'Austin, TX 78701-1234; Reno, NV 89501; order 12345' -Library $places -Format '${state} ${zip5}'
TX 78701
NV 89501
```
{{< /tab >}}
{{< /tabs >}}

Any two capital letters before five digits pass. To take only real states, list them in a `let`
of their own, `let state = "AL" | "AK" | ...`, and read `\{state}` in place of the byte-pattern.

## US Social Security numbers, leaving out ranges never issued

An SSN is written `123-45-6789`, three tokens to the lexer, and none begins with `000`, `666` or a
`9`. A shape makes the number one token, and a token class subtracts the ranges never issued,
where a regex would need lookaheads:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex redact '[\{ssn} -- `000-.*` -- `666-.*` -- `9.*`]' --shape 'ssn = `[0-9]{3}-[0-9]{2}-[0-9]{4}`' --text 'ssn 123-45-6789, test 912-34-5678'
ssn ***********, test 912-34-5678
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut lib = trex::ShapeSet::new();
lib.declare_text("shape ssn = `[0-9]{3}-[0-9]{2}-[0-9]{4}`").expect("a declaration that parses");
let pat = trex::parser::parse_with_shapes(r"[\{ssn} -- `000-.*` -- `666-.*` -- `9.*`]", &lib).expect("valid pattern");
let text = "ssn 123-45-6789, test 912-34-5678";
let found: Vec<&str> = trex::scan_with_shapes(&pat, text.as_bytes(), &lib).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["123-45-6789"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> people = trex.Library()
>>> people.shape("ssn", r"[0-9]{3}-[0-9]{2}-[0-9]{4}")
>>> trex.Pattern(r"[\{ssn} -- `000-.*` -- `666-.*` -- `9.*`]", lib=people).redact("ssn 123-45-6789, test 912-34-5678")
'ssn ***********, test 912-34-5678'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $people = New-TrexLibrary
PS> Register-TrexAtom ssn -Shape '[0-9]{3}-[0-9]{2}-[0-9]{4}' -Library $people
PS> 'ssn 123-45-6789, test 912-34-5678' | Protect-TrexText '[\{ssn} -- `000-.*` -- `666-.*` -- `9.*`]' -Library $people
ssn ***********, test 912-34-5678
```
{{< /tab >}}
{{< /tabs >}}

## Postcodes with a space inside

A UK postcode, `SW1A 1AA`, and a Canadian postal code, `K1A 0B1`, each hold a space. A shape is
matched against the bytes before the lexer splits at whitespace, so it can hold one:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{uk_postcode} | \{ca_postal}' --shape 'uk_postcode = `[A-Z]{1,2}[0-9][A-Z0-9]? [0-9][A-Z]{2}`' --shape 'ca_postal = `[ABCEGHJ-NPRSTVXY][0-9][ABCEGHJ-NPRSTV-Z] [0-9][ABCEGHJ-NPRSTV-Z][0-9]`' --text 'SW1A 1AA, M1 1AE and K1A 0B1; not SW1A1AA'
[0..8] "SW1A 1AA"
[10..16] "M1 1AE"
[21..28] "K1A 0B1"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut lib = trex::ShapeSet::new();
lib.declare_text("shape uk_postcode = `[A-Z]{1,2}[0-9][A-Z0-9]? [0-9][A-Z]{2}`\nshape ca_postal = `[ABCEGHJ-NPRSTVXY][0-9][ABCEGHJ-NPRSTV-Z] [0-9][ABCEGHJ-NPRSTV-Z][0-9]`").expect("declarations that parse");
let pat = trex::parser::parse_with_shapes(r"\{uk_postcode} | \{ca_postal}", &lib).expect("valid pattern");
let text = "SW1A 1AA, M1 1AE and K1A 0B1; not SW1A1AA";
let found: Vec<&str> = trex::scan_with_shapes(&pat, text.as_bytes(), &lib).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["SW1A 1AA", "M1 1AE", "K1A 0B1"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> post = trex.Library()
>>> post.shape("uk_postcode", r"[A-Z]{1,2}[0-9][A-Z0-9]? [0-9][A-Z]{2}")
>>> post.shape("ca_postal", r"[ABCEGHJ-NPRSTVXY][0-9][ABCEGHJ-NPRSTV-Z] [0-9][ABCEGHJ-NPRSTV-Z][0-9]")
>>> [m.text for m in trex.Pattern(r"\{uk_postcode} | \{ca_postal}", lib=post).scan("SW1A 1AA, M1 1AE and K1A 0B1; not SW1A1AA")]
['SW1A 1AA', 'M1 1AE', 'K1A 0B1']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $post = New-TrexLibrary
PS> Register-TrexAtom uk_postcode -Shape '[A-Z]{1,2}[0-9][A-Z0-9]? [0-9][A-Z]{2}' -Library $post
PS> Register-TrexAtom ca_postal -Shape '[ABCEGHJ-NPRSTVXY][0-9][ABCEGHJ-NPRSTV-Z] [0-9][ABCEGHJ-NPRSTV-Z][0-9]' -Library $post
PS> Select-TrexMatch '\{uk_postcode} | \{ca_postal}' -InputObject 'SW1A 1AA, M1 1AE and K1A 0B1; not SW1A1AA' -Library $post -Raw
SW1A 1AA
M1 1AE
K1A 0B1
```
{{< /tab >}}
{{< /tabs >}}

## Tokens the shipped library does not know

The shipped library knows AWS, Slack, Google, Stripe, Twilio and GitHub keys. Secret scanners
such as gitleaks list more than two hundred other token forms, and each is one shape. These three
are GitLab, npm and Hugging Face tokens, with a rule that reports any of them, so a CI step running
`scan --rules` fails when a file holds one:

```console
$ cat tokens.trex
shape gitlab_pat = `glpat-[\w-]{20}`
shape npm_token = `npm_[\a\d]{36}`
shape hf_token = `hf_\a{34}`
rule plaintext_token error "a token in plain text: ${0}" = \{gitlab_pat} | \{npm_token} | \{hf_token}
$ cat deploy.env
GITLAB_TOKEN=glpat-xxxxxxxxxxxxxxxxxxxx
NPM_TOKEN=npm_aaaaaaaaaabbbbbbbbbbcccccccccc012345
HF_TOKEN=hf_aaaaaaaaaabbbbbbbbbbccccccccccdddd
REGION=us-east-1
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --rules tokens.trex deploy.env
deploy.env:1:14: error: a token in plain text: glpat-xxxxxxxxxxxxxxxxxxxx [plaintext_token]
deploy.env:2:11: error: a token in plain text: npm_aaaaaaaaaabbbbbbbbbbcccccccccc012345 [plaintext_token]
deploy.env:3:10: error: a token in plain text: hf_aaaaaaaaaabbbbbbbbbbccccccccccdddd [plaintext_token]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let tokens = "shape gitlab_pat = `glpat-[\\w-]{20}`\nshape npm_token = `npm_[\\a\\d]{36}`\nshape hf_token = `hf_\\a{34}`\nrule plaintext_token error \"a token in plain text: ${0}\" = \\{gitlab_pat} | \\{npm_token} | \\{hf_token}\n";
let env = b"GITLAB_TOKEN=glpat-xxxxxxxxxxxxxxxxxxxx\nNPM_TOKEN=npm_aaaaaaaaaabbbbbbbbbbcccccccccc012345\nHF_TOKEN=hf_aaaaaaaaaabbbbbbbbbbccccccccccdddd\nREGION=us-east-1\n";
let mut lib = trex::ShapeSet::new();
lib.declare_text(tokens).expect("a pattern file");
let scan = trex::rule_scan::RuleScan::new(lib).expect("rules that parse");
let index = trex::files::LineIndex::new(env);
let messages: Vec<String> = scan.findings(Some("deploy.env"), env, &index, None).expect("the findings read").into_iter().map(|f| f.message).collect();
assert_eq!(messages, [
    "a token in plain text: glpat-xxxxxxxxxxxxxxxxxxxx",
    "a token in plain text: npm_aaaaaaaaaabbbbbbbbbbcccccccccc012345",
    "a token in plain text: hf_aaaaaaaaaabbbbbbbbbbccccccccccdddd",
]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [(f.line, f.column) for f in trex.Library.load("tokens.trex").check(path="deploy.env")]
[(1, 14), (2, 11), (3, 10)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Invoke-TrexRule -Path ./deploy.env -RuleFile ./tokens.trex | Select-Object Severity, Region, Rule

Severity Region Rule
-------- ------ ----
   Error 1:14   plaintext_token
   Error 2:11   plaintext_token
   Error 3:10   plaintext_token
```
{{< /tab >}}
{{< /tabs >}}

`\a` is a letter, `\d` a digit and `\w` a letter, a digit or `_`, inside a class or out, so
`[\a\d]` is a letter or a digit and `[\w-]` is a letter, a digit, `_` or `-`.
[Byte-patterns](../../reference/pattern-syntax/#byte-patterns) lists every escape and the POSIX
names a class takes.

## AWS resource names

An ARN, `arn:aws:iam::123456789012:role/ops-admin`, is about a dozen tokens to the lexer, part of
one read as base64. A shape makes it one token, so a table counts each resource:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex top '\{arn}' '${0}' --shape 'arn = `arn:aws[a-z-]{0,12}:[a-z0-9-]{1,32}:[a-z0-9-]{0,32}:[0-9]{0,12}:[\w+=.@/:*-]{1,256}`' --text 'denied arn:aws:iam::123456789012:role/ops-admin; read arn:aws:s3:::my-bucket/logs/2026; denied arn:aws:iam::123456789012:role/ops-admin'
arn:aws:iam::123456789012:role/ops-admin  2
arn:aws:s3:::my-bucket/logs/2026          1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut lib = trex::ShapeSet::new();
lib.declare_text("shape arn = `arn:aws[a-z-]{0,12}:[a-z0-9-]{1,32}:[a-z0-9-]{0,32}:[0-9]{0,12}:[\\w+=.@/:*-]{1,256}`").expect("a declaration that parses");
let pat = trex::parser::parse_with_shapes(r"\{arn}", &lib).expect("valid pattern");
let text = "denied arn:aws:iam::123456789012:role/ops-admin; read arn:aws:s3:::my-bucket/logs/2026; denied arn:aws:iam::123456789012:role/ops-admin";
let found: Vec<&str> = trex::scan_with_shapes(&pat, text.as_bytes(), &lib).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["arn:aws:iam::123456789012:role/ops-admin", "arn:aws:s3:::my-bucket/logs/2026", "arn:aws:iam::123456789012:role/ops-admin"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> aws = trex.Library()
>>> aws.shape("arn", r"arn:aws[a-z-]{0,12}:[a-z0-9-]{1,32}:[a-z0-9-]{0,32}:[0-9]{0,12}:[\w+=.@/:*-]{1,256}")
>>> trex.Pattern(r"\{arn}", lib=aws).count_by("${0}", "denied arn:aws:iam::123456789012:role/ops-admin; read arn:aws:s3:::my-bucket/logs/2026; denied arn:aws:iam::123456789012:role/ops-admin", order="count")
[('arn:aws:iam::123456789012:role/ops-admin', 2), ('arn:aws:s3:::my-bucket/logs/2026', 1)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $aws = New-TrexLibrary
PS> Register-TrexAtom arn -Shape 'arn:aws[a-z-]{0,12}:[a-z0-9-]{1,32}:[a-z0-9-]{0,32}:[0-9]{0,12}:[\w+=.@/:*-]{1,256}' -Library $aws
PS> Group-TrexMatch '\{arn}' -Key '${0}' -InputObject 'denied arn:aws:iam::123456789012:role/ops-admin; read arn:aws:s3:::my-bucket/logs/2026; denied arn:aws:iam::123456789012:role/ops-admin' -Library $aws

Key                                      Count
---                                      -----
arn:aws:iam::123456789012:role/ops-admin     2
arn:aws:s3:::my-bucket/logs/2026             1
```
{{< /tab >}}
{{< /tabs >}}

## Python traceback frames

A traceback frame, `File "app.py", line 42, in handler`, has three parts worth keeping. A `let`
captures them; a `kind` would make the frame one token with no captures. The line number's
register is `lineno`, since `${line}` in a report is the match's own line:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{pyframe}' --let 'pyframe = "File" \Q:file "," "line" \N:lineno "," "in" \W:func' --format '${file} ${lineno} ${func}' --text $'  File "app.py", line 42, in handler\n  File "/srv/lib/db.py", line 7, in run'
"app.py" 42 handler
"/srv/lib/db.py" 7 run
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut lib = trex::ShapeSet::new();
lib.declare_text(r#"let pyframe = "File" \Q:file "," "line" \N:lineno "," "in" \W:func"#).expect("a declaration that parses");
let pat = trex::parser::parse_with_shapes(r"\{pyframe}", &lib).expect("valid pattern");
let text = b"  File \"app.py\", line 42, in handler\n  File \"/srv/lib/db.py\", line 7, in run";
let frames: Vec<(&[u8], &[u8])> = trex::captures_with_shapes(&pat, text, &lib, &trex::scan_with_shapes(&pat, text, &lib))
    .iter()
    .map(|m| (m.group("lineno", text).expect("bound"), m.group("func", text).expect("bound")))
    .collect();
assert_eq!(frames, [(&b"42"[..], &b"handler"[..]), (b"7", b"run")]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> py = trex.Library()
>>> py.let("pyframe", r'"File" \Q:file "," "line" \N:lineno "," "in" \W:func')
>>> [(m["file"], m["lineno"], m["func"]) for m in trex.Pattern(r"\{pyframe}", lib=py).scan('  File "app.py", line 42, in handler\n  File "/srv/lib/db.py", line 7, in run')]
[('"app.py"', '42', 'handler'), ('"/srv/lib/db.py"', '7', 'run')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $py = New-TrexLibrary
PS> Register-TrexAtom pyframe -Pattern '"File" \Q:file "," "line" \N:lineno "," "in" \W:func' -Library $py
PS> Select-TrexMatch '\{pyframe}' -InputObject "  File `"app.py`", line 42, in handler`n  File `"/srv/lib/db.py`", line 7, in run" -Library $py -Format '${file} ${lineno} ${func}'
"app.py" 42 handler
"/srv/lib/db.py" 7 run
```
{{< /tab >}}
{{< /tabs >}}

## Web server access lines, from Grok

Logstash's Grok spells an Apache combined log line as `HTTPD_COMBINEDLOG`, a regex per field:
`%{IPORHOST:clientip}`, `%{HTTPDATE:timestamp}`, `%{QS:referrer}` and the rest. TREX's lexer
already reads the address, the bracketed time and the quoted strings as typed tokens, so the same
line is one `let` of named captures, and a `fields` line makes it a table:

```console
$ cat web.trex
let access = \I:client ("-" | \W):ident ("-" | \W):user "[" \T:time "]" \Q:request \N:status (\N | "-"):bytes \Q:referrer \Q:agent
fields access {client} {user} {time} {request} {[int]status} {bytes}
$ cat access.log
127.0.0.1 - frank [10/Oct/2000:13:55:36 -0700] "GET /apache_pb.gif HTTP/1.0" 200 2326 "http://www.example.com/start.html" "Mozilla/4.08 [en] (Win98; I ;Nav)"
10.0.0.7 - - [10/Oct/2000:13:56:02 -0700] "POST /login HTTP/1.1" 302 - "-" "curl/8.4.0"
10.0.0.9 - ann [10/Oct/2000:13:57:15 -0700] "GET /missing HTTP/1.1" 404 512 "-" "Mozilla/5.0"
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{access}' --lib web.trex access.log --fields
record  lines  client     user   time                        request                        status  bytes
1       1      127.0.0.1  frank  10/Oct/2000:13:55:36 -0700  "GET /apache_pb.gif HTTP/1.0"  200     2326
2       2      10.0.0.7   -      10/Oct/2000:13:56:02 -0700  "POST /login HTTP/1.1"         302     -
3       3      10.0.0.9   ann    10/Oct/2000:13:57:15 -0700  "GET /missing HTTP/1.1"        404     512
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut lib = trex::ShapeSet::new();
lib.declare_text(r#"let access = \I:client ("-" | \W):ident ("-" | \W):user "[" \T:time "]" \Q:request \N:status (\N | "-"):bytes \Q:referrer \Q:agent"#).expect("a declaration that parses");
let pat = trex::parser::parse_with_shapes(r"\{access}", &lib).expect("valid pattern");
let log = br#"127.0.0.1 - frank [10/Oct/2000:13:55:36 -0700] "GET /apache_pb.gif HTTP/1.0" 200 2326 "http://www.example.com/start.html" "Mozilla/4.08 [en] (Win98; I ;Nav)"
10.0.0.7 - - [10/Oct/2000:13:56:02 -0700] "POST /login HTTP/1.1" 302 - "-" "curl/8.4.0"
10.0.0.9 - ann [10/Oct/2000:13:57:15 -0700] "GET /missing HTTP/1.1" 404 512 "-" "Mozilla/5.0"
"#;
let rows: Vec<(&[u8], &[u8])> = trex::captures_with_shapes(&pat, log, &lib, &trex::scan_with_shapes(&pat, log, &lib))
    .iter()
    .map(|m| (m.group("client", log).expect("bound"), m.group("status", log).expect("bound")))
    .collect();
assert_eq!(rows, [(&b"127.0.0.1"[..], &b"200"[..]), (b"10.0.0.7", b"302"), (b"10.0.0.9", b"404")]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> web = trex.Library.load("web.trex")
>>> [(r["values"]["client"], r["values"]["status"]) for r in trex.Pattern(r"\{access}", lib=web).records(trex.read("access.log"))]
[('127.0.0.1', '200'), ('10.0.0.7', '302'), ('10.0.0.9', '404')]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $web = New-TrexLibrary -Path ./web.trex
PS> Get-Content ./access.log | ConvertFrom-TrexText '\{access}' -Library $web | Select-Object client, user, status

client    user  status
------    ----  ------
127.0.0.1 frank    200
10.0.0.7  -        302
10.0.0.9  ann      404
```
{{< /tab >}}
{{< /tabs >}}

## Syslog lines, from Grok

Grok's `SYSLOGBASE` reads a syslog line's timestamp, host, program and process id. The lexer
reads `Oct  8 18:46:03` as one timestamp, so the same header is a short `let`, and a table counts
lines by program:

```console
$ cat syslog.trex
let syslog = ^ \T:time \W:host \W:program ("[" \N:pid "]")? ":"
$ cat auth.log
Oct  8 18:46:03 web01 sshd[4121]: Failed password for root from 10.0.0.9 port 22 ssh2
Oct  8 18:46:09 web01 sshd[4121]: Failed password for root from 10.0.0.9 port 22 ssh2
Oct  8 18:47:30 web01 sudo: ann : TTY=pts/0 ; PWD=/home/ann ; USER=root ; COMMAND=/bin/ls
Oct  8 18:48:01 web02 CRON[880]: (root) CMD (run-parts /etc/cron.hourly)
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex top '\{syslog}' '${program}' --lib syslog.trex auth.log
sshd  2
CRON  1
sudo  1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut lib = trex::ShapeSet::new();
lib.declare_text(r#"let syslog = ^ \T:time \W:host \W:program ("[" \N:pid "]")? ":""#).expect("a declaration that parses");
let pat = trex::parser::parse_with_shapes(r"\{syslog}", &lib).expect("valid pattern");
let log = b"Oct  8 18:46:03 web01 sshd[4121]: Failed password for root from 10.0.0.9 port 22 ssh2\nOct  8 18:46:09 web01 sshd[4121]: Failed password for root from 10.0.0.9 port 22 ssh2\nOct  8 18:47:30 web01 sudo: ann : TTY=pts/0 ; PWD=/home/ann ; USER=root ; COMMAND=/bin/ls\nOct  8 18:48:01 web02 CRON[880]: (root) CMD (run-parts /etc/cron.hourly)\n";
let programs: Vec<&[u8]> = trex::captures_with_shapes(&pat, log, &lib, &trex::scan_with_shapes(&pat, log, &lib))
    .iter()
    .map(|m| m.group("program", log).expect("bound"))
    .collect();
assert_eq!(programs, [&b"sshd"[..], b"sshd", b"sudo", b"CRON"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r"\{syslog}", lib="syslog.trex").count_by("${program}", trex.read("auth.log"), order="count")
[('sshd', 2), ('CRON', 1), ('sudo', 1)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Group-TrexMatch '\{syslog}' -Key '${program}' -Path ./auth.log -Library (New-TrexLibrary -Path ./syslog.trex)

Key  Count
---  -----
sshd     2
CRON     1
sudo     1
```
{{< /tab >}}
{{< /tabs >}}

## Hashtags

The lexer reads `#rustlang` as the punctuation `#` and a word. A shape makes a hashtag one token,
so a table counts them and `#1` stays out:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex top '\{hashtag}' '${0}' --shape 'hashtag = `#\a\w{0,138}`' --text 'loving #rustlang and #regex, more #rustlang; not #1'
#rustlang  2
#regex     1
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let mut lib = trex::ShapeSet::new();
lib.declare_text("shape hashtag = `#\\a\\w{0,138}`").expect("a declaration that parses");
let pat = trex::parser::parse_with_shapes(r"\{hashtag}", &lib).expect("valid pattern");
let text = "loving #rustlang and #regex, more #rustlang; not #1";
let found: Vec<&str> = trex::scan_with_shapes(&pat, text.as_bytes(), &lib).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["#rustlang", "#regex", "#rustlang"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> social = trex.Library()
>>> social.shape("hashtag", r"#\a\w{0,138}")
>>> trex.Pattern(r"\{hashtag}", lib=social).count_by("${0}", "loving #rustlang and #regex, more #rustlang; not #1", order="count")
[('#rustlang', 2), ('#regex', 1)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $social = New-TrexLibrary
PS> Register-TrexAtom hashtag -Shape '#\a\w{0,138}' -Library $social
PS> Group-TrexMatch '\{hashtag}' -Key '${0}' -InputObject 'loving #rustlang and #regex, more #rustlang; not #1' -Library $social

Key       Count
---       -----
#rustlang     2
#regex        1
```
{{< /tab >}}
{{< /tabs >}}
