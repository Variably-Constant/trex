"""The parts of a value that a redaction leaves readable and a template writes."""

import re
import warnings

import pytest

import trex

TEXT = "Jürgen Köhler paid 7 times with 4111 1111 1111 1111 from ann@example.com\n"


@pytest.mark.parametrize(
    ("pattern", "part", "says"),
    [
        (r"\{creditcard}:v", "host", "kind creditcard, which has no part `host`"),
        (r"\E:v", "octet1", "its parts are user, domain"),
        (r"\N:v", "major", "kind number"),
    ],
)
def test_a_part_that_the_kind_does_not_have_is_refused(pattern, part, says, tmp_path):
    compiled = trex.Pattern(pattern)
    match = compiled.find(TEXT)
    assert match is not None
    path = tmp_path / "people.txt"
    path.write_text(TEXT, encoding="utf-8")
    keep, template = f"v:{part}", f"<${{v:{part}}}>"
    calls = [
        lambda: compiled.redact(TEXT, keep=keep),
        lambda: compiled.redact_file(path, keep=keep),
        lambda: compiled.redact_diff(path, keep=keep),
        lambda: compiled.rewrite(template, TEXT),
        lambda: compiled.rewrite_file(template, path),
        lambda: compiled.count_by(template, TEXT),
        lambda: match.format(template, TEXT),
    ]
    for call in calls:
        with pytest.raises(ValueError, match=re.escape(says)):
            call()
    assert path.read_text(encoding="utf-8") == TEXT


def test_a_value_without_the_kept_part_is_masked_and_named(tmp_path):
    either = trex.Pattern(r"(\E | \N):v")
    text = "ann@example.com 4111\n"
    says = "keep=v:domain: a value does not have this part, so all of the value is masked"
    with pytest.warns(trex.TrexWarning, match=re.escape(says)):
        assert either.redact(text, keep="v:domain") == "****example.com ****\n"

    path = tmp_path / "log.txt"
    path.write_text(text, encoding="utf-8")
    with pytest.warns(trex.TrexWarning, match=re.escape(says)):
        assert either.redact_file(path, keep="v:domain") == 2
    assert path.read_text(encoding="utf-8") == "****example.com ****\n"

    with warnings.catch_warnings():
        warnings.simplefilter("error")
        assert either.redact("ann@example.com", keep="v:domain") == "****example.com"


def test_a_shape_mask_leaves_no_letter_and_no_digit_of_the_text():
    name = trex.Pattern(r"\W:first \W:last")
    assert name.redact("Jürgen Köhler", mask="shape") == "aaaaaa aaaaaa"
    assert trex.Pattern(r"\N:n").redact("7 times", mask="shape") == "0 times"


def test_a_template_writes_letters_of_every_script():
    mail = trex.Pattern(r"\E:to")
    assert mail.rewrite("für ${to:user} → 李雷", "ann@example.com") == "für ann → 李雷"
    match = mail.find("ann@example.com")
    assert match is not None
    assert match.format("Köln ${to:user}", "ann@example.com") == "Köln ann"
