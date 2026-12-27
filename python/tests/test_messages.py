"""What trex says about a mistake and about a value it cannot give: the place,
what is wrong there, and what to write."""

import pytest

import trex

FOR_A_REGULAR_EXPRESSION = (
    "\nThis is read as a TREX pattern; for a regular expression, give bytes=True or write it /PATTERN/"
)


def error_of(call):
    """The words of the `ValueError` that `call` raises."""
    with pytest.raises(ValueError) as refused:
        call()
    return str(refused.value)


@pytest.mark.parametrize(
    ("pattern", "message"),
    [
        (r"\W =who", r'3: no text is saved as who before =who; save one with :who, as in \W:who; for the character, write "="'),
        (r"\{emial}", r"2: unknown name \{emial}; did you mean \{email}?"),
        (r"\{bookshelf}", r"2: unknown name \{bookshelf}; TREX has no kind or unit of this name, and nothing declares one"),
        (r"\{number:x", r"10: expected '}' to close the name, as in \{ip}"),
        (r"\R{>1s", "6: expected '}' to close the condition"),
        (r"\R{>1000}", '3: "1000" is not a duration; write the unit: 500ms, 2s, 3h20m'),
        ("a{3,1}", "1: the count {3,1} has its numbers in the wrong order; write {1,3}"),
        ('"a', "2: expected '\"' to close the text"),
        ('"a" (', "5: expected ')'"),
    ],
)
def test_a_mistake_in_a_trex_pattern_has_its_place_and_what_to_write(pattern, message):
    assert error_of(lambda: trex.Pattern(pattern, tokens=True)) == f"pattern error at byte {message}"


@pytest.mark.parametrize("pattern", [r"\W =who", r"\{emial}", r"\{qty>1min}", "@shpe:rare"])
def test_a_mistyped_trex_pattern_names_the_argument_for_a_regular_expression(pattern):
    as_tokens = error_of(lambda: trex.Pattern(pattern, tokens=True))
    assert error_of(lambda: trex.Pattern(pattern)) == as_tokens + FOR_A_REGULAR_EXPRESSION
    assert trex.Pattern(pattern, bytes=True).reading == "bytes"


def test_a_library_takes_no_regular_expression_so_its_error_names_none(tmp_path):
    library = tmp_path / "support.trex"
    library.write_text('kind ticket = "OPS" "-" \\N\n', encoding="utf-8")
    message = error_of(lambda: trex.Pattern(r"\{tiket}", str(library)))
    assert message == r"pattern error at byte 2: unknown name \{tiket}; did you mean \{ticket}?"


@pytest.mark.parametrize("pattern", ["(a", "[a", "a{3,1}", r"\R{>1s"])
def test_a_mistake_in_both_kinds_of_pattern_has_one_message(pattern):
    message = error_of(lambda: trex.Pattern(pattern))
    assert message.count("pattern error at byte") == 1
    assert "read as" not in message


@pytest.mark.parametrize("text", ["=x", "x =y", "timeout =high"])
def test_a_text_with_an_equals_sign_is_searched_as_it_is(text):
    pattern = trex.Pattern(text)
    assert pattern.reading == "bytes"
    assert [m.text for m in pattern.scan(f"a {text} b")] == [text]


def test_one_example_is_too_few_to_infer_a_pattern():
    assert error_of(lambda: trex.infer(["order 4413 failed"])) == "inference needs at least two examples; 1 given"


def test_an_aggregate_a_kind_does_not_have_names_the_kinds_that_have_it():
    at = trex.Pattern(r"\T:at")
    assert error_of(lambda: at.group_by("all", "2026-10-08T09:00:01Z", sum="at")) == (
        "sum= over at is not possible: its kind is timestamp, and adding one is not defined. Numeric kinds are number, "
        "bytesize, duration, money, percent, quantity, and the samples and values of other file formats"
    )
    size = trex.Pattern(r"\{qty}:size")
    assert error_of(lambda: size.group_by("all", "5 kg 80MB", sum="size")).startswith(
        "sum= over size is not possible: it can have values of several kinds, as a run of tokens, an alternation, a "
        r"class such as \{qty}"
    )


def test_quantities_of_two_families_have_no_aggregate_and_a_warning_says_why():
    amount = trex.Pattern(r"\W:k \{quantity}:v")
    with pytest.warns(trex.TrexWarning) as said:
        both, mass = amount.group_by(
            "${k}", "a 5 kg a 3 GHz b 2 kg", sum="v", avg="v", min="v", max="v", percentiles={"v": 50}
        )
    assert [both.sum, both.avg, both.min, both.max] == [{"v": None}] * 4
    assert both.percentiles == {"v": {50: None}}
    assert (both.key, both.count, mass.key, mass.count, mass.sum) == ("a", 2, "b", 1, {"v": 2000})
    why = (
        "has no value for 1 of 2 keys: 'a' has quantities of different families, as mass and frequency; "
        "add {family:mass} to the pattern to use one family"
    )
    columns = ["sum= over v", "avg= over v", "min= over v", "max= over v", "percentiles= 50 of v"]
    assert [str(warning.message) for warning in said] == [f"{column} {why}" for column in columns]


def test_a_warning_can_have_a_nul_byte():
    amount = trex.Pattern(r"\{quantity}:v")
    with pytest.warns(trex.TrexWarning) as said:
        amount.group_by("a\0b", "5 kg and 3 GHz", sum="v")
    assert str(said[0].message).startswith("sum= over v has no value: 'a\0b' has quantities of different families")
