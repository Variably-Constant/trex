//! The pixels cut: pixel rows as pixel tokens, runs, rows and superpixels.
//!
//! A pixel token is one pixel's bytes under a [`PixelForm`], which says how
//! they read: one to four channels at eight or sixteen bits a channel, and
//! the byte order of a sixteen-bit channel. The form rides in the token's
//! kind, so any reader decodes a pixel from the token and its bytes alone.
//! The [`PixelLayout`] of a reading carries the width and the height, which
//! place a token in the image; `@row` anchors a row's first pixel.
//!
//! The partition over the pixels is the runs inside each row:
//!
//! | Role | The run |
//! |---|---|
//! | `blank` | one color across a whole row |
//! | `flat` | one color held for two or more pixels inside a row |
//! | `textured` | the rest of a row |
//!
//! A run ends where its row ends, and the first role that fits a pixel wins
//! in that order. Over the partition the cut adds the `rows` layer,
//! one unit a row. Every run and row folds to a [`raster::Fold`]: how many
//! pixels, how many repeat their west, their magnitudes summed and their
//! flow votes.
//!
//! The axes over a pixel come from [`crate::raster`], read over the causal
//! neighborhood of the pixel's luma ([`PixelAxes`]); the 3x3 superpixel
//! around a pixel is computed at the pixel ([`patch`]).

use std::num::NonZeroU32;

use crate::detect::{Field, FieldValue};
use crate::lens::{CutInput, Cutting, Layout};
use crate::raster::{self, Around};
use crate::spill::{Placement, ReadError, Store, Writer};
use crate::supertoken::{Folds, Layer, Role, SuperToken, UnitsWriter};
use crate::token::{Token, TokenKind};

/// The most pixels a row has, which is what a BMP header can write.
const MAX_WIDTH: u64 = i32::MAX as u64;

/// How one pixel's bytes read: one to four channels at eight, sixteen or
/// thirty-two bits each, a wider channel little- or big-endian. Five bits,
/// so it rides in a token's kind.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PixelForm(u8);

const CHANNELS_MASK: u8 = 0b11;
const SIXTEEN_BIT: u8 = 1 << 2;
const BIG_BIT: u8 = 1 << 3;
const THIRTY_TWO_BIT: u8 = 1 << 4;

impl PixelForm {
    /// Red, green and blue at eight bits each, the form the `bmp` lens makes
    /// of a 24-bit image.
    pub const RGB8: PixelForm = PixelForm(2);

    /// Every form the cut makes: gray, gray and alpha, red-green-blue and
    /// red-green-blue-alpha, at eight bits, and at sixteen and thirty-two in
    /// either byte order.
    pub const ALL: [PixelForm; 20] = [
        PixelForm(0),
        PixelForm(1),
        PixelForm(2),
        PixelForm(3),
        PixelForm(SIXTEEN_BIT),
        PixelForm(SIXTEEN_BIT | BIG_BIT),
        PixelForm(1 | SIXTEEN_BIT),
        PixelForm(1 | SIXTEEN_BIT | BIG_BIT),
        PixelForm(2 | SIXTEEN_BIT),
        PixelForm(2 | SIXTEEN_BIT | BIG_BIT),
        PixelForm(3 | SIXTEEN_BIT),
        PixelForm(3 | SIXTEEN_BIT | BIG_BIT),
        PixelForm(THIRTY_TWO_BIT),
        PixelForm(THIRTY_TWO_BIT | BIG_BIT),
        PixelForm(1 | THIRTY_TWO_BIT),
        PixelForm(1 | THIRTY_TWO_BIT | BIG_BIT),
        PixelForm(2 | THIRTY_TWO_BIT),
        PixelForm(2 | THIRTY_TWO_BIT | BIG_BIT),
        PixelForm(3 | THIRTY_TWO_BIT),
        PixelForm(3 | THIRTY_TWO_BIT | BIG_BIT),
    ];

    /// The form of `channels` channels at `bits` each, 8, 16 or 32,
    /// big-endian where `big`; `None` for a channel count or a width no form
    /// has. An eight-bit channel has one byte order, so the flag reads as the
    /// form's own.
    #[must_use]
    pub fn new(channels: u32, bits: u32, big: bool) -> Option<PixelForm> {
        if !(1..=4).contains(&channels) {
            return None;
        }
        let mut code = (channels - 1) as u8;
        match bits {
            8 => return Some(PixelForm(code)),
            16 => code |= SIXTEEN_BIT,
            32 => code |= THIRTY_TWO_BIT,
            _ => return None,
        }
        if big {
            code |= BIG_BIT;
        }
        Some(PixelForm(code))
    }

    /// The form whose channels have `depth` bits each, one to thirty-two, in
    /// the fewest whole bytes of eight, sixteen and thirty-two bits,
    /// little-endian: the form in which a view keeps an image's stored values.
    #[must_use]
    pub fn holding(channels: u32, depth: u32) -> Option<PixelForm> {
        let bits = match depth {
            1..=8 => 8,
            9..=16 => 16,
            17..=32 => 32,
            _ => return None,
        };
        PixelForm::new(channels, bits, false)
    }

    /// The form's five-bit code, distinct for every form.
    #[must_use]
    pub fn code(self) -> u8 {
        self.0
    }

    /// The form of a code [`Self::code`] gave, or `None` for a code no form
    /// has.
    #[must_use]
    pub fn from_code(code: u8) -> Option<PixelForm> {
        PixelForm::ALL.into_iter().find(|f| f.0 == code)
    }

    /// The channels a pixel has.
    #[must_use]
    pub fn channels(self) -> u32 {
        u32::from(self.0 & CHANNELS_MASK) + 1
    }

    /// The bits one channel takes.
    #[must_use]
    pub fn bits(self) -> u32 {
        if self.0 & THIRTY_TWO_BIT != 0 {
            32
        } else if self.0 & SIXTEEN_BIT != 0 {
            16
        } else {
            8
        }
    }

    /// Whether a channel wider than a byte is big-endian.
    #[must_use]
    pub fn big(self) -> bool {
        self.0 & BIG_BIT != 0
    }

    /// The bytes one channel takes.
    #[must_use]
    pub fn channel_bytes(self) -> usize {
        self.bits() as usize / 8
    }

    /// The bytes one pixel takes.
    #[must_use]
    pub fn bytes(self) -> usize {
        self.channels() as usize * self.channel_bytes()
    }

    /// The largest value a channel writes: 255, 65535 or 2^32 - 1.
    #[must_use]
    pub fn max(self) -> u32 {
        largest(self.bits())
    }

    /// Whether the last channel is alpha: two channels are gray and alpha,
    /// four are red, green, blue and alpha.
    #[must_use]
    pub fn has_alpha(self) -> bool {
        matches!(self.channels(), 2 | 4)
    }

    /// Whether the pixel is gray, with or without alpha.
    #[must_use]
    pub fn gray(self) -> bool {
        self.channels() <= 2
    }

    /// The form as a layout names it: `rgb8`, `gray16be`, `rgba8`.
    #[must_use]
    pub fn label(self) -> String {
        let channels = match self.channels() {
            1 => "gray",
            2 => "ga",
            3 => "rgb",
            _ => "rgba",
        };
        let order = match (self.bits(), self.big()) {
            (8, _) => "",
            (_, true) => "be",
            (_, false) => "le",
        };
        format!("{channels}{}{order}", self.bits())
    }

    /// Channel `c` of the pixel in `bytes`, or `None` where they are not
    /// one pixel's worth or the pixel has no such channel.
    #[must_use]
    pub fn channel(self, bytes: &[u8], c: usize) -> Option<u32> {
        if bytes.len() != self.bytes() || c >= self.channels() as usize {
            return None;
        }
        let width = self.channel_bytes();
        let at = &bytes[c * width..(c + 1) * width];
        Some(match (width, at) {
            (1, [v]) => u32::from(*v),
            (_, [a, b]) if self.big() => u32::from(u16::from_be_bytes([*a, *b])),
            (_, [a, b]) => u32::from(u16::from_le_bytes([*a, *b])),
            (_, [a, b, c, d]) if self.big() => u32::from_be_bytes([*a, *b, *c, *d]),
            (_, [a, b, c, d]) => u32::from_le_bytes([*a, *b, *c, *d]),
            _ => return None,
        })
    }

    /// The pixel's red, green, blue and alpha: a gray pixel's gray on all
    /// three colors, and the form's largest value for an alpha the pixel
    /// has no channel for.
    #[must_use]
    pub fn rgba(self, bytes: &[u8]) -> Option<[u32; 4]> {
        self.rgba_at(self.bits(), bytes)
    }

    /// [`Self::rgba`] for a pixel whose channels store `depth` bits each:
    /// the largest value of `depth` bits for an alpha it has no channel for.
    #[must_use]
    pub fn rgba_at(self, depth: u32, bytes: &[u8]) -> Option<[u32; 4]> {
        let max = largest(depth);
        Some(match self.channels() {
            1 => {
                let g = self.channel(bytes, 0)?;
                [g, g, g, max]
            }
            2 => {
                let g = self.channel(bytes, 0)?;
                [g, g, g, self.channel(bytes, 1)?]
            }
            3 => [self.channel(bytes, 0)?, self.channel(bytes, 1)?, self.channel(bytes, 2)?, max],
            _ => [self.channel(bytes, 0)?, self.channel(bytes, 1)?, self.channel(bytes, 2)?, self.channel(bytes, 3)?],
        })
    }

    /// The pixel's luma, BT.601's weights rounded to the nearest whole
    /// value: a gray pixel's gray.
    #[must_use]
    pub fn luma(self, bytes: &[u8]) -> Option<u32> {
        let [r, g, b, _] = self.rgba(bytes)?;
        if self.gray() {
            return Some(r);
        }
        Some((299 * r + 587 * g + 114 * b + 500) / 1000)
    }

    /// The pixel as a hex color, two hex digits a channel at eight bits and
    /// four at sixteen, alpha last where the form has one: `#ff0000`,
    /// `#ff000080`, `#ffff00000000`; a gray pixel writes its gray on all
    /// three colors.
    #[must_use]
    pub fn hex(self, bytes: &[u8]) -> Option<String> {
        self.hex_at(self.bits(), bytes)
    }

    /// [`Self::hex`] for a pixel whose channels store `depth` bits each: its
    /// stored values, a hex digit for each four bits or part of four, so a
    /// one-bit white pixel is `#111` and a twelve-bit one `#fffffffff`.
    #[must_use]
    pub fn hex_at(self, depth: u32, bytes: &[u8]) -> Option<String> {
        let [r, g, b, a] = self.rgba_at(depth, bytes)?;
        let digits = depth.div_ceil(4) as usize;
        let mut out = format!("#{r:0digits$x}{g:0digits$x}{b:0digits$x}");
        if self.has_alpha() {
            out.push_str(&format!("{a:0digits$x}"));
        }
        Some(out)
    }

    /// Whether the pixel is the color `literal` writes, both read at sixteen
    /// bits, an eight-bit value as itself times 257; a literal with no alpha
    /// matches any alpha.
    #[must_use]
    pub fn is_color(self, bytes: &[u8], literal: &ColorLiteral) -> bool {
        self.is_color_at(self.bits(), bytes, literal)
    }

    /// [`Self::is_color`] for a pixel whose channels store `depth` bits each:
    /// the literal is read at that depth, each channel its value times the
    /// depth's largest value over the literal's, rounded to the nearest, so
    /// `#ff0000` is pure red at any depth and an eight-bit literal against a
    /// sixteen-bit pixel compares as before, at sixteen bits.
    #[must_use]
    pub fn is_color_at(self, depth: u32, bytes: &[u8], literal: &ColorLiteral) -> bool {
        let Some(own) = self.rgba_at(depth, bytes) else { return false };
        let (top, from) = (u128::from(largest(depth)), u128::from(largest(literal.bits)));
        let want = literal.rgba.map(|v| ((u128::from(v) * top + from / 2) / from) as u32);
        own[..3] == want[..3] && (!literal.alpha || own[3] == want[3])
    }

    /// The largest step a channel takes from `before` to `bytes`, two pixels
    /// of this form.
    #[must_use]
    pub fn step(self, before: &[u8], bytes: &[u8]) -> Option<u32> {
        let (a, b) = (self.rgba(before)?, self.rgba(bytes)?);
        let used = if self.has_alpha() { 4 } else { 3 };
        Some((0..used).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0))
    }
}

/// The red, green and blue that inks of cyan `c`, magenta `m`, yellow `y`
/// and black `k` leave, each `depth` bits: what each ink and the black let
/// through of their color, rounded, as Pillow gives it.
#[must_use]
pub fn cmyk_rgb(depth: u32, [c, m, y, k]: [u32; 4]) -> [u32; 3] {
    let max = u64::from(largest(depth));
    let left = |ink: u32| ((max.saturating_sub(u64::from(ink)) * max.saturating_sub(u64::from(k)) + max / 2) / max) as u32;
    [left(c), left(m), left(y)]
}

/// The largest value of `bits` bits, one to thirty-two.
#[must_use]
pub fn largest(bits: u32) -> u32 {
    if bits >= 32 { u32::MAX } else { (1u32 << bits) - 1 }
}

/// A color a predicate writes: `#rrggbb`, `#rrggbbaa`, `#rrrrggggbbbb` or
/// `#rrrrggggbbbbaaaa`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColorLiteral {
    pub rgba: [u32; 4],
    /// The bits a channel was written with, 8 or 16.
    pub bits: u32,
    /// Whether the literal wrote an alpha.
    pub alpha: bool,
}

impl ColorLiteral {
    /// The color `text` writes, or `None` for a text that is not a color.
    #[must_use]
    pub fn parse(text: &str) -> Option<ColorLiteral> {
        let digits = text.strip_prefix('#')?;
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let (per, alpha) = match digits.len() {
            6 => (2, false),
            8 => (2, true),
            12 => (4, false),
            16 => (4, true),
            _ => return None,
        };
        let mut rgba = [0u32; 4];
        for (i, slot) in rgba.iter_mut().enumerate().take(if alpha { 4 } else { 3 }) {
            *slot = match u32::from_str_radix(&digits[i * per..(i + 1) * per], 16) {
                Ok(v) => v,
                Err(_every_digit_was_checked_as_hex) => return None,
            };
        }
        if !alpha {
            rgba[3] = if per == 4 { 65535 } else { 255 };
        }
        Some(ColorLiteral { rgba, bits: if per == 4 { 16 } else { 8 }, alpha })
    }
}

/// Where a pixel token is in its image: its column and its row, from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelPlace {
    pub x: u32,
    pub y: u32,
}

/// Where an image's stored channel values are in the bytes its lens handed
/// over: rows of values from bit `first`, each row `stride` bits after the
/// one before it, each value as many bits as the layout's depth, read in
/// `order`; a pixel's channels one after another, or, where `plane` is
/// some, each channel in a plane of its own that many bits after the one
/// before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packing {
    pub first: u64,
    pub stride: u64,
    pub order: crate::bits::BitOrder,
    pub plane: Option<u64>,
}

/// Where an image's palette is in the bytes its lens handed over, after its
/// rows: `entries` colors of red, green, blue and alpha from byte `at`, each
/// channel eight bits, or sixteen little-endian where `wide`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub at: u64,
    pub entries: u32,
    pub wide: bool,
}

impl Palette {
    /// The bytes one entry takes.
    #[must_use]
    pub fn entry_bytes(self) -> usize {
        if self.wide { 8 } else { 4 }
    }

    /// The form in which a view gives a pixel's color: red, green and blue, with
    /// alpha where an entry of the palette in `bytes` is less than opaque,
    /// at the palette's eight or sixteen bits, little-endian.
    #[must_use]
    pub fn form(self, bytes: &[u8]) -> PixelForm {
        let bits: u32 = if self.wide { 16 } else { 8 };
        let opaque = largest(bits);
        let alpha = (0..self.entries).any(|i| self.color(bytes, i).is_some_and(|rgba| rgba[3] < opaque));
        PixelForm::new(if alpha { 4 } else { 3 }, bits, false).expect("three or four channels at 8 or 16 bits are a form")
    }

    /// The red, green, blue and alpha of entry `index` of the palette in
    /// `bytes`, or `None` for an index past its entries, or an entry past the
    /// bytes or past what an address of this machine reaches.
    #[must_use]
    pub fn color(self, bytes: &[u8], index: u32) -> Option<[u32; 4]> {
        if index >= self.entries {
            return None;
        }
        let each = self.entry_bytes();
        let at = self.at.checked_add(u64::from(index) * each as u64)?;
        if at > usize::MAX as u64 {
            return None;
        }
        let at = at as usize;
        let entry = bytes.get(at..at.checked_add(each)?)?;
        Some(if self.wide {
            [0, 1, 2, 3].map(|c| u32::from(u16::from_le_bytes([entry[2 * c], entry[2 * c + 1]])))
        } else {
            [0, 1, 2, 3].map(|c| u32::from(entry[c]))
        })
    }

    /// Each entry's color as a view of the image keeps it, `form`'s channels
    /// of [`Self::color`] at the palette's eight or sixteen bits,
    /// little-endian, an entry after another: `form.bytes()` bytes an entry,
    /// up to the first entry past the bytes in `bytes`.
    #[must_use]
    pub fn table(self, bytes: &[u8], form: PixelForm) -> Vec<u8> {
        let channels = form.channels() as usize;
        let mut table = Vec::with_capacity(self.entries as usize * form.bytes());
        for rgba in (0..self.entries).map_while(|index| self.color(bytes, index)) {
            for &channel in &rgba[..channels] {
                if self.wide {
                    table.extend_from_slice(&(channel as u16).to_le_bytes());
                } else {
                    table.push(channel as u8);
                }
            }
        }
        table
    }
}

/// Where a view of a palette image keeps each pixel's stored index, after
/// the colors in its tokens: from byte `at` of the view's bytes, one byte
/// an index, or two little-endian where `wide`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Indexes {
    pub at: u64,
    pub wide: bool,
}

/// The layout of an image: the form in which a view keeps each pixel, how
/// many pixels a row has, one or more, how many rows the image has, the bits
/// a channel's stored value takes, the first pixel in a view, where an
/// image's bytes keep its stored values packed, and, for an image whose
/// values are palette indexes, where its bytes keep the palette or where a
/// view of it keeps the indexes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelLayout {
    pub form: PixelForm,
    pub width: NonZeroU32,
    pub height: u32,
    /// The bits a channel's stored value takes, one to thirty-two; the
    /// form's own width where the bytes store whole bytes a channel.
    pub depth: u8,
    /// The first pixel in a view of an image; zero for the image.
    pub origin: u64,
    /// How an image's stored values are packed in the bytes the pixels cut
    /// read; `None` for a view, whose bytes keep each value in the form's
    /// bytes.
    pub packed: Option<Packing>,
    /// Where the palette is in the bytes of an image whose stored values are
    /// palette indexes; `None` for an image of direct colors, and for a view,
    /// whose tokens carry each pixel's color.
    pub palette: Option<Palette>,
    /// Where a view of a palette image keeps each pixel's stored index;
    /// `None` elsewhere.
    pub indexes: Option<Indexes>,
    /// Whether an image's four channels are cyan, magenta, yellow and black
    /// inks, which a view gives as the red, green and blue they leave.
    pub cmyk: bool,
}

impl PixelLayout {
    /// A view's layout, or an image's of whole bytes a channel: `form`'s
    /// own width a channel, rows `width` pixels wide, from the first pixel.
    #[must_use]
    pub fn of(form: PixelForm, width: NonZeroU32, height: u32) -> PixelLayout {
        PixelLayout { form, width, height, depth: form.bits() as u8, origin: 0, packed: None, palette: None, indexes: None, cmyk: false }
    }

    /// The stored index of the pixel at `x`, `y` of a view of a palette
    /// image, from the view's `bytes`; `None` for a view of direct colors, a
    /// pixel before the view's first, or an index past the bytes or past
    /// what an address of this machine reaches.
    #[must_use]
    pub fn index(self, bytes: &[u8], x: u32, y: u32) -> Option<u32> {
        let indexes = self.indexes?;
        let k = (u64::from(y) * u64::from(self.width.get()) + u64::from(x)).checked_sub(self.origin)?;
        let each: u64 = if indexes.wide { 2 } else { 1 };
        let at = indexes.at.checked_add(k.checked_mul(each)?)?;
        if at > usize::MAX as u64 {
            return None;
        }
        let at = at as usize;
        if indexes.wide {
            bytes.get(at..at.checked_add(2)?).map(|b| u32::from(u16::from_le_bytes([b[0], b[1]])))
        } else {
            bytes.get(at).map(|&b| u32::from(b))
        }
    }

    /// The bytes one row of a view takes, never zero.
    #[must_use]
    pub fn row_bytes(self) -> usize {
        self.form.bytes() * self.width.get() as usize
    }

    /// Where the pixel starting at byte `offset` of a view is.
    #[must_use]
    pub fn place(self, offset: usize) -> PixelPlace {
        let index = self.origin + (offset / self.form.bytes()) as u64;
        let width = u64::from(self.width.get());
        PixelPlace { x: (index % width) as u32, y: (index / width) as u32 }
    }

    /// The byte of a view the pixel at column `x` of row `y` starts at, or
    /// `None` for a pixel before the view's first or one whose byte no
    /// address of this machine reaches; a pixel past the view's last has an
    /// offset past its bytes, at which [`Self::pixel`] finds none.
    #[must_use]
    pub fn offset(self, x: u32, y: u32) -> Option<usize> {
        let index = (u64::from(y) * u64::from(self.width.get()) + u64::from(x)).checked_sub(self.origin)?;
        let at = index.checked_mul(self.form.bytes() as u64)?;
        (at <= usize::MAX as u64).then_some(at as usize)
    }

    /// The bytes of the pixel at `x`, `y`, where the view has one whole.
    #[must_use]
    pub fn pixel(self, bytes: &[u8], x: u32, y: u32) -> Option<&[u8]> {
        if x >= self.width.get() || y >= self.height {
            return None;
        }
        let at = self.offset(x, y)?;
        bytes.get(at..at + self.form.bytes())
    }

    /// The grid of the image's stored channel values: every channel's
    /// values in one grid where a pixel's channels are stored together, and
    /// channel `channel`'s plane where they are stored apart; `None` for a
    /// view, which has no packed values.
    #[must_use]
    pub fn values(self, channel: u32) -> Option<crate::bits::BitGrid> {
        let packed = self.packed?;
        let (first, across) = match packed.plane {
            Some(plane) => (packed.first + u64::from(channel) * plane, u64::from(self.width.get())),
            None => (packed.first, u64::from(self.width.get()) * u64::from(self.form.channels())),
        };
        let rows = u64::from(self.height);
        Some(crate::bits::BitGrid { first, stride: packed.stride, across, rows, last: across, width: u32::from(self.depth), order: packed.order })
    }

    /// The pixel at `x`, `y` with the nearest inside pixel standing in for a
    /// position past a border, as a superpixel reads its neighbors.
    #[must_use]
    pub fn pixel_clamped(self, bytes: &[u8], x: i64, y: i64) -> Option<&[u8]> {
        let cx = x.clamp(0, i64::from(self.width.get()) - 1) as u32;
        let cy = y.clamp(0, i64::from(self.height) - 1) as u32;
        self.pixel(bytes, cx, cy)
    }

    /// The rows in `bytes` under this layout, a row cut short by the end
    /// of the bytes counting as one.
    #[must_use]
    pub fn rows_in(self, bytes: usize) -> u32 {
        bytes.div_ceil(self.row_bytes()) as u32
    }

    /// The layout of an image whose bytes hold `channels` channels of
    /// `depth` bits a pixel, `width` pixels a row and `height` rows, packed:
    /// each row `row_bytes` bytes, or the fewest bytes its values fill where
    /// that is `None`; each channel in a plane of `plane_bytes` bytes where
    /// that is some; a value wider than a byte big-endian where `big`, and a
    /// narrower one read from each byte's lowest bit where `low_first`.
    ///
    /// # Errors
    ///
    /// A channel count outside 1 to 4, a depth outside 1 to 32, or rows that
    /// do not fit the given row bytes.
    #[allow(clippy::too_many_arguments)]
    pub fn packed(
        channels: u32,
        depth: u32,
        width: NonZeroU32,
        height: u32,
        big: bool,
        low_first: bool,
        row_bytes: Option<u64>,
        plane_bytes: Option<u64>,
    ) -> Result<PixelLayout, String> {
        let Some(form) = PixelForm::holding(channels, depth) else {
            return Err(format!("{channels} channels at {depth} bits, and an image has 1 to 4 channels of 1 to 32 bits"));
        };
        let across = u64::from(width.get()) * u64::from(depth) * if plane_bytes.is_some() { 1 } else { u64::from(channels) };
        let row_bits = match row_bytes {
            Some(bytes) if bytes * 8 < across => return Err(format!("rows of {bytes} bytes, short of the {across} bits a row's values take")),
            Some(bytes) => bytes * 8,
            None => across.div_ceil(8) * 8,
        };
        let order = match (depth.is_multiple_of(8) && depth > 8, big, low_first) {
            (true, true, _) | (false, _, false) => crate::bits::BitOrder::High,
            (true, false, _) | (false, _, true) => crate::bits::BitOrder::Low,
        };
        let packed = Packing { first: 0, stride: row_bits, order, plane: plane_bytes.map(|bytes| bytes * 8) };
        Ok(PixelLayout { form, width, height, depth: depth as u8, origin: 0, packed: Some(packed), palette: None, indexes: None, cmyk: false })
    }

    /// The layout as the fields its lens or detection gave: a lens's
    /// `width`, `height`, `channels` and `bits_per_channel`, the stored
    /// depth, with `row_bytes` and `plane_bytes` where its rows are padded
    /// or its planes apart and `fill_order` `low` where a byte's lowest bit
    /// comes first, or the measured detector's `width`, `channels`,
    /// `bits_per_channel` and `rows`; the depth is eight where no field names
    /// it, and a value wider than a byte little-endian unless `byte_order`
    /// says `big`. A `height` or `rows` of zero leaves the height to the
    /// bytes.
    ///
    /// # Errors
    ///
    /// The fields name a width of zero or past the widest row, a channel
    /// count outside 1 to 4, a depth outside 1 to 32, or rows that do not fit
    /// their row bytes.
    pub fn from_fields(fields: &[Field]) -> Result<Option<PixelLayout>, String> {
        let int = |name: &str| {
            fields.iter().find(|f| f.name == name).and_then(|f| match &f.value {
                FieldValue::Integer(n) => Some(*n),
                _ => None,
            })
        };
        let text = |name: &str| {
            fields.iter().find(|f| f.name == name).and_then(|f| match &f.value {
                FieldValue::Text(s) => Some(s.as_str()),
                _ => None,
            })
        };
        let (Some(count), Some(channels)) = (int("width"), int("channels")) else {
            return Ok(None);
        };
        // The fields of a sound carry a channel count too; an image's carry
        // a width, which no sound has.
        let width = match u32::try_from(count) {
            Ok(w) => NonZeroU32::new(w).filter(|w| u64::from(w.get()) <= MAX_WIDTH),
            Err(e) => return Err(format!("the fields give a width of {count}, and a row has 1 to {MAX_WIDTH} pixels ({e})")),
        };
        let Some(width) = width else {
            return Err(format!("the fields give a width of {count}, and a row has 1 to {MAX_WIDTH} pixels"));
        };
        // Eight bits a channel where no field names the depth.
        let bits = int("bits_per_channel").unwrap_or(8);
        let big = text("byte_order") == Some("big");
        let low_first = text("fill_order") == Some("low");
        let channels = match u32::try_from(channels) {
            Ok(c) => c,
            Err(e) => return Err(format!("the fields give {channels} channels, which no pixel form reads ({e})")),
        };
        let bits = match u32::try_from(bits) {
            Ok(b) => b,
            Err(e) => return Err(format!("the fields give {bits} bits a channel, which no pixel form reads ({e})")),
        };
        let height = match int("height").or_else(|| int("rows")) {
            Some(h) => match u32::try_from(h) {
                Ok(h) => h,
                Err(e) => return Err(format!("the fields give a height of {h}, which no layout carries ({e})")),
            },
            None => 0,
        };
        let mut layout = match PixelLayout::packed(channels, bits, width, height, big, low_first, int("row_bytes"), int("plane_bytes")) {
            Ok(layout) => layout,
            Err(e) => return Err(format!("the fields give {e}")),
        };
        // An image of palette indexes carries its palette after its rows.
        if let (Some(at), Some(entries)) = (int("palette_at"), int("palette_entries")) {
            let wide = match int("palette_bits") {
                None | Some(8) => false,
                Some(16) => true,
                Some(other) => return Err(format!("the fields give a palette of {other} bits a channel, and a palette has 8 or 16")),
            };
            let entries = match u32::try_from(entries) {
                Ok(n) => n,
                Err(e) => return Err(format!("the fields give a palette of {entries} entries, more than a palette can have ({e})")),
            };
            if channels != 1 {
                return Err(format!("the fields give a palette over {channels} channels, and a palette's index is one"));
            }
            layout.palette = Some(Palette { at, entries, wide });
        }
        // Four channels of inks read as the colors they leave.
        layout.cmyk = text("color") == Some("cmyk") && channels == 4;
        Ok(Some(layout))
    }

    /// The layout the measured pixel detector names for headerless bytes, as
    /// [`crate::measured::pixel_layout`] names it, eight bits a channel;
    /// `None` where the bytes do not read as pixel rows.
    #[must_use]
    pub fn detected(bytes: &[u8]) -> Option<PixelLayout> {
        let rows = crate::measured::pixel_layout(bytes)?;
        let width = NonZeroU32::new(rows.width as u32)?;
        // A channel count no image form has names no image.
        if !(1..=4).contains(&rows.channels) {
            return None;
        }
        let layout = PixelLayout::packed(rows.channels as u32, 8, width, rows.rows as u32, false, false, None, None);
        Some(layout.expect("1 to 4 channels of 8 bits in rows of the bytes they fill is a packed layout"))
    }

    /// Whether the image's values wider than a byte are big-endian: a view's
    /// form says, and a packed image's order, high bit first.
    #[must_use]
    pub fn big(self) -> bool {
        match self.packed {
            Some(packed) => self.depth > 8 && self.depth.is_multiple_of(8) && packed.order == crate::bits::BitOrder::High,
            None => self.form.big(),
        }
    }

    /// `base` with the keys of a lens body applied over it: `width=N`,
    /// `height=N`, `channels=N`, `bits=N`, one to thirty-two, `little` and
    /// `big`. With no base, `width` and `channels` are required. A body that
    /// sets the width, the channels or the bits lays rows out as the fewest
    /// bytes their values fill.
    ///
    /// # Errors
    ///
    /// A key the body does not have, a value that does not read, a form the
    /// keys do not name, or a layout the keys leave incomplete.
    pub fn with_params(base: Option<PixelLayout>, params: &[(String, String)]) -> Result<Option<PixelLayout>, String> {
        if params.is_empty() {
            return Ok(base);
        }
        let mut width = base.map(|b| b.width.get());
        let mut height = base.map(|b| b.height);
        let mut channels = base.map(|b| b.form.channels());
        let mut bits = base.map(|b| u32::from(b.depth));
        let mut big = base.map(PixelLayout::big);
        let mut reshaped = false;
        let number = |key: &str, value: &str| {
            value.parse::<u32>().map_err(|e| format!("{key}={value}: a whole number is expected ({e})"))
        };
        for (key, value) in params {
            match (key.as_str(), value.as_str()) {
                ("width", v) => (width, reshaped) = (Some(number("width", v)?), true),
                ("height", v) => height = Some(number("height", v)?),
                ("channels", v) => (channels, reshaped) = (Some(number("channels", v)?), true),
                ("bits", v) => (bits, reshaped) = (Some(number("bits", v)?), true),
                ("little", "") => big = Some(false),
                ("big", "") => big = Some(true),
                ("little" | "big", v) => return Err(format!("{key} takes no value, and {v:?} was given")),
                (k, _) => {
                    return Err(format!(
                        "{k} is not a key of the pixels lens; the keys are width, height, channels, bits, little and big"
                    ));
                }
            }
        }
        let (Some(width), Some(channels)) = (width, channels) else {
            let mut missing = Vec::new();
            if width.is_none() {
                missing.push("width");
            }
            if channels.is_none() {
                missing.push("channels");
            }
            return Err(format!("the body leaves the layout incomplete: it needs {}", missing.join(" and ")));
        };
        let Some(width) = NonZeroU32::new(width) else {
            return Err("width=0: a row has at least one pixel".to_string());
        };
        // Eight bits a channel where neither the body nor the fields name
        // the depth, and a height of zero, the rows in the bytes, where
        // neither names it.
        let bits = bits.unwrap_or(8);
        let big = big == Some(true);
        // Rows and planes as the fields laid them out, where the body keeps
        // their shape.
        let kept = base.and_then(|b| b.packed).filter(|_| !reshaped);
        let low_first = kept.is_some_and(|p| p.order == crate::bits::BitOrder::Low && bits < 8);
        let row_bytes = kept.map(|p| p.stride / 8);
        let plane_bytes = kept.and_then(|p| p.plane).map(|plane| plane / 8);
        let height = height.unwrap_or(0);
        match PixelLayout::packed(channels, bits, width, height, big, low_first, row_bytes, plane_bytes) {
            // A palette or inks the fields gave stay with the values where the
            // body keeps their shape.
            Ok(layout) => Ok(Some(PixelLayout {
                palette: base.and_then(|b| b.palette).filter(|_| !reshaped),
                cmyk: base.is_some_and(|b| b.cmyk) && !reshaped,
                ..layout
            })),
            Err(e) => Err(format!("channels={channels} at bits={bits}: {e}")),
        }
    }

    /// The layout as fields, under the names the image category documents:
    /// the stored depth as the bits a channel, and a palette's entries.
    #[must_use]
    pub fn fields(self) -> Vec<Field> {
        let mut out = vec![
            Field::int("width", u64::from(self.width.get())),
            Field::int("height", u64::from(self.height)),
            Field::int("channels", u64::from(self.form.channels())),
            Field::int("bits_per_channel", u64::from(self.depth)),
        ];
        if self.depth > 8 && self.depth.is_multiple_of(8) {
            out.push(Field::text("byte_order", if self.big() { "big" } else { "little" }));
        }
        if let Some(palette) = self.palette {
            out.push(Field::int("palette_entries", palette.entries));
        }
        out
    }
}

/// A pixel token's layout and its position in the image, with the image's
/// bytes, for the clauses that read its position or the superpixel around
/// it.
#[derive(Clone, Copy, Debug)]
pub struct PixelAt<'a> {
    pub layout: PixelLayout,
    pub place: PixelPlace,
    pub bytes: &'a [u8],
}

/// The 3x3 superpixel around a pixel, read on luma: its mean, least,
/// greatest and range, the gradient's size and octant at the center, and
/// how many of the eight neighbors equal the center pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Patch {
    pub mean: f64,
    pub min: u32,
    pub max: u32,
    pub range: u32,
    /// The size of the luma gradient: Sobel's sums over the patch, divided
    /// by four, so an edge from one level to another reads as the step
    /// between them.
    pub grad: f64,
    /// The gradient's octant through the plane's reflection group, `x` to
    /// the east and `y` down the image; [`crate::planar::NO_OCTANT`] for
    /// flat ground.
    pub dir: u8,
    pub flat: u8,
}

/// The superpixel around the pixel at `x`, `y` of `layout` over `bytes`;
/// past a border the nearest inside pixel is read. `None` where the image
/// has no such pixel.
#[must_use]
pub fn patch(bytes: &[u8], layout: PixelLayout, x: u32, y: u32) -> Option<Patch> {
    let form = layout.form;
    let center = layout.pixel(bytes, x, y)?;
    let (cx, cy) = (i64::from(x), i64::from(y));
    let mut luma = [[0u32; 3]; 3];
    let mut flat = 0u8;
    for (dy, row) in luma.iter_mut().enumerate() {
        for (dx, cell) in row.iter_mut().enumerate() {
            let neighbor = layout.pixel_clamped(bytes, cx + dx as i64 - 1, cy + dy as i64 - 1)?;
            *cell = form.luma(neighbor)?;
            if (dx, dy) != (1, 1) && neighbor == center {
                flat += 1;
            }
        }
    }
    let (mut min, mut max, mut sum) = (u32::MAX, 0u32, 0u64);
    for row in &luma {
        for &v in row {
            min = min.min(v);
            max = max.max(v);
            sum += u64::from(v);
        }
    }
    let l = |dy: usize, dx: usize| i64::from(luma[dy][dx]);
    let gx = (l(0, 2) + 2 * l(1, 2) + l(2, 2)) - (l(0, 0) + 2 * l(1, 0) + l(2, 0));
    let gy = (l(2, 0) + 2 * l(2, 1) + l(2, 2)) - (l(0, 0) + 2 * l(0, 1) + l(0, 2));
    Some(Patch {
        mean: sum as f64 / 9.0,
        min,
        max,
        range: max - min,
        grad: ((gx * gx + gy * gy) as f64).sqrt() / 4.0,
        dir: crate::planar::octant((gx, gy)),
        flat,
    })
}

/// The axes of [`crate::raster`] read over every pixel of an image, one
/// entry a token, on the luma of the causal neighborhood: the magnitude of
/// the change around the pixel, the flow's octant and size, the seam class
/// (0 a sharp horizontal edge, 3 none, 6 a sharp vertical one), how long a
/// run of pixels equal to their west has been held, the leaky level of the
/// prediction error along the scan, and the neighborhood's content address.
/// A token that is not a pixel reads zeros. Each axis is a store, in memory or
/// in the spill folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PixelAxes {
    pub magnitude: Store<u8>,
    pub flow: Store<Flow>,
    pub seam: Store<u8>,
    pub run: Store<u32>,
    pub leaky: Store<u8>,
    pub echo: Store<u64>,
}

/// A pixel's flow: the octant in which the change around it runs, and its
/// size. Its fields have fixed offsets in memory, so a store of them can go to a
/// spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flow {
    pub octant: u8,
    pub size: u8,
}

impl PixelAxes {
    /// The axes over `bytes` under `layout`, for `tokens` tokens of which the
    /// first `pixels` are pixels in row order. Each axis is written into a
    /// store made at the tokens' count, and each row's luma into a store made
    /// at the row's width, each placed by `place`.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holding a value it does not take, as
    /// [`ReadError::Invalid`]; a store the system would not make or write, as
    /// [`ReadError::Refused`].
    pub fn read(bytes: &[u8], layout: PixelLayout, tokens: usize, pixels: usize, place: &Placement) -> Result<PixelAxes, ReadError> {
        let form = layout.form;
        let width = layout.width.get() as usize;
        // The largest stored value, at most what the raster's readings take.
        let max = largest(u32::from(layout.depth)).min(i32::MAX as u32) as i32;
        let mut magnitude: Writer<u8> = Writer::placed(tokens, place)?;
        let mut flow: Writer<Flow> = Writer::placed(tokens, place)?;
        let mut seam: Writer<u8> = Writer::placed(tokens, place)?;
        let mut runs: Writer<u32> = Writer::placed(tokens, place)?;
        let mut levels: Writer<u8> = Writer::placed(tokens, place)?;
        let mut echo: Writer<u64> = Writer::placed(tokens, place)?;
        let rows = pixels.div_ceil(width);
        // Each row's luma, the one being read and the two above it.
        let (mut up2, mut up): (Option<Store<u16>>, Option<Store<u16>>) = (None, None);
        let mut leaky = raster::Leaky::default();
        for y in 0..rows {
            let in_row = (pixels - y * width).min(width);
            let mut row: Writer<u16> = Writer::placed(in_row, place)?;
            for x in 0..in_row {
                let at = (y * width + x) * form.bytes();
                row.push(form.luma(&bytes[at..at + form.bytes()]).unwrap_or(0) as u16);
            }
            let cur = row.finish()?;
            let mut run = 0u32;
            for x in 0..in_row {
                let i = y * width + x;
                let a = Around::read(&cur, up.as_deref(), up2.as_deref(), x, 1, 0);
                magnitude.push(raster::magnitude(&a));
                let (octant, size) = raster::flow(&a);
                flow.push(Flow { octant, size });
                seam.push(raster::seam(&a, max));
                echo.push(raster::echo(&a));
                let at = i * form.bytes();
                let same_as_west = x > 0 && bytes[at..at + form.bytes()] == bytes[at - form.bytes()..at];
                run = if same_as_west { run + 1 } else { 0 };
                runs.push(run);
                let error = (i32::from(cur[x]) - raster::med(&a)).unsigned_abs();
                leaky.feed(error);
                levels.push(leaky.level());
            }
            up2 = up.take();
            up = Some(cur);
        }
        // The tokens past the pixels read zeros.
        while magnitude.len() < tokens {
            magnitude.push(0);
            flow.push(Flow { octant: crate::planar::NO_OCTANT, size: 0 });
            seam.push(3);
            runs.push(0);
            levels.push(0);
            echo.push(0);
        }
        Ok(PixelAxes {
            magnitude: magnitude.finish()?,
            flow: flow.finish()?,
            seam: seam.finish()?,
            run: runs.finish()?,
            leaky: levels.finish()?,
            echo: echo.finish()?,
        })
    }
}

/// The pixels cut: `input`'s bytes as an image's stored values packed in
/// rows, under the layout the reading's fields give, or the one the measured
/// pixel detector names where they give none, with the lens body's keys
/// applied over either. The cut keeps the layout and no token for a pixel:
/// a position over it counts pixels, and a scan's tokens, its runs inside
/// each row and rows as a layer with their folds, and its axes over every
/// pixel are made from the layout over a view of the values, as
/// [`crate::bits::Atoms::view`] makes them.
///
/// # Errors
///
/// No layout: the fields name no image, the bytes do not read as pixel rows,
/// and the body gives none; or a body that does not read; or what
/// [`cut_as`] refuses.
pub fn cut(input: &CutInput<'_>) -> Result<Cutting, ReadError> {
    let from_fields = PixelLayout::from_fields(input.fields)?;
    let base = match from_fields {
        Some(layout) => Some(layout),
        None => PixelLayout::detected(input.bytes),
    };
    let Some(layout) = PixelLayout::with_params(base, input.params)? else {
        return Err(ReadError::Invalid(if input.fields.is_empty() {
            "no layout: the bytes do not read as pixel rows, and no {width=...,channels=...} body gives one".to_string()
        } else {
            "no layout: the reading's fields name no image, the bytes do not read as pixel rows, and no {width=...,channels=...} body gives one".to_string()
        }));
    };
    cut_as(input.bytes, layout)
}

/// [`cut`] under a layout already decided: a view's layout, of whole bytes a
/// channel, read as an image packed with no padding; a height of zero is the
/// rows in the bytes, the last one cut short by their end counting as one.
///
/// # Errors
///
/// None the layout of a view or a packed image raises; the result is a
/// `Result` for the cuts' one signature.
pub fn cut_as(bytes: &[u8], layout: PixelLayout) -> Result<Cutting, ReadError> {
    let mut layout = match layout.packed {
        Some(_) => layout,
        None => {
            let big = layout.form.bits() > 8 && layout.form.big();
            let packed = PixelLayout::packed(layout.form.channels(), layout.form.bits(), layout.width, layout.height, big, false, None, None);
            packed.map_err(ReadError::Invalid)?
        }
    };
    if layout.height == 0 {
        let pixels = pixels_held(layout, bytes.len() as u64 * 8);
        layout.height = pixels.div_ceil(u64::from(layout.width.get())) as u32;
    }
    Ok(Cutting {
        tokens: crate::repeats::Grammar::flat(Store::from(Vec::new())),
        supertokens: Store::from(Vec::new()),
        folds: Folds::None,
        layers: Vec::new(),
        layout: Some(Layout::Pixels(layout)),
        axes: None,
        notes: Vec::new(),
    })
}

/// How many pixels of a packed image's layout, in row order, have every
/// channel's value inside the first `bits` bits of its bytes: its whole rows,
/// up to its height where it has one, then the pixels of a row its bytes end
/// inside.
#[must_use]
pub fn pixels_held(layout: PixelLayout, bits: u64) -> u64 {
    let Some(packed) = layout.packed else {
        return bits / 8 / layout.form.bytes() as u64;
    };
    // A palette after the rows has no pixel.
    let bits = match layout.palette {
        Some(palette) => bits.min(palette.at.saturating_mul(8)),
        None => bits,
    };
    let (width, depth) = (u64::from(layout.width.get()), u64::from(layout.depth));
    let channels = u64::from(layout.form.channels());
    // The plane read last bounds every pixel; a pixel's channels together
    // take one plane's room.
    let (first, each) = match packed.plane {
        Some(plane) => (packed.first + (channels - 1) * plane, depth),
        None => (packed.first, channels * depth),
    };
    let reach = width * each;
    let whole = if bits >= first + reach { (bits - first - reach) / packed.stride.max(1) + 1 } else { 0 };
    let tail_start = first + whole * packed.stride;
    let tail = if bits > tail_start { ((bits - tail_start) / each).min(width) } else { 0 };
    let held = whole * width + if tail < width { tail } else { 0 };
    match layout.height {
        0 => held,
        height => held.min(u64::from(height) * width),
    }
}

/// The tokens, runs, rows and axes of a view: `bytes` holding each pixel's
/// channels in `layout`'s form, one token a pixel; the runs inside each row
/// as the partition and the rows as a layer, each unit with its fold; and
/// the axes over every pixel. Bytes past the last whole pixel are one token
/// of no kind. `place` decides where each structure is kept: the tokens and
/// the axes in stores made at the tokens' count, the runs and the rows
/// counted first, then written into stores made at their counts.
///
/// # Errors
///
/// `TREX_SPILL` holding a value it does not take, as [`ReadError::Invalid`];
/// a store the system would not make or write, as [`ReadError::Refused`].
pub(crate) fn cut_with(bytes: &[u8], layout: PixelLayout, place: &Placement) -> Result<Cutting, ReadError> {
    let pixel_bytes = layout.form.bytes();
    let pixels = bytes.len() / pixel_bytes;
    let layout = PixelLayout { height: if layout.height == 0 { layout.rows_in(pixels * pixel_bytes) } else { layout.height }, ..layout };
    let kind = TokenKind::Pixel(layout.form);
    // Bytes past the last whole pixel are one token of no kind.
    let tail = pixels * pixel_bytes < bytes.len();
    let count = pixels + usize::from(tail);
    let mut tokens: Writer<Token> = Writer::placed(count, place)?;
    for k in 0..pixels {
        tokens.push(Token::new(kind, k * pixel_bytes, (k + 1) * pixel_bytes));
    }
    if tail {
        tokens.push(Token::new(TokenKind::Other, pixels * pixel_bytes, bytes.len()));
    }
    let axes = PixelAxes::read(bytes, layout, count, pixels, place)?;
    let (supertokens, folds) = runs(bytes, layout, pixels, &axes, place)?;
    let layers = vec![rows(layout, pixels, &axes, place)?];
    Ok(Cutting {
        tokens: crate::repeats::Grammar::flat(tokens.finish()?),
        supertokens,
        folds: Folds::Pixels(folds),
        layers,
        layout: Some(Layout::Pixels(layout)),
        axes: Some(axes),
        notes: Vec::new(),
    })
}

/// The fold over the pixels `from..to` of an image, read from `axes`: how
/// many, how many repeat their west, their magnitudes summed, their flow
/// votes.
fn fold_over(axes: &PixelAxes, from: usize, to: usize) -> raster::Fold {
    let mut fold = raster::Fold::default();
    for i in from..to {
        fold.add(axes.run[i] > 0, axes.magnitude[i], axes.flow[i].octant);
    }
    fold
}

/// The runs inside each row of `bytes` under `layout`, the partition over
/// the pixels, each with its fold, counted first, then written into stores
/// placed by `place`.
///
/// # Errors
///
/// `TREX_SPILL` holding a value it does not take, as [`ReadError::Invalid`];
/// a store the system would not make or write, as [`ReadError::Refused`].
pub fn runs(bytes: &[u8], layout: PixelLayout, pixels: usize, axes: &PixelAxes, place: &Placement) -> Result<(Store<SuperToken>, Store<raster::Fold>), ReadError> {
    let pixel_bytes = layout.form.bytes();
    let mut count = 0usize;
    row_runs(bytes, layout, pixels, |_, _, _| count += 1);
    let mut units: UnitsWriter<raster::Fold> = UnitsWriter::new(count, place)?;
    row_runs(bytes, layout, pixels, |role, from, to| {
        units.push(SuperToken { start: from * pixel_bytes, end: to * pixel_bytes, depth: 0, role }, fold_over(axes, from, to));
    });
    Ok(units.finish()?)
}

/// Gives `put` each run inside each row of `bytes` under `layout`, its role
/// and its first pixel and the pixel after its last, in order.
fn row_runs(bytes: &[u8], layout: PixelLayout, pixels: usize, mut put: impl FnMut(Role, usize, usize)) {
    let width = layout.width.get() as usize;
    let pixel_bytes = layout.form.bytes();
    let mut emit = |role: Role, from: usize, to: usize| {
        if to > from {
            put(role, from, to);
        }
    };
    let same = |i: usize, j: usize| bytes[i * pixel_bytes..(i + 1) * pixel_bytes] == bytes[j * pixel_bytes..(j + 1) * pixel_bytes];
    let mut row_start = 0usize;
    while row_start < pixels {
        let row_end = (row_start + width).min(pixels);
        // A whole row of one color is blank.
        if row_end - row_start == width && (row_start + 1..row_end).all(|i| same(i, row_start)) {
            emit(Role::Blank, row_start, row_end);
            row_start = row_end;
            continue;
        }
        let mut textured_from = row_start;
        let mut i = row_start;
        while i < row_end {
            let mut j = i + 1;
            while j < row_end && same(j, i) {
                j += 1;
            }
            if j - i >= 2 {
                emit(Role::Textured, textured_from, i);
                emit(Role::Flat, i, j);
                textured_from = j;
            }
            i = j;
        }
        emit(Role::Textured, textured_from, row_end);
        row_start = row_end;
    }
}

/// The rows layer: one unit a row, with its fold, written into stores
/// placed by `place`.
///
/// # Errors
///
/// `TREX_SPILL` holding a value it does not take, as [`ReadError::Invalid`];
/// a store the system would not make or write, as [`ReadError::Refused`].
pub fn rows(layout: PixelLayout, pixels: usize, axes: &PixelAxes, place: &Placement) -> Result<Layer, ReadError> {
    let width = layout.width.get() as usize;
    let pixel_bytes = layout.form.bytes();
    // Each row from its first pixel to the pixel after its last.
    let each = |put: &mut dyn FnMut(usize, usize)| {
        let mut row_start = 0usize;
        while row_start < pixels {
            let row_end = (row_start + width).min(pixels);
            put(row_start, row_end);
            row_start = row_end;
        }
    };
    let mut count = 0usize;
    each(&mut |_, _| count += 1);
    let mut units: UnitsWriter<raster::Fold> = UnitsWriter::new(count, place)?;
    each(&mut |from, to| {
        units.push(SuperToken { start: from * pixel_bytes, end: to * pixel_bytes, depth: 0, role: Role::Row }, fold_over(axes, from, to));
    });
    let (units, folds) = units.finish()?;
    Ok(Layer::new("rows", units, Folds::Pixels(folds)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lens::{parse, read};

    fn corpus_dir() -> std::path::PathBuf {
        match std::env::var_os("TREX_CORPUS") {
            Some(dir) => std::path::PathBuf::from(dir),
            None => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
        }
    }

    /// The file at `path` under the corpus source `source`, whose directory
    /// tools/corpus.tsv names in its `#dir` lines.
    fn corpus_file(source: &str, path: &str) -> Vec<u8> {
        let dir = include_str!("../tools/corpus.tsv")
            .lines()
            .filter_map(|line| line.strip_prefix("#dir\t"))
            .find_map(|rest| rest.split_once('\t').filter(|(name, _)| *name == source).map(|(_, dir)| dir))
            .expect("the manifest names the source's directory");
        let file = corpus_dir().join(dir).join(path);
        std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", file.display()))
    }

    /// The byte spans `pattern` matches over `reading`.
    fn spans(pattern: &str, reading: &crate::lens::Reading) -> Vec<(usize, usize)> {
        let p = crate::parse(pattern).unwrap_or_else(|e| panic!("{pattern}: {}", e.msg));
        crate::engine::scan_reading(&p, reading)
            .unwrap_or_else(|e| panic!("{pattern}: {e}"))
            .iter()
            .map(|s| (s.start(), s.end()))
            .collect()
    }

    /// An image of rows of RGB pixels, each row written as `(r, g, b)`
    /// triples, read through `pixels{width=...,channels=3}`.
    fn image(rows: &[Vec<[u8; 3]>]) -> crate::lens::Reading {
        let width = rows[0].len();
        let bytes: Vec<u8> = rows.iter().flatten().flatten().copied().collect();
        read(&bytes, &parse(&format!("pixels{{width={width},channels=3}}")).expect("parses")).expect("reads")
    }

    const BLACK: [u8; 3] = [0, 0, 0];
    const WHITE: [u8; 3] = [255, 255, 255];
    const RED: [u8; 3] = [255, 0, 0];

    /// The cut made in the spill folder is the cut made in memory: the
    /// pixels, the runs and the rows with their folds, and every axis.
    #[test]
    fn the_cut_in_the_spill_folder_is_the_cut_in_memory() {
        let form = PixelForm::new(3, 8, false).expect("eight-bit RGB");
        let layout = PixelLayout::of(form, NonZeroU32::new(8).expect("eight pixels a row"), 0);
        // A blank row, a row with a flat run between textured pixels, and
        // rows of a gradient, with a byte past the last pixel.
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend(std::iter::repeat_n(WHITE, 8).flatten());
        bytes.extend([RED, BLACK, WHITE, WHITE, WHITE, RED, BLACK, RED].into_iter().flatten());
        for y in 0..4u8 {
            for x in 0..8u8 {
                bytes.extend([x * 30, y * 60, 255 - x * 30]);
            }
        }
        bytes.push(9);
        let folder = std::env::temp_dir().join(format!("trex-pixels-cut-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let spilled = cut_with(&bytes, layout, &Placement::Spill(folder.clone())).expect("cuts spilled");
        let in_memory = cut_with(&bytes, layout, &Placement::Measured).expect("cuts in memory");
        assert!(spilled.tokens.is_spilled() && spilled.supertokens.is_spilled(), "the pixels and the runs are spilled");
        assert_eq!(spilled.tokens.as_flat(), in_memory.tokens.as_flat());
        assert_eq!(spilled.supertokens, in_memory.supertokens);
        assert_eq!(spilled.axes, in_memory.axes);
        assert_eq!(spilled.layers[0].units, in_memory.layers[0].units);
        let data: &[u8] = &bytes;
        let folds = |cut: &Cutting| -> Vec<String> {
            std::iter::once((&cut.folds, cut.supertokens.len()))
                .chain(cut.layers.iter().map(|layer| (&layer.folds, layer.units.len())))
                .flat_map(|(folds, len)| (0..len).map(move |k| format!("{:?}", folds.get(k, data))))
                .collect()
        };
        assert_eq!(folds(&spilled), folds(&in_memory));
        assert_eq!(in_memory.axes.as_ref().map(|axes| axes.magnitude.len()), Some(in_memory.flat_tokens().len()), "an axis entry a token, the byte past the pixels among them");
        drop((spilled, in_memory));
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn every_form_reads_its_bytes_and_its_own_code() {
        for form in PixelForm::ALL {
            assert_eq!(PixelForm::from_code(form.code()), Some(form), "{}", form.label());
            assert_eq!(PixelForm::new(form.channels(), form.bits(), form.big()), Some(form), "{}", form.label());
        }
        let labels: Vec<String> = PixelForm::ALL.iter().map(|f| f.label()).collect();
        assert_eq!(labels[..4], ["gray8", "ga8", "rgb8", "rgba8"]);
        assert_eq!(labels[8..12], ["rgb16le", "rgb16be", "rgba16le", "rgba16be"]);
        assert_eq!(labels[12..], ["gray32le", "gray32be", "ga32le", "ga32be", "rgb32le", "rgb32be", "rgba32le", "rgba32be"]);
        // A view keeps a stored value of 1 to 32 bits in the fewest whole
        // bytes, little-endian.
        let held = |channels: u32, depth: u32| PixelForm::holding(channels, depth).map(PixelForm::label);
        assert_eq!(held(1, 1).as_deref(), Some("gray8"));
        assert_eq!(held(3, 12).as_deref(), Some("rgb16le"));
        assert_eq!(held(4, 24).as_deref(), Some("rgba32le"));
        assert_eq!((held(1, 0), held(1, 33), held(5, 8)), (None, None, None));
        // A stored value reads at its own depth: a one-bit gray of 1 is
        // white, a twelve-bit red of 4095 is pure red, and a literal is
        // scaled to the depth, rounded.
        let gray8 = PixelForm::new(1, 8, false).expect("gray8");
        let white = ColorLiteral::parse("#ffffff").expect("a color");
        assert!(gray8.is_color_at(1, &[1], &white) && !gray8.is_color_at(1, &[0], &white));
        assert_eq!(gray8.hex_at(1, &[1]), Some("#111".to_string()), "a digit for each four bits of the depth");
        let rgb16le = PixelForm::new(3, 16, false).expect("rgb16le");
        assert!(rgb16le.is_color_at(12, &[0xff, 0x0f, 0, 0, 0, 0], &ColorLiteral::parse("#ff0000").expect("a color")));
        assert_eq!(rgb16le.hex_at(12, &[0xff, 0x0f, 0, 0, 0, 0]), Some("#fff000000".to_string()));
        assert_eq!(rgb16le.rgba_at(12, &[0xff, 0x0f, 0, 0, 0, 0]), Some([4095, 0, 0, 4095]), "no alpha channel reads as opaque at the depth");
        assert!(gray8.is_color_at(4, &[8], &ColorLiteral::parse("#888888").expect("a color")), "0x88 of 255 is 8 of 15, rounded");
        assert_eq!(PixelForm::RGB8.rgba(&[255, 0, 0]), Some([255, 0, 0, 255]));
        assert_eq!(PixelForm::RGB8.luma(&[255, 255, 255]), Some(255));
        assert_eq!(PixelForm::RGB8.luma(&[255, 0, 0]), Some(76));
        assert_eq!(PixelForm::RGB8.hex(&[255, 0, 128]), Some("#ff0080".to_string()));
        let rgba16be = PixelForm::new(4, 16, true).expect("rgba16be");
        assert_eq!(rgba16be.hex(&[0xff, 0xff, 0, 0, 0, 0, 0x80, 0]), Some("#ffff000000008000".to_string()));
        assert_eq!(rgba16be.channel(&[0xff, 0xff, 0, 0, 0, 0, 0x80, 0], 3), Some(0x8000));
        let gray8 = PixelForm::new(1, 8, false).expect("gray8");
        assert_eq!(gray8.hex(&[7]), Some("#070707".to_string()));
        assert_eq!(gray8.luma(&[7]), Some(7));
        assert_eq!(PixelForm::RGB8.step(&[0, 0, 0], &[10, 200, 0]), Some(200));
        assert_eq!(PixelForm::RGB8.channel(&[1, 2], 0), None, "two bytes are not an rgb8 pixel");
        let red = ColorLiteral::parse("#ff0000").expect("a color");
        assert!(PixelForm::RGB8.is_color(&[255, 0, 0], &red));
        assert!(!PixelForm::RGB8.is_color(&[254, 0, 0], &red));
        let rgb16le = PixelForm::new(3, 16, false).expect("rgb16le");
        assert!(rgb16le.is_color(&[0xff, 0xff, 0, 0, 0, 0], &red), "#ff0000 is pure red at any depth");
        assert!(rgb16le.is_color(&[0xff, 0xff, 0, 0, 0, 0], &ColorLiteral::parse("#ffff00000000").expect("a color")));
        let half = ColorLiteral::parse("#ff000080").expect("a color with alpha");
        let rgba8 = PixelForm::new(4, 8, false).expect("rgba8");
        assert!(rgba8.is_color(&[255, 0, 0, 128], &half) && !rgba8.is_color(&[255, 0, 0, 255], &half));
        assert!(rgba8.is_color(&[255, 0, 0, 3], &red), "a literal with no alpha matches any alpha");
        assert_eq!(ColorLiteral::parse("#ff00"), None);
        assert_eq!(ColorLiteral::parse("ff0000"), None);
    }

    #[test]
    fn a_layout_places_a_byte_and_reads_the_fields_a_bmp_gives() {
        let four = NonZeroU32::new(4).expect("four pixels a row");
        let layout = PixelLayout::of(PixelForm::RGB8, four, 3);
        assert_eq!(layout.row_bytes(), 12);
        assert_eq!(layout.place(15), PixelPlace { x: 1, y: 1 });
        assert_eq!(layout.offset(1, 1), Some(15));
        assert_eq!(layout.rows_in(36), 3);
        assert_eq!(layout.rows_in(37), 4);
        // A view from the sixth pixel places its bytes from there, and has
        // no pixel before it.
        let view = PixelLayout { origin: 5, ..layout };
        assert_eq!(view.place(0), PixelPlace { x: 1, y: 1 });
        assert_eq!((view.offset(1, 1), view.offset(0, 1)), (Some(0), None));
        let wide = NonZeroU32::new(200).expect("200 pixels a row");
        let packed = |depth: u32| PixelLayout::packed(3, depth, wide, 133, false, false, None, None).expect("a packed layout");
        let fields = vec![
            Field::int("width", 200u32),
            Field::int("height", 133u32),
            Field::int("channels", 3u32),
            Field::int("bits_per_channel", 8u32),
        ];
        assert_eq!(PixelLayout::from_fields(&fields).expect("reads"), Some(packed(8)));
        let measured = vec![
            Field::int("row_length", 600u32),
            Field::int("channels", 3u32),
            Field::int("width", 200u32),
            Field::int("bits_per_channel", 8u32),
            Field::int("rows", 133u32),
        ];
        assert_eq!(PixelLayout::from_fields(&measured).expect("reads"), Some(packed(8)));
        let sound = vec![Field::text("encoding", "pcm"), Field::int("channels", 2u32), Field::int("bits_per_sample", 16u32)];
        assert!(PixelLayout::from_fields(&sound).expect("reads").is_none(), "a sound's fields lay out no image");
        let odd = vec![Field::int("width", 10u32), Field::int("channels", 5u32)];
        assert!(PixelLayout::from_fields(&odd).expect_err("five channels").contains("5 channels"));
        // Twelve bits a channel are stored values packed high bit first,
        // each row the fewest bytes they fill: 200 by 36 bits is 900 bytes.
        let deep = vec![Field::int("width", 200u32), Field::int("height", 133u32), Field::int("channels", 3u32), Field::int("bits_per_channel", 12u32)];
        let twelve = PixelLayout::from_fields(&deep).expect("reads").expect("a layout");
        assert_eq!((twelve.form.label(), twelve.depth), ("rgb16le".to_string(), 12));
        assert_eq!(twelve.packed, Some(Packing { first: 0, stride: 900 * 8, order: crate::bits::BitOrder::High, plane: None }));
        let padded = [deep.clone(), vec![Field::int("row_bytes", 904u32), Field::int("plane_bytes", 904u32 * 133)]].concat();
        let planar = PixelLayout::from_fields(&padded).expect("reads").expect("a layout");
        assert_eq!(planar.packed, Some(Packing { first: 0, stride: 904 * 8, order: crate::bits::BitOrder::High, plane: Some(904 * 8 * 133) }));
        let short = [deep, vec![Field::int("row_bytes", 899u32)]].concat();
        assert!(PixelLayout::from_fields(&short).expect_err("short rows").contains("rows of 899 bytes"));
        // Sixteen bits a channel read in the byte order the fields name.
        let little = vec![Field::int("width", 200u32), Field::int("channels", 3u32), Field::int("bits_per_channel", 16u32), Field::text("byte_order", "little")];
        let sixteen = PixelLayout::from_fields(&little).expect("reads").expect("a layout");
        assert!(!sixteen.big() && sixteen.packed.is_some_and(|p| p.order == crate::bits::BitOrder::Low));
        let big = [&little[..3], &[Field::text("byte_order", "big")]].concat();
        let sixteen = PixelLayout::from_fields(&big).expect("reads").expect("a layout");
        assert!(sixteen.big() && sixteen.packed.is_some_and(|p| p.order == crate::bits::BitOrder::High));
        let deeper = vec![Field::int("width", 10u32), Field::int("channels", 3u32), Field::int("bits_per_channel", 33u32)];
        assert!(PixelLayout::from_fields(&deeper).expect_err("33 bits").contains("1 to 32 bits"));
        // A width of zero is refused, and so is one past a u32.
        let empty = vec![Field::int("width", 0u32), Field::int("channels", 3u32)];
        assert!(PixelLayout::from_fields(&empty).expect_err("no width").contains("a width of 0"));
        let wide = vec![Field::int("width", 1u64 << 32), Field::int("channels", 3u32)];
        assert!(PixelLayout::from_fields(&wide).expect_err("too wide").contains("a width of 4294967296"));
    }

    #[test]
    fn a_body_overrides_any_key_and_names_what_it_leaves_out() {
        let params = |src: &str| -> Vec<(String, String)> {
            src.split(',')
                .map(|kv| match kv.split_once('=') {
                    Some((k, v)) => (k.to_string(), v.to_string()),
                    None => (kv.to_string(), String::new()),
                })
                .collect()
        };
        let layout = PixelLayout::with_params(None, &params("width=640,channels=3")).expect("reads").expect("a layout");
        assert_eq!((layout.form, layout.width.get(), layout.height), (PixelForm::RGB8, 640, 0));
        let base = PixelLayout::packed(3, 8, NonZeroU32::new(640).expect("640 pixels a row"), 480, false, false, None, None).expect("a packed layout");
        let over = PixelLayout::with_params(Some(base), &params("bits=16,big")).expect("reads").expect("a layout");
        assert_eq!((over.form.label(), over.depth, over.big(), over.width.get(), over.height), ("rgb16le".to_string(), 16, true, 640, 480));
        // A body that keeps the shape keeps the rows' padding the fields gave.
        let padded = PixelLayout::packed(1, 12, NonZeroU32::new(10).expect("ten pixels a row"), 4, false, false, Some(16), None).expect("a packed layout");
        let kept = PixelLayout::with_params(Some(padded), &params("height=2")).expect("reads").expect("a layout");
        assert_eq!((kept.packed.map(|p| p.stride), kept.height), (Some(128), 2));
        let reshaped = PixelLayout::with_params(Some(padded), &params("bits=8")).expect("reads").expect("a layout");
        assert_eq!(reshaped.packed.map(|p| p.stride), Some(80), "a new depth lays rows out as the bytes they fill");
        assert!(PixelLayout::with_params(None, &params("width=4,channels=1,bits=40")).expect_err("40 bits").contains("bits=40"));
        assert!(PixelLayout::with_params(None, &params("width=10")).expect_err("no channels").contains("needs channels"));
        assert!(PixelLayout::with_params(None, &params("channels=3")).expect_err("no width").contains("needs width"));
        assert!(PixelLayout::with_params(None, &params("width=0,channels=3")).expect_err("no width").contains("width=0"));
        assert!(PixelLayout::with_params(None, &params("rate=5,width=1,channels=1")).expect_err("no such key").contains("rate is not a key"));
    }

    /// A view of every pixel of `reading`, the reading a scan over it reads.
    fn whole(reading: &crate::lens::Reading) -> crate::lens::Reading {
        let atoms = reading.atoms().expect("the pixels cut keeps its layout");
        atoms.view(0, atoms.len()).expect("a view of every pixel")
    }

    #[test]
    fn the_corpus_bmp_reads_its_pixels_through_the_bmp_lens() {
        let bmp = corpus_file("file-type", "fixture/fixture.bmp");
        let reading = read(&bmp, &parse("bmp pixels").expect("parses")).expect("reads");
        assert_eq!(reading.path, ["bmp", "pixels"]);
        let layout = reading.pixels().expect("the cut carries its layout");
        assert_eq!((layout.form, layout.depth, layout.width.get(), layout.height), (PixelForm::RGB8, 8, 200, 133));
        // The cut keeps no token: its positions count pixels.
        assert!(reading.tokens.is_empty() && reading.supertokens.is_empty() && reading.axes.is_none());
        assert_eq!(reading.atoms().map(|atoms| atoms.len()), Some(200 * 133));
        // A scan's view has a token a pixel, the runs, the rows and the axes.
        let view = whole(&reading);
        assert_eq!(view.tokens.len(), 200 * 133);
        assert!(view.flat_tokens().iter().all(|t| matches!(t.kind, TokenKind::Pixel(_))));
        let covered: usize = view.supertokens.iter().map(|u| u.end - u.start).sum();
        assert_eq!(covered, view.bytes.len(), "the runs tile the image");
        assert!(view.supertokens.iter().all(|u| u.role.is_image()));
        let rows = view.layers.iter().find(|l| l.name == "rows").expect("a rows layer");
        assert_eq!(rows.units.len(), 133);
        assert!(rows.units.iter().all(|u| u.end - u.start == 600));
        assert_eq!(view.axes.as_ref().map(|axes| axes.magnitude.len()), Some(view.flat_tokens().len()));
        assert_eq!(spans(r"@row \{pixel}", &reading).len(), 133);
        assert_eq!(spans(r"\{pixel}{x=0}", &reading).len(), 133);
        assert_eq!(spans(r"\{pixel}{y=132}", &reading), (200 * 132..200 * 133).map(|p| (p, p + 1)).collect::<Vec<_>>(), "a span counts pixels");
        assert_eq!(reading.atoms().map(|atoms| atoms.byte_span(1, 2)), Some((3, 6)), "a pixel's bytes in the bmp lens's rows");
        // Detection reads a BMP through the bmp lens and the pixels cut.
        let auto = read(&bmp, &parse("detect").expect("parses")).expect("reads");
        assert_eq!(auto.path, ["bmp", "pixels"]);
        assert_eq!(auto.atoms().map(|atoms| atoms.len()), Some(200 * 133));
        // The pixels read as an image on their own, by the measured detector.
        let raw = read(&reading.bytes, &parse("pixels").expect("parses")).expect("reads");
        let detected = raw.pixels().expect("a layout");
        assert_eq!((detected.form, detected.width.get(), detected.height), (PixelForm::RGB8, 200, 133));
    }

    #[test]
    fn the_runs_take_the_image_roles_and_the_rows_fold() {
        // Four rows of six: a blank white row, a textured row with a flat run
        // of three, a blank black row, and a row of two flat runs.
        let img = image(&[
            vec![WHITE; 6],
            vec![RED, BLACK, WHITE, WHITE, WHITE, RED],
            vec![BLACK; 6],
            vec![RED, RED, RED, BLACK, BLACK, BLACK],
        ]);
        let roles: Vec<(Role, usize, usize)> = whole(&img).supertokens.iter().map(|u| (u.role, u.start / 3, u.end / 3)).collect();
        assert_eq!(
            roles,
            [
                (Role::Blank, 0, 6),
                (Role::Textured, 6, 8),
                (Role::Flat, 8, 11),
                (Role::Textured, 11, 12),
                (Role::Blank, 12, 18),
                (Role::Flat, 18, 21),
                (Role::Flat, 21, 24),
            ]
        );
        assert_eq!(spans(r"@super @super:blank \{pixel}", &img).len(), 2);
        assert_eq!(spans(r"@super @super:flat{>=3px} \{pixel}", &img).len(), 3);
        assert_eq!(spans(r"@super @super:flat{>3px} \{pixel}", &img).len(), 0);
        assert_eq!(spans(r"@super:textured \{pixel}", &img).len(), 3);
        // Rows: a blank row repeats its west at every pixel but the first,
        // five of six, so its flatness is 6 eighths; the last row 4 of 6.
        assert_eq!(spans(r"@row @super:row{flatness>=6} \{pixel}", &img).len(), 2);
        assert_eq!(spans(r"@row @super:row{flatness=5} \{pixel}", &img).len(), 1);
        assert_eq!(spans(r"@row @super:row{len=6px} \{pixel}", &img).len(), 4);
        // @super opens every run and every row: the rows and the partition
        // open together at a row's first pixel, and a run opens inside a row.
        assert_eq!(spans(r"@super \{pixel}", &img).len(), 7);
        assert_eq!(spans(r"@super @super:row{flatness=5} \{pixel}", &img).len(), 2, "the row's two runs open inside it");
        assert_eq!(spans(r"@row \{pixel}", &img).len(), 4);
        // Colors and channels.
        assert_eq!(spans(r"\{pixel}{=#ff0000}", &img).len(), 5);
        assert_eq!(spans(r"\{pixel}{r=255,g=0}", &img).len(), 5);
        assert_eq!(spans(r"\{pixel}{lum<100,!=#000000}", &img).len(), 5, "red's luma is 76");
        assert_eq!(spans(r"\{pixel}{x=0,y>0}", &img).len(), 3);
        // Edges: a step of 255 between black and white, 255 between red and
        // black (the red channel), none inside a flat run or at a row's
        // first pixel: three in the second row, one in the last.
        assert_eq!(spans(r"@edge>200 \{pixel}", &img).len(), 4);
        assert_eq!(spans(r"@edge>=255 \{pixel}", &img).len(), 4);
        assert_eq!(spans(r"@edge>0 \{pixel}", &img).len(), 4);
        assert_eq!(spans(r"@edge>0 \{pixel}{y=1}", &img).len(), 3);
        // The superpixel at a white pixel inside the flat run of row 1: its
        // neighbors above are white, below black, so its range is 255.
        assert_eq!(spans(r"\{pixel}{y=1,x=3,range=255}", &img).len(), 1);
        // Three superpixels are one luma throughout: the white pixel over
        // the white run, and the two black pixels at the end of the last row,
        // whose neighbors past the border are their nearest inside pixels.
        assert_eq!(spans(r"@super:patch{range=0} \{pixel}", &img), [(3, 4), (22, 23), (23, 24)], "a span counts pixels");
        assert_eq!(spans(r"\{pixel}{y=0,x=2,flat>=5}", &img).len(), 1, "the white pixel over the white run");
        // Over the blank white row the neighbors above and beside are white
        // everywhere, so each pixel's count turns on the three below it: the
        // pixel over the white run has all eight.
        assert_eq!(spans(r"\{pixel}{y=0,flat>=5}", &img).len(), 6);
        assert_eq!(spans(r"\{pixel}{y=0,flat=8}", &img), [(3, 4)]);
    }

    #[test]
    fn a_gradient_reads_its_size_and_direction() {
        // Luma growing to the east by 10 a pixel, three rows the same.
        let row: Vec<[u8; 3]> = (0..8u8).map(|i| [i * 10, i * 10, i * 10]).collect();
        let img = image(&[row.clone(), row.clone(), row]);
        // Sobel over a ramp of 10 a pixel: gx = 4 * 20 = 80, gy = 0, so the
        // size is 20 and the octant 0.
        assert_eq!(spans(r"\{pixel}{x=3,y=1,grad=20,dir=0}", &img).len(), 1);
        assert_eq!(spans(r"\{pixel}{y=1,x>0,x<7,grad=20}", &img).len(), 6);
        assert_eq!(spans(r"\{pixel}{y=1,x=4,mean=40}", &img).len(), 1);
        assert_eq!(spans(r"\{pixel}{y=1,x=4,min=30,max=50}", &img).len(), 1);
        // The causal axes: the change around a pixel is the differences along
        // its row and the row above, so every pixel with a west or a north
        // reads a magnitude of 3 and more, 22 of the 24; the first row's
        // first two pixels have no difference to read. `\M` is an atom over
        // the pixel itself.
        assert_eq!(spans(r"\M{>=3}", &img).len(), 22);
        assert_eq!(spans(r"\M{<1}", &img).len(), 2);
        assert!(!spans(r"@seam \{pixel}", &img).is_empty(), "a ramp changes along its rows and not down them, which the seam class reads");
        assert!(spans(r"@nested>=1 \{pixel}", &img).is_empty(), "no pixel repeats its west");
        let flat = image(&[vec![WHITE; 6], vec![WHITE; 6], vec![WHITE; 6]]);
        assert!(spans(r"@seam \{pixel}", &flat).is_empty(), "flat ground has no edge class");
        assert!(spans(r"\M{>=1}", &flat).is_empty());
        let img = image(&[vec![WHITE; 6], vec![WHITE, WHITE, WHITE, BLACK, BLACK, BLACK], vec![BLACK; 6]]);
        assert_eq!(spans(r"@seam \{pixel}", &img).len(), spans(r"@seam:token \{pixel}", &img).len());
        assert!(!spans(r"@seam \{pixel}", &img).is_empty(), "an edge runs through the middle row");
        assert_eq!(spans(r"@nested>=2 \{pixel}", &img).len(), 4 + 2 + 4, "a run held for two pixels and more");
        assert!(!spans(r"@echo>1 \{pixel}", &img).is_empty(), "the neighborhoods of a blank row recur");
    }

    #[test]
    fn headerless_rows_are_laid_out_by_the_body_and_refused_without_one() {
        let bytes: Vec<u8> = (0..60u8).collect();
        let reading = read(&bytes, &parse("pixels{width=5,channels=4}").expect("parses")).expect("reads");
        let layout = reading.pixels().expect("a layout");
        assert_eq!((layout.form.label(), layout.width.get(), layout.height), ("rgba8".to_string(), 5, 3));
        let held = |reading: &crate::lens::Reading| reading.atoms().map(|atoms| atoms.len());
        assert_eq!(held(&reading), Some(15));
        // Bytes past the last whole pixel are not a position.
        let ragged = read(&bytes[..58], &parse("pixels{width=5,channels=4}").expect("parses")).expect("reads");
        assert_eq!(held(&ragged), Some(14));
        let sixteen = read(&bytes, &parse("pixels{width=5,channels=3,bits=16,big}").expect("parses")).expect("reads");
        let layout = sixteen.pixels().expect("a layout");
        assert_eq!((layout.form.label(), layout.depth, layout.big()), ("rgb16le".to_string(), 16, true), "a view keeps the values little-endian");
        assert_eq!(held(&sixteen), Some(10));
        assert_eq!(spans(r"\{pixel}{r=1,g=515,b=1029}", &sixteen).len(), 1, "the first pixel's channels are 0x0001, 0x0203 and 0x0405");
        // Twelve bits a channel, packed high bit first: two gray pixels a
        // three bytes, 0x000 and 0x102 from the bytes 00 01 02.
        let twelve = read(&bytes[..3], &parse("pixels{width=2,channels=1,bits=12}").expect("parses")).expect("reads");
        assert_eq!(held(&twelve), Some(2));
        assert_eq!(spans(r"\{pixel}{=#000000}", &twelve), [(0, 1)]);
        assert_eq!(spans(r"\{pixel}{r=258}", &twelve), [(1, 2)]);
        let text = read(b"plain text of no layout", &parse("pixels").expect("parses")).expect_err("no layout");
        assert_eq!(text.kind(), crate::spill::ReadErrorKind::Invalid);
        assert!(text.to_string().contains("pixels: no layout: the bytes do not read as pixel rows"), "{text}");
        // A pattern reading an image over a sample stream is refused.
        let sound = read(&bytes, &parse("samples{bits=8,channels=1}").expect("parses")).expect("reads");
        let p = crate::parse(r"@row \{pixel}").expect("parses");
        assert!(crate::engine::scan_reading(&p, &sound).expect_err("no image").contains("is for a picture, and the input was read as sound"));
        let p = crate::parse(r"@frame \{sample}").expect("parses");
        assert!(crate::engine::scan_reading(&p, &reading).expect_err("no stream").contains("is for sound, and the input was read as a picture"));
    }

    #[test]
    fn the_pixel_predicates_and_anchors_parse_and_refuse_as_written() {
        for (pattern, says) in [
            (r"\{pixel}{=#ff00}", "is not a color"),
            (r"\{pixel}{r>300x}", "is not a number"),
            (r"@edge", "needs a step"),
            (r"@edge>300000", "0 to 65535"),
            (r"@super:row{period>1}", "no field `period`"),
            (r"@super:blank{>1s}", "takes no time"),
            (r"@super:wave{len>1px}", "takes no pixels"),
            (r"@super:patch{>5}", "name a field"),
        ] {
            let err = crate::parse(pattern).expect_err(pattern).msg;
            assert!(err.contains(says), "{pattern}: {err}");
        }
        assert!(crate::parse(r"@row @edge>=16 \{pixel}{a<255,lum>128,flat<8,dir=4}").is_ok());
        assert!(crate::parse(r"@super:patch{range<16,grad<4} \{pixel}").is_ok());
    }
}
