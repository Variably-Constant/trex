//! A palette image's indexes made into its colors, for the GIF and PNG
//! readers.
//!
//! Each of the palette's at most 256 entries is held as the four bytes a
//! pixel of four channels takes, red, green, blue and alpha, in one `u32`
//! indexed by the index byte itself, so a pixel is one load from the table
//! and one store, with no bounds to check: an index is a byte and the table
//! has an entry for every byte. A pixel of three channels takes the first
//! three bytes of its entry; four such pixels are twelve bytes, made from
//! their four entries by shifts and written as three words. An index past
//! the palette's entries is found before any pixel is written, by the
//! largest index of the indexes given, which the compiler reads many at a
//! time.

/// A palette, each entry as the four bytes of a pixel of four channels, and
/// how many entries it has.
pub(crate) struct Palette {
    /// The entries' colors, red in the low byte and alpha in the high one;
    /// those past the palette's entries are zero.
    colors: [u32; 256],
    /// How many entries the palette has, 256 at most.
    entries: usize,
}

impl Palette {
    /// The palette whose colors `table` holds, three bytes an entry, red
    /// first, its entries past 256 left out, each entry's alpha `alpha`
    /// gives for its index.
    pub(crate) fn new(table: &[u8], alpha: impl Fn(usize) -> u8) -> Palette {
        let mut colors = [0u32; 256];
        let mut entries = 0;
        for (i, (slot, rgb)) in colors.iter_mut().zip(table.as_chunks::<3>().0).enumerate() {
            *slot = u32::from_le_bytes([rgb[0], rgb[1], rgb[2], alpha(i)]);
            entries = i + 1;
        }
        Palette { colors, entries }
    }

    /// How many entries the palette has.
    pub(crate) fn entries(&self) -> usize {
        self.entries
    }

    /// The colors of `indexes`, one pixel an index, written into `out`,
    /// `channels` bytes a pixel: four with the entry's alpha last, otherwise
    /// three. `out` holds as many pixels as `indexes` names, and no more.
    ///
    /// # Errors
    ///
    /// The place in `indexes` of the first index past the palette's entries,
    /// with nothing written.
    ///
    /// # Panics
    ///
    /// Where `out` does not hold `channels` bytes for each index.
    pub(crate) fn expand(&self, indexes: &[u8], out: &mut [u8], channels: usize) -> Result<(), usize> {
        let pixel = if channels == 4 { 4 } else { 3 };
        assert_eq!(out.len(), indexes.len() * pixel, "{} bytes for {} pixels of {pixel} bytes", out.len(), indexes.len());
        if self.entries < 256
            && usize::from(indexes.iter().fold(0, |most, &i| most.max(i))) >= self.entries
            && let Some(past) = indexes.iter().position(|&i| usize::from(i) >= self.entries)
        {
            return Err(past);
        }
        if pixel == 4 {
            for (to, &i) in out.as_chunks_mut::<4>().0.iter_mut().zip(indexes) {
                *to = self.colors[usize::from(i)].to_le_bytes();
            }
            return Ok(());
        }
        let (fours, rest) = indexes.as_chunks::<4>();
        let (twelves, tail) = out.as_chunks_mut::<12>();
        for (to, four) in twelves.iter_mut().zip(fours) {
            let [a, b, c, d] = four.map(|i| self.colors[usize::from(i)]);
            to[..4].copy_from_slice(&((a & 0x00FF_FFFF) | (b << 24)).to_le_bytes());
            to[4..8].copy_from_slice(&(((b >> 8) & 0xFFFF) | (c << 16)).to_le_bytes());
            to[8..].copy_from_slice(&(((c >> 16) & 0xFF) | (d << 8)).to_le_bytes());
        }
        for (to, &i) in tail.as_chunks_mut::<3>().0.iter_mut().zip(rest) {
            let [r, g, b, _] = self.colors[usize::from(i)].to_le_bytes();
            *to = [r, g, b];
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Palette;

    /// The colors a pixel at a time, each index's entry copied through a
    /// slice of the table checked for its bounds, as a reader with no table
    /// of its own makes them.
    fn one_at_a_time(table: &[u8], alpha: impl Fn(usize) -> u8, indexes: &[u8], channels: usize) -> Result<Vec<u8>, usize> {
        let mut out = Vec::new();
        for (x, &i) in indexes.iter().enumerate() {
            let i = usize::from(i);
            let Some(color) = table.get(3 * i..3 * i + 3) else {
                return Err(x);
            };
            out.extend_from_slice(color);
            if channels == 4 {
                out.push(alpha(i));
            }
        }
        Ok(out)
    }

    /// Every count of pixels to a few groups of four, at three and four
    /// channels, over palettes of one entry, of a few, of 255 and of 256, with
    /// the alpha of one entry zero, gives the colors a pixel at a time gives,
    /// and the first index past a palette's entries is where it is.
    #[test]
    fn the_colors_are_those_an_entry_at_a_time_gives_and_an_index_past_the_entries_is_named() {
        let seeded: Vec<u8> = (0..800u32).map(|k| (k.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        for entries in [1, 2, 7, 16, 255, 256] {
            let table = &seeded[..3 * entries];
            let alpha = |i: usize| if i == entries / 2 { 0 } else { 255 };
            let palette = Palette::new(table, alpha);
            assert_eq!(palette.entries(), entries);
            for channels in [3, 4] {
                for len in 0..=19 {
                    let inside: Vec<u8> = seeded[..len].iter().map(|&b| (usize::from(b) % entries) as u8).collect();
                    let mut out = vec![0xAA; len * channels];
                    palette.expand(&inside, &mut out, channels).expect("every index inside the palette");
                    assert_eq!(Ok(out), one_at_a_time(table, alpha, &inside, channels), "{entries} entries, {channels} channels, {len} pixels");
                    if entries < 256 && len > 0 {
                        for bad in 0..len {
                            let mut past = inside.clone();
                            past[bad] = entries as u8;
                            if bad + 1 < len {
                                past[len - 1] = 255;
                            }
                            let mut out = vec![0xAA; len * channels];
                            assert_eq!(palette.expand(&past, &mut out, channels), Err(bad), "{entries} entries, {channels} channels, {len} pixels");
                            assert!(out.iter().all(|&b| b == 0xAA), "nothing written where an index is past the entries");
                        }
                    }
                }
            }
        }
    }

    /// A table of more than 256 entries gives its first 256, and one whose
    /// length is no multiple of three leaves out the bytes past its last
    /// whole entry.
    #[test]
    fn a_table_past_256_entries_or_cut_inside_one_keeps_its_whole_entries() {
        let long: Vec<u8> = (0..900u32).map(|k| k as u8).collect();
        assert_eq!(Palette::new(&long, |_| 255).entries(), 256);
        assert_eq!(Palette::new(&long[..8], |_| 255).entries(), 2);
    }
}
