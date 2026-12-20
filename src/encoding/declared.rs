//! Text an XML declaration names its encoding for, the declaration found as
//! XML 1.0's Appendix F finds it: the bytes `<?xml` open it in an encoding
//! that writes ASCII's characters as ASCII, and the bytes 4C 6F A7 94 in an
//! EBCDIC page, the one whose reading of the declaration names it. The
//! encoding the declaration names is a claim the bytes are weighed against
//! ([`legacy::read_claimed`]). A declaration naming UTF-8, UTF-16 or UTF-32
//! gives nothing here: those are read by the byte order mark and the units
//! themselves, as [`super::read_as`] reads them.

use super::labels::LABELS;
use super::legacy::{self, Decoder, Reading};

/// What a declaration at the start of a text says of its reading: the
/// encoding's label as written, and whether its version is 1.1, whose NEL
/// and LS end lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub encoding: String,
    pub xml11: bool,
}

/// The EBCDIC pages an EBCDIC declaration may be written in.
const EBCDIC: [&str; 4] = ["IBM037", "IBM500", "IBM875", "IBM1026"];

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// The value of the pseudo-attribute `name` in `body`, a declaration's text
/// between `<?xml` and `?>`: the name after whitespace, an equals sign with
/// whitespace around it allowed, and a quoted value.
fn pseudo<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    let (at, _) = body.match_indices(name).find(|(at, _)| body[..*at].ends_with(is_space))?;
    let rest = body[at + name.len()..].trim_start_matches(is_space).strip_prefix('=')?.trim_start_matches(is_space);
    let quote = rest.chars().next().filter(|&q| q == '"' || q == '\'')?;
    let inside = &rest[1..];
    inside.find(quote).map(|end| &inside[..end])
}

/// The declaration `text` opens with, where it names an encoding.
fn read_declaration(text: &str) -> Option<Declaration> {
    let body = text.strip_prefix("<?xml")?;
    let body = &body[..body.find("?>")?];
    let encoding = pseudo(body, "encoding")?.to_string();
    let xml11 = pseudo(body, "version") == Some("1.1");
    Some(Declaration { encoding, xml11 })
}

/// The declaration opening `raw`, found as Appendix F finds one, where it
/// names an encoding: written in ASCII's characters, or in the EBCDIC page
/// it names.
///
/// # Errors
///
/// An EBCDIC opening whose declaration no EBCDIC page TREX decodes reads as
/// naming itself.
pub fn declaration(raw: &[u8]) -> Option<Result<Declaration, String>> {
    if raw.starts_with(b"<?xml") {
        let end = raw.windows(2).position(|w| w == b"?>")? + 2;
        return read_declaration(&String::from_utf8_lossy(&raw[..end])).map(Ok);
    }
    if !raw.starts_with(&[0x4C, 0x6F, 0xA7, 0x94]) {
        return None;
    }
    // `?>` is 6F 6E in every EBCDIC page.
    let end = raw.windows(2).position(|w| w == [0x6F, 0x6E])? + 2;
    let mut named = Vec::new();
    for page in EBCDIC {
        let Some(own) = legacy::claim(page) else { continue };
        let decoded = match legacy::decode(&raw[..end], own.declared) {
            Ok(decoded) => decoded,
            Err(_a_byte_this_page_gives_no_character) => continue,
        };
        let Some(found) = read_declaration(&decoded.text) else { continue };
        if legacy::claim(&found.encoding).is_some_and(|claim| claim.declared == own.declared) {
            return Some(Ok(found));
        }
        named.push(format!("read as {page}, {}", found.encoding));
    }
    let read = if named.is_empty() { "no encoding".to_string() } else { named.join("; ") };
    Some(Err(format!("an EBCDIC XML declaration naming no EBCDIC page TREX decodes ({read})")))
}

/// The text `raw` makes read as the encoding its XML declaration names, as
/// the bytes bear the claim out, with the declaration; none where no
/// declaration found as Appendix F finds one names an encoding beside UTF-8,
/// UTF-16 and UTF-32.
///
/// # Errors
///
/// An encoding TREX does not decode, or bytes no reading the claim weighs
/// decodes.
pub fn read(raw: &[u8]) -> Option<Result<(Declaration, Reading), String>> {
    let declared = match declaration(raw)? {
        Ok(declared) => declared,
        Err(why) => return Some(Err(why)),
    };
    if let Some(claim) = legacy::claim(&declared.encoding)
        && matches!(claim.declared.decoder, Decoder::Utf8 | Decoder::Utf16Be | Decoder::Utf16Le | Decoder::Utf32Be | Decoder::Utf32Le)
    {
        return None;
    }
    let line_ends: &[char] = if declared.xml11 { &['\u{85}', '\u{2028}'] } else { &[] };
    Some(legacy::read_claimed(raw, &declared.encoding, line_ends).map(|reading| (declared, reading)))
}

/// What the XML declaration opening `text` says against the encoding the
/// text was read as, `read_as`, where it names one of another kind: text a
/// byte order mark, where `marked`, or its units declared UTF-16 or UTF-32,
/// read as that whatever the declaration names, and bytes one a character
/// read as UTF-8 under a declaration of UTF-16 or UTF-32. A declaration
/// naming any other encoding over bytes one a character is a claim
/// [`read`] weighs.
#[must_use]
pub fn against(text: &[u8], read_as: super::Encoding, marked: bool) -> Option<String> {
    use super::Encoding as E;
    let declared = match declaration(text)? {
        Ok(declared) => declared,
        Err(_an_ebcdic_declaration_which_unicode_text_does_not_open_with) => return None,
    };
    let claim = legacy::claim(&declared.encoding)?;
    let wide = matches!(claim.declared.decoder, Decoder::Utf16Le | Decoder::Utf16Be | Decoder::Utf32Le | Decoder::Utf32Be);
    if read_as == E::Utf8 && !marked && !wide {
        return None;
    }
    let agrees = matches!(
        (read_as, claim.declared.decoder),
        (E::Utf8, Decoder::Utf8) | (E::Utf16Le | E::Utf16Be, Decoder::Utf16Le | Decoder::Utf16Be) | (E::Utf32Le | E::Utf32Be, Decoder::Utf32Le | Decoder::Utf32Be)
    );
    let name = match read_as {
        E::Utf8 => "UTF-8",
        E::Utf16Le => "UTF-16LE",
        E::Utf16Be => "UTF-16BE",
        E::Utf32Le => "UTF-32LE",
        E::Utf32Be => "UTF-32BE",
    };
    let by = if marked { "its byte order mark" } else { "its units" };
    (!agrees).then(|| format!("the XML declaration names {}, and the text is {name} by {by}, which it is read as", declared.encoding))
}

/// The name detection gives text read as `encoding`: the label that spells
/// the encoding's own name, `shift_jis` for Shift_JIS.
#[must_use]
pub fn type_name(encoding: &'static str) -> &'static str {
    LABELS.iter().find(|(label, _)| label.eq_ignore_ascii_case(encoding)).map_or(encoding, |(label, _)| *label)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` written in the EBCDIC page `page`, each character as the byte
    /// the page reads as it.
    fn in_ebcdic(text: &str, page: &str) -> Vec<u8> {
        let named = legacy::claim(page).expect("a page").declared;
        let mut byte_of = std::collections::HashMap::new();
        for b in 0..=255u8 {
            match legacy::decode(&[b], named) {
                Ok(decoded) => {
                    byte_of.entry(decoded.text).or_insert(b);
                }
                Err(_a_byte_the_page_gives_no_character) => {}
            }
        }
        text.chars().map(|c| *byte_of.get(&c.to_string()).expect("a character the page writes")).collect()
    }

    #[test]
    fn a_declaration_is_found_where_appendix_f_finds_one() {
        let ascii = declaration(b"<?xml version='1.1' encoding = \"Shift_JIS\"?><r/>").expect("a declaration").expect("reads");
        assert_eq!(ascii, Declaration { encoding: "Shift_JIS".to_string(), xml11: true });
        assert_eq!(declaration(b"<?xml version='1.0'?><r/>"), None, "it names no encoding");
        assert_eq!(declaration(b"<r/>"), None);
        // An EBCDIC declaration reads in the page it names, whichever page
        // its quotes are written in.
        for page in EBCDIC {
            let text = format!("<?xml version=\"1.0\" encoding=\"{page}\"?><r>cafe</r>");
            let doc = in_ebcdic(&text, page);
            let found = declaration(&doc).expect("a declaration").expect("reads");
            assert_eq!(found.encoding, page);
            let (_, reading) = read(&doc).expect("a declared encoding").expect("decodes");
            assert_eq!((reading.encoding, reading.decoded.text.as_str()), (page, text.as_str()));
        }
        let unknown = in_ebcdic("<?xml version=\"1.0\" encoding=\"IBM-1047\"?><r/>", "IBM037");
        let refused = declaration(&unknown).expect("an EBCDIC opening").expect_err("no page names itself");
        assert!(refused.starts_with("an EBCDIC XML declaration naming no EBCDIC page TREX decodes (read as IBM037, IBM-1047"), "{refused}");
    }

    #[test]
    fn a_declared_encoding_is_read_and_unicode_ones_are_left_to_their_units() {
        let (declared, reading) = read(b"<?xml version=\"1.0\" encoding=\"Shift_JIS\"?><r>\x82\xA0</r>").expect("declared").expect("decodes");
        assert_eq!(
            (declared.encoding.as_str(), reading.encoding, reading.decoded.text.as_str()),
            ("Shift_JIS", "Shift_JIS", "<?xml version=\"1.0\" encoding=\"Shift_JIS\"?><r>\u{3042}</r>")
        );
        assert_eq!(read(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><r/>"), None);
        assert_eq!(read(b"<?xml version=\"1.0\" encoding=\"UTF-16\"?><r/>"), None);
        let refused = read(b"<?xml version=\"1.0\" encoding=\"xyz\"?><r/>").expect("a declaration").expect_err("no such encoding");
        assert_eq!(refused, "the encoding \"xyz\", which TREX does not decode");
        let replaced = read(b"<?xml version=\"1.0\" encoding=\"ISO-2022-KR\"?><r/>").expect("a declaration").expect_err("the replacement encoding");
        assert_eq!(replaced, "the encoding \"ISO-2022-KR\", which TREX does not decode");
        assert_eq!((type_name("Shift_JIS"), type_name("IBM037"), type_name("windows-1252")), ("shift_jis", "ibm037", "windows-1252"));
        // A declaration that names another kind of encoding than the mark or
        // the units declare is said against them; one that agrees is not.
        let said = against(b"<?xml version='1.0' encoding='iso-8859-1'?><x/>", super::super::Encoding::Utf8, true);
        assert_eq!(said.as_deref(), Some("the XML declaration names iso-8859-1, and the text is UTF-8 by its byte order mark, which it is read as"));
        assert_eq!(against(b"<?xml version='1.0' encoding='UTF-16'?><x/>", super::super::Encoding::Utf16Be, false), None);
        let single = against(b"<?xml version='1.0' encoding='UTF-16'?><x/>", super::super::Encoding::Utf8, false);
        assert_eq!(single.as_deref(), Some("the XML declaration names UTF-16, and the text is UTF-8 by its units, which it is read as"));
        assert_eq!(against(b"<?xml version='1.0' encoding='iso-8859-1'?><x/>", super::super::Encoding::Utf8, false), None, "the declared reading weighs it");
    }
}
