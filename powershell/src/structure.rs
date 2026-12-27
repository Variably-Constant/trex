//! The axes of structure: how an input's tokens relate, how its byte
//! statistics change along it, and where its units begin.

use pwrs::prelude::*;

use crate::atoms::{TrexLibrary, atoms_for};
use crate::axes::{Input, Shown, character_spans, each_given, frames_at, lexed, offsets_in, one, text_of};
use crate::common::arg_err;
use crate::recurrence::{TrexSegment, segments_of};

/// The relation an edge between two tokens carries.
#[psenum(name = "Trex.RelationKind")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RelationKind {
    /// From the word heading a bracket group to a token inside it.
    #[default]
    Encloses,
    /// From one operand of a binding punctuation to the other, in order.
    Operator,
    /// From a significant token to the next.
    Adjacent,
}

impl RelationKind {
    fn of(kind: trex::relation::RelationKind) -> Self {
        match kind {
            trex::relation::RelationKind::Encloses => RelationKind::Encloses,
            trex::relation::RelationKind::Operator => RelationKind::Operator,
            trex::relation::RelationKind::Adjacent => RelationKind::Adjacent,
        }
    }
}

/// One token's place in the enclosure tree.
#[psclass(name = "Trex.RelationFrame", show = "{Text} at {Offset}, depth {Depth}")]
#[derive(Clone, Default)]
pub struct TrexRelationFrame {
    /// Where the token starts, in UTF-16 code units.
    pub offset: i64,
    /// The token's text.
    pub text: String,
    /// How many brackets enclose it.
    pub depth: i32,
    /// The heads of the bracket groups enclosing it, outermost first.
    pub enclosure: Vec<String>,
}

/// One directed relation between two tokens.
#[psclass(name = "Trex.RelationEdge", show = "{From} {Kind} {To}")]
#[derive(Clone, Default)]
pub struct TrexRelationEdge {
    /// The relation the edge carries.
    pub kind: RelationKind,
    /// The text of the token it runs from.
    pub from: String,
    /// The text of the token it runs to.
    pub to: String,
    /// Where the token it runs from starts, in UTF-16 code units.
    pub from_offset: i64,
    /// Where the token it runs to starts, in UTF-16 code units.
    pub to_offset: i64,
}

/// One reuse: a later occurrence of repeated content joined to the earlier.
#[psclass(name = "Trex.RelationChord", show = "{From} to {To}")]
#[derive(Clone, Default)]
pub struct TrexRelationChord {
    /// The earlier occurrence's text.
    pub from: String,
    /// The later occurrence's text.
    pub to: String,
    /// The later occurrence's depth less the earlier's: positive where the
    /// reuse is deeper.
    pub residual: i32,
    /// Where the earlier occurrence starts, in UTF-16 code units.
    pub from_offset: i64,
    /// Where the later occurrence starts, in UTF-16 code units.
    pub to_offset: i64,
}

/// The relation axis over one input: the graph its brackets, operators,
/// adjacency and reuse make, read as a tree with loops.
#[psclass(name = "Trex.RelationReport")]
#[derive(Clone, Default)]
pub struct TrexRelationReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length in UTF-16 code units.
    pub length: i64,
    /// How many tokens the lexer read, whitespace included.
    pub tokens: i64,
    /// The deepest nesting of brackets.
    pub max_depth: i32,
    /// How many tokens are inside at least one bracket group.
    pub nesting_load: i64,
    /// The edges from a bracket group's head to the tokens inside it.
    pub encloses: i64,
    /// The edges between the operands of a binding punctuation.
    pub operators: i64,
    /// The edges from each significant token to the next.
    pub adjacencies: i64,
    /// The reuses: later occurrences of repeated content joined to the
    /// earlier.
    pub reuse_chords: i64,
    /// The reuses whose two occurrences are at different depths.
    pub scope_crossing_chords: i64,
    /// The reuses' depth differences summed without sign: 0 for a tree, and
    /// positive once a reuse crosses a scope.
    pub holonomy: i64,
    /// The same sum with its sign: positive where reuse flows inward,
    /// negative outward, 0 where the two cancel.
    pub net_holonomy: i64,
    /// The brackets in the input, opens and closes, as the boundary reading
    /// counts them.
    pub boundary_events: i64,
    /// The balanced bracket groups.
    pub bulk_nodes: i64,
    /// What the brackets alone do not determine: the reuses.
    pub holographic_defect: i64,
    /// Whether every bracket is balanced, so that the brackets alone
    /// determine the nesting.
    pub boundary_closed: bool,
    /// The enclosure edges rebuilt from the brackets alone.
    pub rebuilt_edges: i64,
    /// The most negative edge curvature: the sharpest bottleneck, 0 for a
    /// graph with no edges.
    pub min_ricci: i32,
    /// The mean edge curvature.
    pub mean_ricci: f32,
    /// The edges of negative curvature: the bottlenecks.
    pub bridges: i64,
    /// The tokens that take part in at least one relation.
    pub nodes: i64,
    /// The relation graph's undirected edges.
    pub graph_edges: i64,
    /// Its connected components.
    pub components: i64,
    /// Its independent loops: edges less nodes plus components.
    pub cycle_rank: i64,
    /// Its Euler characteristic: nodes less edges.
    pub euler: i64,
    /// The longest run of tokens a single reuse joins in one step; 0 where
    /// nothing is reused.
    pub max_shortcut: i64,
    /// The most relation edges crossing any boundary between two tokens.
    pub peak_entanglement: i64,
    /// The fewest relation edges crossing a boundary between two tokens;
    /// `$null` where the input has no boundary inside it.
    pub minimal_cut: PsObject,
    /// That boundary's offset, in UTF-16 code units: the start of the token
    /// after it; `$null` with MinimalCut.
    pub minimal_cut_offset: PsObject,
    /// The input's alpha-equivalence form, with -Canonical: the first word
    /// inside each `[` is a binder written `#`, a later use of it `^k` for
    /// the binder k scopes out, a name bound nowhere is kept, and the tokens
    /// are joined by spaces.
    pub canonical: String,
    /// Every relation edge, with -Detail.
    pub edges: Vec<TrexRelationEdge>,
    /// Every reuse, with -Detail.
    pub chords: Vec<TrexRelationChord>,
    /// The frame of every token inside a bracket group, with -Detail.
    pub frames: Vec<TrexRelationFrame>,
    /// The numbers that name a length, an offset or a count elsewhere in the
    /// input, a Trex.ReferenceReport, with -References; `$null` without it.
    pub references: PsObject,
    /// The stream read: Token, Byte or Super for the supertokens.
    pub grain: crate::axes::TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it;
    /// empty at another grain.
    pub layer: String,
    /// Each supertoken's references over its tile, with -Grain Super and
    /// -References.
    pub supertokens: Vec<TrexReferenceSupertoken>,
}

/// One supertoken's references, read over its tile: the supertoken and the
/// bytes back to the one before it.
#[psclass(name = "Trex.ReferenceSupertoken", show = "{Text} at {Offset}, {Numbers} numbers")]
#[derive(Clone, Default)]
pub struct TrexReferenceSupertoken {
    /// Where the supertoken starts, in UTF-16 code units.
    pub offset: i64,
    /// The supertoken's text.
    pub text: String,
    /// The tile's runs of digits read as whole numbers: the length claims
    /// made.
    pub numbers: i64,
    /// The length claims matched.
    pub lengths: i64,
    /// The offset claims matched.
    pub offsets: i64,
    /// The count claims matched.
    pub counts: i64,
    /// The length claims whose end is where the next record's digits start.
    pub links: i64,
}

/// One chain of records written with their lengths before them.
#[psclass(name = "Trex.ReferenceChain", show = "{Records} records at {Offset}")]
#[derive(Clone, Default)]
pub struct TrexReferenceChain {
    /// Where its first record starts, in UTF-16 code units.
    pub offset: i64,
    /// How many records it has.
    pub records: i64,
}

/// The numbers of an input that name a length, an offset or a count
/// elsewhere in it, each kind beside what chance alone matches, and the
/// chains of records their lengths make.
#[psclass(name = "Trex.ReferenceReport", show = "{Numbers} numbers, {Lengths} lengths matched, {Links} links")]
#[derive(Clone, Default)]
pub struct TrexReferenceReport {
    /// Runs of digits read as whole numbers: the length claims made.
    pub numbers: i64,
    /// Length claims matched: a token starts or ends at the byte the length
    /// names, or the input ends there.
    pub lengths: i64,
    /// The length claims chance alone would match.
    pub lengths_by_chance: f64,
    /// Offset claims made: values that name a byte inside the input.
    pub offsets_made: i64,
    /// Offset claims matched: a token starts at the byte the value names.
    pub offsets: i64,
    /// The offset claims chance alone would match.
    pub offsets_by_chance: f64,
    /// Length claims whose end is where the next record's digits start.
    pub links: i64,
    /// Count claims matched: the chain after the number has as many records
    /// as its value.
    pub counts: i64,
    /// The records of the longest chain a number starts.
    pub longest: i64,
    /// Each chain of two records or more, in order.
    pub chains: Vec<TrexReferenceChain>,
}

/// The module's reading of an input's references, its offsets in the units
/// `shown` counts.
fn reference_report(shown: Shown<'_>, refs: &trex::selfref::SelfRefField) -> TrexReferenceReport {
    let p = refs.profile();
    let chains = refs.chains();
    let starts: Vec<usize> = chains.iter().map(|&(start, _)| start).collect();
    let offsets = offsets_in(shown, &starts);
    TrexReferenceReport {
        numbers: p.numbers as i64,
        lengths: p.lengths as i64,
        lengths_by_chance: p.numbers as f64 * refs.boundary_share(),
        offsets_made: p.offsets_made as i64,
        offsets: p.offsets as i64,
        offsets_by_chance: p.offsets_made as f64 * refs.start_share(),
        links: p.links as i64,
        counts: p.counts as i64,
        longest: p.longest as i64,
        chains: offsets.into_iter().zip(&chains).map(|(offset, &(_, records))| TrexReferenceChain { offset, records: records as i64 }).collect(),
    }
}

/// Reads the relation axis: the graph an input's brackets, binding
/// punctuation, adjacency and repeated content make, and what that graph's
/// tree and its loops measure.
///
/// A reuse joins a later occurrence of repeated content to the earlier, and
/// its depth difference is its holonomy: a tree has none, and a name bound
/// outside and used deeper has some. The curvature, topology, geodesic and
/// entanglement readings are of the same graph. -Canonical adds the input's
/// alpha-equivalence form, which reads alike for two texts that differ only
/// in the names their brackets bind. -References with -Grain Super adds each
/// supertoken's references over its tile, the supertoken and the bytes back
/// to the one before it.
///
/// # Examples
/// Measure-TrexRelation 'let x = f(y); g(x, [z (z)])'
/// Measure-TrexRelation -Path ./main.rs | Select-Object MaxDepth, Holonomy, CycleRank
/// Measure-TrexRelation '[ x ( x ) ]' -Canonical | Select-Object -ExpandProperty Canonical
/// (Measure-TrexRelation -Path ./dump.resp -References).References
/// (Measure-TrexRelation -Path ./dump.resp -References -Grain Super).Supertokens | Where-Object Lengths -gt 0
#[cmdlet(verb = "Measure", noun = "TrexRelation", alias = "Measure-TxRelation", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexrelation", default_parameter_set = "Piped", output = ["Trex.RelationReport"])]
#[derive(Default)]
pub struct MeasureTrexRelation {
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
    /// Adds the input's alpha-equivalence form.
    #[param]
    pub canonical: bool,
    /// Adds every edge, every reuse and every nested token's frame.
    #[param]
    pub detail: bool,
    /// Adds the numbers that name a length, an offset or a count elsewhere
    /// in the input, each kind beside what chance alone matches, and the
    /// chains of records their lengths make.
    #[param]
    pub references: bool,
    /// The stream read: Token when absent, Byte, or Super, which with
    /// -References adds each supertoken's references over its tile.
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
}

impl MeasureTrexRelation {
    fn report(&self, input: Input, shapes: &trex::ShapeSet) -> PsResult<TrexRelationReport> {
        use crate::axes::TrexGrain;
        let grain = self.grain.unwrap_or(TrexGrain::Token);
        if grain == TrexGrain::Super && !self.references {
            return Err(arg_err("TrexRelationGrain", "-Grain Super reads each supertoken's references; add -References"));
        }
        let shown = input.text.shown();
        let bytes = shown.bytes;
        let layered =
            crate::axes::unit_layer(grain, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), shown)?;
        let (report, field, refs, supers, canonical) = {
            // A Trex.Input keeps its lex and what is read from it, unless
            // declared atoms decide the lex.
            let whole = input.kept().filter(|_| shapes.is_empty()).map(|kept| kept.whole());
            let read = whole.as_ref().map(|whole| whole.read());
            let own = if read.is_some() { Vec::new() } else { lexed(bytes, shapes, false) };
            let toks = || match &read {
                Some(read) => read.tokens(),
                None => own.as_slice(),
            };
            let report = match &read {
                Some(read) => *read.relation_report(),
                None => trex::relation::report(toks(), bytes),
            };
            // The edges, reuses and frames are read from the field.
            let field = self.detail.then(|| match &read {
                Some(read) => std::sync::Arc::clone(read.relation_field()),
                None => std::sync::Arc::new(trex::relation::analyze_across_cores(toks(), bytes)),
            });
            let refs = self.references.then(|| match &read {
                Some(read) => std::sync::Arc::clone(read.references_field()),
                None => std::sync::Arc::new(trex::selfref::analyze(toks(), bytes)),
            });
            // Each supertoken with its references over its tile.
            let supers = match (&refs, grain) {
                (Some(refs), TrexGrain::Super) => {
                    let units = layered.units(toks(), bytes);
                    let ctx = trex::profile::AxisCtx { selfref: Some(&**refs), ..trex::profile::AxisCtx::new(bytes) };
                    let tiles: Vec<trex::selfref::SelfRefProfile> = trex::profile::fold_tiles_across_cores(&units, toks(), bytes.len(), &ctx);
                    Some((units, tiles))
                }
                _ => None,
            };
            let canonical = if self.canonical { trex::gauge::canonicalize(toks(), bytes) } else { String::new() };
            (report, field, refs, supers, canonical)
        };
        let (minimal_cut, minimal_cut_offset) = match report.minimal_cut {
            Some(cut) => ((cut.crossings as i64).into_ps()?, offsets_in(shown, &[cut.start])[0].into_ps()?),
            None => (PsObject::default(), PsObject::default()),
        };

        let (mut edges, mut chords, mut frames) = (Vec::new(), Vec::new(), Vec::new());
        if let Some(f) = &field {
            let starts: Vec<usize> = f.spans.iter().map(|&(s, _)| s).collect();
            let offsets = offsets_in(shown, &starts);
            let word = |i: usize| text_of(bytes, f.spans[i]);
            for e in &f.edges {
                edges.push(TrexRelationEdge {
                    kind: RelationKind::of(e.kind),
                    from: word(e.from),
                    to: word(e.to),
                    from_offset: offsets[e.from],
                    to_offset: offsets[e.to],
                });
            }
            for c in &f.chords {
                chords.push(TrexRelationChord {
                    from: word(c.from),
                    to: word(c.to),
                    residual: c.residual,
                    from_offset: offsets[c.from],
                    to_offset: offsets[c.to],
                });
            }
            let nested: Vec<usize> = (0..f.frames.len()).filter(|&i| f.frames[i].depth > 0).collect();
            frames = frames_at(shown, &f.spans, &nested, |i, offset, text| TrexRelationFrame {
                offset,
                text,
                depth: i32::from(f.frames[i].depth),
                enclosure: f.frames[i].enclosure.iter().map(|&head| word(head)).collect(),
            });
        }

        let mut supertokens = Vec::new();
        if let Some((units, tiles)) = &supers {
            let every: Vec<usize> = (0..units.len()).collect();
            supertokens = frames_at(shown, units, &every, |k, offset, text| {
                let p = &tiles[k];
                TrexReferenceSupertoken {
                    offset,
                    text,
                    numbers: p.numbers as i64,
                    lengths: p.lengths as i64,
                    offsets: p.offsets as i64,
                    counts: p.counts as i64,
                    links: p.links as i64,
                }
            });
        }
        let references = refs.map(|refs| reference_report(shown, &refs));
        Ok(TrexRelationReport {
            length: input.length(),
            path: input.path,
            tokens: report.tokens as i64,
            max_depth: i32::from(report.max_depth),
            nesting_load: report.nesting_load as i64,
            encloses: report.encloses as i64,
            operators: report.operators as i64,
            adjacencies: report.adjacencies as i64,
            reuse_chords: report.reuse_chords as i64,
            scope_crossing_chords: report.scope_crossing_chords as i64,
            holonomy: i64::from(report.holonomy),
            net_holonomy: i64::from(report.net_holonomy),
            boundary_events: report.boundary_events as i64,
            bulk_nodes: report.bulk_nodes as i64,
            holographic_defect: report.reuse_chords as i64,
            boundary_closed: report.boundary_closed,
            rebuilt_edges: report.rebuilt_edges as i64,
            min_ricci: report.min_ricci,
            mean_ricci: report.mean_ricci,
            bridges: report.bridges as i64,
            nodes: report.topology.nodes as i64,
            graph_edges: report.topology.edges as i64,
            components: report.topology.components as i64,
            cycle_rank: report.topology.cycle_rank as i64,
            euler: report.topology.euler(),
            max_shortcut: report.max_shortcut as i64,
            peak_entanglement: report.peak_entanglement as i64,
            minimal_cut,
            minimal_cut_offset,
            canonical,
            edges,
            chords,
            frames,
            references: one(references)?,
            grain,
            layer: crate::axes::layer_named(grain, &layered),
            supertokens,
        })
    }
}

impl Cmdlet for MeasureTrexRelation {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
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

/// The texture a stretch of bytes has, by the classes of its bytes.
#[psenum(name = "Trex.Texture")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Texture {
    /// Letters dominate and punctuation is low: prose.
    #[default]
    Prose,
    /// Punctuation and symbols high beside identifiers: code.
    Code,
    /// Single symbols and digits mixed: mathematics.
    Math,
    /// High entropy, allowing for the multi-byte characters it contains, or many
    /// bytes not part of a well-formed UTF-8 character: compressed, packed or
    /// binary data.
    Data,
    /// No class dominates.
    Mixed,
}

impl Texture {
    fn of(t: trex::spectral::Texture) -> Self {
        match t {
            trex::spectral::Texture::Prose => Texture::Prose,
            trex::spectral::Texture::Code => Texture::Code,
            trex::spectral::Texture::Math => Texture::Math,
            trex::spectral::Texture::Data => Texture::Data,
            trex::spectral::Texture::Mixed => Texture::Mixed,
        }
    }
}

/// What a region of an input is, by its texture and by whether its token
/// shapes repeat.
#[psenum(name = "Trex.RegionKind")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RegionKind {
    /// Token shapes that repeat at a strong period: a table or a list of
    /// records, whatever its bytes look like.
    #[default]
    Table,
    /// A high-entropy run: packed, encoded or encrypted bytes.
    Blob,
    /// Prose.
    Prose,
    /// Numbers.
    Numeric,
    /// Code whose shapes do not repeat strongly.
    Code,
    /// No texture dominates.
    Mixed,
}

/// One frame of the spectral reading: the byte statistics of a window.
#[psclass(name = "Trex.SpectralFrame", show = "{Texture} at {Offset}")]
#[derive(Clone, Default)]
pub struct TrexSpectralFrame {
    /// The last byte the frame reads, in UTF-16 code units.
    pub offset: i64,
    /// The window's texture.
    pub texture: Texture,
    /// The window's byte entropy, from 0 to 1.
    pub entropy: f32,
    /// The period at which its bytes repeat, in bytes; 0 where none.
    pub period: i32,
    /// How new its runs of bytes are, from 0 to 1, 1 for a first sighting.
    pub novelty: f32,
    /// The shares of digits, letters, whitespace, punctuation, and control
    /// bytes or bytes not part of a well-formed UTF-8 character, among its
    /// recent bytes, in that order.
    pub mix: Vec<f32>,
}

/// A byte period the spectral reading found, and how strongly it holds.
#[psclass(name = "Trex.SpectralPeriod", show = "{Period} ({Strength})")]
#[derive(Clone, Default)]
pub struct TrexSpectralPeriod {
    /// The period, in bytes.
    pub period: i32,
    /// Its strongest showing, from 0 to 1.
    pub strength: f32,
}

/// A stretch of an input between two change points, with its texture.
#[psclass(name = "Trex.TextureRegion", show = "{Texture} at {Offset}, {Length} long")]
#[derive(Clone, Default)]
pub struct TrexTextureRegion {
    /// Where the stretch starts, in UTF-16 code units.
    pub offset: i64,
    /// How many UTF-16 code units it spans.
    pub length: i64,
    /// Its texture.
    pub texture: Texture,
    /// Its byte entropy, from 0 to 1.
    pub entropy: f32,
    /// The period at which its bytes repeat, in bytes; 0 where none.
    pub period: i32,
    /// How new its runs of bytes are, from 0 to 1.
    pub novelty: f32,
}

/// A region kind as the module writes it, with a table's period in tokens
/// beside it and 0 for every other kind.
pub(crate) fn region_kind(kind: trex::shape::RegionKind) -> (RegionKind, i32) {
    match kind {
        trex::shape::RegionKind::Table(p) => (RegionKind::Table, i32::from(p)),
        trex::shape::RegionKind::Blob => (RegionKind::Blob, 0),
        trex::shape::RegionKind::Prose => (RegionKind::Prose, 0),
        trex::shape::RegionKind::Numeric => (RegionKind::Numeric, 0),
        trex::shape::RegionKind::Code => (RegionKind::Code, 0),
        trex::shape::RegionKind::Mixed => (RegionKind::Mixed, 0),
    }
}

/// A region of an input classified by its texture and its token shapes.
#[psclass(name = "Trex.ClassifiedRegion", show = "{Kind} at {Offset}, {Length} long")]
#[derive(Clone, Default)]
pub struct TrexClassifiedRegion {
    /// Where the region starts, in UTF-16 code units.
    pub offset: i64,
    /// How many UTF-16 code units it spans.
    pub length: i64,
    /// What the region is.
    pub kind: RegionKind,
    /// A table's period in tokens; 0 for every other kind.
    pub period: i32,
}

/// The spectral axis over one input: its byte statistics along its length,
/// where they change, and the texture of each stretch between.
#[psclass(name = "Trex.SpectralReport")]
#[derive(Clone, Default)]
pub struct TrexSpectralReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length in UTF-16 code units.
    pub length: i64,
    /// How many bytes each frame advances.
    pub hop: i64,
    /// Where the byte statistics change, in UTF-16 code units.
    pub change_points: Vec<i64>,
    /// The least byte entropy of any frame, from 0 to 1; `$null` for an
    /// input with no frames.
    pub entropy_minimum: PsObject,
    /// The mean byte entropy over the frames; `$null` for an input with no
    /// frames.
    pub entropy_mean: PsObject,
    /// The greatest byte entropy of any frame; `$null` for an input with no
    /// frames.
    pub entropy_maximum: PsObject,
    /// The distinct byte periods the frames found, strongest first.
    pub periods: Vec<TrexSpectralPeriod>,
    /// The input cut at its change points, each stretch with its texture.
    pub timeline: Vec<TrexTextureRegion>,
    /// The input's regions classified by texture and token shape, with
    /// -Classify.
    pub regions: Vec<TrexClassifiedRegion>,
    /// Every frame, with -Detail.
    pub frames: Vec<TrexSpectralFrame>,
    /// The stream read: Byte, Token or Super for the supertokens.
    pub grain: crate::axes::TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it;
    /// empty at another grain.
    pub layer: String,
    /// Each supertoken's reading over its tile, with -Grain Super.
    pub supertokens: Vec<TrexSpectralSupertoken>,
}

/// One supertoken's texture, read over its tile: the supertoken and the bytes
/// back to the one before it.
#[psclass(name = "Trex.SpectralSupertoken", show = "{Text} at {Offset}, entropy {MeanEntropy}")]
#[derive(Clone, Default)]
pub struct TrexSpectralSupertoken {
    /// Where the supertoken starts, in UTF-16 code units.
    pub offset: i64,
    /// The supertoken's text.
    pub text: String,
    /// The tile's tokens, whitespace left out.
    pub tokens: i64,
    /// The tile's tokens' mean byte entropy, from 0 to 1.
    pub mean_entropy: f32,
    /// The byte period of the tile's token with the strongest one, 0 where
    /// none has one.
    pub period: i32,
    /// That token's period strength.
    pub period_strength: f32,
}

/// Reads the spectral axis: the entropy, byte period, novelty and class mix
/// of an input's bytes along its length, where they change, and the
/// texture of each stretch between, prose, code, mathematics, data or
/// mixed.
///
/// -Classify adds the regions read by texture and by token shape together,
/// so a table whose columns do not line up still reads as a table. A change
/// point is where the byte statistics move past their running mean by more
/// than -CpThreshold mean deviations, 4 by default, or -CpFloor of the mean,
/// 0.05 by default, at least -CpMinGap bytes after the last, 4 by default.
/// The whole input reads the same at every grain; -Grain Super adds each
/// supertoken's reading over its tile, the supertoken and the bytes back to
/// the one before it. The axis reads bytes, so it takes no atoms.
///
/// # Examples
/// Measure-TrexSpectral -Path ./mixed.txt | Select-Object -ExpandProperty Timeline
/// Measure-TrexSpectral -Path ./dump.bin -Classify | Select-Object -ExpandProperty Regions
/// Measure-TrexSpectral -Path ./mixed.txt -CpThreshold 2 | Select-Object -ExpandProperty ChangePoints
/// (Measure-TrexSpectral -Path ./mixed.txt -Grain Super).Supertokens | Sort-Object MeanEntropy -Descending | Select-Object -First 3
#[cmdlet(verb = "Measure", noun = "TrexSpectral", alias = "Measure-TxSpectral", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexspectral", default_parameter_set = "Piped", output = ["Trex.SpectralReport"])]
#[derive(Default)]
pub struct MeasureTrexSpectral {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from: its text is not copied, and the axis reads the field the input
    /// keeps and keeps the one it makes. Each input piped in is read on its
    /// own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// Adds the regions read by texture and token shape together.
    #[param]
    pub classify: bool,
    /// Adds every frame to the report.
    #[param]
    pub detail: bool,
    /// How many mean deviations past the running mean make a change point:
    /// 4 when absent.
    #[param]
    pub cp_threshold: Option<f32>,
    /// The least move, as a fraction of the running mean, that makes a
    /// change point: 0.05 when absent.
    #[param]
    pub cp_floor: Option<f32>,
    /// The bytes between two change points: 4 when absent.
    #[param]
    pub cp_min_gap: Option<u32>,
    /// The stream read: Byte when absent, Token, or Super, which adds each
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
}

impl MeasureTrexSpectral {
    fn report(&self, input: Input) -> PsResult<TrexSpectralReport> {
        use crate::axes::TrexGrain;
        let grain = self.grain.unwrap_or(TrexGrain::Byte);
        let defaults = trex::spectral::SpectralConfig::default();
        let cfg = trex::spectral::SpectralConfig {
            cp_threshold: crate::axes::cut("CpThreshold", self.cp_threshold, defaults.cp_threshold)?,
            cp_floor: crate::axes::cut("CpFloor", self.cp_floor, defaults.cp_floor)?,
            cp_min_gap: self.cp_min_gap.map_or(defaults.cp_min_gap, |g| g as usize),
            ..defaults
        };
        let shown = input.text.shown();
        let bytes = shown.bytes;
        // The field a Trex.Input keeps, or one read from the bytes.
        let f = match input.kept() {
            Some(kept) => trex::spectral::analyze_in(&kept.whole(), &cfg),
            None => trex::spectral::analyze_in(bytes, &cfg),
        };

        let (mut entropy_minimum, mut entropy_mean, mut entropy_maximum) =
            (PsObject::default(), PsObject::default(), PsObject::default());
        if !f.frames.is_empty() {
            let (mut lo, mut hi, mut sum) = (f32::INFINITY, f32::NEG_INFINITY, 0.0f32);
            for r in &f.frames {
                lo = lo.min(r.entropy);
                hi = hi.max(r.entropy);
                sum += r.entropy;
            }
            entropy_minimum = lo.into_ps()?;
            entropy_mean = (sum / f.frames.len() as f32).into_ps()?;
            entropy_maximum = hi.into_ps()?;
        }

        let mut periods: Vec<TrexSpectralPeriod> = Vec::new();
        for r in f.frames.iter().filter(|r| r.period != 0) {
            let period = i32::from(r.period);
            match periods.iter_mut().find(|p| p.period == period) {
                Some(p) => p.strength = p.strength.max(r.period_strength),
                None => periods.push(TrexSpectralPeriod { period, strength: r.period_strength }),
            }
        }
        periods.sort_by(|a, b| b.strength.total_cmp(&a.strength));

        let stretches = trex::spectral::regions(&f);
        let ends: Vec<usize> = stretches.iter().flat_map(|&(s, e, _)| [s, e]).collect();
        let at = offsets_in(shown, &ends);
        let timeline = stretches
            .iter()
            .enumerate()
            .map(|(k, &(s, e, texture))| {
                let sig = f.signature(s, e);
                TrexTextureRegion {
                    offset: at[2 * k],
                    length: at[2 * k + 1] - at[2 * k],
                    texture: Texture::of(texture),
                    entropy: sig.entropy,
                    period: i32::from(sig.period),
                    novelty: sig.novelty,
                }
            })
            .collect();

        let mut regions = Vec::new();
        if self.classify {
            let classified = trex::shape::classified_regions_with(bytes, &cfg);
            let ends: Vec<usize> = classified.iter().flat_map(|&(s, e, _)| [s, e]).collect();
            let at = offsets_in(shown, &ends);
            for (k, &(_, _, kind)) in classified.iter().enumerate() {
                let (kind, period) = region_kind(kind);
                regions.push(TrexClassifiedRegion { offset: at[2 * k], length: at[2 * k + 1] - at[2 * k], kind, period });
            }
        }

        let mut frames = Vec::new();
        if self.detail && !bytes.is_empty() {
            let last: Vec<usize> =
                (0..f.frames.len()).map(|j| ((j + 1) * f.hop).min(f.len).saturating_sub(1)).collect();
            let at = offsets_in(shown, &last);
            for (r, offset) in f.frames.iter().zip(at) {
                frames.push(TrexSpectralFrame {
                    offset,
                    texture: Texture::of(trex::spectral::texture_of(r)),
                    entropy: r.entropy,
                    period: i32::from(r.period),
                    novelty: r.novelty,
                    mix: r.texture_mix().to_vec(),
                });
            }
        }

        let layered =
            crate::axes::unit_layer(grain, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), shown)?;
        let mut supertokens = Vec::new();
        if grain == TrexGrain::Super {
            // Each supertoken with its texture over its tile: the role cut's or
            // the text layer's a Trex.Input keeps, else folded here over the
            // field above.
            let (units, readings) = match input.kept().zip(trex::lattice::Rung::of_layer(&layered)) {
                Some((kept, rung)) => {
                    let whole = kept.whole();
                    let read = whole.read();
                    let units = std::sync::Arc::clone(match rung {
                        trex::lattice::Rung::Text(layer) => read.text_units(layer),
                        _ => read.supertokens(),
                    });
                    let tiles = read.spectral_profiles(rung);
                    let readings: Vec<_> = (0..units.len()).map(|k| tiles.run(k, k + 1)).collect();
                    (units, readings)
                }
                None => {
                    let full = lexed(bytes, &trex::ShapeSet::new(), false);
                    let units = std::sync::Arc::new(layered.units(&full, bytes));
                    let ctx = trex::profile::AxisCtx { spectral: Some(&*f), ..trex::profile::AxisCtx::new(bytes) };
                    let readings: Vec<trex::profile::SpectralProfile> = trex::profile::fold_tiles_across_cores(&units, &full, bytes.len(), &ctx);
                    (units, readings)
                }
            };
            let every: Vec<usize> = (0..readings.len()).collect();
            supertokens = frames_at(shown, &units[..readings.len()], &every, |k, offset, text| {
                let p = &readings[k];
                TrexSpectralSupertoken {
                    offset,
                    text,
                    tokens: i64::from(p.count),
                    mean_entropy: p.mean_entropy(),
                    period: i32::from(p.period),
                    period_strength: p.period_strength,
                }
            });
        }

        Ok(TrexSpectralReport {
            length: input.length(),
            path: input.path,
            hop: f.hop as i64,
            change_points: offsets_in(shown, &f.boundaries),
            entropy_minimum,
            entropy_mean,
            entropy_maximum,
            periods,
            timeline,
            regions,
            frames,
            grain,
            layer: crate::axes::layer_named(grain, &layered),
            supertokens,
        })
    }
}

impl Cmdlet for MeasureTrexSpectral {
    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        each_given(ps, crate::remembered::Handed::of(&self.input_object, &self.piped_line),&self.input, &self.path, &self.literal_path, |input| {
            ps.write(self.report(input)?)
        })
    }
}

/// One byte's seam reading: how uncertain the text is on either side of it.
#[psclass(name = "Trex.SeamFrame", show = "{Text} at {Offset}")]
#[derive(Clone, Default)]
pub struct TrexSeamFrame {
    /// The byte's offset, in UTF-16 code units.
    pub offset: i64,
    /// The character the byte begins, empty for a byte inside a character
    /// written in several.
    pub text: String,
    /// The forward branching entropy at the byte: how uncertain what
    /// follows is, given what precedes.
    pub forward: f32,
    /// The backward branching entropy at the byte: how uncertain what
    /// precedes is, given what follows.
    pub backward: f32,
    /// The seam strength of a cut before the byte, from both readings
    /// together.
    pub boundary: f32,
}

/// One rung's lean: how many of its units lean ahead, where what follows is
/// the harder to predict, behind, where what precedes is, or neither way, how
/// often the lean turns from one unit to the next, and its persistence.
#[psclass(name = "Trex.Lean", show = "{Units} units, persistence {Persistence}")]
#[derive(Clone, Default)]
pub struct TrexLean {
    /// The units read: bytes, or significant tokens.
    pub units: i64,
    /// Units whose forward branching entropy is above the backward one.
    pub ahead: i64,
    /// Units whose backward branching entropy is above the forward one.
    pub behind: i64,
    /// Units whose two entropies are equal.
    pub even: i64,
    /// Adjacent units whose leans differ.
    pub turns: i64,
    /// The turns over what leans drawn on their own with the same shares
    /// would give: under 1 the lean holds for runs, over 1 it alternates;
    /// $null with fewer than two units, or where they lean one way only.
    pub persistence: Option<f64>,
}

/// `lean` as the object PowerShell reads.
fn lean_of(lean: trex::profile::LeanProfile) -> TrexLean {
    TrexLean {
        units: lean.units() as i64,
        ahead: lean.ahead as i64,
        behind: lean.behind as i64,
        even: lean.even as i64,
        turns: lean.turns as i64,
        persistence: lean.persistence(),
    }
}

/// The lean over an input's bytes and over its significant tokens.
#[psclass(name = "Trex.SeamLean", show = "bytes {Bytes}; tokens {Tokens}")]
#[derive(Clone, Default)]
pub struct TrexSeamLean {
    /// The lean over the bytes, each read at itself, a Trex.Lean.
    pub bytes: PsObject,
    /// The lean over the significant tokens, each read at its first byte, a
    /// Trex.Lean.
    pub tokens: PsObject,
}

/// The seam axis over one input: the units it divides into where the text
/// before stops predicting the text after.
#[psclass(name = "Trex.SeamReport")]
#[derive(Clone, Default)]
pub struct TrexSeamReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length in UTF-16 code units.
    pub length: i64,
    /// The longest context over which the entropy was read, in bytes.
    pub order: i32,
    /// The units, in order.
    pub segments: Vec<TrexSegment>,
    /// The lean over the bytes and over the significant tokens, a
    /// Trex.SeamLean, with -Lean; $null without it.
    pub lean: PsObject,
    /// Every byte's frame, with -Detail.
    pub frames: Vec<TrexSeamFrame>,
    /// The stream read: Byte, Token or Super for the supertokens.
    pub grain: crate::axes::TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it;
    /// empty at another grain.
    pub layer: String,
    /// Each supertoken's reading over its tile, with -Grain Super.
    pub supertokens: Vec<TrexSeamSupertoken>,
}

/// One supertoken's seams, read over its tile: the supertoken and the bytes
/// back to the one before it.
#[psclass(name = "Trex.SeamSupertoken", show = "{Text} at {Offset}, {Cuts} cuts")]
#[derive(Clone, Default)]
pub struct TrexSeamSupertoken {
    /// Where the supertoken starts, in UTF-16 code units.
    pub offset: i64,
    /// The supertoken's text.
    pub text: String,
    /// The tile's tokens, whitespace left out.
    pub tokens: i64,
    /// The tile's tokens' mean forward branching entropy.
    pub forward: f32,
    /// The tile's tokens' mean backward branching entropy.
    pub backward: f32,
    /// The tile's tokens that start a segment.
    pub cuts: i64,
    /// The strongest seam before one of the tile's tokens; $null for no
    /// tokens.
    pub strongest: Option<f32>,
}

/// Reads the seam axis: where an input divides into units, found where the
/// text before a point stops predicting the text after it, read in both
/// directions, with no dictionary.
///
/// -English reads with a model of English letter sequences, so even a short
/// string divides where English does not join its letters, and a unit may
/// be cut inside a token the lexer read. A cut needs a seam strength at
/// least -CutThreshold standard deviations above the input's mean, 0.6 by
/// default. -Lean adds the lean over the bytes and over the significant tokens:
/// which side of each unit is the harder to predict, and how often that side
/// turns. The whole input reads the same at every grain; -Grain Super adds
/// each supertoken's reading over its tile, the supertoken and the bytes back
/// to the one before it, from the seams this call reads. The axis reads
/// bytes, so it takes no atoms.
///
/// # Examples
/// Measure-TrexSeam 'thequickbrownfoxjumpsoverthelazydog' -English | Select-Object -ExpandProperty Segments
/// Measure-TrexSeam -Path ./blob.txt -Order 4
/// Measure-TrexSeam -Path ./blob.txt -CutThreshold 1.5 | Select-Object -ExpandProperty Segments
/// (Measure-TrexSeam -Path ./blob.txt -Grain Super).Supertokens | Where-Object Cuts -gt 1
/// (Measure-TrexSeam -Path ./app.log -Lean).Lean.Tokens
#[cmdlet(verb = "Measure", noun = "TrexSeam", alias = "Measure-TxSeam", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexseam", default_parameter_set = "Piped", output = ["Trex.SeamReport"])]
#[derive(Default)]
pub struct MeasureTrexSeam {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from: its text is not copied, and without -English the axis reads the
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
    /// The longest context over which the entropy is read, in bytes: 3 when
    /// absent.
    #[param]
    pub order: Option<u32>,
    /// How many confidence passes to run: one when absent.
    #[param]
    pub passes: Option<u32>,
    /// How many standard deviations above the input's mean seam strength a
    /// cut needs: 0.6 when absent.
    #[param]
    pub cut_threshold: Option<f32>,
    /// Reads with a model of English letter sequences.
    #[param]
    pub english: bool,
    /// Adds every byte's frame to the report.
    #[param]
    pub detail: bool,
    /// Adds the lean over the bytes and over the significant tokens: which side
    /// of each unit is the harder to predict, and how often that side turns.
    #[param]
    pub lean: bool,
    /// The stream read: Byte when absent, Token, or Super, which adds each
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
}

impl MeasureTrexSeam {
    fn report(&self, input: Input) -> PsResult<TrexSeamReport> {
        use crate::axes::TrexGrain;
        let grain = self.grain.unwrap_or(TrexGrain::Byte);
        let order = match self.order {
            Some(0) => return Err(arg_err("TrexSeamOrder", "-Order is a context length in bytes, 1 or more")),
            Some(k) => k as usize,
            None => 3,
        };
        let passes = match self.passes {
            Some(p) => p as usize,
            None => 0,
        };
        let defaults = trex::seam::SeamConfig::default();
        let cut_threshold = crate::axes::cut("CutThreshold", self.cut_threshold, defaults.cut_threshold)?;
        let cfg = trex::seam::SeamConfig { order, passes, cut_threshold, ..defaults };
        let shown = input.text.shown();
        let bytes = shown.bytes;
        let layered =
            crate::axes::unit_layer(grain, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), shown)?;
        // The field a Trex.Input keeps, or one read from the bytes; a reading
        // with the English model is made here. With -Lean the lean is read from
        // the same field, over the bytes and over the significant tokens, those
        // the field was read over, and the model, which reads a lex of its own,
        // has one made for the lean. The lex of a string or a file is handed on
        // for its supertokens.
        let supers = grain == TrexGrain::Super;
        let (f, leaned, lexed) = match (self.english, input.kept()) {
            (true, _) => {
                let f = trex::seam::analyze_with_model(bytes, &trex::seam::english_model(), &cfg);
                let tokens = (self.lean || supers)
                    .then(|| if bytes.len() < trex::profile::LEAN_ACROSS_FROM { trex::lexer::lex(bytes) } else { trex::lattice::whole_lex(bytes) });
                let leaned = match (&tokens, self.lean) {
                    (Some(tokens), true) => Some(trex::profile::LeanProfile::of_seam(bytes, tokens, &f)),
                    _ => None,
                };
                (std::sync::Arc::new(f), leaned, tokens.filter(|_| supers))
            }
            (false, Some(kept)) => {
                let whole = kept.whole();
                let read = whole.read();
                let f = trex::seam::analyze_read(&read, &cfg);
                let leaned = self.lean.then(|| trex::profile::LeanProfile::of_seam(bytes, read.tokens(), &f));
                (f, leaned, None)
            }
            (false, None) if self.lean => {
                let (f, tokens, leaned) = trex::seam::analyze_leaned(bytes, &cfg);
                (std::sync::Arc::new(f), Some(leaned), supers.then_some(tokens))
            }
            (false, None) => {
                let (f, tokens) = trex::seam::analyze_lexed(bytes, &cfg);
                (std::sync::Arc::new(f), None, supers.then_some(tokens))
            }
        };
        let mut frames = Vec::new();
        if self.detail {
            let all: Vec<usize> = (0..bytes.len()).collect();
            let at = offsets_in(shown, &all);
            // A text's frame has the character that begins at its byte, and no
            // text inside one; a mapped file's has its byte read as text.
            for (b, (offset, span)) in at.into_iter().zip(character_spans(shown)).enumerate() {
                frames.push(TrexSeamFrame {
                    offset,
                    text: if span.0 == b { text_of(bytes, span) } else { String::new() },
                    forward: f.fwd_entropy[b],
                    backward: f.bwd_entropy[b],
                    boundary: f.boundary[b],
                });
            }
        }
        let mut supertokens = Vec::new();
        if supers {
            // Each supertoken with its seams over its tile, folded over the
            // field above: the lex a Trex.Input keeps, with the role cut's or
            // a text layer's units it keeps or a partition's read here, else
            // the lex over which the lean was read.
            let (full, units) = match input.kept() {
                Some(kept) => {
                    let whole = kept.whole();
                    let read = whole.read();
                    let units = match layered {
                        trex::supertoken::UnitLayer::Role => std::sync::Arc::clone(read.supertokens()),
                        trex::supertoken::UnitLayer::Text(layer) => std::sync::Arc::clone(read.text_units(layer)),
                        _ => std::sync::Arc::new(layered.units(read.tokens(), bytes)),
                    };
                    (read.tokens().to_vec(), units)
                }
                None => {
                    let full = lexed.unwrap_or_else(|| trex::lexer::lex(bytes));
                    let units = std::sync::Arc::new(layered.units(&full, bytes));
                    (full, units)
                }
            };
            let ctx = trex::profile::AxisCtx { seam: Some(&*f), ..trex::profile::AxisCtx::new(bytes) };
            let tiles: Vec<trex::profile::SeamProfile> = trex::profile::fold_tiles_across_cores(&units, &full, bytes.len(), &ctx);
            let every: Vec<usize> = (0..units.len()).collect();
            supertokens = frames_at(shown, &units[..], &every, |k, offset, text| {
                let p = &tiles[k];
                TrexSeamSupertoken {
                    offset,
                    text,
                    tokens: i64::from(p.count),
                    forward: p.mean_fwd(),
                    backward: p.mean_bwd(),
                    cuts: i64::from(p.cuts),
                    strongest: (p.count > 0).then_some(p.strength_max),
                }
            });
        }
        let lean = match leaned {
            Some((byte_lean, token_lean)) => TrexSeamLean { bytes: lean_of(byte_lean).into_ps()?, tokens: lean_of(token_lean).into_ps()? }.into_ps()?,
            None => PsObject::default(),
        };
        Ok(TrexSeamReport {
            length: input.length(),
            order: order as i32,
            segments: segments_of(shown, &f.segments()),
            lean,
            path: input.path,
            frames,
            grain,
            layer: crate::axes::layer_named(grain, &layered),
            supertokens,
        })
    }
}

impl Cmdlet for MeasureTrexSeam {
    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        each_given(ps, crate::remembered::Handed::of(&self.input_object, &self.piped_line),&self.input, &self.path, &self.literal_path, |input| {
            ps.write(self.report(input)?)
        })
    }
}

/// I(d) at one distance: the bits a unit tells of the unit that many places
/// on.
#[psclass(name = "Trex.Information", show = "{Bits} bits at {Distance}")]
#[derive(Clone, Default)]
pub struct TrexInformation {
    /// The distance, in units.
    pub distance: i64,
    /// I(d), in bits.
    pub bits: f64,
}

/// What one kind of unit of an input remembers.
#[psclass(name = "Trex.Dependence", show = "{Units} units, {Remembers} back, Hurst {Hurst}")]
#[derive(Clone, Default)]
pub struct TrexDependence {
    /// The units read: bytes, or significant tokens.
    pub units: i64,
    /// I(d) at d = 1, 2, 4, ... up to a quarter of the units.
    pub information: Vec<TrexInformation>,
    /// I(1) of the units in a shuffled order: what chance leaves of I(d).
    pub chance: f64,
    /// The farthest distance at which I(d) is more than twice chance; $null
    /// where it is at no distance.
    pub remembers: Option<i64>,
    /// The distance from which the decay of I(d) is fitted.
    pub decay_from: i64,
    /// The slope of log2 I(d) against log2 d from DecayFrom on: the power by
    /// which I(d) decays; $null where fewer than two distances read above
    /// zero.
    pub power_slope: Option<f64>,
    /// The share of log2 I(d)'s spread that power's line explains.
    pub power_share: Option<f64>,
    /// The slope of log2 I(d) against d from DecayFrom on.
    pub exponential_slope: Option<f64>,
    /// The share of log2 I(d)'s spread that exponential's line explains.
    pub exponential_share: Option<f64>,
    /// The Hurst exponent of the units' values by detrended fluctuation;
    /// $null where the units fill fewer than two window sizes four times.
    pub hurst: Option<f64>,
    /// The share of the log fluctuation's spread the exponent's line
    /// explains.
    pub hurst_share: Option<f64>,
    /// The smallest window fitted, in units.
    pub hurst_smallest: Option<i64>,
    /// The largest window fitted, in units.
    pub hurst_largest: Option<i64>,
}

/// The memory axis over one input: how far its bytes and its tokens depend
/// on the ones before them.
#[psclass(name = "Trex.MemoryReport", show = "memory of {Length} units")]
#[derive(Clone, Default)]
pub struct TrexMemoryReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length in UTF-16 code units.
    pub length: i64,
    /// What the bytes remember, a Trex.Dependence: a byte's value is its
    /// value for the Hurst exponent.
    pub bytes: PsObject,
    /// What the significant tokens remember, a Trex.Dependence: a token's
    /// kind is its unit and its magnitude its value.
    pub tokens: PsObject,
    /// The stream read: Byte, Token or Super for the supertokens.
    pub grain: crate::axes::TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it;
    /// empty at another grain.
    pub layer: String,
    /// Each supertoken's reading over its tile, with -Grain Super.
    pub supertokens: Vec<TrexMemorySupertoken>,
}

/// One supertoken's memory, read over its tile: the supertoken and the bytes
/// back to the one before it.
#[psclass(name = "Trex.MemorySupertoken", show = "{Text} at {Offset}")]
#[derive(Clone, Default)]
pub struct TrexMemorySupertoken {
    /// Where the supertoken starts, in UTF-16 code units.
    pub offset: i64,
    /// The supertoken's text.
    pub text: String,
    /// What the tile's bytes remember, a Trex.Dependence.
    pub bytes: PsObject,
    /// What the significant tokens that start in the tile remember, a
    /// Trex.Dependence.
    pub tokens: PsObject,
}

/// `reading`, whose decay is fitted from `decay_from`, as the object
/// PowerShell reads.
fn dependence_of(reading: &trex::dependence::Dependence, decay_from: u64) -> TrexDependence {
    TrexDependence {
        units: reading.units as i64,
        information: reading.information.iter().map(|&(distance, bits)| TrexInformation { distance: distance as i64, bits }).collect(),
        chance: reading.chance,
        remembers: reading.remembers.map(|d| d as i64),
        decay_from: decay_from as i64,
        power_slope: reading.decay.map(|decay| decay.power.slope),
        power_share: reading.decay.map(|decay| decay.power.share),
        exponential_slope: reading.decay.map(|decay| decay.exponential.slope),
        exponential_share: reading.decay.map(|decay| decay.exponential.share),
        hurst: reading.hurst.map(|hurst| hurst.exponent),
        hurst_share: reading.hurst.map(|hurst| hurst.share),
        hurst_smallest: reading.hurst.map(|hurst| hurst.smallest as i64),
        hurst_largest: reading.hurst.map(|hurst| hurst.largest as i64),
    }
}

/// Reads the memory axis: how far an input's bytes and its significant
/// tokens depend on the ones before them.
///
/// I(d), the bits a unit tells of the unit d places on, is read at d = 1, 2,
/// 4, ... up to a quarter of the units, beside chance, the farthest d it
/// stays above twice chance, and its decay fitted as a power of d and as an
/// exponential. The Hurst exponent reads the units' values, a byte's value
/// and a token's magnitude, by detrended fluctuation. The whole input reads
/// the same at every grain; -Grain Super adds each supertoken's reading over
/// its tile, the supertoken and the bytes back to the one before it. The
/// supertokens are the units of the layer named by -Layer.
///
/// # Examples
/// Measure-TrexMemory ('abcd' * 500)
/// Measure-TrexMemory -Path ./app.log | Select-Object -ExpandProperty Bytes
/// (Measure-TrexMemory -Path ./app.log -Grain Super).Supertokens | Select-Object Offset, Text
/// (Measure-TrexMemory -Path ./notes.txt -Grain Super -Layer Sentence).Supertokens | Select-Object Offset, Text
#[cmdlet(verb = "Measure", noun = "TrexMemory", alias = "Measure-TxMemory", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexmemory", default_parameter_set = "Piped", output = ["Trex.MemoryReport"])]
#[derive(Default)]
pub struct MeasureTrexMemory {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from: its text is not copied, and the axis reads the reading the input
    /// keeps and keeps the one it makes. Each input piped in is read on its
    /// own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// The atoms that decide the lex, in place of the session's.
    #[param]
    pub library: Option<PsProxy<TrexLibrary>>,
    /// The stream read: Byte when absent, Token, or Super, which adds each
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
    shapes: Option<trex::ShapeSet>,
}

impl MeasureTrexMemory {
    fn report(&self, input: Input, shapes: &trex::ShapeSet) -> PsResult<TrexMemoryReport> {
        use crate::axes::TrexGrain;
        use std::sync::Arc;
        use trex::lattice::Rung;
        let grain = self.grain.unwrap_or(TrexGrain::Byte);
        let shown = input.text.shown();
        let bytes = shown.bytes;
        let layered = crate::axes::unit_layer(grain, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), shown)?;
        // Each unit of the layer over the lex `toks`, with its tile's reading.
        let tiles_over = |toks: &[trex::token::Token]| {
            let units = Arc::new(layered.units(toks, bytes));
            let spans: Vec<(usize, usize)> = trex::supertoken::tile_spans(&units, bytes.len()).collect();
            let readings = trex::dependence::read_spans(bytes, &trex::dependence::TokenUnits::read(toks, bytes), &spans);
            (units, readings)
        };
        // The reading, and with -Grain Super each unit of the layer with its
        // tile's reading: a Trex.Input's where the lex is the default one, the
        // role cut's kept and a text layer's joined from the kept chunks; else
        // read from a lex of the bytes.
        let (reading, tiles) = match input.kept().filter(|_| shapes.is_empty()) {
            Some(kept) => {
                let whole = kept.whole();
                let read = whole.read();
                let tiles = (grain == TrexGrain::Super).then(|| match Rung::of_layer(&layered) {
                    Some(Rung::Text(text_layer)) => {
                        let units = Arc::clone(read.text_units(text_layer));
                        let readings = trex::supertoken::tile_spans(&units, bytes.len()).map(|(start, end)| read.memory_of(start, end)).collect();
                        (units, readings)
                    }
                    Some(_) => (Arc::clone(read.supertokens()), read.supertoken_memory()),
                    None => tiles_over(&lexed(bytes, shapes, false)),
                });
                (Arc::clone(read.memory()), tiles)
            }
            None => {
                let toks = lexed(bytes, shapes, false);
                let tiles = (grain == TrexGrain::Super).then(|| tiles_over(&toks));
                (Arc::new(trex::dependence::read(bytes, &toks)), tiles)
            }
        };
        let mut supertokens = Vec::new();
        if let Some((units, readings)) = tiles {
            let objects = readings
                .iter()
                .map(|tile| -> PsResult<(PsObject, PsObject)> {
                    Ok((
                        dependence_of(&tile.bytes, trex::dependence::BYTE_DECAY_FROM).into_ps()?,
                        dependence_of(&tile.tokens, trex::dependence::TOKEN_DECAY_FROM).into_ps()?,
                    ))
                })
                .collect::<PsResult<Vec<_>>>()?;
            let all: Vec<usize> = (0..units.len()).collect();
            supertokens = crate::axes::frames_at(shown, units.as_slice(), &all, |k, offset, text| {
                let (bytes, tokens) = objects[k].clone();
                TrexMemorySupertoken { offset, text, bytes, tokens }
            });
        }
        Ok(TrexMemoryReport {
            length: input.length(),
            bytes: dependence_of(&reading.bytes, trex::dependence::BYTE_DECAY_FROM).into_ps()?,
            tokens: dependence_of(&reading.tokens, trex::dependence::TOKEN_DECAY_FROM).into_ps()?,
            grain,
            layer: crate::axes::layer_named(grain, &layered),
            supertokens,
            path: input.path,
        })
    }
}

impl Cmdlet for MeasureTrexMemory {
    fn begin(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        self.shapes = Some(atoms_for(ps, &self.library)?);
        Ok(())
    }

    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        let Some(shapes) = &self.shapes else {
            return Err(arg_err("TrexNoAtoms", "the atoms were not read"));
        };
        each_given(ps, crate::remembered::Handed::of(&self.input_object, &self.piped_line), &self.input, &self.path, &self.literal_path, |input| {
            ps.write(self.report(input, shapes)?)
        })
    }
}

/// One copy of the greedy parse: a run that repeats an earlier one.
#[psclass(name = "Trex.Repeat", show = "{Length} at {Offset} from {Source}")]
#[derive(Clone, Default)]
pub struct TrexRepeat {
    /// Where the copy starts, in UTF-16 code units.
    pub offset: i64,
    /// How many UTF-16 code units it spans.
    pub length: i64,
    /// Where the earlier run it repeats starts, in UTF-16 code units.
    pub source: i64,
}

/// One supertoken's redundancy, read over its tile: the supertoken and the
/// bytes back to the one before it.
#[psclass(name = "Trex.RedundancySupertoken", show = "{Copied} of {Bytes} at {Offset}")]
#[derive(Clone, Default)]
pub struct TrexRedundancySupertoken {
    /// Where the supertoken starts, in UTF-16 code units.
    pub offset: i64,
    /// The supertoken's text.
    pub text: String,
    /// The tile's bytes.
    pub bytes: i64,
    /// The tile's bytes the greedy parse copies from earlier bytes.
    pub copied: i64,
    /// The parse's copies that start in the tile.
    pub copies: i64,
    /// The parse's phrases that start in the tile.
    pub phrases: i64,
    /// What a byte of the tile costs on average, in bits, with -Surprisal;
    /// $null for no bytes.
    pub surprisal_bits_a_byte: Option<f64>,
}

/// The redundancy axis over one input: how much of it repeats bytes before
/// it.
#[psclass(name = "Trex.RedundancyReport", show = "{Copied} of {Bytes} bytes copied")]
#[derive(Clone, Default)]
pub struct TrexRedundancyReport {
    /// The file read, empty for a string.
    pub path: String,
    /// The input's length in UTF-16 code units.
    pub length: i64,
    /// The input's bytes.
    pub bytes: i64,
    /// The bytes the greedy parse copies from earlier bytes.
    pub copied: i64,
    /// The parse's phrases: its copies and its literal bytes.
    pub phrases: i64,
    /// The parse's copies.
    pub copies: i64,
    /// The bits the copies' distances take, each distance's length in binary
    /// digits.
    pub distance_bits: i64,
    /// The longest earlier copy of any byte, in bytes.
    pub longest: i64,
    /// Every copy of the parse, with -Detail.
    pub repeats: Vec<TrexRepeat>,
    /// What the bytes cost in bits, with -Surprisal: each byte predicted from
    /// the two bytes before it, by the whole input's counts less that byte.
    pub surprisal_bits: Option<f64>,
    /// What a byte costs on average under that model, in bits, with
    /// -Surprisal; $null for no bytes.
    pub surprisal_bits_a_byte: Option<f64>,
    /// The stream read: Byte, Token or Super for the supertokens.
    pub grain: crate::axes::TrexGrain,
    /// The layer the supertokens are at the Super grain, as -Layer names it;
    /// empty at another grain.
    pub layer: String,
    /// Each supertoken's reading over its tile, with -Grain Super.
    pub supertokens: Vec<TrexRedundancySupertoken>,
}

/// Reads the redundancy axis: how much of an input repeats bytes before it.
///
/// Each byte's longest earlier copy is the longest run starting there that
/// also starts at an earlier byte, and the greedy parse copies every such run
/// of 4 bytes or more and writes the other bytes as they are. -Surprisal adds
/// what the bytes cost in bits: each byte predicted from the two bytes before
/// it, by the whole input's counts less that byte. The whole input reads the
/// same at every grain; -Grain Super adds each supertoken's reading over its
/// tile, the supertoken and the bytes back to the one before it.
/// The axis reads bytes, so it takes no atoms.
///
/// # Examples
/// Measure-TrexRedundancy 'abcabcabc'
/// Measure-TrexRedundancy -Path ./app.log -Detail | Select-Object -ExpandProperty Repeats
/// Measure-TrexRedundancy -Path ./app.log -Surprisal | Select-Object SurprisalBits, SurprisalBitsAByte
/// Measure-TrexRedundancy -Path ./app.log -Grain Super | Select-Object -ExpandProperty Supertokens
#[cmdlet(verb = "Measure", noun = "TrexRedundancy", alias = "Measure-TxRedundancy", help_uri = "https://wiki.variablyconstant.com/trex/reference/powershell/axes/#measure-trexredundancy", default_parameter_set = "Piped", output = ["Trex.RedundancyReport"])]
#[derive(Default)]
pub struct MeasureTrexRedundancy {
    /// The text to read; each string piped in is read on its own.
    #[param(mandatory, position = 0, set = "Text", attribute(type = "System.Management.Automation.AllowEmptyStringAttribute"))]
    pub input_object: PsString,
    /// A string piped in, read as the text -InputObject takes.
    #[param(mandatory, set = "Piped", value_from_pipeline, dont_show, allow_empty_string)]
    pub piped_line: String,
    /// A Trex.Input from New-TrexInput to read, as the string it was made
    /// from: its text is not copied, and the axis reads the copies the input
    /// keeps and keeps the ones it makes. Each input piped in is read on its
    /// own.
    #[param(mandatory, position = 0, set = "Input", value_from_pipeline)]
    pub input: Option<PsProxy<crate::input::TrexInput>>,
    /// Files or directories to read; wildcards expand.
    #[param(mandatory, set = "Path", supports_wildcards)]
    pub path: Vec<String>,
    /// Files or directories to read, as written, as Get-ChildItem pipes them.
    #[param(mandatory, set = "LiteralPath", literal_path)]
    pub literal_path: Vec<String>,
    /// Adds every copy of the parse to the report.
    #[param]
    pub detail: bool,
    /// Adds what the bytes cost in bits, each byte predicted from the two bytes before it.
    #[param]
    pub surprisal: bool,
    /// The stream read: Byte when absent, Token, or Super, which adds each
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
}

impl MeasureTrexRedundancy {
    fn report(&self, input: Input) -> PsResult<TrexRedundancyReport> {
        use crate::axes::TrexGrain;
        let grain = self.grain.unwrap_or(TrexGrain::Byte);
        let shown = input.text.shown();
        let bytes = shown.bytes;
        // The copies a Trex.Input keeps, or ones read from the bytes.
        let field = match input.kept() {
            Some(kept) => kept.whole().read().copy_field().map(std::sync::Arc::clone),
            None => trex::redundancy::copies(bytes).map(std::sync::Arc::new),
        };
        let Some(field) = field else {
            return Err(arg_err("TrexRedundancyTooLong", "the input is 4 GiB or more, which a suffix array of 32-bit entries cannot index"));
        };
        let p = field.profile(0, bytes.len());
        let mut repeats = Vec::new();
        if self.detail {
            let copies = field.phrases.iter().map(|&at| at as usize);
            let starts: Vec<usize> = copies.filter(|&at| field.lengths[at] >= trex::redundancy::COPY_FROM).collect();
            // Each copy's start, end and source, read into the input's units at
            // once.
            let places: Vec<usize> =
                starts.iter().flat_map(|&at| [at, at + field.lengths[at] as usize, field.sources[at] as usize]).collect();
            let at = offsets_in(shown, &places);
            for k in 0..starts.len() {
                let (offset, end, source) = (at[3 * k], at[3 * k + 1], at[3 * k + 2]);
                repeats.push(TrexRepeat { offset, length: end - offset, source });
            }
        }
        // The costs a Trex.Input keeps, or ones read from the bytes, which the
        // supertokens' frames read too.
        let mut costs = None;
        let cost = if self.surprisal {
            match input.kept() {
                Some(kept) => kept.whole().read().surprisal(0, bytes.len()),
                None => {
                    costs = trex::surprisal::surprisal(bytes);
                    costs.as_ref().map(|costs| costs.profile(0, bytes.len()))
                }
            }
        } else {
            None
        };
        let layered =
            crate::axes::unit_layer(grain, self.layer, self.sentence_marks, self.line_ends, self.clause_marks, self.partition.as_deref(), shown)?;
        let mut supertokens = Vec::new();
        if grain == TrexGrain::Super {
            // Each supertoken with its copies and its costs over its tile: the
            // role cut's or the text layer's a Trex.Input keeps, else read from
            // the fields above.
            let (units, readings) = match input.kept().zip(trex::lattice::Rung::of_layer(&layered)) {
                Some((kept, rung)) => {
                    let whole = kept.whole();
                    let read = whole.read();
                    let units = std::sync::Arc::clone(match rung {
                        trex::lattice::Rung::Text(layer) => read.text_units(layer),
                        _ => read.supertokens(),
                    });
                    let copies = read.copy_profiles(rung);
                    let tile_costs = if self.surprisal { read.surprisal_profiles(rung) } else { None };
                    let readings: Vec<_> = (0..units.len())
                        .filter_map(|k| Some((copies?.run(k, k + 1), tile_costs.map(|p| p.run(k, k + 1)))))
                        .collect();
                    (units, readings)
                }
                None => {
                    let units = std::sync::Arc::new(layered.units(&lexed(bytes, &trex::ShapeSet::new(), false), bytes));
                    // A Trex.Input keeps its costs for the whole input, so its
                    // tiles' costs under a partition or a lens's records are
                    // read here.
                    if self.surprisal && costs.is_none() {
                        costs = trex::surprisal::surprisal(bytes);
                    }
                    let readings: Vec<_> = trex::supertoken::tile_spans(&units, bytes.len())
                        .map(|(start, end)| (field.profile(start, end), costs.as_ref().map(|costs| costs.profile(start, end))))
                        .collect();
                    (units, readings)
                }
            };
            let all: Vec<usize> = (0..readings.len()).collect();
            supertokens = crate::axes::frames_at(shown, &units[..readings.len()], &all, |k, offset, text| {
                let (copy, cost) = &readings[k];
                TrexRedundancySupertoken {
                    offset,
                    text,
                    bytes: copy.bytes as i64,
                    copied: copy.copied as i64,
                    copies: copy.copies as i64,
                    phrases: copy.phrases as i64,
                    surprisal_bits_a_byte: cost.and_then(|cost| cost.bits_a_byte()),
                }
            });
        }
        Ok(TrexRedundancyReport {
            length: input.length(),
            bytes: p.bytes as i64,
            copied: p.copied as i64,
            phrases: p.phrases as i64,
            copies: p.copies as i64,
            distance_bits: p.distance_bits as i64,
            longest: i64::from(p.longest),
            repeats,
            surprisal_bits: cost.map(|cost| cost.bits()),
            surprisal_bits_a_byte: cost.and_then(|cost| cost.bits_a_byte()),
            grain,
            layer: crate::axes::layer_named(grain, &layered),
            supertokens,
            path: input.path,
        })
    }
}

impl Cmdlet for MeasureTrexRedundancy {
    fn process(&mut self, ps: &Pipeline<'_>) -> PsResult<()> {
        each_given(ps, crate::remembered::Handed::of(&self.input_object, &self.piped_line), &self.input, &self.path, &self.literal_path, |input| {
            ps.write(self.report(input)?)
        })
    }
}
