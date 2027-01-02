import os
from collections.abc import Callable
from types import TracebackType
from typing import (
    Literal,
    Never,
    Protocol,
    Self,
    TypeAlias,
    final,
    type_check_only,
)

from typing_extensions import override

__all__ = [
    "Annotation",
    "AnnotationInfo",
    "Annotations",
    "Block",
    "Blocks",
    "Bookmark",
    "BookmarkInfo",
    "Bookmarks",
    "Deviation",
    "Deviations",
    "Document",
    "Documents",
    "Encryption",
    "Field",
    "FieldInfo",
    "Fields",
    "Font",
    "FontInfo",
    "Hit",
    "Hits",
    "ImageFrame",
    "ImageFrames",
    "InfoDictionary",
    "Matrix",
    "ObjectId",
    "Page",
    "Pages",
    "PdfError",
    "PendingSignature",
    "Rect",
    "ResourcePolicy",
    "SaveReport",
    "Signature",
    "SignatureInfo",
    "Signatures",
    "Sink",
    "Size",
    "Source",
    "TextSpan",
    "TextSpans",
    "Verification",
    "capabilities",
    "header_version",
    "image_frames",
    "library_version",
]

# The core's names of each kind, in its order.
_Align: TypeAlias = Literal["Center", "End", "Justify", "Start"]
_Anchor: TypeAlias = Literal[
    "Bottom",
    "BottomLeft",
    "BottomRight",
    "Center",
    "Left",
    "Right",
    "Top",
    "TopLeft",
    "TopRight",
]
_AnnotationKind: TypeAlias = Literal[
    "Ellipse",
    "FileAttachment",
    "FreeText",
    "Highlight",
    "Ink",
    "Line",
    "Link",
    "Media",
    "Model3d",
    "Note",
    "Other",
    "Polygon",
    "Polyline",
    "Popup",
    "Rectangle",
    "Redact",
    "RubberStamp",
    "Squiggly",
    "Strikeout",
    "Underline",
    "Widget",
]
_BlendMode: TypeAlias = Literal[
    "Color",
    "ColorBurn",
    "ColorDodge",
    "Darken",
    "Difference",
    "Exclusion",
    "HardLight",
    "Hue",
    "Lighten",
    "Luminosity",
    "Multiply",
    "Normal",
    "Overlay",
    "Saturation",
    "Screen",
    "SoftLight",
]
_BlockUnit: TypeAlias = Literal["Character", "Column", "Line", "Paragraph", "Word"]
_Boundary: TypeAlias = Literal["Art", "Bleed", "Crop", "Media", "Trim"]
_Capability: TypeAlias = Literal[
    "Conversion", "Ocr", "Printing", "Rendering", "Signing"
]
_ChangeStatus: TypeAlias = Literal["Allowed", "Disallowed", "Unchanged"]
_Cipher: TypeAlias = Literal["Aes128", "Aes256", "Rc4", "Unencrypted"]
_ColorSpace: TypeAlias = Literal["Cmyk", "Gray", "Rgb"]
_Digest: TypeAlias = Literal["Sha1", "Sha256", "Sha384", "Sha512"]
_ErrorCode: TypeAlias = Literal[
    "BudgetExceeded",
    "Busy",
    "Cancelled",
    "CapabilityMissing",
    "DocumentClosed",
    "IncrementalRefused",
    "InvalidArgument",
    "InvalidHeader",
    "InvalidPassword",
    "Io",
    "LimitExceeded",
    "LossRefused",
    "Malformed",
    "NotImplemented",
    "NotSeekable",
    "SignaturesWouldBreak",
    "StaleHandle",
    "Unsupported",
]
_FieldKind: TypeAlias = Literal[
    "Button", "Checkbox", "Dropdown", "List", "Radio", "Signature", "Text"
]
_FillRule: TypeAlias = Literal["EvenOdd", "NonZero"]
_FontKind: TypeAlias = Literal["TrueType", "Type0", "Type1", "Type3"]
_ImageFormat: TypeAlias = Literal[
    "Arw",
    "Avif",
    "Bmp",
    "Ccitt",
    "Cr2",
    "Cr3",
    "Dds",
    "Dicom",
    "Dng",
    "Dpx",
    "Emf",
    "Eps",
    "Gif",
    "Hdr",
    "Heif",
    "Ico",
    "Jbig2",
    "Jpeg",
    "Jpeg2000",
    "JpegXl",
    "Nef",
    "OpenExr",
    "Orf",
    "Pcx",
    "Png",
    "Pnm",
    "Psd",
    "Qoi",
    "Raf",
    "Rw2",
    "Svg",
    "Tga",
    "Tiff",
    "WebP",
    "Wmf",
    "Xbm",
    "Xpm",
]
_Imposition: TypeAlias = Literal["Booklet", "NUp", "Poster", "Tile"]
_LineEnding: TypeAlias = Literal["ClosedArrow", "OpenArrow", "Plain"]
_Optimization: TypeAlias = Literal[
    "CompressStreams", "Deduplicate", "Linearize", "ObjectStreams", "SubsetFonts"
]
_OutputFormat: TypeAlias = Literal[
    "Docx", "Html", "Json", "Markdown", "Text", "Xlsx", "Xml"
]
_Permission: TypeAlias = Literal[
    "Annotate", "Assemble", "Copy", "Edit", "FillForms", "Print", "PrintHighQuality"
]
_RasterFormat: TypeAlias = Literal["Heif", "Jpeg", "Png", "Tiff"]

@type_check_only
class _Reader(Protocol):
    def read(self, size: int, /) -> bytes: ...
    def seek(self, offset: int, whence: int = ..., /) -> int: ...
    def seekable(self) -> bool: ...

_RenderUsage: TypeAlias = Literal["Display", "Print"]
_Revocation: TypeAlias = Literal["Good", "Revoked", "Unknown"]
_SaveMode: TypeAlias = Literal["InPlace", "Incremental", "Rewrite"]
_SignatureKind: TypeAlias = Literal[
    "Approval",
    "Certification",
    "CertificationAnnotations",
    "CertificationForms",
    "DocumentTimestamp",
]
_SplitBy: TypeAlias = Literal["Bookmarks", "Pages", "Ranges", "Size"]
_Standard: TypeAlias = Literal[
    "FacturX",
    "Pdf",
    "PdfA1A",
    "PdfA1B",
    "PdfA2A",
    "PdfA2B",
    "PdfA2U",
    "PdfA3A",
    "PdfA3B",
    "PdfA3U",
    "PdfA4",
    "PdfA4E",
    "PdfA4F",
    "PdfE1",
    "PdfUa1",
    "PdfUa2",
    "PdfVt",
    "PdfX1A",
    "PdfX3",
    "PdfX4",
    "PdfX6",
]
_TextDirection: TypeAlias = Literal["Auto", "LeftToRight", "RightToLeft", "Vertical"]

class PdfError(Exception):
    code: _ErrorCode
    number: int
    message: str
    operation: str
    offset: int | None
    object_number: int | None
    io_cause: OSError | None

@final
class Source:
    @staticmethod
    def from_bytes(bytes: bytes) -> Source: ...  # noqa: A002 runtime keyword name
    @staticmethod
    def from_file(file: str | os.PathLike[str]) -> Source: ...
    @staticmethod
    def from_reader(reader: _Reader) -> Source: ...

@final
class Sink:
    @staticmethod
    def from_append(append: Callable[[bytes], object]) -> Sink: ...
    @staticmethod
    def from_file(file: str | os.PathLike[str]) -> Sink: ...
    @staticmethod
    def in_memory() -> Sink: ...
    def take_bytes(self) -> bytes: ...

@final
class ResourcePolicy:
    def __new__(
        cls,
        *,
        cache_limit: int | None = None,
        decoded_limit: int | None = None,
        depth_limit: int | None = None,
        memory_budget: int | None = None,
        object_limit: int | None = None,
        warning_limit: int | None = None,
    ) -> Self: ...

@final
class ObjectId:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @override
    def __hash__(self) -> int: ...
    def __new__(cls, number: int, generation: int) -> Self: ...
    @property
    def number(self) -> int: ...
    @property
    def generation(self) -> int: ...

@final
class Rect:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @property
    def x(self) -> float: ...
    @property
    def y(self) -> float: ...
    @property
    def width(self) -> float: ...
    @property
    def height(self) -> float: ...

@final
class Size:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @property
    def width(self) -> float: ...
    @property
    def height(self) -> float: ...

@final
class Matrix:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @property
    def m11(self) -> float: ...
    @property
    def m12(self) -> float: ...
    @property
    def m21(self) -> float: ...
    @property
    def m22(self) -> float: ...
    @property
    def dx(self) -> float: ...
    @property
    def dy(self) -> float: ...

@final
class AnnotationInfo:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @property
    def author(self) -> str: ...
    @property
    def color(self) -> str: ...
    @property
    def contents(self) -> str: ...
    @property
    def height(self) -> float: ...
    @property
    def icon(self) -> str: ...
    @property
    def kind(self) -> _AnnotationKind: ...
    @property
    def line_ending(self) -> _LineEnding: ...
    @property
    def modified(self) -> str: ...
    @property
    def name(self) -> str: ...
    @property
    def opacity(self) -> float: ...
    @property
    def path(self) -> str: ...
    @property
    def popup(self) -> bool: ...
    @property
    def quads(self) -> list[float]: ...
    @property
    def target(self) -> str: ...
    @property
    def width(self) -> float: ...
    @property
    def x(self) -> float: ...
    @property
    def y(self) -> float: ...

@final
class Annotation:
    def delete(self) -> None: ...
    @property
    def info(self) -> AnnotationInfo: ...
    def set_info(
        self,
        *,
        x: float | None = None,
        y: float | None = None,
        width: float | None = None,
        height: float | None = None,
        target: str | None = None,
        color: str | None = None,
        opacity: float | None = None,
        author: str | None = None,
        contents: str | None = None,
    ) -> None: ...

@final
class Annotations:
    def __iter__(self) -> Self: ...
    def __next__(self) -> Annotation: ...

@final
class Block:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @property
    def heading(self) -> int: ...
    @property
    def height(self) -> float: ...
    @property
    def text(self) -> str: ...
    @property
    def width(self) -> float: ...
    @property
    def x(self) -> float: ...
    @property
    def y(self) -> float: ...

@final
class Blocks:
    def __iter__(self) -> Self: ...
    def __next__(self) -> Block: ...

@final
class TextSpan:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @property
    def color(self) -> str: ...
    @property
    def font(self) -> str: ...
    @property
    def font_size(self) -> float: ...
    @property
    def height(self) -> float: ...
    @property
    def layer(self) -> None: ...
    @property
    def opacity(self) -> float: ...
    @property
    def text(self) -> str: ...
    @property
    def width(self) -> float: ...
    @property
    def x(self) -> float: ...
    @property
    def y(self) -> float: ...

@final
class TextSpans:
    def __iter__(self) -> Self: ...
    def __next__(self) -> TextSpan: ...

@final
class BookmarkInfo:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @override
    def __hash__(self) -> int: ...
    @property
    def bold(self) -> bool: ...
    @property
    def color(self) -> str: ...
    @property
    def italic(self) -> bool: ...
    @property
    def open(self) -> bool: ...
    @property
    def target(self) -> str: ...
    @property
    def title(self) -> str: ...

@final
class Bookmark:
    @property
    def children(self) -> Bookmarks: ...
    @property
    def info(self) -> BookmarkInfo: ...

@final
class Bookmarks:
    def __iter__(self) -> Self: ...
    def __next__(self) -> Bookmark: ...

@final
class FieldInfo:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @property
    def calculation_script(self) -> str: ...
    @property
    def choices(self) -> list[str]: ...
    @property
    def format_script(self) -> str: ...
    @property
    def height(self) -> float: ...
    @property
    def kind(self) -> _FieldKind: ...
    @property
    def name(self) -> str: ...
    @property
    def page(self) -> int | None: ...
    @property
    def read_only(self) -> bool: ...
    @property
    def required(self) -> bool: ...
    @property
    def tooltip(self) -> str: ...
    @property
    def validation_script(self) -> str: ...
    @property
    def value(self) -> str: ...
    @property
    def width(self) -> float: ...
    @property
    def x(self) -> float: ...
    @property
    def y(self) -> float: ...

@final
class Field:
    def delete(self) -> None: ...
    @property
    def info(self) -> FieldInfo: ...
    def set_value(self, *, value: str) -> None: ...

@final
class Fields:
    def __iter__(self) -> Self: ...
    def __next__(self) -> Field: ...

@final
class FontInfo:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @override
    def __hash__(self) -> int: ...
    @property
    def base_font(self) -> str: ...
    @property
    def embedded(self) -> bool: ...
    @property
    def kind(self) -> _FontKind: ...
    @property
    def subset(self) -> bool: ...

@final
class Font:
    @property
    def info(self) -> FontInfo: ...

@final
class Page:
    def add_annotation(
        self,
        data: Source | None,
        *,
        kind: _AnnotationKind = "Note",
        x: float = 0.0,
        y: float = 0.0,
        width: float = 0.0,
        height: float = 0.0,
        quads: list[float] = ...,
        path: str = "",
        line_ending: _LineEnding = "Plain",
        icon: str = "",
        popup: bool = False,
        target: str = "",
        name: str = "",
        color: str = "",
        opacity: float | None = None,
        author: str = "",
        contents: str = "",
    ) -> Annotation: ...
    @property
    def annotations(self) -> Annotations: ...
    def blocks(self, *, unit: _BlockUnit = "Paragraph") -> Blocks: ...
    def boundary(self, *, kind: _Boundary = "Crop") -> Rect: ...
    def draw_image(
        self,
        image: Source,
        mask: Source | None = None,
        layer: None = None,
        *,
        x: float = 0.0,
        y: float = 0.0,
        width: float | None = None,
        height: float | None = None,
        ignore_orientation: bool = False,
        format: _ImageFormat | None = None,  # noqa: A002 runtime keyword name
        frame: int = 0,
        opacity: float | None = None,
    ) -> None: ...
    def draw_path(
        self,
        layer: None = None,
        *,
        path: str = "",
        fill: str = "",
        fill_rule: _FillRule = "NonZero",
        stroke: str = "",
        stroke_width: float | None = None,
        dash: list[float] = ...,
        clip: str = "",
        pattern: str = "",
        pattern_size: float | None = None,
        opacity: float | None = None,
        blend_mode: _BlendMode = "Normal",
    ) -> None: ...
    def draw_text(
        self,
        layer: None = None,
        *,
        text: str = "",
        x: float = 0.0,
        y: float = 0.0,
        width: float | None = None,
        font: str = "",
        fallback: list[str] = ...,
        font_size: float | None = None,
        line_height: float | None = None,
        align: _Align = "Start",
        direction: _TextDirection = "Auto",
        color: str = "",
        opacity: float | None = None,
    ) -> None: ...
    def edit_text(
        self,
        *,
        x: float = 0.0,
        y: float = 0.0,
        width: float = 0.0,
        height: float = 0.0,
        text: str | None = None,
        font: str | None = None,
        fallback: list[str] = ...,
        font_size: float | None = None,
        color: str | None = None,
    ) -> None: ...
    @property
    def id(self) -> ObjectId: ...
    def render(
        self,
        sink: Sink,
        progress: Callable[[int, int], bool] | None = None,
        *,
        color_space: _ColorSpace = "Rgb",
        fit: int | None = None,
        format: _RasterFormat = "Png",  # noqa: A002 runtime keyword name
        hidden_layers: list[Never] | tuple[()] = ...,
        quality: int | None = None,
        resolution: int | None = None,
        usage: _RenderUsage = "Display",
    ) -> None: ...
    def rotate_by(self, *, degrees: int) -> None: ...
    @property
    def rotation(self) -> int: ...
    def scale_by(self, *, scale: float) -> None: ...
    def set_boundary(
        self,
        *,
        kind: _Boundary = "Crop",
        x: float,
        y: float,
        width: float,
        height: float,
    ) -> None: ...
    def set_rotation(self, *, degrees: int) -> None: ...
    @property
    def size(self) -> Size: ...
    def text(self, *, reading_order: bool = False) -> TextSpans: ...
    @property
    def user_space_matrix(self) -> Matrix: ...

@final
class Pages:
    def __iter__(self) -> Self: ...
    def __next__(self) -> Page: ...

@final
class Encryption:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @property
    def cipher(self) -> _Cipher: ...
    @property
    def certificate(self) -> bool: ...
    @property
    def restrictions(self) -> list[_Permission]: ...

@final
class Deviation:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @override
    def __hash__(self) -> int: ...
    @property
    def clause(self) -> str: ...
    @property
    def message(self) -> str: ...
    @property
    def object_number(self) -> int | None: ...
    @property
    def offset(self) -> int | None: ...
    @property
    def page(self) -> int | None: ...

@final
class Deviations:
    def __iter__(self) -> Self: ...
    def __next__(self) -> Deviation: ...

@final
class InfoDictionary:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @override
    def __hash__(self) -> int: ...
    @property
    def author(self) -> str: ...
    @property
    def created(self) -> str: ...
    @property
    def creator(self) -> str: ...
    @property
    def keywords(self) -> str: ...
    @property
    def modified(self) -> str: ...
    @property
    def producer(self) -> str: ...
    @property
    def subject(self) -> str: ...
    @property
    def title(self) -> str: ...

@final
class SaveReport:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @property
    def broken_signatures(self) -> list[str]: ...
    @property
    def length(self) -> int: ...

@final
class SignatureInfo:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @override
    def __hash__(self) -> int: ...
    @property
    def certificates(self) -> bytes: ...
    @property
    def contact(self) -> str: ...
    @property
    def digest(self) -> _Digest: ...
    @property
    def field(self) -> str: ...
    @property
    def kind(self) -> _SignatureKind: ...
    @property
    def location(self) -> str: ...
    @property
    def reason(self) -> str: ...
    @property
    def signer(self) -> str: ...
    @property
    def signing_time(self) -> str: ...
    @property
    def timestamp_time(self) -> str: ...

@final
class Verification:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @override
    def __hash__(self) -> int: ...
    @property
    def changes(self) -> _ChangeStatus: ...
    @property
    def intact(self) -> bool: ...
    @property
    def revocation(self) -> _Revocation: ...
    @property
    def trusted(self) -> bool: ...

@final
class Signature:
    @property
    def info(self) -> SignatureInfo: ...
    def verify(
        self,
        *,
        crls: bytes = b"",
        ocsp: bytes = b"",
        roots: bytes = b"",
        time: str = "",
    ) -> Verification: ...

@final
class Signatures:
    def __iter__(self) -> Self: ...
    def __next__(self) -> Signature: ...

@final
class PendingSignature:
    def finalize(
        self,
        *,
        private_key: bytes = b"",
        signature: bytes = b"",
        timestamp: bytes = b"",
    ) -> None: ...
    def to_sign(self) -> bytes: ...

@final
class Hit:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @property
    def height(self) -> float: ...
    @property
    def page(self) -> int: ...
    @property
    def text(self) -> str: ...
    @property
    def width(self) -> float: ...
    @property
    def x(self) -> float: ...
    @property
    def y(self) -> float: ...

@final
class Hits:
    def __iter__(self) -> Self: ...
    def __next__(self) -> Hit: ...

@final
class ImageFrame:
    @override
    def __eq__(self, other: object, /) -> bool: ...
    @property
    def height(self) -> int: ...
    @property
    def horizontal_resolution(self) -> float | None: ...
    @property
    def vertical_resolution(self) -> float | None: ...
    @property
    def width(self) -> int: ...

@final
class ImageFrames:
    def __iter__(self) -> Self: ...
    def __len__(self) -> int: ...
    def __next__(self) -> ImageFrame: ...

@final
class Documents:
    def __iter__(self) -> Self: ...
    def __next__(self) -> Document: ...

@final
class Document:
    @staticmethod
    def create(
        policy: ResourcePolicy | None = None,
        *,
        version: tuple[int, int] | None = None,
        cmap_names: list[str] = ...,
        cmaps: list[Source] = ...,
    ) -> Document: ...
    @staticmethod
    def open(
        source: Source,
        policy: ResourcePolicy | None = None,
        *,
        strict: bool = False,
        password: str = "",
        cmap_names: list[str] = ...,
        cmaps: list[Source] = ...,
    ) -> Document: ...
    def close(self) -> None: ...
    def __enter__(self) -> Self: ...
    def __exit__(
        self,
        kind: type[BaseException] | None,
        value: BaseException | None,
        traceback: TracebackType | None,
        /,
    ) -> None: ...
    def add_bookmark(
        self,
        parent: Bookmark | None = None,
        *,
        title: str = "",
        target: str = "",
        index: int | None = None,
        open: bool = False,  # noqa: A002 runtime keyword name
        bold: bool = False,
        italic: bool = False,
        color: str = "",
    ) -> Bookmark: ...
    def add_font(self, source: Source, *, whole: bool = False) -> Font: ...
    @property
    def bookmarks(self) -> Bookmarks: ...
    @property
    def fields(self) -> Fields: ...
    @property
    def version(self) -> tuple[int, int]: ...
    @property
    def has_changes(self) -> bool: ...
    @property
    def page_count(self) -> int: ...
    @property
    def pages(self) -> Pages: ...
    @property
    def catalog(self) -> ObjectId: ...
    @property
    def encryption(self) -> Encryption: ...
    @property
    def warnings(self) -> Deviations: ...
    @property
    def dropped_warnings(self) -> int: ...
    def object(self, object_id: ObjectId, /) -> str: ...
    @property
    def info_dictionary(self) -> InfoDictionary: ...
    def set_info_dictionary(
        self,
        *,
        author: str | None = None,
        created: str | None = None,
        creator: str | None = None,
        keywords: str | None = None,
        modified: str | None = None,
        producer: str | None = None,
        subject: str | None = None,
        title: str | None = None,
    ) -> None: ...
    def impose(
        self,
        progress: Callable[[int, int], bool] | None = None,
        *,
        columns: int | None = None,
        rows: int | None = None,
        margin: float = 0.0,
        sheet_width: float | None = None,
        sheet_height: float | None = None,
        kind: _Imposition = "NUp",
        allow_loss: bool = False,
    ) -> Document: ...
    def insert_blank_page(
        self,
        *,
        width: float | None = None,
        height: float | None = None,
        index: int | None = None,
    ) -> Page: ...
    def insert_pages(
        self,
        source: Document,
        /,
        *,
        pages: list[int] | None = None,
        index: int | None = None,
        allow_loss: bool = False,
    ) -> None: ...
    def page(self, *, index: int) -> Page: ...
    def apply_redactions(
        self,
        progress: Callable[[int, int], bool] | None = None,
        *,
        pages: list[int] | None = None,
    ) -> None: ...
    def replace_text(
        self,
        progress: Callable[[int, int], bool] | None = None,
        *,
        query: str,
        replacement: str = "",
        case_sensitive: bool = False,
        fallback: list[str] = ...,
        pages: list[int] | None = None,
        regex: bool = False,
        whole_words: bool = False,
    ) -> int: ...
    def stamp(
        self,
        image: Source | None = None,
        progress: Callable[[int, int], bool] | None = None,
        *,
        text: str = "",
        pages: list[int] | None = None,
        anchor: _Anchor = "Center",
        margin: float = 0.0,
        degrees: float = 0.0,
        under: bool = False,
        opacity: float | None = None,
        font: str = "",
        font_size: float | None = None,
        color: str = "",
        bates_start: int | None = None,
        width: float | None = None,
        height: float | None = None,
    ) -> None: ...
    def convert_to(
        self,
        sink: Sink,
        progress: Callable[[int, int], bool] | None = None,
        *,
        format: _OutputFormat = "Text",  # noqa: A002 runtime keyword name
        pages: list[int] | None = None,
    ) -> None: ...
    def prepare_signature(
        self,
        sink: Sink,
        progress: Callable[[int, int], bool] | None = None,
        *,
        certificates: bytes = b"",
        contact: str = "",
        digest: _Digest = "Sha256",
        field: str = "",
        kind: _SignatureKind = "Approval",
        location: str = "",
        reason: str = "",
    ) -> PendingSignature: ...
    def save(
        self,
        sink: Sink,
        progress: Callable[[int, int], bool] | None = None,
        *,
        allow_loss: bool = False,
        break_signatures: bool = False,
        cipher: _Cipher | None = None,
        color_space: _ColorSpace | None = None,
        image_quality: int | None = None,
        image_resolution: int | None = None,
        mode: _SaveMode = "Rewrite",
        optimizations: list[_Optimization] = ...,
        owner_password: str = "",
        recipients: bytes = b"",
        restrictions: list[_Permission] = ...,
        standards: list[_Standard] = ...,
        user_password: str = "",
        version: tuple[int, int] | None = None,
    ) -> SaveReport: ...
    def search(
        self,
        *,
        query: str,
        case_sensitive: bool = False,
        pages: list[int] | None = None,
        regex: bool = False,
        whole_words: bool = False,
    ) -> Hits: ...
    @property
    def signatures(self) -> Signatures: ...
    def split(
        self,
        *,
        by: _SplitBy = "Pages",
        count: int = 0,
        starts: list[int] = ...,
        allow_loss: bool = False,
    ) -> Documents: ...
    def stream_data(
        self, sink: Sink, object_id: ObjectId, /, *, decode: bool = False
    ) -> None: ...

def capabilities() -> list[_Capability]: ...
def header_version(data: bytes) -> tuple[int, int]: ...
def image_frames(source: Source) -> ImageFrames: ...
def library_version() -> str: ...
