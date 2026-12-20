"""Dump what readers with no code in common with TREX give for each mesh file the corpus holds.

For each STL, PLY and GLB file of the mesh sources, readers that share no
code with TREX give the file's meshes, and this tool writes what they give
as one text file the Rust tests compare TREX's reading against: numpy-stl and
trimesh for STL, plyfile and trimesh for PLY, and pygltflib for glTF, its
accessors read with numpy as the specification lays them out. A mesh is
written as its counts and the SHA-256 of its positions and of its faces as
written, so a test checks every value without the dump holding them:

- positions: each vertex's three coordinates in turn, each in the bytes of
  the type the file stores it in, little-endian; an ASCII number as the
  32-bit float its reader parses it to;
- faces: each face's corner count and then its vertex indices, each a
  little-endian 32-bit unsigned integer; an STL's faces name its corners in
  file order, three a facet.

For an STL the vertices two welds leave are written too, counted by numpy
over the corners: the distinct rows of the corners' bits, and the distinct
rows of their values with a negative zero read as zero and every corner that
holds a NaN a vertex of its own. The dump is written under
target/corpus/oracle/<source>/, apart from the source directories. The
packages are installed into the test venv:
`pip install numpy-stl==4.1.4 trimesh==5.2.1 plyfile==1.1.5 pygltflib==1.16.5`.

    python tools/mesh_oracle.py                    # every mesh file the corpus holds
    python tools/mesh_oracle.py --dir PATH         # a corpus elsewhere
    python tools/mesh_oracle.py path/to/some.stl   # one file, to stdout

Lines are tab-separated:

    file    format=F
    mesh    READER  K  vertices=V  faces=F  positions=SHA  faces=SHA
    weld    writing=N  value=N
    error   READER  MESSAGE

K numbers a file's meshes from 0: an STL and a PLY hold one, a glTF file one
for each primitive of each mesh, in the order the document lists them.
"""

from __future__ import annotations

import argparse
import hashlib
import struct
import sys
from pathlib import Path

from fetch_corpus import SOURCES, default_dir, source_dir

# The corpus sources whose mesh files are dumped: a source and the glob of its
# files; the ones a reader below reads are dumped.
MESH_SOURCES = [
    ("file-type", "fixture/*"),
    ("trimesh", "models/**/*"),
]

COMPONENTS = {5120: "<i1", 5121: "<u1", 5122: "<i2", 5123: "<u2", 5125: "<u4", 5126: "<f4"}
WIDTHS = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT2": 4, "MAT3": 9, "MAT4": 16}


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def faces_bytes(faces: list[list[int]]) -> bytes:
    out = bytearray()
    for face in faces:
        out += struct.pack("<I", len(face))
        out += struct.pack(f"<{len(face)}I", *face)
    return bytes(out)


def mesh_line(reader: str, k: int, positions: bytes, vertices: int, faces: list[list[int]]) -> str:
    return f"mesh\t{reader}\t{k}\tvertices={vertices}\tfaces={len(faces)}\tpositions={sha(positions)}\tfaces={sha(faces_bytes(faces))}\n"


def file_format(data: bytes) -> str | None:
    """The format a file's bytes open as, the way TREX's readers tell them."""
    if data[:4] == b"glTF":
        return "glb"
    if data[:4] in (b"ply\n", b"ply\r"):
        return "ply"
    if len(data) >= 84 and len(data) == 84 + 50 * struct.unpack_from("<I", data, 80)[0]:
        return "stl-binary"
    if data.lstrip()[:5].lower() == b"solid":
        return "stl-ascii"
    return None


def stl_lines(path: Path) -> str:
    import numpy as np
    import trimesh
    from stl import mesh as stl_mesh

    out = ""
    try:
        solid = stl_mesh.Mesh.from_file(str(path), speedups=False)
        corners = np.ascontiguousarray(solid.vectors.reshape(-1, 3).astype("<f4"))
        n = corners.shape[0]
        faces = [[3 * k, 3 * k + 1, 3 * k + 2] for k in range(n // 3)]
        out += mesh_line("numpy-stl", 0, corners.tobytes(), n, faces)
        bits = corners.view("<u4")
        writing = np.unique(bits, axis=0).shape[0] if n else 0
        values = corners.astype(np.float64)
        values[values == 0.0] = 0.0
        nan = np.isnan(values).any(axis=1)
        value = (np.unique(values[~nan], axis=0).shape[0] if (~nan).any() else 0) + int(nan.sum())
        out += f"weld\twriting={writing}\tvalue={value}\n"
    except Exception as error:  # a file the reader refuses is written with why
        out += f"error\tnumpy-stl\t{type(error).__name__}: {error}\n"
    try:
        loaded = trimesh.load(str(path), file_type="stl", process=False)
        vertices = np.ascontiguousarray(np.asarray(loaded.vertices).astype("<f4"))
        faces = [list(map(int, f)) for f in np.asarray(loaded.faces)]
        out += mesh_line("trimesh", 0, vertices.tobytes(), vertices.shape[0], faces)
    except Exception as error:
        out += f"error\ttrimesh\t{type(error).__name__}: {error}\n"
    return out


def ply_lines(path: Path) -> str:
    import numpy as np
    from plyfile import PlyData

    out = ""
    try:
        ply = PlyData.read(str(path))
        vertex = ply["vertex"].data
        stored = np.empty(len(vertex), dtype=[(axis, vertex[axis].dtype.newbyteorder("<")) for axis in ("x", "y", "z")])
        for axis in ("x", "y", "z"):
            stored[axis] = vertex[axis]
        faces: list[list[int]] = []
        names = [p.name for p in ply["face"].properties] if "face" in ply else []
        name = "vertex_indices" if "vertex_indices" in names else "vertex_index" if "vertex_index" in names else None
        if name is not None:
            faces = [list(map(int, f)) for f in ply["face"].data[name]]
        out += mesh_line("plyfile", 0, stored.tobytes(), len(vertex), faces)
    except Exception as error:
        out += f"error\tplyfile\t{type(error).__name__}: {error}\n"
    return out


def glb_lines(path: Path) -> str:
    import numpy as np
    from pygltflib import GLTF2

    out = ""
    try:
        document = GLTF2().load(str(path))
        blob = document.binary_blob()
        if blob is None:
            return out + "error\tpygltflib\tno binary buffer\n"

        def elements(index: int) -> np.ndarray:
            accessor = document.accessors[index]
            view = document.bufferViews[accessor.bufferView]
            dtype = np.dtype(COMPONENTS[accessor.componentType])
            width = WIDTHS[accessor.type]
            stride = view.byteStride or dtype.itemsize * width
            start = (view.byteOffset or 0) + (accessor.byteOffset or 0)
            rows = [np.frombuffer(blob, dtype=dtype, count=width, offset=start + i * stride) for i in range(accessor.count)]
            return np.array(rows, dtype=dtype).reshape(accessor.count, width)

        k = 0
        for mesh in document.meshes:
            for primitive in mesh.primitives:
                positions = elements(primitive.attributes.POSITION)
                count = positions.shape[0]
                order = list(map(int, elements(primitive.indices).reshape(-1))) if primitive.indices is not None else list(range(count))
                mode = 4 if primitive.mode is None else primitive.mode
                if mode == 4:
                    faces = [order[i : i + 3] for i in range(0, len(order) - len(order) % 3, 3)]
                elif mode == 5:
                    faces = [[order[i], order[i + 1 + i % 2], order[i + 2 - i % 2]] for i in range(len(order) - 2)]
                elif mode == 6:
                    faces = [[order[i + 1], order[i + 2], order[0]] for i in range(len(order) - 2)]
                else:
                    faces = []
                out += mesh_line("pygltflib", k, np.ascontiguousarray(positions).tobytes(), count, faces)
                k += 1
    except Exception as error:
        out += f"error\tpygltflib\t{type(error).__name__}: {error}\n"
    return out


def dump(path: Path) -> str | None:
    """What the readers give for the mesh file at `path`; None where its bytes open as no mesh format."""
    data = path.read_bytes()
    kind = file_format(data)
    if kind is None:
        return None
    head = f"file\tformat={kind}\n"
    if kind == "glb":
        return head + glb_lines(path)
    if kind == "ply":
        return head + ply_lines(path)
    return head + stl_lines(path)


def write_all(root: Path) -> int:
    """Writes the dump of every mesh file of the mesh sources that are present; how many."""
    written = 0
    for source, pattern in MESH_SOURCES:
        if source not in SOURCES:
            print(f"{source} is not a corpus source yet; its oracles are not written", flush=True)
            continue
        base = source_dir(root, source)
        if not base.is_dir():
            print(f"absent {base}; its oracles are not written", flush=True)
            continue
        files = [f for f in sorted(base.glob(pattern)) if f.is_file()]
        for file in files:
            text = dump(file)
            if text is None:
                continue
            target = root / "oracle" / source / (file.relative_to(base).as_posix().replace("/", "__") + ".mesh")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(text, encoding="utf-8", newline="\n")
            written += 1
            print(f"{source}: dumped {file.relative_to(base).as_posix()}", flush=True)
        print(f"oracle {root / 'oracle' / source}: {written} dumps so far", flush=True)
    return written


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump what numpy-stl, trimesh, plyfile and pygltflib give for each corpus mesh file.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    parser.add_argument("file", nargs="?", type=Path, help="one file, dumped to stdout")
    args = parser.parse_args(argv)
    if args.file is not None:
        text = dump(args.file)
        sys.stdout.write(text if text is not None else "file\tformat=none\n")
        return 0
    write_all(args.dir)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
