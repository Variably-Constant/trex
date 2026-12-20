//! The event stream a MIDI file is read as: TREX's own layout of a file's
//! events, which [`crate::midi`] writes from the track chunks and this module
//! reads back, event by event, each event in the bytes the file wrote it with
//! and under the time its tempo map gives.
//!
//! A stream opens with a header: the magic `trexmidi`, the version, the file's
//! format, its division of time, the track the stream holds alone (0 for the
//! whole file, its tracks merged by tick), each track's name and event count,
//! whether the specification's reading of the tempo map differs from the one
//! every track's tempo events give, and the event count. Each event then holds
//! its flags, its track from 1, its tick, its delta from the event before it in
//! the stream, its time in nanoseconds, the specification's time where that
//! differs, the length of its bytes, and the bytes themselves as a file writes
//! an event: the status byte, never running, with its data; a meta event's
//! type, length and data; a system exclusive message's length and data. Every
//! integer before the bytes is a varint as the record stream writes them.
//!
//! The events cut ([`cut`]) reads a stream into one token an event, a
//! text-bearing meta event's head followed by the standard cut's tokens over
//! its text, and the units at every scale over them: the bars as the
//! partition, and the beats, the chords, the notes and the standard cut's own
//! groupings inside the text as layers.

use crate::ast::UnitField;
use crate::custom::ShapeSet;
use crate::lens::{CutInput, Cutting, Layout};
use crate::lexer::LexScratch;
use crate::rows::{read_varint, write_varint, write_varint9};
use crate::spill::{Placement, ReadError, Stack, Store, Writer as Stored, sorted};
use crate::supertoken::{self, Layer, Role, SuperToken, UnitsWriter, word_counts, words_written};
use crate::token::{Token, TokenKind};
use crate::typed::{Decimal, TypedValue};

/// The eight bytes a stream opens with.
pub const MAGIC: &[u8; 8] = b"trexmidi";

/// The stream format's version.
pub const VERSION: u64 = 1;

/// The tempo in force before any tempo event: half a million microseconds a
/// beat, 120 beats a minute.
pub const DEFAULT_TEMPO: u32 = 500_000;

/// What an event is, as one vocabulary over the channel messages, the system
/// exclusive messages and the meta events. Surface atoms: `\{event}` is every
/// class; `\{note_on}`, `\{controller}`, `\{tempo}`, `\{lyric}` and the rest
/// name one.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Class {
    /// A note released: status `8n`, with the pitch and the release velocity.
    NoteOff,
    /// A note struck: status `9n`, with the pitch and the velocity; a velocity
    /// of zero releases the note.
    NoteOn,
    /// Pressure on one held key: status `An`.
    Aftertouch,
    /// A control change: status `Bn`, with the controller and its value.
    Controller,
    /// A program change: status `Cn`.
    Program,
    /// Pressure on the whole channel: status `Dn`.
    Pressure,
    /// A pitch bend: status `En`, fourteen bits centered on zero.
    Bend,
    /// A system exclusive message, `F0` or its `F7` continuation.
    Sysex,
    /// A system common or real-time message, `F1` to `F6` and `F8` to `FE`,
    /// which a file is not meant to hold and some do.
    SystemMessage,
    /// The sequence number meta event, type 0.
    Sequence,
    /// A text event, meta type 1.
    TextEvent,
    /// A copyright notice, meta type 2.
    Copyright,
    /// A sequence or track name, meta type 3.
    TrackName,
    /// An instrument name, meta type 4.
    Instrument,
    /// A lyric, meta type 5.
    Lyric,
    /// A marker, meta type 6.
    Marker,
    /// A cue point, meta type 7.
    Cue,
    /// A program name, meta type 8.
    ProgramName,
    /// A device name, meta type 9.
    DeviceName,
    /// A channel prefix, meta type 32.
    ChannelPrefix,
    /// A port, meta type 33.
    Port,
    /// The end of a track, meta type 47.
    EndOfTrack,
    /// A tempo, meta type 81: microseconds a beat.
    Tempo,
    /// An SMPTE offset, meta type 84.
    SmpteOffset,
    /// A time signature, meta type 88.
    TimeSignature,
    /// A key signature, meta type 89.
    KeySignature,
    /// A sequencer-specific meta event, type 127.
    Sequencer,
    /// A meta event of a type none of the above names.
    Meta,
    /// Bytes that decode as no event: a data byte with no status before it,
    /// or an event the track ends inside.
    Invalid,
}

impl Class {
    /// Every class, in code order.
    pub const ALL: [Class; 29] = [
        Class::NoteOff,
        Class::NoteOn,
        Class::Aftertouch,
        Class::Controller,
        Class::Program,
        Class::Pressure,
        Class::Bend,
        Class::Sysex,
        Class::SystemMessage,
        Class::Sequence,
        Class::TextEvent,
        Class::Copyright,
        Class::TrackName,
        Class::Instrument,
        Class::Lyric,
        Class::Marker,
        Class::Cue,
        Class::ProgramName,
        Class::DeviceName,
        Class::ChannelPrefix,
        Class::Port,
        Class::EndOfTrack,
        Class::Tempo,
        Class::SmpteOffset,
        Class::TimeSignature,
        Class::KeySignature,
        Class::Sequencer,
        Class::Meta,
        Class::Invalid,
    ];

    /// The class's code, 0 to 28, in the order of [`Self::ALL`].
    #[must_use]
    pub fn code(self) -> u8 {
        Class::ALL.iter().position(|&c| c == self).map_or(0, |p| p as u8)
    }

    /// The class of `code`, where one has it.
    #[must_use]
    pub fn from_code(code: u8) -> Option<Class> {
        Class::ALL.get(usize::from(code)).copied()
    }

    /// The class's name, as a pattern writes it and a listing shows it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Class::NoteOff => "note_off",
            Class::NoteOn => "note_on",
            Class::Aftertouch => "aftertouch",
            Class::Controller => "controller",
            Class::Program => "program",
            Class::Pressure => "pressure",
            Class::Bend => "bend",
            Class::Sysex => "sysex",
            Class::SystemMessage => "system_message",
            Class::Sequence => "sequence",
            Class::TextEvent => "text_event",
            Class::Copyright => "copyright",
            Class::TrackName => "track_name",
            Class::Instrument => "instrument",
            Class::Lyric => "lyric",
            Class::Marker => "marker",
            Class::Cue => "cue",
            Class::ProgramName => "program_name",
            Class::DeviceName => "device_name",
            Class::ChannelPrefix => "channel_prefix",
            Class::Port => "port",
            Class::EndOfTrack => "end_of_track",
            Class::Tempo => "tempo",
            Class::SmpteOffset => "smpte_offset",
            Class::TimeSignature => "time_signature",
            Class::KeySignature => "key_signature",
            Class::Sequencer => "sequencer",
            Class::Meta => "meta",
            Class::Invalid => "invalid",
        }
    }

    /// The class `name` writes, where one does.
    #[must_use]
    pub fn parse(name: &str) -> Option<Class> {
        Class::ALL.iter().copied().find(|c| c.name() == name)
    }

    /// Whether the class is a channel message, whose status byte's low
    /// nibble is its channel.
    #[must_use]
    pub fn is_channel(self) -> bool {
        matches!(
            self,
            Class::NoteOff | Class::NoteOn | Class::Aftertouch | Class::Controller | Class::Program | Class::Pressure | Class::Bend
        )
    }

    /// Whether the class is a meta event, `FF` and a type byte.
    #[must_use]
    pub fn is_meta(self) -> bool {
        !self.is_channel() && !matches!(self, Class::Sysex | Class::SystemMessage | Class::Invalid)
    }

    /// Whether the class carries text, which the standard cut reads after
    /// the event's head.
    #[must_use]
    pub fn has_text(self) -> bool {
        matches!(
            self,
            Class::TextEvent
                | Class::Copyright
                | Class::TrackName
                | Class::Instrument
                | Class::Lyric
                | Class::Marker
                | Class::Cue
                | Class::ProgramName
                | Class::DeviceName
        )
    }

    /// The class of an event's bytes, the status byte first; a meta event's
    /// class is its type's.
    #[must_use]
    pub fn of_bytes(b: &[u8]) -> Class {
        let Some(&status) = b.first() else { return Class::Invalid };
        match status {
            0x80..=0x8F => Class::NoteOff,
            0x90..=0x9F => Class::NoteOn,
            0xA0..=0xAF => Class::Aftertouch,
            0xB0..=0xBF => Class::Controller,
            0xC0..=0xCF => Class::Program,
            0xD0..=0xDF => Class::Pressure,
            0xE0..=0xEF => Class::Bend,
            0xF0 | 0xF7 => Class::Sysex,
            0xF1..=0xF6 | 0xF8..=0xFE => Class::SystemMessage,
            0xFF => match b.get(1) {
                Some(0x00) => Class::Sequence,
                Some(0x01) => Class::TextEvent,
                Some(0x02) => Class::Copyright,
                Some(0x03) => Class::TrackName,
                Some(0x04) => Class::Instrument,
                Some(0x05) => Class::Lyric,
                Some(0x06) => Class::Marker,
                Some(0x07) => Class::Cue,
                Some(0x08) => Class::ProgramName,
                Some(0x09) => Class::DeviceName,
                Some(0x20) => Class::ChannelPrefix,
                Some(0x21) => Class::Port,
                Some(0x2F) => Class::EndOfTrack,
                Some(0x51) => Class::Tempo,
                Some(0x54) => Class::SmpteOffset,
                Some(0x58) => Class::TimeSignature,
                Some(0x59) => Class::KeySignature,
                Some(0x7F) => Class::Sequencer,
                Some(_) => Class::Meta,
                None => Class::Invalid,
            },
            _ => Class::Invalid,
        }
    }
}

/// How a file divides time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Division {
    /// Ticks a beat, the quarter note.
    Beat(u16),
    /// SMPTE time: frames a second, 24, 25, 29 for 29.97 or 30, and ticks a
    /// frame.
    Smpte { frames: u8, ticks: u8 },
}

impl Division {
    /// The division the header's word says.
    #[must_use]
    pub fn of(raw: u16) -> Division {
        if raw & 0x8000 == 0 {
            Division::Beat(raw)
        } else {
            Division::Smpte { frames: (0x100 - (raw >> 8)) as u8, ticks: (raw & 0xFF) as u8 }
        }
    }

    /// The header's word.
    #[must_use]
    pub fn raw(self) -> u16 {
        match self {
            Division::Beat(n) => n & 0x7FFF,
            Division::Smpte { frames, ticks } => ((0x100 - u16::from(frames)) << 8) | u16::from(ticks),
        }
    }

    /// Ticks a beat: the quarter note's, or one second's under SMPTE time.
    #[must_use]
    pub fn beat_ticks(self) -> u32 {
        match self {
            Division::Beat(n) => u32::from(n.max(1)),
            Division::Smpte { frames, ticks } => u32::from(frames.max(1)) * u32::from(ticks.max(1)),
        }
    }

    /// The nanoseconds `ticks` play for at `tempo` microseconds a beat, which
    /// SMPTE time does not read.
    #[must_use]
    pub fn nanos(self, ticks: u64, tempo: u32) -> u64 {
        let ticks = u128::from(ticks);
        let ns = match self {
            Division::Beat(n) => ticks * u128::from(tempo) * 1000 / u128::from(n.max(1)),
            Division::Smpte { frames: 29, ticks: t } => ticks * 1_000_000_000 * 1001 / (30_000 * u128::from(t.max(1))),
            Division::Smpte { frames, ticks: t } => ticks * 1_000_000_000 / (u128::from(frames.max(1)) * u128::from(t.max(1))),
        };
        u64::try_from(ns).unwrap_or(u64::MAX)
    }
}

/// One track as a stream's header names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackInfo {
    /// The track's name, from its first track name event; empty for none.
    pub name: String,
    /// How many events the track holds.
    pub events: u64,
}

/// A stream's header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub format: u16,
    pub division: Division,
    /// The one track the stream holds, from 1; 0 for the whole file.
    pub track: u32,
    pub tracks: Vec<TrackInfo>,
    /// Whether a tempo event is outside the first track of a format 1 file,
    /// so the specification's reading of time differs from the one every
    /// track's tempo events give, and each event carries both.
    pub spec_differs: bool,
    /// How many events follow.
    pub events: u64,
}

/// What a stream records of an event before its bytes: its track from 1,
/// its tick, its delta from the event before it, its time in nanoseconds,
/// the specification's time where the header says it differs, and whether
/// its bytes decode as no event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Record {
    pub track: u32,
    pub tick: u64,
    pub delta: u64,
    pub time_ns: u64,
    pub spec_ns: Option<u64>,
    pub invalid: bool,
}

/// A stream's event record flag: the specification's time follows the time.
const FLAG_SPEC: u64 = 1;
/// A stream's event record flag: the bytes decode as no event.
const FLAG_INVALID: u64 = 2;

fn write_string(out: &mut Vec<u8>, s: &str) {
    write_varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

/// Writes a stream: the header first, then each event.
pub struct Writer {
    bytes: Vec<u8>,
    events: u64,
    count_at: usize,
}

impl Writer {
    /// A writer whose header is `header` with its event count left to
    /// [`Writer::finish`].
    #[must_use]
    pub fn new(header: &Header) -> Writer {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        write_varint(&mut bytes, VERSION);
        write_varint(&mut bytes, u64::from(header.format));
        write_varint(&mut bytes, u64::from(header.division.raw()));
        write_varint(&mut bytes, u64::from(header.track));
        write_varint(&mut bytes, header.tracks.len() as u64);
        for track in &header.tracks {
            write_string(&mut bytes, &track.name);
            write_varint(&mut bytes, track.events);
        }
        write_varint(&mut bytes, u64::from(header.spec_differs));
        let count_at = bytes.len();
        write_varint9(&mut bytes, 0);
        Writer { bytes, events: 0, count_at }
    }

    /// Appends one event: its record and its bytes; where the event begins
    /// and ends in the stream.
    pub fn event(&mut self, record: &Record, bytes: &[u8]) -> (usize, usize) {
        let start = self.bytes.len();
        let flags = if record.spec_ns.is_some() { FLAG_SPEC } else { 0 } | if record.invalid { FLAG_INVALID } else { 0 };
        write_varint(&mut self.bytes, flags);
        write_varint(&mut self.bytes, u64::from(record.track));
        write_varint(&mut self.bytes, record.tick);
        write_varint(&mut self.bytes, record.delta);
        write_varint(&mut self.bytes, record.time_ns);
        if let Some(spec) = record.spec_ns {
            write_varint(&mut self.bytes, spec);
        }
        write_varint(&mut self.bytes, bytes.len() as u64);
        self.bytes.extend_from_slice(bytes);
        self.events += 1;
        (start, self.bytes.len())
    }

    /// Where the next event will begin.
    #[must_use]
    pub fn at(&self) -> usize {
        self.bytes.len()
    }

    /// The stream, its event count written.
    #[must_use]
    pub fn finish(mut self) -> Vec<u8> {
        let mut slot = Vec::with_capacity(9);
        write_varint9(&mut slot, self.events);
        self.bytes[self.count_at..self.count_at + 9].copy_from_slice(&slot);
        self.bytes
    }
}

/// One event as the stream holds it, with where its parts are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventAt {
    /// The track, from 1.
    pub track: u32,
    pub tick: u64,
    /// Ticks since the event before it in the stream.
    pub delta: u64,
    /// Nanoseconds from the start under every track's tempo events.
    pub time_ns: u64,
    /// Nanoseconds from the start under the first track's tempo events
    /// alone, where the stream carries the difference.
    pub spec_ns: Option<u64>,
    /// The event's first byte in the stream: its flags varint.
    pub start: usize,
    /// The first of the event's own bytes: its status byte.
    pub body: usize,
    pub end: usize,
    pub class: Class,
    /// The bytes of a text-bearing meta event's text, inside `body..end`.
    pub text: Option<(usize, usize)>,
}

fn cut_short(what: &str, at: usize) -> String {
    format!("the event stream ends inside {what} at byte {at}")
}

/// The variable-length quantity at `at`, as a file writes one: up to four
/// bytes of seven bits, the high bit set on every byte but the last.
#[must_use]
pub fn read_vlq(b: &[u8], at: usize) -> Option<(u32, usize)> {
    let mut v: u32 = 0;
    for i in 0..4 {
        let byte = *b.get(at + i)?;
        v = (v << 7) | u32::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return Some((v, i + 1));
        }
    }
    None
}

/// Appends `v` as a file's variable-length quantity.
pub fn write_vlq(out: &mut Vec<u8>, v: u32) {
    let mut groups = Vec::with_capacity(4);
    let mut rest = v & 0x0FFF_FFFF;
    loop {
        groups.push((rest & 0x7F) as u8);
        rest >>= 7;
        if rest == 0 {
            break;
        }
    }
    for (i, g) in groups.iter().rev().enumerate() {
        out.push(if i + 1 == groups.len() { *g } else { 0x80 | g });
    }
}

/// Where a meta event's data begins among its bytes, and how long it is, from
/// the `FF`, the type and the length.
fn meta_data(event: &[u8]) -> Option<(usize, usize)> {
    let (len, n) = read_vlq(event, 2)?;
    Some((2 + n, len as usize))
}

/// The event whose record is at `at` in a stream, or none where no event
/// reads there.
#[must_use]
pub fn event_at(bytes: &[u8], at: usize) -> Option<EventAt> {
    let mut p = at;
    let mut varint = || -> Option<u64> {
        let (v, n) = read_varint(bytes, p)?;
        p += n;
        Some(v)
    };
    let flags = varint()?;
    let track = u32::try_from(varint()?).unwrap_or(u32::MAX);
    let tick = varint()?;
    let delta = varint()?;
    let time_ns = varint()?;
    let spec_ns = if flags & FLAG_SPEC != 0 { Some(varint()?) } else { None };
    let len = varint()? as usize;
    let body = p;
    let end = body.checked_add(len)?;
    let event = bytes.get(body..end)?;
    let class = if flags & FLAG_INVALID != 0 { Class::Invalid } else { Class::of_bytes(event) };
    let text = if class.has_text() {
        meta_data(event).map(|(data, len)| (body + data, (body + data + len).min(end)))
    } else {
        None
    };
    Some(EventAt { track, tick, delta, time_ns, spec_ns, start: at, body, end, class, text })
}

impl EventAt {
    /// The event's own bytes: the status byte and what follows it.
    #[must_use]
    pub fn data<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        bytes.get(self.body..self.end).unwrap_or(&[])
    }

    /// The channel of a channel message, from 0.
    #[must_use]
    pub fn channel(&self, bytes: &[u8]) -> Option<u8> {
        self.class.is_channel().then(|| self.data(bytes).first().map_or(0, |s| s & 0x0F))
    }

    /// The pitch of a note or an aftertouch message, 0 to 127.
    #[must_use]
    pub fn pitch(&self, bytes: &[u8]) -> Option<u8> {
        matches!(self.class, Class::NoteOn | Class::NoteOff | Class::Aftertouch).then(|| self.data(bytes).get(1).copied()).flatten()
    }

    /// The velocity of a note message.
    #[must_use]
    pub fn velocity(&self, bytes: &[u8]) -> Option<u8> {
        matches!(self.class, Class::NoteOn | Class::NoteOff).then(|| self.data(bytes).get(2).copied()).flatten()
    }

    /// The controller of a control change.
    #[must_use]
    pub fn controller(&self, bytes: &[u8]) -> Option<u8> {
        (self.class == Class::Controller).then(|| self.data(bytes).get(1).copied()).flatten()
    }

    /// The message's value: a control change's value, a program, a channel
    /// pressure, an aftertouch's pressure, a pitch bend centered on zero, a
    /// sequence number, a channel prefix, a port.
    #[must_use]
    pub fn value(&self, bytes: &[u8]) -> Option<i64> {
        let d = self.data(bytes);
        let at = |i: usize| d.get(i).map(|&b| i64::from(b));
        match self.class {
            Class::Controller | Class::Aftertouch => at(2),
            Class::Program | Class::Pressure => at(1),
            Class::Bend => Some((at(1)? | (at(2)? << 7)) - 8192),
            Class::Sequence | Class::ChannelPrefix | Class::Port => {
                let (data, len) = meta_data(d)?;
                let held = d.get(data..data + len)?;
                Some(held.iter().fold(0i64, |v, &b| (v << 8) | i64::from(b)))
            }
            Class::SystemMessage => Some(d.iter().skip(1).fold(0i64, |v, &b| (v << 8) | i64::from(b))),
            _ => None,
        }
    }

    /// A tempo event's microseconds a beat.
    #[must_use]
    pub fn tempo_us(&self, bytes: &[u8]) -> Option<u32> {
        if self.class != Class::Tempo {
            return None;
        }
        let d = self.data(bytes);
        let (data, len) = meta_data(d)?;
        let held = d.get(data..data + len)?;
        Some(held.iter().fold(0u32, |v, &b| (v << 8) | u32::from(b)))
    }

    /// A time signature's numerator, its denominator as a note value (4 for
    /// a quarter), its clocks a click and its thirty-second notes a beat.
    #[must_use]
    pub fn time_signature(&self, bytes: &[u8]) -> Option<(u8, u16, u8, u8)> {
        if self.class != Class::TimeSignature {
            return None;
        }
        let d = self.data(bytes);
        let (data, len) = meta_data(d)?;
        let held = d.get(data..data + len)?;
        let numerator = *held.first()?;
        let power = held.get(1).copied().unwrap_or(2);
        let denominator = 1u16.checked_shl(u32::from(power)).unwrap_or(u16::MAX);
        Some((numerator, denominator, held.get(2).copied().unwrap_or(24), held.get(3).copied().unwrap_or(8)))
    }

    /// A key signature's sharps, negative for flats, and whether it is minor.
    #[must_use]
    pub fn key_signature(&self, bytes: &[u8]) -> Option<(i8, bool)> {
        if self.class != Class::KeySignature {
            return None;
        }
        let d = self.data(bytes);
        let (data, len) = meta_data(d)?;
        let held = d.get(data..data + len)?;
        Some((*held.first()? as i8, held.get(1).is_some_and(|&m| m != 0)))
    }

    /// An SMPTE offset's hours with the frame rate in their top bits,
    /// minutes, seconds, frames and fractional frames.
    #[must_use]
    pub fn smpte(&self, bytes: &[u8]) -> Option<[u8; 5]> {
        if self.class != Class::SmpteOffset {
            return None;
        }
        let d = self.data(bytes);
        let (data, len) = meta_data(d)?;
        let held = d.get(data..data + len)?;
        held.first_chunk::<5>().copied()
    }

    /// A meta event's type byte.
    #[must_use]
    pub fn meta_type(&self, bytes: &[u8]) -> Option<u8> {
        self.class.is_meta().then(|| self.data(bytes).get(1).copied()).flatten()
    }

    /// The bytes a meta event or a system exclusive message carries after
    /// its type and length.
    #[must_use]
    pub fn payload<'a>(&self, bytes: &'a [u8]) -> Option<&'a [u8]> {
        let d = self.data(bytes);
        if self.class.is_meta() {
            let (data, len) = meta_data(d)?;
            return d.get(data..data + len);
        }
        if self.class == Class::Sysex {
            let (len, n) = read_vlq(d, 1)?;
            return d.get(1 + n..1 + n + len as usize);
        }
        None
    }

    /// A text-bearing meta event's text, ill-formed sequences replaced.
    #[must_use]
    pub fn text_of(&self, bytes: &[u8]) -> Option<String> {
        let (s, e) = self.text?;
        Some(String::from_utf8_lossy(bytes.get(s..e)?).into_owned())
    }

    /// Whether the event strikes a note: a note on with a velocity above
    /// zero.
    #[must_use]
    pub fn strikes(&self, bytes: &[u8]) -> bool {
        self.class == Class::NoteOn && self.velocity(bytes).is_some_and(|v| v > 0)
    }

    /// Whether the event releases a note: a note off, or a note on at
    /// velocity zero.
    #[must_use]
    pub fn releases(&self, bytes: &[u8]) -> bool {
        self.class == Class::NoteOff || (self.class == Class::NoteOn && self.velocity(bytes) == Some(0))
    }

    /// The event's value: a note's name, a tempo's beats a minute, a time
    /// signature as `4/4`, a key as `F# minor`, an SMPTE offset as
    /// `hh:mm:ss:ff.ss`, a text event's text, a payload's bytes in hex, a
    /// message's number; none for an end of track or an invalid event.
    #[must_use]
    pub fn value_of(&self, bytes: &[u8]) -> Option<TypedValue> {
        match self.class {
            Class::NoteOn | Class::NoteOff => self.pitch(bytes).map(|p| TypedValue::Text(note_name(p))),
            Class::Aftertouch | Class::Controller | Class::Program | Class::Pressure | Class::Bend | Class::Sequence | Class::ChannelPrefix | Class::Port | Class::SystemMessage => {
                self.value(bytes).map(|v| TypedValue::Num(Decimal::from_i64(v)))
            }
            Class::Tempo => self.tempo_us(bytes).and_then(bpm_decimal).map(TypedValue::Num),
            Class::TimeSignature => self.time_signature(bytes).map(|(n, d, _, _)| TypedValue::Text(format!("{n}/{d}"))),
            Class::KeySignature => self.key_signature(bytes).map(|(sharps, minor)| TypedValue::Text(key_name(sharps, minor))),
            Class::SmpteOffset => self.smpte(bytes).map(|[h, m, s, f, sub]| TypedValue::Text(format!("{:02}:{m:02}:{s:02}:{f:02}.{sub:02}", h & 0x1F))),
            Class::Sysex | Class::Sequencer | Class::Meta => self.payload(bytes).map(|p| TypedValue::Text(hex_of(p))),
            Class::EndOfTrack | Class::Invalid => None,
            _ => self.text_of(bytes).map(TypedValue::Text),
        }
    }
}

/// The bytes as hex, two digits a byte.
#[must_use]
pub fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The name of a pitch: its note letter, a sharp where it has one, and its
/// octave, middle C being `C4`.
#[must_use]
pub fn note_name(pitch: u8) -> String {
    const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", NAMES[usize::from(pitch % 12)], i32::from(pitch / 12) - 1)
}

/// The name of a key: its tonic and its mode, `C major`, `F# minor`.
#[must_use]
pub fn key_name(sharps: i8, minor: bool) -> String {
    const MAJOR: [&str; 15] = ["Cb", "Gb", "Db", "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#"];
    const MINOR: [&str; 15] = ["Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#", "G#", "D#", "A#"];
    let i = usize::from((sharps.clamp(-7, 7) + 7) as u8);
    if minor { format!("{} minor", MINOR[i]) } else { format!("{} major", MAJOR[i]) }
}

/// Beats a minute at `tempo` microseconds a beat.
#[must_use]
pub fn bpm(tempo: u32) -> f64 {
    60_000_000.0 / f64::from(tempo.max(1))
}

/// Beats a minute as a decimal of three places.
#[must_use]
pub fn bpm_decimal(tempo: u32) -> Option<Decimal> {
    Decimal::parse(&format!("{:.3}", bpm(tempo)))
}

/// Nanoseconds as seconds with three places, `0.500s`.
#[must_use]
pub fn seconds_text(ns: u64) -> String {
    format!("{}.{:03}s", ns / 1_000_000_000, (ns % 1_000_000_000) / 1_000_000)
}

/// Nanoseconds as an exact count of seconds, for a number in JSON.
#[must_use]
pub fn seconds_exact(ns: u64) -> String {
    let frac = format!("{:09}", ns % 1_000_000_000);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() { (ns / 1_000_000_000).to_string() } else { format!("{}.{frac}", ns / 1_000_000_000) }
}

/// Reads a stream: the header, then each event with where its parts are.
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    header: Header,
}

impl<'a> Reader<'a> {
    /// A reader over `bytes`, its header read.
    ///
    /// # Errors
    ///
    /// Bytes that are no event stream: another magic, another version, or a
    /// header cut short.
    pub fn new(bytes: &'a [u8]) -> Result<Reader<'a>, String> {
        if !bytes.starts_with(MAGIC) {
            return Err("the bytes are no event stream: they do not open with trexmidi".to_string());
        }
        let mut at = MAGIC.len();
        let varint = |what: &str, at: &mut usize| -> Result<u64, String> {
            let (v, len) = read_varint(bytes, *at).ok_or_else(|| cut_short(what, *at))?;
            *at += len;
            Ok(v)
        };
        let string = |what: &str, at: &mut usize| -> Result<String, String> {
            let (len, used) = read_varint(bytes, *at).ok_or_else(|| cut_short(what, *at))?;
            let start = *at + used;
            let end = start + len as usize;
            let text = bytes.get(start..end).ok_or_else(|| cut_short(what, start))?;
            *at = end;
            Ok(String::from_utf8_lossy(text).into_owned())
        };
        let version = varint("the version", &mut at)?;
        if version != VERSION {
            return Err(format!("an event stream of version {version}; this TREX reads version {VERSION}"));
        }
        let format = varint("the format", &mut at)? as u16;
        let division = Division::of(varint("the division", &mut at)? as u16);
        let track = varint("the track", &mut at)? as u32;
        let count = varint("the track count", &mut at)?;
        // A track takes its name and its event count, two varints of a byte
        // at least, so a count the bytes left cannot hold is cut short before
        // its store is made.
        if count > (bytes.len() - at) as u64 / 2 {
            return Err(cut_short("the tracks", at));
        }
        let mut tracks = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let name = string("a track name", &mut at)?;
            let events = varint("a track's event count", &mut at)?;
            tracks.push(TrackInfo { name, events });
        }
        let spec_differs = varint("the tempo flag", &mut at)? != 0;
        let events = varint("the event count", &mut at)?;
        Ok(Reader { bytes, at, header: Header { format, division, track, tracks, spec_differs, events } })
    }

    #[must_use]
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Where the first event begins: the byte after the header.
    #[must_use]
    pub fn body_start(&self) -> usize {
        self.at
    }

    /// The next event, or none at the end of the stream.
    ///
    /// # Errors
    ///
    /// An event cut short.
    pub fn next_event(&mut self) -> Result<Option<EventAt>, String> {
        if self.at >= self.bytes.len() {
            return Ok(None);
        }
        let event = event_at(self.bytes, self.at).ok_or_else(|| cut_short("an event", self.at))?;
        self.at = event.end;
        Ok(Some(event))
    }
}

/// A whole stream read back: its header and every event.
///
/// # Errors
///
/// What [`Reader::new`] and [`Reader::next_event`] refuse.
pub fn parse(bytes: &[u8]) -> Result<(Header, Vec<EventAt>), String> {
    let mut reader = Reader::new(bytes)?;
    // An event takes six varints of a byte at least, so the room made for the
    // events is what the bytes left can hold, whatever count the header
    // states.
    let room = ((bytes.len() - reader.body_start()) / 6) as u64;
    let mut events = Vec::with_capacity(reader.header().events.min(room) as usize);
    while let Some(event) = reader.next_event()? {
        events.push(event);
    }
    Ok((reader.header, events))
}

/// The layout of an event stream a reading carries: the file's format and
/// division, the track the stream holds alone, and whether its events carry
/// the specification's time beside the time. The track names are in the
/// header, which [`EventsLayout::header`] reads again from the bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventsLayout {
    pub format: u16,
    pub division: Division,
    pub track: u32,
    pub spec_differs: bool,
}

impl EventsLayout {
    #[must_use]
    pub fn of(header: &Header) -> EventsLayout {
        EventsLayout { format: header.format, division: header.division, track: header.track, spec_differs: header.spec_differs }
    }

    /// The stream's header, read again from its bytes.
    ///
    /// # Errors
    ///
    /// What [`Reader::new`] refuses.
    pub fn header(bytes: &[u8]) -> Result<Header, String> {
        Reader::new(bytes).map(|reader| reader.header)
    }
}

/// The fold of a bar. The fields of each fold of the events cut have fixed
/// places in memory, so a reading can keep its folds in a store.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarFold {
    /// The bar, from 1 in its sequence.
    pub number: u32,
    pub numerator: u8,
    /// The denominator as a note value, 4 for a quarter.
    pub denominator: u16,
    /// Microseconds a beat as the bar opens.
    pub tempo: u32,
    /// Notes struck in the bar.
    pub notes: u32,
    pub events: u32,
    /// The bar's length in ticks.
    pub ticks: u64,
    pub tick: u64,
    /// The bar's length in nanoseconds.
    pub nanos: u64,
    pub time_ns: u64,
    /// The track whose sequence the bar is in, for a format 2 file or a
    /// track stream; 0 for a merged stream.
    pub track: u32,
}

/// The fold of a beat.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BeatFold {
    /// The beat, from 1 in its bar.
    pub number: u32,
    pub bar: u32,
    pub notes: u32,
    pub events: u32,
    pub ticks: u64,
    pub tick: u64,
    pub nanos: u64,
    pub time_ns: u64,
}

/// The fold of a chord: the notes struck at one tick.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChordFold {
    pub notes: u32,
    pub low: u8,
    pub high: u8,
    pub tick: u64,
    pub time_ns: u64,
    /// The track of the first note struck.
    pub track: u32,
}

/// The fold of a note: a note on with its release.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoteFold {
    pub pitch: u8,
    pub velocity: u8,
    /// Ticks until the release, or until the sequence ends where none comes.
    pub duration: u64,
    pub nanos: u64,
    pub channel: u8,
    pub track: u32,
    pub tick: u64,
    pub time_ns: u64,
}

/// The fold of a unit the events cut made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    Bar(BarFold),
    Beat(BeatFold),
    Chord(ChordFold),
    Note(NoteFold),
}

impl Fold {
    /// The fold's value for `field`, where the unit has it: a time field in
    /// seconds, a tempo in beats a minute, a span in semitones.
    #[must_use]
    pub fn field(&self, field: &UnitField) -> Option<f64> {
        let secs = |ns: u64| ns as f64 / 1e9;
        let v = match (self, field) {
            (Fold::Bar(b), UnitField::Number) => f64::from(b.number),
            (Fold::Bar(b), UnitField::Numerator) => f64::from(b.numerator),
            (Fold::Bar(b), UnitField::Denominator) => f64::from(b.denominator),
            (Fold::Bar(b), UnitField::Tempo) => f64::from(b.tempo),
            (Fold::Bar(b), UnitField::Bpm) => bpm(b.tempo),
            (Fold::Bar(b), UnitField::Notes) => f64::from(b.notes),
            (Fold::Bar(b), UnitField::Len | UnitField::Events) => f64::from(b.events),
            (Fold::Bar(b), UnitField::Ticks) => b.ticks as f64,
            (Fold::Bar(b), UnitField::Tick) => b.tick as f64,
            (Fold::Bar(b), UnitField::Seconds) => secs(b.nanos),
            (Fold::Bar(b), UnitField::Time) => secs(b.time_ns),
            (Fold::Bar(b), UnitField::Track) => f64::from(b.track),
            (Fold::Beat(b), UnitField::Number) => f64::from(b.number),
            (Fold::Beat(b), UnitField::Measure) => f64::from(b.bar),
            (Fold::Beat(b), UnitField::Notes) => f64::from(b.notes),
            (Fold::Beat(b), UnitField::Len | UnitField::Events) => f64::from(b.events),
            (Fold::Beat(b), UnitField::Ticks) => b.ticks as f64,
            (Fold::Beat(b), UnitField::Tick) => b.tick as f64,
            (Fold::Beat(b), UnitField::Seconds) => secs(b.nanos),
            (Fold::Beat(b), UnitField::Time) => secs(b.time_ns),
            (Fold::Chord(c), UnitField::Len | UnitField::Notes) => f64::from(c.notes),
            (Fold::Chord(c), UnitField::Low) => f64::from(c.low),
            (Fold::Chord(c), UnitField::High) => f64::from(c.high),
            (Fold::Chord(c), UnitField::Span) => f64::from(c.high) - f64::from(c.low),
            (Fold::Chord(c), UnitField::Tick) => c.tick as f64,
            (Fold::Chord(c), UnitField::Time) => secs(c.time_ns),
            (Fold::Chord(c), UnitField::Track) => f64::from(c.track),
            (Fold::Note(n), UnitField::Pitch) => f64::from(n.pitch),
            (Fold::Note(n), UnitField::Velocity) => f64::from(n.velocity),
            (Fold::Note(n), UnitField::Len | UnitField::Duration) => n.duration as f64,
            (Fold::Note(n), UnitField::Seconds) => secs(n.nanos),
            (Fold::Note(n), UnitField::Channel) => f64::from(n.channel),
            (Fold::Note(n), UnitField::Track) => f64::from(n.track),
            (Fold::Note(n), UnitField::Tick) => n.tick as f64,
            (Fold::Note(n), UnitField::Time) => secs(n.time_ns),
            _ => return None,
        };
        Some(v)
    }
}

/// The folds of the bars, the partition of the events cut, or of one of its
/// layers. The partition and each layer hold one kind of unit, so each
/// keeps one kind of fold.
#[derive(Clone, Debug)]
pub enum Folds {
    Bars(Store<BarFold>),
    Beats(Store<BeatFold>),
    Chords(Store<ChordFold>),
    Notes(Store<NoteFold>),
}

impl Folds {
    /// How many folds there are, one for each unit.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Folds::Bars(store) => store.len(),
            Folds::Beats(store) => store.len(),
            Folds::Chords(store) => store.len(),
            Folds::Notes(store) => store.len(),
        }
    }

    /// Whether there is no fold.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The fold of unit `k`; `None` past the last.
    #[must_use]
    pub fn get(&self, k: usize) -> Option<Fold> {
        Some(match self {
            Folds::Bars(store) => Fold::Bar(*store.get(k)?),
            Folds::Beats(store) => Fold::Beat(*store.get(k)?),
            Folds::Chords(store) => Fold::Chord(*store.get(k)?),
            Folds::Notes(store) => Fold::Note(*store.get(k)?),
        })
    }
}

/// The tempo map's state at a tick: the tempo in force since `tick`, where
/// the stream was at `ns` then.
#[derive(Clone, Copy, Debug)]
struct TempoState {
    tick: u64,
    ns: u64,
    tempo: u32,
}

impl TempoState {
    fn fresh() -> TempoState {
        TempoState { tick: 0, ns: 0, tempo: DEFAULT_TEMPO }
    }

    /// The nanoseconds at `tick`, at or after the state's own.
    fn at(&self, tick: u64, division: Division) -> u64 {
        self.ns.saturating_add(division.nanos(tick.saturating_sub(self.tick), self.tempo))
    }
}

/// Where a run of a sequence's events ends: the tick and the time of its
/// last event. `ordinal` numbers the runs from 0 as the stream holds them,
/// and `seq` is the sequence: the track in a format 2 file, 0 otherwise. Its
/// fields have fixed places in memory, so a store of them can go to a spill
/// file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SequenceEnd {
    pub(crate) ordinal: u64,
    pub(crate) tick: u64,
    pub(crate) time_ns: u64,
    pub(crate) seq: u32,
}

/// A note struck or released, kept to be sorted by its run, its track,
/// channel and pitch, and its place in the stream, so that the note after
/// each in that order is the one that ends it. Its fields have fixed places
/// in memory, so a store of them can go to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NoteMark {
    pub(crate) ordinal: u64,
    /// The event's place among the stream's events.
    pub(crate) at: u64,
    pub(crate) tick: u64,
    pub(crate) time_ns: u64,
    /// For a note struck, its number among the notes struck.
    pub(crate) note: u64,
    pub(crate) track: u32,
    pub(crate) seq: u32,
    pub(crate) channel: u8,
    pub(crate) pitch: u8,
    pub(crate) strikes: bool,
}

/// A struck note's length in ticks and in nanoseconds, by its number among
/// the notes struck. Its fields have fixed places in memory, so a store of
/// them can go to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NoteLength {
    pub(crate) note: u64,
    pub(crate) ticks: u64,
    pub(crate) nanos: u64,
}

/// Each struck note's length, by its number among the notes struck: until
/// the next note on or note off of the same pitch and channel in the same
/// track and run of its sequence, or, where none comes, until the last event
/// of the first run of its sequence. The notes struck and released are
/// sorted into a store, and so are the lengths, each placed by `place`.
///
/// # Errors
///
/// What the stream's reader refuses, or `TREX_SPILL` holding a value it
/// does not take, as [`ReadError::Invalid`]; a store the system would not
/// make, write or read, as [`ReadError::Refused`].
fn note_lengths(bytes: &[u8], format: u16, place: &Placement) -> Result<Store<NoteLength>, ReadError> {
    let sequence = |e: &EventAt| if format == 2 { e.track } else { 0 };
    // The first reading counts the notes and their marks, and keeps where
    // each run of a sequence ends.
    let mut reader = Reader::new(bytes)?;
    let (mut marks, mut notes) = (0usize, 0usize);
    let mut runs: Stack<SequenceEnd> = Stack::new(place);
    let mut open: Option<u32> = None;
    while let Some(e) = reader.next_event()? {
        let seq = sequence(&e);
        if open == Some(seq) {
            if let Some(run) = runs.last_mut() {
                (run.tick, run.time_ns) = (e.tick, e.time_ns);
            }
        } else {
            runs.push(SequenceEnd { ordinal: runs.len() as u64, tick: e.tick, time_ns: e.time_ns, seq })?;
            open = Some(seq);
        }
        marks += usize::from(mark_of(&e, bytes, 0, 0, 0, seq).is_some());
        notes += usize::from(e.strikes(bytes));
    }
    let count = runs.len();
    let ends = (0..count).step_by(crate::spill::BLOCK).flat_map(|from| match runs.range(from, crate::spill::BLOCK.min(count - from)) {
        Ok(block) => block.into_iter().map(Ok).collect::<Vec<_>>(),
        Err(why) => vec![Err(why)],
    });
    let ends = sorted(count, ends, place, |end| (end.seq, end.ordinal))?;
    drop(runs);
    // Where the first run of the sequence `seq` ends.
    let end_of = |seq: u32| -> (u64, u64) {
        let k = ends.partition_point(|end| end.seq < seq);
        ends.get(k).filter(|end| end.seq == seq).map_or((0, 0), |end| (end.tick, end.time_ns))
    };
    // The second reading marks each note on and note off with its run.
    let mut reader = Reader::new(bytes)?;
    let (mut at, mut ordinal, mut note) = (0u64, 0u64, 0u64);
    let mut open: Option<u32> = None;
    let each = std::iter::from_fn(|| {
        loop {
            let e = match reader.next_event() {
                Ok(Some(e)) => e,
                Ok(None) => return None,
                Err(why) => return Some(Err(ReadError::Invalid(why))),
            };
            let seq = sequence(&e);
            if open.is_some_and(|run| run != seq) {
                ordinal += 1;
            }
            open = Some(seq);
            let mark = mark_of(&e, bytes, ordinal, at, note, seq);
            at += 1;
            note += u64::from(e.strikes(bytes));
            if let Some(mark) = mark {
                return Some(Ok(mark));
            }
        }
    });
    let marked = sorted(marks, each, place, |m| (m.ordinal, m.track, m.channel, m.pitch, m.at))?;
    let lengths = (0..marked.len()).filter(|&k| marked[k].strikes).map(|k| Ok(length_at(&marked, k, end_of)));
    sorted(notes, lengths, place, |l| l.note)
}

/// The mark of the event `e` where it strikes or releases a note of a
/// pitch: `ordinal` numbers its run of its sequence `seq`, `at` is its place
/// in the stream, and `note` is the number a note it strikes takes.
fn mark_of(e: &EventAt, bytes: &[u8], ordinal: u64, at: u64, note: u64, seq: u32) -> Option<NoteMark> {
    let strikes = e.strikes(bytes);
    let pitch = e.pitch(bytes)?;
    (strikes || e.releases(bytes)).then(|| NoteMark { ordinal, at, tick: e.tick, time_ns: e.time_ns, note, track: e.track, seq, channel: e.channel(bytes).unwrap_or(0), pitch, strikes })
}

/// The length of the note struck at `k` among `marked`, which are sorted by
/// run, track, channel, pitch and place: until the mark after it where that
/// one has the same run, track, channel and pitch, else until `end_of` its
/// sequence gives.
fn length_at(marked: &[NoteMark], k: usize, end_of: impl Fn(u32) -> (u64, u64)) -> NoteLength {
    let m = marked[k];
    let next = marked.get(k + 1).filter(|n| (n.ordinal, n.track, n.channel, n.pitch) == (m.ordinal, m.track, m.channel, m.pitch));
    let (tick, time_ns) = next.map_or_else(|| end_of(m.seq), |n| (n.tick, n.time_ns));
    NoteLength { note: m.note, ticks: tick.saturating_sub(m.tick), nanos: time_ns.saturating_sub(m.time_ns) }
}

/// Each struck note's length in ticks, by its number among the notes struck,
/// as [`note_lengths`] finds it, from `events` held in memory.
fn note_ticks(events: &[EventAt], bytes: &[u8], format: u16) -> Vec<u64> {
    let (mut marks, mut runs, mut note) = (Vec::new(), Vec::<SequenceEnd>::new(), 0u64);
    for (at, e) in events.iter().enumerate() {
        let seq = if format == 2 { e.track } else { 0 };
        match runs.last_mut() {
            Some(run) if run.seq == seq => (run.tick, run.time_ns) = (e.tick, e.time_ns),
            _ => runs.push(SequenceEnd { ordinal: runs.len() as u64, tick: e.tick, time_ns: e.time_ns, seq }),
        }
        marks.extend(mark_of(e, bytes, runs.len() as u64 - 1, at as u64, note, seq));
        note += u64::from(e.strikes(bytes));
    }
    marks.sort_by_key(|m| (m.ordinal, m.track, m.channel, m.pitch, m.at));
    runs.sort_by_key(|run| (run.seq, run.ordinal));
    let end_of = |seq: u32| {
        let k = runs.partition_point(|run| run.seq < seq);
        runs.get(k).filter(|run| run.seq == seq).map_or((0, 0), |run| (run.tick, run.time_ns))
    };
    let mut ticks = vec![0u64; note as usize];
    for k in (0..marks.len()).filter(|&k| marks[k].strikes) {
        let length = length_at(&marks, k, end_of);
        ticks[length.note as usize] = length.ticks;
    }
    ticks
}

/// The events cut as a lens: the bytes as an event stream.
///
/// # Errors
///
/// Bytes that are no event stream, as [`Reader::new`] and
/// [`Reader::next_event`] refuse them, or what [`cut_as`] refuses.
pub fn cut(input: &CutInput) -> Result<Cutting, ReadError> {
    cut_as(input.bytes, input.shapes)
}

/// A unit under construction: its first and last byte, its notes and its
/// events so far.
struct Open {
    start: usize,
    end: usize,
    notes: u32,
    events: u32,
}

impl Open {
    fn new(start: usize, end: usize) -> Open {
        Open { start, end, notes: 0, events: 0 }
    }

    fn take(&mut self, span: (usize, usize), strikes: bool) {
        self.end = self.end.max(span.1);
        self.events += 1;
        if strikes {
            self.notes += 1;
        }
    }
}

/// A time signature in force: its parts, and the ticks of a bar and of a
/// beat under the division.
struct Meter {
    numerator: u8,
    denominator: u16,
    bar_ticks: u64,
    beat_ticks: u64,
}

impl Meter {
    fn of(numerator: u8, denominator: u16, division: Division) -> Meter {
        let quarter = u64::from(division.beat_ticks());
        let beat_ticks = (quarter * 4 / u64::from(denominator.max(1))).max(1);
        Meter { numerator, denominator, bar_ticks: (beat_ticks * u64::from(numerator.max(1))).max(1), beat_ticks }
    }
}

/// Where the cut puts each bar, beat or chord it closes: counted on its first
/// reading of the events, written on its second.
trait Sink<F> {
    fn put(&mut self, unit: SuperToken, fold: F);
}

/// A count of the units put.
#[derive(Default)]
struct Counted(usize);

impl<F> Sink<F> for Counted {
    fn put(&mut self, _unit: SuperToken, _fold: F) {
        self.0 += 1;
    }
}

impl<F: crate::spill::Record + Copy> Sink<F> for UnitsWriter<F> {
    fn put(&mut self, unit: SuperToken, fold: F) {
        self.push(unit, fold);
    }
}

/// The bars and the beats under construction over one sequence.
struct Measure {
    division: Division,
    meter: Meter,
    tempo: TempoState,
    bar_start: u64,
    bar_number: u32,
    beat_start: u64,
    beat_number: u32,
    bar: Option<Open>,
    beat: Option<Open>,
    /// The tempo as the open bar began.
    bar_tempo: u32,
    track: u32,
}

impl Measure {
    fn fresh(division: Division, track: u32) -> Measure {
        Measure {
            division,
            meter: Meter::of(4, 4, division),
            tempo: TempoState::fresh(),
            bar_start: 0,
            bar_number: 1,
            beat_start: 0,
            beat_number: 1,
            bar: None,
            beat: None,
            bar_tempo: DEFAULT_TEMPO,
            track,
        }
    }

    /// Closes the open beat, ending at `end_tick`.
    fn close_beat(&mut self, beats: &mut impl Sink<BeatFold>, end_tick: u64) {
        if let Some(open) = self.beat.take() {
            let start_ns = self.tempo.at(self.beat_start, self.division);
            let end_ns = self.tempo.at(end_tick, self.division);
            beats.put(
                SuperToken { start: open.start, end: open.end, depth: 0, role: Role::Beat },
                BeatFold {
                    number: self.beat_number,
                    bar: self.bar_number,
                    notes: open.notes,
                    events: open.events,
                    ticks: end_tick.saturating_sub(self.beat_start),
                    tick: self.beat_start,
                    nanos: end_ns.saturating_sub(start_ns),
                    time_ns: start_ns,
                },
            );
        }
    }

    /// Closes the open bar, ending at `end_tick`.
    fn close_bar(&mut self, bars: &mut impl Sink<BarFold>, end_tick: u64) {
        if let Some(open) = self.bar.take() {
            let start_ns = self.tempo.at(self.bar_start, self.division);
            let end_ns = self.tempo.at(end_tick, self.division);
            bars.put(
                SuperToken { start: open.start, end: open.end, depth: 0, role: Role::Measure },
                BarFold {
                    number: self.bar_number,
                    numerator: self.meter.numerator,
                    denominator: self.meter.denominator,
                    tempo: self.bar_tempo,
                    notes: open.notes,
                    events: open.events,
                    ticks: end_tick.saturating_sub(self.bar_start),
                    tick: self.bar_start,
                    nanos: end_ns.saturating_sub(start_ns),
                    time_ns: start_ns,
                    track: self.track,
                },
            );
        }
    }

    /// Closes the open beat and bar at the ends their meter gives them.
    fn close_all(&mut self, bars: &mut impl Sink<BarFold>, beats: &mut impl Sink<BeatFold>) {
        let beat_end = self.beat_start + self.meter.beat_ticks;
        self.close_beat(beats, beat_end);
        let bar_end = self.bar_start + self.meter.bar_ticks;
        self.close_bar(bars, bar_end);
    }

    /// Opens the bar after the open one at `at`.
    fn next_bar(&mut self, bars: &mut impl Sink<BarFold>, beats: &mut impl Sink<BeatFold>, at: u64) {
        self.close_beat(beats, at);
        self.close_bar(bars, at);
        self.bar_start = at;
        self.bar_number += 1;
        self.beat_start = at;
        self.beat_number = 1;
        self.bar_tempo = self.tempo.tempo;
    }
}

/// The cut over an event stream: one token an event, a text-bearing meta
/// event's head followed by the standard cut's tokens over its text; the
/// bars as the partition, each from its first event to its last, under the
/// time signature in force, 4/4 where none has sounded; and the layers over
/// them: the beats, the chords of notes struck at one tick, the notes with
/// their releases, and the standard cut's own supertokens inside the text.
///
/// # Errors
///
/// Bytes that are no event stream, or `TREX_SPILL` holding a value it does
/// not take, as [`ReadError::Invalid`]; a store the system would not make,
/// write or read, as [`ReadError::Refused`].
pub fn cut_as(bytes: &[u8], shapes: &ShapeSet) -> Result<Cutting, ReadError> {
    cut_with(bytes, shapes, &Placement::Measured)
}

/// The bars and the beats as the events come: each sequence from tick 0,
/// the time signature in force deciding a bar's ticks and its beats, a
/// signature inside a bar opening a new one where it sounds.
struct Measuring {
    division: Division,
    format: u16,
    track: u32,
    measure: Measure,
    /// The sequence the open bar is in.
    open: Option<u32>,
}

impl Measuring {
    fn new(header: &Header) -> Measuring {
        Measuring { division: header.division, format: header.format, track: header.track, measure: Measure::fresh(header.division, header.track), open: None }
    }

    /// Takes the event `e`, whose first byte and last token's end are `span`.
    fn take(&mut self, e: &EventAt, span: (usize, usize), bytes: &[u8], bars: &mut impl Sink<BarFold>, beats: &mut impl Sink<BeatFold>) {
        let seq = if self.format == 2 { e.track } else { 0 };
        if self.open != Some(seq) {
            self.measure.close_all(bars, beats);
            self.open = Some(seq);
            self.measure = Measure::fresh(self.division, if self.format == 2 { e.track } else { self.track });
        }
        let measure = &mut self.measure;
        // A time signature at a bar's first tick sets that bar's meter; one
        // inside a bar ends the bar where it sounds and opens the next.
        if let Some((numerator, denominator, _, _)) = e.time_signature(bytes) {
            if e.tick > measure.bar_start {
                measure.next_bar(bars, beats, e.tick);
            }
            measure.meter = Meter::of(numerator, denominator, self.division);
        }
        while e.tick >= measure.bar_start + measure.meter.bar_ticks {
            let at = measure.bar_start + measure.meter.bar_ticks;
            measure.next_bar(bars, beats, at);
        }
        while e.tick >= measure.beat_start + measure.meter.beat_ticks {
            let at = measure.beat_start + measure.meter.beat_ticks;
            measure.close_beat(beats, at);
            measure.beat_start = at;
            measure.beat_number += 1;
        }
        let strikes = e.strikes(bytes);
        if measure.bar.is_none() {
            measure.bar_tempo = measure.tempo.tempo;
        }
        measure.bar.get_or_insert_with(|| Open::new(span.0, span.1)).take(span, strikes);
        measure.beat.get_or_insert_with(|| Open::new(span.0, span.1)).take(span, strikes);
        if let Some(us) = e.tempo_us(bytes) {
            measure.tempo = TempoState { tick: e.tick, ns: e.time_ns, tempo: us.max(1) };
            if measure.bar.as_ref().is_some_and(|open| open.events == 1) || e.tick == measure.bar_start {
                measure.bar_tempo = us.max(1);
            }
        }
    }

    /// Closes the open beat and bar after the last event.
    fn finish(&mut self, bars: &mut impl Sink<BarFold>, beats: &mut impl Sink<BeatFold>) {
        self.measure.close_all(bars, beats);
    }
}

/// The chord under construction as the events come: the notes struck at one
/// tick of one sequence, two or more.
#[derive(Default)]
struct Chording {
    /// The sequence and the tick of the run of events at hand.
    at: Option<(u32, u64)>,
    /// The time of the run's first event.
    time_ns: u64,
    /// The first note's first byte and the last note's end.
    first: Option<usize>,
    last: usize,
    notes: u32,
    low: u8,
    high: u8,
    /// The track of the first note struck.
    track: u32,
}

impl Chording {
    /// Takes the event `e` of the sequence `seq`, whose first byte and last
    /// token's end are `span`.
    fn take(&mut self, seq: u32, e: &EventAt, span: (usize, usize), bytes: &[u8], chords: &mut impl Sink<ChordFold>) {
        if self.at != Some((seq, e.tick)) {
            self.finish(chords);
            *self = Chording { at: Some((seq, e.tick)), time_ns: e.time_ns, low: u8::MAX, ..Chording::default() };
        }
        if e.strikes(bytes) {
            if self.first.is_none() {
                self.first = Some(span.0);
                self.track = e.track;
            }
            let pitch = e.pitch(bytes).unwrap_or(0);
            self.last = span.1;
            self.notes += 1;
            self.low = self.low.min(pitch);
            self.high = self.high.max(pitch);
        }
    }

    /// Puts the run's chord where it struck two notes or more.
    fn finish(&mut self, chords: &mut impl Sink<ChordFold>) {
        if self.notes >= 2
            && let (Some(start), Some((_, tick))) = (self.first, self.at)
        {
            let fold = ChordFold { notes: self.notes, low: self.low, high: self.high, tick, time_ns: self.time_ns, track: self.track };
            chords.put(SuperToken { start, end: self.last, depth: 0, role: Role::Chord }, fold);
        }
    }
}

/// [`cut_as`], with `place` deciding where each structure is kept. The events
/// are read to count the tokens and the units, the notes' lengths are found,
/// and the events are read again to write each structure into a store made
/// at its count.
///
/// # Errors
///
/// What [`cut_as`] refuses.
pub(crate) fn cut_with(bytes: &[u8], shapes: &ShapeSet, place: &Placement) -> Result<Cutting, ReadError> {
    let mut reader = Reader::new(bytes)?;
    let body = reader.body_start();
    let header = reader.header().clone();
    let sequence = |e: &EventAt| if header.format == 2 { e.track } else { 0 };
    let mut scratch = LexScratch::default();
    let (mut tokens, mut words, mut notes) = (0usize, 0usize, 0usize);
    let (mut bars, mut beats, mut chords) = (Counted::default(), Counted::default(), Counted::default());
    let (mut measuring, mut chording) = (Measuring::new(&header), Chording::default());
    while let Some(e) = reader.next_event()? {
        tokens += 1;
        if let Some((s, end)) = e.text
            && s < end
        {
            let (t, u) = word_counts(&bytes[s..end], shapes, place, &mut scratch)?;
            tokens += t;
            words += u;
        }
        notes += usize::from(e.strikes(bytes));
        chording.take(sequence(&e), &e, (0, 0), bytes, &mut chords);
        measuring.take(&e, (0, 0), bytes, &mut bars, &mut beats);
    }
    chording.finish(&mut chords);
    measuring.finish(&mut bars, &mut beats);
    let lengths = note_lengths(bytes, header.format, place)?;
    reader.at = body;
    let mut written: Stored<Token> = Stored::placed(tokens, place)?;
    let mut text: Stored<SuperToken> = Stored::placed(words, place)?;
    let mut note_units: UnitsWriter<NoteFold> = UnitsWriter::new(notes, place)?;
    let mut chord_units: UnitsWriter<ChordFold> = UnitsWriter::new(chords.0, place)?;
    let mut beat_units: UnitsWriter<BeatFold> = UnitsWriter::new(beats.0, place)?;
    let mut bar_units: UnitsWriter<BarFold> = UnitsWriter::new(bars.0, place)?;
    let (mut measuring, mut chording, mut note) = (Measuring::new(&header), Chording::default(), 0usize);
    while let Some(e) = reader.next_event()? {
        let head_end = match e.text {
            Some((s, _)) => s,
            None => e.end,
        };
        written.push(Token::new(TokenKind::Event(e.class), e.start, head_end));
        let mut last_end = head_end;
        if let Some((s, end)) = e.text
            && s < end
        {
            let before = written.len();
            words_written(&mut written, &mut text, &bytes[s..end], shapes, place, &mut scratch, |a, b| (a + s, b + s))?;
            if written.len() > before {
                last_end = written.get(written.len() - 1).expect("the text's last token is written").end();
            }
        }
        // The event's first byte and the end of its last token.
        let span = (e.start, last_end.max(head_end));
        if e.strikes(bytes) {
            let length = lengths.get(note).expect("every note struck has its length");
            note_units.push(
                SuperToken { start: span.0, end: span.1, depth: 0, role: Role::Note },
                NoteFold {
                    pitch: e.pitch(bytes).unwrap_or(0),
                    velocity: e.velocity(bytes).unwrap_or(0),
                    duration: length.ticks,
                    nanos: length.nanos,
                    channel: e.channel(bytes).unwrap_or(0),
                    track: e.track,
                    tick: e.tick,
                    time_ns: e.time_ns,
                },
            );
            note += 1;
        }
        chording.take(sequence(&e), &e, span, bytes, &mut chord_units);
        measuring.take(&e, span, bytes, &mut bar_units, &mut beat_units);
    }
    chording.finish(&mut chord_units);
    measuring.finish(&mut bar_units, &mut beat_units);
    let (note_units, note_folds) = note_units.finish()?;
    let (chord_units, chord_folds) = chord_units.finish()?;
    let (beat_units, beat_folds) = beat_units.finish()?;
    let (bar_units, bar_folds) = bar_units.finish()?;
    let layers = vec![
        Layer::new("beats", beat_units, supertoken::Folds::Events(Folds::Beats(beat_folds))),
        Layer::new("chords", chord_units, supertoken::Folds::Events(Folds::Chords(chord_folds))),
        Layer::new("notes", note_units, supertoken::Folds::Events(Folds::Notes(note_folds))),
        Layer::new("text", text.finish()?, supertoken::Folds::None),
    ];
    Ok(Cutting {
        tokens: crate::repeats::Grammar::flat(written.finish()?),
        supertokens: bar_units,
        folds: supertoken::Folds::Events(Folds::Bars(bar_folds)),
        layers,
        layout: Some(Layout::Events(EventsLayout::of(&header))),
        axes: None,
        notes: Vec::new(),
    })
}

/// What a listing says of a token's place in an event stream: the event's
/// track, tick and time, a token inside a text event taking its event's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub track: u32,
    pub tick: u64,
    pub time_ns: u64,
}

/// A token's place as a store keeps it: its event's track, tick and time,
/// and whether it is in an event. Its fields have fixed places in memory,
/// so a store of them can go to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlaceRecord {
    pub(crate) tick: u64,
    pub(crate) time_ns: u64,
    pub(crate) track: u32,
    pub(crate) placed: bool,
}

/// The place of each token of an event stream's reading, kept in a store of
/// one entry a token, in memory or in a spill file.
#[derive(Clone, Debug)]
pub struct Places {
    records: Store<PlaceRecord>,
}

impl Places {
    /// How many tokens the places are for.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether the places are for no token.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The place of the token at `index`, where it is in an event.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<Place> {
        let r = self.records.get(index)?;
        r.placed.then_some(Place { track: r.track, tick: r.tick, time_ns: r.time_ns })
    }
}

/// The place of each of `tokens` in the stream `bytes`, read one event at a
/// time.
///
/// # Errors
///
/// Bytes that are no event stream, or `TREX_SPILL` holding a value it does
/// not take, as [`ReadError::Invalid`]; a store the system would not make or
/// write, as [`ReadError::Refused`].
pub fn places(tokens: &[Token], bytes: &[u8]) -> Result<Places, ReadError> {
    places_with(tokens, bytes, &Placement::Measured)
}

/// [`places`], with `place` deciding where the store is kept.
///
/// # Errors
///
/// What [`places`] reports.
pub(crate) fn places_with(tokens: &[Token], bytes: &[u8], place: &Placement) -> Result<Places, ReadError> {
    let mut reader = Reader::new(bytes)?;
    let mut out: Stored<PlaceRecord> = Stored::placed(tokens.len(), place)?;
    let mut event = reader.next_event()?;
    for t in tokens {
        while let Some(e) = &event
            && e.end <= t.start()
        {
            event = reader.next_event()?;
        }
        out.push(match &event {
            Some(e) if t.start() >= e.start && t.end() <= e.end => PlaceRecord { tick: e.tick, time_ns: e.time_ns, track: e.track, placed: true },
            _ => PlaceRecord { tick: 0, time_ns: 0, track: 0, placed: false },
        });
    }
    Ok(Places { records: out.finish()? })
}

/// A field a listing shows beside an event token's value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shown {
    Int(i64),
    Text(String),
    /// Nanoseconds, shown as seconds.
    Seconds(u64),
}

impl Shown {
    /// The field as a listing line writes it.
    #[must_use]
    pub fn line(&self) -> String {
        match self {
            Shown::Int(i) => i.to_string(),
            Shown::Text(s) => s.clone(),
            Shown::Seconds(ns) => seconds_text(*ns),
        }
    }

    /// The field as a JSON value.
    #[must_use]
    pub fn json(&self) -> String {
        match self {
            Shown::Int(i) => i.to_string(),
            Shown::Text(s) => format!("\"{}\"", crate::report::json_escape(s)),
            Shown::Seconds(ns) => seconds_exact(*ns),
        }
    }
}

/// What a listing shows beside an event token's value: its track, the
/// fields of its class, its tick, its time, and the specification's time
/// where the stream carries one.
#[must_use]
pub fn token_pairs(event: &EventAt, bytes: &[u8]) -> Vec<(&'static str, Shown)> {
    let mut out: Vec<(&'static str, Shown)> = vec![("track", Shown::Int(i64::from(event.track)))];
    let int = |v: u8| Shown::Int(i64::from(v));
    match event.class {
        Class::NoteOn | Class::NoteOff => {
            out.push(("channel", int(event.channel(bytes).unwrap_or(0))));
            out.push(("pitch", int(event.pitch(bytes).unwrap_or(0))));
            out.push(("velocity", int(event.velocity(bytes).unwrap_or(0))));
        }
        Class::Aftertouch => {
            out.push(("channel", int(event.channel(bytes).unwrap_or(0))));
            out.push(("pitch", int(event.pitch(bytes).unwrap_or(0))));
        }
        Class::Controller => {
            out.push(("channel", int(event.channel(bytes).unwrap_or(0))));
            out.push(("controller", int(event.controller(bytes).unwrap_or(0))));
        }
        Class::Program | Class::Pressure | Class::Bend => out.push(("channel", int(event.channel(bytes).unwrap_or(0)))),
        Class::Tempo => {
            if let Some(us) = event.tempo_us(bytes) {
                out.push(("tempo", Shown::Int(i64::from(us))));
            }
        }
        Class::TimeSignature => {
            if let Some((n, d, clocks, thirty_seconds)) = event.time_signature(bytes) {
                out.push(("numerator", int(n)));
                out.push(("denominator", Shown::Int(i64::from(d))));
                out.push(("clocks", int(clocks)));
                out.push(("thirty_seconds", int(thirty_seconds)));
            }
        }
        Class::KeySignature => {
            if let Some((sharps, minor)) = event.key_signature(bytes) {
                out.push(("sharps", Shown::Int(i64::from(sharps))));
                out.push(("minor", Shown::Int(i64::from(minor))));
            }
        }
        Class::SmpteOffset => {
            if let Some([h, m, s, f, sub]) = event.smpte(bytes) {
                out.push(("hours", int(h & 0x1F)));
                out.push(("minutes", int(m)));
                out.push(("seconds", int(s)));
                out.push(("frames", int(f)));
                out.push(("subframes", int(sub)));
            }
        }
        Class::Meta => {
            if let Some(kind) = event.meta_type(bytes) {
                out.push(("type", int(kind)));
            }
        }
        _ => {}
    }
    let len = match event.class {
        c if c.has_text() => event.text.map(|(s, e)| e - s),
        Class::Sysex | Class::Sequencer | Class::Meta => event.payload(bytes).map(<[u8]>::len),
        Class::Invalid => Some(event.end - event.body),
        _ => None,
    };
    if let Some(len) = len {
        out.push(("len", Shown::Int(len as i64)));
    }
    out.push(("tick", Shown::Int(event.tick as i64)));
    out.push(("time", Shown::Seconds(event.time_ns)));
    if let Some(spec) = event.spec_ns {
        out.push(("spec_time", Shown::Seconds(spec)));
    }
    out
}

/// What a listing shows of a unit's fold, as name and value pairs.
#[must_use]
pub fn fold_pairs(fold: &Fold) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut push = |name: &str, value: String| out.push((name.to_string(), value));
    match fold {
        Fold::Bar(b) => {
            push("number", b.number.to_string());
            push("meter", format!("{}/{}", b.numerator, b.denominator));
            push("tempo", format!("{:.3}", bpm(b.tempo)));
            push("notes", b.notes.to_string());
            push("events", b.events.to_string());
            push("ticks", b.ticks.to_string());
            push("tick", b.tick.to_string());
            push("seconds", seconds_text(b.nanos));
            push("time", seconds_text(b.time_ns));
            if b.track > 0 {
                push("track", b.track.to_string());
            }
        }
        Fold::Beat(b) => {
            push("number", b.number.to_string());
            push("measure", b.bar.to_string());
            push("notes", b.notes.to_string());
            push("events", b.events.to_string());
            push("ticks", b.ticks.to_string());
            push("tick", b.tick.to_string());
            push("seconds", seconds_text(b.nanos));
            push("time", seconds_text(b.time_ns));
        }
        Fold::Chord(c) => {
            push("notes", c.notes.to_string());
            push("low", note_name(c.low));
            push("high", note_name(c.high));
            push("span", (i32::from(c.high) - i32::from(c.low)).to_string());
            push("tick", c.tick.to_string());
            push("time", seconds_text(c.time_ns));
            push("track", c.track.to_string());
        }
        Fold::Note(n) => {
            push("value", note_name(n.pitch));
            push("pitch", n.pitch.to_string());
            push("velocity", n.velocity.to_string());
            push("duration", n.duration.to_string());
            push("seconds", seconds_text(n.nanos));
            push("channel", n.channel.to_string());
            push("track", n.track.to_string());
            push("tick", n.tick.to_string());
            push("time", seconds_text(n.time_ns));
        }
    }
    out
}

/// Where an event token is in its stream: the stream's bytes and the token's
/// first byte, from which the event, a text event's text among them, is
/// read.
#[derive(Clone, Copy, Debug)]
pub struct EventPlace<'a> {
    pub bytes: &'a [u8],
    pub at: usize,
}

/// The order of magnitude the magnitude axis reads of an event token: a
/// note's octave, the decimal order of a control, pressure, aftertouch, bend
/// or program value, of a tempo's beats a minute; zero for the rest.
#[must_use]
pub fn magnitude(bytes: &[u8]) -> f32 {
    let Some(event) = event_at(bytes, 0) else { return 0.0 };
    match event.class {
        Class::NoteOn | Class::NoteOff => event.pitch(bytes).map_or(0.0, |p| f32::from(p / 12)),
        Class::Controller | Class::Aftertouch | Class::Pressure | Class::Bend | Class::Program => match event.value(bytes) {
            Some(v) if v != 0 => (v.unsigned_abs() as f64).log10() as f32,
            _ => 0.0,
        },
        Class::Tempo => event.tempo_us(bytes).map_or(0.0, |t| bpm(t).log10() as f32),
        _ => 0.0,
    }
}

/// The key the echo axis reads an event token by, where the token is one,
/// over a stream whose tokens are `tokens`: a note by its pitch and its
/// duration class under the identity rung, and by its interval from the note
/// before it in its track and its duration class under the shape rung, so a
/// motif echoes at any transposition; any other event by its own bytes; a
/// text event by its text. `None` where no token is an event.
///
/// # Panics
///
/// Event tokens over bytes that are no event stream, which no cut makes.
#[must_use]
pub fn echo_keys(tokens: &[Token], bytes: &[u8], group: crate::orbit::OrbitGroup) -> Option<Vec<Option<Vec<u8>>>> {
    if !tokens.iter().any(|t| matches!(t.kind, TokenKind::Event(_))) {
        return None;
    }
    let (header, events) = parse(bytes).expect("a reading cut as events holds an event stream");
    let lengths = note_ticks(&events, bytes, header.format);
    let beat = f64::from(header.division.beat_ticks());
    let by_interval = group == crate::orbit::OrbitGroup::Shape;
    let mut keys: std::collections::HashMap<usize, Vec<u8>> = std::collections::HashMap::new();
    let mut last_pitch: std::collections::HashMap<u32, u8> = std::collections::HashMap::new();
    let mut note = 0usize;
    for e in &events {
        let mut key: Vec<u8> = vec![e.class.code()];
        if e.strikes(bytes) {
            let pitch = e.pitch(bytes).unwrap_or(0);
            let duration = lengths[note];
            note += 1;
            let class = if duration == 0 { i32::MIN } else { ((duration as f64 / beat).log2() * 2.0).round() as i32 };
            if by_interval {
                let interval = match last_pitch.get(&e.track) {
                    Some(&p) => i32::from(pitch) - i32::from(p),
                    None => 0,
                };
                key.extend_from_slice(&interval.to_le_bytes());
            } else {
                key.push(pitch);
            }
            key.extend_from_slice(&class.to_le_bytes());
            last_pitch.insert(e.track, pitch);
        } else if let Some((s, end)) = e.text {
            key.extend_from_slice(&bytes[s..end]);
        } else {
            key.extend_from_slice(e.data(bytes));
        }
        keys.insert(e.start, key);
    }
    Some(
        tokens
            .iter()
            .map(|t| match t.kind {
                TokenKind::Event(_) => keys.get(&t.start()).cloned(),
                _ => None,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::supertoken::UnitFold;

    /// A stream of the events given as (track, tick, bytes), timed at the
    /// default tempo over a division of 480 ticks a beat, the tempo events
    /// among them applied.
    fn stream(format: u16, events: &[(u32, u64, &[u8])]) -> Vec<u8> {
        let division = Division::Beat(480);
        let mut tracks = Vec::new();
        for &(track, _, _) in events {
            while tracks.len() < track as usize {
                tracks.push(TrackInfo { name: String::new(), events: 0 });
            }
            tracks[track as usize - 1].events += 1;
        }
        let mut writer = Writer::new(&Header { format, division, track: 0, tracks, spec_differs: false, events: 0 });
        let mut tempo = TempoState::fresh();
        // Each delta is from the event before it in its sequence, as
        // midi::write_stream writes them: a format 2 file's tracks are
        // sequences of their own, and formats 0 and 1 hold one.
        let mut last: Option<(u32, u64)> = None;
        for &(track, tick, bytes) in events {
            let ns = tempo.at(tick, division);
            let sequence = if format == 2 { track } else { 1 };
            let delta = match last {
                Some((seq, before)) if seq == sequence => tick - before,
                _ => tick,
            };
            last = Some((sequence, tick));
            writer.event(&Record { track, tick, delta, time_ns: ns, spec_ns: None, invalid: false }, bytes);
            if Class::of_bytes(bytes) == Class::Tempo {
                let us = bytes[3..6].iter().fold(0u32, |v, &b| (v << 8) | u32::from(b));
                tempo = TempoState { tick, ns, tempo: us };
            }
        }
        writer.finish()
    }

    /// A note ends at the next note on or note off of its pitch and channel
    /// in its track and its run of a sequence, or else where the first run of
    /// its sequence ends. The cut made in the spill folder is the cut made in
    /// memory, and the echo axis reads the same lengths.
    #[test]
    fn notes_end_at_their_next_mark_and_the_cut_spills_the_same() {
        let text: Vec<u8> = [&[0xFF, 0x01, 11][..], b"hello world"].concat();
        let merged = stream(
            1,
            &[
                (1, 0, &[0xFF, 0x58, 0x04, 3, 2, 24, 8]),
                (1, 0, &text),
                (1, 0, &[0x90, 60, 100]),
                (1, 0, &[0x90, 64, 100]),
                (1, 480, &[0x80, 60, 0]),
                (1, 480, &[0x90, 60, 90]),
                (1, 960, &[0x90, 64, 80]),
                (1, 1440, &[0x80, 64, 0]),
                (1, 1920, &[0xFF, 0x2F, 0x00]),
            ],
        );
        let sequences = stream(2, &[(1, 0, &[0x90, 72, 100]), (1, 240, &[0xFF, 0x2F, 0x00]), (2, 0, &[0x90, 72, 100]), (2, 120, &[0x80, 72, 0]), (2, 960, &[0xFF, 0x2F, 0x00])]);
        let lengths = |bytes: &[u8]| -> Vec<u64> {
            let cutting = cut_as(bytes, &ShapeSet::new()).expect("cuts");
            (0..cutting.layers[2].units.len())
                .map(|k| match cutting.layers[2].folds.get(k, bytes) {
                    Some(UnitFold::Events(Fold::Note(note))) => note.duration,
                    other => panic!("{other:?} is no note's fold"),
                })
                .collect()
        };
        // 60 released at 480; 64 struck again at 960; 60 struck again and
        // never released, so held to the sequence's last event at 1920; 64
        // released at 1440.
        assert_eq!(lengths(&merged), [480, 960, 1440, 480]);
        assert_eq!(note_ticks(&parse(&merged).expect("a stream").1, &merged, 1), [480, 960, 1440, 480]);
        // Each track of a format 2 file is a sequence of its own.
        assert_eq!(lengths(&sequences), [240, 120]);
        let folder = std::env::temp_dir().join(format!("trex-events-cut-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        for bytes in [&merged, &sequences] {
            let spilled = cut_with(bytes, &ShapeSet::new(), &Placement::Spill(folder.clone())).expect("cuts spilled");
            let in_memory = cut_with(bytes, &ShapeSet::new(), &Placement::Measured).expect("cuts in memory");
            assert!(spilled.tokens.is_spilled() && spilled.supertokens.is_spilled(), "the tokens and the bars are spilled");
            assert_eq!(spilled.tokens.as_flat(), in_memory.tokens.as_flat());
            assert_eq!(spilled.supertokens, in_memory.supertokens);
            for (a, b) in spilled.layers.iter().zip(&in_memory.layers) {
                assert_eq!((&a.name, &a.units), (&b.name, &b.units));
            }
            let folds = |cut: &Cutting| -> Vec<String> {
                std::iter::once((&cut.folds, cut.supertokens.len()))
                    .chain(cut.layers.iter().map(|layer| (&layer.folds, layer.units.len())))
                    .flat_map(|(folds, len)| (0..len).map(move |k| format!("{:?}", folds.get(k, bytes))))
                    .collect()
            };
            assert_eq!(folds(&spilled), folds(&in_memory));
        }
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn variable_length_quantities_and_divisions_round_trip() {
        for v in [0u32, 1, 127, 128, 0x3FFF, 0x4000, 0x0FFF_FFFF] {
            let mut out = Vec::new();
            write_vlq(&mut out, v);
            assert_eq!(read_vlq(&out, 0), Some((v, out.len())), "{v}");
        }
        assert_eq!(read_vlq(&[0x81, 0x80, 0x80, 0x80, 0x00], 0), None);
        assert_eq!(Division::of(480), Division::Beat(480));
        assert_eq!(Division::of(0xE728), Division::Smpte { frames: 25, ticks: 40 });
        assert_eq!(Division::of(0xE728).raw(), 0xE728);
        assert_eq!(Division::Beat(480).nanos(480, 500_000), 500_000_000);
        assert_eq!(Division::Smpte { frames: 25, ticks: 40 }.nanos(1000, 0), 1_000_000_000);
        assert_eq!(Division::Smpte { frames: 29, ticks: 4 }.nanos(30 * 4, 0), 1_001_000_000);
        assert_eq!(note_name(60), "C4");
        assert_eq!(note_name(61), "C#4");
        assert_eq!(note_name(0), "C-1");
        assert_eq!(note_name(127), "G9");
        assert_eq!(key_name(0, false), "C major");
        assert_eq!(key_name(3, true), "F# minor");
        assert_eq!(key_name(-2, false), "Bb major");
        assert_eq!(seconds_text(1_500_000_000), "1.500s");
        assert_eq!(seconds_exact(1_500_000_000), "1.5");
        assert_eq!(seconds_exact(2_000_000_000), "2");
        assert_eq!(bpm_decimal(500_000).map(|d| d.to_text()), Some("120".to_string()));
    }

    #[test]
    fn a_stream_reads_back_what_was_written() {
        let bytes = stream(1, &[(1, 0, &[0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20]), (2, 0, &[0x90, 60, 100]), (2, 480, &[0x80, 60, 0]), (2, 480, &[0xFF, 0x2F, 0x00])]);
        let (header, events) = parse(&bytes).expect("reads");
        assert_eq!(header.format, 1);
        assert_eq!(header.division, Division::Beat(480));
        assert_eq!(header.tracks.len(), 2);
        assert_eq!(header.events, 4);
        assert_eq!(events.len(), 4);
        assert_eq!(events[0].class, Class::Tempo);
        assert_eq!(events[0].tempo_us(&bytes), Some(500_000));
        assert_eq!(events[1].class, Class::NoteOn);
        assert_eq!((events[1].track, events[1].tick, events[1].pitch(&bytes), events[1].velocity(&bytes), events[1].channel(&bytes)), (2, 0, Some(60), Some(100), Some(0)));
        assert_eq!(events[2].time_ns, 500_000_000);
        assert_eq!(events[2].delta, 480);
        assert_eq!(events[3].class, Class::EndOfTrack);
        assert!(matches!(events[1].value_of(&bytes), Some(TypedValue::Text(ref name)) if name == "C4"));
        assert!(Reader::new(b"trexrows").is_err());
    }

    #[test]
    fn the_cut_makes_tokens_and_units_at_every_scale() {
        let shapes = ShapeSet::new();
        // Two bars of 4/4: a chord of three on the first beat, a melody of
        // quarter notes, a lyric, and a tempo change in the second bar.
        let bytes = stream(
            1,
            &[
                (1, 0, &[0xFF, 0x58, 0x04, 0x04, 0x02, 0x18, 0x08]),
                (1, 0, &[0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20]),
                (1, 0, &[0xFF, 0x05, 0x0B, b'G', b'l', b'o', b'r', b'i', b'a', b' ', b'd', b'e', b'o', b'!']),
                (2, 0, &[0x90, 60, 100]),
                (2, 0, &[0x90, 64, 100]),
                (2, 0, &[0x90, 67, 100]),
                (2, 480, &[0x80, 60, 0]),
                (2, 480, &[0x80, 64, 0]),
                (2, 480, &[0x80, 67, 0]),
                (2, 480, &[0x90, 62, 90]),
                (2, 960, &[0x90, 62, 0]),
                (1, 1920, &[0xFF, 0x51, 0x03, 0x05, 0xB8, 0xD8]),
                (2, 1920, &[0x90, 65, 80]),
                (2, 2400, &[0x80, 65, 0]),
                (2, 3840, &[0xFF, 0x2F, 0x00]),
            ],
        );
        let cutting = cut_as(&bytes, &shapes).expect("cuts");
        let significant: Vec<&Token> = cutting.flat_tokens().iter().filter(|t| t.is_significant()).collect();
        let kinds: Vec<TokenKind> = significant.iter().map(|t| t.kind).collect();
        assert_eq!(kinds[0], TokenKind::Event(Class::TimeSignature));
        assert_eq!(kinds[2], TokenKind::Event(Class::Lyric));
        // The lyric's words follow its head as the standard cut's tokens.
        assert_eq!(kinds[3], TokenKind::Word);
        assert_eq!(&bytes[significant[3].span()], b"Gloria");
        assert_eq!(kinds[4], TokenKind::Word);
        assert_eq!(kinds[5], TokenKind::Punct);
        assert_eq!(kinds[6], TokenKind::Event(Class::NoteOn));
        // Three measures partition the events: the second holds the tempo
        // change, the third the end of the track alone.
        let roles: Vec<Role> = cutting.supertokens.iter().map(|u| u.role).collect();
        assert_eq!(roles, [Role::Measure, Role::Measure, Role::Measure]);
        let Some(UnitFold::Events(Fold::Bar(third))) = cutting.folds.get(2, &bytes) else { panic!("a bar fold") };
        assert_eq!((third.number, third.notes, third.events, third.tick), (3, 0, 1, 3840));
        let Some(UnitFold::Events(Fold::Bar(first))) = cutting.folds.get(0, &bytes) else { panic!("a bar fold") };
        assert_eq!((first.number, first.numerator, first.denominator, first.notes, first.events, first.ticks, first.tempo), (1, 4, 4, 4, 11, 1920, 500_000));
        assert_eq!(first.nanos, 2_000_000_000);
        let Some(UnitFold::Events(Fold::Bar(second))) = cutting.folds.get(1, &bytes) else { panic!("a bar fold") };
        assert_eq!((second.number, second.notes, second.tempo), (2, 1, 375_000));
        assert_eq!(second.time_ns, 2_000_000_000);
        let names: Vec<&str> = cutting.layers.iter().map(|l| l.name.as_ref()).collect();
        assert_eq!(names, ["beats", "chords", "notes", "text"]);
        let beats = &cutting.layers[0];
        let Some(UnitFold::Events(Fold::Beat(beat))) = beats.folds.get(0, &bytes) else { panic!("a beat fold") };
        assert_eq!((beat.number, beat.bar, beat.notes, beat.ticks), (1, 1, 3, 480));
        let Some(UnitFold::Events(Fold::Beat(beat2))) = beats.folds.get(1, &bytes) else { panic!("a beat fold") };
        assert_eq!((beat2.number, beat2.bar, beat2.notes), (2, 1, 1));
        let chords = &cutting.layers[1];
        assert_eq!(chords.units.len(), 1);
        let Some(UnitFold::Events(Fold::Chord(chord))) = chords.folds.get(0, &bytes) else { panic!("a chord fold") };
        assert_eq!((chord.notes, chord.low, chord.high, chord.track), (3, 60, 67, 2));
        let notes = &cutting.layers[2];
        assert_eq!(notes.units.len(), 5);
        let Some(UnitFold::Events(Fold::Note(note))) = notes.folds.get(0, &bytes) else { panic!("a note fold") };
        assert_eq!((note.pitch, note.velocity, note.duration, note.nanos, note.channel, note.track), (60, 100, 480, 500_000_000, 0, 2));
        let Some(UnitFold::Events(Fold::Note(last))) = notes.folds.get(4, &bytes) else { panic!("a note fold") };
        // The note in the second bar plays 480 ticks at 160 beats a minute.
        assert_eq!((last.pitch, last.duration, last.nanos), (65, 480, 375_000_000));
        let text = &cutting.layers[3];
        assert!(!text.units.is_empty());
        assert_eq!(cutting.layout, Some(Layout::Events(EventsLayout { format: 1, division: Division::Beat(480), track: 0, spec_differs: false })));
        // The places: a word inside the lyric takes the lyric's track and
        // tick.
        let places = places(cutting.flat_tokens(), &bytes).expect("a stream");
        let word = cutting.flat_tokens().iter().position(|t| t.kind == TokenKind::Word).expect("a word");
        assert_eq!(places.get(word), Some(Place { track: 1, tick: 0, time_ns: 0 }));
        // The places in the spill folder are those in memory.
        let folder = std::env::temp_dir().join(format!("trex-events-places-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let spilled = places_with(cutting.flat_tokens(), &bytes, &Placement::Spill(folder.clone())).expect("places spilled");
        assert!(std::fs::read_dir(&folder).expect("the folder reads").next().is_some(), "the places are spilled");
        assert_eq!(spilled.len(), places.len());
        assert!((0..places.len()).all(|i| spilled.get(i) == places.get(i)));
        drop(spilled);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
        let (_, events) = parse(&bytes).expect("reads");
        let pairs = token_pairs(&events[3], &bytes);
        let line: Vec<String> = pairs.iter().map(|(n, v)| format!("{n}={}", v.line())).collect();
        assert_eq!(line, ["track=2", "channel=0", "pitch=60", "velocity=100", "tick=0", "time=0.000s"]);
        let shown: Vec<String> = fold_pairs(&Fold::Note(note)).iter().map(|(n, v)| format!("{n}={v}")).collect();
        assert_eq!(shown[0], "value=C4");
        assert_eq!(magnitude(&bytes[events[3].start..events[3].end]), 5.0);
        // Echo keys: pitches apart key apart under the identity rung; a word
        // inside the lyric keys as its own text.
        let keys = echo_keys(cutting.flat_tokens(), &bytes, crate::orbit::OrbitGroup::Identity).expect("event tokens");
        let on = |pitch: u8| {
            cutting
                .flat_tokens()
                .iter()
                .position(|t| t.kind == TokenKind::Event(Class::NoteOn) && event_at(&bytes, t.start()).and_then(|e| e.pitch(&bytes)) == Some(pitch))
                .expect("a note on")
        };
        assert_ne!(keys[on(60)], keys[on(62)]);
        assert_eq!(keys[on(60)].as_ref().map(|k| k[0]), Some(Class::NoteOn.code()));
        assert!(keys[word].is_none());
        // The recurrence field of the stream is the same read in partitions.
        for orbit in [crate::orbit::OrbitGroup::Identity, crate::orbit::OrbitGroup::Shape] {
            let cfg = crate::echo::EchoConfig { orbit, ..Default::default() };
            let serial = crate::echo::analyze_with(cutting.flat_tokens(), &bytes, &cfg);
            let across = crate::echo::analyze_in_partitions(cutting.flat_tokens(), &bytes, &cfg, 2, 4);
            assert_eq!(across.frames, serial.frames, "{orbit:?}");
            assert_eq!((across.keyed, across.distinct, across.novel, across.echoed), (serial.keyed, serial.distinct, serial.novel, serial.echoed));
        }
    }

    /// The spans a pattern matches over `bytes` read through the events
    /// lens, as `(start, end)` pairs.
    fn spans(bytes: &[u8], pattern: &str) -> Vec<(usize, usize)> {
        let reading = crate::lens::read(bytes, &crate::lens::parse("events").expect("a lens")).expect("reads");
        let parsed = crate::parse(pattern).expect(pattern);
        crate::engine::scan_reading(&parsed, &reading).expect(pattern).into_iter().map(|s| (s.start as usize, s.end as usize)).collect()
    }

    #[test]
    fn patterns_read_events_and_units_over_an_events_reading() {
        let bytes = stream(
            1,
            &[
                (1, 0, &[0xFF, 0x58, 0x04, 0x03, 0x02, 0x18, 0x08]),
                (1, 0, &[0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20]),
                (1, 0, &[0xFF, 0x59, 0x02, 0x03, 0x01]),
                (1, 0, &[0xFF, 0x05, 0x06, b'G', b'l', b'o', b'r', b'i', b'a']),
                (2, 0, &[0xB0, 7, 100]),
                (2, 0, &[0x90, 60, 100]),
                (2, 0, &[0x90, 64, 90]),
                (2, 480, &[0x80, 60, 0]),
                (2, 480, &[0x80, 64, 0]),
                (2, 480, &[0x90, 67, 80]),
                (2, 1440, &[0x80, 67, 0]),
                (2, 1440, &[0xE0, 0x00, 0x60]),
                (2, 1440, &[0xFF, 0x2F, 0x00]),
            ],
        );
        let cutting = cut_as(&bytes, &ShapeSet::new()).expect("cuts");
        let bars: Vec<(usize, usize)> = cutting.supertokens.iter().map(|u| (u.start, u.end)).collect();
        let chords: Vec<(usize, usize)> = cutting.layers[1].units.iter().map(|u| (u.start, u.end)).collect();
        let notes: Vec<(usize, usize)> = cutting.layers[2].units.iter().map(|u| (u.start, u.end)).collect();
        // An event by its class, its value, its fields and its place.
        assert_eq!(spans(&bytes, "\\{note_on}{note=C4}").len(), 1);
        assert_eq!(spans(&bytes, "\\{note_on}{=E4}").len(), 1);
        assert_eq!(spans(&bytes, "\\{note_on}{pitch>=64,velocity<100}").len(), 2, "E4 and G4");
        assert_eq!(spans(&bytes, "\\{note_off}{track=2,channel=0}").len(), 3);
        assert_eq!(spans(&bytes, "\\{controller}{controller=7,value=100}").len(), 1);
        assert_eq!(spans(&bytes, "\\{bend}{=4096}").len(), 1);
        assert_eq!(spans(&bytes, "\\{tempo}{=120}").len(), 1);
        assert_eq!(spans(&bytes, "\\{tempo}{bpm>=120,tempo=500000}").len(), 1);
        assert_eq!(spans(&bytes, "\\{time_signature}{=3/4}").len(), 1);
        assert_eq!(spans(&bytes, "\\{time_signature}{numerator=3,denominator=4}").len(), 1);
        assert_eq!(spans(&bytes, "\\{key_signature}{=F# minor}").len(), 1);
        assert_eq!(spans(&bytes, "\\{key_signature}{sharps=3,minor=1}").len(), 1);
        assert_eq!(spans(&bytes, "\\{lyric}{=Gloria}").len(), 1);
        assert_eq!(spans(&bytes, "\\{lyric}{:Glo*}").len(), 1);
        assert_eq!(spans(&bytes, "\"Gloria\"").len(), 1, "the lyric's word is a word token");
        assert_eq!(spans(&bytes, "\\{event}{tick=1440}").len(), 3);
        assert_eq!(spans(&bytes, "\\{event}{time>=1s}").len(), 3, "the events at a second and a half");
        assert_eq!(spans(&bytes, "\\{event}{time<1s,track=2}").len(), 6);
        assert_eq!(spans(&bytes, "\\{end_of_track}").len(), 1);
        // A unit atom takes the whole unit: the measure, the chord, the note,
        // with a body on its fold; a time in seconds or milliseconds.
        assert_eq!(spans(&bytes, "\\{measure}{number=1,numerator=3,notes=3}"), [bars[0]]);
        assert_eq!(spans(&bytes, "\\{measure}{bpm=120}").len(), 2);
        assert_eq!(spans(&bytes, "\\{chord}{notes=2,span=4}"), [chords[0]]);
        assert_eq!(spans(&bytes, "\\{chord}{low=60,high=64}"), [chords[0]]);
        assert_eq!(spans(&bytes, "\\{note}{pitch=67,duration=960}"), [notes[2]]);
        assert_eq!(spans(&bytes, "\\{note}{note=G4,seconds=1s}"), [notes[2]]);
        assert_eq!(spans(&bytes, "\\{note}{seconds<600ms}").len(), 2);
        assert_eq!(spans(&bytes, "\\{note}{velocity>=90} \\{note}").len(), 1, "C4 then E4 as two steps");
        assert_eq!(spans(&bytes, "\\{beat}{number=1,notes=2}").len(), 1);
        // The anchor form reads the same folds.
        assert_eq!(spans(&bytes, "@super:note{seconds>=1s} \\{note_on}").len(), 1);
        assert_eq!(spans(&bytes, "@super:measure{bpm=120,notes=3} \\{time_signature}").len(), 1);
        assert_eq!(spans(&bytes, "@super:beat{measure=1,number=2} \\{note_on}").len(), 1);
        assert_eq!(spans(&bytes, "@super:chord{span=4} \\{note_on}").len(), 2, "the anchor holds at both notes of the chord");
        // Over text, an event atom is refused naming the reading.
        let text = crate::lens::read(b"Gloria", &crate::lens::parse("standard").expect("a lens")).expect("reads");
        let refused = crate::engine::scan_reading(&crate::parse("\\{note_on}{note=C4}").expect("parses"), &text).expect_err("no layout");
        assert!(refused.contains("event stream"), "{refused}");
        let refused = crate::engine::scan_reading(&crate::parse("\\{note}").expect("parses"), &text).expect_err("no layout");
        assert!(refused.contains("event stream"), "{refused}");
        // A field a class does not have is refused at parse.
        assert!(crate::parse("\\{note_on}{bpm>1}").is_err());
        assert!(crate::parse("\\{tempo}{pitch=60}").is_err());
        assert!(crate::parse("\\{measure}{rowid=1}").is_err());
        // `bar` is the library's unit of pressure, so a measure is spelled
        // `measure`.
        assert!(matches!(crate::parse("\\{bar}").expect("the pressure unit"), crate::ast::Pattern::Atom(crate::ast::Atom::Kind(TokenKind::Custom(_)))));
    }

    #[test]
    fn a_format_two_file_restarts_its_bars_in_each_sequence() {
        let shapes = ShapeSet::new();
        let bytes = stream(2, &[(1, 0, &[0x90, 60, 100]), (1, 480, &[0x80, 60, 0]), (1, 480, &[0xFF, 0x2F, 0x00]), (2, 0, &[0x90, 72, 100]), (2, 480, &[0x80, 72, 0]), (2, 480, &[0xFF, 0x2F, 0x00])]);
        let cutting = cut_as(&bytes, &shapes).expect("cuts");
        let bars: Vec<(u32, u32)> = cutting
            .folds
            .iter(&bytes)
            .map(|f| match f {
                UnitFold::Events(Fold::Bar(b)) => (b.number, b.track),
                _ => panic!("a bar fold"),
            })
            .collect();
        assert_eq!(bars, [(1, 1), (1, 2)]);
        // No chord: the two notes at tick 0 are in different sequences.
        assert!(cutting.layers[1].units.is_empty());
    }

    /// A count the bytes left cannot hold is refused as cut short before a
    /// store is made for it: the tracks, stated as 2^64 - 1 in a stream of a
    /// few bytes. An event count the bytes cannot hold reads the events there
    /// are.
    #[test]
    fn a_count_the_bytes_left_cannot_hold_is_cut_short_before_its_store() {
        // A format 1 stream over 480 ticks a beat holding every track.
        let mut tracks = MAGIC.to_vec();
        for v in [VERSION, 1, 480, 0, u64::MAX] {
            write_varint(&mut tracks, v);
        }
        match Reader::new(&tracks) {
            Ok(reader) => panic!("a stream of {} bytes read {} tracks", tracks.len(), reader.header().tracks.len()),
            Err(why) => assert_eq!(why, format!("the event stream ends inside the tracks at byte {}", tracks.len())),
        }
        let mut writer = Writer::new(&Header { format: 0, division: Division::Beat(480), track: 0, tracks: Vec::new(), spec_differs: false, events: 0 });
        writer.event(&Record { track: 1, tick: 0, delta: 0, time_ns: 0, spec_ns: None, invalid: false }, &[0x90, 60, 100]);
        writer.events = u64::MAX;
        let stated = writer.finish();
        match parse(&stated) {
            Ok((header, events)) => assert_eq!((header.events, events.len(), events[0].class), (u64::MAX, 1, Class::NoteOn)),
            Err(why) => panic!("a stream of one event stating 2^64 - 1: {why}"),
        }
    }
}
