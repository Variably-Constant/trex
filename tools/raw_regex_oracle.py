"""Dump what Python's re finds for each raw search case, for the byte_search tests.

Each case is a TREX raw search, a byte-pattern matched anywhere in an input,
and an input. The pattern is spelled for re: TREX's ASCII escapes \\d \\w \\s
\\a \\l \\u \\h and the negations \\D \\W \\S as explicit classes, \\p{L} and
\\P{L} as re's letter class and its negation, \\z as \\Z, (?<name>...) as
(?P<name>...), \\x{H...} as the character itself, and a flag group at the
pattern's start merged with the flags m and s, which TREX has on by default.
(?-m) or (?-s) at the start becomes a scoped group over the rest, since re
takes a flag off only inside a group, and $ under (?-m) becomes \\Z, since
re's $ there also matches before a line feed that ends the input.

re reads the input as text, so its empty matches keep to character edges, as
a raw search's do. The matches are found one search at a time, each from
where the match before it ended, an empty match where that match ended
skipped and the search stepping one character past it, as a raw search
iterates: re's own finditer reports that empty match and then finds a longer
one from the same place.

Lines are tab-separated: the pattern's UTF-8 bytes in hex, the input's in
hex, then each match as START-END followed by /S-E for each group, /. for a
group the match did not take, every offset in bytes of the input's UTF-8
form.

A second file holds the searches the set engine runs: lookaround, references
to groups, atomic groups and possessive quantifiers, and loops that can run
empty. Its lines are the pattern, the input, the empty-loop reading the
search is built with, where a pattern's readings differ, then the soonest
end from each start as START:END, comma-separated, - where no start has one,
then each match as START-END~LONGEST with its groups as above. The ends come
from asking re for a match forced to end at each offset: the pattern, then a
lookahead for the rest of the input and its end, which the pattern's own
lookaheads read past unchanged, so an end is one a derivation the pattern
allows reaches. A lookbehind re refuses for varying in length is spelled as
the alternatives it means. Over inputs whose bytes past ASCII can be no part
of a character, re reads bytes, as a raw search reads those stray bytes.
Past the written cases, patterns drawn from a fixed seed nest every construct
in ways a list would not, each one re takes kept, over short drawn inputs,
each read the backtracking way.

A third file holds token patterns that run a byte-pattern. One kind wraps a raw
search in the atom \\{bytes:...}, alone or after and before a literal token, its
plain groups named so that they bind. re is asked for the reading that ends at
one of the offsets the token rules allow, by a lookahead counting the bytes left
to the input's end, and being a backtracking search it gives the reading a
pattern prefers among those; the rest of the line is the token rules themselves.
The other kind is a byte-pattern between backticks with named groups, read by
re.fullmatch over each token alone. The tokens are cut by TOKEN, a run of
letters or of whitespace, or one other character, and each line carries the cut,
which the test holds the lexer to. Its lines are the pattern, the input, the
tokens as START-END, comma-separated, then each match as START-END with its
groups as /NAME=START-END, /NAME=. for one it did not take.

    python tools/raw_regex_oracle.py                 # target/corpus/oracle/raw_regex/python_re.tsv, python_re_backtracking.tsv and python_re_token_bytes.tsv
    python tools/raw_regex_oracle.py --dir PATH      # a corpus elsewhere
    python tools/raw_regex_oracle.py --backtracking  # the second file alone
"""

from __future__ import annotations

import argparse
import random
import re
import sys
from pathlib import Path

from fetch_corpus import default_dir

PATTERNS = [
    "a", "ab|a", "a|ab", "a*", "a+?", "a??b", "(a|ab)(c|bcd)(d*)", "[a-c]+", "[^a-c]+", r"\d+", r"\w+@\w+\.com",
    "(?i)hello", "(?i:h)ello", r"^\w+", r"\w+$", r"(?-m)^\w+", r"(?-m)\w+$", r"\bfoo\b", r"\Bo+", ".", ".*", "(?-s).+",
    "x*", r"(\d+)-(\d+)?", r"(?<year>\d{4})-(?P<month>\d\d)", r"[\x{3b1}-\x{3c9}]+", r"\p{L}+", r"\P{L}+", "a{2,3}",
    "a{2,}?", "(a{0,2}){2}", "()", "(|a)+", r"\Aab", r"ab\z", r"[a-z]+?\d", "é+", "(?i)é", r"\W+", r"\S+\s",
    r"[\d\s]+", r"\h+", "(a+|b+)*c", "(?:ab)+?b", r"\n", r"\t+", r"[^\n]+", r"(?x) \d + \. \d+ # number",
    "(?x)[a b]+", "(?x)a[ ]b",
]

INPUTS = [
    "", "a", "ab", "abc", "abcd", "aaa", "baaa", "hello HELLO Hello", "foo foobar barfoo foo", "x1-2 y34- 5-", "on 2026-11-03",
    "αβγ abc", "café Éé", "a\nb\nc", "\n\n", "line one\nline two\n", "ab@cd.com x@y.com", "aabbbc",
    "3.14 and 2.71", "tab\t\tsep", "deadBEEF 0x1f", "aaab abab", "a b", "a  b ab",
]

# The searches the set engine runs whichever empty-loop reading names them,
# which answer them alike.
SET_ENGINE_PATTERNS = [
    # Lookahead.
    "a(?=b)", "a(?!b)", "(?=a)", "(?!a)", "(?=ab|ac)a", "(?=(a+))a", r"(?=(a+))\1b", "(?!(a))b", r"\w+(?=@)", r"\w+(?!\w)",
    r"\d+(?= and)", "(?=.*b)a", "(?!.*z)a+", r"(a)(?=\1)", r"(?=(a)|b)\w", r"(?:(?=a)|(?=b))\w", "a(?=b|$)", r"(?=\bfoo\b)\w+",
    "foo(?!bar)", r"(?=(\w))(?=(\w\w))\2", "(?=(?=a)a)a", r"(?=a(?!b))\w", r"(?!(?!a))\w", "(?=)", "(?!)", "x(?=)", "a(?!)",
    r"(?=(a))?\w", r"(?=(a)){2}\w", r"(?:(?=(a))a)+", r"(?:(?=(a))\w)+", "(?=a)*b", "(?=a){2}b", "(?!a)+b",
    # Lookbehind.
    "(?<=a)b", "(?<!a)b", "(?<=ab)c", "(?<=^)a", r"(?<=\b)\w", "(?<=(a))b", r"(?<=(a))b\1", r"(?<!a)\w+", r"(?<=\d)\.(?=\d)",
    "(?<=a|b)c", "(?<=ab|cd)e", "(?<=.)b", "(?<=[a-c])d", "(?<![a-c])d", r"(?<=\s)\w+", "(?<=é)a", "(?<=.)a", "(?<!.)a",
    "(?<=a(?=b))b", "(?<=(?<=a)b)c", "(?<!(?<!a)b)c", r"(a)(?<=\1)b", "(?<=(a)|(b))c", "(?<=)a", "(?<!)a",
    # Lookbehinds re takes spelled as their alternatives: see BEHIND_SPELLED.
    "(?<=a|bc)x", "(?<!a|bc)x", "(?<=a{1,2})b", "(?<=é|a)b", "(?<!é|a)b",
    # References.
    r"(a)\1", r"(\w)\1", r"(\w+) \1", r"(a|b)\1", r"(a)?\1b", r"(a)?b\1", r"(?:(a)|b)\1", r"(?P<x>\w)(?P=x)", r"(a*)\1", r"(a*)\1b",
    r"(a+)\1+", r"(a|ab)\1", r"(\w)(\w)\2\1", r"(a)(?i:\1)", r"(é)\1", "(.)\\1", r"(.+)\1", r"(a)|\1b", r"(?:(a)|\1b)+",
    r"(a)\g{1}", r"(?<x>a)\k<x>", r"(?<x>a)\k{x}", r"(a)\g{1}0", r"(\w+)(?= \1)", r"(\w)(?:\1)*", r"(a)\1{2}", r"(a|b)\1?c",
    r"(?i)(a)\1", r"(?i)(é)\1", r"(?i)(k)\1", r"(?i)(ß)\1", r"(?i:(a)\1)b", r"(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)\10",
    # Atomic groups and possessive quantifiers.
    "(?>a|ab)c", "(?>ab|a)c", "(?>a*)a", "(?>a*)b", "a*+a", "a*+b", "a++b", "a?+a", "a?+b", "a{1,2}+a", "(?:a|b)*+b",
    "(?>(a+))b", "(?>a(?=b)|a)b", "(?>a|ab)b?", r"(?>(a)|(b))\w", r"\w++@", r"(a++)\1", "(?>a+)+b", "(?>a+|b)*c", ".*+", ".*+a",
    "[ab]*+c", "(?>ab?)b", r"(a|ab)+?(?>b)", "(?>)", "(?>)a", r"(a+)(?>\1)", "(?:a+)++b", "(?>a+?)a", "(?>a??)a",
    # Together.
    r"(?=(\w+))\1:", r"(?<=(\w))\1", "(?>(\\w+))(?<=a)", r"\b(\w)(\w)?(\w)?\w?\3\2\1\b", r"^(?=.*\d)(?=.*[a-z]).+$",
    r"(?<![a-z])\d+(?![a-z])", "a+?(?=b)", ".+?(?=b)", r"(a+?)\1", r"(a+?)(?=\1)", "a*?(?!a)",
    # A colon after one of these is a colon.
    "(?<=k):k", "(?=k)k:k", "(?>k):k",
]

# Loops that can run empty, read the backtracking way, which is re's.
EMPTY_LOOP_PATTERNS = [
    "(a?|b)+", "(a?)*", "(|a)+", "(a|)+", "(?:a?|b)*c", "(a?){2,}b", "(a??)+b", "(a*)*", "(a*)+", "(?:(a)|b?)+", "(?:()|a)*",
    "(?:()|a)+", "(?:(a)|())*b", "(?:a|())*?b", "(|a){0,2}b", "(a?){0,3}", "(a?){1,3}b", "(?:a?)*?b", r"(a|\b)*", r"(\b|a)+",
    "(?:|a|b)*c", "(a*)*b", "(a*?)*b", "(?:a*?)+b", "(a?){3}", "(a??){2,3}", "(|a){2,}b", "((a?)*)*b", "((a?)+)+b", "((a?)|b)*c",
    "(?:(?=a)|a)*b", "(?:a?(?=b)|b)+", "(?>a?|b)+", r"(a?)(?:\1)*b", r"(?:(a)|\1)+b", r"(?=(a?)*)a", "(?:(?<=a)|a)*b", "(a*)*+b",
]

INPUTS_FOR_THE_SET_ENGINE = [
    "", "a", "b", "c", "ab", "ba", "aa", "aaa", "aab", "abb", "abc", "abab", "aabb", "xaay", "a b", "bx", "abx", "bcx", "cdx",
    "foo bar", "foo foobar", "aa bb", "ab ab", "abba", "abcba", "aXbXa", "a1b2", "12 and 34", "3.14", "me@host", "k:k", "abc:abc",
    "line one\nline two", "a\nb", "éa", "aé", "éb", "éé", "ééa", "aÉ", "αβ", "k\u212a", "\u212ak", "aA", "Aa", "aab aab", "ßẞ",
    "abcdefghijj", "abcd", "bcd", "acd", "cde", "abe", "ab0", "aa0", "zzaz",
]

# Searches over inputs whose bytes past ASCII can be no part of a character,
# lone continuation bytes and the bytes no form opens with, so that each is a
# stray byte, which re reads over bytes as a raw search does.
STRAY_PATTERNS = [
    ".(?=a)", r"(?<=\xFF)a", r"(?<!\xFF)a", "(?<=.)a", r"(?<![a-z])\xFF", r"(\xFF)\1", r"(.)\1", r"(?>\xFF+)a", r"\xFF++a", r"(?=(.))\1",
    r"[\x80-\xFF]++a", r"(?i)(\xFF)\1", r"(a|\xFF)\1", "(?>.|ab)b", r"(?<=\xFF\xFE)a", r"(?<=[\x80-\xFF])\w", r"\w+(?=\xFF)", r"(?=\xFF).",
    r"(.+)\1", r"(?>.*)\xFF", r".*+\xFF", r"(?!\xFF).", r"(a)?\xFF\1",
]

STRAY_INPUTS = [
    b"", b"\xff", b"a\xffb", b"\xff\xff", b"\xffa", b"\xff\xffa", b"\xff\xfe\xfd", b"aa\xff\xff", b"\x80a\x80", b"ab\xffab", b"\xc0\xc0a",
    b"\xff\xfea", b"\xbf\xbf\xbf", b"a\xff\xffb", b"\xf8ab", b"ab\xc1", b"\xff\xff\xff\xff",
]

# A lookbehind re refuses for varying in length, as re can spell it: the
# alternatives each hold, or none does.
BEHIND_SPELLED = {
    "(?<=a|bc)x": "(?:(?<=a)|(?<=bc))x",
    "(?<!a|bc)x": "(?<!a)(?<!bc)x",
    "(?<=a{1,2})b": "(?:(?<=a)|(?<=aa))b",
}

# TREX's escapes that re spells otherwise, as class members.
MEMBERS = {"d": "0-9", "w": "0-9A-Za-z_", "s": "\\t\\n\\x0c\\r ", "a": "A-Za-z", "l": "a-z", "u": "A-Z", "h": "0-9A-Fa-f"}
NEGATED = {"D": "0-9", "W": "0-9A-Za-z_", "S": "\\t\\n\\x0c\\r "}


def python_form(pattern: str) -> str:
    """`pattern`, a TREX raw search, as re spells it."""
    flags, body = python_parts(pattern)
    return f"(?{flags}){body}"


def python_parts(pattern: str) -> tuple[str, str]:
    """`pattern`, a TREX raw search, as re spells it: the flags set from the
    start, and the rest."""
    flags = "ms"
    scoped = ""
    lead = re.match(r"\(\?([a-zA-Z-]+)\)", pattern)
    if lead:
        on, _, off = lead.group(1).partition("-")
        flags += on
        scoped = "".join(f for f in off if f in "ms")
        pattern = pattern[lead.end():]
    out = []
    in_class = False
    k = 0
    while k < len(pattern):
        c = pattern[k]
        if c == "\\" and k + 1 < len(pattern):
            e = pattern[k + 1]
            k += 2
            if e in MEMBERS:
                out.append(MEMBERS[e] if in_class else f"[{MEMBERS[e]}]")
            elif e in NEGATED and not in_class:
                out.append(f"[^{NEGATED[e]}]")
            elif e == "p" and pattern.startswith("{L}", k):
                out.append(r"[^\W\d_]")
                k += 3
            elif e == "P" and pattern.startswith("{L}", k):
                out.append(r"[\W\d_]")
                k += 3
            elif e == "z":
                out.append(r"\Z")
            elif e == "x" and pattern.startswith("{", k):
                end = pattern.index("}", k)
                out.append(re.escape(chr(int(pattern[k + 1 : end], 16))))
                k = end + 1
            elif e == "g" and pattern.startswith("{", k):
                end = pattern.index("}", k)
                out.append(f"(?:\\{pattern[k + 1 : end]})")
                k = end + 1
            elif e == "k":
                end = pattern.index(">" if pattern[k] == "<" else "}", k)
                out.append(f"(?P={pattern[k + 1 : end]})")
                k = end + 1
            else:
                out.append("\\" + e)
            continue
        if pattern.startswith("(?<", k) and not pattern.startswith(("(?<=", "(?<!"), k):
            out.append("(?P<")
            k += 3
            continue
        if c == "[" and not in_class:
            in_class = True
        elif c == "]" and in_class:
            in_class = False
        elif c == "$" and not in_class and "m" in scoped:
            # Under (?-m) TREX's $ is the input's end alone, where re's $
            # also matches before a line feed that ends the input.
            out.append(r"\Z")
            k += 1
            continue
        out.append(c)
        k += 1
    body = "".join(out)
    if scoped:
        body = f"(?-{scoped}:{body})"
    return flags, body


def byte_offsets(text: str) -> list[int]:
    """The byte offset of each character offset of `text`, one past its end included."""
    offsets = [0]
    for c in text:
        offsets.append(offsets[-1] + len(c.encode("utf-8")))
    return offsets


def matches(compiled: re.Pattern, text: str | bytes) -> list[re.Match]:
    """re's matches over `text` found as a raw search iterates: each search
    from where the match before it ended, an empty match where that match
    ended skipped and the search stepping one character past it, as the
    regex crate iterates. re's own finditer steps differently after an empty
    match, finding a longer match from the same place."""
    found: list[re.Match] = []
    at, last_end = 0, None
    while at <= len(text):
        m = compiled.search(text, at)
        if m is None:
            break
        if m.start() == m.end() and m.end() == last_end:
            at = m.end() + 1
            continue
        found.append(m)
        at = last_end = m.end()
    return found


def dump_line(pattern: str, text: str) -> str:
    compiled = re.compile(python_form(pattern))
    at = byte_offsets(text)
    found = []
    for m in matches(compiled, text):
        groups = "".join(f"/{at[m.start(g)]}-{at[m.end(g)]}" if m.start(g) >= 0 else "/." for g in range(1, compiled.groups + 1))
        found.append(f"{at[m.start()]}-{at[m.end()]}{groups}")
    return "\t".join([pattern.encode("utf-8").hex(), text.encode("utf-8").hex(), *found])


def compiled_for(source: str, text: str | bytes) -> re.Pattern:
    """`source` compiled for `text`: over bytes as a bytes pattern."""
    return re.compile(source.encode("ascii") if isinstance(text, bytes) else source)


def forced_end(flags: str, body: str, rest: str | bytes) -> re.Pattern:
    """The pattern with a lookahead for `rest` and the input's end after it."""
    head = f"(?{flags})(?:{body})(?="
    if isinstance(rest, bytes):
        return re.compile(head.encode("ascii") + re.escape(rest) + rb"\Z)")
    return re.compile(f"{head}{re.escape(rest)}\\Z)")


def ends_from(flags: str, body: str, text: str | bytes) -> list[list[int]]:
    """For each offset of `text`, the ends a match from it can have, by
    asking re for a match forced to end at each offset."""
    ends: list[list[int]] = [[] for _ in range(len(text) + 1)]
    for end in range(len(text) + 1):
        forced = forced_end(flags, body, text[end:])
        for start in range(end + 1):
            if forced.match(text, start):
                ends[start].append(end)
    return ends


def dump_backtracking_line(pattern: str, text: str | bytes, reading: str) -> str:
    flags, body = python_parts(BEHIND_SPELLED.get(pattern, pattern))
    compiled = compiled_for(f"(?{flags}){body}", text)
    raw = text if isinstance(text, bytes) else text.encode("utf-8")
    at = list(range(len(text) + 1)) if isinstance(text, bytes) else byte_offsets(text)
    ends = ends_from(flags, body, text)
    soonest = ",".join(f"{at[start]}:{at[held[0]]}" for start, held in enumerate(ends) if held)
    found = []
    for m in matches(compiled, text):
        groups = "".join(f"/{at[m.start(g)]}-{at[m.end(g)]}" if m.start(g) >= 0 else "/." for g in range(1, compiled.groups + 1))
        found.append(f"{at[m.start()]}-{at[m.end()]}~{at[ends[m.start()][-1]]}{groups}")
    return "\t".join([pattern.encode("utf-8").hex(), raw.hex(), reading, soonest or "-", *found])


class Drawn:
    """One pattern as it is drawn: its groups, and those closed so far, which
    a reference may name and re takes, and `wide`, how it spells the one
    literal past ASCII it draws."""

    def __init__(self, rng: random.Random, wide: str) -> None:
        self.rng = rng
        self.wide = wide
        self.groups = 0
        self.closed: list[int] = []

    def alternatives(self, depth: int) -> str:
        count = self.rng.choices([1, 2, 3], weights=[7, 2, 1])[0]
        return "|".join(self.sequence(depth) for _ in range(count))

    def sequence(self, depth: int) -> str:
        return "".join(self.item(depth) for _ in range(self.rng.choice([0, 1, 1, 2, 2, 3])))

    def item(self, depth: int) -> str:
        atom = self.atom(depth)
        if self.rng.random() > 0.4:
            return atom
        count = self.rng.choice(["*", "+", "?", "{2}", "{0,2}", "{1,2}", "{2,}"])
        suffix = self.rng.choices(["", "?", "+"], weights=[3, 1, 1])[0]
        # re holds each required run of x{m,n}+ apart, where its docs, Perl and
        # PCRE2 read (?>x{m,n}), as a raw search does, so these cases hold no
        # possessive count requiring two runs or more.
        if count.startswith("{2") and suffix == "+":
            suffix = ""
        return atom + count + suffix

    def atom(self, depth: int) -> str:
        kinds = ["literal"] * 6 + ["class"] * 2 + ["zero"]
        if self.closed:
            kinds += ["reference"] * 2
        if depth > 0:
            kinds += ["group"] * 3 + ["plain"] * 2 + ["ahead"] * 2 + ["atomic"] * 2 + ["behind"] * 2
        kind = self.rng.choice(kinds)
        if kind == "literal":
            return self.rng.choice([*"aaabbbcc", self.wide])
        if kind == "class":
            return self.rng.choice([".", "[ab]", "[^a]", r"\w", r"\s", f"[a{self.wide}]"])
        if kind == "zero":
            return self.rng.choice([r"\b", r"\B", "^", "$"])
        if kind == "reference":
            return f"\\{self.rng.choice(self.closed)}"
        if kind == "group":
            self.groups += 1
            number = self.groups
            body = self.alternatives(depth - 1)
            self.closed.append(number)
            return f"({body})"
        if kind == "plain":
            return f"(?:{self.alternatives(depth - 1)})"
        if kind == "ahead":
            return f"(?{self.rng.choice('=!')}{self.alternatives(depth - 1)})"
        if kind == "atomic":
            return f"(?>{self.alternatives(depth - 1)})"
        body = self.rng.choice(["a", "b", "ab", "a|b", "ab|cd", ".", "[ab]c", "(a)", "(a)|(b)", "a(?=b)", r"\ba", self.wide, f"{self.wide}|a", "(.)"])
        if "(" in body and body != "a(?=b)":
            # Each group of the body takes the next number.
            for _ in range(body.count("(")):
                self.groups += 1
                self.closed.append(self.groups)
        return f"(?<{self.rng.choice('=!')}{body})"


def drawn_cases(
    patterns: int,
    inputs: int,
    seed: int = 365,
    depth: int = 3,
    length: int = 8,
    wide: str = "é",
    alphabet: str | bytes = "aaabbc \nAé",
) -> list[tuple[str, str | bytes]]:
    """`patterns` patterns re takes, drawn from `seed` and nesting to `depth`,
    each over `inputs` inputs of fewer than `length` of `alphabet`'s letters,
    bytes for the stray bytes `wide` spells and str for a character."""
    rng = random.Random(seed)
    cases: list[tuple[str, str | bytes]] = []
    drawn = 0
    while drawn < patterns:
        flags = rng.choices(["", "(?i)", "(?-m)", "(?-s)"], weights=[12, 2, 1, 1])[0]
        pattern = flags + Drawn(rng, wide).alternatives(depth)
        try:
            compiled_for(python_form(pattern), alphabet)
        except re.error:
            continue
        drawn += 1
        # re before 3.14 reads \B as holding nowhere in an empty input.
        shortest = 1 if r"\B" in pattern else 0
        for _ in range(inputs):
            letters = rng.choices(alphabet, k=rng.randrange(shortest, length))
            cases.append((pattern, bytes(letters) if isinstance(alphabet, bytes) else "".join(letters)))
    return cases


# A token: a run of letters, a run of whitespace, or one other character.
TOKEN = re.compile(r"[a-zé]+|\s+|[^a-zé\s]")

TOKEN_INPUTS = [
    "a", "b", "ab", "abc", "aaa", "a b", "a  b", "ab ab", "a,b", "a, b", "a ,b", "a - b", "aa bb", "b a", "a b c", "a\nb", "a\n\nb",
    " a", "a ", "  a  b  ", "foo bar", "foo, bar", "é a", "a é", "-", "a -", ", a b", "bab aab",
    "a a a", "a b a b", "b b a", "a,a,b", "a a b b", "a  - b", "b - a - b", "a, b, a", "a\nb\na\nb", "a b\n",
]

# The literal tokens a span is written between: none, one or both.
SPAN_FORMS = [("", ""), ("a", ""), ("", "b"), ("a", "b")]

# Patterns whose readings end at several token edges, so that what follows the
# span picks among them, and that open or end on whitespace.
SPAN_BODIES = [
    ".*", ".*?", ".+", ".+?", "a.*", "a.*?", "a.*b", "a.*?b", ".*a", ".*?a", "a|a b", "a b|a", "a b|a b a|a", r"\s+", r"\s*", r"\s*?",
    r"\s+b", r"\s*b", r"\s*?b", r"a\s+", r"a\s*", r"a\s*?", r"\s+a\s+", "[a-z ]+", "[a-z ]+?", "[^,]+", "[^,]*", "[^,]*?", ",?", ",*",
    r",\s*", r"\s*,\s*", r"\s*-\s*", r"\s+-\s+", r"(a+)\s+(b+)", r"(\w+)\s+\1", r"(\w+)(?:\s+\1)*", "(?=a).*", "(?!b).*", "(?=a).*?", "(?<=a).*",
    "(?<!a).*", ".*(?=b)", ".*(?!b)", ".*?(?=b)", ".*(?<=a)", r"\b.*?\b", r"\b.*\b", r"(?>a+)\s", "(?>.*)", r"a++\s*", r"(?>a|a b)\s*", "(a|b)+", "(a|b| )+",
    "(a|b| )+?", r"(?:a|b|\s)*", r"(?:a|b|\s)*?", r"(\s)|(a)", r"(\s*)(a?)", r"(a?)(\s*)", r"(a)?(\s)?(b)?", r"^.*", r".*$", r"^.*$", r"(?-s).*", r"(?-s).+?",
    r"(?-m)^.*", r"(?-m).*$", r"\A.*", r".*\z", r"\s*\z", r"\A\s*",
]

# Byte-patterns between backticks, over the words in TOKEN_WORDS.
TOKEN_BODIES = [
    "(?<x>a)", "(?<x>a)b", "a(?<x>b)", "(?<x>a|ab)(?<y>b?c)", "(?<x>ab|a)(?<y>b?c)", "(?<x>a+)(?<y>a*)", "(?<x>a+?)(?<y>a*)",
    "(?<x>a*)(?<y>a+)", "(?P<x>a)(b)", "(?<x>(?<y>a)b)", "(?:(?<x>a)|(?<y>b))+", "(?<x>.)+", "(?<x>[ab])*c", r"(?<x>\w+)",
    "(?i)(?<x>A)b", "(?<x>é)a?", "(?<x>.)é?", "(a)(?<x>b)?", "(?<x>a)?(?<y>b)?", "(?<x>a|b)(?<y>a|b)", "(?<x>a{1,2})(?<y>a{1,2})",
    "(?<x>a|aa)+", "(?<x>a)|(?<y>b)", "(?:ab)+(?<x>a?)", r"\b(?<x>a+)\b", r"(?<x>a)\B",
]

# Loops that can run empty, read the backtracking way, which is re's.
TOKEN_EMPTY_LOOPS = ["(?<x>a|)+", "(?<x>a?)*", "(?<x>|a)+b?", "(?:(?<x>a)|b?)+", "(?<x>a*)*", "(?<x>a*)+"]

TOKEN_WORDS = ["a", "b", "ab", "ba", "aa", "abc", "aab", "abb", "aaa", "abab", "aabb", "é", "aé", "éa"]


def named(pattern: str) -> str:
    """`pattern` with each plain group named `g` and its number, so that it
    binds in a token pattern as it captures in a raw search."""
    out: list[str] = []
    in_class = False
    number = 0
    k = 0
    while k < len(pattern):
        c = pattern[k]
        if c == "\\":
            out.append(pattern[k : k + 2])
            k += 2
            continue
        if c == "[" and not in_class:
            in_class = True
        elif c == "]" and in_class:
            in_class = False
        elif c == "(" and not in_class and not pattern.startswith("(?", k):
            number += 1
            out.append(f"(?<g{number}>")
            k += 1
            continue
        out.append(c)
        k += 1
    return "".join(out)


class Tokens:
    """`text` cut by TOKEN, and what the token rules read of the cut."""

    def __init__(self, text: str) -> None:
        self.text = text
        self.spans = [m.span() for m in TOKEN.finditer(text)]
        self.at = byte_offsets(text)

    def space(self, i: int) -> bool:
        return self.text[self.spans[i][0]].isspace()

    def skip(self, i: int) -> int:
        """The first token at `i` or after it that is not whitespace."""
        while i < len(self.spans) and self.space(i):
            i += 1
        return i

    def landing(self, end: int) -> int:
        """The first token starting at `end` or after it."""
        return next((i for i, (start, _) in enumerate(self.spans) if start >= end), len(self.spans))

    def past(self, i: int, literal: str) -> int | None:
        """Where `literal`, none if it is empty, leaves off from token `i`:
        past the next significant token, where that is the literal."""
        if not literal:
            return i
        p = self.skip(i)
        if p < len(self.spans) and self.text[slice(*self.spans[p])] == literal:
            return p + 1
        return None

    def cut(self) -> str:
        return ",".join(f"{self.at[s]}-{self.at[e]}" for s, e in self.spans)

    def bound(self, m: re.Match, shift: int = 0) -> str:
        """Each named group of `m`, its offsets `shift` characters on."""
        out = []
        for name in sorted(m.re.groupindex):
            start, end = m.span(name)
            out.append(f"/{name}=." if start < 0 else f"/{name}={self.at[start + shift]}-{self.at[end + shift]}")
        return "".join(out)


def best_span(flags: str, body: str, pre: str, post: str, t: Tokens, anchor: int) -> tuple[int, re.Match] | None:
    """The attempt anchored at token `anchor`, of `pre`, a span and `post`:
    the token the reading it prefers leaves off at, and re's reading of the
    span. A span starts on the whitespace at its position, then on the next
    significant token; an empty reading stays where it is; and an attempt
    anchored on whitespace holds only the readings that take bytes from that
    token's first byte and those that take nothing at all. A preferred reading
    that takes nothing at all is no match."""
    if pre and t.text[slice(*t.spans[anchor])] != pre:
        return None
    pos = anchor + 1 if pre else anchor
    on_space = t.space(anchor) and not pre
    firsts = [pos, t.skip(pos)] if pos < len(t.spans) and t.space(pos) else [pos]
    for first in firsts:
        start = t.spans[first][0] if first < len(t.spans) else len(t.text)
        left: dict[int, int] = {}
        for end in {start, *(e for _, e in t.spans if e > start)}:
            after = t.past(pos if end == start else t.landing(end), post)
            if after is None or (on_space and after != anchor and (first != anchor or end == start)):
                continue
            left[end] = after
        if not left:
            continue
        rests = "|".join(f"[\\s\\S]{{{len(t.text) - end}}}" for end in sorted(left))
        m = re.compile(f"(?{flags})(?:{body})(?=(?:{rests})\\Z)").match(t.text, start)
        if m is not None:
            return None if left[m.end()] == anchor else (left[m.end()], m)
    return None


def dump_span_line(body: str, pre: str, post: str, text: str, reading: str) -> str:
    bound = named(body)
    flags, spelled = python_parts(named(BEHIND_SPELLED.get(body, body)))
    atom = "\\{bytes:" + bound + "}"
    source = " ".join(part for part in (f'"{pre}"' if pre else "", atom, f'"{post}"' if post else "") if part)
    if reading == "perl":
        source = "(?empty:perl)" + source
    t = Tokens(text)
    found = []
    i = 0
    while i < len(t.spans):
        anchor = t.skip(i) if pre else i
        if anchor >= len(t.spans):
            break
        best = best_span(flags, spelled, pre, post, t, anchor)
        if best is None:
            i = anchor + 1
            continue
        after, m = best
        found.append(f"{t.at[t.spans[anchor][0]]}-{t.at[t.spans[after - 1][1]]}{t.bound(m)}")
        i = after
    return "\t".join([source.encode("utf-8").hex(), text.encode("utf-8").hex(), t.cut(), *found])


def dump_token_line(body: str, text: str, reading: str) -> str:
    flags, spelled = python_parts(body)
    compiled = re.compile(f"(?{flags}){spelled}")
    source = ("(?empty:perl)" if reading == "perl" else "") + f"`{body}`"
    t = Tokens(text)
    found = []
    for i, (start, end) in enumerate(t.spans):
        m = None if t.space(i) else compiled.fullmatch(text[start:end])
        if m is not None:
            found.append(f"{t.at[start]}-{t.at[end]}{t.bound(m, start)}")
    return "\t".join([source.encode("utf-8").hex(), text.encode("utf-8").hex(), t.cut(), *found])


def drawn_token_body(rng: random.Random, depth: int, names: list[str]) -> str:
    """A byte-pattern a token reads, its groups named onto `names`."""

    def item() -> str:
        if depth > 0 and rng.random() < 0.5:
            inner = drawn_token_body(rng, depth - 1, names)
            kind = rng.choice(["named", "named", "plain", "quiet"])
            if kind == "named":
                names.append(f"n{len(names)}")
                atom = f"(?<{names[-1]}>{inner})"
            else:
                atom = f"({inner})" if kind == "plain" else f"(?:{inner})"
        else:
            atom = rng.choice([*"aaabbc", ".", "[ab]", "[^a]", r"\w", "é"])
        if rng.random() < 0.4:
            return atom + rng.choice(["*", "+", "?", "{1,2}"]) + rng.choice(["", "?"])
        return atom

    return "|".join("".join(item() for _ in range(rng.choice([1, 2, 2, 3]))) for _ in range(rng.choice([1, 1, 2])))


def write_token_bytes(root: Path) -> int:
    out = root / "oracle" / "raw_regex"
    out.mkdir(parents=True, exist_ok=True)
    lines = []
    plain = [p for p in PATTERNS if "#" not in p]
    for body, reading in [(p, "perl") for p in plain + EMPTY_LOOP_PATTERNS] + [(p, "default") for p in SET_ENGINE_PATTERNS + SPAN_BODIES]:
        lines += [dump_span_line(body, pre, post, text, reading) for text in TOKEN_INPUTS for pre, post in SPAN_FORMS]
    # A span takes a pattern, so an empty one drawn is left out.
    for body, text in drawn_cases(300, 4, 367, alphabet="aaabb ,\né"):
        if body:
            lines += [dump_span_line(body, pre, post, text, "perl") for pre, post in SPAN_FORMS]
    words = " ".join(TOKEN_WORDS)
    lines += [dump_token_line(body, words, "default") for body in TOKEN_BODIES]
    lines += [dump_token_line(body, words, "perl") for body in TOKEN_EMPTY_LOOPS]
    rng = random.Random(368)
    drawn = 0
    while drawn < 500:
        names: list[str] = []
        body = drawn_token_body(rng, 3, names)
        if not names or "|" in body and any(name not in body for name in names):
            continue
        drawn += 1
        lines.append(dump_token_line(body, words, "perl"))
    path = out / "python_re_token_bytes.tsv"
    path.write_text("".join(line + "\n" for line in lines), encoding="utf-8")
    print(f"raw regex oracle {path}: {len(lines)} cases by Python {sys.version.split()[0]}")
    return len(lines)


def write_backtracking(root: Path) -> int:
    out = root / "oracle" / "raw_regex"
    out.mkdir(parents=True, exist_ok=True)
    cases = [(p, "default") for p in SET_ENGINE_PATTERNS] + [(p, "perl") for p in EMPTY_LOOP_PATTERNS]
    lines = [dump_backtracking_line(p, t, reading) for p, reading in cases for t in INPUTS_FOR_THE_SET_ENGINE]
    lines += [dump_backtracking_line(p, t, "default") for p in STRAY_PATTERNS for t in STRAY_INPUTS]
    lines += [dump_backtracking_line(p, t, "perl") for p, t in drawn_cases(1500, 6)]
    lines += [dump_backtracking_line(p, t, "perl") for p, t in drawn_cases(500, 6, 366, wide=r"\xFF", alphabet=b"aaabbc \nA\xff\xfe")]
    path = out / "python_re_backtracking.tsv"
    path.write_text("".join(line + "\n" for line in lines), encoding="utf-8")
    print(f"raw regex oracle {path}: {len(lines)} cases by Python {sys.version.split()[0]}")
    return len(lines)


def write_all(root: Path) -> int:
    out = root / "oracle" / "raw_regex"
    out.mkdir(parents=True, exist_ok=True)
    lines = [dump_line(p, t) for p in PATTERNS for t in INPUTS]
    path = out / "python_re.tsv"
    path.write_text("".join(line + "\n" for line in lines), encoding="utf-8")
    print(f"raw regex oracle {path}: {len(lines)} cases by Python {sys.version.split()[0]}")
    return len(lines) + write_backtracking(root) + write_token_bytes(root)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    parser.add_argument("--backtracking", action="store_true", help="write the set engine's cases alone")
    parser.add_argument("--token-bytes", action="store_true", help="write the token patterns' cases alone")
    args = parser.parse_args(argv)
    if args.backtracking:
        write_backtracking(args.dir)
    elif args.token_bytes:
        write_token_bytes(args.dir)
    else:
        write_all(args.dir)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
