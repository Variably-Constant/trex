//! A Standard MIDI File read as its events: the header chunk, each track
//! chunk walked by its delta times with running status expanded, and the
//! events laid out as TREX's event stream ([`crate::events`]), the tracks of a
//! format 1 file merged by tick so the events that sound together are
//! adjacent, each event carrying its track, its tick, its delta and its time
//! under the tempo map; the tracks are members too, each a stream of its own
//! events timed by the whole file's tempo map. A format 2 file's tracks are
//! independent sequences, read one after another, each from tick 0 with its
//! own tempo map.
//!
//! Time is read twice where the two readings differ. Every tempo event
//! applies from its tick whatever track holds it, which is how players read a
//! file; the specification keeps the tempo map in the first track of a format
//! 1 file, and where a tempo event is elsewhere each event also carries the
//! time that reading gives. Running status continues across a meta event and a
//! system exclusive message, as players read it and as files written by
//! sequencers rely on, though the specification says those cancel it.
//!
//! A RIFF file of form `RMID` wraps a MIDI file in its `data` chunk; the rmi
//! lens unwraps it.

use crate::archive::{Member, Opened};
use crate::detect::Field;
use crate::events::{self, Class, Division, Header, Record, TrackInfo, Writer, read_vlq};

/// Whether `b` opens a MIDI file: the header chunk's id and its length of six.
#[must_use]
pub fn is_midi(b: &[u8]) -> bool {
    b.starts_with(b"MThd") && u32_be(b, 4) == Some(6)
}

/// Whether `b` opens a RIFF file of form `RMID`.
#[must_use]
pub fn is_rmi(b: &[u8]) -> bool {
    b.starts_with(b"RIFF") && b.get(8..12) == Some(&b"RMID"[..])
}

fn u16_be(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(*b.get(at..)?.first_chunk::<2>()?))
}

fn u32_be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

/// The header chunk: the format, how many tracks the file says it holds, and
/// the division of time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileHeader {
    pub format: u16,
    pub tracks: u16,
    pub division: Division,
    /// Where the chunk after the header begins.
    pub end: usize,
}

/// The header chunk of `b`.
///
/// # Errors
///
/// Bytes that are no MIDI file: another id, or a header cut short.
pub fn file_header(b: &[u8]) -> Result<FileHeader, String> {
    if !b.starts_with(b"MThd") {
        return Err("the bytes are no MIDI file: they do not open with MThd".to_string());
    }
    let len = u32_be(b, 4).ok_or("the header chunk is cut short")? as usize;
    if len < 6 {
        return Err(format!("the header chunk says {len} bytes, and the format, the tracks and the division take six"));
    }
    let (Some(format), Some(tracks), Some(division)) = (u16_be(b, 8), u16_be(b, 10), u16_be(b, 12)) else {
        return Err("the header chunk is cut short".to_string());
    };
    Ok(FileHeader { format, tracks, division: Division::of(division), end: (8 + len).min(b.len()) })
}

/// One event as a track chunk holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackEvent {
    /// Ticks from the track's start.
    pub tick: u64,
    /// Ticks since the event before it in the track.
    pub delta: u32,
    /// The event's bytes, the status byte written where the file ran it on.
    pub bytes: Vec<u8>,
    /// Where the event is in the file, from its delta time to its last byte.
    pub source: (usize, usize),
    /// Whether the bytes decode as no event.
    pub invalid: bool,
}

/// One track chunk decoded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Track {
    /// The track's name, from its first track name event; empty for none.
    pub name: String,
    pub events: Vec<TrackEvent>,
    /// What the chunk holds that a file is not meant to: an event it ends
    /// inside, a data byte with no status, a system message.
    pub faults: Vec<String>,
}

/// A file decoded: its header, its tracks, what was found wrong with it, and
/// how far its chunks run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub header: FileHeader,
    pub tracks: Vec<Track>,
    pub faults: Vec<String>,
    pub read: usize,
}

/// The data bytes a channel message of `status` carries.
fn channel_data_len(status: u8) -> usize {
    if matches!(status & 0xF0, 0xC0 | 0xD0) { 1 } else { 2 }
}

/// The data bytes a system common message carries; a real-time message
/// carries none.
fn system_data_len(status: u8) -> usize {
    match status {
        0xF1 | 0xF3 => 1,
        0xF2 => 2,
        _ => 0,
    }
}

/// One track chunk's events, from `start` to `end` in `b`.
fn decode_track(b: &[u8], start: usize, end: usize, number: usize) -> Track {
    let mut track = Track::default();
    let mut p = start;
    let mut tick: u64 = 0;
    let mut running: Option<u8> = None;
    let mut system_messages = 0usize;
    let invalid = |track: &mut Track, tick: u64, delta: u32, from: usize, to: usize| {
        track.events.push(TrackEvent { tick, delta, bytes: b[from..to].to_vec(), source: (from, to), invalid: true });
    };
    while p < end {
        let at = p;
        let Some((delta, n)) = read_vlq(&b[..end], p) else {
            track.faults.push(format!("track {number}: a delta time cut short at byte {p}"));
            invalid(&mut track, tick, 0, at, end);
            break;
        };
        p += n;
        tick += u64::from(delta);
        let Some(&first) = b.get(p).filter(|_| p < end) else {
            track.faults.push(format!("track {number}: ends after a delta time at byte {p}"));
            invalid(&mut track, tick, delta, at, end);
            break;
        };
        let (status, data_at) = if first & 0x80 != 0 {
            (first, p + 1)
        } else {
            match running {
                Some(s) => (s, p),
                None => {
                    track.faults.push(format!("track {number}: a data byte {first:#04x} at byte {p} with no status before it"));
                    invalid(&mut track, tick, delta, at, p + 1);
                    p += 1;
                    continue;
                }
            }
        };
        // The event's bytes as written, a status the file ran on restored,
        // and where its data ends; a length the chunk cannot hold is cut at
        // the chunk's end and the event is invalid.
        let mut bytes: Vec<u8> = vec![status];
        let mut cut_at: Option<usize> = None;
        let data_end = match status {
            0x80..=0xEF => {
                running = Some(status);
                data_at + channel_data_len(status)
            }
            0xF0 | 0xF7 => match read_vlq(&b[..end], data_at) {
                Some((len, n)) => data_at + n + len as usize,
                None => {
                    cut_at = Some(end);
                    end
                }
            },
            0xFF => {
                match read_vlq(&b[..end], data_at + 1) {
                    Some((len, n)) if data_at < end => data_at + 1 + n + len as usize,
                    _ => {
                        cut_at = Some(end);
                        end
                    }
                }
            }
            _ => {
                system_messages += 1;
                data_at + system_data_len(status)
            }
        };
        let (data_end, is_invalid) = if data_end > end || cut_at.is_some() {
            track.faults.push(format!("track {number}: ends inside an event at byte {p}"));
            (end, true)
        } else {
            (data_end, false)
        };
        bytes.extend_from_slice(&b[data_at..data_end]);
        if status == 0xFF
            && !is_invalid
            && track.name.is_empty()
            && bytes.get(1) == Some(&0x03)
            && let Some((len, n)) = read_vlq(&bytes, 2)
        {
            track.name = String::from_utf8_lossy(bytes.get(2 + n..2 + n + len as usize).unwrap_or(&[])).into_owned();
        }
        track.events.push(TrackEvent { tick, delta, bytes, source: (at, data_end), invalid: is_invalid });
        p = data_end;
    }
    if system_messages > 0 {
        track.faults.push(format!("track {number}: holds {system_messages} system message(s), which a file is not meant to"));
    }
    if !track.events.last().is_some_and(|e| !e.invalid && Class::of_bytes(&e.bytes) == Class::EndOfTrack) {
        track.faults.push(format!("track {number}: does not end with an end of track event"));
    }
    track
}

/// The file `b` decoded: its header, each track chunk's events, and what was
/// found wrong with it. A chunk of another id is passed over, as the format
/// says; a chunk the file ends inside is read as far as it goes.
///
/// # Errors
///
/// What [`file_header`] refuses.
pub fn parse(b: &[u8]) -> Result<File, String> {
    let header = file_header(b)?;
    let mut faults = Vec::new();
    let mut tracks = Vec::new();
    let mut p = header.end;
    while p + 8 <= b.len() {
        let Some(len) = u32_be(b, p + 4) else { break };
        let start = p + 8;
        let said_end = start.saturating_add(len as usize);
        let end = said_end.min(b.len());
        let id = &b[p..p + 4];
        if said_end > b.len() {
            faults.push(format!("the chunk at byte {p} says {len} bytes and the file ends after {}", b.len() - start));
        }
        if id == b"MTrk" {
            tracks.push(decode_track(b, start, end, tracks.len() + 1));
        } else {
            faults.push(format!("a chunk of id {:?} and {len} bytes at byte {p} is passed over", String::from_utf8_lossy(id)));
        }
        p = end;
    }
    if p < b.len() {
        faults.push(format!("{} trailing bytes after the last chunk", b.len() - p));
    }
    if usize::from(header.tracks) != tracks.len() {
        faults.push(format!("the header counts {} tracks and the file holds {}", header.tracks, tracks.len()));
    }
    for track in &tracks {
        faults.extend(track.faults.iter().cloned());
    }
    Ok(File { header, tracks, faults, read: p.min(b.len()) })
}

/// One event placed in the merged stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed<'a> {
    /// The sequence the event is in: 0 for a format 0 or 1 file, the track
    /// for a format 2 file.
    pub sequence: u32,
    /// The track, from 1.
    pub track: u32,
    pub tick: u64,
    /// Nanoseconds from the sequence's start under every tempo event.
    pub time_ns: u64,
    /// Nanoseconds under the first track's tempo events alone.
    pub spec_ns: u64,
    pub event: &'a TrackEvent,
}

/// What the merge found of the file's tempo events.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tempos {
    /// The tracks holding tempo events, from 1, each once.
    pub tracks: Vec<u32>,
    /// Whether a tempo event is outside the first track of a format 1 file,
    /// so the two readings of time differ.
    pub spec_differs: bool,
    /// The first tempo, in microseconds a beat.
    pub first: u32,
}

/// The file's events merged: a format 1 file's tracks by tick, the tracks in
/// order at one tick; a format 2 file's tracks one after another. Each event
/// is timed by every tempo event in merged order, and by the first track's
/// alone.
#[must_use]
pub fn merged(file: &File) -> (Vec<Placed<'_>>, Tempos) {
    let mut placed: Vec<Placed<'_>> = Vec::new();
    for (k, track) in file.tracks.iter().enumerate() {
        let number = k as u32 + 1;
        let sequence = if file.header.format == 2 { number } else { 0 };
        for event in &track.events {
            placed.push(Placed { sequence, track: number, tick: event.tick, time_ns: 0, spec_ns: 0, event });
        }
    }
    placed.sort_by_key(|p| (p.sequence, p.tick));
    let division = file.header.division;
    let mut tempos = Tempos { first: events::DEFAULT_TEMPO, ..Tempos::default() };
    let mut first_set = false;
    let mut open: Option<u32> = None;
    let (mut tempo, mut spec_tempo) = (events::DEFAULT_TEMPO, events::DEFAULT_TEMPO);
    let (mut last_tick, mut ns, mut spec_ns) = (0u64, 0u64, 0u64);
    for p in &mut placed {
        if open != Some(p.sequence) {
            open = Some(p.sequence);
            (tempo, spec_tempo) = (events::DEFAULT_TEMPO, events::DEFAULT_TEMPO);
            (last_tick, ns, spec_ns) = (0, 0, 0);
        }
        let step = p.tick.saturating_sub(last_tick);
        ns = ns.saturating_add(division.nanos(step, tempo));
        spec_ns = spec_ns.saturating_add(division.nanos(step, spec_tempo));
        last_tick = p.tick;
        p.time_ns = ns;
        p.spec_ns = spec_ns;
        if !p.event.invalid && Class::of_bytes(&p.event.bytes) == Class::Tempo {
            let us = p.event.bytes.get(3..6).map_or(events::DEFAULT_TEMPO, |d| d.iter().fold(0u32, |v, &b| (v << 8) | u32::from(b))).max(1);
            tempo = us;
            if !first_set {
                tempos.first = us;
                first_set = true;
            }
            if !tempos.tracks.contains(&p.track) {
                tempos.tracks.push(p.track);
            }
            if file.header.format == 1 && p.track != 1 {
                tempos.spec_differs = true;
            } else {
                spec_tempo = us;
            }
        }
    }
    (placed, tempos)
}

/// A stretch of a stream made from a stretch of the file, for the map an
/// unwrap lens keeps from the bytes it made to the bytes it read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stretch {
    pub made: usize,
    pub read: usize,
    pub made_len: usize,
    pub read_len: usize,
}

/// A file laid out as its event stream, with where each stretch of the stream
/// came from and what the file says of itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Streamed {
    pub bytes: Vec<u8>,
    pub stretches: Vec<Stretch>,
    /// How far the file's chunks run.
    pub read: usize,
    pub fields: Vec<Field>,
    pub faults: Vec<String>,
}

/// The header of a stream over `file`, holding `track` alone or 0 for the
/// whole, with each track's name and event count.
fn stream_header(file: &File, track: u32, spec_differs: bool) -> Header {
    Header {
        format: file.header.format,
        division: file.header.division,
        track,
        tracks: file.tracks.iter().map(|t| TrackInfo { name: t.name.clone(), events: t.events.len() as u64 }).collect(),
        spec_differs,
        events: 0,
    }
}

/// Where one event's record landed in a stream, and where the event was in
/// the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Landed {
    made: (usize, usize),
    read: (usize, usize),
}

/// Writes the events of `placed` that `keep` admits as one stream, the delta
/// of each from the one before it in the stream; with where the body begins
/// and where each event's record landed.
fn write_stream(header: &Header, placed: &[Placed<'_>], spec_differs: bool, keep: impl Fn(&Placed<'_>) -> bool) -> (Vec<u8>, usize, Vec<Landed>) {
    let mut writer = Writer::new(header);
    let body = writer.at();
    let mut records = Vec::new();
    let mut last: Option<(u32, u64)> = None;
    for p in placed.iter().filter(|p| keep(p)) {
        let delta = match last {
            Some((seq, tick)) if seq == p.sequence => p.tick.saturating_sub(tick),
            _ => p.tick,
        };
        last = Some((p.sequence, p.tick));
        let record = Record { track: p.track, tick: p.tick, delta, time_ns: p.time_ns, spec_ns: spec_differs.then_some(p.spec_ns), invalid: p.event.invalid };
        let made = writer.event(&record, &p.event.bytes);
        records.push(Landed { made, read: p.event.source });
    }
    (writer.finish(), body, records)
}

/// What the file says of itself, for the reading's fields: its format, its
/// tracks, its division, its events, its notes, how long it plays, its first
/// tempo, and the tracks holding tempo events where the two readings of time
/// differ.
fn file_fields(file: &File, placed: &[Placed<'_>], tempos: &Tempos) -> Vec<Field> {
    let mut out = vec![Field::int("format", u64::from(file.header.format)), Field::int("tracks", file.tracks.len() as u64)];
    match file.header.division {
        Division::Beat(n) => out.push(Field::int("ticks_per_beat", u64::from(n))),
        Division::Smpte { frames, ticks } => {
            out.push(Field::int("frames_per_second", u64::from(frames)));
            out.push(Field::int("ticks_per_frame", u64::from(ticks)));
        }
    }
    out.push(Field::int("events", placed.len() as u64));
    let notes = placed.iter().filter(|p| !p.event.invalid && Class::of_bytes(&p.event.bytes) == Class::NoteOn && p.event.bytes.get(2).is_some_and(|&v| v > 0)).count();
    out.push(Field::int("notes", notes as u64));
    let duration = placed.iter().map(|p| p.time_ns).max().unwrap_or(0);
    out.push(Field::num("duration", duration as f64 / 1e9, 3));
    out.push(Field::num("tempo", events::bpm(tempos.first), 3));
    if tempos.spec_differs {
        out.push(Field::text("tempo_tracks", tempos.tracks.iter().map(u32::to_string).collect::<Vec<_>>().join(",")));
    }
    out
}

/// The file `b` as its event stream, the tracks merged, for the midi lens.
///
/// # Errors
///
/// What [`parse`] refuses.
pub fn streamed(b: &[u8]) -> Result<Streamed, String> {
    let file = parse(b)?;
    let (placed, tempos) = merged(&file);
    let header = stream_header(&file, 0, tempos.spec_differs);
    let (bytes, body, records) = write_stream(&header, &placed, tempos.spec_differs, |_| true);
    let mut stretches = vec![Stretch { made: 0, read: 0, made_len: body, read_len: file.header.end }];
    for landed in records {
        let (made, read) = (landed.made, landed.read);
        stretches.push(Stretch { made: made.0, read: read.0, made_len: made.1 - made.0, read_len: read.1 - read.0 });
    }
    Ok(Streamed { bytes, stretches, read: file.read, fields: file_fields(&file, &placed, &tempos), faults: file.faults })
}

/// The file `b` as a container of its tracks: one member a track, named by
/// its number from 1, holding the track's events as a stream timed by the
/// whole file's tempo map, with the track's number, name, events and notes
/// as its fields. What was found wrong with the file is the container's
/// errors.
///
/// # Errors
///
/// What [`parse`] refuses.
pub fn members(b: &[u8]) -> Result<Opened, String> {
    let file = parse(b)?;
    let (placed, tempos) = merged(&file);
    let mut opened = Opened { kind: "midi", errors: file.faults.clone(), ..Opened::default() };
    for (k, track) in file.tracks.iter().enumerate() {
        let number = k as u32 + 1;
        let header = stream_header(&file, number, tempos.spec_differs);
        let (bytes, _, _) = write_stream(&header, &placed, tempos.spec_differs, |p| p.track == number);
        let notes = track.events.iter().filter(|e| !e.invalid && Class::of_bytes(&e.bytes) == Class::NoteOn && e.bytes.get(2).is_some_and(|&v| v > 0)).count();
        let mut fields = vec![Field::int("track", u64::from(number))];
        if !track.name.is_empty() {
            fields.push(Field::text("name", track.name.clone()));
        }
        fields.push(Field::int("events", track.events.len() as u64));
        fields.push(Field::int("notes", notes as u64));
        opened.members.push(Member { path: number.to_string(), bytes: bytes.into(), fields });
    }
    Ok(opened)
}

/// The MIDI file inside the RIFF file `b` of form `RMID`: where its `data`
/// chunk's bytes start, how many the input holds of them, and how far the
/// RIFF form runs.
///
/// # Errors
///
/// No RIFF form of type `RMID` opens `b`, or no data chunk comes before the
/// input ends.
pub fn rmi_data(b: &[u8]) -> Result<(usize, usize, usize), String> {
    if !is_rmi(b) {
        return Err("no RIFF form of type RMID".to_string());
    }
    let form = u32_le(b, 4).map_or(b.len(), |n| (8 + n as usize).min(b.len()));
    let mut p = 12usize;
    while p + 8 <= b.len() {
        let (id, size) = (&b[p..p + 4], u32_le(b, p + 4).unwrap_or(0) as usize);
        let start = p + 8;
        if id == b"data" {
            return Ok((start, size.min(b.len().saturating_sub(start)), form));
        }
        p = start.saturating_add(size).saturating_add(size & 1);
    }
    Err("no data chunk".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{EventAt, write_vlq};

    /// A file of `format` with the given tracks, each a list of (delta,
    /// event bytes), at 480 ticks a beat.
    pub(crate) fn file_of(format: u16, division: u16, tracks: &[&[(u32, &[u8])]]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"MThd");
        out.extend_from_slice(&6u32.to_be_bytes());
        out.extend_from_slice(&format.to_be_bytes());
        out.extend_from_slice(&(tracks.len() as u16).to_be_bytes());
        out.extend_from_slice(&division.to_be_bytes());
        for track in tracks {
            let mut body = Vec::new();
            for &(delta, bytes) in *track {
                write_vlq(&mut body, delta);
                body.extend_from_slice(bytes);
            }
            out.extend_from_slice(b"MTrk");
            out.extend_from_slice(&(body.len() as u32).to_be_bytes());
            out.extend_from_slice(&body);
        }
        out
    }

    const END: &[u8] = &[0xFF, 0x2F, 0x00];

    #[test]
    fn a_file_reads_as_its_tracks_merged_by_tick_with_running_status_restored() {
        // Track 1 holds the tempo map and a name; track 2 a melody with a
        // running status after its first note on.
        let b = file_of(
            1,
            480,
            &[
                &[(0, &[0xFF, 0x03, 0x05, b'P', b'i', b'a', b'n', b'o']), (0, &[0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20]), (1920, &[0xFF, 0x51, 0x03, 0x0F, 0x42, 0x40]), (0, END)],
                &[(0, &[0x90, 60, 100]), (480, &[62, 100]), (480, &[0x80, 60, 0]), (0, &[62, 0]), (960, &[0x90, 64, 90]), (480, &[0x80, 64, 0]), (0, END)],
            ],
        );
        assert!(is_midi(&b));
        let file = parse(&b).expect("reads");
        assert_eq!(file.header.format, 1);
        assert_eq!(file.header.division, Division::Beat(480));
        assert_eq!(file.tracks.len(), 2);
        assert_eq!(file.tracks[0].name, "Piano");
        assert!(file.faults.is_empty(), "{:?}", file.faults);
        // Running status: the second note on reads with its status byte.
        assert_eq!(file.tracks[1].events[1].bytes, [0x90, 62, 100]);
        assert_eq!(file.tracks[1].events[1].tick, 480);
        assert_eq!(file.tracks[1].events[3].bytes, [0x80, 62, 0]);
        let (placed, tempos) = merged(&file);
        let order: Vec<(u32, u64)> = placed.iter().map(|p| (p.track, p.tick)).collect();
        assert_eq!(order, [(1, 0), (1, 0), (2, 0), (2, 480), (2, 960), (2, 960), (1, 1920), (1, 1920), (2, 1920), (2, 2400), (2, 2400)]);
        // Half a second a beat, then a second a beat from tick 1920.
        assert_eq!(placed[3].time_ns, 500_000_000);
        assert_eq!(placed[9].time_ns, 2_000_000_000 + 1_000_000_000);
        assert_eq!(tempos, Tempos { tracks: vec![1], spec_differs: false, first: 500_000 });
        let streamed = streamed(&b).expect("streams");
        let (header, events) = events::parse(&streamed.bytes).expect("a stream");
        assert_eq!(header.tracks[0].name, "Piano");
        assert_eq!(header.events, 11);
        assert_eq!(events.len(), 11);
        assert_eq!(events[2].class, Class::NoteOn);
        assert_eq!(events[3].delta, 480);
        assert!(events.iter().all(|e| e.spec_ns.is_none()));
        // Every stretch of the stream maps to the file's bytes it came from,
        // the header to the header chunk.
        assert_eq!(streamed.stretches[0], Stretch { made: 0, read: 0, made_len: events.first().map_or(0, |e| e.start), read_len: 14 });
        let EventAt { start, end, .. } = &events[2];
        let stretch = streamed.stretches.iter().find(|s| s.made == *start).expect("a stretch for the event");
        assert_eq!(stretch.made_len, end - start);
        assert_eq!(&b[stretch.read..stretch.read + stretch.read_len], [0x00, 0x90, 60, 100]);
        let text = |name: &str| streamed.fields.iter().find(|f| f.name == name).map(|f| f.shown());
        assert_eq!(text("format"), Some("format=1".to_string()));
        assert_eq!(text("ticks_per_beat"), Some("ticks_per_beat=480".to_string()));
        assert_eq!(text("events"), Some("events=11".to_string()));
        assert_eq!(text("notes"), Some("notes=3".to_string()));
        assert_eq!(text("duration"), Some("duration=3".to_string()));
        assert_eq!(text("tempo"), Some("tempo=120".to_string()));
        assert_eq!(text("tempo_tracks"), None);
        // The tracks as members, each timed by the whole file's tempo map.
        let opened = members(&b).expect("opens");
        assert_eq!(opened.kind, "midi");
        assert_eq!(opened.members.iter().map(|m| m.path.as_str()).collect::<Vec<_>>(), ["1", "2"]);
        let (header, events) = events::parse(&opened.members[1].bytes).expect("a stream");
        assert_eq!(header.track, 2);
        assert_eq!(events.len(), 7);
        assert_eq!(events[5].time_ns, 3_000_000_000);
        assert_eq!(events[5].delta, 480);
        assert_eq!(opened.members[0].fields.iter().find(|f| f.name == "name").map(|f| f.shown()), Some("name=Piano".to_string()));
    }

    #[test]
    fn a_tempo_outside_the_first_track_gives_two_readings_of_time() {
        let b = file_of(1, 480, &[&[(0, END)], &[(0, &[0xFF, 0x51, 0x03, 0x03, 0xD0, 0x90]), (480, &[0x90, 60, 100]), (480, &[0x80, 60, 0]), (0, END)]]);
        let file = parse(&b).expect("reads");
        let (placed, tempos) = merged(&file);
        assert!(tempos.spec_differs);
        assert_eq!(tempos.tracks, [2]);
        // Every track's tempo: a quarter second a beat; the first track's
        // alone: the default half second.
        assert_eq!((placed[2].time_ns, placed[2].spec_ns), (250_000_000, 500_000_000));
        let streamed = streamed(&b).expect("streams");
        let (header, events) = events::parse(&streamed.bytes).expect("a stream");
        assert!(header.spec_differs);
        assert_eq!(events[2].spec_ns, Some(500_000_000));
        assert_eq!(streamed.fields.iter().find(|f| f.name == "tempo_tracks").map(|f| f.shown()), Some("tempo_tracks=2".to_string()));
    }

    #[test]
    fn faults_are_named_and_what_reads_is_kept() {
        // A track cut short inside a note on, a data byte with no status, a
        // system message, and a header counting a track the file lacks.
        let mut b = file_of(0, 96, &[&[(0, &[0x90, 60, 100]), (10, &[0xF8]), (0, &[0x80, 60, 0]), (0, END)]]);
        b[11] = 2;
        let file = parse(&b).expect("reads");
        assert_eq!(file.tracks.len(), 1);
        assert!(file.faults.iter().any(|f| f.contains("holds 1 system message")), "{:?}", file.faults);
        assert!(file.faults.iter().any(|f| f.contains("counts 2 tracks and the file holds 1")), "{:?}", file.faults);
        assert_eq!(Class::of_bytes(&file.tracks[0].events[1].bytes), Class::SystemMessage);
        let mut short = file_of(0, 96, &[&[(0, &[0x90, 60, 100]), (10, &[0x80, 60])]]);
        let cut = short.len();
        short[cut - 1] = 60;
        let file = parse(&short).expect("reads");
        assert!(file.faults.iter().any(|f| f.contains("ends inside an event")), "{:?}", file.faults);
        assert!(file.tracks[0].events.last().is_some_and(|e| e.invalid));
        assert!(file.faults.iter().any(|f| f.contains("does not end with an end of track")), "{:?}", file.faults);
        let loose = file_of(0, 96, &[&[(0, &[60, 100]), (0, END)]]);
        let file = parse(&loose).expect("reads");
        assert!(file.faults.iter().any(|f| f.contains("with no status before it")), "{:?}", file.faults);
        assert!(file.tracks[0].events[0].invalid);
        assert_eq!(file.tracks[0].events.len(), 3);
        assert!(parse(b"RIFF").is_err());
    }

    #[test]
    fn a_riff_wrapper_names_the_file_inside() {
        let inner = file_of(0, 96, &[&[(0, END)]]);
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&((4 + 8 + inner.len()) as u32).to_le_bytes());
        b.extend_from_slice(b"RMID");
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(inner.len() as u32).to_le_bytes());
        b.extend_from_slice(&inner);
        assert!(is_rmi(&b));
        let (start, len, read) = rmi_data(&b).expect("a data chunk");
        assert_eq!(&b[start..start + len], &inner[..]);
        assert_eq!(read, b.len());
        assert!(rmi_data(b"RIFF\x04\x00\x00\x00WAVE").is_err());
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

    /// One event as the oracle dumps it.
    struct Dumped {
        track: u32,
        tick: u64,
        time_ns: u64,
        class: String,
        hex: String,
    }

    /// What the oracle says of a file: what mido read, or why it refused the
    /// file.
    enum Oracle {
        Read { format: u16, tracks: usize, division: u16, events: Vec<Dumped> },
        Refused(String),
    }

    /// The oracle's dump of `file` under `source`.
    fn oracle(source: &str, file: &str) -> Oracle {
        let path = corpus_dir().join("oracle").join(source).join(format!("{file}.dump"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", path.display()));
        let (mut format, mut tracks, mut division) = (0u16, 0usize, 0u16);
        let mut events = Vec::new();
        for line in text.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            match parts.first().copied() {
                Some("error") => return Oracle::Refused(parts.get(1).copied().unwrap_or("").to_string()),
                Some("file") => {
                    for part in &parts[1..] {
                        match part.split_once('=') {
                            Some(("format", v)) => format = v.parse().expect("a format"),
                            Some(("tracks", v)) => tracks = v.parse().expect("a track count"),
                            Some(("division", v)) => division = v.parse().expect("a division"),
                            _ => {}
                        }
                    }
                }
                Some("event") => events.push(Dumped {
                    track: parts[1].parse().expect("a track"),
                    tick: parts[2].parse().expect("a tick"),
                    time_ns: parts[3].parse().expect("a time"),
                    class: parts[4].to_string(),
                    hex: parts.get(5).copied().unwrap_or("").to_string(),
                }),
                _ => {}
            }
        }
        Oracle::Read { format, tracks, division, events }
    }

    /// Every MIDI file the corpus holds reads as mido reads it: the same
    /// format, tracks and division, the same events in merged order, each
    /// with the same track, tick, time, class and bytes; and a file mido
    /// refuses is one TREX finds a fault in.
    #[test]
    fn every_corpus_midi_file_reads_as_mido_reads_it() {
        let mut files: Vec<(&str, String)> = vec![("file-type", "fixture/fixture.mid".to_string())];
        let tests = corpus_source_dir("midi-tests").join("midi");
        let mut names: Vec<String> = std::fs::read_dir(&tests)
            .unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", tests.display()))
            .map(|entry| entry.expect("an entry").file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".mid"))
            .collect();
        names.sort();
        assert_eq!(names.len(), 76, "the suite's MIDI files");
        files.extend(names.into_iter().map(|name| ("midi-tests", format!("midi/{name}"))));
        files.push(("mutopia-bwv846", "wtk1-prelude1.mid".to_string()));
        files.push(("mutopia-cherubic", "alyabyev-cherubic.mid".to_string()));
        files.push(("mutopia-easter", "Easter.mid".to_string()));
        let mut wrong: Vec<String> = Vec::new();
        let (mut read, mut refused, mut compared) = (0usize, 0usize, 0usize);
        for (source, path) in &files {
            let file = corpus_source_dir(source).join(path);
            let bytes = std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", file.display()));
            let name = std::path::Path::new(path).file_name().expect("a name").to_string_lossy().into_owned();
            let parsed = parse(&bytes);
            match oracle(source, &name) {
                Oracle::Refused(refusal) => {
                    refused += 1;
                    // A file mido refuses by a defect of its own: it takes a
                    // system exclusive message as the running status, which no
                    // file means and the file's own text says a reader must
                    // play through.
                    let mido_defect = name == "test-running-status-sysex.mid";
                    match parsed {
                        Err(_trex_refuses_it_too) => {}
                        Ok(file) if file.faults.is_empty() && !mido_defect => wrong.push(format!("{source}/{path}: mido refuses it ({refusal}) and TREX finds no fault")),
                        Ok(_a_file_with_faults_or_one_mido_misreads) => {}
                    }
                }
                Oracle::Read { format, tracks, division, events: dumped } => {
                    let file = match parsed {
                        Ok(file) => file,
                        Err(e) => {
                            wrong.push(format!("{source}/{path}: mido reads it and TREX refuses it: {e}"));
                            continue;
                        }
                    };
                    read += 1;
                    if (file.header.format, file.tracks.len(), file.header.division.raw()) != (format, tracks, division) {
                        wrong.push(format!(
                            "{source}/{path}: header ({}, {}, {}) against mido's ({format}, {tracks}, {division})",
                            file.header.format,
                            file.tracks.len(),
                            file.header.division.raw()
                        ));
                    }
                    if source.starts_with("mutopia") || *source == "file-type" {
                        assert!(file.faults.is_empty(), "{source}/{path}: {:?}", file.faults);
                    }
                    let streamed = streamed(&bytes).expect("streams");
                    let (header, events) = events::parse(&streamed.bytes).expect("a stream");
                    assert_eq!(header.events, events.len() as u64);
                    if events.len() != dumped.len() {
                        wrong.push(format!("{source}/{path}: {} events against mido's {}", events.len(), dumped.len()));
                        continue;
                    }
                    for (k, (e, d)) in events.iter().zip(&dumped).enumerate() {
                        compared += 1;
                        let hex = if e.class == Class::Sysex {
                            let payload = e.payload(&streamed.bytes).unwrap_or(&[]);
                            events::hex_of(payload.strip_suffix(&[0xF7]).unwrap_or(payload))
                        } else {
                            events::hex_of(e.data(&streamed.bytes))
                        };
                        let ours = (e.track, e.tick, e.time_ns, e.class.name().to_string(), hex);
                        let theirs = (d.track, d.tick, d.time_ns, d.class.clone(), d.hex.clone());
                        if ours != theirs {
                            wrong.push(format!("{source}/{path}: event {k}: {ours:?} against mido's {theirs:?}"));
                            break;
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{} files read otherwise than mido reads them:\n{}", wrong.len(), wrong.join("\n"));
        assert!(read >= 69 && refused >= 10, "{read} files read, {refused} refused by both");
        assert!(compared > 10_000, "{compared} events compared");
    }

    /// A MIDI file read through detection ends in the events cut, its
    /// tokens the events, its tracks reachable as members by number and by
    /// name.
    #[test]
    fn a_corpus_file_reads_through_detection_as_its_events() {
        let bytes = std::fs::read(corpus_source_dir("mutopia-bwv846").join("wtk1-prelude1.mid")).expect("the prelude; run `python tools/fetch_corpus.py`");
        let reading = crate::lens::read(&bytes, &crate::lens::parse("detect").expect("a lens")).expect("reads");
        assert_eq!(reading.path, ["midi", "events"]);
        assert!(reading.events().is_some());
        let kinds: Vec<&str> = reading.flat_tokens().iter().filter(|t| t.is_significant()).take(3).map(|t| t.kind.name()).collect();
        assert_eq!(kinds, ["track_name", "word", "word"]);
        assert!(reading.fields.iter().any(|f| f.shown() == "tracks=3"), "{:?}", reading.fields);
        // The source map: the first event's record comes from the first
        // track's first event in the file, right after the header chunk.
        let first = reading.flat_tokens().iter().find(|t| matches!(t.kind, crate::token::TokenKind::Event(_))).expect("an event");
        let (from, to) = reading.source_span(first.start(), first.end());
        assert_eq!(from, 14 + 8, "the delta time after the first track chunk's header");
        assert!(to > from);
        let opened = members(&bytes).expect("opens");
        assert_eq!(opened.members.len(), 3);
        assert_eq!(opened.members[2].fields.iter().find(|f| f.name == "name").map(|f| f.shown()), Some("name=upper:".to_string()));
        let detected = crate::detect::detect(&bytes);
        assert_eq!(detected.types[0].name, "midi");
        let inner = detected.types[0].inner.as_deref().expect("the stream is detected inside");
        assert_eq!((inner.types[0].name, inner.types[0].lens), ("events", Some("events")));
        // A pattern over the piece: the first measure, and the notes with a
        // length.
        let bars = crate::engine::scan_reading(&crate::parse("\\{measure}{number=1}").expect("parses"), &reading).expect("scans");
        assert_eq!(bars.len(), 1);
        let notes = crate::engine::scan_reading(&crate::parse("\\{note}{seconds>0s}").expect("parses"), &reading).expect("scans");
        assert!(notes.len() > 500, "{}", notes.len());
    }
}
