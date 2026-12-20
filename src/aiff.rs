//! AIFF and AIFF-C, as Apple's Audio Interchange File Format 1.3 and its
//! AIFF-C extension lay them out: an IFF `FORM` of type `AIFF` or `AIFC`
//! whose chunks carry a big-endian size and a pad byte after an odd one; the
//! `COMM` chunk with the channels, the sample frames, the sample size and the
//! rate as an 80-bit extended float, and in AIFF-C a compression type and
//! name; the `SSND` chunk whose sample bytes follow an offset and a block
//! size. The sample bytes as the file stores them, with the layout the `COMM`
//! chunk gives read as fields, as the wav lens reads a WAV.

use crate::detect::Field;

/// Whether `b` opens a FORM of type AIFF or AIFC.
#[must_use]
pub fn is_aiff(b: &[u8]) -> bool {
    b.starts_with(b"FORM") && matches!(b.get(8..12), Some(b"AIFF" | b"AIFC"))
}

fn u16_be(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(*b.get(at..)?.first_chunk::<2>()?))
}

fn u32_be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

/// How far the FORM runs by its own size field; `None` where the input ends
/// before it.
#[must_use]
pub fn extent(b: &[u8]) -> Option<usize> {
    let end = 8 + u64::from(u32_be(b, 4)?);
    (end <= b.len() as u64).then_some(end as usize)
}

/// The chunks of the form `b` after its form type: each one's id, where its
/// bytes start and how many the header says, in order, ending at the first
/// header the input cuts short.
fn chunks(b: &[u8]) -> impl Iterator<Item = (&[u8], usize, usize)> {
    let mut p = 12usize;
    std::iter::from_fn(move || {
        let (id, size) = (b.get(p..p.checked_add(4)?)?, u32_be(b, p + 4)?);
        let (start, size) = (p + 8, size as usize);
        // The next header is past the bytes and the pad byte of an odd size;
        // past what a usize counts there is none.
        p = start.checked_add(size).and_then(|n| n.checked_add(size & 1)).unwrap_or(usize::MAX);
        Some((id, start, size))
    })
}

/// The value of an 80-bit extended float: a sign bit, a 15-bit exponent
/// biased by 16383, and a 64-bit mantissa whose top bit is the integer bit.
/// Infinities and NaNs read as zero, which no sample rate is.
#[must_use]
pub fn extended(bytes: &[u8; 10]) -> f64 {
    let head = u16::from_be_bytes([bytes[0], bytes[1]]);
    let mantissa = u64::from_be_bytes(bytes[2..10].try_into().expect("eight mantissa bytes"));
    let exponent = i32::from(head & 0x7FFF);
    if exponent == 0x7FFF || (exponent == 0 && mantissa == 0) {
        return 0.0;
    }
    let magnitude = (mantissa as f64) * 2f64.powi(exponent - 16383 - 63);
    if head & 0x8000 == 0 { magnitude } else { -magnitude }
}

/// The `COMM` chunk as read.
#[derive(Clone, Debug, PartialEq)]
pub struct Comm {
    pub channels: u16,
    /// The sample frames the chunk counts.
    pub frames: u32,
    /// The bits of a sample point, 1 to 32 in AIFF; the sample size
    /// AIFF-C's compression type works on.
    pub bits: u16,
    pub rate: f64,
    /// AIFF-C's compression type, the four characters as written; `None` in
    /// an AIFF.
    pub compression: Option<[u8; 4]>,
}

impl Comm {
    /// The `encoding` field's value, and whether the samples are
    /// little-endian and whether an integer sample is unsigned: `pcm` for an
    /// AIFF and for AIFF-C's `NONE`, `twos`, `in24` and `in32`, for its
    /// little-endian `sowt`, `42ni` and `23ni`, which libsndfile spells
    /// `42n1` and `23n1`, and for the unsigned `raw `;
    /// `float` for `fl32` and `fl64`; `alaw`, `mulaw` and `ima_adpcm` for the
    /// companded and ADPCM types; else the type's own characters, lowercased
    /// and trimmed.
    fn encoding(&self) -> (String, bool, bool) {
        let Some(code) = self.compression else { return ("pcm".to_string(), false, false) };
        let trimmed: String = code.iter().map(|&c| c.to_ascii_lowercase() as char).collect::<String>().trim().to_string();
        match trimmed.as_str() {
            "none" | "twos" | "in24" | "in32" => ("pcm".to_string(), false, false),
            "sowt" | "42ni" | "23ni" | "42n1" | "23n1" => ("pcm".to_string(), true, false),
            "raw" => ("pcm".to_string(), false, true),
            "fl32" | "fl64" => ("float".to_string(), false, false),
            "alaw" => ("alaw".to_string(), false, false),
            "ulaw" => ("mulaw".to_string(), false, false),
            "ima4" => ("ima_adpcm".to_string(), false, false),
            _ => (trimmed, false, false),
        }
    }

    /// The bytes one sample point takes in the `SSND` chunk where the samples
    /// are PCM or floats: the fewest whole bytes that hold the sample size,
    /// into which AIFF left-justifies a sample.
    fn container_bytes(&self) -> u16 {
        self.bits.div_ceil(8).max(1)
    }

    /// The `COMM` chunk's fields: `encoding`, `sample_rate`, `channels`,
    /// `bits_per_sample`, `byte_order` and `signed` for PCM and floats,
    /// `samples` and `duration`. `bits_per_sample` is the sample size the
    /// chunk gives where `header` is true, for detection, and the width of
    /// the container the samples are stored in otherwise, for the samples cut
    /// over the lens's bytes.
    fn fields(&self, header: bool) -> Vec<Field> {
        let (encoding, little, unsigned) = self.encoding();
        let pcm = encoding == "pcm";
        let float = encoding == "float";
        let bits = if header || !(pcm || float) { u64::from(self.bits) } else { u64::from(self.container_bytes()) * 8 };
        let mut out = vec![
            Field::text("encoding", encoding),
            Field::int("sample_rate", self.rate.round().max(0.0) as u64),
            Field::int("channels", u64::from(self.channels)),
            Field::int("bits_per_sample", bits),
        ];
        if pcm || float {
            out.push(Field::text("byte_order", if little { "little" } else { "big" }));
        }
        if pcm {
            out.push(Field::flag("signed", !unsigned));
        }
        out.push(Field::int("samples", u64::from(self.frames)));
        if self.rate > 0.0 {
            out.push(Field::num("duration", f64::from(self.frames) / self.rate, 3));
        }
        out
    }
}

/// The `COMM` chunk of the form `b`, where it has one that is whole.
fn comm(b: &[u8]) -> Result<Comm, String> {
    let compressed = b.get(8..12) == Some(&b"AIFC"[..]);
    let Some((start, size)) = chunks(b).find(|(id, _, _)| *id == b"COMM").map(|(_, start, size)| (start, size)) else {
        return Err("no COMM chunk".to_string());
    };
    let need = if compressed { 22 } else { 18 };
    if size < need {
        return Err(format!("a COMM chunk of {size} bytes, under the {need} its fields take"));
    }
    let (Some(channels), Some(frames), Some(bits), Some(rate)) =
        (u16_be(b, start), u32_be(b, start + 2), u16_be(b, start + 6), b.get(start + 8..start + 18))
    else {
        return Err("a COMM chunk the input cuts short".to_string());
    };
    let compression = if compressed { b.get(start + 18..start + 22).map(|c| [c[0], c[1], c[2], c[3]]) } else { None };
    if compressed && compression.is_none() {
        return Err("a COMM chunk the input cuts short".to_string());
    }
    Ok(Comm { channels, frames, bits, rate: extended(rate.try_into().expect("ten bytes")), compression })
}

/// The fields of the AIFF or AIFF-C file `b` for detection: the `COMM`
/// chunk's, with `bits_per_sample` the sample size it gives; none where the
/// chunk is missing or cut short.
#[must_use]
pub fn fields(b: &[u8]) -> Vec<Field> {
    match comm(b) {
        Ok(found) => found.fields(true),
        Err(_no_comm) => Vec::new(),
    }
}

/// What the aiff lens reads from an AIFF or AIFF-C file.
#[derive(Clone, Debug, PartialEq)]
pub struct AiffData {
    /// Where the `SSND` chunk's sample bytes start, past its offset, and how
    /// many of them the input has.
    pub start: usize,
    pub len: usize,
    /// How far the FORM runs; the input's end where it says further.
    pub read: usize,
    /// The layout the `COMM` chunk gives, with `bits_per_sample` the width
    /// of a sample's container.
    pub fields: Vec<Field>,
}

/// The sample bytes of the AIFF or AIFF-C file `b`, for the aiff lens.
///
/// # Errors
///
/// No FORM of type AIFF or AIFC opens `b`, no COMM chunk says how the
/// samples are laid out or it is cut short, no SSND chunk holds them, or the
/// SSND chunk is too short for its offset and block size.
pub fn data(b: &[u8]) -> Result<AiffData, String> {
    if !is_aiff(b) {
        return Err("no FORM of type AIFF or AIFC".to_string());
    }
    let found = comm(b)?;
    let Some((start, size)) = chunks(b).find(|(id, _, _)| *id == b"SSND").map(|(_, start, size)| (start, size)) else {
        return Err("no SSND chunk".to_string());
    };
    if size < 8 {
        return Err(format!("an SSND chunk of {size} bytes, under the 8 of its offset and block size"));
    }
    let Some(offset) = u32_be(b, start) else {
        return Err("an SSND chunk the input cuts short".to_string());
    };
    let offset = offset as usize;
    if offset > size - 8 {
        return Err(format!("an SSND chunk whose offset of {offset} bytes is past its {} bytes of samples", size - 8));
    }
    let samples_at = start + 8 + offset;
    let len = (size - 8 - offset).min(b.len().saturating_sub(samples_at));
    Ok(AiffData { start: samples_at, len, read: extent(b).unwrap_or(b.len()), fields: found.fields(false) })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three stereo 16-bit frames, (1, -1), (255, -256), (-32768, 32767), as
    /// libsndfile writes them to an AIFF.
    const AIFF16: &[u8] = &[
        0x46, 0x4f, 0x52, 0x4d, 0x00, 0x00, 0x00, 0x3a, 0x41, 0x49, 0x46, 0x46, 0x43, 0x4f, 0x4d, 0x4d, 0x00, 0x00, 0x00, 0x12, 0x00, 0x02, 0x00, 0x00, 0x00, 0x03,
        0x00, 0x10, 0x40, 0x0e, 0xac, 0x44, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x53, 0x53, 0x4e, 0x44, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x01, 0xff, 0xff, 0x00, 0xff, 0xff, 0x00, 0x80, 0x00, 0x7f, 0xff,
    ];
    /// The same frames as an AIFF-C of type `sowt`, with an FVER chunk first.
    const SOWT16: &[u8] = &[
        0x46, 0x4f, 0x52, 0x4d, 0x00, 0x00, 0x00, 0x4c, 0x41, 0x49, 0x46, 0x43, 0x46, 0x56, 0x45, 0x52, 0x00, 0x00, 0x00, 0x04, 0xa2, 0x80, 0x51, 0x40, 0x43, 0x4f,
        0x4d, 0x4d, 0x00, 0x00, 0x00, 0x18, 0x00, 0x02, 0x00, 0x00, 0x00, 0x03, 0x00, 0x10, 0x40, 0x0e, 0xac, 0x44, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x73, 0x6f,
        0x77, 0x74, 0x00, 0x00, 0x53, 0x53, 0x4e, 0x44, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0xff, 0xff, 0xff, 0x00,
        0x00, 0xff, 0x00, 0x80, 0xff, 0x7f,
    ];
    /// The same frames scaled to floats as an AIFF-C of type `FL32`, with a
    /// PEAK chunk between the COMM and the SSND.
    const FL32: &[u8] = &[
        0x46, 0x4f, 0x52, 0x4d, 0x00, 0x00, 0x00, 0x78, 0x41, 0x49, 0x46, 0x43, 0x46, 0x56, 0x45, 0x52, 0x00, 0x00, 0x00, 0x04, 0xa2, 0x80, 0x51, 0x40, 0x43, 0x4f,
        0x4d, 0x4d, 0x00, 0x00, 0x00, 0x18, 0x00, 0x02, 0x00, 0x00, 0x00, 0x03, 0x00, 0x20, 0x40, 0x0e, 0xac, 0x44, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46, 0x4c,
        0x33, 0x32, 0x00, 0x00, 0x50, 0x45, 0x41, 0x4b, 0x00, 0x00, 0x00, 0x18, 0x00, 0x00, 0x00, 0x01, 0x6a, 0xcd, 0x8a, 0x1b, 0x3f, 0x80, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x02, 0x3f, 0x7f, 0xfe, 0x00, 0x00, 0x00, 0x00, 0x02, 0x53, 0x53, 0x4e, 0x44, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x38, 0x00, 0x00, 0x00, 0xb8, 0x00, 0x00, 0x00, 0x3b, 0xff, 0x00, 0x00, 0xbc, 0x00, 0x00, 0x00, 0xbf, 0x80, 0x00, 0x00, 0x3f, 0x7f, 0xfe, 0x00,
    ];

    fn shown(fields: &[Field]) -> Vec<String> {
        fields.iter().map(Field::shown).collect()
    }

    #[test]
    fn the_extended_float_reads_the_common_rates_and_the_edges() {
        assert_eq!(extended(&[0x40, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0]), 44100.0);
        assert_eq!(extended(&[0x40, 0x0b, 0xfa, 0x00, 0, 0, 0, 0, 0, 0]), 8000.0);
        assert_eq!(extended(&[0x40, 0x0f, 0xbb, 0x80, 0, 0, 0, 0, 0, 0]), 96000.0);
        assert_eq!(extended(&[0x3f, 0xff, 0x80, 0, 0, 0, 0, 0, 0, 0]), 1.0);
        assert_eq!(extended(&[0xbf, 0xff, 0x80, 0, 0, 0, 0, 0, 0, 0]), -1.0);
        assert_eq!(extended(&[0; 10]), 0.0);
        assert_eq!(extended(&[0x7f, 0xff, 0x80, 0, 0, 0, 0, 0, 0, 0]), 0.0, "an infinity is not a rate");
    }

    #[test]
    fn an_aiff_gives_its_samples_big_endian_and_its_layout_as_fields() {
        assert!(is_aiff(AIFF16) && !is_aiff(b"RIFF....WAVE"));
        let read = data(AIFF16).expect("reads");
        assert_eq!((read.start, read.len, read.read), (54, 12, 66));
        assert_eq!(&AIFF16[read.start..read.start + read.len], &[0, 1, 0xff, 0xff, 0, 0xff, 0xff, 0, 0x80, 0, 0x7f, 0xff]);
        assert_eq!(
            shown(&read.fields),
            ["encoding=pcm", "sample_rate=44100", "channels=2", "bits_per_sample=16", "byte_order=big", "signed=true", "samples=3", "duration=0"]
        );
        assert_eq!(shown(&fields(AIFF16)), shown(&read.fields), "a whole-byte sample size is its own container");
        assert_eq!(extent(AIFF16), Some(66));
        assert_eq!(extent(&AIFF16[..60]), None);
    }

    #[test]
    fn an_aiff_c_names_its_compression_type_as_the_encoding() {
        let little = data(SOWT16).expect("reads");
        assert_eq!(&SOWT16[little.start..little.start + little.len], &[1, 0, 0xff, 0xff, 0xff, 0, 0, 0xff, 0, 0x80, 0xff, 0x7f]);
        assert_eq!(shown(&little.fields)[..6], ["encoding=pcm", "sample_rate=44100", "channels=2", "bits_per_sample=16", "byte_order=little", "signed=true"]);
        let floats = data(FL32).expect("reads");
        assert_eq!((floats.start, floats.len), (104, 24));
        assert_eq!(shown(&floats.fields)[..5], ["encoding=float", "sample_rate=44100", "channels=2", "bits_per_sample=32", "byte_order=big"]);
        assert_eq!(f32::from_be_bytes([0x3f, 0x7f, 0xfe, 0x00]), 32767.0 / 32768.0, "the last right sample");
        // The other types, by name, on the sowt file's COMM chunk.
        let mut other = SOWT16.to_vec();
        for (code, encoding, size_bits) in [(b"alaw", "alaw", 8), (b"ulaw", "mulaw", 8), (b"ima4", "ima_adpcm", 16), (b"GSM ", "gsm", 16), (b"raw ", "pcm", 8), (b"NONE", "pcm", 12)] {
            other[50..54].copy_from_slice(code);
            other[38..40].copy_from_slice(&(size_bits as u16).to_be_bytes());
            let read = data(&other).expect("reads");
            assert_eq!(read.fields[0].shown(), format!("encoding={encoding}"), "{code:?}");
            assert_eq!(fields(&other)[3].shown(), format!("bits_per_sample={size_bits}"), "detection keeps the COMM's sample size");
            if code == b"raw " {
                assert_eq!(read.fields[5].shown(), "signed=false");
            }
            if code == b"NONE" {
                assert_eq!(read.fields[3].shown(), "bits_per_sample=16", "twelve bits are stored left-justified in two bytes");
            }
        }
    }

    /// Every AIFF in the corpus, and every variant the oracle writes,
    /// reads to the sample bytes libsndfile gives under the layout it reads,
    /// or is refused where libsndfile refuses it.
    #[test]
    fn every_corpus_aiff_reads_as_the_oracle_reads_it() {
        let mut checked = 0;
        let mut problems = Vec::new();
        for source in ["file-type", "skeleton", "aiff-written"] {
            for dump in crate::oracle::dumps_of(source, |format| format == "aiff") {
                let name = format!("{source}/{}", dump.name);
                let bytes = dump.data();
                checked += 1;
                let read = match (data(&bytes), &dump.error) {
                    (Ok(read), None) => read,
                    (Ok(_read), Some(theirs)) => {
                        problems.push(format!("{name}: read where libsndfile refuses it: {theirs}"));
                        continue;
                    }
                    (Err(_why), Some(_theirs)) => continue,
                    (Err(why), None) => {
                        problems.push(format!("{name}: {why}"));
                        continue;
                    }
                };
                let text = |key: &str| read.fields.iter().find(|f| f.name == key).map(|f| f.shown().split_once('=').map_or(String::new(), |(_, v)| v.to_string()));
                // An ADPCM COMM chunk counts packets as its frames, where
                // libsndfile counts the samples they decode to.
                let packets = dump.field("encoding") == Some("ima_adpcm");
                for (ours, theirs) in [("encoding", "encoding"), ("sample_rate", "rate"), ("channels", "channels"), ("samples", "frames")] {
                    if ours == "samples" && packets {
                        continue;
                    }
                    if text(ours).as_deref() != dump.field(theirs) {
                        problems.push(format!("{name}: {ours} {:?} where libsndfile gives {:?}", text(ours), dump.field(theirs)));
                    }
                }
                match &dump.bytes {
                    Some((n, sha)) => {
                        let ours = (read.len, crate::oracle::sha256_hex(&bytes[read.start..read.start + read.len]));
                        if ours.0 != *n || &ours.1 != sha {
                            problems.push(format!("{name}: {} sample bytes hashing to {} where libsndfile gives {n} and {sha}", ours.0, ours.1));
                        }
                        if text("bits_per_sample").as_deref() != dump.field("bits") {
                            problems.push(format!("{name}: bits_per_sample {:?} where the container is {:?}", text("bits_per_sample"), dump.field("bits")));
                        }
                    }
                    None => {
                        if matches!(dump.field("encoding"), Some("alaw" | "mulaw")) {
                            let frames = dump.count("frames").expect("frames") * dump.count("channels").expect("channels");
                            if read.len != frames {
                                problems.push(format!("{name}: {} bytes for {frames} companded samples", read.len));
                            }
                        }
                    }
                }
            }
        }
        assert!(problems.is_empty(), "{} of {checked} files:\n{}", problems.len(), problems.join("\n"));
        assert!(checked >= 30, "{checked} files checked");
    }

    #[test]
    fn what_is_not_a_whole_aiff_is_refused_by_what_is_missing() {
        assert_eq!(data(b"plain text").expect_err("no form"), "no FORM of type AIFF or AIFC");
        assert_eq!(data(&AIFF16[..12]).expect_err("no chunks"), "no COMM chunk");
        assert_eq!(data(&AIFF16[..30]).expect_err("cut comm"), "a COMM chunk the input cuts short");
        assert_eq!(data(&AIFF16[..38]).expect_err("no ssnd"), "no SSND chunk");
        let mut short = AIFF16[..46].to_vec();
        short[42..46].copy_from_slice(&4u32.to_be_bytes());
        assert_eq!(data(&short).expect_err("short ssnd"), "an SSND chunk of 4 bytes, under the 8 of its offset and block size");
        let mut far = AIFF16.to_vec();
        far[46..50].copy_from_slice(&20u32.to_be_bytes());
        assert_eq!(data(&far).expect_err("offset"), "an SSND chunk whose offset of 20 bytes is past its 12 bytes of samples");
        // A data chunk the input cuts short reads as the bytes before the cut.
        let cut = data(&AIFF16[..60]).expect("reads");
        assert_eq!((cut.len, cut.read), (6, 60));
        assert!(fields(&AIFF16[..12]).is_empty());
    }
}
