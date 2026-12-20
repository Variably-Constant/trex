//! The standalone stream forms of the codecs containers carry as framed
//! samples, for the members a container walk hands over: an H.264 or HEVC
//! sample stored as length-prefixed NAL units rewritten as an Annex B byte
//! stream with its parameter sets written in, as ffmpeg's `h264_mp4toannexb`
//! and `hevc_mp4toannexb` filters write them, and an AAC frame stored raw
//! wrapped in an ADTS header from its AudioSpecificConfig, as ffmpeg's ADTS
//! muxer writes one.

/// The parameter sets of an H.264 or HEVC stream and the width of the length
/// before each NAL unit, from the `avcC` or `hvcC` record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParameterSets {
    /// Bytes of the length before each NAL unit: 1, 2 or 4.
    pub length_size: usize,
    /// The sets as Annex B NAL units, each behind a four-byte start code: the
    /// SPS then PPS of H.264; the VPS, SPS, PPS and SEI arrays of HEVC in
    /// the record's order.
    pub annex_b: Vec<u8>,
    /// The H.264 sequence parameter sets alone, in the same form; empty for
    /// HEVC.
    pub sps: Vec<u8>,
    /// The H.264 picture parameter sets alone, in the same form; empty for
    /// HEVC.
    pub pps: Vec<u8>,
}

fn u16_be(b: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes(*b.get(at..)?.first_chunk::<2>()?)))
}

/// `count` NAL units at `at`, each a two-byte length and its bytes, written
/// behind start codes to `out`; where they end.
fn sets(b: &[u8], mut at: usize, count: usize, out: &mut Vec<u8>) -> Option<usize> {
    for _ in 0..count {
        let len = u16_be(b, at)?;
        let unit = b.get(at + 2..at + 2 + len)?;
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(unit);
        at += 2 + len;
    }
    Some(at)
}

/// The `avcC` record of an H.264 stream: version 1, the profile, the level,
/// the length size, then the SPS and PPS lists.
#[must_use]
pub fn avcc(record: &[u8]) -> Option<ParameterSets> {
    if *record.first()? != 1 {
        return None;
    }
    let length_size = usize::from(record.get(4)? & 3) + 1;
    let mut sps = Vec::new();
    let mut pps = Vec::new();
    let at = sets(record, 6, usize::from(record.get(5)? & 0x1F), &mut sps)?;
    sets(record, at + 1, usize::from(*record.get(at)?), &mut pps)?;
    Some(ParameterSets { length_size, annex_b: [&sps[..], &pps[..]].concat(), sps, pps })
}

/// The `hvcC` record of an HEVC stream: 22 bytes of profile, tier and level
/// fields with the length size in the 22nd, then the arrays of NAL units.
#[must_use]
pub fn hvcc(record: &[u8]) -> Option<ParameterSets> {
    if *record.first()? != 1 {
        return None;
    }
    let length_size = usize::from(record.get(21)? & 3) + 1;
    let arrays = usize::from(*record.get(22)?);
    let mut annex_b = Vec::new();
    let mut at = 23;
    for _ in 0..arrays {
        let count = u16_be(record, at + 1)?;
        at = sets(record, at + 3, count, &mut annex_b)?;
    }
    Some(ParameterSets { length_size, annex_b, sps: Vec::new(), pps: Vec::new() })
}

/// The NAL units of `sample`, each behind its length of `length_size` bytes.
fn nal_units(sample: &[u8], length_size: usize) -> Option<Vec<&[u8]>> {
    let mut units = Vec::new();
    let mut at = 0;
    while at < sample.len() {
        let len_bytes = sample.get(at..at + length_size)?;
        let len = len_bytes.iter().fold(0usize, |n, &x| (n << 8) | usize::from(x));
        units.push(sample.get(at + length_size..at + length_size + len)?);
        at += length_size + len;
    }
    Some(units)
}

/// What an H.264 Annex B writer carries from sample to sample, as ffmpeg's
/// filter does: whether the next IDR slice opens a new IDR picture, which
/// gets the parameter sets, and whether an SPS or a PPS has come in band
/// since the last picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnnexBState {
    new_idr: bool,
    sps_seen: bool,
    pps_seen: bool,
}

impl Default for AnnexBState {
    fn default() -> Self {
        Self { new_idr: true, sps_seen: false, pps_seen: false }
    }
}

/// One H.264 sample written to `out` as Annex B, as ffmpeg 8's filter writes
/// it: the parameter sets before the first IDR slice of an IDR picture, or
/// before a buffering period SEI, when no SPS or PPS has come in band; the
/// PPS alone before an IDR slice when only an SPS has; the SPS before an
/// in-band PPS no SPS came before. A four-byte start code goes before every
/// SPS and PPS and before a NAL unit nothing precedes in the sample's
/// output, a three-byte one before the rest; a NAL unit of no bytes is
/// skipped. A non-IDR slice ends the picture, so the next IDR picture gets
/// the sets again; an IDR slice whose first macroblock is 0 opens a new
/// picture too. `None` where a length runs past the sample.
#[must_use]
pub fn h264_annex_b(sample: &[u8], sets: &ParameterSets, state: &mut AnnexBState, out: &mut Vec<u8>) -> Option<()> {
    let units = nal_units(sample, sets.length_size)?;
    let start = out.len();
    for unit in units {
        let Some(&first) = unit.first() else { continue };
        let kind = first & 0x1F;
        match kind {
            7 => {
                state.sps_seen = true;
                state.new_idr = true;
            }
            8 => {
                state.pps_seen = true;
                state.new_idr = true;
                if !state.sps_seen && !sets.sps.is_empty() {
                    out.extend_from_slice(&sets.sps);
                    state.sps_seen = true;
                }
            }
            _ => {}
        }
        if !state.new_idr && kind == 5 && unit.get(1).is_some_and(|b| b & 0x80 != 0) {
            state.new_idr = true;
        }
        if kind == 6 && unit.get(1) == Some(&0) && !state.sps_seen && !state.pps_seen {
            if !sets.sps.is_empty() {
                out.extend_from_slice(&sets.sps);
                state.sps_seen = true;
            }
            if !sets.pps.is_empty() {
                out.extend_from_slice(&sets.pps);
                state.pps_seen = true;
            }
        }
        if state.new_idr && kind == 5 && !state.sps_seen && !state.pps_seen {
            out.extend_from_slice(&sets.sps);
            out.extend_from_slice(&sets.pps);
            state.new_idr = false;
        } else if state.new_idr && kind == 5 && state.sps_seen && !state.pps_seen {
            out.extend_from_slice(&sets.pps);
        }
        let four = kind == 7 || kind == 8 || out.len() == start;
        out.extend_from_slice(if four { &[0, 0, 0, 1] } else { &[0, 0, 1] });
        out.extend_from_slice(unit);
        if kind == 1 {
            state.new_idr = true;
            state.sps_seen = false;
            state.pps_seen = false;
        }
    }
    Some(())
}

/// One HEVC sample written to `out` as Annex B, as ffmpeg's filter writes it:
/// the parameter sets before the first IRAP unit when the sample carries no
/// VPS, SPS or PPS before it, and a four-byte start code before every NAL
/// unit. `None` where a length runs past the sample.
#[must_use]
pub fn hevc_annex_b(sample: &[u8], sets: &ParameterSets, out: &mut Vec<u8>) -> Option<()> {
    let units = nal_units(sample, sets.length_size)?;
    let (mut got_irap, mut got_sets) = (false, false);
    for unit in units {
        let kind = unit.first().map_or(0, |b| (b >> 1) & 0x3F);
        if (32..=34).contains(&kind) {
            got_sets = true;
        }
        let irap = (16..=23).contains(&kind);
        if irap && !got_irap && !got_sets {
            out.extend_from_slice(&sets.annex_b);
        }
        got_irap |= irap;
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(unit);
    }
    Some(())
}

/// The sampling frequencies the AudioSpecificConfig indexes.
const FREQUENCIES: [u32; 13] = [96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8000, 7350];

/// What an AudioSpecificConfig says of an AAC stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioConfig {
    pub object_type: u8,
    pub frequency_index: u8,
    pub sample_rate: u32,
    pub channel_config: u8,
}

/// The AudioSpecificConfig `asc` opens with: five bits of object type, with
/// the escape to six more, four of frequency index, with the escape to a
/// 24-bit rate, and four of channel configuration.
#[must_use]
pub fn audio_specific_config(asc: &[u8]) -> Option<AudioConfig> {
    let mut bits = 0usize;
    let mut take = |n: usize| -> Option<u32> {
        let mut value = 0u32;
        for _ in 0..n {
            let byte = *asc.get(bits >> 3)?;
            value = (value << 1) | u32::from((byte >> (7 - (bits & 7))) & 1);
            bits += 1;
        }
        Some(value)
    };
    let mut object_type = take(5)?;
    if object_type == 31 {
        object_type = 32 + take(6)?;
    }
    let frequency_index = take(4)? as u8;
    let sample_rate = if frequency_index == 15 { take(24)? } else { *FREQUENCIES.get(usize::from(frequency_index))? };
    let channel_config = take(4)? as u8;
    Some(AudioConfig { object_type: object_type as u8, frequency_index, sample_rate, channel_config })
}

/// `frame`, a raw AAC frame, written to `out` behind a seven-byte ADTS
/// header: the sync word, MPEG-4, no CRC, the profile as the object type
/// less one, the frequency index, the channel configuration, the frame
/// length with the header, and a buffer fullness of all ones. `None` where
/// the object type is past the four ADTS writes or the frame is too long
/// for the length field.
#[must_use]
pub fn adts(frame: &[u8], config: &AudioConfig, out: &mut Vec<u8>) -> Option<()> {
    if !(1..=4).contains(&config.object_type) || frame.len() + 7 >= 1 << 13 {
        return None;
    }
    let len = (frame.len() + 7) as u32;
    let profile = u32::from(config.object_type - 1);
    let channels = u32::from(config.channel_config);
    out.push(0xFF);
    out.push(0xF1);
    out.push(((profile << 6) | (u32::from(config.frequency_index) << 2) | (channels >> 2)) as u8);
    out.push((((channels & 3) << 6) | (len >> 11)) as u8);
    out.push(((len >> 3) & 0xFF) as u8);
    out.push((((len & 7) << 5) | 0x1F) as u8);
    out.push(0xFC);
    out.extend_from_slice(frame);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_avcc_record_gives_its_sets_and_a_sample_becomes_annex_b() {
        // Version 1, profile and level bytes, a four-byte length, one SPS of
        // three bytes and one PPS of two.
        let record = [1u8, 0x64, 0x00, 0x1F, 0xFF, 0xE1, 0, 3, 0x67, 0xAA, 0xBB, 1, 0, 2, 0x68, 0xCC];
        let sets = avcc(&record).expect("reads");
        assert_eq!(sets.length_size, 4);
        assert_eq!(sets.annex_b, [0, 0, 0, 1, 0x67, 0xAA, 0xBB, 0, 0, 0, 1, 0x68, 0xCC]);
        assert_eq!((sets.sps.as_slice(), sets.pps.as_slice()), (&[0, 0, 0, 1, 0x67, 0xAA, 0xBB][..], &[0, 0, 0, 1, 0x68, 0xCC][..]));
        // An IDR slice then an SEI, then a non-IDR slice: the sets open the
        // stream, and the IDR behind them takes a three-byte start code, as
        // ffmpeg's filter writes it.
        let idr = [0, 0, 0, 2, 0x65, 0x11, 0, 0, 0, 1, 0x06];
        let mut out = Vec::new();
        let mut state = AnnexBState::default();
        h264_annex_b(&idr, &sets, &mut state, &mut out).expect("writes");
        assert_eq!(out, [0, 0, 0, 1, 0x67, 0xAA, 0xBB, 0, 0, 0, 1, 0x68, 0xCC, 0, 0, 1, 0x65, 0x11, 0, 0, 1, 0x06]);
        let slice = [0, 0, 0, 2, 0x41, 0x22];
        out.clear();
        h264_annex_b(&slice, &sets, &mut state, &mut out).expect("writes");
        assert_eq!(out, [0, 0, 0, 1, 0x41, 0x22]);
        // The next IDR picture gets the sets again; an IDR slice right after
        // one, its first macroblock not 0, does not; one carrying its own SPS
        // and PPS does not.
        out.clear();
        h264_annex_b(&idr, &sets, &mut state, &mut out).expect("writes");
        assert!(out.starts_with(&[0, 0, 0, 1, 0x67]));
        out.clear();
        h264_annex_b(&idr, &sets, &mut state, &mut out).expect("writes");
        assert_eq!(out, [0, 0, 0, 1, 0x65, 0x11, 0, 0, 1, 0x06]);
        let own = [0, 0, 0, 2, 0x67, 0x01, 0, 0, 0, 2, 0x68, 0x02, 0, 0, 0, 1, 0x65];
        out.clear();
        h264_annex_b(&own, &sets, &mut state, &mut out).expect("writes");
        assert_eq!(out, [0, 0, 0, 1, 0x67, 0x01, 0, 0, 0, 1, 0x68, 0x02, 0, 0, 1, 0x65]);
        // A non-IDR slice ends the picture, so the next IDR picture gets the
        // sets, as does an IDR slice whose first macroblock is 0 right after
        // an IDR picture.
        out.clear();
        h264_annex_b(&slice, &sets, &mut state, &mut out).expect("writes");
        out.clear();
        h264_annex_b(&[0, 0, 0, 2, 0x65, 0x88], &sets, &mut state, &mut out).expect("writes");
        assert_eq!(out, [0, 0, 0, 1, 0x67, 0xAA, 0xBB, 0, 0, 0, 1, 0x68, 0xCC, 0, 0, 1, 0x65, 0x88]);
        out.clear();
        h264_annex_b(&[0, 0, 0, 2, 0x65, 0x88], &sets, &mut state, &mut out).expect("writes");
        assert_eq!(out, [0, 0, 0, 1, 0x67, 0xAA, 0xBB, 0, 0, 0, 1, 0x68, 0xCC, 0, 0, 1, 0x65, 0x88]);
        // A PPS with no SPS before it gets the record's SPS.
        state = AnnexBState::default();
        out.clear();
        h264_annex_b(&[0, 0, 0, 2, 0x68, 0x02, 0, 0, 0, 1, 0x65], &sets, &mut state, &mut out).expect("writes");
        assert_eq!(out, [0, 0, 0, 1, 0x67, 0xAA, 0xBB, 0, 0, 0, 1, 0x68, 0x02, 0, 0, 1, 0x65]);
        // A buffering period SEI before the IDR slice takes the sets in front
        // of it; an SEI of another kind does not, and a NAL unit of no bytes
        // is skipped.
        state = AnnexBState::default();
        out.clear();
        h264_annex_b(&[0, 0, 0, 3, 0x06, 0x00, 0x07, 0, 0, 0, 0, 0, 0, 0, 2, 0x65, 0x11], &sets, &mut state, &mut out).expect("writes");
        assert_eq!(out, [0, 0, 0, 1, 0x67, 0xAA, 0xBB, 0, 0, 0, 1, 0x68, 0xCC, 0, 0, 1, 0x06, 0x00, 0x07, 0, 0, 1, 0x65, 0x11]);
        state = AnnexBState::default();
        out.clear();
        h264_annex_b(&[0, 0, 0, 3, 0x06, 0x05, 0x07, 0, 0, 0, 2, 0x65, 0x11], &sets, &mut state, &mut out).expect("writes");
        assert_eq!(out, [0, 0, 0, 1, 0x06, 0x05, 0x07, 0, 0, 0, 1, 0x67, 0xAA, 0xBB, 0, 0, 0, 1, 0x68, 0xCC, 0, 0, 1, 0x65, 0x11]);
        assert!(h264_annex_b(&[0, 0, 0, 9, 1], &sets, &mut state, &mut out).is_none(), "a length past the sample");
        assert!(avcc(&[2, 0, 0]).is_none());
    }

    #[test]
    fn an_hvcc_record_gives_its_arrays_and_a_sample_becomes_annex_b() {
        let mut record = vec![1u8];
        record.extend_from_slice(&[0; 20]);
        record.push(0x0F);
        record.push(2);
        record.extend_from_slice(&[0xA0, 0, 1, 0, 2, 0x40, 0x01]);
        record.extend_from_slice(&[0xA1, 0, 1, 0, 2, 0x42, 0x01]);
        let sets = hvcc(&record).expect("reads");
        assert_eq!(sets.length_size, 4);
        assert_eq!(sets.annex_b, [0, 0, 0, 1, 0x40, 0x01, 0, 0, 0, 1, 0x42, 0x01]);
        // An IDR (type 19) unit, then a trailing picture (type 1).
        let mut out = Vec::new();
        hevc_annex_b(&[0, 0, 0, 2, 0x26, 0x01], &sets, &mut out).expect("writes");
        assert_eq!(out, [0, 0, 0, 1, 0x40, 0x01, 0, 0, 0, 1, 0x42, 0x01, 0, 0, 0, 1, 0x26, 0x01]);
        out.clear();
        hevc_annex_b(&[0, 0, 0, 2, 0x02, 0x01], &sets, &mut out).expect("writes");
        assert_eq!(out, [0, 0, 0, 1, 0x02, 0x01]);
    }

    #[test]
    fn an_audio_specific_config_gives_an_adts_header() {
        // AAC LC, 44.1 kHz, stereo: 0b00010 0100 0010 000.
        let config = audio_specific_config(&[0x12, 0x10]).expect("reads");
        assert_eq!(config, AudioConfig { object_type: 2, frequency_index: 4, sample_rate: 44_100, channel_config: 2 });
        let mut out = Vec::new();
        adts(&[0xDE, 0xAD, 0xBE, 0xEF], &config, &mut out).expect("writes");
        assert_eq!(out, [0xFF, 0xF1, 0x50, 0x80, 0x01, 0x7F, 0xFC, 0xDE, 0xAD, 0xBE, 0xEF]);
        // The escaped object type and the explicit rate.
        let escaped = audio_specific_config(&[0xF8, 0x7E, 0x01, 0x77, 0x00, 0x20]).expect("reads");
        assert_eq!((escaped.object_type, escaped.sample_rate, escaped.channel_config), (35, 48_000, 1));
        assert!(adts(&[0], &escaped, &mut out).is_none(), "ADTS writes the first four object types alone");
        assert!(audio_specific_config(&[0x12]).is_none());
    }
}
