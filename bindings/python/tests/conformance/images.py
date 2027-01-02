"""The image_frames cases."""

from __future__ import annotations

import starlightpdf

from conformance import failed, rounded, source


def frames(args: list[str], expected: str) -> str:
    """Give the count, then the frames of the file `args` names, `;`-separated.

    A failing read's code follows the frames read before it.
    """
    (path,) = args
    found = starlightpdf.image_frames(source("bytes", path))
    parts = [str(len(found))]
    try:
        parts.extend(listed(frame) for frame in found)
    except starlightpdf.PdfError as error:
        parts.append(failed(error, expected))
    return ";".join(parts)


def listed(frame: starlightpdf.ImageFrame) -> str:
    """`frame` as `WIDTH HEIGHT HORIZONTAL VERTICAL`, `-` for no resolution."""
    resolutions = (frame.horizontal_resolution, frame.vertical_resolution)
    shown = ("-" if value is None else rounded(value) for value in resolutions)
    return " ".join((str(frame.width), str(frame.height), *shown))
