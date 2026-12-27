"""A file inside an archive, the text in a compressed file and a part of a
program or a database, read by the path that `trex.files` lists for them."""

import gzip
import io
import pathlib
import zipfile

import pytest

import trex

DOCUMENTED = pathlib.Path(__file__).parents[2] / "tests" / "documented"


def test_each_path_listed_inside_an_archive_is_read():
    listed = trex.files(str(DOCUMENTED / "release.zip"))
    assert len(listed) > 1
    for path in listed:
        text = trex.read(path)
        assert text
        assert trex.lines("1..", trex.Input.from_file(path)) == text
        assert trex.texture(path=path) == trex.texture(text)
        assert [t.text for t in trex.tokens(path=path)] == [t.text for t in trex.tokens(text)]
        assert len(trex.axes.magnitude(path=path).to_dict()) == len(trex.axes.magnitude(text).to_dict())


def test_a_section_of_a_program_is_read():
    text = trex.read(str(DOCUMENTED / "libreport.so" / ".rodata"))
    found = trex.Pattern(r"\I").find(text)
    assert found is not None
    assert found.text == "192.0.2.15"


def test_a_folder_inside_an_archive_names_each_file_in_it():
    folder = str(DOCUMENTED / "release.zip" / "config")
    listed = trex.files(folder)
    assert [pathlib.PurePath(path).name for path in listed] == ["app.toml", "logging.toml"]
    words = trex.Pattern(r"\W")
    by_folder, by_file = words.group_by("${0}", path=folder), words.group_by("${0}", path=listed)
    assert [(g.key, g.count) for g in by_folder] == [(g.key, g.count) for g in by_file]
    assert len(by_folder) > 1


def test_a_part_of_a_model_is_named_by_its_own_path():
    model = str(DOCUMENTED / "plate.stl")
    for part in ("mesh", "mesh/writing"):
        assert len(trex.files(f"{model}/{part}", binary=True)) == 1
        assert len(trex.files(f"{model}/{part}")) == 1
    corners = [t for t in trex.tokens(path=f"{model}/mesh", super=True) if t.role == "vertex"]
    assert len(corners) == 8


def test_an_archive_inside_an_archive_is_read_whole_and_by_its_files(tmp_path):
    inner = io.BytesIO()
    with zipfile.ZipFile(inner, "w") as made:
        made.writestr("notes/a.txt", "the inner text")
    outer = tmp_path / "outer.zip"
    with zipfile.ZipFile(outer, "w") as made:
        made.writestr("inner.zip", inner.getvalue())
    nested = str(outer / "inner.zip")
    assert [pathlib.PurePath(path).name for path in trex.files(nested)] == ["a.txt"]
    assert trex.texture(path=nested) == trex.texture(inner.getvalue())
    assert repr(trex.detect(path=nested)) == repr(trex.detect(inner.getvalue()))
    assert trex.read(str(outer / "inner.zip" / "notes" / "a.txt")) == "the inner text"


def test_a_compressed_file_is_read_as_the_text_in_it(tmp_path):
    text = "day 1 start\nday 1 ERROR disk 7\nday 1 end\n"
    plain, packed = str(tmp_path / "a.log"), str(tmp_path / "b.log.gz")
    pathlib.Path(plain).write_bytes(text.encode())
    pathlib.Path(packed).write_bytes(gzip.compress(text.encode()))
    assert trex.files(str(tmp_path)) == [plain, packed]
    assert trex.files(str(tmp_path), no_open=True) == [plain]
    assert trex.read(packed) == text
    assert trex.texture(path=packed) == trex.texture(text)
    assert trex.axes.magnitude(path=packed).total_energy == trex.axes.magnitude(text).total_energy
    error = trex.Pattern("ERROR")
    for path in (plain, packed):
        (line,) = error.grep(path=path)
        assert (line.path, line.number, line.text) == (path, 2, "day 1 ERROR disk 7")
        assert [(g.key, g.count) for g in error.group_by("${path}:${line}", path=path)] == [(f"{path}:2", 1)]
        assert error.redact_diff(path) == error.redact_diff(plain).replace(plain, path)
    with pytest.raises(OSError, match="b.log.gz: a compressed file is read, not written"):
        error.redact_file(packed)
    assert trex.detect(path=packed).types[0].name == "gzip"
    pathlib.Path(packed).write_bytes(gzip.compress(text.encode())[:30])
    with pytest.raises(OSError, match="b.log.gz: "):
        trex.read(packed)


def test_a_named_program_and_a_named_database_are_searched_by_their_parts():
    program, database = str(DOCUMENTED / "libreport.so"), str(DOCUMENTED / "shop.db")
    connection = trex.Pattern("connection")
    (line,) = connection.grep(path=program)
    assert pathlib.PurePath(line.path).parts[-2:] == ("libreport.so", ".rodata")
    assert (line.number, line.text) == (6, "connection to 192.0.2.15:9100 failed")
    (match,) = line.matches
    assert (match.line, match.column, match.start) == (6, 1, 152)
    around = connection.grep(path=program, before=1, lines="4..7")
    assert [(line.number, line.is_match) for line in around] == [(5, False), (6, True)]
    (whole,) = connection.grep(path=program, binary=True)
    assert whole.number == 1 and "\0connection to" in whole.text
    (line,) = trex.Pattern("refunded").grep(path=database)
    assert pathlib.PurePath(line.path).parts[-2:] == ("shop.db", "orders")
    assert (line.number, line.text) == (2, "4411\t2\t120\trefunded\tdamaged in transit")
    assert trex.read(str(DOCUMENTED / "shop.db" / "customers")).splitlines()[0] == "1\tAnna Berg\tanna@example.com"
    emails = trex.Pattern(r"\{email}:e").group_by("${e:domain}", path=database)
    assert [(g.key, g.count) for g in emails] == [("example.com", 2), ("example.org", 1)]
    with pytest.raises(ValueError, match="holds a NUL byte and is binary; binary=True redacts it"):
        trex.Pattern("connection").redact_diff(str(DOCUMENTED / "libreport.so" / ".rodata"))


def test_a_program_in_a_folder_is_passed_over(tmp_path):
    (tmp_path / "libreport.so").write_bytes((DOCUMENTED / "libreport.so").read_bytes())
    assert list(trex.Pattern("connection").grep(path=str(tmp_path))) == []
    assert len(list(trex.Pattern("connection").grep(path=str(tmp_path), binary=True))) == 1


def test_a_track_is_read_by_its_number_and_by_its_name():
    song = DOCUMENTED / "song.mid"
    assert trex.texture(path=str(song / "Melody")) == trex.texture(path=str(song / "2"))


@pytest.mark.parametrize(
    ("path", "says"),
    [
        ("release.zip/absent.txt", "absent.txt"),
        ("release.zip/config", "a folder, not a file"),
        ("absent.txt", "absent.txt"),
        ("absent/config/app.toml", "app.toml"),
    ],
)
def test_a_path_that_names_no_file_is_an_error(path, says):
    with pytest.raises(OSError, match=says):
        trex.read(str(DOCUMENTED / path))
