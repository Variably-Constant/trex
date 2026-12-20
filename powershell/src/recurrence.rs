//! The axes of recurrence: what an input repeats, token by token under a
//! symmetry, and template by template in the shape of its records.

use pwrs::prelude::*;

use crate::atoms::{TrexLibrary, atoms_for};
use crate::axes::{Input, Shown, char_start, each_given, frames_at, lexed, offsets_in, text_of};
use crate::common::{OffsetUnit, arg_err};

/// A symmetry group named as the `trex` command names one: `identity`, `case`,
/// `case/ascii`, `case/full`, `case/lower`, `notation`, `shape`, `e8`, `ip`,
/// `url`, `time`, `path`, `fold`, `numeric`, or a typed relation such as
/// `subnet/24`, `domain` or `day`.
pub(crate) fn group_of(name: &str) -> PsResult<trex::orbit::OrbitGroup> {
    match trex::orbit::OrbitGroup::parse(name.trim()) {
        Some(g) => Ok(g),
        None => Err(arg_err(
            "TrexOrbitGroup",
            format!(
                "{name:?} names no group: use identity, case, case/ascii, case/full, case/lower, notation, shape, \
                 e8, ip, url, time, path, fold, numeric, or a typed relation such as subnet/24, domain or day"
            ),
        )),
    }
}

/// One token's echo reading.
#[psclass(name = "Trex.EchoFrame", show = "{Text} at {Offset}")]
#[derive(Clone, Default)]
pub struct TrexEchoFrame {
    /// Where the token starts, in UTF-16 code units.
    pub offset: i64,
    /// The token's text.
    pub text: String,
    /// How many times the token's key occurs in the input.
    pub count: i64,
    /// Which occurrence of its key this is, counting from 1.
    pub nth: i64,
    /// Where the key's previous occurrence starts, in UTF-16 code units;
    /// `$null` at its first.
    pub previous: PsObject,
}

/// A key that recurs: a token's text, or the structure of a run of tokens.
#[psclass(name = "Trex.Echo", show = "{Key} ({Count})")]
#[derive(Clone, Default)]
pub struct TrexEcho {
    /// The key: the text of its first occurrence, or a structure's role and
    /// the kinds of its tokens.
    pub key: String,
    /// How many times it occurs.
    pub count: i64,
    /// The mean distance between occurrences in bytes, where the distances
    /// are regular; `$null` where they are not.
    pub period: PsObject,
    /// The spread of the distances between occurrences, their standard
    /// deviation over their mean: near 0 for a beat, near 1 where they come at
    /// random, above 1 in bursts; `$null` with fewer than two distances, and
    /// for a structure.
    pub dispersion: PsObject,
    /// What the distances read as: `beat` up to 0.3, `random` up to 1,
    /// `bursts` above; `$null` where Dispersion is.
    pub recurrence: PsObject,
    /// Where its first occurrence starts, in UTF-16 code units.
    pub offset: i64,
}

/// The echo axis over one input: which tokens recur, how often, and how
/// regularly.
#[psclass(name = "Trex.EchoReport")]
#[derive(Clone, Default)]
pub struct TrexEchoReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length in UTF-16 code units.
    pub length: i64,
    /// The group under which the keys were read.
    pub group: String,
    /// How many tokens the lexer read.
    pub tokens: i64,
    /// The tokens that take part: words, numbers, quoted runs and typed
    /// literals.
    pub keyed: i64,
    /// How many distinct keys they have.
    pub distinct: i64,
    /// The keyed tokens that are the first occurrence of their key.
    pub novel: i64,
    /// The keyed tokens whose key occurs more than once.
    pub echoed: i64,
    /// The share of keyed tokens that are first occurrences, from 0 to 1.
    pub novelty: f32,
    /// The share of keyed tokens whose key recurs, from 0 to 1.
    pub echo_rate: f32,
    /// Every key that recurs, most occurrences first.
    pub echoes: Vec<TrexEcho>,
    /// The structures that recur among runs of tokens, most occurrences
    /// first, with -Structure.
    pub structures: Vec<TrexEcho>,
    /// Every keyed token's frame, with -Detail.
    pub frames: Vec<TrexEchoFrame>,
    /// The stream read: Token, Byte or Super for the supertokens.
    pub grain: crate::axes::TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it;
    /// empty at another grain.
    pub layer: String,
    /// Each supertoken's reading over its tile, with -Grain Super.
    pub supertokens: Vec<TrexEchoSupertoken>,
}

/// One supertoken's echoes, read over its tile: the supertoken and the bytes
/// back to the one before it.
#[psclass(name = "Trex.EchoSupertoken", show = "{Text} at {Offset}, {Echoed} echoed")]
#[derive(Clone, Default)]
pub struct TrexEchoSupertoken {
    /// Where the supertoken starts, in UTF-16 code units.
    pub offset: i64,
    /// The supertoken's text.
    pub text: String,
    /// The tile's tokens, whitespace left out.
    pub tokens: i64,
    /// The tile's tokens that are the first occurrence of their key.
    pub novel: i64,
    /// The tile's tokens whose key occurs more than once.
    pub echoed: i64,
}

/// Reads the echo axis: which words, numbers and literals recur, how many
/// times, and whether they recur at a regular distance.
///
/// -Group reads the keys under a symmetry, so under `case` `Error` and
/// `ERROR` are one key, and under `subnet/24` so are all the addresses of
/// one network. -Structure adds the structures that recur among supertokens, so
/// `alpha: one` and `bravo: two` are one structure, a key beside a value. A
/// key recurring three or more times has a period where the spread of its
/// distances is at most -MaxPeriodCv of their mean, 0.3 by default. The whole
/// input reads the same at every grain; -Grain Super adds each supertoken's
/// reading over its tile, the supertoken and the bytes back to the one before
/// it, under the same group.
///
/// # Examples
/// Measure-TrexEcho 'GET /a GET /b POST /a GET /c'
/// Measure-TrexEcho -Path ./app.log -Group case | Select-Object -ExpandProperty Echoes -First 5
/// Measure-TrexEcho -Path ./config.ini -Structure | Select-Object -ExpandProperty Structures
/// Measure-TrexEcho -Path ./app.log -MaxPeriodCv 0.1 | Where-Object Period
/// (Measure-TrexEcho -Path ./app.log -Grain Super).Supertokens | Where-Object Novel -gt 0
#[cmdlet(verb = "Measure", noun = "TrexEcho", alias = "Measure-TxEcho", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexecho", default_parameter_set = "Piped", output = ["Trex.EchoReport"])]
#[derive(Default)]
pub struct MeasureTrexEcho {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from, its text not copied; each input piped in is read on its own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// The symmetry under which the keys are read: `identity`, exact text,
    /// when absent.
    #[param]
    pub group: Option<String>,
    /// Adds the structures that recur among supertokens.
    #[param]
    pub structure: bool,
    /// Adds every keyed token's frame to the report.
    #[param]
    pub detail: bool,
    /// How widely a key's distances may spread, as a fraction of their mean,
    /// for it to have a period: 0.3 when absent.
    #[param]
    pub max_period_cv: Option<f32>,
    /// The stream read: Token when absent, Byte, or Super, which adds each
    /// supertoken's reading over its tile.
    #[param]
    pub grain: Option<crate::axes::TrexGrain>,
    /// At the Super grain, the units read: when absent, Line where
    /// detection reads the input as a log, Sentence where it reads prose and
    /// Role otherwise; Role, the role cut's;
    /// Line, Sentence, Clause, Paragraph or Document, the text's; Record, the
    /// records of the cut detection reads the input through; or Partition,
    /// the units -Partition gives.
    #[param]
    pub layer: Option<crate::axes::TrexLayer>,
    /// The marks a sentence or a clause ends at: NoLowercase when absent.
    #[param]
    pub sentence_marks: Option<crate::axes::TrexSentenceMarks>,
    /// Whether a line end ends a sentence or a clause: NoLowercase when
    /// absent.
    #[param]
    pub line_ends: Option<crate::axes::TrexLineEnds>,
    /// The marks a clause ends at beside its sentence's end: Every when
    /// absent.
    #[param]
    pub clause_marks: Option<crate::axes::TrexClauseMarks>,
    /// The caller's own units at the Super grain, each unit's start and end
    /// in turn, in the input's offsets.
    #[param]
    pub partition: Option<Vec<i64>>,
    /// The atoms that decide the lex, in place of the session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    shapes: Option<trex::ShapeSet>,
    orbit: Option<(String, trex::orbit::OrbitGroup)>,
}

impl MeasureTrexEcho {
    fn report(&self, input: Input, shapes: &trex::ShapeSet) -> PsResult<TrexEchoReport> {
        let Some((group_name, group)) = &self.orbit else {
            return Err(arg_err("TrexOrbitGroup", "the group was not read"));
        };
        let shown = input.text.shown();
        let bytes = shown.bytes;
        let toks = lexed(bytes, shapes, false);
        let defaults = trex::echo::EchoConfig::default();
        let cfg = trex::echo::EchoConfig {
            orbit: *group,
            max_period_cv: crate::axes::cut("MaxPeriodCv", self.max_period_cv, defaults.max_period_cv)?,
            ..defaults
        };
        let f = trex::echo::analyze_across_cores_with(&toks, bytes, &cfg);
        let period = |p: f32| if p > 0.0 { p.into_ps() } else { Ok(PsObject::default()) };

        // A recurring key's first occurrence carries the key's count and period.
        let mut firsts: Vec<&trex::echo::EchoFrame> =
            f.frames.iter().filter(|r| r.echoed() && r.back_lag.is_none()).collect();
        firsts.sort_by(|a, b| b.count.cmp(&a.count).then(a.start.cmp(&b.start)));
        let starts: Vec<usize> = firsts.iter().map(|r| r.start as usize).collect();
        let mut echoes = Vec::with_capacity(firsts.len());
        for (r, offset) in firsts.iter().zip(offsets_in(shown, &starts)) {
            echoes.push(TrexEcho {
                key: text_of(bytes, (r.start as usize, r.end as usize)),
                count: i64::from(r.count),
                period: period(r.period)?,
                dispersion: match r.dispersion() {
                    Some(cv) => cv.into_ps()?,
                    None => PsObject::default(),
                },
                recurrence: match r.recurrence() {
                    Some(recurrence) => recurrence.name().to_string().into_ps()?,
                    None => PsObject::default(),
                },
                offset,
            });
        }

        let mut structures = Vec::new();
        if self.structure {
            let rhymes = trex::echo::analyze_super_tokens(&toks, bytes, &cfg);
            let firsts: Vec<usize> = rhymes.iter().map(|r| r.first).collect();
            for (r, offset) in rhymes.iter().zip(offsets_in(shown, &firsts)) {
                structures.push(TrexEcho {
                    key: r.key.clone(),
                    count: i64::from(r.count),
                    period: match r.period {
                        Some(p) => p.into_ps()?,
                        None => PsObject::default(),
                    },
                    dispersion: PsObject::default(),
                    recurrence: PsObject::default(),
                    offset,
                });
            }
        }

        let mut frames = Vec::new();
        if self.detail {
            let keyed: Vec<&trex::echo::EchoFrame> = f.frames.iter().filter(|r| r.keyed).collect();
            let starts: Vec<usize> = keyed.iter().map(|r| r.start as usize).collect();
            let offsets = offsets_in(shown, &starts);
            for (r, &offset) in keyed.iter().zip(&offsets) {
                // The previous occurrence is an earlier keyed token, so its
                // offset is among those just found.
                let previous = match r.back_lag {
                    Some(lag) => {
                        let at = r.start as usize - lag.get() as usize;
                        match starts.binary_search(&at) {
                            Ok(k) => offsets[k].into_ps()?,
                            Err(_) => {
                                return Err(PsError::new(
                                    ErrorCategory::InvalidResult,
                                    "TrexEchoLag",
                                    format!("trex placed the occurrence before byte {} at byte {at}, which begins no keyed token", r.start),
                                )
                                .with_exception("System.InvalidOperationException"));
                            }
                        }
                    }
                    None => PsObject::default(),
                };
                frames.push(TrexEchoFrame {
                    offset,
                    text: text_of(bytes, (r.start as usize, r.end as usize)),
                    count: i64::from(r.count),
                    nth: i64::from(r.nth),
                    previous,
                });
            }
        }

        let grain = self.grain.unwrap_or(crate::axes::TrexGrain::Token);
        let layered =
            crate::axes::unit_layer(grain, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), shown)?;
        let mut supertokens = Vec::new();
        if grain == crate::axes::TrexGrain::Super {
            // Each supertoken with its echoes over its tile, under the same
            // group.
            let units = layered.units(&toks, bytes);
            let ctx = trex::profile::AxisCtx { echo: Some(&f), ..trex::profile::AxisCtx::new(bytes) };
            let tiles: Vec<trex::profile::EchoProfile> = trex::profile::fold_tiles_across_cores(&units, &toks, bytes.len(), &ctx);
            let every: Vec<usize> = (0..units.len()).collect();
            supertokens = crate::axes::frames_at(shown, &units, &every, |k, offset, text| {
                let p = &tiles[k];
                TrexEchoSupertoken { offset, text, tokens: i64::from(p.count), novel: i64::from(p.novel), echoed: i64::from(p.echoed) }
            });
        }

        Ok(TrexEchoReport {
            length: input.length(),
            path: input.path,
            group: group_name.clone(),
            tokens: toks.len() as i64,
            keyed: f.keyed as i64,
            distinct: f.distinct as i64,
            novel: f.novel as i64,
            echoed: f.echoed as i64,
            novelty: f.novelty(),
            echo_rate: f.echo_rate(),
            echoes,
            structures,
            frames,
            grain,
            layer: crate::axes::layer_named(grain, &layered),
            supertokens,
        })
    }
}

impl Cmdlet for MeasureTrexEcho {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let name = match &self.group {
            Some(g) => g.trim().to_string(),
            None => "identity".to_string(),
        };
        let group = group_of(&name)?;
        self.orbit = Some((name, group));
        self.shapes = Some(atoms_for(ps, &self.library)?);
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let Some(shapes) = &self.shapes else {
            return Err(arg_err("TrexNoAtoms", "the atoms were not read"));
        };
        each_given(ps, crate::remembered::Handed::of(&self.input_object, &self.piped_line),&self.input, &self.path, &self.literal_path, |input| {
            ps.write(self.report(input, shapes)?)
        })
    }
}

/// One token under a symmetry: its text and the orbit it belongs to.
#[psclass(name = "Trex.OrbitToken", show = "{Text} at {Offset}")]
#[derive(Clone, Default)]
pub struct TrexOrbitToken {
    /// Where the token starts, in UTF-16 code units.
    pub offset: i64,
    /// How many UTF-16 code units it spans.
    pub length: i64,
    /// The token's text.
    pub text: String,
    /// The orbit's representative: the form every token of the orbit takes
    /// under the group.
    pub orbit: String,
}

/// One orbit and the distinct texts that fold onto it.
#[psclass(name = "Trex.OrbitClass", show = "{Orbit}")]
#[derive(Clone, Default)]
pub struct TrexOrbitClass {
    /// The orbit's representative.
    pub orbit: String,
    /// The distinct texts in the input that fold onto it, sorted.
    pub forms: Vec<String>,
}

/// A run of an input: where it starts, how long it is, and its text.
#[psclass(name = "Trex.Segment", show = "{Text}")]
#[derive(Clone, Default)]
pub struct TrexSegment {
    /// Where the run starts, in UTF-16 code units.
    pub offset: i64,
    /// How many UTF-16 code units it spans.
    pub length: i64,
    /// The run's text.
    pub text: String,
}

/// The segments of `shown`'s bytes between cuts, in order: from the start to
/// the first cut, between each pair, and from the last to the end.
pub(crate) fn segments_between(shown: Shown<'_>, cuts: &[usize]) -> Vec<TrexSegment> {
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(cuts.len() + 1);
    let mut from = 0usize;
    for &c in cuts {
        spans.push((from, c));
        from = c;
    }
    spans.push((from, shown.bytes.len()));
    segments_of(shown, &spans)
}

/// The segments at byte spans given in order, at offsets in the unit
/// `shown`'s offsets count: in a text each end inside a character moved to
/// the character's start, and a mapped file's bytes cut where the spans say.
pub(crate) fn segments_of(shown: Shown<'_>, spans: &[(usize, usize)]) -> Vec<TrexSegment> {
    let bytes = shown.bytes;
    let ends: Vec<usize> = spans.iter().flat_map(|&(s, e)| [s, e]).collect();
    let offsets = offsets_in(shown, &ends);
    let at = |b: usize| if shown.unit == OffsetUnit::Bytes { b } else { char_start(bytes, b) };
    spans
        .iter()
        .enumerate()
        .map(|(k, &(s, e))| TrexSegment {
            offset: offsets[2 * k],
            length: offsets[2 * k + 1] - offsets[2 * k],
            text: text_of(bytes, (at(s), at(e))),
        })
        .collect()
}

/// The orbit axis over one input: its tokens read under a symmetry, and the
/// distinct texts each orbit folds together.
#[psclass(name = "Trex.OrbitReport")]
#[derive(Clone, Default)]
pub struct TrexOrbitReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length in UTF-16 code units.
    pub length: i64,
    /// The group under which the tokens were read.
    pub group: String,
    /// How many tokens were read, whitespace left out.
    pub tokens: i64,
    /// How many distinct texts the tokens have.
    pub forms: i64,
    /// How many distinct orbits they fold onto.
    pub orbits: i64,
    /// Every orbit with the texts that fold onto it, by representative.
    pub classes: Vec<TrexOrbitClass>,
    /// The tokens in the same orbit as -SameAs, with -SameAs.
    pub matches: Vec<TrexOrbitToken>,
    /// The runs of one kind of character, letters, digits, whitespace or
    /// the rest, with -Detail.
    pub segments: Vec<TrexSegment>,
    /// Every token with its orbit, with -Detail.
    pub frames: Vec<TrexOrbitToken>,
    /// The input's lines read as records of fields under the group, a
    /// Trex.FieldReading, with -Fields.
    pub fields: PsObject,
    /// The stream read: Byte, Token or Super for the supertokens.
    pub grain: crate::axes::TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it;
    /// empty at another grain.
    pub layer: String,
    /// Each supertoken's records over its tile, with -Fields and -Grain
    /// Super.
    pub supertokens: Vec<TrexOrbitSupertoken>,
}

/// One supertoken's records, read over its tile: the records whose line
/// starts in the supertoken and the bytes back to the one before it.
#[psclass(name = "Trex.OrbitSupertoken", show = "{Text} at {Offset}, {Records} records")]
#[derive(Clone, Default)]
pub struct TrexOrbitSupertoken {
    /// Where the supertoken starts, in UTF-16 code units.
    pub offset: i64,
    /// The supertoken's text.
    pub text: String,
    /// The records whose line starts in the tile.
    pub records: i64,
    /// Of those, the records with two fields or more.
    pub multi_field: i64,
    /// Of those, the records distinct as written.
    pub distinct_written: i64,
    /// Of those, the records distinct by their fields in order.
    pub distinct_in_order: i64,
    /// Of those, the records distinct by their fields in any order.
    pub distinct_any_order: i64,
}

/// An input's lines read as records of fields under an orbit group.
#[psclass(name = "Trex.FieldReading", show = "{Records} records, {OrderOnly} only in another order")]
#[derive(Clone, Default)]
pub struct TrexFieldReading {
    /// The records: the lines with a significant token.
    pub records: i64,
    /// The records with two fields or more, the ones whose order can differ.
    pub multi_field: i64,
    /// The records distinct as written.
    pub distinct_written: i64,
    /// The records distinct by their fields in order.
    pub distinct_in_order: i64,
    /// The records distinct by their fields in any order.
    pub distinct_any_order: i64,
    /// The records that are the same as another except for the order of
    /// their fields.
    pub order_only: i64,
}

/// Reads the orbit axis: each token as the representative of its orbit
/// under a symmetry, and how far the symmetry folds the input's vocabulary.
///
/// Under `shape`, the default, `cat`, `dog` and `bat` are one orbit, a
/// consonant, a vowel and a consonant; under `case`, so are `Error` and
/// `ERROR`, and under `numeric`, `1e3`, `0x3e8` and `1_000`. -SameAs lists
/// the tokens in the same orbit as a text: every token that equals it up to
/// the group. -Fields adds the input's lines read as records of fields under
/// the group: how many are distinct as written, by their fields in order and
/// by their fields in any order, which a Trex.Input keeps. With -Fields, the
/// whole input reads the same at every grain; -Grain Super adds each
/// supertoken's records over its tile, the supertoken and the bytes back to
/// the one before it: the records whose line starts in it.
///
/// # Examples
/// Measure-TrexOrbit 'Cat cat CAT dog' -Group case
/// Measure-TrexOrbit -Path ./app.log -Group numeric | Select-Object Forms, Orbits
/// (Measure-TrexOrbit -Path ./hosts.txt -Group subnet/24 -SameAs 10.0.0.1).Matches
/// (Measure-TrexOrbit -Path ./orders.jsonl -Group identity -Fields).Fields
/// (Measure-TrexOrbit -Path ./orders.jsonl -Fields -Grain Super).Supertokens
#[cmdlet(verb = "Measure", noun = "TrexOrbit", alias = "Measure-TxOrbit", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexorbit", default_parameter_set = "Piped", output = ["Trex.OrbitReport"])]
#[derive(Default)]
pub struct MeasureTrexOrbit {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from, its text not copied; each input piped in is read on its own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// The symmetry under which the tokens are read: `shape` when absent.
    #[param]
    pub group: Option<String>,
    /// A text: the report lists every token in its orbit, each equal to it up
    /// to the group.
    #[param]
    pub same_as: Option<String>,
    /// Adds every token with its orbit and the runs of one kind of
    /// character.
    #[param]
    pub detail: bool,
    /// Adds the input's lines read as records of fields under the group: how
    /// many are distinct as written, by their fields in order and by their
    /// fields in any order.
    #[param]
    pub fields: bool,
    /// The stream read: Byte when absent, Token, or Super, which with
    /// -Fields adds each supertoken's records over its tile.
    #[param]
    pub grain: Option<crate::axes::TrexGrain>,
    /// At the Super grain, the units read: when absent, Line where
    /// detection reads the input as a log, Sentence where it reads prose and
    /// Role otherwise; Role, the role cut's;
    /// Line, Sentence, Clause, Paragraph or Document, the text's; Record, the
    /// records of the cut detection reads the input through; or Partition,
    /// the units -Partition gives.
    #[param]
    pub layer: Option<crate::axes::TrexLayer>,
    /// The marks a sentence or a clause ends at: NoLowercase when absent.
    #[param]
    pub sentence_marks: Option<crate::axes::TrexSentenceMarks>,
    /// Whether a line end ends a sentence or a clause: NoLowercase when
    /// absent.
    #[param]
    pub line_ends: Option<crate::axes::TrexLineEnds>,
    /// The marks a clause ends at beside its sentence's end: Every when
    /// absent.
    #[param]
    pub clause_marks: Option<crate::axes::TrexClauseMarks>,
    /// The caller's own units at the Super grain, each unit's start and end
    /// in turn, in the input's offsets.
    #[param]
    pub partition: Option<Vec<i64>>,
    /// The atoms that decide the lex, in place of the session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    shapes: Option<trex::ShapeSet>,
    orbit: Option<(String, trex::orbit::OrbitGroup)>,
}

impl MeasureTrexOrbit {
    fn report(&self, input: Input, shapes: &trex::ShapeSet) -> PsResult<TrexOrbitReport> {
        let Some((group_name, group)) = &self.orbit else {
            return Err(arg_err("TrexOrbitGroup", "the group was not read"));
        };
        let shown = input.text.shown();
        let bytes = shown.bytes;
        let toks = lexed(bytes, shapes, true);
        let spans: Vec<(usize, usize)> = toks.iter().map(|t| (t.start(), t.end())).collect();
        let reading = trex::orbit::OrbitReading::of(&toks, bytes, *group);
        let by_orbit = reading.classes(bytes);
        let classes: Vec<TrexOrbitClass> = (0..by_orbit.len())
            .map(|k| {
                let (orbit, texts) = by_orbit.class(k);
                TrexOrbitClass { orbit: orbit.to_string(), forms: reading.forms(bytes, texts) }
            })
            .collect();

        // A token's length counts what its offset counts: UTF-16 code units of
        // a text, bytes of a mapped file.
        let token = |k: usize, offset: i64, text: String| TrexOrbitToken {
            offset,
            length: match shown.unit {
                OffsetUnit::Bytes => (spans[k].1 - spans[k].0) as i64,
                OffsetUnit::Utf16 | OffsetUnit::CodePoints => text.encode_utf16().count() as i64,
            },
            text,
            orbit: reading.orbit_of(k).to_string(),
        };
        let hits: Vec<usize> = match &self.same_as {
            Some(q) => reading.in_orbit(&trex::orbit::canonical(q.as_bytes(), *group)),
            None => Vec::new(),
        };
        let all: Vec<usize> = if self.detail { (0..spans.len()).collect() } else { Vec::new() };
        let segments =
            if self.detail { segments_between(shown, &trex::orbit::shape_boundaries(bytes)) } else { Vec::new() };
        let fields = if self.fields {
            // The reading a Trex.Input keeps where the lex is the default one,
            // or one read from the bytes.
            let read = match input.kept().filter(|_| shapes.is_empty()) {
                Some(kept) => kept.whole().read().record_orbits(*group),
                None => std::sync::Arc::new(trex::record_orbit::GroupedRecords {
                    group: *group,
                    orbits: trex::record_orbit::read_lines_with(bytes, *group, shapes),
                }),
            };
            let o = &read.orbits;
            TrexFieldReading {
                records: o.records as i64,
                multi_field: o.multi_field as i64,
                distinct_written: o.distinct_written() as i64,
                distinct_in_order: o.distinct_in_order() as i64,
                distinct_any_order: o.distinct_in_any_order() as i64,
                order_only: o.order_only() as i64,
            }
            .into_ps()?
        } else {
            PsObject::default()
        };
        let grain = match self.grain {
            Some(g) => g,
            None => crate::axes::TrexGrain::Byte,
        };
        let layered =
            crate::axes::unit_layer(grain, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), shown)?;
        let mut supertokens = Vec::new();
        if grain == crate::axes::TrexGrain::Super {
            if !self.fields {
                return Err(arg_err("TrexOrbitGrain", "-Grain Super lists each supertoken's records, which -Fields reads; add -Fields"));
            }
            // Each supertoken with the records whose line starts in its tile,
            // read over the input's lex as the atoms make it.
            let full = lexed(bytes, shapes, false);
            let units = layered.units(&full, bytes);
            let field = trex::record_orbit::RecordField::new(bytes, &full, *group, shapes);
            let ctx = trex::profile::AxisCtx { records: Some(&field), ..trex::profile::AxisCtx::new(bytes) };
            let tiles: Vec<trex::record_orbit::RecordOrbits> = trex::profile::fold_tiles_across_cores(&units, &full, bytes.len(), &ctx);
            let every: Vec<usize> = (0..units.len()).collect();
            supertokens = frames_at(shown, &units, &every, |k, offset, text| {
                let r = &tiles[k];
                TrexOrbitSupertoken {
                    offset,
                    text,
                    records: r.records as i64,
                    multi_field: r.multi_field as i64,
                    distinct_written: r.distinct_written() as i64,
                    distinct_in_order: r.distinct_in_order() as i64,
                    distinct_any_order: r.distinct_in_any_order() as i64,
                }
            });
        }
        Ok(TrexOrbitReport {
            length: input.length(),
            path: input.path,
            group: group_name.clone(),
            tokens: spans.len() as i64,
            forms: reading.texts() as i64,
            orbits: classes.len() as i64,
            classes,
            matches: frames_at(shown, &spans, &hits, token),
            segments,
            frames: frames_at(shown, &spans, &all, token),
            fields,
            grain,
            layer: crate::axes::layer_named(grain, &layered),
            supertokens,
        })
    }
}

/// How a run of positions compares across a set of files.
#[psclass(name = "Trex.SiblingAgreement", show = "{Matching} of {InTwoOrMore} positions match")]
#[derive(Clone, Default)]
pub struct TrexSiblingAgreement {
    /// The positions, up to the longest file's.
    pub positions: i64,
    /// The positions in two files or more.
    pub in_two_or_more: i64,
    /// Of those, the positions where every file with the position has the
    /// same value.
    pub matching: i64,
    /// Of those, the positions where the values differ.
    pub differing: i64,
    /// Matching as a share of InTwoOrMore; $null where no position is in two
    /// files.
    pub matching_share: Option<f64>,
    /// The positions from the start where every file has the same value.
    pub matching_from_start: i64,
    /// The longest run of matching positions.
    pub longest_run: i64,
}

/// One supertoken of the first file of a set, read over its tile: the
/// supertoken and the bytes back to the one before it.
#[psclass(name = "Trex.SiblingsSupertoken", show = "{Text} at {Offset}")]
#[derive(Clone, Default)]
pub struct TrexSiblingsSupertoken {
    /// Where the supertoken starts in the first file, in UTF-16 code units.
    pub offset: i64,
    /// The supertoken's text.
    pub text: String,
    /// The set compared at the significant token positions in the tile, each
    /// token's text its value, a Trex.SiblingAgreement; the last tile also
    /// reads the positions past the first file's last token.
    pub tokens: PsObject,
    /// The same positions, each token's kind its value, a
    /// Trex.SiblingAgreement.
    pub kinds: PsObject,
}

/// The siblings axis over a set of files of one kind: where they match and
/// where they differ, position by position.
#[psclass(name = "Trex.SiblingsReport", show = "{Siblings} files")]
#[derive(Clone, Default)]
pub struct TrexSiblingsReport {
    /// The files read, in the order they were read.
    pub paths: Vec<String>,
    /// How many files were read.
    pub siblings: i64,
    /// By byte offset, a Trex.SiblingAgreement.
    pub bytes: PsObject,
    /// By line number, a Trex.SiblingAgreement.
    pub lines: PsObject,
    /// By significant token number, each token's text its value, a
    /// Trex.SiblingAgreement.
    pub tokens: PsObject,
    /// By significant token number, each token's kind its value, a
    /// Trex.SiblingAgreement.
    pub kinds: PsObject,
    /// The stream read: Byte, Token or Super for the supertokens.
    pub grain: crate::axes::TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it;
    /// empty at another grain.
    pub layer: String,
    /// Each supertoken of the first file over its tile, with -Grain Super.
    pub supertokens: Vec<TrexSiblingsSupertoken>,
}

/// How a set of files is compared: position by position, or with each file's
/// units paired by content with the first file's.
#[psenum(name = "Trex.SiblingComparison")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SiblingComparison {
    /// At each byte offset, line number and significant token number.
    #[default]
    Position,
    /// Each file's lines, significant tokens and supertokens paired with the
    /// first file's, in order and as many as possible, where their text is
    /// the same apart from digits.
    Content,
}

/// One supertoken of the first file of a set read by content, read over its
/// tile: the supertoken and the bytes back to the one before it.
#[psclass(name = "Trex.PairedSiblingsSupertoken", show = "{Text} at {Offset}")]
#[derive(Clone, Default)]
pub struct TrexPairedSiblingsSupertoken {
    /// Where the supertoken starts in the first file, in UTF-16 code units.
    pub offset: i64,
    /// The supertoken's text.
    pub text: String,
    /// The set compared at the lines that start in the tile, each with the
    /// other files' unpaired lines before it, a Trex.SiblingAgreement; the
    /// last tile also reads the other files' unpaired lines after every pair.
    pub lines: PsObject,
    /// The same at the significant tokens in the tile, a
    /// Trex.SiblingAgreement.
    pub tokens: PsObject,
}

/// The siblings axis over a set of files read by content: each file's lines,
/// significant tokens and supertokens paired with the first file's, in order
/// and as many as possible, and the set compared at each kind of unit.
#[psclass(name = "Trex.PairedSiblingsReport", show = "{Siblings} files, {Pairing}")]
#[derive(Clone, Default)]
pub struct TrexPairedSiblingsReport {
    /// The files read, in the order they were read.
    pub paths: Vec<String>,
    /// How many files were read.
    pub siblings: i64,
    /// How the significant tokens were paired: top-down, the supertokens
    /// first and the tokens then within each paired piece, or exact, over
    /// the whole token streams.
    pub pairing: String,
    /// By line, a Trex.SiblingAgreement.
    pub lines: PsObject,
    /// By significant token, a Trex.SiblingAgreement.
    pub tokens: PsObject,
    /// By supertoken, a Trex.SiblingAgreement.
    pub supertokens: PsObject,
    /// The stream read: Byte, Token or Super for the supertokens.
    pub grain: crate::axes::TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it:
    /// Role or a text layer, cut from each file alone; empty at another
    /// grain.
    pub layer: String,
    /// Each supertoken of the first file over its tile, with -Grain Super.
    pub tiles: Vec<TrexPairedSiblingsSupertoken>,
}

/// `agreement` as the object PowerShell reads.
fn sibling_agreement(agreement: &trex::siblings::Agreement) -> TrexSiblingAgreement {
    TrexSiblingAgreement {
        positions: agreement.positions as i64,
        in_two_or_more: agreement.in_two_or_more as i64,
        matching: agreement.matching as i64,
        differing: agreement.differing as i64,
        matching_share: agreement.matching_share(),
        matching_from_start: agreement.matching_from_start as i64,
        longest_run: agreement.longest_run as i64,
    }
}

/// Reads the siblings axis: compares a set of files of one kind, where they
/// match and where they differ.
///
/// Every file -Path or -LiteralPath names, or a directory's walk finds, is
/// one file of the set, decoded the way a scan decodes a file, and files
/// piped in join the one set. A binary file, one with a NUL byte, is named in
/// an error and left out of the set. By position, the default, at each byte
/// offset, line number and significant token number, and by each token's
/// kind, the report counts the positions in two files or more, how many of
/// those match in every file with the position and how many differ, the
/// positions from the start where every file matches, and the longest run of
/// matching positions. The whole set reads the same at every grain; -Grain
/// Super adds each supertoken of the first file read over its tile, the
/// supertoken and the bytes back to the one before it: its token positions
/// compared by text and by kind, the last tile also reading the positions
/// past the first file's last token.
///
/// -By Content pairs each file's lines, significant tokens and supertokens
/// with the first file's, in order and as many as possible, two units pairing
/// where their text is the same apart from digits, and writes a
/// Trex.PairedSiblingsReport that compares the set at each kind of unit: a
/// unit of the first file is a position in every file with a unit paired with
/// it, and an unpaired unit of another file a position of that file alone.
/// The supertokens pair first, and the tokens then within each run of paired
/// supertokens and each stretch between two; -Exact pairs the tokens over the
/// whole streams instead, as many as any pairing in order gives. -Grain Super
/// adds each supertoken of the first file over its tile, its lines and its
/// tokens compared.
///
/// # Examples
/// Measure-TrexSiblings -Path ./runs/run1.log, ./runs/run2.log
/// (Measure-TrexSiblings -Path ./runs/*.log).Lines
/// (Measure-TrexSiblings -Path ./runs/*.log -Grain Super).Supertokens
/// (Measure-TrexSiblings -Path ./conf/*.conf -By Content).Lines
#[cmdlet(verb = "Measure", noun = "TrexSiblings", alias = "Measure-TxSiblings", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexsiblings", default_parameter_set = "Path", output = ["Trex.SiblingsReport", "Trex.PairedSiblingsReport"])]
#[derive(Default)]
pub struct MeasureTrexSiblings {
    /// The files, or directories whose files, make the set; wildcards
    /// expand.
    #[param(mandatory, position = 0, set = "Path", value_from_pipeline, supports_wildcards)]
    pub path: Vec<String>,
    /// The files or directories, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// The stream read: Byte when absent, Token, or Super, which adds each
    /// supertoken of the first file read over its tile.
    #[param]
    pub grain: Option<crate::axes::TrexGrain>,
    /// How the files are compared: Position when absent, or Content, which
    /// pairs each file's units with the first file's and writes a
    /// Trex.PairedSiblingsReport.
    #[param]
    pub by: Option<SiblingComparison>,
    /// With -By Content, pairs the tokens over the whole streams, as many as
    /// any pairing in order gives, in place of within the paired supertokens.
    #[param]
    pub exact: bool,
    /// At the Super grain, the units read: when absent, Line where
    /// detection reads the input as a log, Sentence where it reads prose and
    /// Role otherwise; Role, the role cut's;
    /// Line, Sentence, Clause, Paragraph or Document, the text's; Record, the
    /// records of the cut detection reads the input through; or Partition,
    /// the units -Partition gives.
    #[param]
    pub layer: Option<crate::axes::TrexLayer>,
    /// The marks a sentence or a clause ends at: NoLowercase when absent.
    #[param]
    pub sentence_marks: Option<crate::axes::TrexSentenceMarks>,
    /// Whether a line end ends a sentence or a clause: NoLowercase when
    /// absent.
    #[param]
    pub line_ends: Option<crate::axes::TrexLineEnds>,
    /// The marks a clause ends at beside its sentence's end: Every when
    /// absent.
    #[param]
    pub clause_marks: Option<crate::axes::TrexClauseMarks>,
    /// The caller's own units at the Super grain, each unit's start and end
    /// in turn, in the input's offsets.
    #[param]
    pub partition: Option<Vec<i64>>,
    /// Each input read so far: its name and its text.
    read: Vec<(String, String)>,
}

impl Cmdlet for MeasureTrexSiblings {
    fn begin(&mut self, _ps: &Pipeline<'_>) -> PsResult<()> {
        if self.exact && self.by != Some(SiblingComparison::Content) {
            return Err(arg_err("TrexSiblingsExact", "-Exact pairs the tokens by content over the whole streams; give -By Content"));
        }
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let (given, literal) = if self.literal_path.is_empty() { (&self.path, false) } else { (&self.literal_path, true) };
        let mut walk = crate::matching::files_of(ps, given, literal, &trex::files::WalkOptions::default())?;
        while let Some(source) = crate::matching::next_file(ps, &mut walk)? {
            if ps.stopping() {
                return Ok(());
            }
            if source == trex::files::Source::Stdin {
                continue;
            }
            match crate::matching::read_text(&source, false) {
                Ok(Some(text)) => self.read.push((source.name(), text)),
                Ok(None) => ps.write_error(&PsError::new(
                    ErrorCategory::InvalidData,
                    "TrexSiblingsBinary",
                    format!("{} holds a NUL byte and is binary; siblings compares text files", source.name()),
                ))?,
                Err(e) => ps.write_error(&crate::common::going_on(e))?,
            }
        }
        Ok(())
    }

    fn end(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        if self.read.len() < 2 {
            return Err(arg_err(
                "TrexSiblings",
                format!("{} file(s) were read; give two files or more", self.read.len()),
            ));
        }
        let grain = match self.grain {
            Some(g) => g,
            None => crate::axes::TrexGrain::Byte,
        };
        let at = match grain {
            crate::axes::TrexGrain::Byte => trex::ast::Grain::Byte,
            crate::axes::TrexGrain::Token => trex::ast::Grain::Token,
            crate::axes::TrexGrain::Super => trex::ast::Grain::Super,
        };
        // The first file's text: its offsets count UTF-16 code units, and a
        // partition is given in them.
        let first = self.read.first().map_or("", |named| named.1.as_str());
        let shown = crate::axes::Shown { bytes: first.as_bytes(), unit: crate::common::OffsetUnit::Utf16 };
        let layered =
            crate::axes::unit_layer(grain, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), shown)?;
        let views: Vec<&[u8]> = self.read.iter().map(|(_, text)| text.as_bytes()).collect();
        if self.by == Some(SiblingComparison::Content) {
            // Pairing reads each file's own units, so the layer is one cut
            // from each file's bytes: the role cut or a text layer.
            let layer = match &layered {
                trex::supertoken::UnitLayer::Role => None,
                trex::supertoken::UnitLayer::Text(layer) => Some(*layer),
                _ => {
                    return Err(arg_err(
                        "TrexSiblingsLayer",
                        "-By Content pairs each file's own units, and a partition or a lens's records are units of the first file alone; name a text layer, or compare them by position",
                    ));
                }
            };
            let pairing = if self.exact { trex::siblings::TokenPairing::Exact } else { trex::siblings::TokenPairing::TopDown };
            let read = trex::siblings::read_paired_layered(&views, at, pairing, layer);
            let units: Vec<trex::supertoken::SuperToken> = read.tiles.iter().map(|tile| tile.unit.clone()).collect();
            let every: Vec<usize> = (0..units.len()).collect();
            let tiles = crate::axes::frames_at(shown, &units, &every, |k, offset, text| -> PsResult<TrexPairedSiblingsSupertoken> {
                Ok(TrexPairedSiblingsSupertoken {
                    offset,
                    text,
                    lines: sibling_agreement(&read.tiles[k].lines).into_ps()?,
                    tokens: sibling_agreement(&read.tiles[k].tokens).into_ps()?,
                })
            })
            .into_iter()
            .collect::<PsResult<Vec<_>>>()?;
            return ps.write(TrexPairedSiblingsReport {
                paths: self.read.iter().map(|(name, _)| name.clone()).collect(),
                siblings: read.siblings as i64,
                pairing: read.pairing.name().to_string(),
                lines: sibling_agreement(&read.lines).into_ps()?,
                tokens: sibling_agreement(&read.tokens).into_ps()?,
                supertokens: sibling_agreement(&read.supertokens).into_ps()?,
                grain,
                layer: crate::axes::layer_named(grain, &layered),
                tiles,
            });
        }
        let read = trex::siblings::read_layered(&views, at, &layered);
        let mut supertokens = Vec::new();
        if !read.supertokens.is_empty() {
            let units: Vec<trex::supertoken::SuperToken> = read.supertokens.iter().map(|s| s.unit.clone()).collect();
            let every: Vec<usize> = (0..units.len()).collect();
            supertokens = crate::axes::frames_at(shown, &units, &every, |k, offset, text| -> PsResult<TrexSiblingsSupertoken> {
                Ok(TrexSiblingsSupertoken {
                    offset,
                    text,
                    tokens: sibling_agreement(&read.supertokens[k].tokens).into_ps()?,
                    kinds: sibling_agreement(&read.supertokens[k].kinds).into_ps()?,
                })
            })
            .into_iter()
            .collect::<PsResult<Vec<_>>>()?;
        }
        ps.write(TrexSiblingsReport {
            paths: self.read.iter().map(|(name, _)| name.clone()).collect(),
            siblings: read.siblings as i64,
            bytes: sibling_agreement(&read.bytes).into_ps()?,
            lines: sibling_agreement(&read.lines).into_ps()?,
            tokens: sibling_agreement(&read.tokens).into_ps()?,
            kinds: sibling_agreement(&read.kinds).into_ps()?,
            grain,
            layer: crate::axes::layer_named(grain, &layered),
            supertokens,
        })
    }
}

impl Cmdlet for MeasureTrexOrbit {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let name = match &self.group {
            Some(g) => g.trim().to_string(),
            None => "shape".to_string(),
        };
        let group = group_of(&name)?;
        self.orbit = Some((name, group));
        self.shapes = Some(atoms_for(ps, &self.library)?);
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let Some(shapes) = &self.shapes else {
            return Err(arg_err("TrexNoAtoms", "the atoms were not read"));
        };
        each_given(ps, crate::remembered::Handed::of(&self.input_object, &self.piped_line),&self.input, &self.path, &self.literal_path, |input| {
            ps.write(self.report(input, shapes)?)
        })
    }
}

/// One token's shape reading.
#[psclass(name = "Trex.ShapeFrame", show = "{Text} at {Offset}")]
#[derive(Clone, Default)]
pub struct TrexShapeFrame {
    /// Where the token starts, in UTF-16 code units.
    pub offset: i64,
    /// The token's text.
    pub text: String,
    /// The token's shape class: its kind and silhouette as one number, equal
    /// for tokens of one shape.
    pub class: u32,
    /// The period, in tokens, at which the shapes around the token repeat;
    /// 0 where they do not.
    pub period: i32,
    /// How strongly the shapes repeat at that period, from 0 to 1: the share
    /// of the tokens in the window behind the token whose shape equals the
    /// shape one period before. A run whose strength reaches
    /// -TemplateStrength is a region.
    pub period_strength: f32,
    /// How new the run of shapes ending here is, from 0 to 1, 1 for its
    /// first sighting.
    pub novelty: f32,
}

/// A run of tokens whose shapes repeat at one period: a table, a list of
/// records, a template filled in again and again.
#[psclass(name = "Trex.ShapeRegion", show = "at {Offset}, {Length} long, period {Period}")]
#[derive(Clone, Default)]
pub struct TrexShapeRegion {
    /// Where the run starts, in UTF-16 code units.
    pub offset: i64,
    /// How many UTF-16 code units it spans.
    pub length: i64,
    /// The period at which its shapes repeat, in tokens.
    pub period: i32,
}

/// The shape axis over one input: the template its tokens repeat, where
/// that repetition holds, and where it breaks.
#[psclass(name = "Trex.ShapeReport")]
#[derive(Clone, Default)]
pub struct TrexShapeReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length in UTF-16 code units.
    pub length: i64,
    /// The group under which the token shapes were read, empty for the
    /// lexer's own.
    pub group: String,
    /// How many tokens the axis read, whitespace left out.
    pub tokens: i64,
    /// The period of the strongest repetition, in tokens; 0 where nothing
    /// repeats.
    pub dominant_period: i32,
    /// How strongly the dominant period repeats, from 0 to 1.
    pub dominant_strength: f32,
    /// The runs whose shapes repeat with a strength of at least
    /// -TemplateStrength, 0.6 by default, each ending at the last token that
    /// repeats the kind one period before it.
    pub regions: Vec<TrexShapeRegion>,
    /// Where the silhouette breaks, in UTF-16 code units.
    pub change_points: Vec<i64>,
    /// Every token's frame, with -Detail.
    pub frames: Vec<TrexShapeFrame>,
    /// The stream read: Token, Byte or Super for the supertokens.
    pub grain: crate::axes::TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it;
    /// empty at another grain.
    pub layer: String,
    /// Each supertoken's shape classes over its tile, with -Grain Super.
    pub supertokens: Vec<TrexShapeSupertoken>,
}

/// One supertoken's shape, read over its tile: the supertoken and the bytes
/// back to the one before it.
#[psclass(name = "Trex.ShapeSupertoken", show = "{Text} at {Offset}")]
#[derive(Clone, Default)]
pub struct TrexShapeSupertoken {
    /// Where the supertoken starts, in UTF-16 code units.
    pub offset: i64,
    /// The supertoken's text.
    pub text: String,
    /// The shape class of each of the tile's tokens, whitespace left out, in
    /// order: the lexer's own shapes, as a frame's Class gives a token's.
    pub classes: Vec<u32>,
}

/// Reads the shape axis: each token's shape, the period at which the shapes
/// repeat, and the regions that repeat like a table or a list of records.
///
/// A table reads as a region whether or not its columns line up, since the
/// period is of token shapes and not of bytes. -Group reads each token's
/// shape under a symmetry. A region is a run whose period repeats with a
/// strength of at least -TemplateStrength, 0.6 by default. The whole input
/// reads the same at every grain; -Grain Super adds each supertoken's shape
/// classes over its tile, the supertoken and the bytes back to the one before
/// it.
///
/// # Examples
/// Measure-TrexShape "id=1 ok`nid=2 ok`nid=3 fail"
/// Measure-TrexShape -Path ./data.csv | Select-Object DominantPeriod, Regions
/// Measure-TrexShape -Path ./data.csv -TemplateStrength 0.9 | Select-Object -ExpandProperty Regions
/// (Measure-TrexShape -Path ./data.csv -Grain Super).Supertokens | Select-Object Text, Classes
#[cmdlet(verb = "Measure", noun = "TrexShape", alias = "Measure-TxShape", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexshape", default_parameter_set = "Piped", output = ["Trex.ShapeReport"])]
#[derive(Default)]
pub struct MeasureTrexShape {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from: its text is not copied, and without -Group the axis reads the
    /// field the input keeps and keeps the one it makes. Each input piped in
    /// is read on its own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// The symmetry under which each token's shape is read; the lexer's own
    /// shape when absent.
    #[param]
    pub group: Option<String>,
    /// Adds every token's frame to the report.
    #[param]
    pub detail: bool,
    /// How strongly a run's period must repeat for it to be a region, from 0
    /// to 1: 0.6 when absent.
    #[param]
    pub template_strength: Option<f32>,
    /// The stream read: Token when absent, Byte, or Super, which adds each
    /// supertoken's shape classes over its tile.
    #[param]
    pub grain: Option<crate::axes::TrexGrain>,
    /// At the Super grain, the units read: when absent, Line where
    /// detection reads the input as a log, Sentence where it reads prose and
    /// Role otherwise; Role, the role cut's;
    /// Line, Sentence, Clause, Paragraph or Document, the text's; Record, the
    /// records of the cut detection reads the input through; or Partition,
    /// the units -Partition gives.
    #[param]
    pub layer: Option<crate::axes::TrexLayer>,
    /// The marks a sentence or a clause ends at: NoLowercase when absent.
    #[param]
    pub sentence_marks: Option<crate::axes::TrexSentenceMarks>,
    /// Whether a line end ends a sentence or a clause: NoLowercase when
    /// absent.
    #[param]
    pub line_ends: Option<crate::axes::TrexLineEnds>,
    /// The marks a clause ends at beside its sentence's end: Every when
    /// absent.
    #[param]
    pub clause_marks: Option<crate::axes::TrexClauseMarks>,
    /// The caller's own units at the Super grain, each unit's start and end
    /// in turn, in the input's offsets.
    #[param]
    pub partition: Option<Vec<i64>>,
    /// The atoms that decide the lex, in place of the session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    shapes: Option<trex::ShapeSet>,
    orbit: Option<(String, trex::orbit::OrbitGroup)>,
}

impl MeasureTrexShape {
    fn report(&self, input: Input, shapes: &trex::ShapeSet) -> PsResult<TrexShapeReport> {
        let defaults = trex::shape::ShapeConfig::default();
        let cfg = trex::shape::ShapeConfig {
            template_strength: crate::axes::cut("TemplateStrength", self.template_strength, defaults.template_strength)?,
            ..defaults
        };
        let shown = input.text.shown();
        let bytes = shown.bytes;
        // The lexer's own shapes with no atom declared are read from the field
        // a Trex.Input keeps, or from the bytes; a symmetry group and declared
        // atoms lex here.
        let (toks, f) = match (&self.orbit, shapes.is_empty()) {
            (None, true) => crate::axes::field_over(&input, bytes, |whole| trex::shape::analyze_in(whole, &cfg), |toks| {
                trex::shape::analyze_across_cores_with(toks, bytes, &cfg)
            }),
            (Some((_, g)), _) => {
                let toks = lexed(bytes, shapes, true);
                let f = trex::shape::analyze_over_with(&toks, bytes, *g, &cfg);
                (std::sync::Arc::new(toks), std::sync::Arc::new(f))
            }
            (None, false) => {
                let toks = lexed(bytes, shapes, true);
                let f = trex::shape::analyze_with(&toks, bytes, &cfg);
                (std::sync::Arc::new(toks), std::sync::Arc::new(f))
            }
        };
        let toks = toks.as_slice();
        let dominant = f
            .frames
            .iter()
            .filter(|r| r.period > 0)
            .max_by(|a, b| a.period_strength.total_cmp(&b.period_strength))
            .map(|r| (i32::from(r.period), r.period_strength));
        let (dominant_period, dominant_strength) = dominant.unwrap_or((0, 0.0));
        let regions = f.shape_regions(toks);
        let region_ends: Vec<usize> = regions.iter().flat_map(|&(s, e, _)| [s, e]).collect();
        let region_offsets = offsets_in(shown, &region_ends);
        let frame = |i: usize, offset: i64, text: String| {
            let r = &f.frames[i];
            TrexShapeFrame {
                offset,
                text,
                class: r.class,
                period: i32::from(r.period),
                period_strength: r.period_strength,
                novelty: r.novelty,
            }
        };
        let all: Vec<usize> = if self.detail { (0..f.frames.len()).collect() } else { Vec::new() };
        let grain = self.grain.unwrap_or(crate::axes::TrexGrain::Token);
        let layered =
            crate::axes::unit_layer(grain, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), shown)?;
        let mut supertokens = Vec::new();
        if grain == crate::axes::TrexGrain::Super {
            // Each supertoken with its tokens' shape classes over its tile.
            let full = lexed(bytes, shapes, false);
            let units = layered.units(&full, bytes);
            let tiles: Vec<trex::profile::ShapeProfile> = trex::profile::fold_tiles_across_cores(&units, &full, bytes.len(), &trex::profile::AxisCtx::new(bytes));
            let every: Vec<usize> = (0..units.len()).collect();
            supertokens = frames_at(shown, &units, &every, |k, offset, text| TrexShapeSupertoken { offset, text, classes: tiles[k].silhouette.clone() });
        }
        Ok(TrexShapeReport {
            length: input.length(),
            path: input.path,
            group: match &self.orbit {
                Some((name, _)) => name.clone(),
                None => String::new(),
            },
            tokens: f.n_tokens as i64,
            dominant_period,
            dominant_strength,
            regions: regions
                .iter()
                .enumerate()
                .map(|(k, &(_, _, period))| TrexShapeRegion {
                    offset: region_offsets[2 * k],
                    length: region_offsets[2 * k + 1] - region_offsets[2 * k],
                    period: i32::from(period),
                })
                .collect(),
            change_points: offsets_in(shown, &f.boundaries),
            frames: frames_at(shown, toks, &all, frame),
            grain,
            layer: crate::axes::layer_named(grain, &layered),
            supertokens,
        })
    }
}

impl Cmdlet for MeasureTrexShape {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        self.orbit = match &self.group {
            Some(g) => Some((g.trim().to_string(), group_of(g)?)),
            None => None,
        };
        self.shapes = Some(atoms_for(ps, &self.library)?);
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let Some(shapes) = &self.shapes else {
            return Err(arg_err("TrexNoAtoms", "the atoms were not read"));
        };
        each_given(ps, crate::remembered::Handed::of(&self.input_object, &self.piped_line),&self.input, &self.path, &self.literal_path, |input| {
            ps.write(self.report(input, shapes)?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A run between cuts covers the input end to end, the first from the
    /// start and the last to the end.
    #[test]
    fn segments_between_cuts_cover_the_input() {
        let bytes = b"ab 12";
        let segs = segments_between(Shown { bytes, unit: OffsetUnit::Utf16 }, &[2, 3]);
        let texts: Vec<&str> = segs.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["ab", " ", "12"]);
        assert_eq!(segs.iter().map(|s| s.length).sum::<i64>(), 5);
    }

    /// A mapped file's bytes are cut where the cuts say and counted in
    /// bytes, a character's bytes among them.
    #[test]
    fn segments_of_a_mapped_file_count_bytes() {
        let bytes = "é 12".as_bytes();
        let segs = segments_between(Shown { bytes, unit: OffsetUnit::Bytes }, &[1, 3]);
        let spans: Vec<(i64, i64)> = segs.iter().map(|s| (s.offset, s.length)).collect();
        assert_eq!(spans, [(0, 1), (1, 2), (3, 2)]);
        assert_eq!(segs[2].text, "12");
    }
}
