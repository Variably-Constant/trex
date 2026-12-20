//! A JPEG image read as its pixels: the markers walked, the tables kept, each
//! scan's codes decoded by the crate's own decoders for every process the
//! standard has in use, the coefficients dequantized and run through the
//! integer inverse DCT, chroma upsampled and the colors converted as libjpeg
//! does, so the rows equal libjpeg-turbo's byte for byte; with how each
//! pixel traces back to the codes of its block, for the lens that maps them.
//!
//! The processes: baseline and extended sequential Huffman coding at eight
//! and twelve bits, progressive coding with spectral selection and successive
//! approximation, lossless coding with its seven predictors, the arithmetic
//! coder of Annex D in sequential and progressive frames, and JPEG-LS.
//!
//! ```
//! assert!(trex::jpeg::is_jpeg(b"\xFF\xD8\xFF\xE0"));
//! assert!(!trex::jpeg::is_jpeg(b"GIF89a"));
//! ```

/// Whether `head` opens a JPEG: a start of image marker followed by another
/// marker.
#[must_use]
pub fn is_jpeg(head: &[u8]) -> bool {
    head.starts_with(&[0xFF, 0xD8, 0xFF])
}

/// The natural position of each coefficient in zigzag order, with extra
/// entries so a corrupt run past the end of a block reads a harmless slot.
const ZIGZAG: [usize; 80] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51,
    58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63,
];

/// The coding process a frame header names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Process {
    Baseline,
    Extended,
    Progressive,
    Lossless,
    Arithmetic,
    ArithmeticProgressive,
    JpegLs,
}

impl Process {
    /// The process a start of frame marker names; `None` for the
    /// hierarchical and lossless arithmetic frames, which are not read.
    fn of(marker: u8) -> Option<Process> {
        Some(match marker {
            0xC0 => Process::Baseline,
            0xC1 => Process::Extended,
            0xC2 => Process::Progressive,
            0xC3 => Process::Lossless,
            0xC9 => Process::Arithmetic,
            0xCA => Process::ArithmeticProgressive,
            0xF7 => Process::JpegLs,
            _ => return None,
        })
    }

    /// The name shown in a detection field.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Process::Baseline => "baseline",
            Process::Extended => "extended",
            Process::Progressive => "progressive",
            Process::Lossless => "lossless",
            Process::Arithmetic => "arithmetic",
            Process::ArithmeticProgressive => "arithmetic_progressive",
            Process::JpegLs => "jpeg_ls",
        }
    }

    fn is_dct(self) -> bool {
        !matches!(self, Process::Lossless | Process::JpegLs)
    }

    fn is_progressive(self) -> bool {
        matches!(self, Process::Progressive | Process::ArithmeticProgressive)
    }
}

/// One component of the frame: its identifier, its sampling factors, its
/// quantization table, the entropy tables the current scan gives it, its
/// size in samples, its size in blocks over the padded MCU grid, and what
/// has been decoded of it: coefficients for a DCT process, samples for a
/// lossless one.
#[derive(Clone, Debug)]
struct Comp {
    id: u8,
    h: usize,
    v: usize,
    tq: usize,
    dc_table: usize,
    ac_table: usize,
    width: usize,
    height: usize,
    blocks_w: usize,
    blocks_h: usize,
    coefs: Vec<i32>,
    samples: Vec<u16>,
    dc_pred: i32,
}

/// The frame header: the process, the sample precision, the image size, its
/// components, the largest sampling factors and the MCU grid.
#[derive(Clone, Debug)]
struct Frame {
    process: Process,
    precision: u8,
    width: usize,
    height: usize,
    comps: Vec<Comp>,
    hmax: usize,
    vmax: usize,
    mcus_x: usize,
    mcus_y: usize,
}

impl Frame {
    /// The frame a start of frame segment of type `marker` with data `d` at
    /// byte `at` describes.
    fn parse(marker: u8, d: &[u8], at: usize) -> Result<Frame, String> {
        let process = Process::of(marker).ok_or_else(|| {
            let kind = match marker {
                0xC5..=0xC7 | 0xCD..=0xCF => "a hierarchical frame",
                0xCB => "a lossless arithmetic frame",
                _ => "a frame of an unknown kind",
            };
            format!("{kind} (marker {marker:#04X}) at byte {at}, which is not read")
        })?;
        if d.len() < 6 {
            return Err(format!("a frame header of {} bytes at byte {at}, short of its first six", d.len()));
        }
        let (precision, height, width, n) = (d[0], usize::from(u16::from_be_bytes([d[1], d[2]])), usize::from(u16::from_be_bytes([d[3], d[4]])), usize::from(d[5]));
        let allowed = match process {
            Process::Lossless | Process::JpegLs => (2..=16).contains(&precision),
            Process::Baseline => precision == 8,
            _ => matches!(precision, 8 | 12),
        };
        if !allowed {
            return Err(format!("a sample precision of {precision} bits in a {} frame at byte {at}, which the process does not allow", process.name()));
        }
        if width == 0 {
            return Err(format!("a frame of width 0 at byte {at}"));
        }
        if height == 0 {
            return Err(format!("a frame of height 0 at byte {at}; the height a DNL marker would give is not read"));
        }
        if !(1..=4).contains(&n) || d.len() != 6 + 3 * n {
            return Err(format!("a frame header at byte {at} of {} bytes for {n} components", d.len()));
        }
        let mut comps = Vec::with_capacity(n);
        for i in 0..n {
            let (id, hv, tq) = (d[6 + 3 * i], d[7 + 3 * i], usize::from(d[8 + 3 * i]));
            let (h, v) = (usize::from(hv >> 4), usize::from(hv & 15));
            if !(1..=4).contains(&h) || !(1..=4).contains(&v) {
                return Err(format!("component {id} with sampling factors {h} by {v} at byte {at}, outside 1 to 4"));
            }
            if tq > 3 {
                return Err(format!("component {id} with quantization table {tq} at byte {at}, past table 3"));
            }
            comps.push(Comp { id, h, v, tq, dc_table: 0, ac_table: 0, width: 0, height: 0, blocks_w: 0, blocks_h: 0, coefs: Vec::new(), samples: Vec::new(), dc_pred: 0 });
        }
        if comps.len() == 1 {
            comps[0].h = 1;
            comps[0].v = 1;
        }
        let hmax = comps.iter().map(|c| c.h).max().unwrap_or(1);
        let vmax = comps.iter().map(|c| c.v).max().unwrap_or(1);
        let unit = if process.is_dct() { 8 } else { 1 };
        let mcus_x = width.div_ceil(unit * hmax);
        let mcus_y = height.div_ceil(unit * vmax);
        for c in &mut comps {
            c.width = (width * c.h).div_ceil(hmax);
            c.height = (height * c.v).div_ceil(vmax);
            c.blocks_w = mcus_x * c.h;
            c.blocks_h = mcus_y * c.v;
            if process.is_dct() {
                c.coefs = vec![0; c.blocks_w * c.blocks_h * 64];
            } else {
                c.samples = vec![0; c.blocks_w * c.blocks_h];
            }
        }
        Ok(Frame { process, precision, width, height, comps, hmax, vmax, mcus_x, mcus_y })
    }
}

/// A Huffman table as the decoder walks it: for each code length, the
/// largest code of that length, where its values start, and the smallest
/// code; with the values in code order.
#[derive(Clone, Debug)]
struct Huffman {
    maxcode: [i32; 18],
    valptr: [i32; 17],
    mincode: [i32; 17],
    values: Vec<u8>,
}

impl Huffman {
    /// The table a DHT segment gives after its class and destination byte:
    /// sixteen counts, then the values.
    fn parse(d: &[u8], at: usize) -> Result<(Huffman, usize), String> {
        if d.len() < 16 {
            return Err(format!("a Huffman table at byte {at} cut inside its sixteen counts"));
        }
        let counts: Vec<usize> = d[..16].iter().map(|&n| usize::from(n)).collect();
        let total: usize = counts.iter().sum();
        if total > 256 {
            return Err(format!("a Huffman table at byte {at} of {total} values, more than 256"));
        }
        let Some(values) = d.get(16..16 + total) else {
            return Err(format!("a Huffman table at byte {at} cut inside its {total} values"));
        };
        let mut table = Huffman { maxcode: [-1; 18], valptr: [0; 17], mincode: [0; 17], values: values.to_vec() };
        let (mut code, mut k) = (0i32, 0i32);
        for length in 1..=16 {
            let n = counts[length - 1] as i32;
            table.valptr[length] = k;
            table.mincode[length] = code;
            if n > 0 {
                code += n;
                k += n;
                table.maxcode[length] = code - 1;
                if code > (1 << length) {
                    return Err(format!("a Huffman table at byte {at} with more codes of {length} bits than the length holds"));
                }
            }
            code <<= 1;
        }
        table.maxcode[17] = i32::MAX;
        Ok((table, 16 + total))
    }
}

/// The entropy-coded bytes of a scan, read bit by bit from the high bit of
/// each byte down, with the stuffed zero after an 0xFF byte dropped (or, in
/// a JPEG-LS scan, the stuffed high bit of the byte after it), and a marker
/// ending the data: once one is met, the reader gives zero bits and keeps
/// the marker. The file index of each byte fetched is kept, so the byte
/// holding any bit can be named.
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u64,
    count: u32,
    marker: Option<(u8, usize)>,
    fetched: [usize; 8],
    ring: usize,
    ls: bool,
    after_ff: bool,
    fetched_bits: u64,
    /// The zero bits given past a marker or the end of the data. No data
    /// follows them, so they are the accumulator's lowest bits, and as many
    /// of them as it still holds are not bits of the data.
    padding: u32,
    /// Whether bits were wanted past the marker or the end of the data, so
    /// zeros were given: libjpeg's insufficient data, after which it leaves
    /// the rest of the scan's blocks as they are.
    exhausted: bool,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8], pos: usize, ls: bool) -> Bits<'a> {
        Bits { data, pos, acc: 0, count: 0, marker: None, fetched: [pos; 8], ring: 0, ls, after_ff: false, fetched_bits: 0, padding: 0, exhausted: false }
    }

    /// The bits of the data taken so far, counted over the file's bytes from
    /// where the reader started, stuffing included; a zero bit given past the
    /// data is none of them, so the count never falls.
    fn taken(&self) -> u64 {
        self.fetched_bits - u64::from(self.count.saturating_sub(self.padding))
    }

    /// Fetches one more byte into the accumulator, or zero bits past a
    /// marker or the end of the data.
    fn fetch(&mut self) {
        if self.marker.is_some() || self.pos >= self.data.len() {
            self.exhausted = true;
            self.acc <<= 8;
            self.count += 8;
            self.padding += 8;
            return;
        }
        let at = self.pos;
        let byte = self.data[at];
        if self.ls {
            if self.after_ff {
                self.after_ff = false;
                if byte & 0x80 != 0 {
                    self.marker = Some((byte, at - 1));
                    self.acc <<= 8;
                    self.count += 8;
                    self.padding += 8;
                    return;
                }
                self.pos += 1;
                self.note(at);
                self.acc = (self.acc << 7) | u64::from(byte);
                self.count += 7;
                self.fetched_bits += 8;
                return;
            }
            self.pos += 1;
            self.note(at);
            self.after_ff = byte == 0xFF;
            self.acc = (self.acc << 8) | u64::from(byte);
            self.count += 8;
            self.fetched_bits += 8;
            return;
        }
        if byte == 0xFF {
            let mut next = at + 1;
            while self.data.get(next) == Some(&0xFF) {
                next += 1;
            }
            match self.data.get(next) {
                Some(0) => {
                    self.pos = next + 1;
                    self.note(at);
                    self.acc = (self.acc << 8) | 0xFF;
                    self.count += 8;
                    self.fetched_bits += 8 * (next + 1 - at) as u64;
                }
                Some(&m) => {
                    self.marker = Some((m, next - 1));
                    self.exhausted = true;
                    self.acc <<= 8;
                    self.count += 8;
                    self.padding += 8;
                }
                None => {
                    self.pos = next;
                    self.exhausted = true;
                    self.acc <<= 8;
                    self.count += 8;
                    self.padding += 8;
                }
            }
            return;
        }
        self.pos += 1;
        self.note(at);
        self.acc = (self.acc << 8) | u64::from(byte);
        self.count += 8;
        self.fetched_bits += 8;
    }

    fn note(&mut self, at: usize) {
        self.fetched[self.ring] = at;
        self.ring = (self.ring + 1) % 8;
    }

    /// The file index of the byte fetched `back` fetches ago, 0 the latest.
    fn fetched_back(&self, back: usize) -> usize {
        self.fetched[(self.ring + 8 - 1 - back) % 8]
    }

    fn bit(&mut self) -> u32 {
        self.bits(1)
    }

    fn bits(&mut self, n: u32) -> u32 {
        while self.count < n {
            self.fetch();
        }
        self.count -= n;
        ((self.acc >> self.count) & ((1u64 << n) - 1)) as u32
    }

    /// `n` bits as the magnitude category `n` value: the low bits with the
    /// sign extended as Figure F.12 says.
    fn receive_extend(&mut self, n: u32) -> i32 {
        if n == 0 {
            return 0;
        }
        let v = self.bits(n) as i32;
        if v < (1 << (n - 1)) { v - (1 << n) + 1 } else { v }
    }

    /// The code `table` reads next.
    fn decode(&mut self, table: &Huffman) -> Result<u8, String> {
        let mut code = self.bit() as i32;
        let mut length = 1;
        while code > table.maxcode[length] {
            if length == 16 {
                return Err(format!("a Huffman code that is in no table near byte {}", self.position_next()));
            }
            code = (code << 1) | self.bit() as i32;
            length += 1;
        }
        let index = (table.valptr[length] + code - table.mincode[length]) as usize;
        table.values.get(index).copied().ok_or_else(|| format!("a Huffman code past its table's values near byte {}", self.position_next()))
    }

    /// The file index of the byte holding the next bit to be read.
    fn position_next(&self) -> usize {
        if self.count == 0 { self.pos } else { self.fetched_back(((self.count - 1) / 8) as usize) }
    }

    /// The file index just after the byte holding the last bit read.
    fn position_end(&self) -> usize {
        self.fetched_back((self.count / 8) as usize) + 1
    }

    /// Drops the bits of the byte in hand and finds where the scan's data
    /// ends: at the marker met, or at the next marker after the current
    /// position; the marker and its index, or `None` where the data runs to
    /// the end of the file.
    fn end_of_data(&mut self) -> Option<(u8, usize)> {
        if let Some(found) = self.marker {
            return Some(found);
        }
        let mut at = self.pos;
        while at + 1 < self.data.len() {
            if self.data[at] == 0xFF && self.data[at + 1] != 0 && self.data[at + 1] != 0xFF && !(self.ls && self.data[at + 1] < 0x80) {
                return Some((self.data[at + 1], at));
            }
            at += 1;
        }
        None
    }
}

/// A scan header: the components in the scan by their index in the frame,
/// the spectral band and the successive approximation bits.
#[derive(Clone, Debug)]
struct Scan {
    comps: Vec<usize>,
    ss: usize,
    se: usize,
    ah: u32,
    al: u32,
}

/// The decoder's state: the tables the markers gave, the frame, the marker
/// facts the color conversion reads, and the record of where each block's or
/// sample's codes are for the lens.
struct Decoder {
    quant: [Option<[i32; 64]>; 4],
    dc_huff: [Option<Huffman>; 4],
    ac_huff: [Option<Huffman>; 4],
    arith_dc: [(u32, u32); 4],
    arith_ac: [usize; 4],
    restart: usize,
    frame: Option<Frame>,
    jfif: bool,
    adobe: Option<u8>,
    ls_maxval: Option<u32>,
    ls_presets: Option<(i32, i32, i32, i32)>,
    ls_transform: u8,
    spans: Vec<(usize, usize)>,
    spans_recorded: bool,
    codes: Vec<u32>,
    segments: Vec<(usize, usize)>,
    order: Order,
    lossless_shift: u32,
    eobrun: u32,
    scans: usize,
    colors: Colors,
    /// The rows of the frame the data of its first Huffman-coded scan of the
    /// first component's DC reached, where it ran out before the last row.
    held_rows: Option<usize>,
}

impl Decoder {
    fn new() -> Decoder {
        Decoder {
            colors: Colors::Marked,
            quant: [None, None, None, None],
            dc_huff: [None, None, None, None],
            ac_huff: [None, None, None, None],
            arith_dc: [(0, 1); 4],
            arith_ac: [5; 4],
            restart: 0,
            frame: None,
            jfif: false,
            adobe: None,
            ls_maxval: None,
            ls_presets: None,
            ls_transform: 0,
            spans: Vec::new(),
            spans_recorded: false,
            codes: Vec::new(),
            segments: Vec::new(),
            order: Order::Pixel,
            lossless_shift: 0,
            eobrun: 0,
            scans: 0,
            held_rows: None,
        }
    }

    /// Records a code for the lens's map: the bits it took and the bytes it
    /// made, split where the bytes made pass what one entry holds.
    fn code(&mut self, bits: u32, mut made: usize) {
        let mut first = bits;
        loop {
            let part = made.min(0xFFFF);
            self.codes.push((first << 16) | part as u32);
            made -= part;
            first = 0;
            if made == 0 {
                return;
            }
        }
    }

    /// Reads a quantization table segment's data.
    fn dqt(&mut self, d: &[u8], at: usize) -> Result<(), String> {
        let mut p = 0;
        while p < d.len() {
            let (wide, id) = (d[p] >> 4, usize::from(d[p] & 15));
            if id > 3 || wide > 1 {
                return Err(format!("a quantization table numbered {id} with precision code {wide} at byte {}", at + p));
            }
            let size = if wide == 1 { 128 } else { 64 };
            let Some(body) = d.get(p + 1..p + 1 + size) else {
                return Err(format!("a quantization table at byte {} cut inside its {size} bytes", at + p));
            };
            let mut table = [0i32; 64];
            for (k, slot) in ZIGZAG.iter().take(64).enumerate() {
                table[*slot] = if wide == 1 { i32::from(u16::from_be_bytes([body[2 * k], body[2 * k + 1]])) } else { i32::from(body[k]) };
            }
            self.quant[id] = Some(table);
            p += 1 + size;
        }
        Ok(())
    }

    /// Reads a Huffman table segment's data.
    fn dht(&mut self, d: &[u8], at: usize) -> Result<(), String> {
        let mut p = 0;
        while p < d.len() {
            let (class, id) = (d[p] >> 4, usize::from(d[p] & 15));
            if id > 3 || class > 1 {
                return Err(format!("a Huffman table of class {class} numbered {id} at byte {}", at + p));
            }
            let (table, used) = Huffman::parse(&d[p + 1..], at + p + 1)?;
            if class == 0 {
                self.dc_huff[id] = Some(table);
            } else {
                self.ac_huff[id] = Some(table);
            }
            p += 1 + used;
        }
        Ok(())
    }

    /// Reads an arithmetic conditioning segment's data.
    fn dac(&mut self, d: &[u8], at: usize) -> Result<(), String> {
        if !d.len().is_multiple_of(2) {
            return Err(format!("an arithmetic conditioning segment of {} bytes at byte {at}", d.len()));
        }
        for pair in d.as_chunks::<2>().0 {
            let (class, id, cs) = (pair[0] >> 4, usize::from(pair[0] & 15), pair[1]);
            if id > 3 || class > 1 {
                return Err(format!("arithmetic conditioning of class {class} for table {id} at byte {at}"));
            }
            if class == 0 {
                let (l, u) = (u32::from(cs & 15), u32::from(cs >> 4));
                if l > u {
                    return Err(format!("arithmetic DC conditioning L={l} above U={u} at byte {at}"));
                }
                self.arith_dc[id] = (l, u);
            } else {
                if !(1..=63).contains(&cs) {
                    return Err(format!("arithmetic AC conditioning Kx={cs} at byte {at}, outside 1 to 63"));
                }
                self.arith_ac[id] = usize::from(cs);
            }
        }
        Ok(())
    }

    /// Reads a scan header and gives each component its tables.
    fn sos(&mut self, d: &[u8], at: usize) -> Result<Scan, String> {
        let frame = self.frame.as_mut().ok_or_else(|| format!("a start of scan at byte {at} before any frame header"))?;
        let n = usize::from(*d.first().ok_or_else(|| format!("an empty scan header at byte {at}"))?);
        if !(1..=4).contains(&n) || d.len() != 4 + 2 * n {
            return Err(format!("a scan header at byte {at} of {} bytes for {n} components", d.len()));
        }
        let mut comps = Vec::with_capacity(n);
        for i in 0..n {
            let (id, tables) = (d[1 + 2 * i], d[2 + 2 * i]);
            let Some(ci) = frame.comps.iter().position(|c| c.id == id) else {
                return Err(format!("a scan at byte {at} of component {id}, which the frame does not have"));
            };
            if comps.contains(&ci) {
                return Err(format!("a scan at byte {at} naming component {id} twice"));
            }
            let (dc, ac) = (usize::from(tables >> 4), usize::from(tables & 15));
            if dc > 3 || ac > 3 {
                return Err(format!("component {id} with entropy tables {dc} and {ac} at byte {at}, past table 3"));
            }
            frame.comps[ci].dc_table = dc;
            frame.comps[ci].ac_table = ac;
            comps.push(ci);
        }
        let (ss, se, ahal) = (usize::from(d[1 + 2 * n]), usize::from(d[2 + 2 * n]), d[3 + 2 * n]);
        let (ah, al) = (u32::from(ahal >> 4), u32::from(ahal & 15));
        match frame.process {
            Process::Progressive | Process::ArithmeticProgressive => {
                let ok = if ss == 0 { se == 0 } else { se >= ss && se <= 63 && n == 1 } && (ah == 0 || ah == al + 1) && al <= 13;
                if !ok {
                    return Err(format!("a progressive scan at byte {at} with Ss={ss} Se={se} Ah={ah} Al={al}, which the process does not allow"));
                }
            }
            Process::Lossless => {
                if !(1..=7).contains(&ss) || se != 0 || ah != 0 || al >= u32::from(frame.precision) {
                    return Err(format!("a lossless scan at byte {at} with predictor {ss} and point transform {al}, which the process does not allow"));
                }
            }
            Process::JpegLs => {
                if se > 2 {
                    return Err(format!("a JPEG-LS scan at byte {at} with interleave mode {se}, where the standard has 0, 1 and 2"));
                }
                if se == 0 && n != 1 || se > 0 && n != frame.comps.len() {
                    return Err(format!("a JPEG-LS scan at byte {at} of {n} components under interleave mode {se}"));
                }
            }
            _ => {
                // A sequential scan codes every coefficient of a block, so
                // its spectral range and successive approximation are read
                // as the process fixes them, 0 to 63 and none, whatever the
                // header writes, as libjpeg-turbo reads them.
                return Ok(Scan { comps, ss: 0, se: 63, ah: 0, al: 0 });
            }
        }
        Ok(Scan { comps, ss, se, ah, al })
    }

    /// Decodes a Huffman-coded scan's data from `start`; where the data ends.
    fn huffman_scan(&mut self, scan: &Scan, data: &[u8], start: usize) -> Result<usize, String> {
        let mut frame = self.frame.take().ok_or_else(|| "a scan before any frame header".to_string())?;
        let result = self.huffman_scan_in(&mut frame, scan, data, start);
        self.frame = Some(frame);
        result
    }

    fn huffman_scan_in(&mut self, frame: &mut Frame, scan: &Scan, data: &[u8], start: usize) -> Result<usize, String> {
        let progressive = frame.process.is_progressive();
        let single = scan.comps.len() == 1;
        let (mcus_x, mcus_y) = if single {
            let c = &frame.comps[scan.comps[0]];
            (c.width.div_ceil(8), c.height.div_ceil(8))
        } else {
            (frame.mcus_x, frame.mcus_y)
        };
        let record = scan.comps.contains(&0) && (!progressive || (scan.ss == 0 && scan.ah == 0)) && !self.spans_recorded;
        if record {
            self.spans_recorded = true;
        }
        for &ci in &scan.comps {
            frame.comps[ci].dc_pred = 0;
        }
        self.eobrun = 0;
        let mut bits = Bits::new(data, start, false);
        let mut block = [0i32; 64];
        // The last MCU decoded from the data rather than left as it was.
        let mut last_data: Option<usize> = None;
        for mcu in 0..mcus_x * mcus_y {
            if self.restart > 0 && mcu > 0 && mcu.is_multiple_of(self.restart) {
                // The restart marker due, taken as libjpeg's read_restart_marker
                // and jpeg_resync_to_restart take it: the one numbered for this
                // interval is passed; one of the next two, or a marker that is
                // no restart, is left in place and the interval reads as empty;
                // an earlier one, or a marker below SOF0, is skipped for the
                // next marker; data that ends is an empty interval too.
                let wanted = ((mcu / self.restart - 1) & 7) as u8;
                let mut found = bits.end_of_data();
                loop {
                    match found {
                        Some((marker, at)) if marker == 0xD0 + wanted => {
                            bits = Bits::new(data, at + 2, false);
                            break;
                        }
                        Some((marker, at)) if marker < 0xC0 || ((0xD0..=0xD7).contains(&marker) && marker - 0xD0 != (wanted + 1) & 7 && marker - 0xD0 != (wanted + 2) & 7) => {
                            found = Bits::new(data, at + 2, false).end_of_data();
                        }
                        Some((_, at)) => {
                            bits = Bits::new(data, at, false);
                            bits.exhausted = true;
                            break;
                        }
                        None => {
                            bits = Bits::new(data, data.len(), false);
                            bits.exhausted = true;
                            break;
                        }
                    }
                }
                for &ci in &scan.comps {
                    frame.comps[ci].dc_pred = 0;
                }
                self.eobrun = 0;
            }
            // Once the data has run out, libjpeg leaves every block after it
            // as it is: zero in a first scan, which comes out gray.
            let skip = bits.exhausted;
            if !skip {
                last_data = Some(mcu);
            }
            let (mx, my) = (mcu % mcus_x, mcu / mcus_x);
            for &ci in &scan.comps {
                let (h, v) = if single { (1, 1) } else { (frame.comps[ci].h, frame.comps[ci].v) };
                for by in 0..v {
                    for bx in 0..h {
                        let c = &frame.comps[ci];
                        let (col, row) = if single { (mx, my) } else { (mx * h + bx, my * v + by) };
                        let index = (row * c.blocks_w + col) * 64;
                        let began = bits.position_next();
                        block.copy_from_slice(&frame.comps[ci].coefs[index..index + 64]);
                        let dc = self.dc_huff[frame.comps[ci].dc_table].as_ref();
                        let ac = self.ac_huff[frame.comps[ci].ac_table].as_ref();
                        let mut pred = frame.comps[ci].dc_pred;
                        if skip {
                        } else if !progressive {
                            let (dc, ac) = (dc.ok_or_else(|| format!("no DC Huffman table {} for component {}", frame.comps[ci].dc_table, frame.comps[ci].id))?, ac.ok_or_else(|| format!("no AC Huffman table {} for component {}", frame.comps[ci].ac_table, frame.comps[ci].id))?);
                            block_sequential(&mut bits, dc, ac, &mut pred, &mut block)?;
                        } else if scan.ss == 0 && scan.ah == 0 {
                            let dc = dc.ok_or_else(|| format!("no DC Huffman table {} for component {}", frame.comps[ci].dc_table, frame.comps[ci].id))?;
                            let t = u32::from(bits.decode(dc)?);
                            if t > 15 {
                                return Err(format!("a DC category of {t} near byte {}", bits.position_next()));
                            }
                            pred += bits.receive_extend(t);
                            block[0] = pred << scan.al;
                        } else if scan.ss == 0 {
                            if bits.bit() == 1 {
                                block[0] |= 1 << scan.al;
                            }
                        } else if scan.ah == 0 {
                            let ac = ac.ok_or_else(|| format!("no AC Huffman table {} for component {}", frame.comps[ci].ac_table, frame.comps[ci].id))?;
                            self.eobrun = block_ac_first(&mut bits, ac, scan, self.eobrun, &mut block)?;
                        } else {
                            let ac = ac.ok_or_else(|| format!("no AC Huffman table {} for component {}", frame.comps[ci].ac_table, frame.comps[ci].id))?;
                            self.eobrun = block_ac_refine(&mut bits, ac, scan, self.eobrun, &mut block)?;
                        }
                        let c = &mut frame.comps[ci];
                        c.dc_pred = pred;
                        c.coefs[index..index + 64].copy_from_slice(&block);
                        if record && ci == 0 {
                            self.spans[row * c.blocks_w + col] = (began, bits.position_end().max(began));
                        }
                    }
                }
            }
        }
        if record {
            // An MCU row a scan reached holds rows of the image as tall as the
            // scan's MCU is: eight rows of the first component's blocks scaled to
            // the frame's rows.
            let reached = last_data.map_or(0, |mcu| mcu / mcus_x + 1);
            let unit = if single { 8 * frame.vmax / frame.comps[scan.comps[0]].v } else { 8 * frame.vmax };
            if reached * unit < frame.height {
                self.held_rows = Some(reached * unit);
            }
        }
        Ok(match bits.end_of_data() {
            Some((_, at)) => at,
            None => data.len(),
        })
    }
}

/// Decodes one block of a sequential scan into `block`, natural order.
fn block_sequential(bits: &mut Bits<'_>, dc: &Huffman, ac: &Huffman, pred: &mut i32, block: &mut [i32; 64]) -> Result<(), String> {
    let t = u32::from(bits.decode(dc)?);
    if t > 16 {
        return Err(format!("a DC category of {t} near byte {}", bits.position_next()));
    }
    *pred += bits.receive_extend(t);
    block[0] = *pred;
    let mut k = 1;
    while k < 64 {
        let rs = bits.decode(ac)?;
        let (r, s) = (usize::from(rs >> 4), u32::from(rs & 15));
        if s == 0 {
            if r == 15 {
                k += 16;
                continue;
            }
            break;
        }
        k += r;
        if k > 63 {
            return Err(format!("an AC run past the end of a block near byte {}", bits.position_next()));
        }
        block[ZIGZAG[k]] = bits.receive_extend(s);
        k += 1;
    }
    Ok(())
}

/// Decodes one block of a progressive AC first scan; the end-of-band run
/// left after it.
fn block_ac_first(bits: &mut Bits<'_>, ac: &Huffman, scan: &Scan, eobrun: u32, block: &mut [i32; 64]) -> Result<u32, String> {
    if eobrun > 0 {
        return Ok(eobrun - 1);
    }
    let mut k = scan.ss;
    while k <= scan.se {
        let rs = bits.decode(ac)?;
        let (r, s) = (usize::from(rs >> 4), u32::from(rs & 15));
        if s != 0 {
            k += r;
            if k > 63 {
                return Err(format!("an AC run past the end of a block near byte {}", bits.position_next()));
            }
            block[ZIGZAG[k]] = bits.receive_extend(s) << scan.al;
        } else if r == 15 {
            k += 15;
        } else {
            let mut run = 1u32 << r;
            if r > 0 {
                run += bits.bits(r as u32);
            }
            return Ok(run - 1);
        }
        k += 1;
    }
    Ok(0)
}

/// Decodes one block of a progressive AC refinement scan, as Figure G.7 and
/// libjpeg lay the steps out; the end-of-band run left after it.
fn block_ac_refine(bits: &mut Bits<'_>, ac: &Huffman, scan: &Scan, mut eobrun: u32, block: &mut [i32; 64]) -> Result<u32, String> {
    let p1 = 1i32 << scan.al;
    let m1 = -1i32 << scan.al;
    let mut k = scan.ss;
    if eobrun == 0 {
        while k <= scan.se {
            let rs = bits.decode(ac)?;
            let mut r = i32::from(rs >> 4);
            let mut s = i32::from(rs & 15);
            if s != 0 {
                s = if bits.bit() == 1 { p1 } else { m1 };
            } else if r != 15 {
                eobrun = 1 << r;
                if r > 0 {
                    eobrun += bits.bits(r as u32);
                }
                break;
            }
            loop {
                let coef = &mut block[ZIGZAG[k]];
                if *coef != 0 {
                    if bits.bit() == 1 && (*coef & p1) == 0 {
                        *coef += if *coef >= 0 { p1 } else { m1 };
                    }
                } else {
                    r -= 1;
                    if r < 0 {
                        break;
                    }
                }
                k += 1;
                if k > scan.se {
                    break;
                }
            }
            if s != 0 {
                if k > 63 {
                    return Err(format!("a refinement past the end of a block near byte {}", bits.position_next()));
                }
                block[ZIGZAG[k]] = s;
            }
            k += 1;
        }
    }
    if eobrun > 0 {
        while k <= scan.se {
            let coef = &mut block[ZIGZAG[k]];
            if *coef != 0 && bits.bit() == 1 && (*coef & p1) == 0 {
                *coef += if *coef >= 0 { p1 } else { m1 };
            }
            k += 1;
        }
        eobrun -= 1;
    }
    Ok(eobrun)
}

/// The probability estimation state machine of Table D.3: for each state its
/// Qe value, the next state after a less probable symbol, the next state
/// after a more probable symbol, and whether the symbols swap meaning; the
/// last entry is the fixed estimate of one half that the sign bits use.
const QE: [(u16, u8, u8, bool); 114] = [
    (0x5A1D, 1, 1, true), (0x2586, 14, 2, false), (0x1114, 16, 3, false), (0x080B, 18, 4, false), (0x03D8, 20, 5, false), (0x01DA, 23, 6, false), (0x00E5, 25, 7, false), (0x006F, 28, 8, false),
    (0x0036, 30, 9, false), (0x001A, 33, 10, false), (0x000D, 35, 11, false), (0x0006, 9, 12, false), (0x0003, 10, 13, false), (0x0001, 12, 13, false), (0x5A7F, 15, 15, true), (0x3F25, 36, 16, false),
    (0x2CF2, 38, 17, false), (0x207C, 39, 18, false), (0x17B9, 40, 19, false), (0x1182, 42, 20, false), (0x0CEF, 43, 21, false), (0x09A1, 45, 22, false), (0x072F, 46, 23, false), (0x055C, 48, 24, false),
    (0x0406, 49, 25, false), (0x0303, 51, 26, false), (0x0240, 52, 27, false), (0x01B1, 54, 28, false), (0x0144, 56, 29, false), (0x00F5, 57, 30, false), (0x00B7, 59, 31, false), (0x008A, 60, 32, false),
    (0x0068, 62, 33, false), (0x004E, 63, 34, false), (0x003B, 32, 35, false), (0x002C, 33, 9, false), (0x5AE1, 37, 37, true), (0x484C, 64, 38, false), (0x3A0D, 65, 39, false), (0x2EF1, 67, 40, false),
    (0x261F, 68, 41, false), (0x1F33, 69, 42, false), (0x19A8, 70, 43, false), (0x1518, 72, 44, false), (0x1177, 73, 45, false), (0x0E74, 74, 46, false), (0x0BFB, 75, 47, false), (0x09F8, 77, 48, false),
    (0x0861, 78, 49, false), (0x0706, 79, 50, false), (0x05CD, 48, 51, false), (0x04DE, 50, 52, false), (0x040F, 50, 53, false), (0x0363, 51, 54, false), (0x02D4, 52, 55, false), (0x025C, 53, 56, false),
    (0x01F8, 54, 57, false), (0x01A4, 55, 58, false), (0x0160, 56, 59, false), (0x0125, 57, 60, false), (0x00F6, 58, 61, false), (0x00CB, 59, 62, false), (0x00AB, 61, 63, false), (0x008F, 61, 32, false),
    (0x5B12, 65, 65, true), (0x4D04, 80, 66, false), (0x412C, 81, 67, false), (0x37D8, 82, 68, false), (0x2FE8, 83, 69, false), (0x293C, 84, 70, false), (0x2379, 86, 71, false), (0x1EDF, 87, 72, false),
    (0x1AA9, 87, 73, false), (0x174E, 72, 74, false), (0x1424, 72, 75, false), (0x119C, 74, 76, false), (0x0F6B, 74, 77, false), (0x0D51, 75, 78, false), (0x0BB6, 77, 79, false), (0x0A40, 77, 48, false),
    (0x5832, 80, 81, true), (0x4D1C, 88, 82, false), (0x438E, 89, 83, false), (0x3BDD, 90, 84, false), (0x34EE, 91, 85, false), (0x2EAE, 92, 86, false), (0x299A, 93, 87, false), (0x2516, 86, 71, false),
    (0x5570, 88, 89, true), (0x4CA9, 95, 90, false), (0x44D9, 96, 91, false), (0x3E22, 97, 92, false), (0x3824, 99, 93, false), (0x32B4, 99, 94, false), (0x2E17, 93, 86, false), (0x56A8, 95, 96, true),
    (0x4F46, 101, 97, false), (0x47E5, 102, 98, false), (0x41CF, 103, 99, false), (0x3C3D, 104, 100, false), (0x375E, 99, 93, false), (0x5231, 105, 102, false), (0x4C0F, 106, 103, false), (0x4639, 107, 104, false),
    (0x415E, 103, 99, false), (0x5627, 105, 106, true), (0x50E7, 108, 107, false), (0x4B85, 109, 103, false), (0x5597, 110, 109, false), (0x504F, 111, 107, false), (0x5A10, 110, 111, true), (0x5522, 112, 109, false),
    (0x59EB, 112, 111, true), (0x5A1D, 113, 113, false),
];

/// The statistics bin that always estimates one half.
const FIXED: u8 = 113;

/// The arithmetic decoder of Annex D over a scan's bytes: the code register
/// `c`, the interval `a` and the bit counter `ct`, with bytes fetched as the
/// interval renormalizes; a stuffed zero after 0xFF is dropped, and a marker
/// ends the data, after which the decoder takes zero bytes.
struct Arith<'a> {
    data: &'a [u8],
    pos: usize,
    c: u64,
    a: u32,
    ct: i32,
    marker: Option<(u8, usize)>,
}

impl<'a> Arith<'a> {
    fn new(data: &'a [u8], pos: usize) -> Arith<'a> {
        Arith { data, pos, c: 0, a: 0, ct: -16, marker: None }
    }

    fn byte(&mut self) -> u64 {
        if self.marker.is_some() {
            return 0;
        }
        let Some(&byte) = self.data.get(self.pos) else {
            return 0;
        };
        self.pos += 1;
        if byte != 0xFF {
            return u64::from(byte);
        }
        while self.data.get(self.pos) == Some(&0xFF) {
            self.pos += 1;
        }
        match self.data.get(self.pos) {
            Some(0) => {
                self.pos += 1;
                0xFF
            }
            Some(&m) => {
                self.marker = Some((m, self.pos - 1));
                0
            }
            None => 0,
        }
    }

    /// One binary decision under the statistics bin `st`.
    fn decide(&mut self, st: &mut u8) -> u32 {
        while self.a < 0x8000 {
            self.ct -= 1;
            if self.ct < 0 {
                let data = self.byte();
                self.c = (self.c << 8) | data;
                self.ct += 8;
                if self.ct < 0 {
                    self.ct += 1;
                    if self.ct == 0 {
                        self.a = 0x8000;
                    }
                }
            }
            self.a <<= 1;
        }
        let sv = *st;
        let (qe, lps, mps, swap) = QE[usize::from(sv & 0x7F)];
        let qe = u32::from(qe);
        let after_lps = lps | if swap { 0x80 } else { 0 };
        let mut sv = sv;
        self.a -= qe;
        let temp = u64::from(self.a) << self.ct;
        if self.c >= temp {
            self.c -= temp;
            if self.a < qe {
                self.a = qe;
                *st = (sv & 0x80) ^ mps;
            } else {
                self.a = qe;
                *st = (sv & 0x80) ^ after_lps;
                sv ^= 0x80;
            }
        } else if self.a < 0x8000 {
            if self.a < qe {
                *st = (sv & 0x80) ^ after_lps;
                sv ^= 0x80;
            } else {
                *st = (sv & 0x80) ^ mps;
            }
        }
        u32::from(sv >> 7)
    }

    /// Where the scan's data ends: the marker met, or the next marker after
    /// the bytes taken.
    fn end_of_data(&self) -> Option<(u8, usize)> {
        if let Some(found) = self.marker {
            return Some(found);
        }
        let mut at = self.pos;
        while at + 1 < self.data.len() {
            if self.data[at] == 0xFF && self.data[at + 1] != 0 && self.data[at + 1] != 0xFF {
                return Some((self.data[at + 1], at));
            }
            at += 1;
        }
        None
    }
}

/// The statistics of one arithmetic scan: the DC and AC bins of each table,
/// the conditioning context of each component in the scan, and the fixed bin.
struct Stats {
    dc: [[u8; 64]; 4],
    ac: [[u8; 256]; 4],
    context: [usize; 4],
    fixed: u8,
}

impl Stats {
    fn new() -> Stats {
        Stats { dc: [[0; 64]; 4], ac: [[0; 256]; 4], context: [0; 4], fixed: FIXED }
    }
}

/// Decodes the magnitude bits of a value whose category bit pattern starts at
/// `m`, as Figure F.24: the bins from `st` on.
fn arith_magnitude(coder: &mut Arith<'_>, bins: &mut [u8], st: usize, mut m: i32, sign: u32) -> i32 {
    let mut v = m;
    let st = st + 14;
    m >>= 1;
    while m != 0 {
        if coder.decide(&mut bins[st]) == 1 {
            v |= m;
        }
        m >>= 1;
    }
    v += 1;
    if sign == 1 { -v } else { v }
}

/// Decodes a DC difference as Figures F.19 to F.24 and adds it to the
/// component's prediction; the new prediction.
fn arith_dc(coder: &mut Arith<'_>, stats: &mut Stats, table: usize, slot: usize, conditioning: (u32, u32), pred: i32) -> Result<i32, String> {
    let mut st = stats.context[slot];
    if coder.decide(&mut stats.dc[table][st]) == 0 {
        stats.context[slot] = 0;
        return Ok(pred);
    }
    let sign = coder.decide(&mut stats.dc[table][st + 1]);
    st += 2 + sign as usize;
    let mut m = coder.decide(&mut stats.dc[table][st]) as i32;
    if m != 0 {
        st = 20;
        while coder.decide(&mut stats.dc[table][st]) == 1 {
            m <<= 1;
            if m == 0x8000 {
                return Err("an arithmetic DC magnitude past fifteen bits".to_string());
            }
            st += 1;
        }
    }
    let (l, u) = conditioning;
    stats.context[slot] = if m < (1i32 << l) >> 1 {
        0
    } else if m > (1i32 << u) >> 1 {
        12 + 4 * sign as usize
    } else {
        4 + 4 * sign as usize
    };
    let v = arith_magnitude(coder, &mut stats.dc[table], st, m, sign);
    Ok((pred + v) & 0xFFFF)
}

/// Decodes the AC coefficients of a block as Figure F.20, over the `band`
/// of first and last coefficient and the bits to shift each left by.
fn arith_ac(coder: &mut Arith<'_>, stats: &mut Stats, table: usize, kx: usize, band: (usize, usize, u32), block: &mut [i32; 64]) -> Result<(), String> {
    let (ss, se, al) = band;
    let mut k = ss;
    while k <= se {
        let mut st = 3 * (k - 1);
        if coder.decide(&mut stats.ac[table][st]) == 1 {
            break;
        }
        while coder.decide(&mut stats.ac[table][st + 1]) == 0 {
            st += 3;
            k += 1;
            if k > se {
                return Err("an arithmetic AC run past the end of the band".to_string());
            }
        }
        let sign = coder.decide(&mut stats.fixed);
        st += 2;
        let mut m = coder.decide(&mut stats.ac[table][st]) as i32;
        if m != 0 && coder.decide(&mut stats.ac[table][st]) == 1 {
            m <<= 1;
            st = if k <= kx { 189 } else { 217 };
            while coder.decide(&mut stats.ac[table][st]) == 1 {
                m <<= 1;
                if m == 0x8000 {
                    return Err("an arithmetic AC magnitude past fifteen bits".to_string());
                }
                st += 1;
            }
        }
        let v = arith_magnitude(coder, &mut stats.ac[table], st, m, sign);
        block[ZIGZAG[k]] = v << al;
        k += 1;
    }
    Ok(())
}

/// Refines the AC coefficients `ss..=se` of a block in a successive
/// approximation scan, as libjpeg's arithmetic refinement does.
fn arith_ac_refine(coder: &mut Arith<'_>, stats: &mut Stats, table: usize, ss: usize, se: usize, al: u32, block: &mut [i32; 64]) -> Result<(), String> {
    let p1 = 1i32 << al;
    let m1 = -1i32 << al;
    let mut kex = se;
    while kex > 0 && block[ZIGZAG[kex]] == 0 {
        kex -= 1;
    }
    let mut k = ss;
    while k <= se {
        let mut st = 3 * (k - 1);
        if k > kex && coder.decide(&mut stats.ac[table][st]) == 1 {
            break;
        }
        loop {
            let coef = &mut block[ZIGZAG[k]];
            if *coef != 0 {
                if coder.decide(&mut stats.ac[table][st + 2]) == 1 {
                    *coef += if *coef < 0 { m1 } else { p1 };
                }
                break;
            }
            if coder.decide(&mut stats.ac[table][st + 1]) == 1 {
                *coef = if coder.decide(&mut stats.fixed) == 1 { m1 } else { p1 };
                break;
            }
            st += 3;
            k += 1;
            if k > se {
                return Err("an arithmetic AC refinement past the end of the band".to_string());
            }
        }
        k += 1;
    }
    Ok(())
}

impl Decoder {
    /// Decodes an arithmetic-coded scan's data from `start`; where the data
    /// ends.
    fn arith_scan(&mut self, scan: &Scan, data: &[u8], start: usize) -> Result<usize, String> {
        let mut frame = self.frame.take().ok_or_else(|| "a scan before any frame header".to_string())?;
        let result = self.arith_scan_in(&mut frame, scan, data, start);
        self.frame = Some(frame);
        result
    }

    fn arith_scan_in(&mut self, frame: &mut Frame, scan: &Scan, data: &[u8], start: usize) -> Result<usize, String> {
        let progressive = frame.process.is_progressive();
        let single = scan.comps.len() == 1;
        let (mcus_x, mcus_y) = if single {
            let c = &frame.comps[scan.comps[0]];
            (c.width.div_ceil(8), c.height.div_ceil(8))
        } else {
            (frame.mcus_x, frame.mcus_y)
        };
        let record = scan.comps.contains(&0) && (!progressive || (scan.ss == 0 && scan.ah == 0)) && !self.spans_recorded;
        if record {
            self.spans_recorded = true;
        }
        let mut stats = Stats::new();
        for &ci in &scan.comps {
            frame.comps[ci].dc_pred = 0;
        }
        let mut coder = Arith::new(data, start);
        let mut block = [0i32; 64];
        for mcu in 0..mcus_x * mcus_y {
            if self.restart > 0 && mcu > 0 && mcu.is_multiple_of(self.restart) {
                let Some((marker, at)) = coder.end_of_data() else {
                    return Err(format!("the scan data ends before the restart marker due at MCU {mcu}"));
                };
                if !(0xD0..=0xD7).contains(&marker) {
                    return Err(format!("marker {marker:#04X} at byte {at} where a restart marker is due at MCU {mcu}"));
                }
                coder = Arith::new(data, at + 2);
                stats = Stats::new();
                for &ci in &scan.comps {
                    frame.comps[ci].dc_pred = 0;
                }
            }
            let (mx, my) = (mcu % mcus_x, mcu / mcus_x);
            for (slot, &ci) in scan.comps.iter().enumerate() {
                let (h, v) = if single { (1, 1) } else { (frame.comps[ci].h, frame.comps[ci].v) };
                for by in 0..v {
                    for bx in 0..h {
                        let c = &frame.comps[ci];
                        let (col, row) = if single { (mx, my) } else { (mx * h + bx, my * v + by) };
                        let index = (row * c.blocks_w + col) * 64;
                        let began = coder.pos;
                        block.copy_from_slice(&c.coefs[index..index + 64]);
                        let (dc_table, ac_table, mut pred) = (c.dc_table, c.ac_table, c.dc_pred);
                        if !progressive {
                            pred = arith_dc(&mut coder, &mut stats, dc_table, slot, self.arith_dc[dc_table], pred)?;
                            block[0] = pred;
                            arith_ac(&mut coder, &mut stats, ac_table, self.arith_ac[ac_table], (1, 63, 0), &mut block)?;
                        } else if scan.ss == 0 && scan.ah == 0 {
                            pred = arith_dc(&mut coder, &mut stats, dc_table, slot, self.arith_dc[dc_table], pred)?;
                            block[0] = pred << scan.al;
                        } else if scan.ss == 0 {
                            if coder.decide(&mut stats.fixed) == 1 {
                                block[0] |= 1 << scan.al;
                            }
                        } else if scan.ah == 0 {
                            arith_ac(&mut coder, &mut stats, ac_table, self.arith_ac[ac_table], (scan.ss, scan.se, scan.al), &mut block)?;
                        } else {
                            arith_ac_refine(&mut coder, &mut stats, ac_table, scan.ss, scan.se, scan.al, &mut block)?;
                        }
                        let c = &mut frame.comps[ci];
                        c.dc_pred = pred;
                        c.coefs[index..index + 64].copy_from_slice(&block);
                        if record && ci == 0 {
                            self.spans[row * c.blocks_w + col] = (began, coder.pos.max(began));
                        }
                    }
                }
            }
        }
        Ok(match coder.end_of_data() {
            Some((_, at)) => at,
            None => data.len(),
        })
    }
}

/// The prediction of a lossless sample from its left, upper and upper-left
/// neighbors under selection `psv`.
fn predict(psv: usize, ra: i32, rb: i32, rc: i32) -> i32 {
    match psv {
        1 => ra,
        2 => rb,
        3 => rc,
        4 => ra + rb - rc,
        5 => ra + ((rb - rc) >> 1),
        6 => rb + ((ra - rc) >> 1),
        _ => (ra + rb) >> 1,
    }
}

impl Decoder {
    /// Decodes a lossless (SOF3) scan's data from `start`; where the data
    /// ends. Each sample is its prediction plus a Huffman-coded difference,
    /// modulo 2^16; the first sample of a scan or restart interval predicts
    /// from half the range, the rest of that first row from the left, the
    /// first column from above, and every other sample under the scan's
    /// predictor. The point transform is applied at the end.
    fn lossless_scan(&mut self, scan: &Scan, data: &[u8], start: usize) -> Result<usize, String> {
        let mut frame = self.frame.take().ok_or_else(|| "a scan before any frame header".to_string())?;
        let result = self.lossless_scan_in(&mut frame, scan, data, start);
        self.frame = Some(frame);
        result
    }

    fn lossless_scan_in(&mut self, frame: &mut Frame, scan: &Scan, data: &[u8], start: usize) -> Result<usize, String> {
        let single = scan.comps.len() == 1;
        let (mcus_x, mcus_y) = if single {
            let c = &frame.comps[scan.comps[0]];
            (c.width, c.height)
        } else {
            (frame.mcus_x, frame.mcus_y)
        };
        let precision = u32::from(frame.precision);
        let initial = 1i32 << (precision - scan.al - 1);
        let bytes = if precision > 8 { 2 } else { 1 };
        self.lossless_shift = scan.al;
        self.order = if single { Order::Plane } else { Order::Pixel };
        let mut bits = Bits::new(data, start, false);
        let mut segment_start = start;
        let mut first_row = vec![0usize; frame.comps.len()];
        for mcu in 0..mcus_x * mcus_y {
            if self.restart > 0 && mcu > 0 && mcu.is_multiple_of(self.restart) {
                let Some((marker, at)) = bits.end_of_data() else {
                    return Err(format!("the scan data ends before the restart marker due at MCU {mcu}"));
                };
                if !(0xD0..=0xD7).contains(&marker) {
                    return Err(format!("marker {marker:#04X} at byte {at} where a restart marker is due at MCU {mcu}"));
                }
                // The bits of the interval no code took, its padding before
                // the marker, are given to an entry that makes nothing, so
                // the map's bit count stays level with the segment's bytes.
                let segment_bits = ((at - segment_start) * 8) as u64;
                self.code(segment_bits.saturating_sub(bits.taken()) as u32, 0);
                self.segments.push((segment_start, at));
                bits = Bits::new(data, at + 2, false);
                segment_start = at + 2;
                let my = mcu / mcus_x;
                for &ci in &scan.comps {
                    let v = if single { 1 } else { frame.comps[ci].v };
                    first_row[ci] = my * v;
                }
            }
            let (mx, my) = (mcu % mcus_x, mcu / mcus_x);
            for &ci in &scan.comps {
                let (h, v) = if single { (1, 1) } else { (frame.comps[ci].h, frame.comps[ci].v) };
                for sy in 0..v {
                    for sx in 0..h {
                        let c = &frame.comps[ci];
                        let (x, y) = if single { (mx, my) } else { (mx * h + sx, my * v + sy) };
                        let stride = c.blocks_w;
                        let table = self.dc_huff[c.dc_table].as_ref().ok_or_else(|| format!("no DC Huffman table {} for component {}", c.dc_table, c.id))?;
                        let before = bits.taken();
                        let t = u32::from(bits.decode(table)?);
                        let diff = if t == 16 {
                            32768
                        } else {
                            if t > 15 {
                                return Err(format!("a lossless difference category of {t} near byte {}", bits.position_next()));
                            }
                            bits.receive_extend(t)
                        };
                        let at = y * stride + x;
                        let (ra, rb, rc) = (
                            if x > 0 { i32::from(c.samples[at - 1]) } else { 0 },
                            if y > first_row[ci] { i32::from(c.samples[at - stride]) } else { 0 },
                            if x > 0 && y > first_row[ci] { i32::from(c.samples[at - stride - 1]) } else { 0 },
                        );
                        let px = if y == first_row[ci] {
                            if x == 0 { initial } else { ra }
                        } else if x == 0 {
                            rb
                        } else {
                            predict(scan.ss, ra, rb, rc)
                        };
                        let value = ((px + diff) & 0xFFFF) as u16;
                        frame.comps[ci].samples[at] = value;
                        let took = (bits.taken() - before) as u32;
                        self.code(took, bytes);
                    }
                }
            }
        }
        let end = match bits.end_of_data() {
            Some((_, at)) => at,
            None => data.len(),
        };
        self.segments.push((segment_start, end));
        Ok(end)
    }

}

/// The run-length code order of JPEG-LS: how many samples a run bit covers,
/// as a power of two, at each run index.
const J: [u32; 32] = [0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 9, 10, 11, 12, 13, 14, 15];

/// The parameters of a JPEG-LS scan: the largest sample value, the
/// near-lossless bound, the gradient thresholds, the reset threshold, and
/// the derived range, bit counts and limit.
#[derive(Clone, Copy, Debug)]
struct LsParams {
    maxval: i32,
    near: i32,
    t1: i32,
    t2: i32,
    t3: i32,
    reset: i32,
    range: i32,
    qbpp: u32,
    limit: u32,
}

impl LsParams {
    /// The parameters for samples of `precision` bits, under the presets an
    /// LSE segment gave where it did, as C.2.4.1.1 derives them.
    fn new(precision: u32, near: i32, maxval: Option<u32>, presets: Option<(i32, i32, i32, i32)>) -> Result<LsParams, String> {
        let maxval = match maxval {
            Some(v) => v as i32,
            None => (1i32 << precision) - 1,
        };
        if maxval < 1 || near < 0 || near > maxval / 2 {
            return Err(format!("JPEG-LS parameters MAXVAL={maxval} NEAR={near}, which the standard does not allow"));
        }
        let clamp = |x: i32, low: i32| if x > maxval || x < low { low } else { x };
        let (t1, t2, t3) = if maxval >= 128 {
            let factor = (maxval.min(4095) + 128) / 256;
            (clamp(factor + 2 + 3 * near, near + 1), clamp(factor * 4 + 3 + 5 * near, near + 1), clamp(factor * 17 + 4 + 7 * near, near + 1))
        } else {
            let factor = 256 / (maxval + 1);
            (clamp((3 / factor).max(2) + 3 * near, near + 1), clamp((7 / factor).max(3) + 5 * near, near + 1), clamp((21 / factor).max(4) + 7 * near, near + 1))
        };
        let (t1, t2, t3, reset) = match presets {
            Some((p1, p2, p3, r)) => (if p1 == 0 { t1 } else { p1 }, if p2 == 0 { t2 } else { p2 }, if p3 == 0 { t3 } else { p3 }, if r == 0 { 64 } else { r }),
            None => (t1, t2, t3, 64),
        };
        if !(near < t1 && t1 <= t2 && t2 <= t3 && t3 <= maxval) || reset < 3 {
            return Err(format!("JPEG-LS thresholds T1={t1} T2={t2} T3={t3} RESET={reset} under MAXVAL={maxval} NEAR={near}, which the standard does not allow"));
        }
        let range = (maxval + 2 * near) / (2 * near + 1) + 1;
        let qbpp = 32 - (range as u32 - 1).leading_zeros();
        let bpp = (32 - (maxval as u32).leading_zeros()).max(2);
        let limit = 2 * (bpp + bpp.max(8));
        Ok(LsParams { maxval, near, t1, t2, t3, reset, range, qbpp, limit })
    }

    /// A gradient quantized to its region, as A.3.3.
    fn quantize(&self, d: i32) -> i32 {
        if d <= -self.t3 {
            -4
        } else if d <= -self.t2 {
            -3
        } else if d <= -self.t1 {
            -2
        } else if d < -self.near {
            -1
        } else if d <= self.near {
            0
        } else if d < self.t1 {
            1
        } else if d < self.t2 {
            2
        } else if d < self.t3 {
            3
        } else {
            4
        }
    }

    /// A value reconstructed from its prediction and its error, brought
    /// into range as A.4.5 and the clamp of A.8 do.
    fn reconstruct(&self, px: i32, err: i32) -> i32 {
        let mut v = px + err * (2 * self.near + 1);
        let span = self.range * (2 * self.near + 1);
        if v < -self.near {
            v += span;
        } else if v > self.maxval + self.near {
            v -= span;
        }
        v.clamp(0, self.maxval)
    }
}

/// The adaptive state of one JPEG-LS scan: for each of the 365 regular
/// contexts the counters A, B, C and N, for the two run interruption
/// contexts A, N and the negative count, and the run index.
struct LsState {
    a: [i32; 367],
    b: [i32; 365],
    c: [i32; 365],
    n: [i32; 367],
    nn: [i32; 2],
    run_index: usize,
}

impl LsState {
    fn new(p: &LsParams) -> LsState {
        let a0 = ((p.range + 32) >> 6).max(2);
        LsState { a: [a0; 367], b: [0; 365], c: [0; 365], n: [1; 367], nn: [0; 2], run_index: 0 }
    }
}

/// A limited-length Golomb code of parameter `k`, as A.5.3 decodes it: the
/// unary part, then `k` bits, or the value itself after an escape.
fn golomb(bits: &mut Bits<'_>, k: u32, limit: u32, qbpp: u32) -> Result<i32, String> {
    let mut zeros = 0u32;
    while bits.bit() == 0 {
        zeros += 1;
        if zeros > limit {
            return Err(format!("a JPEG-LS code of more than {limit} leading zeros near byte {}", bits.position_next()));
        }
    }
    if zeros < limit - qbpp - 1 {
        let low = if k > 0 { bits.bits(k) as i32 } else { 0 };
        Ok(((zeros as i32) << k) + low)
    } else {
        Ok(bits.bits(qbpp) as i32 + 1)
    }
}

/// The MED prediction of A.4.1.
fn med(ra: i32, rb: i32, rc: i32) -> i32 {
    if rc >= ra.max(rb) {
        ra.min(rb)
    } else if rc <= ra.min(rb) {
        ra.max(rb)
    } else {
        ra + rb - rc
    }
}

/// Decodes one sample in regular mode under context `q` (its sign carried
/// separately) from its `neighbors` Ra, Rb and Rc, as A.4 through A.6.
fn ls_regular(bits: &mut Bits<'_>, p: &LsParams, s: &mut LsState, q: usize, sign: i32, neighbors: (i32, i32, i32)) -> Result<i32, String> {
    let (ra, rb, rc) = neighbors;
    let px = (med(ra, rb, rc) + sign * s.c[q]).clamp(0, p.maxval);
    let mut k = 0u32;
    while (s.n[q] << k) < s.a[q] {
        k += 1;
    }
    let merr = golomb(bits, k, p.limit, p.qbpp)?;
    let mut err = if merr & 1 == 1 { -(merr + 1) / 2 } else { merr / 2 };
    if k == 0 && p.near == 0 && 2 * s.b[q] <= -s.n[q] {
        err = -err - 1;
    }
    s.b[q] += err * (2 * p.near + 1);
    s.a[q] += err.abs();
    if s.n[q] == p.reset {
        s.a[q] >>= 1;
        s.b[q] >>= 1;
        s.n[q] >>= 1;
    }
    s.n[q] += 1;
    if s.b[q] <= -s.n[q] {
        s.b[q] += s.n[q];
        if s.c[q] > -128 {
            s.c[q] -= 1;
        }
        if s.b[q] <= -s.n[q] {
            s.b[q] = -s.n[q] + 1;
        }
    } else if s.b[q] > 0 {
        s.b[q] -= s.n[q];
        if s.c[q] < 127 {
            s.c[q] += 1;
        }
        if s.b[q] > 0 {
            s.b[q] = 0;
        }
    }
    Ok(p.reconstruct(px, sign * err))
}

/// Decodes the error of a run interruption sample under context `ri` (0 or
/// 1), as A.7.2.
fn ls_interruption(bits: &mut Bits<'_>, p: &LsParams, s: &mut LsState, ri: usize) -> Result<i32, String> {
    let ctx = 365 + ri;
    let temp = s.a[ctx] + if ri == 1 { s.n[ctx] >> 1 } else { 0 };
    let mut k = 0u32;
    while (s.n[ctx] << k) < temp {
        k += 1;
    }
    let emerr = golomb(bits, k, p.limit - J[s.run_index] - 1, p.qbpp)?;
    let temp = emerr + ri as i32;
    let map = temp & 1;
    let magnitude = (temp + map) / 2;
    let err = if (k != 0 || 2 * s.nn[ri] >= s.n[ctx]) == (map == 1) { -magnitude } else { magnitude };
    if err < 0 {
        s.nn[ri] += 1;
    }
    s.a[ctx] += (emerr + 1 - ri as i32) >> 1;
    if s.n[ctx] == p.reset {
        s.a[ctx] >>= 1;
        s.n[ctx] >>= 1;
        s.nn[ri] >>= 1;
    }
    s.n[ctx] += 1;
    Ok(err)
}

/// Decodes a run of samples equal to `ra` from the run-length codes, at most
/// `most` of them; how many the run covers, and whether it ended before the
/// line did, so a run interruption sample follows.
fn ls_run(bits: &mut Bits<'_>, s: &mut LsState, most: usize) -> (usize, bool) {
    let mut n = 0usize;
    while bits.bit() == 1 {
        let step = 1usize << J[s.run_index];
        let count = step.min(most - n);
        n += count;
        if count == step && s.run_index < 31 {
            s.run_index += 1;
        }
        if n == most {
            return (n, false);
        }
    }
    if J[s.run_index] > 0 {
        n += bits.bits(J[s.run_index]) as usize;
    }
    (n.min(most), true)
}

/// The line buffers of one component while a JPEG-LS scan decodes it: the
/// line above and the line being made, each with a sample of margin at both
/// ends, so the left neighbor of the first sample and the right neighbor of
/// the last read as the standard's edge rules say.
struct LsLines {
    prev: Vec<i32>,
    cur: Vec<i32>,
}

impl LsLines {
    fn new(width: usize) -> LsLines {
        LsLines { prev: vec![0; width + 2], cur: vec![0; width + 2] }
    }

    /// Starts a line: the line made becomes the line above, its right
    /// margin repeats its last sample, and the new line's left margin is the
    /// sample above the first.
    fn next_line(&mut self, width: usize) {
        std::mem::swap(&mut self.prev, &mut self.cur);
        self.prev[width + 1] = self.prev[width];
        self.cur[0] = self.prev[1];
    }

    fn reset(&mut self) {
        self.prev.fill(0);
        self.cur.fill(0);
    }
}

/// The context of the sample at `x` (0-based) in `lines`: the quantized
/// gradients merged into one index with its sign, or 0 for run mode, with the
/// neighbors Ra, Rb and Rc.
fn ls_context(p: &LsParams, lines: &LsLines, x: usize) -> (i32, i32, i32, i32) {
    let (ra, rb, rc, rd) = (lines.cur[x], lines.prev[x + 1], lines.prev[x], lines.prev[x + 2]);
    let q = (p.quantize(rd - rb) * 9 + p.quantize(rb - rc)) * 9 + p.quantize(rc - ra);
    (q, ra, rb, rc)
}

/// The sign a run interruption sample's error takes from the difference of
/// its neighbors: negative only where the sample above is below the one to
/// the left.
fn ri_sign(rb_minus_ra: i32) -> i32 {
    if rb_minus_ra < 0 { -1 } else { 1 }
}

impl Decoder {
    /// Decodes a JPEG-LS scan's data from `start`; where the data ends.
    fn ls_scan(&mut self, scan: &Scan, data: &[u8], start: usize) -> Result<usize, String> {
        let mut frame = self.frame.take().ok_or_else(|| "a scan before any frame header".to_string())?;
        let result = self.ls_scan_in(&mut frame, scan, data, start);
        self.frame = Some(frame);
        result
    }

    fn ls_scan_in(&mut self, frame: &mut Frame, scan: &Scan, data: &[u8], start: usize) -> Result<usize, String> {
        if scan.al != 0 {
            return Err(format!("a JPEG-LS point transform of {}, which is not read", scan.al));
        }
        for &ci in &scan.comps {
            let c = &frame.comps[ci];
            if c.h != 1 || c.v != 1 {
                return Err(format!("JPEG-LS component {} with sampling factors {} by {}; only 1 by 1 is read", c.id, c.h, c.v));
            }
        }
        let p = LsParams::new(u32::from(frame.precision), scan.ss as i32, self.ls_maxval, self.ls_presets)?;
        let bytes = if p.maxval > 255 { 2 } else { 1 };
        self.order = match scan.se {
            2 => Order::Pixel,
            1 => Order::Line,
            _ => Order::Plane,
        };
        let (width, height) = (frame.width, frame.height);
        let n = scan.comps.len();
        let mut lines: Vec<LsLines> = (0..n).map(|_| LsLines::new(width)).collect();
        let mut s = LsState::new(&p);
        // In line-interleaved mode each component keeps a run index of its
        // own while the contexts are shared.
        let mut run_index = vec![0usize; n];
        let mut bits = Bits::new(data, start, true);
        let mut segment_start = start;
        for y in 0..height {
            if self.restart > 0 && y > 0 && y.is_multiple_of(self.restart) {
                let Some((marker, at)) = bits.end_of_data() else {
                    return Err(format!("the scan data ends before the restart marker due at line {y}"));
                };
                if !(0xD0..=0xD7).contains(&marker) {
                    return Err(format!("marker {marker:#04X} at byte {at} where a restart marker is due at line {y}"));
                }
                let segment_bits = ((at - segment_start) * 8) as u64;
                self.code(segment_bits.saturating_sub(bits.taken()) as u32, 0);
                self.segments.push((segment_start, at));
                bits = Bits::new(data, at + 2, true);
                segment_start = at + 2;
                s = LsState::new(&p);
                run_index.fill(0);
                for l in &mut lines {
                    l.reset();
                }
            }
            for l in &mut lines {
                l.next_line(width);
            }
            if scan.se == 2 {
                self.ls_pixel_line(&mut bits, &p, &mut s, &mut lines, width, bytes)?;
            }
            for (k, &ci) in scan.comps.iter().enumerate() {
                if scan.se != 2 {
                    s.run_index = run_index[k];
                    self.ls_line(&mut bits, &p, &mut s, &mut lines[k], width, bytes).map_err(|e| format!("{e}, in line {y} of component {}", frame.comps[ci].id))?;
                    run_index[k] = s.run_index;
                }
                let c = &mut frame.comps[ci];
                let row = y * c.blocks_w;
                for x in 0..width {
                    c.samples[row + x] = lines[k].cur[x + 1] as u16;
                }
            }
        }
        let end = match bits.end_of_data() {
            Some((_, at)) => at,
            None => data.len(),
        };
        self.segments.push((segment_start, end));
        Ok(end)
    }

    /// Decodes one component's line, regular samples and runs of one sample.
    fn ls_line(&mut self, bits: &mut Bits<'_>, p: &LsParams, s: &mut LsState, lines: &mut LsLines, width: usize, bytes: usize) -> Result<(), String> {
        let mut x = 0;
        while x < width {
            let (q, ra, rb, rc) = ls_context(p, lines, x);
            let before = bits.taken();
            if q == 0 {
                let (run, interrupted) = ls_run(bits, s, width - x);
                for k in 0..run {
                    lines.cur[x + 1 + k] = ra;
                }
                self.code((bits.taken() - before) as u32, run * bytes);
                x += run;
                if !interrupted || x >= width {
                    continue;
                }
                let before = bits.taken();
                let rb = lines.prev[x + 1];
                let ri = usize::from((ra - rb).abs() <= p.near);
                let err = ls_interruption(bits, p, s, ri).map_err(|e| format!("{e}, at sample {x} after a run of {run} with run index {}", s.run_index))?;
                lines.cur[x + 1] = if ri == 1 { p.reconstruct(ra, err) } else { p.reconstruct(rb, err * ri_sign(rb - ra)) };
                if s.run_index > 0 {
                    s.run_index -= 1;
                }
                self.code((bits.taken() - before) as u32, bytes);
                x += 1;
                continue;
            }
            let (q, sign) = if q < 0 { (-q, -1) } else { (q, 1) };
            lines.cur[x + 1] = ls_regular(bits, p, s, q as usize, sign, (ra, rb, rc))?;
            self.code((bits.taken() - before) as u32, bytes);
            x += 1;
        }
        Ok(())
    }

    /// Decodes one line of sample-interleaved pixels: every component of a
    /// pixel in turn, with runs over whole pixels.
    fn ls_pixel_line(&mut self, bits: &mut Bits<'_>, p: &LsParams, s: &mut LsState, lines: &mut [LsLines], width: usize, bytes: usize) -> Result<(), String> {
        let n = lines.len();
        let mut x = 0;
        while x < width {
            let contexts: Vec<(i32, i32, i32, i32)> = lines.iter().map(|l| ls_context(p, l, x)).collect();
            let before = bits.taken();
            if contexts.iter().all(|c| c.0 == 0) {
                let (run, interrupted) = ls_run(bits, s, width - x);
                for (k, l) in lines.iter_mut().enumerate() {
                    for j in 0..run {
                        l.cur[x + 1 + j] = contexts[k].1;
                    }
                }
                self.code((bits.taken() - before) as u32, run * bytes * n);
                x += run;
                if !interrupted || x >= width {
                    continue;
                }
                let before = bits.taken();
                for l in lines.iter_mut() {
                    let (ra, rb) = (l.cur[x], l.prev[x + 1]);
                    let err = ls_interruption(bits, p, s, 0)?;
                    l.cur[x + 1] = p.reconstruct(rb, err * ri_sign(rb - ra));
                }
                if s.run_index > 0 {
                    s.run_index -= 1;
                }
                self.code((bits.taken() - before) as u32, bytes * n);
                x += 1;
                continue;
            }
            for (k, l) in lines.iter_mut().enumerate() {
                let (q, ra, rb, rc) = contexts[k];
                let (q, sign) = if q < 0 { (-q, -1) } else { (q, 1) };
                let before = bits.taken();
                l.cur[x + 1] = ls_regular(bits, p, s, q as usize, sign, (ra, rb, rc))?;
                self.code((bits.taken() - before) as u32, bytes);
            }
            x += 1;
        }
        Ok(())
    }
}

/// The inverse DCT of libjpeg's jidctint, the slow integer method: thirteen
/// bits of constant precision, a first pass down the columns scaled up by
/// `pass1` bits, a second pass along the rows, and the results limited to the
/// sample range through the same masked table libjpeg uses, so every rounding
/// matches it. `n` is the sample range, 256 or 4096.
fn idct(coefs: &[i32], quant: &[i32; 64], out: &mut [u16; 64], n: i64, pass1: u32) {
    const C0_298: i64 = 2446;
    const C0_390: i64 = 3196;
    const C0_541: i64 = 4433;
    const C0_765: i64 = 6270;
    const C0_899: i64 = 7373;
    const C1_175: i64 = 9633;
    const C1_501: i64 = 12299;
    const C1_847: i64 = 15137;
    const C1_961: i64 = 16069;
    const C2_053: i64 = 16819;
    const C2_562: i64 = 20995;
    const C3_072: i64 = 25172;
    const CONST_BITS: u32 = 13;
    let descale = |x: i64, bits: u32| (x + (1i64 << (bits - 1))) >> bits;
    let mut ws = [0i64; 64];
    for col in 0..8 {
        let at = |row: usize| i64::from(coefs[row * 8 + col]) * i64::from(quant[row * 8 + col]);
        if (1..8).all(|row| coefs[row * 8 + col] == 0) {
            let dc = at(0) << pass1;
            for row in 0..8 {
                ws[row * 8 + col] = dc;
            }
            continue;
        }
        let (z2, z3) = (at(2), at(6));
        let z1 = (z2 + z3) * C0_541;
        let tmp2 = z1 + z3 * -C1_847;
        let tmp3 = z1 + z2 * C0_765;
        let (z2, z3) = (at(0), at(4));
        let tmp0 = (z2 + z3) << CONST_BITS;
        let tmp1 = (z2 - z3) << CONST_BITS;
        let (tmp10, tmp13, tmp11, tmp12) = (tmp0 + tmp3, tmp0 - tmp3, tmp1 + tmp2, tmp1 - tmp2);
        let (mut tmp0, mut tmp1, mut tmp2, mut tmp3) = (at(7), at(5), at(3), at(1));
        let (z1, z2, mut z3, mut z4) = (tmp0 + tmp3, tmp1 + tmp2, tmp0 + tmp2, tmp1 + tmp3);
        let z5 = (z3 + z4) * C1_175;
        tmp0 *= C0_298;
        tmp1 *= C2_053;
        tmp2 *= C3_072;
        tmp3 *= C1_501;
        let z1 = z1 * -C0_899;
        let z2 = z2 * -C2_562;
        z3 = z3 * -C1_961 + z5;
        z4 = z4 * -C0_390 + z5;
        tmp0 += z1 + z3;
        tmp1 += z2 + z4;
        tmp2 += z2 + z3;
        tmp3 += z1 + z4;
        let shift = CONST_BITS - pass1;
        ws[col] = descale(tmp10 + tmp3, shift);
        ws[7 * 8 + col] = descale(tmp10 - tmp3, shift);
        ws[8 + col] = descale(tmp11 + tmp2, shift);
        ws[6 * 8 + col] = descale(tmp11 - tmp2, shift);
        ws[2 * 8 + col] = descale(tmp12 + tmp1, shift);
        ws[5 * 8 + col] = descale(tmp12 - tmp1, shift);
        ws[3 * 8 + col] = descale(tmp13 + tmp0, shift);
        ws[4 * 8 + col] = descale(tmp13 - tmp0, shift);
    }
    let limit = |x: i64| range_limit(x, n);
    for row in 0..8 {
        let w = &ws[row * 8..row * 8 + 8];
        let o = &mut out[row * 8..row * 8 + 8];
        if w[1..].iter().all(|&v| v == 0) {
            let dc = limit(descale(w[0], pass1 + 3));
            o.fill(dc);
            continue;
        }
        let (z2, z3) = (w[2], w[6]);
        let z1 = (z2 + z3) * C0_541;
        let tmp2 = z1 + z3 * -C1_847;
        let tmp3 = z1 + z2 * C0_765;
        let tmp0 = (w[0] + w[4]) << CONST_BITS;
        let tmp1 = (w[0] - w[4]) << CONST_BITS;
        let (tmp10, tmp13, tmp11, tmp12) = (tmp0 + tmp3, tmp0 - tmp3, tmp1 + tmp2, tmp1 - tmp2);
        let (mut tmp0, mut tmp1, mut tmp2, mut tmp3) = (w[7], w[5], w[3], w[1]);
        let (z1, z2, mut z3, mut z4) = (tmp0 + tmp3, tmp1 + tmp2, tmp0 + tmp2, tmp1 + tmp3);
        let z5 = (z3 + z4) * C1_175;
        tmp0 *= C0_298;
        tmp1 *= C2_053;
        tmp2 *= C3_072;
        tmp3 *= C1_501;
        let z1 = z1 * -C0_899;
        let z2 = z2 * -C2_562;
        z3 = z3 * -C1_961 + z5;
        z4 = z4 * -C0_390 + z5;
        tmp0 += z1 + z3;
        tmp1 += z2 + z4;
        tmp2 += z2 + z3;
        tmp3 += z1 + z4;
        let shift = CONST_BITS + pass1 + 3;
        o[0] = limit(descale(tmp10 + tmp3, shift));
        o[7] = limit(descale(tmp10 - tmp3, shift));
        o[1] = limit(descale(tmp11 + tmp2, shift));
        o[6] = limit(descale(tmp11 - tmp2, shift));
        o[2] = limit(descale(tmp12 + tmp1, shift));
        o[5] = limit(descale(tmp12 - tmp1, shift));
        o[3] = limit(descale(tmp13 + tmp0, shift));
        o[4] = limit(descale(tmp13 - tmp0, shift));
    }
}

/// libjpeg's post-IDCT range limit: the value `x`, centered on zero, is
/// masked and read through a table that gives the sample, a clamp for values
/// up to twice the range beyond it, and wraps further out.
fn range_limit(x: i64, n: i64) -> u16 {
    let i = x & (4 * n - 1);
    let center = n / 2;
    let v = if i < center {
        i + center
    } else if i < 2 * n {
        n - 1
    } else if i < 3 * n + center {
        0
    } else {
        i - 3 * n - center
    };
    v as u16
}

/// A component's samples at its own size, upsampled to the image's sampling
/// as libjpeg's upsampler does: a triangle filter where a dimension doubles
/// and the component is wider than two samples, and the sample repeated
/// otherwise, with the edge rows and columns standing in for their missing
/// neighbors.
fn upsample(plane: &[u16], stride: usize, w: usize, h: usize, hx: usize, vy: usize) -> Result<Vec<u16>, String> {
    let (ow, oh) = (w * hx, h * vy);
    let mut out = vec![0u16; ow * oh];
    let row = |y: usize| &plane[y * stride..y * stride + w];
    if hx == 2 && vy == 1 && w > 2 {
        for y in 0..h {
            let r = row(y);
            let o = &mut out[y * ow..y * ow + ow];
            o[0] = r[0];
            o[1] = ((i64::from(r[0]) * 3 + i64::from(r[1]) + 2) >> 2) as u16;
            for x in 1..w - 1 {
                let v = i64::from(r[x]) * 3;
                o[2 * x] = ((v + i64::from(r[x - 1]) + 1) >> 2) as u16;
                o[2 * x + 1] = ((v + i64::from(r[x + 1]) + 2) >> 2) as u16;
            }
            o[2 * w - 2] = ((i64::from(r[w - 1]) * 3 + i64::from(r[w - 2]) + 1) >> 2) as u16;
            o[2 * w - 1] = r[w - 1];
        }
        return Ok(out);
    }
    if hx == 1 && vy == 2 {
        for y in 0..h {
            let (above, below) = (row(y.saturating_sub(1)), row((y + 1).min(h - 1)));
            let r = row(y);
            for (v, (other, bias)) in [(above, 1i64), (below, 2i64)].into_iter().enumerate() {
                let o = &mut out[(2 * y + v) * ow..(2 * y + v) * ow + ow];
                for x in 0..w {
                    o[x] = ((i64::from(r[x]) * 3 + i64::from(other[x]) + bias) >> 2) as u16;
                }
            }
        }
        return Ok(out);
    }
    if hx == 2 && vy == 2 && w > 2 {
        for y in 0..h {
            let (above, below) = (row(y.saturating_sub(1)), row((y + 1).min(h - 1)));
            let r = row(y);
            for (v, other) in [above, below].into_iter().enumerate() {
                let o = &mut out[(2 * y + v) * ow..(2 * y + v) * ow + ow];
                let sum = |x: usize| i64::from(r[x]) * 3 + i64::from(other[x]);
                let mut this = sum(0);
                let mut next = sum(1);
                o[0] = ((this * 4 + 8) >> 4) as u16;
                o[1] = ((this * 3 + next + 7) >> 4) as u16;
                for x in 1..w - 1 {
                    let last = this;
                    this = next;
                    next = sum(x + 1);
                    o[2 * x] = ((this * 3 + last + 8) >> 4) as u16;
                    o[2 * x + 1] = ((this * 3 + next + 7) >> 4) as u16;
                }
                let last = this;
                this = next;
                o[2 * w - 2] = ((this * 3 + last + 8) >> 4) as u16;
                o[2 * w - 1] = ((this * 4 + 7) >> 4) as u16;
            }
        }
        return Ok(out);
    }
    for y in 0..h {
        let r = row(y);
        for v in 0..vy {
            let o = &mut out[(y * vy + v) * ow..(y * vy + v) * ow + ow];
            for x in 0..w {
                for k in 0..hx {
                    o[x * hx + k] = r[x];
                }
            }
        }
    }
    Ok(out)
}

/// What the caller knows of a stream's colors that its markers do not say:
/// a TIFF's photometric interpretation governs the JPEG streams its strips
/// hold, as libtiff tells libjpeg.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colors {
    /// As the markers say.
    Marked,
    /// Three components of luma and chroma, converted to red, green and
    /// blue: a TIFF whose photometric interpretation is YCbCr.
    YCbCr,
    /// The components as stored, with no conversion: a TIFF of any other
    /// photometric interpretation.
    Stored,
}

/// The color model a frame's components are in, as libjpeg decides it from
/// the markers and the component identifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Model {
    Gray,
    Rgb,
    YCbCr,
    Cmyk,
    Ycck,
    /// Two or four components of a lossless frame, kept as stored.
    Stored,
}

/// The fixed-point YCbCr to RGB tables of libjpeg's jdcolor for samples in
/// `0..n`, scaled by 2^16 as it keeps them.
struct ColorTables {
    cr_r: Vec<i64>,
    cb_b: Vec<i64>,
    cr_g: Vec<i64>,
    cb_g: Vec<i64>,
}

impl ColorTables {
    fn new(n: i64) -> ColorTables {
        let (center, half) = (n / 2, 1i64 << 15);
        let fix = |x: f64| (x * 65536.0 + 0.5) as i64;
        let (f140, f177, f071, f034) = (fix(1.402), fix(1.772), fix(0.71414), fix(0.34414));
        let mut t = ColorTables { cr_r: Vec::with_capacity(n as usize), cb_b: Vec::with_capacity(n as usize), cr_g: Vec::with_capacity(n as usize), cb_g: Vec::with_capacity(n as usize) };
        for i in 0..n {
            let x = i - center;
            t.cr_r.push((f140 * x + half) >> 16);
            t.cb_b.push((f177 * x + half) >> 16);
            t.cr_g.push(-f071 * x);
            t.cb_g.push(-f034 * x + half);
        }
        t
    }

    /// Red, green and blue from the luma and chroma samples.
    fn rgb(&self, y: u16, cb: u16, cr: u16, max: i64) -> [i64; 3] {
        let (y, cb, cr) = (i64::from(y), usize::from(cb), usize::from(cr));
        let clamp = |v: i64| v.clamp(0, max);
        [clamp(y + self.cr_r[cr]), clamp(y + ((self.cb_g[cb] + self.cr_g[cr]) >> 16)), clamp(y + self.cb_b[cb])]
    }
}

/// How a pixel's bytes trace back to the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trace {
    /// A DCT process: for each block of the first component over the padded
    /// grid, `cols` blocks to a row, the file bytes of the block's codes in
    /// the scan that first coded it; a pixel's block is found by scaling its
    /// coordinates by the component's sampling against the largest.
    Blocks { cols: usize, h_scale: (usize, usize), v_scale: (usize, usize), spans: Vec<(usize, usize)> },
    /// A lossless or JPEG-LS process: the codes in decoding order, each entry
    /// the bits it took in the high half and the output bytes it made in the
    /// low, over the scan data `segments` of the file joined end to end; the
    /// samples come in `order`.
    Codes { codes: Vec<u32>, segments: Vec<(usize, usize)>, order: Order },
}

/// The order a lossless process coded the samples in: pixel by pixel with
/// every component, line by line with each component's line in turn, or
/// plane by plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Pixel,
    Line,
    Plane,
}

/// The pixels of a JPEG image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// One for gray, three for red, green and blue, four for cyan, magenta,
    /// yellow and key.
    pub channels: u8,
    /// 8, or 16 where the file holds samples of more than eight bits, scaled
    /// to the full range and written big-endian.
    pub bits: u8,
    /// The pixels, rows top first, `channels` samples each.
    pub pixels: Vec<u8>,
    /// How far the file runs: the end of its end of image marker, or where
    /// the data ended.
    pub read: usize,
    pub process: Process,
    /// The color model the components were in before conversion.
    pub color: &'static str,
    pub trace: Trace,
    /// Where the data of the first Huffman-coded scan of the first
    /// component's DC ran out before the frame's last row: the rows it
    /// reached. The rows after them are gray, as libjpeg leaves them.
    pub held_rows: Option<u32>,
}

impl Decoder {
    /// Reads `data`'s markers from its start of image marker, decoding each
    /// scan unless `tables_only`; where the reading ended: after the end of
    /// image marker, or at the end of the data.
    fn walk(&mut self, data: &[u8], tables_only: bool) -> Result<usize, String> {
        if !is_jpeg(data) {
            return Err("no start of image marker".to_string());
        }
        let mut at = 2;
        loop {
            let Some(&lead) = data.get(at) else {
                return Ok(data.len());
            };
            if lead != 0xFF {
                return Err(format!("a byte of {lead:#04X} at byte {at} where a marker is wanted"));
            }
            let mut marker = match data.get(at + 1) {
                Some(&m) => m,
                None => return Ok(data.len()),
            };
            at += 2;
            while marker == 0xFF {
                marker = match data.get(at) {
                    Some(&m) => m,
                    None => return Ok(data.len()),
                };
                at += 1;
            }
            match marker {
                0xD8 | 0x01 | 0xD0..=0xD7 => continue,
                0xD9 => return Ok(at),
                _ => {}
            }
            let Some(len) = data.get(at..at + 2).map(|b| usize::from(u16::from_be_bytes([b[0], b[1]]))) else {
                return Err(format!("the file ends at byte {} inside the length of the segment at byte {}", data.len(), at - 2));
            };
            if len < 2 {
                return Err(format!("a segment of length {len} at byte {}", at - 2));
            }
            let Some(body) = data.get(at + 2..at + len) else {
                return Err(format!("the file ends at byte {} inside the {len}-byte segment at byte {}", data.len(), at - 2));
            };
            let start = at - 2;
            match marker {
                0xDB => self.dqt(body, at + 2)?,
                0xC4 => self.dht(body, at + 2)?,
                0xCC => self.dac(body, at + 2)?,
                0xDD => {
                    if body.len() != 2 {
                        return Err(format!("a restart interval segment of {} bytes at byte {start}", body.len()));
                    }
                    self.restart = usize::from(u16::from_be_bytes([body[0], body[1]]));
                }
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xF7 => {
                    if self.frame.is_some() {
                        return Err(format!("a second frame header at byte {start}"));
                    }
                    let frame = Frame::parse(marker, body, start)?;
                    self.spans = if frame.process.is_dct() { vec![(0, 0); frame.comps[0].blocks_w * frame.comps[0].blocks_h] } else { Vec::new() };
                    self.frame = Some(frame);
                }
                0xF8 => self.lse(body, start)?,
                0xDA => {
                    if tables_only {
                        return Err(format!("a scan at byte {start} in a stream that should hold tables alone"));
                    }
                    let scan = self.sos(body, start)?;
                    let process = self.frame.as_ref().map_or(Process::Baseline, |f| f.process);
                    let data_start = at + len;
                    let end = match process {
                        Process::JpegLs => self.ls_scan(&scan, data, data_start)?,
                        Process::Lossless => self.lossless_scan(&scan, data, data_start)?,
                        Process::Arithmetic | Process::ArithmeticProgressive => self.arith_scan(&scan, data, data_start)?,
                        _ => self.huffman_scan(&scan, data, data_start)?,
                    };
                    self.scans += 1;
                    at = end;
                    continue;
                }
                0xE0 => {
                    if body.starts_with(b"JFIF\0") {
                        self.jfif = true;
                    }
                }
                0xEE => {
                    if body.starts_with(b"Adobe") && body.len() >= 12 {
                        self.adobe = Some(body[11]);
                    }
                }
                0xE8 => {
                    // An HP color transformation of JPEG-LS Part 2, named
                    // by an APP8 segment of `mrfx` and the transform's number.
                    if let Some(&id) = body.strip_prefix(b"mrfx").and_then(|rest| rest.first()) {
                        if !(1..=3).contains(&id) {
                            return Err(format!("a JPEG-LS color transformation numbered {id} at byte {start}, where the standard has 1 to 3"));
                        }
                        self.ls_transform = id;
                    }
                }
                0xE1..=0xE7 | 0xE9..=0xED | 0xEF | 0xFE => {}
                0xDC => return Err(format!("a define number of lines marker at byte {start}, which is not read")),
                0xDE | 0xDF => return Err(format!("a hierarchical marker {marker:#04X} at byte {start}, which is not read")),
                0xC8 | 0xF0..=0xF6 | 0xF9..=0xFD => return Err(format!("a reserved marker {marker:#04X} at byte {start}")),
                _ => return Err(format!("a marker {marker:#04X} at byte {start}, which JPEG does not have")),
            }
            at += len;
        }
    }

    /// Reads a JPEG-LS preset parameters segment.
    fn lse(&mut self, body: &[u8], at: usize) -> Result<(), String> {
        match body.first() {
            Some(1) => {
                if body.len() != 11 {
                    return Err(format!("a JPEG-LS preset parameters segment of {} bytes at byte {at}, not 11", body.len()));
                }
                let word = |k: usize| i32::from(u16::from_be_bytes([body[k], body[k + 1]]));
                if word(1) > 0 {
                    self.ls_maxval = Some(word(1) as u32);
                }
                self.ls_presets = Some((word(3), word(5), word(7), word(9)));
                Ok(())
            }
            Some(2 | 3) => Err(format!("a JPEG-LS mapping table at byte {at}, which is not read")),
            Some(4) => Err(format!("a JPEG-LS oversize image segment at byte {at}, which is not read")),
            Some(id) => Err(format!("a JPEG-LS extension segment of identifier {id} at byte {at}")),
            None => Err(format!("an empty JPEG-LS extension segment at byte {at}")),
        }
    }

    /// The color model the frame's components are in, by libjpeg's rules; a
    /// lossless or JPEG-LS frame's components stay as stored, and so does
    /// every frame the caller says is stored, while three components the
    /// caller says are YCbCr are converted whatever the markers say.
    fn model(&self, frame: &Frame) -> Result<Model, String> {
        match self.colors {
            Colors::Stored => {
                return Ok(if frame.comps.len() == 1 {
                    Model::Gray
                } else {
                    Model::Stored
                });
            }
            Colors::YCbCr if frame.process.is_dct() && frame.comps.len() == 3 => {
                return Ok(Model::YCbCr);
            }
            _ => {}
        }
        if !frame.process.is_dct() {
            return Ok(match frame.comps.len() {
                1 => Model::Gray,
                3 => Model::Rgb,
                _ => Model::Stored,
            });
        }
        Ok(match frame.comps.len() {
            1 => Model::Gray,
            3 => {
                if self.jfif {
                    Model::YCbCr
                } else if let Some(transform) = self.adobe {
                    if transform == 0 { Model::Rgb } else { Model::YCbCr }
                } else if frame.comps[0].id == 82 && frame.comps[1].id == 71 && frame.comps[2].id == 66 {
                    Model::Rgb
                } else {
                    Model::YCbCr
                }
            }
            4 => {
                if matches!(self.adobe, Some(2) | Some(3..=u8::MAX)) {
                    Model::Ycck
                } else {
                    Model::Cmyk
                }
            }
            n => return Err(format!("{n} components, which no color model of JPEG has")),
        })
    }

    /// How many times the image's sampling exceeds component `c`'s, across
    /// and down.
    ///
    /// # Errors
    ///
    /// A ratio that is not whole, which libjpeg does not read either.
    fn ratio(frame: &Frame, c: &Comp) -> Result<(usize, usize), String> {
        if !frame.hmax.is_multiple_of(c.h) || !frame.vmax.is_multiple_of(c.v) {
            return Err(format!(
                "component {} sampled {} by {} against {} by {}, a fractional ratio libjpeg does not read either",
                c.id, c.h, c.v, frame.hmax, frame.vmax
            ));
        }
        Ok((frame.hmax / c.h, frame.vmax / c.v))
    }

    /// Component `c`'s samples at its own sampling over the padded MCU grid,
    /// with the grid's stride: each block through the inverse DCT for a DCT
    /// process, the samples as decoded for a lossless one.
    fn native(&self, frame: &Frame, c: &Comp, n: i64) -> Result<(Vec<u16>, usize), String> {
        if !frame.process.is_dct() {
            return Ok((c.samples.clone(), c.blocks_w));
        }
        let quant = self.quant[c.tq]
            .ok_or_else(|| format!("no quantization table {} for component {}", c.tq, c.id))?;
        let stride = c.blocks_w * 8;
        let mut plane = vec![0u16; stride * c.blocks_h * 8];
        let mut block = [0u16; 64];
        for by in 0..c.blocks_h {
            for bx in 0..c.blocks_w {
                let index = (by * c.blocks_w + bx) * 64;
                idct(
                    &c.coefs[index..index + 64],
                    &quant,
                    &mut block,
                    n,
                    if frame.precision == 8 { 2 } else { 1 },
                );
                for r in 0..8 {
                    plane[(by * 8 + r) * stride + bx * 8..(by * 8 + r) * stride + bx * 8 + 8]
                        .copy_from_slice(&block[r * 8..r * 8 + 8]);
                }
            }
        }
        Ok((plane, stride))
    }

    /// The image the scans made, once the end of image marker or the data's
    /// end is reached at `read`.
    fn finish(mut self, read: usize) -> Result<Image, String> {
        let frame = self.frame.take().ok_or_else(|| "no frame header".to_string())?;
        if self.scans == 0 {
            return Err("no scan".to_string());
        }
        let model = self.model(&frame)?;
        let n: i64 = 1 << frame.precision;
        let (width, height) = (frame.width, frame.height);
        let channels = frame.comps.len();
        // Each component as full-size samples, each plane as wide as its
        // own upsampling makes it.
        let mut planes: Vec<Vec<u16>> = Vec::with_capacity(channels);
        let mut widths: Vec<usize> = Vec::with_capacity(channels);
        for c in &frame.comps {
            let (hx, vy) = Decoder::ratio(&frame, c)?;
            let (plane, stride) = self.native(&frame, c, n)?;
            planes.push(upsample(&plane, stride, c.width, c.height, hx, vy)?);
            widths.push(c.width * hx);
        }
        if frame.process == Process::JpegLs && self.ls_transform != 0 {
            if planes.len() != 3 {
                return Err(format!("a JPEG-LS color transformation over {} components, where it takes three", planes.len()));
            }
            // The inverse of the HP transformations of JPEG-LS Part 2, each
            // over the sample range modulo its size.
            let range = n;
            let (half, quarter) = (range / 2, range / 4);
            let wrap = |v: i64| v.rem_euclid(range) as u16;
            for i in 0..planes[0].len() {
                let (v1, v2, v3) = (i64::from(planes[0][i]), i64::from(planes[1][i]), i64::from(planes[2][i]));
                let (r, g, b) = match self.ls_transform {
                    1 => (v1 + v2 - half, v2, v3 + v2 - half),
                    2 => {
                        let r = v1 + v2 - half;
                        (r, v2, v3 + ((r.rem_euclid(range) + v2) >> 1) - half)
                    }
                    _ => {
                        // The third transformation stores B-G as its second
                        // component and R-G as its third.
                        let g = v1 - ((v2 + v3) >> 2) + quarter;
                        (v3 + g - half, g, v2 + g - half)
                    }
                };
                planes[0][i] = wrap(r);
                planes[1][i] = wrap(g);
                planes[2][i] = wrap(b);
            }
        }
        // The output range: eight bits, or sixteen for wider samples, each
        // value scaled from the frame's range to the full output range.
        let top: i64 = if frame.process == Process::JpegLs
            && let Some(maxval) = self.ls_maxval
        {
            i64::from(maxval)
        } else {
            n - 1
        };
        let wide = top > 255;
        let scale = |v: i64| -> i64 { if wide { (v * 65535 + top / 2) / top } else if top == 255 { v } else { (v * 255 + top / 2) / top } };
        let tables = if matches!(model, Model::YCbCr | Model::Ycck) { Some(ColorTables::new(n)) } else { None };
        let max = n - 1;
        let bytes = if wide { 2 } else { 1 };
        let mut pixels = vec![0u8; width * height * channels * bytes];
        let mut put = |k: usize, v: i64| {
            let v = scale(v);
            if wide {
                pixels[2 * k..2 * k + 2].copy_from_slice(&(v as u16).to_be_bytes());
            } else {
                pixels[k] = v as u8;
            }
        };
        let shift = match frame.process {
            Process::Lossless => self.lossless_shift,
            _ => 0,
        };
        for y in 0..height {
            for x in 0..width {
                let sample = |c: usize| planes[c][y * widths[c] + x];
                let k = (y * width + x) * channels;
                match model {
                    Model::Gray | Model::Rgb | Model::Stored => {
                        for c in 0..channels {
                            put(k + c, i64::from(sample(c)) << shift);
                        }
                    }
                    Model::Cmyk => {
                        for c in 0..channels {
                            put(k + c, max - i64::from(sample(c)));
                        }
                    }
                    Model::YCbCr => {
                        let rgb = tables.as_ref().expect("tables built for a YCbCr model").rgb(sample(0), sample(1), sample(2), max);
                        for (c, &v) in rgb.iter().enumerate() {
                            put(k + c, v);
                        }
                    }
                    Model::Ycck => {
                        let rgb = tables.as_ref().expect("tables built for a YCCK model").rgb(sample(0), sample(1), sample(2), max);
                        for (c, &v) in rgb.iter().enumerate() {
                            put(k + c, v);
                        }
                        put(k + 3, i64::from(sample(3)));
                    }
                }
            }
        }
        let color = match model {
            Model::Gray => "gray",
            Model::Rgb => "rgb",
            Model::YCbCr => "ycbcr",
            Model::Cmyk => "cmyk",
            Model::Ycck => "ycck",
            Model::Stored => "stored",
        };
        let trace = if frame.process.is_dct() {
            let c = &frame.comps[0];
            Trace::Blocks { cols: c.blocks_w, h_scale: (c.h, frame.hmax), v_scale: (c.v, frame.vmax), spans: self.spans }
        } else {
            Trace::Codes { codes: self.codes, segments: self.segments, order: self.order }
        };
        let held_rows = self.held_rows.filter(|&rows| rows < height).map(|rows| rows as u32);
        Ok(Image { width: width as u32, height: height as u32, channels: channels as u8, bits: if wide { 16 } else { 8 }, pixels, read, process: frame.process, color, trace, held_rows })
    }
}

/// The pixels of the JPEG `file`, with how they trace back to it.
///
/// # Errors
///
/// No start of image marker; a marker JPEG does not have, or one that is not
/// read (hierarchical frames, lossless arithmetic frames, a define number of
/// lines marker, JPEG-LS mapping tables); a segment the file ends inside; a
/// frame or scan header the process does not allow; a table a scan needs
/// and no segment gave; codes that do not decode; no frame or no scan.
pub fn decode(file: &[u8]) -> Result<Image, String> {
    decode_with(None, file)
}

/// The pixels of `file`, a JPEG stream that may leave its tables to the
/// `tables` stream given before it, as a TIFF's strips do with the tables
/// its JPEGTables tag holds.
///
/// # Errors
///
/// What [`decode`] refuses, in either stream.
pub fn decode_with(tables: Option<&[u8]>, file: &[u8]) -> Result<Image, String> {
    decode_as(tables, file, Colors::Marked)
}

/// The pixels of `file` with its tables as [`decode_with`] takes them, its
/// colors as `colors` says where the markers are not to be believed.
///
/// # Errors
///
/// What [`decode`] refuses, in either stream.
pub fn decode_as(tables: Option<&[u8]>, file: &[u8], colors: Colors) -> Result<Image, String> {
    let mut decoder = Decoder::new();
    decoder.colors = colors;
    if let Some(t) = tables {
        decoder.walk(t, true).map_err(|e| format!("the tables stream: {e}"))?;
    }
    let read = decoder.walk(file, false)?;
    decoder.finish(read)
}

/// One component of a frame at its own sampling: its sampling factors, its
/// size in samples, and its samples over the padded MCU grid, `stride` to a
/// row, each in `0..2^bits`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plane {
    pub h: usize,
    pub v: usize,
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    pub samples: Vec<u16>,
}

/// A frame's components before upsampling and color conversion, as libjpeg's
/// raw data output gives them: the image size, the largest sampling factors,
/// the sample precision, the planes, and how far the file runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planes {
    pub width: usize,
    pub height: usize,
    pub hmax: usize,
    pub vmax: usize,
    pub bits: u8,
    pub planes: Vec<Plane>,
    pub read: usize,
}

/// The components of the JPEG `file` at their own sampling, with its tables
/// as [`decode_with`] takes them: what a TIFF holding old-style JPEG strips
/// reads, converting the chroma itself.
///
/// # Errors
///
/// What [`decode`] refuses, in either stream.
pub fn decode_planes(tables: Option<&[u8]>, file: &[u8]) -> Result<Planes, String> {
    let mut decoder = Decoder::new();
    if let Some(t) = tables {
        decoder
            .walk(t, true)
            .map_err(|e| format!("the tables stream: {e}"))?;
    }
    let read = decoder.walk(file, false)?;
    let frame = decoder
        .frame
        .take()
        .ok_or_else(|| "no frame header".to_string())?;
    if decoder.scans == 0 {
        return Err("no scan".to_string());
    }
    let n: i64 = 1 << frame.precision;
    let shift = if frame.process == Process::Lossless {
        decoder.lossless_shift
    } else {
        0
    };
    let mut planes = Vec::with_capacity(frame.comps.len());
    for c in &frame.comps {
        Decoder::ratio(&frame, c)?;
        let (mut samples, stride) = decoder.native(&frame, c, n)?;
        if shift > 0 {
            for s in &mut samples {
                *s <<= shift;
            }
        }
        planes.push(Plane {
            h: c.h,
            v: c.v,
            width: c.width,
            height: c.height,
            stride,
            samples,
        });
    }
    Ok(Planes {
        width: frame.width,
        height: frame.height,
        hmax: frame.hmax,
        vmax: frame.vmax,
        bits: frame.precision,
        planes,
        read,
    })
}

/// How far the JPEG `b` runs: the end of its end of image marker, each
/// segment passed by its length and each scan's data by its bytes; `None`
/// where a marker is missing or a segment runs past the end.
#[must_use]
pub fn extent(b: &[u8]) -> Option<usize> {
    if !is_jpeg(b) {
        return None;
    }
    let mut at = 2;
    let mut ls = false;
    loop {
        if *b.get(at)? != 0xFF {
            return None;
        }
        let marker = *b.get(at + 1)?;
        match marker {
            0xD9 => return Some(at + 2),
            0xFF => at += 1,
            0x01 | 0xD0..=0xD8 => at += 2,
            _ => {
                let len = usize::from(u16::from_be_bytes([*b.get(at + 2)?, *b.get(at + 3)?]));
                if marker == 0xF7 {
                    ls = true;
                }
                at += 2 + len;
                if marker == 0xDA {
                    // The data ends at a marker: 0xFF followed by neither a
                    // stuffed zero nor a restart marker, or, in JPEG-LS,
                    // by a byte with its high bit set.
                    while !(*b.get(at)? == 0xFF && if ls { *b.get(at + 1)? >= 0x80 } else { !matches!(*b.get(at + 1)?, 0x00 | 0xD0..=0xD7) }) {
                        at += 1;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bits read past the end of the data, or past a marker, are zeros that
    /// take none of the data, so the count of bits taken stays where the data
    /// ended, in a JPEG-LS scan as in any other.
    #[test]
    fn bits_read_past_the_data_take_none_of_it() {
        for (data, ls) in [(&[0xA5u8, 0x3C][..], false), (&[0xA5, 0x3C][..], true), (&[0xA5, 0x3C, 0xFF, 0xD9][..], false)] {
            let mut bits = Bits::new(data, 0, ls);
            assert_eq!(bits.bits(12), 0xA53);
            assert_eq!(bits.taken(), 12);
            assert_eq!(bits.bits(4), 0xC);
            assert_eq!(bits.taken(), 16);
            for _ in 0..40 {
                assert_eq!(bits.bits(3), 0, "zeros past the data");
                assert_eq!(bits.taken(), 16, "no bit of the data is taken past it");
            }
            assert!(bits.exhausted);
        }
    }

    fn corpus_dir() -> std::path::PathBuf {
        match std::env::var_os("TREX_CORPUS") {
            Some(dir) => std::path::PathBuf::from(dir),
            None => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
        }
    }

    /// The directory of the corpus source `source`, as tools/corpus.tsv names
    /// it in its `#dir` lines.
    fn corpus_source_dir(source: &str) -> std::path::PathBuf {
        let dir = include_str!("../tools/corpus.tsv")
            .lines()
            .filter_map(|line| line.strip_prefix("#dir\t"))
            .find_map(|rest| rest.split_once('\t').filter(|(name, _)| *name == source).map(|(_, dir)| dir))
            .expect("the manifest names the source's directory");
        corpus_dir().join(dir)
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn fixture(name: &str) -> Vec<u8> {
        let path = corpus_source_dir("file-type").join("fixture").join(name);
        std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", path.display()))
    }

    #[test]
    fn a_broken_file_is_refused_by_marker_and_byte() {
        assert_eq!(decode(b"GIF89a").expect_err("no signature"), "no start of image marker");
        assert_eq!(decode(b"\xFF\xD8\xFF\xD9").expect_err("no frame"), "no frame header");
        assert_eq!(decode(b"\xFF\xD8\xFF\xE0\x00\x10JFIF").expect_err("cut"), "the file ends at byte 10 inside the 16-byte segment at byte 2");
        assert_eq!(decode(b"\xFF\xD8\xFF\xE0\x00\x02\x12\x34").expect_err("stray"), "a byte of 0x12 at byte 6 where a marker is wanted");
        let hierarchical = b"\xFF\xD8\xFF\xC5\x00\x0B\x08\x00\x01\x00\x01\x01\x01\x11\x00\xFF\xD9";
        assert_eq!(decode(hierarchical).expect_err("hierarchical"), "a hierarchical frame (marker 0xC5) at byte 2, which is not read");
        let dnl = b"\xFF\xD8\xFF\xDC\x00\x04\x00\x10\xFF\xD9";
        assert_eq!(decode(dnl).expect_err("dnl"), "a define number of lines marker at byte 2, which is not read");
        let mut two_frames = b"\xFF\xD8\xFF\xC0\x00\x0B\x08\x00\x01\x00\x01\x01\x01\x11\x00".to_vec();
        two_frames.extend_from_slice(b"\xFF\xC0\x00\x0B\x08\x00\x01\x00\x01\x01\x01\x11\x00\xFF\xD9");
        assert_eq!(decode(&two_frames).expect_err("two frames"), "a second frame header at byte 15");
        let no_scan = b"\xFF\xD8\xFF\xC0\x00\x0B\x08\x00\x01\x00\x01\x01\x01\x11\x00\xFF\xD9";
        assert_eq!(decode(no_scan).expect_err("no scan"), "no scan");
        // A scan whose tables no segment gave.
        let mut no_tables = b"\xFF\xD8\xFF\xC0\x00\x0B\x08\x00\x01\x00\x01\x01\x01\x11\x00".to_vec();
        no_tables.extend_from_slice(b"\xFF\xDA\x00\x08\x01\x01\x00\x00\x3F\x00\x12\x34\xFF\xD9");
        assert_eq!(decode(&no_tables).expect_err("no tables"), "no DC Huffman table 0 for component 1");
        assert_eq!(extent(no_scan), Some(no_scan.len()));
        assert_eq!(extent(&no_scan[..no_scan.len() - 1]), None);
    }

    #[test]
    fn a_stream_without_its_tables_reads_through_the_tables_stream_given_before_it() {
        // The fixture split as a TIFF stores a JPEG: the quantization and
        // Huffman tables in a stream of their own, the rest without them.
        let file = fixture("fixture.jpg");
        let mut tables = vec![0xFF, 0xD8];
        let mut rest = vec![0xFF, 0xD8];
        let mut at = 2;
        loop {
            let marker = file[at + 1];
            let len = usize::from(u16::from_be_bytes([file[at + 2], file[at + 3]]));
            let segment = &file[at..at + 2 + len];
            if marker == 0xDA {
                rest.extend_from_slice(&file[at..]);
                break;
            }
            if matches!(marker, 0xDB | 0xC4) {
                tables.extend_from_slice(segment);
            } else {
                rest.extend_from_slice(segment);
            }
            at += 2 + len;
        }
        tables.extend_from_slice(&[0xFF, 0xD9]);
        let whole = decode(&file).expect("the fixture reads");
        assert_eq!(decode(&rest).expect_err("no tables"), "no DC Huffman table 0 for component 1");
        let split = decode_with(Some(&tables), &rest).expect("reads with the tables");
        assert_eq!((split.width, split.height, split.channels, split.process, split.color), (200, 133, 3, Process::Baseline, "ycbcr"));
        assert_eq!(split.pixels, whole.pixels);
        assert_eq!(decode_with(Some(&rest), &file).expect_err("a scan in the tables stream").split(':').next(), Some("the tables stream"));
    }

    /// A file whose scan data ends before its last row reaches the rows of the
    /// MCU rows its data reached, the one the cut is inside among them, a
    /// whole number of blocks tall; the rows of the MCU rows before that one
    /// are the whole file's. A whole file reaches every row.
    #[test]
    fn a_file_cut_inside_its_scan_holds_the_rows_its_data_reached() {
        let file = fixture("fixture.jpg");
        let whole = decode(&file).expect("the fixture reads");
        assert_eq!(whole.held_rows, None);
        let row = whole.width as usize * usize::from(whole.channels);
        for share in [3, 2] {
            let cut = decode(&file[..file.len() * (share - 1) / share]).expect("a cut file reads");
            let rows = cut.held_rows.expect("the cut file's data ends before its last row");
            assert!(rows > 0 && rows < whole.height && rows.is_multiple_of(8), "{rows} rows of {}", whole.height);
            assert_eq!(cut.pixels.len(), whole.pixels.len(), "the decoder still writes every row");
            let before = (rows as usize).saturating_sub(32) * row;
            assert_eq!(cut.pixels[..before], whole.pixels[..before], "the rows before the cut's MCU row, cut at 1/{share} from the end");
        }
    }

    /// The value of `key` in a tab-separated dump line.
    fn value<'a>(line: &'a str, key: &str, name: &str) -> &'a str {
        line.split('\t').find_map(|part| part.strip_prefix(key).and_then(|rest| rest.strip_prefix('='))).unwrap_or_else(|| panic!("{name}: no {key} in {line:?}"))
    }

    /// Every JPEG of the corpus, the file-type fixtures, small's file,
    /// libjpeg-turbo's test images and the files Pillow wrote from the
    /// fixture, decodes as Pillow or imagecodecs decodes it: the same size,
    /// channels and rows, byte for byte; and every file the oracle refuses
    /// is refused.
    #[test]
    fn every_corpus_jpeg_decodes_as_the_oracle_decodes_it() {
        let mut files: Vec<(String, std::path::PathBuf)> = Vec::new();
        for (source, under) in [("file-type", "fixture"), ("small", ""), ("libjpeg-turbo", "testimages")] {
            let dir = corpus_source_dir(source).join(under);
            let entries = std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", dir.display()));
            for entry in entries {
                let path = entry.unwrap_or_else(|e| panic!("{}: {e}", dir.display())).path();
                if path.is_file() {
                    files.push((source.to_string(), path));
                }
            }
        }
        let written = corpus_dir().join("oracle").join("jpeg-written");
        let entries = std::fs::read_dir(&written).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", written.display()));
        for entry in entries {
            let path = entry.unwrap_or_else(|e| panic!("{}: {e}", written.display())).path();
            if path.extension().is_some_and(|x| x == "jpg") {
                files.push(("jpeg-written".to_string(), path));
            }
        }
        files.sort();
        let (mut read, mut refused) = (0usize, 0usize);
        for (source, path) in files {
            let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            if !is_jpeg(&bytes) {
                continue;
            }
            let name = path.file_name().expect("a file name").to_string_lossy().into_owned();
            let dump_path = corpus_dir().join("oracle").join(&source).join(format!("{name}.dump"));
            let dump = std::fs::read_to_string(&dump_path).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", dump_path.display()));
            let mut lines = dump.lines();
            let head = lines.next().unwrap_or_else(|| panic!("{name}: an empty dump"));
            let decoded = decode(&bytes);
            if let Some(why) = head.strip_prefix("error\t") {
                assert!(decoded.is_err(), "{name}: the oracle refuses it ({why}) and the decoder reads it");
                refused += 1;
                continue;
            }
            let image = decoded.unwrap_or_else(|e| panic!("{name}: {e}, where the oracle reads it"));
            let (width, height) = (value(head, "width", &name).parse::<u32>().expect("a width"), value(head, "height", &name).parse::<u32>().expect("a height"));
            assert_eq!((image.width, image.height), (width, height), "{name}: the size");
            let channels = match value(head, "mode", &name) {
                "L" => 1,
                "LA" => 2,
                "RGB" => 3,
                "CMYK" => 4,
                other => panic!("{name}: a mode of {other}"),
            };
            assert_eq!(usize::from(image.channels), channels, "{name}: the channels");
            let depth: u32 = value(head, "depth", &name).parse().expect("a depth");
            assert_eq!(image.bits, if depth > 8 { 16 } else { 8 }, "{name}: the bits");
            assert_eq!(image.process.name(), value(head, "process", &name), "{name}: the process");
            let row_len = width as usize * channels * usize::from(image.bits / 8);
            let rows: Vec<&str> = lines.filter_map(|l| l.strip_prefix("row\t")).collect();
            assert_eq!(rows.len(), height as usize, "{name}: the rows");
            for (y, row_hex) in rows.iter().enumerate() {
                let row = &image.pixels[y * row_len..(y + 1) * row_len];
                assert_eq!(hex(row), *row_hex, "{name}: row {y}");
            }
            read += 1;
        }
        // 25 read today: the fixture, small's one pixel, four JPEG-LS files,
        // libjpeg-turbo's four and the fifteen Pillow wrote.
        assert!(read >= 25 && refused == 0, "{read} read and {refused} refused");
    }
}
