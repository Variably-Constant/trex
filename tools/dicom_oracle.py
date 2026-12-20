"""Dump what pydicom gives for each DICOM file the corpus holds, for the dicom lens's tests.

For each DICOM file of the DICOM sources, pydicom, which shares no code with
TREX, reads the file, and this tool writes what it gives as one text file
the Rust tests compare TREX's reading against: the transfer syntax; the image
pixel module's values; each frame's position, the orientation and the spacing
as the file writes them, from the data set or from an enhanced image's
functional groups, and for a dose grid each frame's position numpy makes from
the first position, the grid frame offsets and the slice normal; and the
SHA-256 of native pixel data's bytes as written and of the pixel values
pydicom decodes, each value little-endian in the bytes of the type pydicom
gives it. Compressed frames are decoded by the decoders pydicom has for the
transfer syntax; JPEG frames, which it has no decoder for in the test venv,
by imagecodecs (libjpeg-turbo for the baseline, extended and lossless
processes, CharLS for JPEG-LS), stacked as pydicom stacks frames, a signed
image's samples read as signed in their stored bits; a file neither decodes
is written with why. The dump is written under target/corpus/oracle/<source>/,
apart from the source directories. The packages are installed into the test
venv: `pip install pydicom==3.0.2 nibabel==5.5.0 imagecodecs==2026.10.10`.

Each source's DICOM files are also read as one folder of series, written to
target/corpus/oracle/<source>/series.txt: pydicom reads each file's keys,
nibabel's MosaicWrapper places a Siemens mosaic's tiles and unpacks them,
and the files are grouped by series instance UID, series number and grid
and each group ordered as the series reading orders it: by position along
the first file's normal, then by time (the temporal position, the
acquisition number and the instance number), then by echo (the echo
numbers, else the echo time, else an enhanced MR image's effective echo
time); slices no file places by echo, then by instance number. A grid is a
slice's rows and columns, the mosaic's count, the samples' form, the
orientation, its cosines within 1e-4, and the pixel spacing, within 0.001
mm. An enhanced image whose data set writes no orientation, no echo or no
pixel measures for every frame and whose per-frame functional groups write
them for each frame is read as an image for each orientation, echo and
pixel spacing its frames have.

For each dcm_qa set, whose Ref/ folder holds the NIfTI and JSON sidecars
dcm2niix wrote from its In/ folder, target/corpus/oracle/<source>/nifti.txt
holds each NIfTI against the series of its files: the files' series is found
by the sidecar's series number and description, and for dcm-qa-jpg, which
dcm2niix read a subfolder at a time, by the subfolder its name begins with;
the NIfTI's voxels, which nibabel reads, are laid out as the series lays out
the echo, and its values' SHA-256 and its first voxel's place are written,
with the SHA-256 of the series' own decoded values of the echo and how many
of them differ from the NIfTI's.

    python tools/dicom_oracle.py                   # every DICOM file the corpus holds
    python tools/dicom_oracle.py --dir PATH        # a corpus elsewhere
    python tools/dicom_oracle.py path/to/some.dcm  # one file, to stdout
    python tools/dicom_oracle.py --series DIR      # one folder's series, to stdout
    python tools/dicom_oracle.py --nifti DIR [--per-folder]  # one dcm_qa set's NIfTI against its series, to stdout

Lines are tab-separated:

    file         syntax=UID
    image        rows=R  columns=C  frames=N  samples=S  allocated=A  stored=B  high=H  signed=0|1  photometric=P  planar=0|1
    position     K  X\\Y\\Z                 one a frame, as written
    computed     K  X  Y  Z                 a dose grid's frames, as numpy makes them
    orientation  A\\B\\C\\D\\E\\F
    spacing      ROW\\COLUMN
    stored       SHA  BYTES                 native pixel data's value as written
    values       SHA  DTYPE  SHAPE          the pixel array, pydicom's or the stacked frames
    decoder      NAME                       who made the pixel array: pydicom or imagecodecs
    error        MESSAGE

and in series.txt, each series then its slices in order, then each mosaic
file as nibabel unpacks it, then each series whose slices fill no volume,
then each file the oracle cannot read:

    series       uid=U  slices=P  times=T  echoes=E  rows=R  columns=C  mosaic=M  step=S  gaps=G  tilt=D  position=X\\Y\\Z
    slice        PATH  FRAME  TILE
    mosaic       PATH  values=SHA  position=X\\Y\\Z  normal=X\\Y\\Z
    refused      PATH  MESSAGE                a series, by its first file: its slices fill no volume, or its color is written plane by plane
    skipped      PATH  MESSAGE                a file pydicom or nibabel cannot read, or whose pixel data the file's end cuts short

and in nifti.txt, one line a NIfTI, the voxels' shape as times, positions,
rows, columns and samples:

    nifti  NAME  series=N  description=D  folder=F  echo=E  first=PATH  shape=T,P,R,C,S  values=SHA  position=X\\Y\\Z  decoded=SHA  differ=K  largest=L
    nifti  NAME  series=N  description=D  folder=F  echo=E  first=PATH  shape=...  values=SHA  position=...  decoded=  differ=  largest=  undecoded=MESSAGE
    nifti  NAME  series=N  description=D  folder=F  echo=E  unmatched=MESSAGE
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from pathlib import Path

from fetch_corpus import SOURCES, default_dir, source_dir

# The corpus sources whose DICOM files are dumped: a source and the glob of
# its files; the ones that open with a preamble and DICM are dumped.
DICOM_SOURCES = [
    ("file-type", "fixture/*"),
    ("small", "*.dcm"),
    ("pydicom", "src/pydicom/data/test_files/**/*"),
    ("pydicom-data", "data_store/data/*"),
    ("dcm-qa-nih", "In/**/*"),
    ("dcm-qa-ts", "In/**/*"),
    ("dcm-qa-12bit", "In/**/*"),
    ("dcm-qa-jpg", "In/**/*"),
    ("dcm-qa-me", "In/**/*"),
]

NATIVE = {"1.2.840.10008.1.2", "1.2.840.10008.1.2.1", "1.2.840.10008.1.2.2"}


def written(values: object) -> str:
    """A multi-valued element's values as the file writes them, between backslashes."""
    if isinstance(values, (list, tuple)) or type(values).__name__ == "MultiValue":
        return "\\".join(str(v) for v in values)  # type: ignore[union-attr]
    return str(values)


def dump(path: Path) -> str:
    """What pydicom gives for the file at `path`; where it cannot read a value
    the file holds, the dump is one error line saying why."""
    try:
        return read(path)
    except Exception as error:  # a value pydicom cannot read is written with why
        return f"error\t{type(error).__name__}: {error}\n"


def read(path: Path) -> str:
    import numpy as np
    import pydicom

    out = ""
    try:
        ds = pydicom.dcmread(str(path))
    except Exception as error:  # a file pydicom refuses is written with why
        return f"error\t{type(error).__name__}: {error}\n"
    syntax = str(ds.file_meta.get("TransferSyntaxUID", ""))
    out += f"file\tsyntax={syntax}\n"
    if "Rows" not in ds:
        return out + "error\tno image pixel module\n"
    frames = int(ds.get("NumberOfFrames", 1) or 1)
    out += (
        f"image\trows={ds.Rows}\tcolumns={ds.Columns}\tframes={frames}\tsamples={ds.get('SamplesPerPixel', 1)}"
        f"\tallocated={ds.get('BitsAllocated', '')}\tstored={ds.get('BitsStored', '')}\thigh={ds.get('HighBit', '')}"
        f"\tsigned={ds.get('PixelRepresentation', 0)}\tphotometric={ds.get('PhotometricInterpretation', '')}"
        f"\tplanar={ds.get('PlanarConfiguration', 0)}\n"
    )
    orientation = ds.get("ImageOrientationPatient")
    spacing = ds.get("PixelSpacing")
    if "PerFrameFunctionalGroupsSequence" in ds:
        # The frames the file holds: an item past NumberOfFrames describes no frame.
        for k, item in enumerate(ds.PerFrameFunctionalGroupsSequence[:frames]):
            plane = item.get("PlanePositionSequence")
            if plane:
                out += f"position\t{k}\t{written(plane[0].ImagePositionPatient)}\n"
        shared = ds.get("SharedFunctionalGroupsSequence")
        if shared:
            if orientation is None and shared[0].get("PlaneOrientationSequence"):
                orientation = shared[0].PlaneOrientationSequence[0].ImageOrientationPatient
            if spacing is None and shared[0].get("PixelMeasuresSequence"):
                spacing = shared[0].PixelMeasuresSequence[0].get("PixelSpacing")
    elif "ImagePositionPatient" in ds:
        out += f"position\t0\t{written(ds.ImagePositionPatient)}\n"
        offsets = ds.get("GridFrameOffsetVector")
        if offsets is not None and orientation is not None:
            cosines = np.array([float(v) for v in orientation])
            normal = np.cross(cosines[:3], cosines[3:])
            origin = np.array([float(v) for v in ds.ImagePositionPatient])
            for k, offset in enumerate(offsets):
                place = origin + float(offset) * normal
                out += f"computed\t{k}\t{float(place[0])!r}\t{float(place[1])!r}\t{float(place[2])!r}\n"
    if orientation is not None:
        out += f"orientation\t{written(orientation)}\n"
    if spacing is not None:
        out += f"spacing\t{written(spacing)}\n"
    pixel = next((ds[t] for t in (0x7FE00010, 0x7FE00008, 0x7FE00009) if t in ds), None)
    if pixel is not None and syntax in NATIVE:
        raw = bytes(pixel.value)
        out += f"stored\t{hashlib.sha256(raw).hexdigest()}\t{len(raw)}\n"
    try:
        array, decoder = pixel_values(ds, syntax)
        little = np.ascontiguousarray(array.astype(array.dtype.newbyteorder("<")))
        shape = "x".join(str(n) for n in little.shape)
        out += f"values\t{hashlib.sha256(little.tobytes()).hexdigest()}\t{little.dtype.str}\t{shape}\n"
        out += f"decoder\t{decoder}\n"
    except Exception as error:
        out += f"error\t{type(error).__name__}: {error}\n"
    return out


# The JPEG transfer syntaxes and the imagecodecs decoders that read their
# frames: libjpeg-turbo's for the baseline, extended and lossless processes,
# CharLS's for JPEG-LS.
JPEG_DECODERS = {
    "1.2.840.10008.1.2.4.50": "jpeg8",
    "1.2.840.10008.1.2.4.51": "jpeg8",
    "1.2.840.10008.1.2.4.57": "jpeg8",
    "1.2.840.10008.1.2.4.70": "jpeg8",
    "1.2.840.10008.1.2.4.80": "jpegls",
    "1.2.840.10008.1.2.4.81": "jpegls",
}


def pixel_values(ds, syntax: str):
    """The file's pixel array and who made it: pydicom's where it has a
    decoder for the transfer syntax, else each JPEG frame decoded by
    imagecodecs and stacked as pydicom stacks frames, a signed image's
    samples read as signed in their stored bits."""
    import numpy as np

    if syntax not in JPEG_DECODERS:
        return ds.pixel_array, "pydicom"
    import imagecodecs
    from pydicom.encaps import generate_frames

    decode = {"jpeg8": imagecodecs.jpeg8_decode, "jpegls": imagecodecs.jpegls_decode}[JPEG_DECODERS[syntax]]
    frames = int(ds.get("NumberOfFrames", 1) or 1)
    arrays = [decode(frame) for frame in generate_frames(ds.PixelData, number_of_frames=frames)]
    array = np.stack(arrays) if frames > 1 else arrays[0]
    if int(ds.get("PixelRepresentation", 0)) == 1:
        stored = int(ds.BitsStored)
        values = array.astype(np.int64)
        values = np.where(values >= 1 << (stored - 1), values - (1 << stored), values)
        array = values.astype(np.dtype(f"i{int(ds.BitsAllocated) // 8}"))
    return array, f"imagecodecs {imagecodecs.__version__} {JPEG_DECODERS[syntax]}"


# How far apart, in millimeters along the normal, two slices' places may be
# and still be one position; how far apart two orientations' cosines may be
# and still be one grid's. The series reading's own.
PLACE_TOLERANCE = 1e-3
COSINE_TOLERANCE = 1e-4


def one_line(text: str) -> str:
    """`text` with its line breaks and tabs as spaces, for one cell of a line."""
    return " ".join(text.split())


def first_number(ds, keyword: str):
    """The first number an element writes, or None where the data set writes
    none or an empty one."""
    value = ds.get(keyword)
    if type(value).__name__ == "MultiValue" or isinstance(value, (list, tuple)):
        value = value[0] if len(value) else None
    if value is None or str(value).strip() == "":
        return None
    return float(value)


def per_frame(ds, frames: int, group: str, keyword: str):
    """Each frame's element `keyword` in the first item of its functional
    group `group`, in the frame's item of an enhanced image's per-frame
    functional groups; None where the data set writes no such groups, or a
    frame's item no such element."""
    found = []
    for item in ds.get("PerFrameFunctionalGroupsSequence", [])[:frames]:
        sequence = item.get(group)
        if not sequence or keyword not in sequence[0]:
            return None
        found.append(sequence[0])
    return found if len(found) == frames else None


def images_of(path: Path, ds):
    """What the series reading takes of one file: no image where it holds no
    pixel data; else one image of all its frames, or, where the data set
    writes no orientation, no echo or no pixel measures for every frame and
    the per-frame functional groups write them for each frame, an image for
    each orientation, echo and pixel spacing its frames have, in the order
    their first frames come, its spacing between slices its first frame's;
    each image its key, its slices' frames, tiles and places, its time and
    its echo."""
    import numpy as np
    from nibabel.nicom import dicomwrappers

    if not any(keyword in ds for keyword in ("PixelData", "FloatPixelData", "DoubleFloatPixelData")):
        return []
    rows, columns = int(ds.Rows), int(ds.Columns)
    frames = int(ds.get("NumberOfFrames", 1) or 1)
    orientation = ds.get("ImageOrientationPatient")
    spacing = ds.get("PixelSpacing")
    shared = ds.get("SharedFunctionalGroupsSequence")
    if shared:
        if orientation is None and shared[0].get("PlaneOrientationSequence"):
            orientation = shared[0].PlaneOrientationSequence[0].ImageOrientationPatient
        if spacing is None and shared[0].get("PixelMeasuresSequence"):
            spacing = shared[0].PixelMeasuresSequence[0].get("PixelSpacing")
    orientation = [float(v) for v in orientation] if orientation is not None else None
    spacing = [float(v) for v in spacing] if spacing is not None else None
    places = []
    if "PerFrameFunctionalGroupsSequence" in ds:
        for item in ds.PerFrameFunctionalGroupsSequence[:frames]:
            plane = item.get("PlanePositionSequence")
            if not plane or "ImagePositionPatient" not in plane[0]:
                places = []
                break
            places.append([float(v) for v in plane[0].ImagePositionPatient])
        if len(places) != frames:
            places = []
    elif "ImagePositionPatient" in ds:
        origin = np.array([float(v) for v in ds.ImagePositionPatient])
        offsets = ds.get("GridFrameOffsetVector")
        if offsets is not None and orientation is not None:
            normal = np.cross(orientation[:3], orientation[3:])
            places = [list(origin + float(offset) * normal) for offset in offsets]
        else:
            places = [list(origin)]
    between = first_number(ds, "SpacingBetweenSlices")
    if between is None:
        between = first_number(ds, "SliceThickness")
    if between is None and shared and shared[0].get("PixelMeasuresSequence"):
        measures = shared[0].PixelMeasuresSequence[0]
        between = first_number(measures, "SpacingBetweenSlices")
        if between is None:
            between = first_number(measures, "SliceThickness")
    mosaic, mosaic_line = 0, None
    if "MOSAIC" in [str(v).strip() for v in ds.get("ImageType", [])]:
        wrapper = dicomwrappers.wrapper_from_data(ds)
        mosaic = int(wrapper.n_mosaic)
        side = int(wrapper.mosaic_size)
        rows, columns = rows // side, columns // side
        start = np.array(wrapper.image_position, dtype=float)
        normal = np.array(wrapper.slice_normal, dtype=float)
        slices = [(0, k, list(start + k * between * normal)) for k in range(mosaic)]
        # The tiles as nibabel unpacks them from the frame's values, which
        # pydicom or imagecodecs decodes; a frame neither decodes places its
        # tiles all the same, and its values are written with why.
        try:
            array, _decoder = pixel_values(ds, str(ds.file_meta.get("TransferSyntaxUID", "")))
            wrapper.get_pixel_array = lambda: array
            data = wrapper.get_data()
            values = np.ascontiguousarray(np.transpose(data, (2, 0, 1)))
            values = values.astype(values.dtype.newbyteorder("<"))
            mosaic_line = (f"values={hashlib.sha256(values.tobytes()).hexdigest()}", slices[0][2], list(normal))
        except Exception as error:  # a frame neither decoder reads keeps its places
            why = one_line(f"{type(error).__name__}: {error}")
            mosaic_line = (f"novalues={why}", slices[0][2], list(normal))
    else:
        placed = len(places) == frames
        slices = [(f, 0, places[f] if placed else None) for f in range(frames)]
    echo = first_number(ds, "EchoNumbers")
    if echo is None:
        echo = first_number(ds, "EchoTime")
    if echo is None and shared and shared[0].get("MREchoSequence"):
        echo = first_number(shared[0].MREchoSequence[0], "EffectiveEchoTime")
    frame_orientations = None
    if orientation is None:
        groups = per_frame(ds, frames, "PlaneOrientationSequence", "ImageOrientationPatient")
        if groups is not None:
            frame_orientations = [[float(v) for v in group.ImageOrientationPatient] for group in groups]
    frame_echoes = None
    if echo is None:
        groups = per_frame(ds, frames, "MREchoSequence", "EffectiveEchoTime")
        if groups is not None:
            frame_echoes = [first_number(group, "EffectiveEchoTime") for group in groups]
    frame_spacings = None
    if spacing is None:
        groups = per_frame(ds, frames, "PixelMeasuresSequence", "PixelSpacing")
        if groups is not None:
            frame_spacings = [[float(v) for v in group.PixelSpacing] for group in groups]
    frame_betweens = None
    if between is None:
        for keyword in ("SpacingBetweenSlices", "SliceThickness"):
            groups = per_frame(ds, frames, "PixelMeasuresSequence", keyword)
            if groups is not None:
                frame_betweens = [first_number(group, keyword) for group in groups]
                break
    image = {
        "path": path,
        "uid": str(ds.get("SeriesInstanceUID", "")),
        "number": first_number(ds, "SeriesNumber"),
        "rows": rows,
        "columns": columns,
        "mosaic": mosaic,
        "form": (
            int(ds.get("SamplesPerPixel", 1)),
            int(ds.get("BitsAllocated", 8)),
            int(ds.get("BitsStored", ds.get("BitsAllocated", 8))),
            int(ds.get("HighBit", int(ds.get("BitsStored", ds.get("BitsAllocated", 8))) - 1)),
            int(ds.get("PixelRepresentation", 0)),
            int(ds.get("PlanarConfiguration", 0)),
            next(t for t in (0x7FE00010, 0x7FE00008, 0x7FE00009) if t in ds),
        ),
        "orientation": orientation,
        "spacing": spacing,
        "between": between,
        "slices": slices,
        "time": [first_number(ds, k) for k in ("TemporalPositionIdentifier", "AcquisitionNumber", "InstanceNumber")],
        "echo": echo,
        "mosaic_line": mosaic_line,
    }
    if frame_orientations is None and frame_echoes is None and frame_spacings is None and frame_betweens is None:
        return [image]
    parts = []
    for frame, tile, place in slices:
        frame_orientation = frame_orientations[frame] if frame_orientations is not None else orientation
        frame_echo = frame_echoes[frame] if frame_echoes is not None else echo
        frame_spacing = frame_spacings[frame] if frame_spacings is not None else spacing
        for part in parts:
            if same_orientation(part["orientation"], frame_orientation) and by_value(part["echo"]) == by_value(frame_echo) and same_spacing(part["spacing"], frame_spacing):
                part["slices"].append((frame, tile, place))
                break
        else:
            frame_between = frame_betweens[frame] if frame_betweens is not None else between
            parts.append({**image, "orientation": frame_orientation, "echo": frame_echo, "spacing": frame_spacing, "between": frame_between, "slices": [(frame, tile, place)]})
    return parts


def same_orientation(a, b) -> bool:
    """Whether two orientations are one grid's: each cosine of one within
    COSINE_TOLERANCE of the other's, or neither written."""
    if a is None or b is None:
        return a is None and b is None
    return all(abs(u - v) < COSINE_TOLERANCE for u, v in zip(a, b))


def same_spacing(a, b) -> bool:
    """Whether two pixel spacings are one grid's: each of one within
    PLACE_TOLERANCE of the other's, or neither written."""
    if a is None or b is None:
        return a is None and b is None
    return len(a) == len(b) and all(abs(u - v) <= PLACE_TOLERANCE for u, v in zip(a, b))


def same_grid(a, b) -> bool:
    """Whether two images are of one series and one grid: one series
    instance UID and one series number, a slice's rows and columns, the
    mosaic's count, the samples' form, the orientation and the pixel
    spacing."""
    if (a["uid"], by_value(a["number"]), a["rows"], a["columns"], a["mosaic"], a["form"]) != (b["uid"], by_value(b["number"]), b["rows"], b["columns"], b["mosaic"], b["form"]):
        return False
    return same_orientation(a["orientation"], b["orientation"]) and same_spacing(a["spacing"], b["spacing"])


def by_value(value):
    """A sort key that puts no value first, then values in order."""
    return (0, 0.0) if value is None else (1, value)


def ordered(images):
    """A group of one series and grid, its files in path order, as the series
    reading orders it; or why its slices fill no grid."""
    import numpy as np

    first = images[0]
    samples, planar = first["form"][0], first["form"][5]
    if planar and samples > 1:
        return "color written plane by plane, which the series reading does not interleave"
    slices = [(i, frame, tile, place) for i, image in enumerate(images) for frame, tile, place in image["slices"]]
    normal = np.cross(first["orientation"][:3], first["orientation"][3:]) if first["orientation"] is not None else None
    placed = normal is not None and all(s[3] is not None for s in slices)
    echo_values = sorted({by_value(image["echo"]) for image in images})
    echo_of = [echo_values.index(by_value(images[s[0]]["echo"])) for s in slices]
    echoes = len(echo_values)
    if placed:
        along = [float(np.dot(s[3], normal)) for s in slices]
        position_of, distinct = [0] * len(slices), []
        for s in sorted(range(len(slices)), key=lambda s: along[s]):
            if not distinct or along[s] - distinct[-1] > PLACE_TOLERANCE:
                distinct.append(along[s])
            position_of[s] = len(distinct) - 1
        positions = len(distinct)
        cells = [[] for _ in range(positions * echoes)]
        for s in range(len(slices)):
            cells[echo_of[s] * positions + position_of[s]].append(s)
        sizes = {len(cell) for cell in cells}
        if len(sizes) != 1:
            return f"{len(slices)} slices at {positions} positions and {echoes} echoes, from {min(sizes)} to {max(sizes)} at each, which fill no grid of times"
        times = sizes.pop()
        for cell in cells:
            cell.sort(key=lambda s: [by_value(v) for v in images[slices[s][0]]["time"]])
        order = [cells[e * positions + p][t] for e in range(echoes) for t in range(times) for p in range(positions)]
    else:
        # Each slice its own position, the echoes apart as where slices are
        # placed, the slices of one echo in order of their instance numbers.
        cells = [[] for _ in range(echoes)]
        for s in range(len(slices)):
            cells[echo_of[s]].append(s)
        sizes = {len(cell) for cell in cells}
        if len(sizes) != 1:
            return f"{len(slices)} slices no file places, at {echoes} echoes, from {min(sizes)} to {max(sizes)} at each, which fill no grid of echoes"
        for cell in cells:
            cell.sort(key=lambda s: by_value(images[slices[s][0]]["time"][2]))
        order = [s for cell in cells for s in cell]
        positions, times, distinct = sizes.pop(), 1, []
    steps = [b - a for a, b in zip(distinct, distinct[1:])]
    if steps:
        step = sorted(steps)[len(steps) // 2]
    else:
        step = first["between"] if first["between"] is not None else 0.0
    gaps = sum(max(int(round(d / step)) - 1, 0) for d in steps) if step > 0 else 0
    tilt = 0.0
    if placed and positions > 1:
        start, end = np.array(slices[order[0]][3]), np.array(slices[order[positions - 1]][3])
        line = end - start
        length = float(np.sqrt(np.dot(line, line)))
        if length > 0:
            tilt = float(np.degrees(np.arccos(min(abs(float(np.dot(line, normal))) / length, 1.0))))
    return {
        "uid": first["uid"],
        "slices": positions,
        "times": times,
        "echoes": echoes,
        "rows": first["rows"],
        "columns": first["columns"],
        "mosaic": first["mosaic"],
        "step": step,
        "gaps": gaps,
        "tilt": tilt,
        "position": slices[order[0]][3],
        "order": [(images[slices[s][0]]["path"], slices[s][1], slices[s][2]) for s in order],
    }


def cut_short(ds) -> str | None:
    """Why the pixel data pydicom read as `ds` is cut short by the file's
    end, where it is: its element, as yet unconverted, holds fewer bytes than
    the length the file declares for it, a file the series reading refuses;
    None otherwise."""
    element = ds.get_item("PixelData") if "PixelData" in ds else None
    declared = getattr(element, "length", None)
    if element is None or declared is None or declared == 0xFFFFFFFF or element.value is None:
        return None
    if len(element.value) < declared:
        return f"pixel data of {len(element.value)} bytes, which the file's end cuts short of the {declared} it declares"
    return None


def series_dump(base: Path, files: list[Path]) -> str:
    """The series the DICOM files `files`, under `base` and in the order
    their paths sort in, make, as series.txt writes them."""
    import pydicom

    out, refused, skipped, images = "", [], [], []
    for path in files:
        name = path.relative_to(base).as_posix()
        try:
            ds = pydicom.dcmread(str(path))
            short = cut_short(ds)
            if short is not None:
                raise ValueError(short)
            parts = images_of(name, ds)
        except Exception as error:  # a file the oracle cannot read is left out with why
            why = one_line(f"{type(error).__name__}: {error}")
            skipped.append(f"skipped\t{name}\t{why}\n")
            continue
        images.extend(parts)
    groups = []
    for image in images:
        for group in groups:
            if same_grid(group[0], image):
                group.append(image)
                break
        else:
            groups.append([image])
    mosaics = ""
    for group in groups:
        one = ordered(group)
        if isinstance(one, str):
            why = one_line(f"the series {group[0]['uid']!r}: {one}")
            refused.append(f"refused\t{group[0]['path']}\t{why}\n")
            continue
        place = "\\".join(repr(float(v)) for v in one["position"]) if one["position"] is not None else ""
        out += (
            f"series\tuid={one['uid']}\tslices={one['slices']}\ttimes={one['times']}\techoes={one['echoes']}\trows={one['rows']}"
            f"\tcolumns={one['columns']}\tmosaic={one['mosaic']}\tstep={one['step']!r}\tgaps={one['gaps']}\ttilt={one['tilt']!r}\tposition={place}\n"
        )
        for path, frame, tile in one["order"]:
            out += f"slice\t{path}\t{frame}\t{tile}\n"
        for image in group:
            if image["mosaic_line"] is not None:
                values, start, normal = image["mosaic_line"]
                start_text = "\\".join(repr(float(v)) for v in start)
                normal_text = "\\".join(repr(float(v)) for v in normal)
                mosaics += f"mosaic\t{image['path']}\t{values}\tposition={start_text}\tnormal={normal_text}\n"
    return out + mosaics + "".join(refused) + "".join(skipped)


# The dcm_qa sets whose batch.sh ran dcm2niix once a subfolder of In/, each
# subfolder a folder of its own; the others' ran it once over In/ whole.
ONE_RUN_A_FOLDER = {"dcm-qa-jpg"}


def series_key(number, description: str, folder: str):
    """A series as dcm2niix's sidecar and the DICOM files both name it: its
    series number, its description on one line, and the subfolder of In/
    where dcm2niix read the set a subfolder at a time."""
    return (None if number is None or str(number).strip() == "" else int(number), one_line(description), folder)


def nifti_dump(base: Path, files: list[Path], per_folder: bool) -> str:
    """dcm2niix's NIfTI in `base`/Ref, a line each, as nifti.txt writes them.

    Each NIfTI is matched to the DICOM files `files` of its series, the ones
    of the series number and description its JSON sidecar names, and of the
    subfolder of In/ its name begins with where dcm2niix read the set a
    subfolder at a time. Those files are read as one series as the series
    reading reads them; the NIfTI of the k-th of the sidecars' echo numbers,
    in order, is the series' k-th echo. The NIfTI's stored values are laid
    out as the series lays out one echo, a slice's columns fastest, then its
    rows top first, then the positions along the normal, then the times, a
    voxel's samples side by side: its affine's RAS axes read as LPS say which
    of its axes runs along the files' rows' direction, columns' direction
    and normal, and which way; files that write no orientation are laid out
    on dcm2niix's own axes, the rows bottom first. The line writes the first
    file of the series, the layout's shape, the SHA-256 of its values, each
    in the type pydicom gives the files' pixels, little-endian, and the
    place of its first voxel; then the series' own values of the echo, which
    pydicom or imagecodecs decodes: the SHA-256 of them in the same type,
    how many differ from the NIfTI's and the largest difference, empty with
    why where neither decodes the frames."""
    import nibabel as nib
    import numpy as np
    import pydicom
    from nibabel.nicom import dicomwrappers

    keyed: dict = {}
    for path in files:
        name = path.relative_to(base).as_posix()
        ds = pydicom.dcmread(str(path), stop_before_pixels=True)
        key = series_key(ds.get("SeriesNumber"), str(ds.get("SeriesDescription", "")), name.split("/")[1] if per_folder else "")
        keyed.setdefault(key, []).append(path)
    niftis: dict = {}
    for nii in sorted((base / "Ref").glob("*.nii")):
        side = json.loads(nii.with_suffix(".json").read_text(encoding="utf-8"))
        folder = re.sub(r"(_e\d+)?(_ph)?$", "", nii.stem).rsplit("_", 1)[0] if per_folder else ""
        key = series_key(side.get("SeriesNumber"), str(side.get("SeriesDescription", "")), folder)
        niftis.setdefault(key, []).append((nii, side.get("EchoNumber")))
    lines = {}
    for key, entries in niftis.items():
        entries.sort(key=lambda entry: by_value(entry[1]))
        heads = [f"nifti\t{nii.name}\tseries={'' if key[0] is None else key[0]}\tdescription={key[1]}\tfolder={key[2]}\techo={'' if echo is None else echo}" for nii, echo in entries]
        paths = keyed.get(key, [])
        if not paths:
            for (nii, _), head in zip(entries, heads):
                lines[nii.name] = f"{head}\tunmatched=no DICOM file of this series number, description and folder\n"
            continue
        datasets = {path.relative_to(base).as_posix(): pydicom.dcmread(str(path)) for path in paths}
        images = [part for name, ds in datasets.items() for part in images_of(name, ds)]
        groups = []
        for image in images:
            for group in groups:
                if same_grid(group[0], image):
                    group.append(image)
                    break
            else:
                groups.append([image])
        one = ordered(groups[0]) if len(groups) == 1 else f"the files make {len(groups)} series"
        if isinstance(one, str):
            for (nii, _), head in zip(entries, heads):
                lines[nii.name] = f"{head}\tunmatched={one_line(one)}\n"
            continue
        first_path = paths[0].relative_to(base).as_posix()
        ds = datasets[first_path]
        orientation = groups[0][0]["orientation"]
        allocated, signed = int(ds.get("BitsAllocated", 8)), int(ds.get("PixelRepresentation", 0)) == 1
        try:
            decoded = {}
            for name, frame_ds in datasets.items():
                array, _decoder = pixel_values(frame_ds, str(frame_ds.file_meta.get("TransferSyntaxUID", "")))
                frames = int(frame_ds.get("NumberOfFrames", 1) or 1)
                samples = int(frame_ds.get("SamplesPerPixel", 1))
                if frames == 1 and array.ndim == (2 if samples == 1 else 3):
                    array = array[np.newaxis]
                mosaic = None
                if "MOSAIC" in [str(v).strip() for v in frame_ds.get("ImageType", [])]:
                    side = int(dicomwrappers.wrapper_from_data(frame_ds).mosaic_size)
                    mosaic = (int(frame_ds.Rows) // side, int(frame_ds.Columns) // side, side)
                decoded[name] = (array, mosaic)
            cut = []
            for name, frame, tile in one["order"]:
                array, mosaic = decoded[name]
                if mosaic is None:
                    cut.append(array[frame])
                else:
                    rows, columns, side = mosaic
                    r, c = divmod(tile, side)
                    cut.append(array[0][r * rows:(r + 1) * rows, c * columns:(c + 1) * columns])
            own, why = np.stack(cut), ""
        except Exception as error:  # frames neither decoder reads are compared by shape and place alone
            own, why = None, one_line(f"{type(error).__name__}: {error}")
        for k, ((nii, _), head) in enumerate(zip(entries, heads)):
            image = nib.load(str(nii))
            data = np.asarray(image.dataobj.get_unscaled())
            rgb = data.dtype.names == ("R", "G", "B")
            if rgb:
                data = np.stack([data[c] for c in "RGB"], axis=-1)
            if orientation is None:
                axes = [(0, 1), (1, -1), (2, 1)]
            else:
                o = np.array(orientation, dtype=float)
                row_dir, column_dir = o[:3], o[3:]
                normal = np.cross(row_dir, column_dir)
                lps = np.diag([-1.0, -1.0, 1.0]) @ image.affine[:3, :3]
                axes = []
                for axis in range(3):
                    d = lps[:, axis] / np.linalg.norm(lps[:, axis])
                    dots = [float(np.dot(d, row_dir)), float(np.dot(d, column_dir)), float(np.dot(d, normal))]
                    which = int(np.argmax(np.abs(dots)))
                    axes.append((which, 1 if dots[which] > 0 else -1))
            if rgb:
                spatial = data if data.ndim == 5 else data[..., np.newaxis, :]
            else:
                spatial = data if data.ndim == 4 else data[..., np.newaxis]
            for axis, (_, sign) in enumerate(axes):
                if sign < 0:
                    spatial = np.flip(spatial, axis)
            order = [0, 0, 0]
            for axis, (which, _) in enumerate(axes):
                order[which] = axis
            laid = np.ascontiguousarray(np.transpose(spatial, (3, order[2], order[1], order[0]) + ((4,) if rgb else ())))
            shape = ",".join(str(n) for n in laid.shape[:4]) + f",{3 if rgb else 1}"
            typed = laid.astype(np.dtype(f"<{'i' if signed else 'u'}{allocated // 8}"))
            if orientation is None:
                place = ""
            else:
                index = [0 if sign > 0 else data.shape[axis] - 1 for axis, (_, sign) in enumerate(axes)]
                ras = image.affine @ np.array(index + [1.0])
                place = "\\".join(repr(float(v)) for v in (-ras[0], -ras[1], ras[2]))
            if own is None:
                compared = f"decoded=\tdiffer=\tlargest=\tundecoded={why}"
            else:
                per_echo = own.shape[0] // one["echoes"]
                block = own[k * per_echo:(k + 1) * per_echo]
                if block.size != laid.size:
                    compared = f"decoded=\tdiffer=\tlargest=\tundecoded=the series' echo of {block.size} values where the NIfTI holds {laid.size}"
                else:
                    block = np.ascontiguousarray(block.reshape(laid.shape))
                    decoded = hashlib.sha256(block.astype(typed.dtype).tobytes()).hexdigest()
                    apart = np.abs(block.astype(np.int64) - laid.astype(np.int64))
                    compared = f"decoded={decoded}\tdiffer={int(np.count_nonzero(apart))}\tlargest={int(apart.max(initial=0))}"
            lines[nii.name] = f"{head}\tfirst={first_path}\tshape={shape}\tvalues={hashlib.sha256(typed.tobytes()).hexdigest()}\tposition={place}\t{compared}\n"
    return "".join(lines[name] for name in sorted(lines))


def dicom_files(base: Path, pattern: str) -> list[Path]:
    """The files under `base` the glob `pattern` names that open with a
    preamble and DICM, in the order their paths under `base` sort in."""
    files = [f for f in base.glob(pattern) if f.is_file() and f.open("rb").read(132)[128:132] == b"DICM"]
    return sorted(files, key=lambda f: f.relative_to(base).as_posix())


def write_all(root: Path) -> int:
    """Writes the dump of every DICOM file of the DICOM sources that are present; how many."""
    written_count = 0
    for source, pattern in DICOM_SOURCES:
        if source not in SOURCES:
            print(f"{source} is not a corpus source yet; its oracles are not written", flush=True)
            continue
        base = source_dir(root, source)
        if not base.is_dir():
            print(f"absent {base}; its oracles are not written", flush=True)
            continue
        files = dicom_files(base, pattern)
        for k, file in enumerate(files, 1):
            target = root / "oracle" / source / (file.relative_to(base).as_posix().replace("/", "__") + ".dicom")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(dump(file), encoding="utf-8", newline="\n")
            written_count += 1
            print(f"{source}: dumped {file.relative_to(base).as_posix()}, {len(files) - k} to go", flush=True)
        print(f"{source}: reading its {len(files)} files as series", flush=True)
        (root / "oracle" / source / "series.txt").write_text(series_dump(base, files), encoding="utf-8", newline="\n")
        if (base / "Ref").is_dir():
            print(f"{source}: holding dcm2niix's NIfTI in Ref/ to its series", flush=True)
            (root / "oracle" / source / "nifti.txt").write_text(nifti_dump(base, files, source in ONE_RUN_A_FOLDER), encoding="utf-8", newline="\n")
        print(f"oracle {root / 'oracle' / source}: {written_count} dumps so far, and its series", flush=True)
    return written_count


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump what pydicom gives for each corpus DICOM file.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    parser.add_argument("--series", type=Path, help="one folder, its DICOM files read as series to stdout")
    parser.add_argument("--nifti", type=Path, help="one dcm_qa set's folder, its Ref/ NIfTI held to its In/ series, to stdout")
    parser.add_argument("--per-folder", action="store_true", help="with --nifti: dcm2niix read the set's In/ a subfolder at a time")
    parser.add_argument("file", nargs="?", type=Path, help="one file, dumped to stdout")
    args = parser.parse_args(argv)
    if args.series is not None:
        sys.stdout.write(series_dump(args.series, dicom_files(args.series, "**/*")))
        return 0
    if args.nifti is not None:
        sys.stdout.write(nifti_dump(args.nifti, dicom_files(args.nifti, "In/**/*"), args.per_folder))
        return 0
    if args.file is not None:
        sys.stdout.write(dump(args.file))
        return 0
    write_all(args.dir)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
