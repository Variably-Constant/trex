---
title: Pattern syntax
linkTitle: Pattern syntax
weight: 10
---

The complete alphabet that `scan`, `rewrite`, and the `~"lit"` guards share. None of it
backtracks: the single-pass engine takes the regular core and the set-reachability engine
takes the rest, and both explore positions as a set. Every example runs the same pattern on
each surface: `trex scan` on the command line, `trex::parse` and `trex::scan` in Rust,
`trex.Pattern` in Python and `Select-TrexMatch` in PowerShell.

## Token atoms

Each atom matches exactly one token of a kind. Every kind has a full name, and both columns
are live syntax: `\{ip}` matches exactly what `\I` matches. Kinds with no one-letter escape are
matched by name.

| Atom | Name | Matches |
|---|---|---|
| `\N` | `\{number}` | A number: digits and a fraction (`12.5`), an exponent (`6.02e23`), `_` before each further group of three (`1_000_000`), `0x`, `0b` or `0o` and digits of that radix (`0x3e8`, `0xFFFF_FFFF`), or a hexadecimal floating literal (`0x1.8p-1`). With a letter, digit or underscore right after one, only the plain digits are the number (`1e3a` is `1` and `e3a`), and a comma separates (`1,000` is three tokens). |
| `\W` | `\{word}` | A word or identifier. |
| `\Q` | `\{quoted}` | A quoted string: closed on its own line, or carried past it by a backslash. A quote its line does not close is punctuation. |
| `\I` | `\{ip}` | An IPv4 or IPv6 address. |
| `\U` | `\{url}` | A URL. |
| `\E` | `\{email}` | An email address. |
| `\T` | `\{timestamp}` | A timestamp or date. |
| `\P` | `\{punct}` | Punctuation. |
| `\S` | `\{whitespace}` | Whitespace (between atoms; see the note below). |
| `\V` | `\{version}` | A semantic version. |
|  | `\{uuid}` | A UUID. |
|  | `\{mac}` | A MAC address. |
| `\H` | `\{hexcolor}` | A hex color (`#rgb` or `#rrggbb`). |
| `\C` | `\{cidr}` | A CIDR block. |
| `\%` | `\{percent}` | A percentage. |
| `\Z` | `\{bytesize}` | A byte size (`10MB`, `1.5GiB`). |
| `\$` | `\{money}` | An amount of money (`$1,234.56`). |
| `\D` | `\{hash}` | A hash digest (`md5`, `sha1` or `sha256`). |
| `\R` | `\{duration}` | A duration (`1500ms`, `3h20m`). |
| `\L` | `\{path}` | A filesystem path. |
|  | `\{jwt}` | A JSON Web Token: three base64url segments, `eyJ`-anchored. |
|  | `\{creditcard}` | A payment card: 13-19 digits with a card network's prefix and length, contiguous or grouped `4-4-4-4`, `4-6-5`, `4-6-4` or `4-4-4-4-3`, Luhn-valid. |
|  | `\{base64}` | A base64 or base64url blob: a length that is a multiple of 4, at least 16, with a diverse charset. |
|  | `\{hex}` | A hex run longer than 32 digits at a length no digest has (a key, a dump, a digest of another size), with at least one hex letter. Runs of 32, 40 and 64 digits are `\{hash}`. |
|  | `\{geo}` | `lat,long` in decimal degrees, in range (`-90..90`, `-180..180`), a lone pair at four or more decimal places. |
|  | `\{phone}` | `+` then an ITU-T E.164 country code, 7-15 digits in all, or `NPA-NXX-XXXX` hyphenated for North America. |
|  | `\{quantity}` | A physical quantity: a number, signed where nothing alphanumeric precedes the sign, then a unit symbol attached (`5kg`, `-40°C`) or one space apart (`3.2 GHz`, `40 %`, `5 m/s`). See [quantities](#quantities). |
|  | `\{qty}` | The class of every kind a quantity predicate reads: `\{quantity}`, `\Z`, `\R`, `\%`, and the unit kinds the library reads from the context (`\{kelvin}`, `\{inch}`, `\{meter}` and the rest). |
|  | `\{sample}` | One PCM sample of a stream read through the `samples` cut, of any form: 8, 16, 24 or 32-bit integers of either sign and byte order, 32 or 64-bit floats. See [samples](#samples). |
|  | `\{pixel}` | One pixel of an image read through the `pixels` cut, of any form: one to four channels of one to thirty-two bits. See [pixels](#pixels). |
|  | `\{atom}` | One atom of bit-packed bytes read through the `bits` cut, a value of one to sixty-four bits. See [bits](#bits). |
|  | `\{instruction}` | One machine instruction of code read through the `instructions` cut, of any class. `\{call}`, `\{ret}`, `\{jump}`, `\{branch}`, `\{mov}`, `\{stack}`, `\{arith}`, `\{logic}`, `\{compare}`, `\{string_op}`, `\{syscall}`, `\{system}`, `\{nop}`, `\{vector}` and `\{invalid}` name one class. See [instructions](#instructions). |
|  | `\{null}` `\{integer}` `\{real}` `\{text}` `\{blob}` `\{rowid}` | One cell of a database row read through the `rows` cut, by its storage class, a text cell's head carrying the whole text with the text's own tokens after it, and the rowid that opens a row. See [databases](#databases). |
|  | `\{event}` | One event of a MIDI file read through the `events` cut, of any class. `\{note_on}`, `\{note_off}`, `\{aftertouch}`, `\{controller}`, `\{program}`, `\{pressure}`, `\{bend}`, `\{sysex}`, `\{system_message}`, `\{sequence}`, `\{text_event}`, `\{copyright}`, `\{track_name}`, `\{instrument}`, `\{lyric}`, `\{marker}`, `\{cue}`, `\{program_name}`, `\{device_name}`, `\{channel_prefix}`, `\{port}`, `\{end_of_track}`, `\{tempo}`, `\{smpte_offset}`, `\{time_signature}`, `\{key_signature}`, `\{sequencer}`, `\{meta}` and `\{invalid}` name one class, a text-bearing event's head carrying the whole text with the text's own tokens after it. See [music](#music). |
|  | `\{cell}` `\{row}` `\{page}` `\{wave}` `\{function}` `\{measure}` `\{note}` | A unit atom: a whole supertoken of that role as one step, every token of it consumed, with a body on its fold and its value, such as `\{cell}{column=email,text:*@corp*}`, `\{row}{rowid>100}`, `\{function}{calls>=2}` and `\{note}{pitch>=60,seconds>1s}`. Every role but `patch` and the text roles takes one, and `\{call}` is the instruction, the text role being `@super:call`. See [unit atoms](#unit-atoms). |
|  | `\{name}` | A name declared in a [pattern file](../pattern-files/), or an entry of the shipped library. |
| `\B` |  | A balanced bracket group. |
| `.` |  | Any one token. |
| `"lit"` |  | A literal token equal to `lit`. |
| `"lit"~k` |  | A token within `k` edits of `lit`: `k` characters inserted, deleted or substituted, one edit each. `k` is always written. |
| `` `re` `` |  | A byte-pattern matched whole against one token. |

The five guarded kinds each carry a check (the Luhn checksum, the coordinate ranges, the `eyJ`
prefix) so they do not fire on ordinary words or numbers; a custom format composes from atoms,
byte classes, and quantifiers instead (`"+" \d+ "-" \d+` for a specific phone shape), or is
declared as a shape. Some names take a shorthand alias: `\{card}`, `\{b64}`, `\{coord}`,
`\{tel}`, and `\{hashdigest}` for hash. Whitespace atoms cannot start a pattern - matches anchor
at significant tokens - so `\S` matches the whitespace between atoms (`\W \S \W`).

Punctuation that closes the text around a token stays out of it. The dot ending a sentence is a
token of its own after an email, an address, a CIDR block, a time, a path or a version, so
`write to bob@x.com.` holds the email `bob@x.com`. A URL leaves out a run of `.` `,` `;` `:` `!`
`?` at its end and any closing bracket it did not open: `(https://a.com/x).` holds
`https://a.com/x`, and `https://a.com/x_(y)` keeps its bracket. The same marks inside a URL stay
in it, as in `https://a.com/a,b`.

### A text taken literally

Escaping a text writes the pattern that matches it exactly, each of its tokens a quoted literal.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex escape 'x.y (a+b)*'
"x" "." "y" "(" "a" "+" "b" ")" "*"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let pattern = trex::escape("x.y");
assert_eq!(pattern, r#""x" "." "y""#);
let p = trex::parse(&pattern).expect("an escaped text parses");
assert!(trex::is_match(&p, b"say x.y now"));
assert!(!trex::is_match(&p, b"say xay now"));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> trex.escape("x.y")
'"x" "." "y"'
>>> trex.Pattern(trex.escape("x.y")).is_match("say xay now")
False
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> ConvertTo-TrexLiteral 'x.y'
"x" "." "y"
```
{{< /tab >}}
{{< /tabs >}}

### Byte classes

A lowercase escape matches a whole token whose every byte is in its class:

| Class | What every byte of the token is |
|---|---|
| `\d` | A digit. |
| `\w` | A word byte (alphanumeric or `_`). |
| `\s` | Whitespace (between atoms, like `\S`). |
| `\h` | A hex digit. |
| `\a` | A letter. |
| `\u` | An uppercase letter. |
| `\l` | A lowercase letter. |

An uppercase escape matches a token by its kind, and a lowercase escape matches a token by its
bytes. Inside a byte-pattern the same lowercase escapes match one byte; see
[Byte-patterns](#byte-patterns).

### Byte-patterns

A byte-pattern, written between backticks as `` `re` ``, matches the characters of one whole
token: `` `[a-z]+\d+` `` matches `abc12` and not `abc`. In it, a character written as itself is
one atom, so `` `é+` `` repeats `é`; `.`, a class `[...]` and `\p{L}` each match one character,
and a class range is over code points, so `[a-z]` and a range of Greek letters are the same
construct. `\d`, `\w`, `\s`, `\a`, `\l`, `\u` and `\h` each match one ASCII byte. `\p{...}` takes
the Unicode categories `L`, `N`, `Alnum`, `Lu`, `Ll`, `White_Space` and `C`, and their long names
such as `Letter` and `Uppercase`; an unknown name is a parse error.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '`\p{L}+`' --text 'héllo wörld 123'
[0..6] "héllo"
[7..13] "wörld"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r"`\p{L}+`", "héllo wörld 123"), ["héllo", "wörld"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"`\p{L}+`").scan("héllo wörld 123")]
['héllo', 'wörld']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '`\p{L}+`' -InputObject 'héllo wörld 123' -Raw
héllo
wörld
```
{{< /tab >}}
{{< /tabs >}}

Words are unicode at the token grain too. A multi-byte letter joins its word and a CJK run
lexes as one token, so `\W` matches `中文分词` whole.

| Escape | Matches | In a class |
|---|---|---|
| `\d` | A digit, `0-9`. | Yes |
| `\w` | A letter, a digit or `_`. | Yes |
| `\s` | A space, tab, line feed, form feed or carriage return. | Yes |
| `\a` | A letter, `A-Z` or `a-z`. | Yes |
| `\l` | A lowercase letter, `a-z`. | Yes |
| `\u` | An uppercase letter, `A-Z`. | Yes |
| `\h` | A hex digit, `0-9`, `A-F` or `a-f`. | Yes |
| `\D` `\W` `\S` | A byte that `\d`, `\w` or `\s` does not match. | No |
| `\p{...}` `\P{...}` | A character in, or not in, a Unicode category. | No |
| `\n` `\t` `\r` `\f` `\v` | A line feed, a tab, a carriage return, a form feed, a vertical tab. | Yes |
| `\xHH` | The one byte `HH`, such as `\xE9`. | Yes, `\x80` to `\xFF` as bytes |
| `\x{...}` | The character of that code point, such as `\x{E9}`, which is `é`. | Yes |
| `\b` `\B` | A word boundary, and where there is none. | No |

`\a` is a letter here, not the bell character, as other regex dialects read it. `\xE9` is the
single byte E9 and `\x{E9}` the character `é`, whose bytes are C3 A9, so `` `[\x80-\xFF]+` ``
matches a run of bytes past ASCII, the two bytes of `é` among them. A negated class still reads
a character, so `` `[^\x80-\xFF]` `` matches `é`. `\b` holds between a word character and one
that is not, a word character being a letter or a digit of any script, or `_`, and it reads the
token alone: the token's first and last byte are its text's edges, so `` `\bfoo\b` `` matches the
token `foo`.

`(?i)` makes a letter of any script match its every form under Unicode simple case folding, so
`` `(?i)café` `` matches `CAFÉ` and `` `(?i)is` `` matches `iſ`, written with a long s. `(?ia)`
narrows the fold to the ASCII letters, `A` to `Z` with `a` to `z`, so `` `(?ia)is` `` matches
`IS` and not `iſ`; `(?-a)` widens it again, and `a` is refused where `i` is not in force.
`(?x)` ignores whitespace outside a class and reads `#` to the line's end as a comment, keeping
whitespace inside a class. `(?U)` makes a quantifier prefer the shortest match unless a `?`
follows it. A flag holds for the rest of its group, `(?i:...)` sets it for the group it opens,
and `(?-i)` turns it off. `(...)` and `(?:...)` both group. A token has no lines, so `(?m)` and
`(?s)` are refused.

A backslash before punctuation is that punctuation, inside a class or out: `\.` is a dot and
`[\]]` is a closing bracket. A class also takes the POSIX names `[:alnum:]`, `[:alpha:]`,
`[:blank:]`, `[:cntrl:]`, `[:digit:]`, `[:graph:]`, `[:lower:]`, `[:print:]`, `[:punct:]`,
`[:space:]`, `[:upper:]`, `[:word:]` and `[:xdigit:]`, each matching the ASCII characters its
name describes. So `` `[[:alnum:]_]+` `` matches letters, digits and underscores, and
`` `npm_[\a\d]{36}` `` matches `npm_` and 36 letters or digits.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '`[\u\d]{2,}`' --text 'codes AB12, Q7, x9 and IDs'
[6..10] "AB12"
[12..14] "Q7"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r"`[\u\d]{2,}`", "codes AB12, Q7, x9 and IDs"), ["AB12", "Q7"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"`[\u\d]{2,}`").scan("codes AB12, Q7, x9 and IDs")]
['AB12', 'Q7']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '`[\u\d]{2,}`' -InputObject 'codes AB12, Q7, x9 and IDs' -Raw
AB12
Q7
```
{{< /tab >}}
{{< /tabs >}}

`[A-z]` is the range from `A` to `z`, so it also holds the six characters between the
uppercase and the lowercase letters: `[`, `\`, `]`, `^`, `_` and the backtick. For letters
alone, write `[A-Za-z]`, `\a` or `[[:alpha:]]`.

Outside a class an escape takes a quantifier like any atom: `\u{2}` is two uppercase letters,
as `\d{2}` is two digits. Rust's regex and JavaScript with the `u` flag read `\u{2014}` as the
em dash, U+2014, but here it is 2014 uppercase letters, so write the character itself or
`\x{2014}`.

A `?` after a quantifier, as in `+?` or `{2,4}?`, prefers the shortest match. A byte-pattern
matches the whole token, so it matches the same tokens as the quantifier alone; write `\?` for
a question mark.

These are parse errors, each with a message:

- `^`, `$`, `\A` and `\z` outside a class, since a byte-pattern between backticks matches the
  whole token. Write `\^` or `\$` for the character, or the token pattern's own `^` and `$` for
  a line's start and end, or use a [raw search](#a-raw-search), which reads them.
- A quantifier with nothing before it, such as `*ab` or `a**`, and a `+` after a quantifier,
  such as `a++`. Write `\*`, `\+` or `\?` for the character. A raw search reads `a++` as a
  possessive quantifier.
- A backslash before a digit, such as `\1` or `\0`. Between backticks there are no
  back-references, and `=name` compares whole tokens. A raw search reads `\1` to `\99`.
- A backslash before a letter the table does not list, such as `\e` or `\Z`.
- `\x` with no byte or code point after it, such as `\xg` or `\x{}`.
- `\u` followed by four hex digits, which is a Unicode escape in a regex. Write the character
  itself, `\x{0041}`, or `(\u)0041` for an uppercase letter followed by hex digits.
- `\u{` inside a class, as in `[\u{2018}\u{2019}]`. Write the characters themselves or
  `\x{2018}`, or `\u\{` for an uppercase letter and a brace.
- Lookaround and the other group extensions, such as `(?=a)` and `(?#note)`, an unknown flag,
  and `(?m)` or `(?s)`. A raw search takes lookaround, `(?>...)`, `(?m)` and `(?s)`.
- An unknown POSIX name, such as `[:alphanum:]`.
- An escape or a POSIX name at either end of a range, such as `[\w-.]`. Write the hyphen last,
  `[\w.-]`, or as `\-`. So is a range from a character to a byte past ASCII, such as `[a-\xFF]`.
- Groups nested deeper than the pattern parser's limit, 250 in a release build, the groups
  around the backticks counting with the byte-pattern's, since deeper nesting would overflow
  the stack.

Every construct on this page runs in one file,
[examples/patterns.rs](https://github.com/Variably-Constant/trex/blob/main/examples/patterns.rs),
where each demo asserts its match count against the real engine.

### Part of a token

A named group between backticks, `(?<name>...)`, `(?P<name>...)` or `(...):name`, binds the part
of the token it took as a register. It counts among the pattern's bindings in written order, so
`${1}` goes on meaning the first binding, and a plain group only groups. Where several readings
take the whole token, the one the pattern prefers binds.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '`(?<word>[a-z]+)(?<num>\d+)`' --text 'abc123'
[0..6] "abc123"  captures: num="123", word="abc"
$ trex rewrite '`(?<word>[a-z]+)(?<num>\d+)`' '${2}-${1}' --text 'abc123 x9'
123-abc 9-x
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let p = trex::parse(r"`(?<word>[a-z]+)(?<num>\d+)`").expect("valid pattern");
let t = trex::Template::parse("${2}-${1}", &p.capture_names()).expect("valid template");
assert_eq!(trex::rewrite(&p, &t, b"abc123 x9"), b"123-abc 9-x");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> trex.Pattern(r"`(?<word>[a-z]+)(?<num>\d+)`").find("abc123").captures
{'num': '123', 'word': 'abc'}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> 'abc123 x9' | Edit-TrexText '`(?<word>[a-z]+)(?<num>\d+)`' '${2}-${1}'
123-abc 9-x
```
{{< /tab >}}
{{< /tabs >}}

A `:name` after the closing backtick binds the whole token and nests the group's register under
it, as `whole.num`. A token class binds nothing and a shape names a kind of token, so neither
takes a named group. Write `\:` for a colon.

### A raw search

A raw search reads a byte-pattern as a regular expression over the input's bytes. A match can
start and end at any byte, inside a token or across several, and no token kind is read. The
CLI's `scan`, `rewrite`, `redact`, `count-by`, `top` and `uniq` take one with `--bytes`, and
`trex grep -P` is one; Rust reads one with `trex::parse_bytes`, Python with `bytes=True` and
PowerShell with `-Bytes`.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --bytes '(?<=\$)\d+' --text 'cost $42, then 7'
[6..8] "42"
$ trex scan --bytes '\b(\w+) \1\b' --text 'the the cat sat sat on'
[0..7] "the the"  captures: 1="the"
[12..19] "sat sat"  captures: 1="sat"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse_bytes(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r"(?<=\$)\d+", "cost $42, then 7"), ["42"]);
assert_eq!(found(r"\b(\w+) \1\b", "the the cat sat sat on"), ["the the", "sat sat"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"(?<=\$)\d+", bytes=True).scan("cost $42, then 7")]
['42']
>>> m = trex.Pattern(r"\b(\w+) \1\b", bytes=True).find("the the cat sat sat on")
>>> m.text, m.captures
('the the', {'1': 'the'})
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '(?<=\$)\d+' -InputObject 'cost $42, then 7' -Bytes -Raw
42
PS> Select-TrexMatch '\b(\w+) \1\b' -InputObject 'the the cat sat sat on' -Bytes -Raw
the the
sat sat
```
{{< /tab >}}
{{< /tabs >}}

The language is the byte-pattern language above, and a raw search also takes what a token
refuses:

- `^` and `$` match at a line's start and end, and `\A` and `\z` at the input's. `(?m)` and
  `(?s)` are on by default, so `(?-m)` keeps `^` and `$` to the input's ends and `(?-s)` keeps
  `.` off a line feed.
- `(...)` captures, numbered from 1 by its opening parenthesis, and `(?<name>...)`,
  `(?P<name>...)` or a group followed by `:name` captures by name as well. `(?:...)` groups
  without capturing. A template reads them as `${1}` and `${name}`.
- `(?=...)` and `(?!...)` look ahead, and `(?<=...)` and `(?<!...)` look behind. A lookbehind's
  longest match must be bounded, so `(?<=a{1,8})` is read and `(?<=a+)` is refused.
- `\1` to `\99`, `\g1`, `\g{N}`, `\g{-N}`, `\g{name}`, `(?P=name)`, `\k<name>`, `\k{name}` and
  `\k'name'` match the bytes a group last took. A reference to a group that has taken nothing
  fails.
- `(?>...)` keeps the reading it prefers, and a `+` after a quantifier makes it possessive, the
  same thing around the quantifier, so `\d++5` finds nothing in `12345`.
- `.`, a negated class, `\D`, `\W` and `\S` match one character, or one byte where no
  character starts, so a raw search reads a binary file as well as text.

A raw search reports leftmost-first matches, as Perl, Python's `re` and Rust's `regex` do, and
never backtracks, lookaround, references and atomic groups included. Where a match could also
end later, `--longest-end`, Python's `longest_end=True`, PowerShell's `-LongestEnd` and Rust's
`trex::longest_end` give where its longest reading ends: `a|ab` over `ab` matches `a`, whose
longest reading ends at 2. A raw search reads a file as its own bytes, a byte order mark among
them, at the file's offsets; `--decode`, `decode=True` or `-Decode` reads it decoded, as a token
pattern's scan does.

### A raw span

`\{bytes:PATTERN}` runs a raw search inside a token pattern. The span starts at a token's first
byte and ends at a token's last, over any number of tokens and the whitespace between, and the
atoms around it see whole tokens. The pattern is a raw search's language whole, anchors, flags,
lookaround and references among it, and its assertions read the input around the span.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\I \{bytes:\s+-\s+} \T' --text '10.0.0.1  -  2026-11-04T10:00:00Z up'
[0..33] "10.0.0.1  -  2026-11-04T10:00:00Z"
$ trex scan '\{bytes:.*} "x"' --text 'x y x z'
[0..5] "x y x"
$ trex scan '"a" \{bytes:,?} "b"' --text 'a,b a b'
[0..3] "a,b"
[4..7] "a b"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r#"\{bytes:.*} "x""#, "x y x z"), ["x y x"]);
assert_eq!(found(r#""a" \{bytes:,?} "b""#, "a,b a b"), ["a,b", "a b"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r'"a" \{bytes:,?} "b"').scan("a,b a b")]
['a,b', 'a b']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"a" \{bytes:,?} "b"' -InputObject 'a,b a b' -Raw
a,b
a b
```
{{< /tab >}}
{{< /tabs >}}

- Every token edge the pattern's readings reach is offered, in the order the pattern prefers them,
  and what follows picks among them as it picks among an alternation's branches, so
  `\{bytes:.*} "x"` finds the last `x`. `(?>...)` around the atom keeps the first alone.
- An empty reading takes no token, so `,?` stays optional. A pattern that takes nothing is not a
  match.
- The span starts on the whitespace at its position where it can, and otherwise on the next
  significant token. A pattern that can open with the atom can open on a whitespace token through
  it, as `\{bytes:\s+-}` does, which no other match does.
- A named group binds as it does between backticks, and a plain group only groups, though `\1`
  reads it.
- A `}` in the pattern closes a `{` opened in it or is written `\}`.
- Inside a bracket group the span keeps to the group's interior.
- A followed file reports a match once no later byte can change it. A span that keeps to a line, as
  `\{bytes:(?-s).*}` does, settles when the next line starts, and a lazy one, as in
  `"a" \{bytes:.*?} "z"`, at its first end. One that can still run on, as `\{bytes:.*}` can, waits
  to report its match and those after it until the input ends. A pattern that also contains a
  token assertion refuses to follow.

### A byte leaf

`(?bytes:PATTERN)` runs a raw search inside a token pattern from any byte to any byte, inside a
token as well as at its edges. Where the leaf's edge is inside a token, the token is cut there, and
the atom beside the leaf takes the part on its side. The part keeps the token's kind, and a
literal, a byte-pattern between backticks or a value reads the part's own bytes. A part of the
version `10.0.1` is part of a version and never a number, so `\N (?bytes:\.) \N` finds nothing in
it.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '(?bytes:ed\b)' --text 'walked jumped ed'
[4..6] "ed"
[11..13] "ed"
[14..16] "ed"
$ trex scan '\W (?bytes:ed\b)' --text 'walked jumped ed'
[0..6] "walked"
[7..16] "jumped ed"
$ trex scan '\W (?bytes:_) \W' --text 'foo_bar x'
[0..7] "foo_bar"
$ trex scan '\N (?bytes:\.) \N' --text 'v 10.0.1 and 3 . 4'
[13..18] "3 . 4"
$ trex scan '\W:stem (?bytes:ed\b)' --text 'walked'
[0..6] "walked"  captures: stem="walk"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r"\W (?bytes:ed\b)", "walked jumped ed"), ["walked", "jumped ed"]);
assert_eq!(found(r"\W (?bytes:_) \W", "foo_bar x"), ["foo_bar"]);
assert_eq!(found(r"\N (?bytes:\.) \N", "v 10.0.1 and 3 . 4"), ["3 . 4"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r'\W (?bytes:_) \W').scan("foo_bar x")]
['foo_bar']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W (?bytes:_) \W' -InputObject 'foo_bar x' -Raw
foo_bar
```
{{< /tab >}}
{{< /tabs >}}

- A token is cut only at a leaf's edge: a token atom never takes part of a token on its own, so
  `\W \W` finds nothing in `walked`.
- A match begins inside a token only with a leaf.
- `\{bytes:...}` keeps its span to token edges, and a leaf written with `\b`, as
  `(?bytes:\bed\b)`, keeps to word edges: `\W (?bytes:\bed\b)` finds `jumped ed` and not
  `walked`.
- Between two items at a token edge the whitespace token is skipped, as between any two items, so
  `(?bytes:ab)(?bytes:c)` matches `ab c` as well as `abc`. A leaf that ends inside a token is
  followed at that byte.
- The readings are offered in the order the pattern prefers them, and what follows picks among them
  as it does for `\{bytes:...}`.
- A pattern that is one leaf, where every reading takes a byte, finds what the raw search of its
  pattern finds.
- The leaf ends at the first `)` before which its pattern parses: a `)` that closes a group the
  pattern opened, or is in a class, is the pattern's own, and `\)` is a literal `)`.
- A followed file and a stream report a match of a pattern with a leaf once no later byte can
  change it, as they do for `\{bytes:...}`, a match that begins or ends inside a token as well.

## Sequence, choice, and repetition

| Form | Meaning |
|---|---|
| `A B` | A sequence (whitespace between atoms is insignificant). |
| `A \| B` | Leftmost-first choice: the first branch that can match wins. |
| `A \|\| B` | Leftmost-longest choice: no preference, the longest overall match wins. |
| `A \|> B` | Committed choice: the first branch that matches wins outright and is never reconsidered. |
| `A*` `A+` `A?` | Zero-or-more, one-or-more, optional (greedy). |
| `A{m}` `A{m,n}` | Counted repetition. |
| `A*?` `A+?` `A??` `A{m,n}?` | The lazy forms, which prefer the shortest match. |
| `A*+` `A++` `A?+` | The possessive forms: the greedy match with its other lengths discarded. |
| `(?>A)` | An atomic group: `A`'s preferred match, which is never given up. |
| `(A)` | A logical group. It binds nothing. |

The three choices are different answers. For `("a" | "a" "b") "c"` over `a b c`, `|` and `||`
both match the whole span while `|>` matches nothing, because it takes the short branch and
never reconsiders when `"c"` fails:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '("a" | "a" "b") "c"' --text 'a b c'
[0..5] "a b c"

$ trex scan '("a" |> "a" "b") "c"' --text 'a b c'
no match
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r#"("a" | "a" "b") "c""#, "a b c"), ["a b c"]);
assert_eq!(found(r#"("a" |> "a" "b") "c""#, "a b c"), [] as [&str; 0]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern('("a" | "a" "b") "c"').scan("a b c")]
['a b c']
>>> [m.text for m in trex.Pattern('("a" |> "a" "b") "c"').scan("a b c")]
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '("a" | "a" "b") "c"' -InputObject 'a b c' -Raw
a b c

PS> Select-TrexMatch '("a" |> "a" "b") "c"' -InputObject 'a b c' -Raw
```
{{< /tab >}}
{{< /tabs >}}

For `\W | \W \W` over `a b`, `|` matches `a` then `b` while `||` matches `a b`:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W | \W \W' --text 'a b'
[0..1] "a"
[2..3] "b"

$ trex scan '\W || \W \W' --text 'a b'
[0..3] "a b"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r"\W | \W \W", "a b"), ["a", "b"]);
assert_eq!(found(r"\W || \W \W", "a b"), ["a b"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"\W | \W \W").scan("a b")]
['a', 'b']
>>> [m.text for m in trex.Pattern(r"\W || \W \W").scan("a b")]
['a b']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W | \W \W' -InputObject 'a b' -Raw
a
b

PS> Select-TrexMatch '\W || \W \W' -InputObject 'a b' -Raw
a b
```
{{< /tab >}}
{{< /tabs >}}

An atomic group keeps only the length its body prefers, so `(?>\N+) \N` finds nothing where
`\N+ \N` gives a number back:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\N+ \N' --text '1 2 3'
[0..5] "1 2 3"

$ trex scan '(?>\N+) \N' --text '1 2 3'
no match
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r"\N+ \N", "1 2 3"), ["1 2 3"]);
assert_eq!(found(r"(?>\N+) \N", "1 2 3"), [] as [&str; 0]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"\N+ \N").scan("1 2 3")]
['1 2 3']
>>> [m.text for m in trex.Pattern(r"(?>\N+) \N").scan("1 2 3")]
[]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\N+ \N' -InputObject '1 2 3' -Raw
1 2 3

PS> Select-TrexMatch '(?>\N+) \N' -InputObject '1 2 3' -Raw
```
{{< /tab >}}
{{< /tabs >}}

## Token classes

A class is a set expression over single-token atoms, so it composes with every atom the
language has. `[A B]` unions, `[^A B]` complements, `[A && B]` intersects and `[A -- B]`
subtracts; a literal hyphen or ampersand must be quoted (`["-"]`). Union applies first, then
the operators from left to right: `[A B && C]` matches a token that is A or B and is also C, and
`[A && B && C]` matches a token that is all three.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '[\N \W]+' --text 'a 1 , b'
[0..3] "a 1"
[6..7] "b"

$ trex scan '[\W && \h]' --text 'deadbeef xyz cafe'
[0..8] "deadbeef"
[13..17] "cafe"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r"[\N \W]+", "a 1 , b"), ["a 1", "b"]);
assert_eq!(found(r"[\W && \h]", "deadbeef xyz cafe"), ["deadbeef", "cafe"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"[\N \W]+").scan("a 1 , b")]
['a 1', 'b']
>>> [m.text for m in trex.Pattern(r"[\W && \h]").scan("deadbeef xyz cafe")]
['deadbeef', 'cafe']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '[\N \W]+' -InputObject 'a 1 , b' -Raw
a 1
b

PS> Select-TrexMatch '[\W && \h]' -InputObject 'deadbeef xyz cafe' -Raw
deadbeef
cafe
```
{{< /tab >}}
{{< /tabs >}}

## Typed value predicates

A kind atom takes a `{...}` body that compares the token's value in the kind's own units. The
lexer has already recognized the token's shape, so the predicate reads that shape's value and
compares there: an address as an address, a version as a version, a size as a count of bytes.

| Form | Meaning |
|---|---|
| `\N{>500}` `\N{500..599}` `\N{>=1.5,<2}` `\N{!=200}` | The number's value: `> >= < <= = !=`, an inclusive range `a..b`, clauses joined by `,`. |
| `\I{in:10.0.0.0/8}` `\I{v4}` `\I{v6}` `\I{10.0.0.1..10.0.0.9}` | An address inside a block, of a family, or in a range. |
| `\C{contains:10.1.2.3}` `\C{in:10.0.0.0/8}` `\C{prefix>=24}` | A block that contains an address, a block inside a block, or a block by its prefix length. |
| `\T{age<24h}` `\T{>2026-09-01}` `\T{2026-09-01..2026-09-15}` `\T{<now}` `\T{hour>=22}` | An instant against the clock, an instant, or a range, with `year` `month` `day` `hour` `minute` `second` as fields. |
| `\V{>=2.0,<3}` `\V{major=1,minor>=4}` `\V{pre:rc*}` | Semver precedence, the numeric parts, and the pre-release identifiers. |
| `\Z{>1GiB}` `\R{>500ms}` `\${>1000}` `\%{>50}` | A byte count with the unit normalized (`KB` is 1000, `KiB` 1024), a duration (a value needs a unit), an amount, a percentage. |
| `\{qty}{>5kg}` `\{qty}{=435cm}` `\{qty}{<0°C}` `\{qty}{5kg..6kg}` `\{qty}{unit:kg}` `\{qty}{family:mass}` `\{qty}{in:@limits.txt}` | A quantity's value in its family's base unit, whatever unit it was written in (`12 lb` is more than `5kg`, `0.1 kg` equals `100g`); the symbol as written; the family; a set of quantities. |
| `\U{host:*.internal}` `\U{scheme:https}` `\U{port>1024}` `\U{path:/api/*}` `\U{query:*token=*}` | A URL's fields. A port a URL leaves out is its scheme's. |
| `\E{domain:example.com}` `\E{user:admin*}` | An email's fields. |
| `\L{ext:log}` `\L{name:app.*}` `\L{dir:/var/*}` | A path's fields. |
| `\{creditcard}{issuer:visa}` `\{card}{last4:1111}` `\{card}{len=16}` | A card's issuer, last four digits and digit count. |
| `\{phone}{cc=44}` `\{uuid}{version=4}` `\{mac}{oui:00:1a:2b}` `\D{algo:sha256}` `\{geo}{lat>0,long<0}` | A phone's country code, a UUID's version, a MAC's first three octets, a digest's algorithm, a coordinate's parts. |
| `\W{len>8}` `\Q{len<=2}` | A word's or a string's length in characters. |
| `\{sample}{>1000}` `\{sample}{<-2000}` `\{sample}{abs>-6dB}` `\{sample}{abs>0.5fs}` `\{sample}{ch=1}` `\{sample}{t>1.5s}` `\{sample}{t>=66150f}` | A sample's value as its bytes write it, signed; `abs` its amplitude's magnitude; a level in decibels against full scale with `dB` or as a fraction of it with `fs`; `ch` its channel in the frame, counted from zero; `t` its time, in seconds, milliseconds or frames from the stream's start. See [samples](#samples). |
| `\{pixel}{=#ff0000}` `\{pixel}{!=#000000}` `\{pixel}{=3}` `\{pixel}{r>200,g<10}` `\{pixel}{a<255}` `\{pixel}{lum>128}` `\{pixel}{x=0,y>10}` `\{pixel}{range<16}` `\{pixel}{grad>64,dir=0}` `\{pixel}{flat=8}` | A pixel's color as hex, `=` or `!=`, at the pixel's stored depth; its one stored value, a gray level or a palette index, as a number; its channels `r`, `g`, `b`, `a` and its luma `lum`; its column `x` and row `y` from zero; and the 3x3 superpixel around it: `mean`, `min`, `max`, `range`, `grad`, `dir` and `flat`. See [pixels](#pixels). |
| `\{atom}{>4000}` `\{atom}{=410}` `\{atom}{!=0}` `\{atom}{x=0}` `\{atom}{y>2}` | An atom's stored value, signed where the `bits` body says `signed`, and its place in its row `x` and its row `y`, from zero. See [bits](#bits). |
| `\{instruction}{mnemonic=call}` `\{instruction}{opcode=0xE8}` `\{instruction}{imm=0x20}` `\{instruction}{imm<0}` `\{instruction}{disp>=0x1000}` `\{instruction}{target=0x401000}` `\{instruction}{len>5}` `\{instruction}{size=64}` `\{instruction}{rex=1}` | An instruction's mnemonic, `=` or `!=`; its opcode, immediate, displacement and branch target as numbers, decimal or hex after `0x`, signed; its length in bytes; its operand size in bits; and its `lock`, `rep`, `rex`, `vex` and `evex` prefixes as 1 or 0. See [instructions](#instructions). |
| `\{jwt}{alg:none}` `\{jwt}{exp<now}` `\{base64}{bits>7}` | What a token encodes rather than how it is written. See [decoded content](#decoded-content). |
| `\T{>+1h:t}` `\T{<+500ms:t}` `\T{<-30m:t}` | This instant against the one in the register: a signed duration compared with the difference between them, so `>+` is a gap, `<+` a burst and `<-` a stamp earlier than the bound one. |

A clause is `[field] op value`: the ordering operators on an ordered value, `field:value` on a
text field with `*` and `?` as globs, `a..b` an inclusive range, and `in:` / `contains:` for
containment. A kind with one value (a number, an address, an instant, a version, a size, a
duration, an amount) reads it when no field is named; a kind with several (a URL, an email, a
path, a card) names one every time, and naming a field the kind lacks is a parse error that
lists the fields it has. Host, domain, scheme, issuer and algorithm compare with ASCII case
folded; paths, queries, users and identifiers do not. A value never holds a comma, since commas
separate the clauses.

That same read is what a report prints. A register binding a single typed kind carries a
`value` beside its text in `--json`, and is read through `Matched::value` in Rust, `Match.value`
in Python and a group's `Value` in PowerShell, all from one parse, so a value in a report cannot
disagree with the clause that selected the match. Each kind reports its base unit: a byte size
in bytes on `KB` of 1000 and `KiB` of 1024, a duration in nanoseconds on `d` of 24h, `w` of 7d
and `y` of 365d, a timestamp as its epoch second, an address as the integer by which it orders, a
version as the parts and pre-release identifiers that decide semver order, with build metadata
absent, money and a percentage as exact decimals. A register binding a run, a repetition or an
alternation of two or more has no one kind and reports no value.

`\T{>+1h:t}` is the one form here that does not read the clock. It compares this instant with
the one in the register - the last instant bound to it - so a gap between records, a burst and a
clock running backward are the same construct with different operators. A `<` form admits a
stamp earlier than the bound one as well as one close after it, so a burst that must run
forward names the direction too: `\T:t \W (@order:asc \T{<+1m:t})`.

The clock `age` and `now` read is the wall clock at the start of the scan. `--now` on the
command line, `trex::set_now` in Rust, `trex.set_now` in Python and `Set-TrexClock -Now` in
PowerShell fix it. A timestamp written with no zone is read in UTC; `--tz +02:00`,
`trex::set_tz_offset`, `trex.set_tz_offset` and `Set-TrexClock -TimeZoneOffset` change that. A
syslog timestamp, which writes no year, takes the clock's year, or the year before where that
would put it more than a day ahead. Every form the lexer recognizes reads: `2026-09-01`,
`12:30:45.5`, `2026-09-01T12:00:00Z`, `2026-09-01T12:00:00.123+02:00`, `2026-09-01 12:00:00`,
`Sep 14 18:50:53`, `10/Oct/2000:13:55:36 -0700`, and the slash dates `2026/09/15`, `09/15/2026`
and `15/09/2026`, each with a clock after it where one is written.

A slash date's year is four digits, and that is what tells a date from a run of figures: `1/2/3`
is three numbers. `2026/09/15` is read by its shape. In the other two the year comes last, and
which of the leading fields is the day is decided by which reading is a valid date -
`15/09/2026` has no fifteenth month. Where both are, as in `03/04/2026`, the day comes first,
the order Apache's `10/Oct/2000` writes; `--date-order mdy`,
`trex::set_date_order_day_first(false)` and `Set-TrexClock -DateOrder MonthFirst` reverse it.
Neither reading moves the extent, so the span a scan reports is the same either way.

The magnitude axis keeps its own spelling: `\N{mag>3}` is a number of three or more orders of
magnitude, and the relative forms `\N{>+1}` and `\N{>+2s:k}` read the magnitude against a
context, as [thresholds read from the stream](#thresholds-read-from-the-stream) describes.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\I{in:10.0.0.0/8}' --text 'src=10.20.30.40 dst=8.8.8.8 lan=10.0.255.1'
[4..15] "10.20.30.40"
[32..42] "10.0.255.1"

$ trex scan '\V{>=2.0,<3}' --text 'app 2.5.1 lib 1.4.2 tool 3.0.0'
[4..9] "2.5.1"

$ trex --now 2026-09-15T00:00:00Z scan '\T{age<24h}' --text '2026-09-14T22:00:00Z ok 2026-09-10 old'
[0..20] "2026-09-14T22:00:00Z"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
trex::set_now(Some(1789430400));
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r"\I{in:10.0.0.0/8}", "src=10.20.30.40 dst=8.8.8.8 lan=10.0.255.1"), ["10.20.30.40", "10.0.255.1"]);
assert_eq!(found(r"\V{>=2.0,<3}", "app 2.5.1 lib 1.4.2 tool 3.0.0"), ["2.5.1"]);
assert_eq!(found(r"\T{age<24h}", "2026-09-14T22:00:00Z ok 2026-09-10 old"), ["2026-09-14T22:00:00Z"]);
trex::set_now(None);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> trex.set_now(1789430400)
>>> [m.text for m in trex.Pattern(r"\I{in:10.0.0.0/8}").scan("src=10.20.30.40 dst=8.8.8.8 lan=10.0.255.1")]
['10.20.30.40', '10.0.255.1']
>>> [m.text for m in trex.Pattern(r"\V{>=2.0,<3}").scan("app 2.5.1 lib 1.4.2 tool 3.0.0")]
['2.5.1']
>>> [m.text for m in trex.Pattern(r"\T{age<24h}").scan("2026-09-14T22:00:00Z ok 2026-09-10 old")]
['2026-09-14T22:00:00Z']
>>> trex.set_now(None)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Set-TrexClock -Now '2026-09-15T00:00:00Z'
PS> Select-TrexMatch '\I{in:10.0.0.0/8}' -InputObject 'src=10.20.30.40 dst=8.8.8.8 lan=10.0.255.1' -Raw
10.20.30.40
10.0.255.1

PS> Select-TrexMatch '\V{>=2.0,<3}' -InputObject 'app 2.5.1 lib 1.4.2 tool 3.0.0' -Raw
2.5.1

PS> Select-TrexMatch '\T{age<24h}' -InputObject '2026-09-14T22:00:00Z ok 2026-09-10 old' -Raw
2026-09-14T22:00:00Z

PS> Set-TrexClock -SystemClock
```
{{< /tab >}}
{{< /tabs >}}

A value written `@file` is a set read from the file when the pattern is parsed, one member a
line, blank lines and `#` lines skipped, and the clause matches a token that is one of them, in
the field's own type: `\I{in:@cidrs.txt}` is an address inside any listed block or equal to any
listed address, `\C{in:@blocks.txt}` a block inside a listed one, `\N{in:@ports.txt}` a number
equal to a listed one, `\V{in:@versions.txt}` a version, `\W{in:@words.txt}` a word equal to a
listed line, and `\E{domain:@blocklist.txt}` or `\U{host:@hosts.txt}` a text field equal to a
listed line under the field's own case rule. `in:GROUP:@file` folds the token and every line
under an orbit group first, so `\W{in:case:@words.txt}` takes the words in any case. `!=@file`
is the complement. A relative path is read from the current directory, and from beside the
pattern file for a `let` that names it; a missing file or a line that is not a member is a
parse error naming the line. A word list is one hashed lookup per token, an address list one
lookup per prefix length, however long the list.

```console
$ cat cidrs.txt
10.0.0.0/8
192.168.1.0/24
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\I{in:@cidrs.txt}' --text 'from 10.4.5.6 and 8.8.8.8 to 192.168.1.9'
[5..13] "10.4.5.6"
[29..40] "192.168.1.9"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust,standalone_crate
let dir = std::env::temp_dir().join(format!("trex-doc-{}", std::process::id()));
std::fs::create_dir_all(&dir).expect("a temporary directory");
std::fs::write(dir.join("cidrs.txt"), "10.0.0.0/8\n192.168.1.0/24\n").expect("cidrs.txt written");
std::env::set_current_dir(&dir).expect("the temporary directory");

let p = trex::parse(r"\I{in:@cidrs.txt}").expect("valid pattern");
let text = "from 10.4.5.6 and 8.8.8.8 to 192.168.1.9";
let found: Vec<&str> = trex::scan(&p, text.as_bytes()).iter().map(|s| &text[s.range()]).collect();
assert_eq!(found, ["10.4.5.6", "192.168.1.9"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"\I{in:@cidrs.txt}").scan("from 10.4.5.6 and 8.8.8.8 to 192.168.1.9")]
['10.4.5.6', '192.168.1.9']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\I{in:@cidrs.txt}' -InputObject 'from 10.4.5.6 and 8.8.8.8 to 192.168.1.9' -Raw
10.4.5.6
192.168.1.9
```
{{< /tab >}}
{{< /tabs >}}

## Quantities

A quantity is a number and a unit symbol read as one token, compared in its family's base unit.
`\{quantity}` is the kind the lexer makes; `\{qty}` is the class of every kind a quantity
predicate reads - `\{quantity}`, `\Z`, `\R`, `\%`, and the unit kinds the library reads from the
context - so `\{qty}{>5kg}` reads a mass however it was written and `\{qty}{>1GiB}` a size.

The lexer reads a symbol attached to its number (`5kg`, `20°C`, `1.5GiB`), and one space apart
when the symbol has two or more characters or holds a non-letter (`5 kg`, `3.2 GHz`, `40 %`,
`5 m/s`, `2 kWh`). The space may be a space, a no-break space, a narrow no-break space or a thin
space. A leading `-`, `+` or `−` belongs to the quantity when nothing alphanumeric precedes it,
so `-40°C` is one token and the `-` of `10-20kg` is a range dash. A single-letter symbol after a
space (`5 m`), and `in`, `bar`, `cal` and `gal`, are English words as often as units, so the
lexer leaves them and the library reads them from the tokens around them (below).

Every unit converts to its family's base by a terminating decimal, so a quantity compares
exactly as a number does: `0.1 kg` is `100g`, and `4.35 m` is `435cm` to the digit. The families
are mass, length, area, volume, temperature, time, frequency, data, data rate, ratio, voltage,
current, power, resistance, energy, charge, capacitance, inductance, pressure, force, torque,
speed, throughput, angle, luminous flux, illuminance, amount, level, power level and resolution.
Two quantities of different families are never ordered and never equal.

| Form | Meaning |
|---|---|
| `\{qty}{>5kg}` `\{qty}{5kg..6kg}` `\{qty}{=435cm}` | The value in the family's base unit, whatever unit it was written in. |
| `\{qty}{unit:kg}` `\{qty}{unit:k*}` | The symbol as written, by glob. |
| `\{qty}{family:mass}` | The family. |
| `\{qty}{in:@limits.txt}` | A set of quantities read from a file. |
| `${q:value}` `${q:unit}` | In a rewrite, the number and the symbol as written. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{qty}{>5kg}' --text 'shipped 5000 g, 6 kg, 4.9kg and 12 lb'
[16..20] "6 kg"
[32..37] "12 lb"

$ trex scan '\{qty}{<0°C}' --text 'held at 20°C, then -40°C, then 305 K'
[20..26] "-40°C"

$ trex rewrite '\{qty}:q' '${q:value} [${q:unit}]' --text 'mass 5.50 kg at 3.2 GHz'
mass 5.50 [kg] at 3.2 [GHz]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
let rewritten = |pat: &str, tmpl: &str, text: &str| -> String {
    let p = trex::parse(pat).expect("valid pattern");
    let t = trex::Template::parse(tmpl, &p.capture_names()).expect("valid template");
    String::from_utf8(trex::rewrite(&p, &t, text.as_bytes())).expect("UTF-8")
};
assert_eq!(found(r"\{qty}{>5kg}", "shipped 5000 g, 6 kg, 4.9kg and 12 lb"), ["6 kg", "12 lb"]);
assert_eq!(found(r"\{qty}{<0°C}", "held at 20°C, then -40°C, then 305 K"), ["-40°C"]);
assert_eq!(rewritten(r"\{qty}:q", "${q:value} [${q:unit}]", "mass 5.50 kg at 3.2 GHz"), "mass 5.50 [kg] at 3.2 [GHz]");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"\{qty}{>5kg}").scan("shipped 5000 g, 6 kg, 4.9kg and 12 lb")]
['6 kg', '12 lb']
>>> [m.text for m in trex.Pattern(r"\{qty}{<0°C}").scan("held at 20°C, then -40°C, then 305 K")]
['-40°C']
>>> trex.Pattern(r"\{qty}:q").rewrite("${q:value} [${q:unit}]", "mass 5.50 kg at 3.2 GHz")
'mass 5.50 [kg] at 3.2 [GHz]'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\{qty}{>5kg}' -InputObject 'shipped 5000 g, 6 kg, 4.9kg and 12 lb' -Raw
6 kg
12 lb

PS> Select-TrexMatch '\{qty}{<0°C}' -InputObject 'held at 20°C, then -40°C, then 305 K' -Raw
-40°C

PS> 'mass 5.50 kg at 3.2 GHz' | Edit-TrexText '\{qty}:q' '${q:value} [${q:unit}]'
mass 5.50 [kg] at 3.2 [GHz]
```
{{< /tab >}}
{{< /tabs >}}

The symbols the lexer leaves alone are library kinds written in this language: a number then
the symbol, with a word of the unit's family or another quantity of that family within
thirty-two significant tokens before the number or after the symbol. `\{kelvin}`, `\{inch}`,
`\{meter}`, `\{second}`, `\{hour}`, `\{gram}`, `\{tonne}`, `\{ampere}`, `\{volt}`, `\{watt}`,
`\{newton}`, `\{joule}`, `\{calorie}`, `\{liter}`, `\{gallon}` and `\{bar}` read that way, and
`\{qty}` includes them all. Each family's vocabulary is a sub-pattern of its own
(`\{temperature_word}`, `\{length_word}`, and so on) and the cue that admits a quantity as well
is `\{temperature_cue}` and its kin, so a corpus that spells things differently can shadow any of
them with a declaration of the same name.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{qty}' --text 'cooled to 4.2K overnight'
[10..14] "4.2K"

$ trex scan '\{qty}' --text 'a 5K run this week'
no match

$ trex scan '\{qty}{>1h}' --text '2 h elapsed'
[0..3] "2 h"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r"\{qty}", "cooled to 4.2K overnight"), ["4.2K"]);
assert_eq!(found(r"\{qty}", "a 5K run this week"), [] as [&str; 0]);
assert_eq!(found(r"\{qty}{>1h}", "2 h elapsed"), ["2 h"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"\{qty}").scan("cooled to 4.2K overnight")]
['4.2K']
>>> [m.text for m in trex.Pattern(r"\{qty}").scan("a 5K run this week")]
[]
>>> [m.text for m in trex.Pattern(r"\{qty}{>1h}").scan("2 h elapsed")]
['2 h']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\{qty}' -InputObject 'cooled to 4.2K overnight' -Raw
4.2K

PS> Select-TrexMatch '\{qty}' -InputObject 'a 5K run this week' -Raw

PS> Select-TrexMatch '\{qty}{>1h}' -InputObject '2 h elapsed' -Raw
2 h
```
{{< /tab >}}
{{< /tabs >}}

## Samples

A PCM stream read through the `samples` cut ([tokens through a lens](../records/#tokens-through-a-lens))
is its stored samples, and a pattern over it reads sound: `trex tokens --lens 'wav samples'
take.wav` lists the samples of a WAV, each with its channel, its frame, its first bit and its
width, and a token listing given no lens reads a WAV that way through detection. The cut keeps no
token for a sample: a position counts samples, so a span is `[k..k+1]` for sample `k`, and the
tokens a scan reads are made from the layout on its first need and kept. Each token's kind is
`sample`, and the form in which its bytes are read, 8, 16, 24 or 32-bit integers of either sign
and byte order or 32 or 64-bit floats, is part of the kind, so a sample's value is read from the
token and its bytes wherever a token's value is read: a predicate, a report's value, the magnitude axis, an
aggregate. A sample is its value as stored, at the stream's depth: a 12-bit FLAC stream's samples
are -2048 to 2047, and full scale, a clip and a level in decibels are read at that depth.

| Form | Meaning |
|---|---|
| `\{sample}` | One sample, of any form. |
| `\{sample}{>1000}` `\{sample}{<-2000}` `\{sample}{=0}` | The value as the bytes write it, signed. An unsigned 8-bit sample is 0 to 255. |
| `\{sample}{abs>500}` | The amplitude's magnitude: the value centered on zero, so an unsigned sample reads with its midpoint subtracted. |
| `\{sample}{abs>-6dB}` `\{sample}{<-0.5fs}` | A level in decibels against full scale (`dB`, of the magnitude, where full scale is 32768 at 16 bits and 1.0 for a float), or a fraction of full scale (`fs`, signed on the value, a magnitude under `abs`). A zero amplitude is below every decibel level. |
| `\{sample}{ch=1}` | The channel in the frame, counted from zero. |
| `\{sample}{t>1.5s}` `\{sample}{t<500ms}` `\{sample}{t>=66150f}` | The sample's time from the stream's start, in seconds, milliseconds or frames. |
| `@frame` | The first sample of a frame, so `@frame \{sample}{ch=0} \{sample}{ch=1}` is one stereo instant. |
| `@super:silence` `@super:clip` `@super:steady` `@super:moving` | The run of frames the sample is in has that role. |
| `@super:silence{>1s}` `@super:moving{>=100f,<2s}` `@super:clip{len>=2}` | The run's length satisfies every clause: a bare number is frames, `f` frames, `s` and `ms` time. |
| `@super:wave` | The sample is in a wave: one cycle of the stream. |
| `@super:wave{period>=100f}` `@super:wave{period=440Hz}` `@super:wave{period<2.5ms,fit>0.9}` `@super:wave{peak>-6dB,rms>0.1fs}` | The wave's fields satisfy every clause: `period` (the first field; frames, time or `Hz`), `len` (the same frames), `peak` and `rms` (raw, `dB` or `fs`), `fit` (0 to 1). |

The runs are maximal, tile the stream, and take the first role that fits a frame, in the
order clip, silence, steady, moving. A frame is silence when every sample's amplitude is within
-60 dBFS of zero, one thousandth of full scale, the noise level ffmpeg's silencedetect filter
takes unless told another; a silence lasts at least 25 ms, half the period of 20 Hz, the lowest
audible frequency, so no zero crossing of an audible tone is a silence whatever its amplitude,
and a shorter dip joins the moving run around it; with no sample rate the minimum is 1103 frames,
25 ms at 44.1 kHz. A clip is every sample at the form's extreme, 32767 or -32768 at 16 bits,
magnitude one or more as a float, for at least two frames. A steady run has the same bytes in
every frame, for at least two frames: a DC hold, a stuck converter, a test signal. Everything
else is moving.

Over the runs the cut adds a layer of waves, another grouping of the same tokens. A wave is one
cycle of the frame mean, the mean of a frame's channel amplitudes, from one upward crossing of
zero to the next; a crossing ends a cycle only after the mean has been above the silence floor
and below its negative since the cycle began, a crossing before the mean has left the floor at
all moves the cycle's start to itself, and one after it has left the floor on one side only is a
wiggle inside the cycle, so noise about zero makes no cycles. A wave contains every token of its
frames and folds to its period in frames, its peak, its root mean square, and its fit, the
normalized correlation of the cycle with a sine of its own period, 0 to 1; a cosine is the same
wave a quarter period on, so one number says how much of a sinusoid the cycle is. `@super`
opens at a wave's first sample as it opens at a run's, and a sample is in its run and in its
wave at once: `@super:moving` and `@super:wave` can both match it.

A time in seconds or a frequency, on a sample, a run or a wave, needs the stream's sample rate,
which the `wav` lens carries and the measured detector cannot give; a reading with no rate
refuses such a pattern, naming the frames unit and `samples{rate=N}` as the ways to write it, a
reading that is not a sample stream refuses `@frame`, a body on an audio role and a channel or
time clause outright, and an image refuses them naming itself. In Rust the scan is
`engine::scan_reading(&pattern, &reading)` and its captures `engine::captures_reading`; the
command line, Python and PowerShell list the tokens, and only Rust scans through a lens.

## Pixels

An image read through the `pixels` cut ([tokens through a lens](../records/#tokens-through-a-lens))
is its stored values, and a pattern over it reads the picture: `trex tokens --lens 'png pixels'
icon.png` lists the pixels of a PNG, each with its stored value, its place, its first bit and its
width, and a token listing given no lens reads a PNG that way through detection, as it reads
headerless pixel rows the measured detector names. A channel has one to thirty-two bits, the
depth the file stores, so a 1-bit image's pixels are 0 and 1 and a 12-bit one's 0 to 4095. The
cut keeps no token for a pixel: a position counts pixels, and the tokens a scan reads, each of
kind `pixel` with the form in which its values are stored (one to four channels, gray, gray and
alpha, red-green-blue, red-green-blue-alpha, at eight, sixteen or thirty-two bits), are made from
the layout on the scan's first need and kept. A palette image's pixels are its indexes, listed with the
color the palette gives each beside it; CMYK inks are listed with the red, green and blue they
leave beside them; a scan of either reads the colors. The layout, the width, the height, the depth
and how the rows are packed, comes from the fields the lenses before the cut carried, as `bmp`,
`png`, `gif`, `jpeg` and `tiff` carry them, else from the measured pixel detector, and a body on
the lens overrides any key: `pixels{width=640,channels=3,bits=12,big}`, with `height=N` and
`little` as the other keys.

| Form | Meaning |
|---|---|
| `\{pixel}` | One pixel, of any form. |
| `\{pixel}{=#ff0000}` `\{pixel}{!=#000000}` `\{pixel}{=#ff000080}` | The color as hex, two hex digits per channel or four, alpha last, scaled to the pixel's stored depth and rounded, so `#ff0000` is pure red at any depth and `#ffffff` is a 1-bit image's 1. A literal with no alpha matches any alpha. |
| `\{pixel}{=3}` `\{pixel}{>100}` | The one stored value of a pixel of one channel: a gray pixel's level at its depth, a palette image's index. |
| `\{pixel}{r>200,g<10,b=0}` `\{pixel}{a<255}` | The channels at the stored depth, 0 to 255 at eight bits and 0 to 4095 at twelve. A gray pixel's gray is its red, green and blue, and a pixel with no alpha channel reads the depth's largest value. |
| `\{pixel}{lum>128}` | The luma, BT.601's weights rounded to the nearest whole value. |
| `\{pixel}{x=0}` `\{pixel}{y>10}` | The column and the row, from zero. |
| `\{pixel}{mean>128}` `\{pixel}{min=0,max=255}` `\{pixel}{range<16}` | The 3x3 superpixel around the pixel, on luma: its mean, least, greatest and range. Past a border, the nearest inside pixel is read. |
| `\{pixel}{grad>64}` `\{pixel}{dir=0}` | The gradient at the pixel: its size, Sobel's sums over the superpixel divided by four so a step between two levels reads as the step, and its octant through the plane's reflection group, 0 to 7 with `x` to the east and `y` down the image, 8 for flat ground. |
| `\{pixel}{flat=8}` | How many of the eight neighbors are the same pixel as the center. |
| `@row` | The first pixel of a row. |
| `@edge>32` `@edge>=255` | A pixel whose largest channel step from the pixel before it in the row passes the number. A row's first pixel is not an edge. |
| `@super:blank` `@super:flat` `@super:textured` | The run of pixels the pixel is in has that role. |
| `@super:row` | Every pixel is in its row, a layer over the runs. |
| `@super:patch` | Every pixel has its superpixel, a unit computed at the pixel and never stored. |
| `@super:flat{>=100px}` `@super:row{flatness>=6}` `@super:row{activity<2,current=0}` `@super:patch{range<16,grad<4}` | The unit's fold satisfies every clause: a run's or a row's `len` in pixels (`px` or a bare number), `flatness` (how many of the unit's pixels repeat their west, in eighths, 0 to 8), `activity` (the mean magnitude of the change over it) and `current` (the flow octant most of its pixels take, 8 for flat ground); a patch's `mean`, `min`, `max`, `range`, `grad`, `dir` and `flat`, each named. |

The runs are the partition over the pixels and tile the image: `blank` is one color across a
whole row, `flat` one color repeated for two or more pixels inside a row, `textured` the rest of a
row; a run ends where its row ends, and the first role that fits a pixel wins in that order. The
rows are a layer over the runs, one unit per row, so `@super` opens at every row's first pixel and at
every run's, and a pixel is in its run and in its row at once. A run and a row fold as the raster
axes fold rows into bands: how many pixels, how many repeat their west, their magnitudes summed,
their flow votes, which `flatness`, `activity` and `current` read.

The axes read over an image what the raster module reads over a pixel's causal neighborhood, the
pixels to its west and north on luma: `\M{>=3}` is a pixel around which the change, the
differences along its row and the row above, has an order of magnitude of three bits or more,
flat ground reading zero; `@seam` matches at a pixel through which an edge runs, the row's
differences against the column's in CALIC's seven classes, and `@seam>k` at one at least `k`
classes from none, 0 to 3; `@nested>=k` matches at a pixel ending a run of `k` or more pixels
equal to their west; `@echo`, `@echoed`, `@novel` and `@echo:period` key a pixel by its neighborhood's content
address, so a repeated tile is content that recurs at a regular spacing; `\F{entropy>k}` reads
the leaky level of the prediction error along the scan as a share of its range, and `\F{onset}` a
pixel through which an edge runs; `\F{period}` and `\F{texture}` are readings of text and match no
pixel.

A reading that is not an image refuses `@row`, `@edge`, a body on an image role and a position or
superpixel clause outright, and a sample stream refuses them naming itself. The `png` and `tiff`
lenses hand over the samples as the file stores them, at their own depth; the `bmp` lens eight-bit
pixels, or indexes with their palette; the `gif` lens indexes with their palette; the `jpeg` lens,
and the `tiff` lens over a JPEG-coded or YCbCr image, the decoded pixels at eight bits or sixteen
big-endian.

## Bits

Bytes read through the `bits` cut ([tokens through a lens](../records/#tokens-through-a-lens))
are atoms: values of one to sixty-four bits on a grid of rows, at any bit of the bytes, the
grid a body on the lens sets. `trex tokens --lens 'bits{width=12,high,first=0,stride=880,across=73}'
scan.raw` lists the twelve-bit samples of rows 880 bits apart, 73 to a row, and
`candump{id=0x3D2} bits{width=16,low,first=8}` reads one signal of a CAN trace, a row per frame.
The keys are `width`, the one every body needs; `high` or `low`, the order in which a value's bits
are read, high bit first where neither is written; `first`, the bit at which the first row starts;
`stride`,
the bits from one row's start to the next's; `across`, the atoms in a row; `rows` and `last`,
how many rows there are and the atoms of the last; and `signed`, which reads each atom as its
two's complement. With neither `stride` nor `across` the atoms are one row to the end; `across`
alone lays rows with no bits between them, and `stride` alone one atom per row.

The cut keeps the layout and no token, so a position counts atoms and a listing shows each atom's
value, its place, its first bit and its width beside it. A scan reads atoms as tokens of kind
`atom`, made from the layout, each storing its value in the fewest whole bytes of one, two, four
or eight. A pattern whose matches are bounded and contain an atom with a bounded value, such as
`\{atom}{>4000} \{atom}{<100}`, reads only the windows around the chunks of 2 KB whose kept range
of values may include such an atom, the ranges made across the cores on the first scan that needs
them; every other pattern reads every atom, through a view made on the first such scan and kept.

| Form | Meaning |
|---|---|
| `\{atom}` | One atom. |
| `\{atom}{>4000}` `\{atom}{=410}` `\{atom}{!=0}` | The value as stored, signed where the body says `signed`. |
| `\{atom}{x=0}` `\{atom}{y>2}` | The atom's place in its row, and its row, from zero. |
| `@row` | The first atom of a row. |

A reading that is not a bit cut's atoms refuses a place clause on `\{atom}`, naming what it is.

## Instructions

Machine code read through the `instructions` cut ([tokens through a lens](../records/#tokens-through-a-lens))
is one token per instruction, and a pattern over it reads the code: `trex tokens app.exe/.text`
lists the instructions of an executable's code section as their mnemonics with their numbers,
`trex tokens app.exe` every section's, and detection reads a section an executable's header marks
code that way whatever its size, as it reads headerless bytes the measured code detector names.
Each token's kind is `instruction`, and its class, what the instruction does in one vocabulary
over every architecture, rides in the kind: `call`, `ret`, `jump`, `branch` (conditional), `mov`
(data movement, loads and stores among it), `stack`, `arith`, `logic` (with the shifts, rotates,
bit and flag operations), `compare`, `string_op` (the string operations, `movs`, `stos` and the
rest), `syscall`, `system` (privileged instructions, traps and fences), `nop` (and hints),
`vector` (SIMD and floating point) and `invalid` (a byte that opens no instruction, one byte
long). The layout, the architecture and its mode, comes from the
fields the lenses before the cut carried, as an executable's section carries `architecture` and
`bits`, else from the measured code detector, and a body on the lens overrides either:
`instructions{arch=x86-64}`, `instructions{arch=x86,bits=16}`, `instructions{arch=arm64}`. x86
is decoded in its 16, 32 and 64-bit modes by one length decoder over the legacy, REX, VEX and
EVEX prefixes, the one-, two- and three-byte opcode maps, ModRM, SIB, the displacement and the
immediate; arm64 by its fixed four-byte width and its encoding groups. The one- and two-byte
maps and the ModRM groups name their mnemonic; a VEX, EVEX, 0F38 or 0F3A encoded instruction
is `vector` with its opcode as a number, apart from the BMI instructions, which are named.

| Form | Meaning |
|---|---|
| `\{instruction}` | One instruction, of any class. |
| `\{call}` `\{ret}` `\{jump}` `\{branch}` `\{syscall}` `\{nop}` | One instruction of that class, and so for every class name above. A name a pattern file declares keeps its own meaning. |
| `\{instruction}{mnemonic=call}` `\{instruction}{mnemonic!=nop}` | The mnemonic, where the maps name one. An instruction with no mnemonic reads as its class name. |
| `\{instruction}{opcode=0xE8}` `\{instruction}{opcode=0x0F05}` | The opcode as a number: x86's escape and opcode bytes, arm64's top byte of the word. |
| `\{instruction}{imm=0x20}` `\{instruction}{imm<0}` `\{instruction}{disp>=0x1000}` `\{instruction}{target=0x401000}` | The immediate, sign-extended, a branch's displacement among them; the displacement of a memory operand, or the offset a load or store adds to its base; where a branch, a call or a PC-relative address lands, an offset in the section, which can be outside it. Each is decimal or hex after `0x`, signed. |
| `\{instruction}{len>5}` `\{instruction}{size=64}` | The length in bytes, 1 to 15, and the operand size in bits, 0 where the instruction has none. |
| `\{instruction}{lock=1}` `\{instruction}{rep=1}` `\{instruction}{rex=1}` `\{instruction}{vex=1}` `\{instruction}{evex=1}` | The prefixes and encodings the instruction carries, 1 or 0. |
| `@super:entry` `@super:body` `@super:exit` `@super:pad` `@super:data` | The basic block the instruction is in has that role. |
| `@super:function` `@super:prologue` | The instruction is in a function, a layer over the blocks, or in a frame-pointer prologue, another layer. |
| `@super:function{calls>=2,frame>=64}` `@super:entry{len<4}` `@super:prologue{frame=40}` | The unit's fold satisfies every clause: `len` (instructions, the first field), `bytes`, `calls`, `branches` (branches and jumps) and `frame`, the stack bytes the unit reserves, its pushes, `sub sp` immediates, `enter` frames and pre-indexed stores below the stack pointer. A code unit's fields are counts and take no unit. |

The basic blocks are the partition over the instructions and tile the section: a block ends
after a jump, a branch, a return or a syscall, and before an instruction on which some jump,
branch or call in the section lands; `entry` opens a function, at a call's target, a prologue, or
the first instruction after fill; `exit` ends in a return; `pad` is fill between functions,
no-ops and the traps a linker uses as padding (`int3`, `ud2`, `brk`, `udf`); `data` is bytes that
do not decode as an instruction; `body` is the rest. The functions are a layer over the blocks,
each from one entry to the next with the fill left out, and the prologues another, each `push rbp; mov rbp, rsp` with
the `sub rsp, N` after it where there is one, or arm64's `stp x29, x30, [sp, #-N]!; mov x29, sp`.
`@super` opens at every block's, function's and prologue's first instruction, and an instruction
is in its block, its function and its prologue at once.

The axes read over code what they read over text, the class sequence and the token stream, with
two readings of their own: `\M{>=32}` is an instruction carrying an address-sized number, the
magnitude being the bit length of its largest immediate or displacement, and `\M{<=0}` one with
neither; `@echo`, `@echoed`, `@novel` and `@echo:period` key an instruction by its shape, the
encoding with its immediate and displacement zeroed, so an idiom recurs though its addresses
differ. A listing shows an instruction as its mnemonic with its numbers, `call rel=+0x1a4 ->
0x1b2`, `mov imm=0x10 disp=-0x8`, `b.eq -> 0x40`, and `--json` carries that text as the value.

A reading that is not code refuses an instruction's fields and a body on a code role naming
itself, and a sample stream or an image is read through its own cut. The decoding is measured on
real code: over the 10 MB of x86-64 in TREX's own test binary and the 3 to 4 MB of arm64, x86-64
and x86 in ripgrep's release binaries, every branch aimed inside the section lands on a decoded
instruction, and every byte of ripgrep's decodes into an instruction.

## Databases

A SQLite database is a container ([archives](../detection/#archives)): each table is a member,
`app.db/users`, holding the table's rows as TREX lays them out from the file's b-tree pages, with
overflow pages joined and UTF-16 text written as UTF-8; `sqlite_schema` is a member, whose `sql`
cells hold the `CREATE` statements as searchable text; each index is a member of references,
`app.db/idx_users_email`, one rowid per entry in index order, or a `WITHOUT ROWID` table's
primary-key cells; and `sqlite_free` holds the records recovered from free space that fit no one
table. A member reads through the `rows` cut, which detection applies: `trex tokens app.db/users`
lists a table's tokens, `trex tokens app.db` every member's. A row opens with a token of kind
`rowid`, its value the rowid; each cell follows as one token of its storage class, `null`,
`integer`, `real` or `blob` over the cell whole, and a text cell as a head token of kind `text`
whose value is the whole string, the standard cut's tokens over the text after it, words, numbers,
punctuation and the typed recognizers, so a pattern written for text matches inside a cell. The
listing shows each token with its row and its column, `[12..17] word "alice" row=3
column=name`, and `--super` lists the units in their place.

| Form | Meaning |
|---|---|
| `\{rowid}` `\{rowid}{=42}` | The rowid opening a row, as a number. |
| `\{integer}{>30}` `\{real}{<0.5}` `\{integer}{len=1}` | A cell of that class: its value as a number, its length in bytes, `type` its class. |
| `\{text}{=admin}` `\{text}{:*@corp*}` `\{text}{!=guest}` `\{text}{len>20}` | A text cell's head: the whole text with `=`, `!=` or a glob after `:`, its length in bytes of UTF-8. |
| `\{blob}{len>1000}` `\{null}` | A blob by its length, and a `NULL` cell, which `\{null}` names together with a JSON `null` ([structured data](#structured-data)). |
| `\{cell}` `\{cell}{column=email,text:*@corp*}` `\{cell}{type=integer,value>30}` `\{cell}{rowid=5}` | A whole cell as one step: `column`, `declared` (the declared type) and `type` (the storage class) as text, `value` a number, `text` the text, `len` and `bytes` counts, `rowid` the row's. |
| `\{row}` `\{row}{rowid=5}` `\{row}{cells=5,page=3}` `\{row}{origin=live}` `\{row}{rank.idx_users_email<10}` | A whole row as one step: `rowid`, `cells`, `len` (cells too), `bytes`, `page`, `origin` (`live`, `deleted`, `orphan`) and `rank.INDEX`, its rank in that index. |
| `\{deleted}` `\{orphan}` | A row recovered from free space, and an index entry whose row is not in the table. Both take the fields of a row. |
| `\{page}{rows<3}` `\{page}{free>2000}` `\{page}{deleted=1}` | A leaf page's rows as one step: `page`, `rows`, `cells`, `bytes`, `free`, `freeblocks`, `fragmented`, `deleted`. |
| `\{subtree}{depth=1}` `\{subtree}{pages>10}` | An interior page with every page below it: `page`, `depth` (1 at the root), `pages`, `rows`, `cells`, `bytes`. |
| `\{key}{entries>1}` | In an index member, the entries sharing one key: `entries`, `bytes`. |
| `@super:row{rowid>100}` `@super:row{idx_users_email=1}` `@super:cell{len>5}` `@super:page{free>2000}` `@super:subtree{depth=2}` `@super:key{entries>1}` `@super:deleted` | The anchors on the same units, zero-width at any token in the unit. A body reads the counts, and a row's rank by its index's name. |

The units are at every scale of the file: the standard cut's own groupings inside each text cell
(a call, a key and value, a list, a run of numbers, plain text, so a JSON value in a cell has its
units), the cells, the rows, the leaf pages, the interior pages of the b-tree as subtrees one layer
per depth, and, in an index member, the keys. Each fold is the monoid over the folds below it: the
row from its cells, the page from its rows, the subtree from its pages. The rows are the partition,
every token in one, live rows first in the b-tree's order, then the rows recovered from the free
pages, the freeblocks and the unallocated tail of each page, each of the role `deleted`, placed in
the one table its column count and storage classes fit (a record fitting no table or several is in
`sqlite_free`), then the orphans. A row carries its rank in every index on its table, read by
walking each index once; an entry whose row is missing is an orphan, and a row that is not in an
index has rank 0 there. A recovered row whose rowid the freeblock header overwrote has rowid 0.

The axes read over a member what they read over text: `\M{>=6}` is an integer cell of a million or
more, the magnitude of a numeric cell being its number's decimal order and of a text head, a blob or
a `NULL` zero; `@echo` keys a cell by its bytes, so a repeated value recurs. A pattern reading a
database member over text, a sample stream, an image or code, or one of those over a member, is
refused naming the reading. The decoding is measured against the SQLite engine on real data: over
ten databases of the corpus, among them SQLite's own sample files with `WITHOUT ROWID` tables,
UTF-16 text, overflow chains and 60 000 rows, every table's cells, every index's entries and every
row's ranks agree with what Python's sqlite3 reads.

## Music

A MIDI file reads as its events through the `midi` lens and the `events` cut, which detection
applies: `trex tokens song.mid` lists the events of every track merged by tick, so the notes that
sound together are next to each other, each event carrying its track from 1, its tick, its delta
from the event before it and its time in seconds under the tempo map; `trex tokens song.mid/2`
lists one track alone, by its number or by its name, `song.mid/Soprano`, timed by the whole
file's tempo map. A RIFF file of form `RMID` unwraps through the `rmi` lens to the file inside it.
An event is one token of its class, `note_on`, `controller`, `tempo` and the rest, over its
record; a text-bearing event, a lyric, a marker, a track name, is a head token whose value is the
whole text, the standard cut's tokens over the text after it, so `\{lyric}{=Glo-}` and a pattern
written for text both match. A note's value is its name, `C4` being middle C, and its `pitch` the
number, 60. Every tempo event applies from its tick whatever track it is in, as players read a
file; the specification keeps the tempo map in the first track of a format 1 file, and where a
tempo event is elsewhere each event also carries `spec_time`, the time that reading gives, and
the reading's `tempo_tracks` names the tracks holding them. A format 2 file's tracks are
independent sequences, read one after another, each from tick 0 with its own tempo map. Running
status continues across a meta event and a system exclusive message, as players read it.

| Form | Meaning |
|---|---|
| `\{note_on}` `\{note_on}{=C4}` `\{note_on}{note=C4}` `\{note_on}{pitch>=60,velocity>100}` `\{note_off}{channel=9}` | A note struck or released: `pitch` 0 to 127 and `note` its name, `velocity`, `channel` from 0. |
| `\{aftertouch}{pitch=60,value>64}` `\{controller}{controller=7,value<32}` `\{program}{=25}` `\{pressure}{>100}` `\{bend}{<0}` | The other channel messages: a controller by its `controller` and `value`, a program, a channel pressure, a bend centered on zero. |
| `\{tempo}{=120}` `\{tempo}{bpm>=140}` `\{tempo}{tempo=500000}` | A tempo: its value and `bpm` in beats per minute, `tempo` in microseconds per beat. |
| `\{time_signature}{=3/4}` `\{time_signature}{numerator=6,denominator=8}` | A time signature: its value as `N/D`, `numerator`, `denominator`, `clocks`, `thirty_seconds`. |
| `\{key_signature}{=F# minor}` `\{key_signature}{sharps<0}` `\{key_signature}{minor=1}` | A key signature: its value as the key's name, `key` the same, `sharps` (negative for flats), `minor`. |
| `\{lyric}{=Gloria}` `\{lyric}{:Glo*}` `\{marker}{len>10}` `\{track_name}{=Soprano}` `\{text_event}` `\{copyright}` `\{cue}` `\{instrument}` `\{program_name}` `\{device_name}` | A text-bearing event's head: the whole text with `=`, `!=` or a glob after `:`, its `len` in bytes. |
| `\{smpte_offset}{hour=1}` `\{sequence}{=2}` `\{channel_prefix}` `\{port}` `\{end_of_track}` `\{sysex}{len>4}` `\{sequencer}` `\{meta}{type=0x7f}` `\{system_message}` `\{invalid}` | The rest: an SMPTE offset's `hour`, `minute`, `second`, `frames` and `subframes`; a sequence number, a channel prefix or a port as its number; a system exclusive message, a sequencer event or another meta event by its payload's `len` and a meta event's `type`; a system message a file is not meant to contain; bytes that do not decode as an event. |
| `\{event}{track=2}` `\{event}{tick>=960}` `\{event}{time>1.5s}` `\{event}{delta=0}` `\{event}{spec_time>2s}` | Every event's place: `track` from 1, `tick`, `time` in seconds, `delta` in ticks from the event before it, `spec_time` the specification's reading of its time. |
| `\{measure}` `\{measure}{number=1}` `\{measure}{numerator=3,notes>=3}` `\{measure}{bpm=120}` `\{measure}{seconds<2s}` | A whole measure as one step: `number` from 1 in its sequence, `numerator` and `denominator` of the time signature in force, `tempo` in microseconds per beat and `bpm` as it opens, `notes` struck in it, `events` (`len` too), `ticks` and `seconds` its length, `tick` and `time` where it opens, `track` for a format 2 sequence or a track member. |
| `\{beat}{number=1,notes>=2}` `\{beat}{measure=4}` | A whole beat: `number` from 1 in its measure, `measure`, `notes`, `events`, `ticks`, `seconds`, `tick`, `time`. |
| `\{chord}{notes>=3}` `\{chord}{span=7}` `\{chord}{low=48,high<72}` | The notes struck at one tick, two or more: `notes`, `low` and `high` pitches, `span` in semitones, `tick`, `time`, `track` of the first. |
| `\{note}` `\{note}{note=G4,seconds=1s}` `\{note}{pitch=67,duration=480}` `\{note}{velocity>=90} \{note}` | A note struck as one step, its fold folding to its release: `pitch` and `note`, `velocity`, `duration` in ticks and `seconds`, `channel`, `track`, `tick`, `time`. |
| `@super:measure{bpm=120,notes=3}` `@super:beat{measure=1,number=2}` `@super:chord{span=4}` `@super:note{seconds>=1s}` | The anchors on the same units, zero-width at any token in the unit. A time in a body takes `s` or `ms`. |

The units are at every scale of the piece: the standard cut's own groupings inside each text
event, the notes, the chords, the beats, and the measures, which are the partition, every event in
one, under the time signature in force, 4/4 where none has sounded, a signature inside a measure
ending it where it sounds. Each fold is the monoid over the folds below it: the beat from its
notes, the measure from its beats. A note's unit spans its note on alone, so two notes sounding
together do not overlap as units; its release, a note off or a note on at velocity zero of the
same pitch and channel in the same track, gives its length, and a note never released lasts
until the last event of its sequence.

The axes read over a stream what they read over text: `\M` of a note is its octave (`C4` is 5),
of a controller, a pressure, a bend or a program the decimal order of its value, of a tempo that
of its beats per minute; `@echo` keys a note by its pitch and its duration class, so a repeated
phrase recurs, and under `(?orbit:shape ...)` by its interval from the note before it in its
track, so a phrase recurs at any transposition; `@echo:period` finds a repeating phrase length;
any other event keys by its bytes and a text event by its text. A pattern reading an event stream
over text, a sample stream, an image, code or a database member, or one of those over a stream,
is refused naming the reading. The decoding is measured against the mido library on real data:
over eighty files of the corpus, a reader's test suite of formats 0, 1 and 2, running status,
delta times of two to four bytes, system exclusive and registered parameter messages, karaoke
text and tempo tracks, with three pieces LilyPond wrote, every event agrees in its track, its
tick, its time, its class and its bytes, and every file mido refuses is one in which TREX finds a
fault.

## Structured data

A JSON text reads as its values through the `json` cut, which detection applies to a text whose
root is an object or an array: `trex tokens data.json` lists one token per value, each with its path
as a JSON Pointer (RFC 6901), `[18..31] string "alice smith" path=/user/name`. A member's name is a
token of kind `name` over its quoted literal; a string is a head token of kind `string` whose value
is its text with the escapes undone, the standard cut's tokens over that text after it, words,
numbers, punctuation and the typed recognizers, each on the bytes that spell it, so a pattern
written for text matches inside a string; a number is a token of kind `number`, `true` and `false`
are of kind `boolean`, and `null` is of kind `null`. The braces, brackets, colons and commas are
not tokens, and objects and arrays nest to any depth. A JSON Lines file, one JSON text per line,
reads through the `jsonl` cut, which detection applies where nine in ten non-blank lines, and two
or more, are JSON records with a key of the template, the keys more than half of the records
have, an array's keys being its positions: each line is cut as `json` cuts a text, and each path
is led by its line, `/3/user/name`. A line that is not a JSON text, as the last line of a log cut
short is, is a record of its own of type `text`, the standard cut's tokens over its bytes with the
path `/3`, so `\{record}{type=text}` finds it and a pattern written for text reads its words.

A table of separated values reads through the `csv` cut, or `tsv` where a tab separates the
fields, which detection applies to a table it reads ([detection](../detection/#types)): each row
below the header is a record of members, as a JSON Lines line is, a header field a token of kind
`name` and every other field a head token of kind `string`, its text with the doubled quotes
undone, the standard cut's tokens after it; an empty field is not a token. Rows and columns are
counted from one as RFC 7111 counts them, a header as row 1, so a field's path is `/2/email`, its
column by the header's name, or `/2/3` by its number where there is no header. Whether the first
row is a header is read from each column, the first cell against the cells below it by what TREX's
lexer finds in each: a word over numbers, dates or addresses names its column, as a number
written in another shape than the numbers below it does, a year over amounts, while a first cell
written as the cells below it are, `E1` over `E2`, is one of them. A header is unlike the data it
heads, so a first row that no column can tell apart from the rows below it is data. Fields are read as Python's `csv`
module reads them in its strict mode: a quote inside an unquoted field is a character, and text
after a closing quote, or a quote never closed, is refused.

An XML document reads through the `xml` cut, which detection applies to a document that reads
whole, an svg drawing among them: each element is a record and each attribute a member, as a
JSON Lines line and its members are. A start tag's element name, an attribute's name and a
processing instruction's target are tokens of kind `name`; an end tag's name is a token of kind
`endtag`, paired with its start tag's name as a closing bracket is with its opening one, so
`\{name}` counts each element once. An attribute's value, a text, a CDATA section's among them,
and an instruction's data are head tokens of kind `string` whose value is the text the document
gives, a character reference or a predefined entity read as its character and an attribute's
whitespace normalized, and a comment is a head token of kind `comment`, each with the standard
cut's tokens over its text after it. A text of whitespace alone makes no token, and the XML
declaration and the document type declaration are read by the standard cut. Every token has its
path, an XPath as lxml writes one with the names as written: `/catalog/book[2]/@id`,
`/catalog/book[2]/text()`, `/catalog/comment()`, a position in brackets where siblings share a
name. The document's own DTD applies: its internal subset, internal
parameter entities included, declares the entities and the attribute defaults an element takes.
A reference to an entity is kept as written, a token of kind `reference` whose value is the
entity's name: in content it has a path of its own, `/doc/reference()`, and inside an attribute's
value it is among the value's tokens, at the attribute's path. An internal entity's text is
checked where it is referenced and never takes the reference's place. TREX sums the bytes the
text would take with every reference in it replaced, without building it, and the listing names
each such entity with that length in a note, so the billion laughs' `&lol9;` is one token whose
entity would take 3,000,000,000 bytes. A namespace declaration's value is read with its references
replaced, since the namespace it binds is that text, and one that would not fit in the memory and
the spill folder's free space is refused, naming its length. Nothing outside the file is read: a
reference to an entity whose text is outside it, an external entity or one declared only in an
external subset, is a reference token with no length, `&nbsp;`, and the listing names the entity
in a warning ([tokens through a lens](../records/#tokens-through-a-lens)). Where XML requires
every entity to be declared in the file, in a document marked standalone or one with no external subset
and no parameter entity reference, an undeclared reference is refused, as is a reference to an
external entity inside an attribute value. Elements, entity references, parameter entity
references and a content model's groups nest to any depth. A document declaring version 1.1
reads by XML 1.1's rules, NEL and LS among its line ends, and names are XML 1.0 fifth edition's.
A document in another encoding reads through the `text` lens first, which decodes it by the
encoding its declaration names, measured against the bytes ([declared encodings](../detection/#declared-encodings)).

A YAML stream reads through the `yaml` cut, by YAML 1.2.2 and its core schema, which detection
applies to a stream that reads whole, where some document's root is a block mapping or sequence,
every mapping's keys are unique and at least one value is written, or to one that declares itself
YAML ([detection](../detection/#types)): each document is a record, each mapping an object and
each sequence an array, as a JSON text's are, and each entry of a mapping a member; mappings and
sequences nest to any depth. A key, and every scalar inside a key, is a token of kind `name`. A scalar is a head token of kind `string`,
`number`, `boolean` or `null`, of the type its tag names, so `!!str 123` is a string and
`!!int "42"` a number; with no such tag, a quoted or a block scalar is a string, and a plain one
is read by the core schema, so `yes` is a string and `0x1F` a number. A string and a comment are
head tokens followed by the standard cut's tokens over their text, a string's lines folded and its
escapes undone, each token on the bytes that spell it. An anchor `&base`, an alias `*base` and a
tag `!!str` are tokens of kinds `anchor`, `alias` and `tag`, and an alias is one token where it is
written, not a copy of the node its anchor marks. The directives and the document markers are read
by the standard cut, and an empty value, which has no bytes, makes no token. Every token has its
path, a JSON Pointer whose first step is its document's number, counted from 0:
`/0/jobs/build/steps/1/run`. A key is at its entry's path, a collection key written as its flow
text on one line, `/0/[a, b]`, and a comment is at the mapping or sequence around it, or else at
its document's root. A block mapping or sequence and a document end at their last node, and the
rest of that node's line, its spaces and a comment, is their tail, which their unit reaches: a
comment after a mapping's last entry is in that mapping, at its path, as one after any other
entry is.

A DICOM file reads through the `dicom` cut, which detection applies to a file that opens with a
preamble and `DICM` and reads whole ([detection](../detection/#types)): its data set is a record,
each element a member, each sequence an array and each of its items an object, nesting as the
file does, a member's `name` its keyword in the PS3.6 data dictionary and its `type` its VR. Each
element's header is a token of kind `other`; a text value, a name's, a date's or a UID's, is read
by the standard cut, so a pattern written for text matches inside it; each value of a binary VR,
`US`, `SS`, `UL`, `SL`, `FL`, `FD` or `AT`, is a token of kind `value` with its form beside it as a
sample's is, read as the number it writes, `\{value}{>100}`; and every other value, the pixel data
among them, each fragment of encapsulated pixel data, each item's header and each delimiter is one
token of kind `other`. Every token has its path, the keywords and the item numbers that reach its
element, `/ReferencedImageSequence/0/ReferencedSOPInstanceUID`; a tag for which the dictionary has
no keyword, a private one's, is written as its eight hex digits, as PS3.18's JSON model writes a tag,
`/00091002`. A path a pattern writes may give any tag step as its eight hex digits, `/00100010`, or
as `(gggg,eeee)`, `/(0010,0010)`, in either case, and names the same element its keyword names. A
deflated data set's elements are read from the bytes it inflates to, so its bytes are one token and
the meta information's elements are its only units.

Through any of these readings a pattern reads a value either whole, by its head, or by the words
inside it, never the head and then its own words, so a value of one word answers a text atom or
`.` once.

| Form | Meaning |
|---|---|
| `\{name}` `\{name}{=user}` `\{name}{len>3}` | A member's name: its text with the escapes undone, its length in characters. |
| `\{string}{=admin}` `\{string}{:alice*}` `\{string}{!=a}` `\{string}{len>5}` | A string's head: the whole text with `=`, `!=` or a glob after `:`, its length in characters. |
| `\N{>20}` `\{boolean}{=true}` `\{null}` | A number by its value; `true` or `false`; `null`, which `\{null}` names in a database member too. |
| `\{member}` `\{member}{name=user}` `\{member}{type=array}` `\{member}{path=/user/tags}` `\{member}{depth=2}` | A member, its name and its value, as one step, a table's field under its column's name among them: `name`, `type` (its value's kind: `object`, `array`, `string`, `number`, `boolean` or `null`) and `path` as text, `len` (the name's characters), `depth` (the containers around it) and `bytes` as counts. |
| `\{object}{keys>3}` `\{object}{depth=1,len=5}` `\{array}{len=2}` `\{array}{path=/user/tags}` | An object or an array as one step: `len` its values, `keys` an object's distinct names, `depth`, `bytes` and `path`. |
| `\{record}{line=3}` `\{record}{type=object}` `\{record}{type=text}` | A record of a JSON Lines file, or a row of a table, as one step: `line`, the line it starts on, `type` (its root's kind, `object` for a row, `text` for a line that is not a JSON text), `path`, `len` (its root's values, or its fields) and `bytes`. |
| `\{name}{=book}` `\{endtag}{=book}` `\{comment}{:*TODO*}` | An XML start tag's element name or an attribute's name, an end tag's name, a comment's head and its text. |
| `\{record}{name=book}` `\{record}{len>2}` `\{record}{keys=1}` `\{record}{defaulted=lang}` `\{member}{namespace=urn:x}` | An XML element as one step: `name` as written, `namespace`, `path` and `defaulted` (the attributes the DTD gives it by default) as text, `line`, `len` (its child elements), `keys` (its attributes, the defaulted among them), `depth` and `bytes` as counts. An attribute, a member, has a `namespace` too. |
| `\{reference}` `\{reference}{=nbsp}` | An XML entity reference, kept as written, by the name of the entity it names. |
| `@super:reference{replaced>1000000} \{reference}` `@super:reference{depth=1}` | A reference's unit, read on its anchor, since `\{reference}` names the token: `name` and `path` as text, `replaced` (the bytes its entity's text would take with every reference in it replaced, none for an entity TREX does not read), `bytes` (its own) and `depth` as counts. `\{reference}{replaced>1000000}` is refused, naming the anchor. |
| `\{anchor}` `\{alias}{=base}` `\{tag}{:*str}` | A YAML anchor; an alias by the name of the anchor it names; a tag by what its directives resolve it to, `tag:yaml.org,2002:str` for `!!str`. |
| `\{member}{anchor=base}` `\{member}{type=alias}` `\{object}{tag=!local}` `\{record}{keys=5}` `\{object}{tail>0}` | The `tag` and the `anchor` of a YAML mapping, a sequence or an entry's value, as text, an entry whose value is an alias having the anchor the alias names; a document as a record, its `line`, and its root's `len` and `keys`; a unit's `bytes`, its own from its first node to its last, and its `tail`, the rest of its last line, 0 for every unit a bracket, a quote, a tag or a line's end closes. |
| `\{member}{path=/PatientName}` `\{member}{path=/(0010,0010)}` `\{member}{name=00091002}` `\{member}{type=PN}` `\{array}{path=/ReferencedImageSequence}` | A DICOM element as one step, by its `path`, its `name` (its keyword, or its tag's eight hex digits where the dictionary has none) and its `type` (its VR), with `depth` and `bytes`; a sequence's value as an array and each item as an object, each with its `len`. A tag step written as eight hex digits or as `(gggg,eeee)` names the element its keyword names. |
| `@super:object{depth=1}` `@super:array` `@super:member{depth=2}` `@super:record{line=1}` `@super:record{depth=1,keys=1}` | The anchors on the same units, zero-width at any token in the unit. A body reads the counts. |

The units are at every scale of the text: the standard cut's own groupings inside each string, the
members, the arrays and the objects, which nest as the text does, so a token is in every member,
array and object around it. The root object or array is the partition, every token in one; in a
JSON Lines file the records are, and in an XML document the root element is, the elements inside
it records of the `records` layer, the attributes members of the `members` layer and the entity
references units of the `references` layer. In a YAML stream the documents are the partition, and
the mappings, the sequences and the entries are units of the `objects`, `arrays` and `members`
layers. In a DICOM file the data set is the partition, and the elements, the sequences' values
and the items are units of the `members`, `arrays` and `objects` layers. A unit atom takes the
unit opening at the current token, its first name or value, and a match spans the tokens it
takes, from the first name or value inside to the last; where arrays open at one token, as in
`[[1, 2], [3]]`, the outermost whose body matches is taken. An empty object or array has no token, so a pattern does not reach it. A name repeated in
an object is a member each time and counts once among the keys, and a lone surrogate escape reads
as U+FFFD.

A pattern reading a JSON text over text, a sample stream, an image, code, a database member or an
event stream, or one of those over a JSON text, is refused naming the reading. The reading is
measured against Python's json module, given the bytes as UTF-8 with `NaN` and the infinities
refused as RFC 8259 refuses them: over the JSON parsing test suite's 318 files, the 95 a parser
must read, the 188 it must refuse and the 35 it may read either way, its 22 files that parsers
read differently, the corpus's own JSON, and 194 JSON Lines files written from the suite, among
them logs cut short in their last line or opening in the middle of their first and logs with one
and two lines in ten broken, TREX refuses what Python refuses, and over the rest every value
agrees in its path, its kind, its text and its counts, a line Python's reading of it refuses is a
text record in TREX's, and detection names JSON and JSON Lines where Python's reading, weighed by
the same rule, says they are. The table reader is measured against Python's `csv` module in its
strict mode: over csv-spectrum's twelve files, the 34 tables of the Loghub samples, two skeleton
TSV files, every one of those tables of three rows or more written again without its first row,
and every csv-spectrum file written again with tabs, every record agrees in the line on which it
starts and in its fields, and detection reads each table of two rows or more at its separator, with a header exactly where its
source says one opens it. Of 7,146 code files and 1,521 test fixtures from public repositories
whose lines split steadily at a separator, 120 and 605 read as tables, and of the 319 tables the
other signals read, the corpus's 101 and 218 in those repositories' csv, tsv and psv files, 312
read as tables. The XML reader is measured against Python's `xml.etree` over expat, each
document read twice: xml.etree's own reading gives the refusal, and expat with a default handler
set gives the nodes, each entity reference a node, as it is in TREX. Each name is compared as the
`{namespace}name` xml.etree writes: of the W3C XML conformance suite's 2585 tests, 1733 read as
their catalog says and as expat reads them, node for node where both read, and each of the other
852 is counted by its cause, among them verdicts written for the editions before the fifth, names
the fifth edition admits and expat's older tables refuse, documents expat reads by XML 1.0's rules
where 1.1's apply, the Japanese encodings expat does not decode, and text outside the document,
which neither reader reads: an entity whose references TREX keeps as written is one xml.etree
calls undefined, and a document whose fault is in such an entity's text reads in TREX. Each of the
corpus's own 1575 XML documents reads as expat reads it, refused where expat refuses it and
otherwise node for node, but one whose declaration names an encoding other than its byte order
mark's, which TREX reads as the mark says and expat refuses. The YAML reader is measured against the YAML test suite and
against PyYAML: of the suite's 402 tests, each of the 308 it marks valid gives the events its
`test.event` lists, each of the 94 it marks errors is refused, and each of the 279 valid tests with
an `in.json` loads as that JSON says, document for document. Each of the corpus's 935 YAML
streams, SchemaStore's 932 test files among them, reads as PyYAML reads it, every node agreeing in
its path, its kind, its text, its counts, its anchor and its tag, and every alias in the anchor it
names, but where PyYAML follows YAML 1.1's rules and types a scalar differently from the core
schema: 80 keys and values written `yes`, `no`, `on` or `off`, which YAML 1.1 reads as booleans,
7 numbers with an exponent but no point, or no sign to the exponent, which it reads as strings, 2
dates, which it reads as timestamps, one merge key, `<<`, and one integer with its digits grouped
by underscores. The DICOM reader is measured against pydicom: each of the corpus's DICOM files,
pydicom's test files and data store, the file-type and small fixtures and five of the sets on
which dcm2niix is tested, reads with the transfer syntax, the image pixel module, each frame's
position, the orientation, the spacing and the pixel data pydicom reads, and the decoded frames'
values pydicom gives, or imagecodecs' libjpeg-turbo and CharLS for JPEG frames, a file cut short
refused where its last whole element ends.

## Meshes

An STL, a PLY or a GLB file reads through the `mesh` cut, which detection applies after the
`stl`, `ply` or `gltf` lens, each of which hands the bytes on as they are with what the file says
about itself as fields ([lenses](../records/#tokens-through-a-lens)): `trex tokens part.stl` lists
one token per value the file writes as a binary number, of kind `value` with its form beside it as
a sample's is, a binary STL's count, its facets' twelve 32-bit floats and their attributes, a
binary PLY's properties in their declared types, a list its count and then its items, and the
components of every accessor a GLB's primitives read; text, an ASCII file's, a PLY header's and a
GLB's JSON chunk's, is read by the standard cut, and bytes with no value the mesh reads, an
STL's header, a GLB's chunk types and the bytes outside every accessor a primitive reads, are one
token each of kind `other`. A value reads as the number it writes, `\{value}{>100}`.

Each face record and each vertex record is a unit: an STL's facets are the partition, each
`face`, with its three corners inside it as the layer `vertices`, each `vertex`; a PLY's records
are the partition, a `vertex` element's records each a `vertex`, a `face` element's each a
`face` and any other element's each an `element`; a GLB's vertices, each primitive's `POSITION`
elements, and its triangles, each primitive's three indices or three corners in order, are the
layers `vertices` and `faces`. A body reads a unit's fields by name, each a number:

| Form | Meaning |
|---|---|
| `\{face}` `\{face}{nz>0.9}` `\{face}{attribute>0}` `\{face}{corners=4}` | A face record: `index`, its number in its file or, in a GLB, in its primitive, `corners`, an STL facet's normal `nx`, `ny` and `nz` and, in a binary STL, its `attribute`, and a PLY face's own scalar properties by their names. |
| `\{vertex}` `\{vertex}{x>0,z<1}` `\{vertex}{red=255}` | A vertex record: `index`, its position `x`, `y` and `z`, and a PLY vertex's own scalar properties by their names, its normal `nx`, `ny` and `nz` where the file writes them. |
| `\{element}{vertex2>10}` | A record of a PLY element that is neither a vertex nor a face, by its properties' names. |
| `@super:face{nz>0.9}` `@super:vertex{y<0}` | The anchors on the same units, zero-width at any token in the unit. |

A GLB is a container of its parts ([archives](../detection/#archives)): a walk lists its JSON
chunk, `model.glb/json`, read by the json cut, each encoded image in a buffer view, once,
`model.glb/images/0`, read through detection, each buffer view neither an image nor a primitive
reads, `model.glb/views/0`, and each primitive of each mesh, `model.glb/meshes/0/0`, a mesh member;
the views a primitive reads, a normal's or a texture coordinate's among them, are not members of
their own. An STL's corners welded into vertices are members a path names, though a walk reads
the file whole as its facets: `part.stl/mesh`, the corners whose values
are equal one vertex, `+0` and `-0` alike and a NaN apart from every corner, and
`part.stl/mesh/writing`, the corners that write the same one vertex. A PLY's mesh is its own
indices, and it has no member. A mesh member holds each vertex's coordinates, 32-bit floats or
64-bit ones holding an ASCII file's numbers, then each triangle's three vertex indices, 32-bit,
every number little-endian, with `vertices` and `faces` as fields, which lay its bytes out for the
mesh cut: its vertices and triangles are its partition.

A pattern reading a mesh over text, a sample stream, an image, code, a database member, an event
stream or structured data, or one of those over a mesh, is refused naming the reading.

## Unit atoms

A unit atom, `\{cell}`, `\{row}`, `\{page}`, `\{wave}`, `\{block}`, `\{function}`, `\{measure}`,
`\{note}`, `\{member}`, `\{object}`, takes a whole supertoken as one step: the unit of that role
opening at the current token, of the cut's partition or of any layer, every token of it consumed,
so `\{rowid} \{cell}{column=id} \{cell}{column=name}` reads two cells of a row as two steps and
`\{function}{calls>=2} \{function}` two functions. Where units of the role nest and open at the
same token, the outermost whose body matches is taken. The body is a typed predicate on the
unit's fold, each field in the fold's own units: a database unit's, a music unit's and a JSON
unit's fields are listed above; a wave takes `period`, `len` (frames), `peak`, `rms` and `fit`; a
run of samples `len`; a run or a row of pixels `len` (pixels), `flatness`, `activity` and
`current`; a block, a function or a prologue `len` (instructions), `bytes`, `calls`, `branches`
and `frame`; a face, a vertex or an element `bytes` and the fields its file names
([meshes](#meshes)). The zero-width anchor on the same unit stays `@super:ROLE{...}`. A text unit, a call, a key and value, a list,
takes no body, and the patch, computed at a pixel, is not a unit to take. `\{call}` names the
instruction class; the text role call is reached by `@super:call`. A measure of music is spelled
`measure`, since `bar` is the library's unit of pressure.

## Decoded content

A token that carries an encoding is testable on what it encodes. `\{jwt}` reads its decoded
header and payload, `\{base64}` the bytes its blob decodes to. Nothing is verified: a token's
signature is not checked, because checking one needs a key.

| Form | Meaning |
|---|---|
| `\{jwt}{alg:none}` `\{jwt}{typ:JWT}` `\{jwt}{kid:k-*}` | A registered header parameter: `alg`, `typ`, `kid`, `cty`, `crit`, `enc`, `zip`, `jku`, `x5u`. |
| `\{jwt}{role:admin}` `\{jwt}{iss:*.internal}` `\{jwt}{ver=2}` | Any other name is a payload claim, compared by its value: a number numerically, anything else by glob. |
| `\{jwt}{exp<now}` `\{jwt}{exp<2026-09-16}` `\{jwt}{iat>=2026-09-01}` | `exp`, `nbf` and `iat` are NumericDate, so they take the timestamp grammar and the same clock `\T{age<24h}` reads. |
| `\{jwt}{header.alg:none}` `\{jwt}{payload.sub:123}` | A half named outright, for a claim whose name is also a header parameter's. |
| `\{jwt}{header:*none*}` `\{jwt}{payload:*admin*}` | A half's whole decoded text. |
| `\{base64}{text:*BEGIN*}` `\{jwt}{text:*admin*}` | Decoded content as text (a JWT's is its payload). |
| `\{base64}{bits>7}` `\{base64}{bits<4}` | The Shannon entropy of the decoded bytes, in bits per byte, from 0 to 8. |
| `\{base64}{texture:code}` `\{base64}{period=16}` | The texture class and the dominant byte-period of the decoded bytes. |
| `\{base64}{match:name}` | A declared sub-pattern matches somewhere in the decoded bytes. |

`bits` is not `\F{entropy>k}`: `bits` is the entropy of what a blob decodes to, in bits per
byte, and `\F{entropy>k}` is the pooled spectral reading of the token as it is written,
normalized from 0 to 1.

A token is decoded at most once, and only where a clause asks for it. A predicate naming only
header parameters never decodes the payload, the clauses of one predicate are asked cheapest
first, and a token failing a clause its own bytes answer is never decoded at all. A `match:`
clause searches the decoded bytes for the literals its sub-pattern requires before the engine
runs over them. The decoded bytes need not be text: the byte readings are over the bytes, a glob
reads them lossily, and a sub-pattern lexes them as a scan lexes any input.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{jwt}{alg:none}' --text 'auth eyJhbGciOiJub25lIn0.eyJzdWIiOiIxMjMiLCJleHAiOjE3ODk0MzA0MDB9.sig ok'
[5..69] "eyJhbGciOiJub25lIn0.eyJzdWIiOiIxMjMiLCJleHAiOjE3ODk0MzA0MDB9.sig"

$ trex scan '\{base64}{text:*BEGIN*}' --text 'key LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ== blob AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwd end'
[4..48] "LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ=="

$ trex scan '\{base64}{bits>4.5}' --text 'key LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ== blob AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwd end'
[54..94] "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwd"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
let blobs = "key LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ== blob AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwd end";
assert_eq!(found(r"\{jwt}{alg:none}", "auth eyJhbGciOiJub25lIn0.eyJzdWIiOiIxMjMiLCJleHAiOjE3ODk0MzA0MDB9.sig ok"), ["eyJhbGciOiJub25lIn0.eyJzdWIiOiIxMjMiLCJleHAiOjE3ODk0MzA0MDB9.sig"]);
assert_eq!(found(r"\{base64}{text:*BEGIN*}", blobs), ["LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ=="]);
assert_eq!(found(r"\{base64}{bits>4.5}", blobs), ["AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwd"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"\{jwt}{alg:none}").scan("auth eyJhbGciOiJub25lIn0.eyJzdWIiOiIxMjMiLCJleHAiOjE3ODk0MzA0MDB9.sig ok")]
['eyJhbGciOiJub25lIn0.eyJzdWIiOiIxMjMiLCJleHAiOjE3ODk0MzA0MDB9.sig']
>>> blobs = "key LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ== blob AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwd end"
>>> [m.text for m in trex.Pattern(r"\{base64}{text:*BEGIN*}").scan(blobs)]
['LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ==']
>>> [m.text for m in trex.Pattern(r"\{base64}{bits>4.5}").scan(blobs)]
['AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwd']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\{jwt}{alg:none}' -InputObject 'auth eyJhbGciOiJub25lIn0.eyJzdWIiOiIxMjMiLCJleHAiOjE3ODk0MzA0MDB9.sig ok' -Raw
eyJhbGciOiJub25lIn0.eyJzdWIiOiIxMjMiLCJleHAiOjE3ODk0MzA0MDB9.sig

PS> $blobs = 'key LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ== blob AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwd end'
PS> Select-TrexMatch '\{base64}{text:*BEGIN*}' -InputObject $blobs -Raw
LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQ==

PS> Select-TrexMatch '\{base64}{bits>4.5}' -InputObject $blobs -Raw
AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwd
```
{{< /tab >}}
{{< /tabs >}}

## Binding, back-reference, and symmetry

| Form | Meaning |
|---|---|
| `A:name` | Binds the matched span to a register. |
| `A::name` | Binds, scoped to the enclosing balanced group (dropped at its close). |
| `(A:k B:v):pair` | A register bound inside a bound pattern is named through it: `pair`, `pair.k` and `pair.v`, whether the inner bindings were written in place or inlined from a `let`. Every reference inside follows (`=pair.k`), and a reference to a register bound outside does not. |
| `(A:k)+`, `(A:k){2,4}` | A register bound under a repetition keeps every binding it made, oldest first, beside its last: `${k[0]}` and `${pair[1].k}` in a template, `${k[*]}` for every binding joined with a comma, `--json` as an array, `Match::list` in Rust. |
| `=name` | A later token equal to the bound value (exact back-reference). |
| `=shape name` / `=case name` / `=notation name` | A later token in the bound token's orbit (fuzzy back-reference). `=case/ascii name`, `=case/full name` and `=case/lower name` name a width of the case group. |
| `=editk name` | A later token within `k` edits of the bound one, `k` always written. Under `(?orbit:G ...)` the two are folded first. |
| `=ip name` `=url name` `=time name` `=path name` `=fold name` `=numeric name` | Equality up to representation: the same address in any written form, the same URL under RFC 3986 normalization, the same instant in any form or zone, the same path under either separator, the same word with compatibility forms, diacritics and case folded, the same number in any notation. |
| `=subnet name` / `=subnet/16 name` | A later address in the bound address's network: /24 or /64 by family, or the width written. |
| `=domain e` `=user e` `=host u` `=port u` `=day t` `=hour t` `=month t` `=year t` `=major v` `=minor v` `=patch v` `=magnitude n` `=issuer c` `=last4 c` `=cc p` `=ext f` `=dir f` `=name f` `=oui m` `=algo h` `=family a` `=prefix b` `=len w` | A later token equal to the bound one under a typed relation: the same mail domain, URL host, calendar day as written, major version, order of magnitude, card issuer, and the rest. |
| `=kin name` / `=kin:byte name` / `=kin:super name` | A later token whose unit is of the type the bound value starts in, or of a type the input's pair field places in one gravity class with it, at the named grain (the token by default). |
| `(?orbit:G A)` | Every literal inside `A`, every plain `=name`, and every echo or join anchor compares under symmetry group `G`: `case`, which takes a width (`case/ascii`, `case/full`, `case/lower`), `shape`, `notation`, `e8`, `ip`, `url`, `time`, `path`, `fold`, `numeric`, or any typed relation, which takes its width where it has one (`subnet/24`). One scope at a time. |
| `(A B C)~k` | A run of tokens within `k` token edits of the atoms: a token the run lacks, a token it has extra, or a token that matches no atom in its place. Every element is a single-token atom, optionally bound, and `k` is always written and is less than the number of atoms. |
| `\B(...)` `\B[...]` `\B{...}` | A balanced group of that bracket kind, whose interior matches `...`. |

`(?orbit:case ...)` is what a regex spells `(?i)`; the other rungs have no regex counterpart.
`case` folds by Unicode simple case folding, so a letter is one letter in each of its forms, and
a width after a slash names another fold: `case/ascii` the ASCII letters alone, `case/full`
Unicode full case folding, under which `STRASSE` is `straße`, and `case/lower` the text
lowercased whole. The [orbit page](../axes/orbit/#the-widths-of-case) has each.

A typed relation projects both the bound span and the later token through a field of the kind
and compares the projections, so `=subnet a` reads two addresses as addresses and `=day t` two
timestamps as calendar days. A keyword with no register after it is a register of that name, as
with the groups. The representation rungs fold a value's written forms onto the value: two
spellings of one IPv6 address, one URL with and without its default port, one instant in two
zones, a word with and without its diacritics, a number with and without its thousands
separators.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"login" \I:a .*? "login" =subnet a' --text 'login 10.0.0.5 ok; login 10.0.0.77 ok; login 10.0.9.1'
[0..34] "login 10.0.0.5 ok; login 10.0.0.77"  captures: a="10.0.0.5"

$ trex scan '\E:e .*? =domain e' --text 'bob@x.com ann@y.org eve@X.COM'
[0..29] "bob@x.com ann@y.org eve@X.COM"  captures: e="bob@x.com"

$ trex scan '(?orbit:fold "cafe")' --text 'Café CAFE cafe cafes'
[0..5] "Café"
[6..10] "CAFE"
[11..15] "cafe"

$ trex scan '(?orbit:case/full "strasse")' --text 'STRASSE straße Strasse'
[0..7] "STRASSE"
[8..15] "straße"
[16..23] "Strasse"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r#""login" \I:a .*? "login" =subnet a"#, "login 10.0.0.5 ok; login 10.0.0.77 ok; login 10.0.9.1"), ["login 10.0.0.5 ok; login 10.0.0.77"]);
assert_eq!(found(r"\E:e .*? =domain e", "bob@x.com ann@y.org eve@X.COM"), ["bob@x.com ann@y.org eve@X.COM"]);
assert_eq!(found(r#"(?orbit:fold "cafe")"#, "Café CAFE cafe cafes"), ["Café", "CAFE", "cafe"]);
assert_eq!(found(r#"(?orbit:case/full "strasse")"#, "STRASSE straße Strasse"), ["STRASSE", "straße", "Strasse"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r'"login" \I:a .*? "login" =subnet a').scan("login 10.0.0.5 ok; login 10.0.0.77 ok; login 10.0.9.1")]
['login 10.0.0.5 ok; login 10.0.0.77']
>>> [m.text for m in trex.Pattern(r"\E:e .*? =domain e").scan("bob@x.com ann@y.org eve@X.COM")]
['bob@x.com ann@y.org eve@X.COM']
>>> [m.text for m in trex.Pattern('(?orbit:fold "cafe")').scan("Café CAFE cafe cafes")]
['Café', 'CAFE', 'cafe']
>>> [m.text for m in trex.Pattern('(?orbit:case/full "strasse")').scan("STRASSE straße Strasse")]
['STRASSE', 'straße', 'Strasse']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"login" \I:a .*? "login" =subnet a' -InputObject 'login 10.0.0.5 ok; login 10.0.0.77 ok; login 10.0.9.1' -Raw
login 10.0.0.5 ok; login 10.0.0.77

PS> Select-TrexMatch '\E:e .*? =domain e' -InputObject 'bob@x.com ann@y.org eve@X.COM' -Raw
bob@x.com ann@y.org eve@X.COM

PS> Select-TrexMatch '(?orbit:fold "cafe")' -InputObject 'Café CAFE cafe cafes' -Raw
Café
CAFE
cafe

PS> Select-TrexMatch '(?orbit:case/full "strasse")' -InputObject 'STRASSE straße Strasse' -Raw
STRASSE
straße
Strasse
```
{{< /tab >}}
{{< /tabs >}}

Each relation is also a rung, the same projection used as an equivalence rather than as a pair:
the orbit of a text is every text the projection reads alike. A scope that names it reaches
everything inside at once - the literals, a plain `=name`, the echo anchors, and a join against
a second input:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '(?orbit:domain \E:a . =a)' --text 'from bob@corp.example to amy@corp.example'
[5..41] "bob@corp.example to amy@corp.example"  captures: a="bob@corp.example"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r"(?orbit:domain \E:a . =a)", "from bob@corp.example to amy@corp.example"), ["bob@corp.example to amy@corp.example"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"(?orbit:domain \E:a . =a)").scan("from bob@corp.example to amy@corp.example")]
['bob@corp.example to amy@corp.example']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '(?orbit:domain \E:a . =a)' -InputObject 'from bob@corp.example to amy@corp.example' -Raw
bob@corp.example to amy@corp.example
```
{{< /tab >}}
{{< /tabs >}}

A back-reference that names a comparison of its own keeps it, so `=case a` inside a
`(?orbit:domain ...)` scope still compares case-folded text; only a plain `=a`, which names
none, takes the scope's. A scope cannot be nested inside another.

The calendar is where the two readings differ. `=day t` does not count a missing year as a
difference from a written one, so `Sep 15` relates to a day in 2026 and to the same day in 2025,
which do not relate to each other - that is not an equivalence and has no representative. The
rung keeps the year as written and is the finer of the two: two days a year apart never fold, so
a join across inputs cannot report a match across years. A text the projection cannot read is
keyed as itself behind a `?`, which no projected key carries, so a bare word never folds onto a value read out
of an address.

A register bound inside a bound pattern is named through it, and a register bound under a
repetition keeps every binding: the report's captures show the last, `--json` the tree and the
arrays, and a template reads one by index:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '(\W:k "=" \N:v):pair' --text 'x = 1; y = 22'
[0..5] "x = 1"  captures: pair="x = 1", pair.k="x", pair.v="1"
[7..13] "y = 22"  captures: pair="y = 22", pair.k="y", pair.v="22"

$ trex scan '((\W:k "=" \N:v):pair ";")+' --text 'a = 1; b = 2;'
[0..13] "a = 1; b = 2;"  captures: pair="b = 2", pair.k="b", pair.v="2"

$ trex rewrite '((\W:k "=" \N:v):pair ";")+' '${pair[0].k}..${pair[1].v}' --text 'a = 1; b = 2;'
a..2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"x = 1; y = 22";
let pat = trex::parse(r#"(\W:k "=" \N:v):pair"#).expect("valid pattern");
let pairs: Vec<(&[u8], &[u8])> = trex::captures(&pat, text, &trex::scan(&pat, text))
    .iter()
    .map(|m| (m.group("pair.k", text).expect("bound"), m.group("pair.v", text).expect("bound")))
    .collect();
assert_eq!(pairs, [(&b"x"[..], &b"1"[..]), (&b"y"[..], &b"22"[..])]);

let pat = trex::parse(r#"((\W:k "=" \N:v):pair ";")+"#).expect("valid pattern");
let tmpl = trex::Template::parse("${pair[0].k}..${pair[1].v}", &pat.capture_names()).expect("valid template");
assert_eq!(trex::rewrite(&pat, &tmpl, b"a = 1; b = 2;"), b"a..2");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [(m["pair.k"], m["pair.v"]) for m in trex.Pattern(r'(\W:k "=" \N:v):pair').scan("x = 1; y = 22")]
[('x', '1'), ('y', '22')]
>>> m = trex.Pattern(r'((\W:k "=" \N:v):pair ";")+').find("a = 1; b = 2;")
>>> m["pair[0].k"], m["pair.k"]
('a', 'b')
>>> trex.Pattern(r'((\W:k "=" \N:v):pair ";")+').rewrite("${pair[0].k}..${pair[1].v}", "a = 1; b = 2;")
'a..2'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '(\W:k "=" \N:v):pair' -InputObject 'x = 1; y = 22' | ForEach-Object { $_.Captures['pair.k'] + '=' + $_.Captures['pair.v'] }
x=1
y=22

PS> 'a = 1; b = 2;' | Edit-TrexText '((\W:k "=" \N:v):pair ";")+' '${pair[0].k}..${pair[1].v}'
a..2
```
{{< /tab >}}
{{< /tabs >}}

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '(?orbit:case "cat")' --text 'Cat CAT dog cat'
[0..3] "Cat"
[4..7] "CAT"
[12..15] "cat"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r#"(?orbit:case "cat")"#, "Cat CAT dog cat"), ["Cat", "CAT", "cat"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern('(?orbit:case "cat")').scan("Cat CAT dog cat")]
['Cat', 'CAT', 'cat']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '(?orbit:case "cat")' -InputObject 'Cat CAT dog cat' -Raw
Cat
CAT
cat
```
{{< /tab >}}
{{< /tabs >}}

An edit is one character inserted, deleted or substituted, so a swapped pair costs two, and the
count is written every time; spaCy's `FUZZY` and ugrep's `-Z` count the same edits.

`(A B C)~k` counts the same edits a grain up, over tokens rather than characters: a token the
run lacks, a token it has extra, or a token that matches no atom in its place. A phrase with a
word missing, a word inserted or a word replaced is one edit away from the pattern that names
it, and a swapped pair is two, as it is inside a token.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '("user" "bob" "logged" "in")~1' --text 'user bob logged in'
[0..18] "user bob logged in"

$ trex scan '("user" "bob" "logged" "in")~1' --text 'user bob in'
[0..11] "user bob in"

$ trex scan '("user" "bob" "logged" "in")~1' --text 'user bob has logged in'
[0..22] "user bob has logged in"

$ trex scan '("user" "bob" "logged" "in")~1' --text 'user amy logged in'
[0..18] "user amy logged in"

$ trex scan '("user" "bob" "logged" "in")~1' --text 'user amy has logged in'
no match

$ trex scan '(\W \N \W)~1' --text 'alpha beta'
[0..10] "alpha beta"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
let phrase = r#"("user" "bob" "logged" "in")~1"#;
assert_eq!(found(phrase, "user bob logged in"), ["user bob logged in"]);
assert_eq!(found(phrase, "user bob in"), ["user bob in"]);
assert_eq!(found(phrase, "user bob has logged in"), ["user bob has logged in"]);
assert_eq!(found(phrase, "user amy logged in"), ["user amy logged in"]);
assert_eq!(found(phrase, "user amy has logged in"), [] as [&str; 0]);
assert_eq!(found(r"(\W \N \W)~1", "alpha beta"), ["alpha beta"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> phrase = trex.Pattern('("user" "bob" "logged" "in")~1')
>>> [[m.text for m in phrase.scan(t)] for t in ["user bob logged in", "user bob in", "user bob has logged in", "user amy logged in", "user amy has logged in"]]
[['user bob logged in'], ['user bob in'], ['user bob has logged in'], ['user amy logged in'], []]
>>> [m.text for m in trex.Pattern(r"(\W \N \W)~1").scan("alpha beta")]
['alpha beta']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> 'user bob logged in', 'user bob in', 'user bob has logged in', 'user amy logged in', 'user amy has logged in' | Select-TrexMatch '("user" "bob" "logged" "in")~1' -PerString -Raw
user bob logged in
user bob in
user bob has logged in
user amy logged in

PS> Select-TrexMatch '(\W \N \W)~1' -InputObject 'alpha beta' -Raw
alpha beta
```
{{< /tab >}}
{{< /tabs >}}

Each element matches its token as it would alone, so a kind, a class, a predicate and a byte
pattern all work where a literal does, and one may be bound - the register takes the token with
which its atom aligned:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '("user" \W:who "logged" "in")~1' --text 'user bob logged in'
[0..18] "user bob logged in"  captures: who="bob"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = b"user bob logged in";
let pat = trex::parse(r#"("user" \W:who "logged" "in")~1"#).expect("valid pattern");
let m = &trex::captures(&pat, text, &trex::scan(&pat, text))[0];
assert_eq!(m.group("who", text), Some(&b"bob"[..]));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m["who"] for m in trex.Pattern(r'("user" \W:who "logged" "in")~1').scan("user bob logged in")]
['bob']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Select-TrexMatch '("user" \W:who "logged" "in")~1' -InputObject 'user bob logged in').Captures.who
bob
```
{{< /tab >}}
{{< /tabs >}}

The group requires three things. Every element is a single-token atom: a quantifier, an
alternation of sequences, a nested group or an anchor inside is a parse error naming what the
group takes. The count is less than the number of atoms, because at the atom count every atom
could be dropped and the group would match a run resembling none of them. And the run always
has at least one token.

Every run within the count is offered, cheapest first and then longest, so what follows the
group chooses among the alignments the way it chooses among an alternation's branches:
`("a" "b" "c")~1` takes three tokens of `a b c d` on its own, four when `"d"` follows it. Where
two alignments cost the same the walk prefers to align the atom at hand with the token beside
it, so a register may take a token that another reading of the same cost would not have given it.
A `=name` inside the group reads the registers as they were before the group.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"vector"~1' --text 'vector vectr vecter vectors vectorial'
[0..6] "vector"
[7..12] "vectr"
[13..19] "vecter"
[20..27] "vectors"

$ trex scan '\W:w "and" =edit1 w' --text 'vector and vectors, tint and tone'
[0..18] "vector and vectors"  captures: w="vector"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r#""vector"~1"#, "vector vectr vecter vectors vectorial"), ["vector", "vectr", "vecter", "vectors"]);
assert_eq!(found(r#"\W:w "and" =edit1 w"#, "vector and vectors, tint and tone"), ["vector and vectors"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern('"vector"~1').scan("vector vectr vecter vectors vectorial")]
['vector', 'vectr', 'vecter', 'vectors']
>>> [m.text for m in trex.Pattern(r'\W:w "and" =edit1 w').scan("vector and vectors, tint and tone")]
['vector and vectors']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"vector"~1' -InputObject 'vector vectr vecter vectors vectorial' -Raw
vector
vectr
vecter
vectors

PS> Select-TrexMatch '\W:w "and" =edit1 w' -InputObject 'vector and vectors, tint and tone' -Raw
vector and vectors
```
{{< /tab >}}
{{< /tabs >}}

## Assertions and guards

| Form | Meaning |
|---|---|
| `~"lit"` | The forward window must contain `lit` (zero-width; a prefilter answers it). |
| `!~"lit"` | The forward window must not contain `lit`. |
| `~(A)` `!~(A)` | Lookahead: `A` must (not) match starting here, consuming nothing. |
| `~<(A)` `!~<(A)` | Lookbehind: `A` must (not) match ending here. `A` needs a bounded length. |
| `~>k(A)` `!~>k(A)` | Proximity: `A` must (not) match at one of the next `k` significant tokens. |
| `~>k{m,n}(A)` | Of those `k` tokens, between `m` and `n` are positions where `A` starts a match. |
| `~#(A)` `!~#(A)` | Region: `A` must (not) match somewhere inside the balanced group opening here. |
| `~#{m,n}(A)` | That group has between `m` and `n` positions where `A` starts a match. |
| `~during(@FILE: A)` `!~during(@FILE: A)` | Time: the unit that contains the next token, a cue, a log entry or a sample frame, is (not) inside a unit of the stream `FILE` where `A` matches. See [time](#time). |
| `~before{2s}(@FILE: A)` `~within{<500ms}(@FILE{zone=+02:00}: A)` | The other [time relations](#time), a reach in braces bounding the gap, the stream's offset and zone in braces after its name. |

The last four ask what a regular expression cannot. Distance in tokens is a unit a token stream
has and a byte stream does not, counting how many times something occurs nearby is not a
regular property, and a region's extent is found by counting brackets. `{m}` is an exact count,
`{m,}` a floor, `{m,n}` both ends; with no brace the assertion asks only whether there is any,
which is one and no ceiling.

`~>k` bounds the count by a distance the pattern names, so a scanner keeping `k` tokens past a
match can still finalize it. `~#` bounds it by a structure the input has, so no fixed reserve
covers it and the pattern leaves the prefix path. A position that opens no group has an empty
region and a count of zero, which keeps `~#` and `!~#` complements everywhere rather than only
at a bracket. Nested groups are inside the region, so their tokens count toward the enclosing
one.

The two forms answer differently on the same input. Over `f(1, 2) 3 4 5`, asking for three
numbers:

| Pattern | Matches | Why |
|---|---|---|
| `\W ~#{3,}(\N) \B` | Nothing | The region is `(1, 2)` and stops at the bracket, so it counts two. |
| `\W ~>9{3,}(\N) \B` | `f(1, 2)` | Nine tokens of reach cross the bracket and count five. |

The region reaches its own close through nesting. Over `f(a(1, 2), 3) g(b(1), 2)`,
`\W ~#{3,}(\N) \B` matches only `f(a(1, 2), 3)`: finding where f's region ends means counting
brackets, and a matcher that stopped at the first `)` would read it as `a(1, 2` and count two.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\W ~(\N)' --text 'x 1 y z 2'
[0..1] "x"
[6..7] "z"

$ trex scan '!~<(\N) \W' --text 'x 1 y z 2'
[0..1] "x"
[6..7] "z"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r"\W ~(\N)", "x 1 y z 2"), ["x", "z"]);
assert_eq!(found(r"!~<(\N) \W", "x 1 y z 2"), ["x", "z"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"\W ~(\N)").scan("x 1 y z 2")]
['x', 'z']
>>> [m.text for m in trex.Pattern(r"!~<(\N) \W").scan("x 1 y z 2")]
['x', 'z']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\W ~(\N)' -InputObject 'x 1 y z 2' -Raw
x
z

PS> Select-TrexMatch '!~<(\N) \W' -InputObject 'x 1 y z 2' -Raw
x
z
```
{{< /tab >}}
{{< /tabs >}}

### Time

A time assertion joins the scanned input to a second input, a stream, by when things happen in
each. `~during(@talk.wav: A) \W` matches a word whose unit is inside a unit of the stream
`talk.wav` where `A` matches: over captions read against their audio, the words shown while the
audio is silent. Each kind of input divides into units, each with a time:

| Input | Unit | Its time |
|---|---|---|
| WebVTT or SubRip | A cue, its timing line and its text. | From the cue's start to its end, in milliseconds. |
| A log | An entry: a stamped line and the lines up to the next one. | The instant its stamp writes, to the nanosecond. |
| A WAV, as the stream | A sample frame. | One sample period. |

The assertion asks about the unit that contains the next token, as every assertion reads at its
own position, so it is written before the token in question. A token in no unit, such as a cue file's
header or a timing line, has no time: `~during` fails there and `!~during` holds.

| Relation | Meaning, for the unit here against a unit of the stream |
|---|---|
| `before` | The unit here ends before the other starts. |
| `after` | The unit here starts after the other ends. |
| `meets` | The unit here ends where the other starts. |
| `metby` | The unit here starts where the other ends. |
| `overlaps` | The unit here starts first and ends inside the other. |
| `overlappedby` | The unit here starts inside the other and ends after it. |
| `starts` | The unit here starts with the other and ends first. |
| `startedby` | The unit here starts with the other and ends after it. |
| `during` | The unit here starts after the other starts and ends before it ends. |
| `contains` | The unit here starts before the other starts and ends after it ends. |
| `finishes` | The unit here ends with the other and starts after it. |
| `finishedby` | The unit here ends with the other and starts before it. |
| `equals` | The unit here starts and ends with the other. |
| `within{d}` | The unit here is at most `d` from the other, and nothing apart where the two overlap. |

The first thirteen are Allen's interval relations, each strict as he defines it, so `during`
does not hold for a unit that shares an end with the other. `before`, `after` and `within` take
a reach in braces: `{2s}` allows at most two seconds between the two, `{<2s}` less than two.
`within` needs one. A reach is a whole number and a unit: `ns`, `us`, `ms`, `s`, `min` or `h`.

The stream is named after `@`, as a [join](#axis-predicates-and-anchors) names its second input,
and read once when the pattern is parsed: from the path written, relative to the pattern file
where there is one, or from bytes a Rust caller supplies under that name to
`parser::parse_with_inputs`. A name containing a space, a colon, a brace or a closing bracket is
quoted, `@"my talk.wav"`, and a backslash in quotes escapes the character after it, so a Windows
path is written with forward slashes. A stream is a WAV, a cue file or a log. Its sub-pattern is
matched over it once per pattern, on the first scan that asks, and what it matches is kept for as
long as the pattern is, and for a later pattern that names the same bytes with the same
sub-pattern, offset and zone, which reads it again rather than matching anew; what is kept counts
against the process's memory limit, `TREX_LATTICE_MEMORY`, as every kept reading does. A WAV is
read through the [samples](#samples) cut, so `@super:silence` and `\{sample}` read its sound. A
WAV's units are the stretches of frames its sub-pattern's matches cover, the matches that meet or
overlap joined: `@super:silence \{sample}` matches each
silent sample, and its units are the silent runs.

The two inputs meet on one time line:

- A WAV and a cue file count from the media's start, so a cue written at 2 s meets the audio 2 s
  in.
- A log's stamps are instants. A stamp written with no zone is read at the zone written for its
  stream, `@db.log{zone=+02:00}`, or at `--tz` where none is.
- An offset written for a stream moves it along the line: `@captions.vtt{offset=1300ms}` later,
  `{offset=-1300ms}` earlier. An offset written as an instant,
  `{offset=2026-09-15T08:00:00Z}`, puts a cue file's or a WAV's zero there; a log's stamps
  place it, so a log moves by a duration only. Both are written together as
  `{offset=-2s,zone=+02:00}`.
- A log and a WAV or a cue file share no clock. Joined with no offset to place one of them, the
  assertion holds nowhere, and the scan says why on standard error.

Times compare exactly. Each join keys both inputs' times on the narrowest form that represents
them with no two times sharing a key: a grid of 64-bit integers, a grid of 128-bit integers, and
binary128 numbers past 128 bits. The captions shown while the audio is silent:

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

talk.wav plays a tone from 0 to 0.5 s and again from 1.1 s, and is silent between.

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

## Position anchors

| Form | Meaning |
|---|---|
| `^` | The current token is the first significant token of its line. |
| `$` | The current token is the last significant token of its line. |
| `\A` | The current token is the first significant token of the input. |
| `\z` | The current token is the last significant token of the input. |
| `\G` | The match begins exactly where the previous one ended: a run that abuts, and stops at the first gap. |
| `\K` | Reports the match as beginning here. Everything before it is still required. |
| `@k A` | Anchors `A` to the k-th comma-delimited field. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\G \N' --text '1 2 x 3 4'
[0..1] "1"
[2..3] "2"

$ trex scan '"key" ":" \K \W' --text 'key: value key: other'
[5..10] "value"
[16..21] "other"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r"\G \N", "1 2 x 3 4"), ["1", "2"]);
assert_eq!(found(r#""key" ":" \K \W"#, "key: value key: other"), ["value", "other"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"\G \N").scan("1 2 x 3 4")]
['1', '2']
>>> [m.text for m in trex.Pattern(r'"key" ":" \K \W').scan("key: value key: other")]
['value', 'other']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\G \N' -InputObject '1 2 x 3 4' -Raw
1
2

PS> Select-TrexMatch '"key" ":" \K \W' -InputObject 'key: value key: other' -Raw
value
other
```
{{< /tab >}}
{{< /tabs >}}

## Lenses

A lens expands a structural shape into a token pattern.

| Lens | Shape |
|---|---|
| `@call` | An identifier followed by a balanced paren group. |
| `@block` | A balanced brace group. |
| `@nesting` | A balanced group of any bracket kind. |
| `@string` / `@number` / `@ident` | A quoted, numeric, or word token. |
| `@assignment` | An identifier immediately followed by `=`. |
| `@kv` | A word followed by `:` or `=` (a key/value head). |
| `@flag` | A `-` or `--` command-line flag. |
| `@list` | A comma-separated run. |
| `@range` | Two numbers joined by `..`, `-`, or `:`. |

The `#"..."` silhouette matches any token sequence by its class shape: `W` a word, `N` a
number, `.` any token, and any other character a literal. `#"W(N,N)"` matches a word followed
by a parenthesised pair of numbers.

## Axis predicates and anchors

These query a [property axis](../axes/) from inside a pattern. A token matches when the
predicate holds for the axis field over that token's span.

| Form | Meaning |
|---|---|
| `\M{>k}` / `\M{<k}` | The token's magnitude (order of magnitude) crosses `k`. |
| `\N{mag>k}` | A number atom intersected with a magnitude predicate. `\N{>k}` without `mag` compares the value ([typed value predicates](#typed-value-predicates)). |
| `\F{entropy>k}` / `\F{entropy<k}` | Pooled [spectral](../axes/spectral/) entropy crosses the threshold. |
| `\F{period=k}` / `\F{period}` | The dominant byte-period equals `k`, or any strong period is present. |
| `\F{texture:code}` / `:prose` / `:math` / `:data` | The pooled texture class matches. |
| `\F{onset}` | A spectral change-point is within the token's span. |
| `@seam` / `@seam:byte` / `@seam:super` | A zero-width anchor at a predictive-segmentation break: in the sequence of token kinds, in the bytes, or in the sequence of supertoken roles. `@seam:token` spells the default. The token and supertoken grains take every cut the reading finds, and the byte grain the cuts at least one standard deviation above the input's mean strength. No grain matches at the input's first unit. |
| `@seam>k` / `@seam:byte>=k` / `@seam:super>k` | Of the cuts the reading finds, one whose strength is more than `k` standard deviations above the input's mean strength, or at least `k` with `>=`. Bare `@seam:byte` is `@seam:byte>=1`. |
| `@nested>k` / `@nested>=k` | A zero-width anchor on tokens at least that many brackets deep. |
| `@ambiguous` / `@ambiguous:token` / `@ambiguous:super` | A zero-width anchor at a vantage-dependent (garden-path) point, at the named grain. A bare `@ambiguous` reads the bytes. |
| `@ambiguous>k` / `@ambiguous:token>=k` | A point whose disagreement is more than `k`, or at least `k` with `>=`, `k` running from 0 to 1. A bare anchor is `>=0.2`. |
| `@strain>90` / `@strain:byte>99` / `@strain:super>2.5b` | The unit's past pushes it away under the input's pair field: its mean potential against the units before it, in bits, above a percentile of the input's own readings or, with `b`, a value in bits. The grain names the unit: the token, its first byte, or the supertoken containing it. |
| `@bound<10` / `@bound:byte<1` / `@bound:super<=-1b` | A cut across which the input holds together least: the mean attraction over the pairs of units that straddle the cut before the unit, below a percentile of the input's readings or a value in bits per pair. At the supertoken grain it matches only at a token that opens its supertoken. The input's first unit has no cut before it, and neither anchor matches there. |
| `@kin("x")` / `@kin:byte("e")` / `@kin:super("f(x)")` | The unit is of `x`'s type, or of a type the pair field places in one gravity class with it. `x` is one byte at `:byte`, and otherwise names the first token or supertoken it forms. |
| `@novel` | A zero-width anchor on the first occurrence of a token's content (the echo axis). |
| `@echoed` | A zero-width anchor on content that recurs elsewhere in the input. |
| `@echo>k` `@echo=k` `@echo<k` `@echo!=k` | How many times the token's content occurs in the input, one for content that occurs once. Bare `@echo` is `@echoed`. |
| `@echo:nth=k` `@echo:nth>k` | Which occurrence this one is, counting from one. `nth=1` is `@novel`. |
| `@echo:nth=-1` `@echo:nth=-2` | The same, counting back from the last occurrence. |
| `@echo:period` `@echo:period=k` | The content recurs at a regular spacing, of `k` bytes. |
| `@order:asc` `@order:desc` | This timestamp is no earlier than the timestamp token before it in the stream, or no later. |
| `@shape:rare` `@shape:rare<5` `@shape:rare<1%` | This token's line has a rare template, lines being grouped by token-kind silhouette as `trex templates` groups them: one covering fewer lines than the mean template, or fewer than 5, or less than 1% of the lines with a template. |
| `@echoed:@other.log` `@novel:@other.log` | The token's content occurs somewhere in a second input, or nowhere in it, keyed exactly or at the rung an `(?orbit:G ...)` scope names. The second input is read and lexed once when the pattern is parsed, from the path written, or from bytes a Rust caller supplies under that name to `parser::parse_with_inputs`. |
| `@super` | A zero-width anchor on the first token of a [supertoken](../../explanation/architecture/#supertokens): a unit of the cut's partition, or of any layer the cut added over it (the rows of an image, the waves of a sample stream, the functions and prologues of code). |
| `@super:call` / `:assign` / `:kv` / `:list` / `:numeric` / `:plain` | The supertoken containing the token has that role. |
| `@super:silence` / `:clip` / `:steady` / `:moving` / `:wave` | A run of sample frames, or a wave, containing the token has that role, over a stream read through the `samples` cut. See [samples](#samples). |
| `@super:blank` / `:flat` / `:textured` / `:row` / `:patch` | A run of pixels or a row containing the token has that role, or, for `patch`, the token is a pixel, over an image read through the `pixels` cut. See [pixels](#pixels). |
| `@super:entry` / `:body` / `:exit` / `:pad` / `:data` / `:function` / `:prologue` | A basic block, a function or a prologue containing the token has that role, over code read through the `instructions` cut. See [instructions](#instructions). |
| `@super:cell` / `:row` / `:deleted` / `:orphan` / `:page` / `:subtree` / `:key` | A cell, a row, a row recovered from free space, an index entry whose row is missing, a page, a subtree of the b-tree or a run of index entries sharing a key containing the token has that role, over a database member read through the `rows` cut. `@super:row{idx_users_email=1}` reads a row's rank in the index of that name. See [databases](#databases). |
| `@super:silence{>1s}` / `@super:wave{period>=100f,fit>0.9}` / `@super:row{flatness>=6}` / `@super:patch{range<16}` / `@super:function{calls>=2,frame>=64}` | A body on a unit anchor: every clause holds for the unit's fold, a field of the role, an ordering and a value in the field's unit. A clause with no field reads the role's first, the length of a run, the period of a wave or the instructions of a block. The units are `f` (frames), `s` and `ms` (time), `Hz`, `px`, `dB` and `fs`, and a code unit's fields take none. See [samples](#samples), [pixels](#pixels) and [instructions](#instructions). |
| `@frame` | A zero-width anchor on the first sample of a frame of a sample stream: `@frame \{sample}{>0} \{sample}{<0}` is a stereo instant positive on the left and negative on the right. |
| `@row` | A zero-width anchor on the first pixel of a row of an image. |
| `@edge>k` / `@edge>=k` | A zero-width anchor on a pixel whose largest channel step from the pixel before it in its row passes `k`, 0 to 65535. A row's first pixel is not an edge. |

The echo anchors count a token's content against the whole input, before and after it, and count
punctuation and brackets not at all: those recur by grammar rather than by content, so the axis
leaves them unkeyed and no reading of it matches them. The rung at which they count is the one an
`(?orbit:G ...)` scope around them names, so `(?orbit:case @echo>5)` counts `Error` and `error`
as one piece of content. A scan builds one recurrence field per rung a pattern names.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@echo>2 \W' --text 'alpha beta alpha gamma alpha beta'
[0..5] "alpha"
[11..16] "alpha"
[23..28] "alpha"

$ trex scan '@echo:nth=-1 \W' --text 'alpha beta alpha gamma alpha beta'
[17..22] "gamma"
[23..28] "alpha"
[29..33] "beta"

$ trex scan '@super:call \W' --text 'x = 1 ; foo(a, b) ; y : 2'
[8..11] "foo"

$ trex scan '@seam:token \W' --text 'let x = 1 ; let y = 2 ; print x ; print y ;'
[4..5] "x"
[34..39] "print"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r"@echo>2 \W", "alpha beta alpha gamma alpha beta"), ["alpha", "alpha", "alpha"]);
assert_eq!(found(r"@echo:nth=-1 \W", "alpha beta alpha gamma alpha beta"), ["gamma", "alpha", "beta"]);
assert_eq!(found(r"@super:call \W", "x = 1 ; foo(a, b) ; y : 2"), ["foo"]);
assert_eq!(found(r"@seam:token \W", "let x = 1 ; let y = 2 ; print x ; print y ;"), ["x", "print"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r"@echo>2 \W").scan("alpha beta alpha gamma alpha beta")]
['alpha', 'alpha', 'alpha']
>>> [m.text for m in trex.Pattern(r"@echo:nth=-1 \W").scan("alpha beta alpha gamma alpha beta")]
['gamma', 'alpha', 'beta']
>>> [m.text for m in trex.Pattern(r"@super:call \W").scan("x = 1 ; foo(a, b) ; y : 2")]
['foo']
>>> [m.text for m in trex.Pattern(r"@seam:token \W").scan("let x = 1 ; let y = 2 ; print x ; print y ;")]
['x', 'print']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@echo>2 \W' -InputObject 'alpha beta alpha gamma alpha beta' -Raw
alpha
alpha
alpha

PS> Select-TrexMatch '@echo:nth=-1 \W' -InputObject 'alpha beta alpha gamma alpha beta' -Raw
gamma
alpha
beta

PS> Select-TrexMatch '@super:call \W' -InputObject 'x = 1 ; foo(a, b) ; y : 2' -Raw
foo

PS> Select-TrexMatch '@seam:token \W' -InputObject 'let x = 1 ; let y = 2 ; print x ; print y ;' -Raw
x
print
```
{{< /tab >}}
{{< /tabs >}}

A join reads a second input:

```console
$ cat billing.log
billing c91d ok
billing e5e5 ok
$ cat alerts.log
alert 10.0.0.201 scanned the subnet
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '@echoed:@billing.log \W' --text 'req fa3b start; req c91d start; req E5E5 end'
[20..24] "c91d"

$ trex scan '(?orbit:case @echoed:@billing.log \W)' --text 'req fa3b start; req c91d start; req E5E5 end'
[20..24] "c91d"
[36..40] "E5E5"

$ trex scan '@echoed:@alerts.log \I' --text 'login from 10.0.0.7 by bob'
no match

$ trex scan '(?orbit:subnet/24 @echoed:@alerts.log \I)' --text 'login from 10.0.0.7 by bob'
[11..19] "10.0.0.7"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let billing: &[u8] = b"billing c91d ok\nbilling e5e5 ok\n";
let alerts: &[u8] = b"alert 10.0.0.201 scanned the subnet\n";
let shapes = trex::ShapeSet::new();
let found = |pat: &str, text: &str| -> Vec<String> {
    let inputs = [("billing.log", billing), ("alerts.log", alerts)];
    let p = trex::parser::parse_with_inputs(pat, &shapes, &inputs).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
let requests = "req fa3b start; req c91d start; req E5E5 end";
assert_eq!(found(r"@echoed:@billing.log \W", requests), ["c91d"]);
assert_eq!(found(r"(?orbit:case @echoed:@billing.log \W)", requests), ["c91d", "E5E5"]);
assert_eq!(found(r"@echoed:@alerts.log \I", "login from 10.0.0.7 by bob"), [] as [&str; 0]);
assert_eq!(found(r"(?orbit:subnet/24 @echoed:@alerts.log \I)", "login from 10.0.0.7 by bob"), ["10.0.0.7"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> requests = "req fa3b start; req c91d start; req E5E5 end"
>>> [m.text for m in trex.Pattern(r"@echoed:@billing.log \W").scan(requests)]
['c91d']
>>> [m.text for m in trex.Pattern(r"(?orbit:case @echoed:@billing.log \W)").scan(requests)]
['c91d', 'E5E5']
>>> [m.text for m in trex.Pattern(r"(?orbit:subnet/24 @echoed:@alerts.log \I)").scan("login from 10.0.0.7 by bob")]
['10.0.0.7']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '@echoed:@billing.log \W' -InputObject 'req fa3b start; req c91d start; req E5E5 end' -Raw
c91d

PS> Select-TrexMatch '(?orbit:case @echoed:@billing.log \W)' -InputObject 'req fa3b start; req c91d start; req E5E5 end' -Raw
c91d
E5E5

PS> Select-TrexMatch '(?orbit:subnet/24 @echoed:@alerts.log \I)' -InputObject 'login from 10.0.0.7 by bob' -Raw
10.0.0.7
```
{{< /tab >}}
{{< /tabs >}}

### Thresholds read from the stream

A magnitude predicate can be relative to a [context](../axes/context/) the rolling context keeps
at every token, instead of a number written into the pattern. A signed delta makes it relative;
`:name` after the delta picks the context.

| Form | Meaning |
|---|---|
| `\N{>+1}` | The token is an order of magnitude above the mean of the window of tokens before it. |
| `\N{>+2s}` | The token is two of that window's standard deviations above its mean. |
| `\N{<-1}` | The token is an order of magnitude below the window's mean. |
| `\N{>+1:phase}` | The token is an order above the earlier values in its column of a periodic record. |
| `\N{>+1:regime}` | The token is an order above the tokens since the byte grain's last regime change. |
| `\N{>+1:echo}` / `\N{>+1:enclosing}` | The token is an order above its earlier occurrences, or above the heads of the brackets enclosing it. |
| `"key":k "=" \N{>+1:k}` | The value is an order above the values bound by `=` or `:` to earlier occurrences of the key in register `k`. |
| `@phase:k` | A zero-width anchor at column `k` of a periodic record, counted in significant tokens, no delimiter named. |
| `@phase:k/p` / `@phase:k#n` | Column `k` of the `p`-token period, or of the `n`-th strongest, where that period is live in the stream by the gate the strongest must clear. `#1` is the period in which plain `@phase:k` counts. Two periods of nearly one strength can trade ranks between slices of one input, so `#n` can name a different period on another slice where `/p` cannot. |

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '"latency":k "=" \N{>+1:k}' --text 'latency = 100 ; latency = 120 ; size = 5000000 ; latency = 90 ; latency = 12000 ;'
[64..79] "latency = 12000"  captures: k="latency"

$ trex scan '@phase:2 \N' --text 'a , 1 , x ; b , 2 , y ; c , 3 , z ; d , 4 , w ;'
[4..5] "1"
[16..17] "2"
[28..29] "3"
[40..41] "4"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = |pat: &str, text: &str| -> Vec<String> {
    let p = trex::parse(pat).expect("valid pattern");
    trex::scan(&p, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(found(r#""latency":k "=" \N{>+1:k}"#, "latency = 100 ; latency = 120 ; size = 5000000 ; latency = 90 ; latency = 12000 ;"), ["latency = 12000"]);
assert_eq!(found(r"@phase:2 \N", "a , 1 , x ; b , 2 , y ; c , 3 , z ; d , 4 , w ;"), ["1", "2", "3", "4"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [m.text for m in trex.Pattern(r'"latency":k "=" \N{>+1:k}').scan("latency = 100 ; latency = 120 ; size = 5000000 ; latency = 90 ; latency = 12000 ;")]
['latency = 12000']
>>> [m.text for m in trex.Pattern(r"@phase:2 \N").scan("a , 1 , x ; b , 2 , y ; c , 3 , z ; d , 4 , w ;")]
['1', '2', '3', '4']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '"latency":k "=" \N{>+1:k}' -InputObject 'latency = 100 ; latency = 120 ; size = 5000000 ; latency = 90 ; latency = 12000 ;' -Raw
latency = 12000

PS> Select-TrexMatch '@phase:2 \N' -InputObject 'a , 1 , x ; b , 2 , y ; c , 3 , z ; d , 4 , w ;' -Raw
1
2
3
4
```
{{< /tab >}}
{{< /tabs >}}

A context with nothing in it is not a baseline, so the first occurrence of a key and the first
token of a stream never match a relative form, and a sigma form needs a spread before it can
measure.

## Declared names and the library

`\{name}` resolves to a built-in kind, then a name declared in a pattern file, then the shipped
library, so a declaration shadows a library entry of its name and nothing may take a built-in's.
The declarations - shapes, kinds, sub-patterns, tests, fields and rules - and the seventy-five
entries of the shipped library are on the [pattern files](../pattern-files/) page.

## Rewrite accessors

In a rewrite template, `${name}` renders a capture, `${0}` the whole match, and `${1}`, `${2}`,
... a capture by position - the first, second, ... name the pattern binds, since a logical group
`(...)` binds nothing. `${name:acc}` (chained with `|`) transforms or slices a capture.
Accessors are the transforms `upper` / `lower`, the slices `trim` / `firstN` / `lastN` of any
capture, and the typed sub-field extractors that slice a captured atom by its known shape:

| Atom | Accessors |
|---|---|
| Any | `firstN` / `lastN`: the first or last N characters. |
| `\I` (IPv4) | `octetN` / `octetN-M` |
| `\I` (IPv6) | `groupN` / `groupN-M` |
| `\U` | `scheme` / `host` / `port` / `path` / `query` |
| `\E` | `user` / `domain` |
| `\V` | `major` / `minor` / `patch` |
| `\T` | `year` / `month` / `day` / `hour` / `minute` / `second` |
| `\L` | `dir` / `name` / `ext` |
| `\{qty}` `\{quantity}` `\Z` `\R` `\%` | `value` / `unit`, each as written. |

So `${ip:octet1-2}` keeps the first two IPv4 octets. Because the capture is a typed atom, the
slice is a lookup of a known shape, not a second match. The same accessors name what a
[redaction](../redaction/) keeps readable, where a slice is the byte range it locates rather than
the text it renders: keeping `card:last4` keeps the four characters `${card:last4}` would
render, in place. In a template `$$` is a dollar sign and `\n`, `\t` and `\\` are a
newline, a tab and a backslash; a report's template (`scan --format`) also writes the
match's position as `${path}`, `${line}`, `${col}`, `${start}` and `${end}`, and any reading
`--explain` computes for the match as `${@axis}` or `${@axis.piece}` - `${@kind}`, `${@guard}`,
`${@route}` and one per property axis. A rewrite's template takes neither: the bytes it splices
in replace the match, with no position and no explanation to read. The
[rewriting](../rewriting/) page has worked examples.

## Precedence

Tightest to loosest: atoms / classes / groups, with assertions and guards among them;
quantifiers (postfix, then the lazy `?` or possessive `+` suffix); binding suffix `:name`;
concatenation; choice (`|`, `||`, `|>`). An assertion or guard (`~"lit"`, `~(P)`, `~<(P)`,
`!~...`) is a zero-width item of a sequence like any atom, so `"x" ~("y") "y"` is three items
and a quantifier or binding written after one applies to it.

## What regex has and TREX spells differently

| Regex | TREX |
|---|---|
| `[a-z]` | `` `[a-z]` `` inside a token. |
| `[^\N]` | A token class. |
| `a\|b` | `\|`, with `\|\|` and `\|>` for the other two choices. |
| `\1` | `=name`; `=shape name` up to a symmetry; `=ip name` up to a representation; `=subnet name` up to a typed relation. |
| `(?i)` | `(?orbit:case ...)`, and `(?i)` inside a byte-pattern. |
| `(?=P)` `(?!P)` `(?<=P)` `(?<!P)` | `~(P)` `!~(P)` `~<(P)` `!~<(P)` |
| Nothing | `~>k{m,n}(P)` and `~#{m,n}(P)`: counting over a window and over a region. |
| `\b` | `\b` inside a byte-pattern, and `@seam`, a predictive boundary rather than a character-class edge. |
| `^` `$` `\A` `\z` `\G` `\K` | The same spellings, over significant tokens. |
| `(?>P)` `P*+` | The same spellings. |
| `$1` | `${1}` in a template. |
| `\p{L}` | The same spelling, inside a byte-pattern. |
| `[[:alpha:]]` | The same spelling, inside a byte-pattern. |
| `\x41` `\u0041` | `\x41` or `\x{41}` inside a byte-pattern, or the character itself, `A`. |
| `(?R)` recursion, `(?(c)a\|b)` conditionals, `(?&r)` subroutine calls | `\B(...)` as a primitive, and the grammar engine for the rest. Conditionals and subroutines are not in the language. |

A [raw search](#a-raw-search) takes regex's own spellings over the input's bytes, lookaround,
`\1` and `$` at a line's end among them.
