use annotate_engine::{PageFrame, Rect, TextChar};
use proptest::prelude::*;

use super::*;

const SHA: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
const ENGINE: &str = "chromium/8165";

fn annotation() -> ObjectId {
    "urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f"
        .parse()
        .expect("annotation id")
}

/// A page of 600 x 800 points with `lines` set from the top, 10 points per character and
/// 20 points per line. Lines are joined by a generated `\r\n`, spaces are drawn.
fn page(lines: &[&str]) -> PageText {
    let mut chars = Vec::new();
    for (row, line) in lines.iter().enumerate() {
        if row > 0 {
            for ch in ['\r', '\n'] {
                chars.push(TextChar {
                    ch,
                    bounds: None,
                    generated: true,
                });
            }
        }
        for (column, ch) in line.chars().enumerate() {
            let left = 10.0 + 10.0 * column as f32;
            let top = 10.0 + 20.0 * row as f32;
            chars.push(TextChar {
                ch,
                bounds: Some(Rect {
                    left,
                    top,
                    right: left + 10.0,
                    bottom: top + 12.0,
                }),
                generated: false,
            });
        }
    }
    PageText {
        chars,
        frame: PageFrame {
            origin_x: 0.0,
            origin_y: 0.0,
            width: 600.0,
            height: 800.0,
            rotation: 0,
        },
    }
}

fn mark_range(text: &PageText, start: u32, end: u32) -> Result<Marked, AnchorError> {
    mark(text, 3, start, end, annotation(), SHA, ENGINE)
}

#[test]
fn marks_a_word_with_quote_context_and_quads() -> Result<(), AnchorError> {
    let text = page(&["Die Varianz misst die Streuung."]);
    let marked = mark_range(&text, 4, 11)?;
    assert_eq!(marked.quote.exact, "Varianz");
    assert_eq!(marked.quote.prefix.as_deref(), Some("Die "));
    assert_eq!(marked.quote.suffix.as_deref(), Some(" misst die Streuung."));
    assert_eq!(marked.anchor.chars, [4, 11]);
    assert_eq!(marked.anchor.page, 3);
    assert_eq!(marked.anchor.sha256, SHA);
    assert_eq!(marked.anchor.engine, ENGINE);
    assert_eq!(marked.anchor.source, AnchorSource::Created);
    // Displayed x 50..120, y 10..22 on a page 800 high: y 790 at the top, 778 below.
    assert_eq!(
        marked.anchor.quads,
        [[50.0, 790.0, 120.0, 790.0, 50.0, 778.0, 120.0, 778.0]]
    );
    assert_eq!(marked.page_selector.value, "page=4");
    assert_eq!(
        marked.page_selector.conforms_to.as_deref(),
        Some(PDF_FRAGMENT_SPEC)
    );
    Ok(())
}

#[test]
fn cuts_white_space_and_joins_lines() -> Result<(), AnchorError> {
    // "eins zwei" + \r\n + "drei vier": the selection starts on the space before "zwei"
    // and ends on the line break after "drei".
    let text = page(&["eins zwei", "drei vier"]);
    let marked = mark_range(&text, 4, 16)?;
    assert_eq!(marked.anchor.chars, [5, 15]);
    assert_eq!(marked.quote.exact, "zwei drei");
    assert_eq!(marked.quote.prefix.as_deref(), Some("eins "));
    assert_eq!(marked.quote.suffix.as_deref(), Some(" vier"));
    assert_eq!(marked.anchor.quads.len(), 2, "one quad per line");
    Ok(())
}

#[test]
fn context_is_cut_at_the_page_edges_and_to_32_characters() -> Result<(), AnchorError> {
    let text = page(&["Anfang"]);
    let marked = mark_range(&text, 0, 6)?;
    assert_eq!(marked.quote.prefix, None);
    assert_eq!(marked.quote.suffix, None);

    let long = "a".repeat(40) + " Wort " + &"b".repeat(40);
    let text = page(&[&long]);
    let marked = mark_range(&text, 41, 45)?;
    assert_eq!(marked.quote.exact, "Wort");
    let prefix = marked.quote.prefix.unwrap_or_default();
    let suffix = marked.quote.suffix.unwrap_or_default();
    assert_eq!(prefix.chars().count(), CONTEXT_CHARS);
    assert_eq!(suffix.chars().count(), CONTEXT_CHARS);
    assert!(prefix.ends_with("aa "), "{prefix}");
    assert!(suffix.starts_with(" bb"), "{suffix}");
    Ok(())
}

#[test]
fn rejects_bad_ranges() {
    let text = page(&["ab cd"]);
    assert_eq!(
        mark_range(&text, 3, 9),
        Err(AnchorError::OutOfRange {
            start: 3,
            end: 9,
            len: 5
        })
    );
    assert!(matches!(
        mark_range(&text, 4, 3),
        Err(AnchorError::OutOfRange { .. })
    ));
    assert_eq!(mark_range(&text, 2, 3), Err(AnchorError::EmptySelection));
    assert_eq!(mark_range(&text, 1, 1), Err(AnchorError::EmptySelection));
    // A character without a box gives no quad: the anchor is invalid.
    let mut boxless = page(&["ab"]);
    for c in &mut boxless.chars {
        c.bounds = None;
    }
    assert!(matches!(
        mark_range(&boxless, 0, 2),
        Err(AnchorError::Invalid(_))
    ));
    // An invalid hash is caught by the model.
    assert!(matches!(
        mark(&text, 0, 0, 2, annotation(), "abc", ENGINE),
        Err(AnchorError::Invalid(_))
    ));
}

#[test]
fn resolve_takes_the_stored_anchor() -> Result<(), AnchorError> {
    let text = page(&["Die Varianz misst die Streuung."]);
    let marked = mark_range(&text, 4, 11)?;
    assert_eq!(
        resolve(&text, 3, &marked.quote, Some(&marked.anchor), ENGINE),
        Resolution::Exact { chars: [4, 11] }
    );
    // Without the anchor the quote finds the same place, with the same quads.
    assert_eq!(
        resolve(&text, 3, &marked.quote, None, ENGINE),
        Resolution::Found {
            chars: [4, 11],
            quads: marked.anchor.quads.clone()
        }
    );
    Ok(())
}

#[test]
fn resolve_finds_a_moved_quote_and_misses_a_missing_one() -> Result<(), AnchorError> {
    let text = page(&["Die Varianz misst die Streuung."]);
    let marked = mark_range(&text, 4, 11)?;
    // Another text read by another engine: the stored anchor does not apply, the quote is
    // searched.
    let moved = page(&["Hier misst die Varianz etwas."]);
    let mut other_engine = marked.anchor.clone();
    other_engine.engine = "chromium/1".into();
    match resolve(&moved, 3, &marked.quote, Some(&other_engine), ENGINE) {
        Resolution::Found { chars, quads } => {
            assert_eq!(chars, [15, 22]);
            assert_eq!(quads.len(), 1);
        }
        other => panic!("expected Found, got {other:?}"),
    }
    // The anchor on another page index does not apply either.
    assert!(matches!(
        resolve(&text, 4, &marked.quote, Some(&marked.anchor), ENGINE),
        Resolution::Found { .. }
    ));
    // A stored range beyond the text does not apply.
    let mut beyond = marked.anchor.clone();
    beyond.chars = [40, 47];
    assert!(matches!(
        resolve(&text, 3, &marked.quote, Some(&beyond), ENGINE),
        Resolution::Found { .. }
    ));
    let other = page(&["Kein passender Text."]);
    assert_eq!(
        resolve(&other, 3, &marked.quote, Some(&other_engine), ENGINE),
        Resolution::NotFound
    );
    Ok(())
}

#[test]
fn the_context_decides_between_equal_places() -> Result<(), AnchorError> {
    let text = page(&["Mittel ist gut. Dann wieder Mittel als Wert."]);
    // The second "Mittel" (characters 28..34).
    let marked = mark_range(&text, 28, 34)?;
    assert_eq!(marked.quote.exact, "Mittel");
    assert_eq!(find_quote(&text, &marked.quote), Some([28, 34]));
    // Without context the first place wins.
    let bare = TextQuoteSelector {
        exact: "Mittel".into(),
        prefix: None,
        suffix: None,
        extra: Map::new(),
    };
    assert_eq!(find_quote(&text, &bare), Some([0, 6]));
    // White space at the edges of the quote counts as context: here it joins the prefix
    // "wieder" and points to the second place.
    let padded = TextQuoteSelector {
        exact: " Mittel ".into(),
        prefix: Some("wieder".into()),
        suffix: Some("als".into()),
        extra: Map::new(),
    };
    assert_eq!(find_quote(&text, &padded), Some([28, 34]));
    // An empty quote finds nothing.
    let empty = TextQuoteSelector {
        exact: " \r\n".into(),
        ..bare
    };
    assert_eq!(find_quote(&text, &empty), None);
    Ok(())
}

#[test]
fn a_quote_across_a_line_break_is_found_with_unified_white_space() {
    let text = page(&["ein Satz der", "weitergeht"]);
    let quote = TextQuoteSelector {
        exact: "der\nweitergeht".into(),
        prefix: None,
        suffix: None,
        extra: Map::new(),
    };
    assert_eq!(find_quote(&text, &quote), Some([9, 24]));
}

/// Characters of a generated page: letters, a few repeating, drawn spaces and generated
/// line breaks.
fn page_text_strategy() -> impl Strategy<Value = PageText> {
    let line =
        proptest::collection::vec(prop::sample::select(vec!['a', 'b', 'c', ' ', 'ä']), 0..20)
            .prop_map(|chars| chars.into_iter().collect::<String>());
    proptest::collection::vec(line, 1..5).prop_map(|lines| {
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        page(&refs)
    })
}

proptest! {
    #[test]
    fn an_anchor_from_mark_resolves_exactly(
        text in page_text_strategy(),
        a in 0usize..120,
        b in 0usize..120,
    ) {
        let len = text.chars.len();
        let (start, end) = (a.min(b).min(len), a.max(b).min(len));
        let result = mark_range(&text, start as u32, end as u32);
        let marked = match result {
            Ok(marked) => marked,
            Err(AnchorError::EmptySelection) => return Ok(()),
            Err(other) => return Err(TestCaseError::fail(format!("{other:?}"))),
        };
        prop_assert_eq!(
            resolve(&text, 3, &marked.quote, Some(&marked.anchor), ENGINE),
            Resolution::Exact { chars: marked.anchor.chars }
        );
        // Read by another engine, the range still carries its quote.
        prop_assert_eq!(
            resolve(&text, 3, &marked.quote, Some(&marked.anchor), "other/1"),
            Resolution::Exact { chars: marked.anchor.chars }
        );
        // Without the anchor some place with the same quote is found.
        match resolve(&text, 3, &marked.quote, None, ENGINE) {
            Resolution::Found { chars, quads } => {
                prop_assert!(!quads.is_empty());
                let range: String = text.chars[chars[0] as usize..chars[1] as usize]
                    .iter()
                    .map(|c| if c.generated { ' ' } else { c.ch })
                    .collect();
                prop_assert_eq!(normalize(&range), marked.quote.exact.clone());
            }
            other => return Err(TestCaseError::fail(format!("{other:?}"))),
        }
    }
}

#[test]
fn position_at_takes_the_half_of_the_box() {
    // "ab" on the first line from x 10 to 30, "cd" on the second; each box 10 x 12.
    let text = page(&["ab", "cd"]);
    assert_eq!(
        position_at(&text, 11.0, 15.0, 0.0),
        Some(0),
        "left half of a"
    );
    assert_eq!(
        position_at(&text, 19.0, 15.0, 0.0),
        Some(1),
        "right half of a"
    );
    assert_eq!(
        position_at(&text, 21.0, 15.0, 0.0),
        Some(1),
        "left half of b"
    );
    assert_eq!(
        position_at(&text, 29.0, 15.0, 0.0),
        Some(2),
        "right half of b"
    );
    // The second line starts after the generated line break (index 2 and 3).
    assert_eq!(
        position_at(&text, 11.0, 35.0, 0.0),
        Some(4),
        "left half of c"
    );
    assert_eq!(
        position_at(&text, 29.0, 35.0, 0.0),
        Some(6),
        "after d, the end"
    );
}

#[test]
fn position_at_looks_near_up_to_the_tolerance() {
    let text = page(&["ab"]);
    // 3 points right of b: only with a tolerance of 3.
    assert_eq!(position_at(&text, 33.0, 15.0, 0.0), None);
    assert_eq!(position_at(&text, 33.0, 15.0, 3.0), Some(2));
    // 2 points left of a counts as before it.
    assert_eq!(position_at(&text, 8.0, 15.0, 3.0), Some(0));
    // Below the line, the nearer box wins.
    assert_eq!(position_at(&text, 12.0, 24.0, 3.0), Some(0));
    assert_eq!(position_at(&text, 12.0, 30.0, 3.0), None);
    assert_eq!(position_at(&text, f32::NAN, 15.0, 3.0), None);
    assert_eq!(
        position_at(&text, 33.0, 15.0, -1.0),
        None,
        "negative tolerance is 0"
    );
    assert_eq!(position_at(&PageText::default(), 0.0, 0.0, 100.0), None);
}

#[test]
fn a_selection_from_two_positions_marks_the_words_between() -> Result<(), AnchorError> {
    let text = page(&["Die Varianz misst"]);
    let start = position_at(&text, 52.0, 15.0, 0.0).expect("start in V");
    let end = position_at(&text, 118.0, 15.0, 0.0).expect("end in z");
    assert_eq!((start, end), (4, 11));
    assert_eq!(mark_range(&text, start, end)?.quote.exact, "Varianz");
    Ok(())
}

// Anchoring again in another version of the file (#37).

fn quote(exact: &str, prefix: Option<&str>, suffix: Option<&str>) -> TextQuoteSelector {
    TextQuoteSelector {
        exact: exact.into(),
        prefix: prefix.map(Into::into),
        suffix: suffix.map(Into::into),
        extra: Map::new(),
    }
}

#[test]
fn an_anchor_of_the_same_engine_holds_after_the_quote_changed() -> Result<(), AnchorError> {
    let text = page(&["Die Varianz misst die Streuung."]);
    let marked = mark_range(&text, 4, 11)?;
    // The annotation was placed anew in a later version with another text.
    let placed = quote("Streuung", None, None);
    assert_eq!(
        resolve(&text, 3, &placed, Some(&marked.anchor), ENGINE),
        Resolution::Exact { chars: [4, 11] }
    );
    // Another engine checks the quote and finds the new text.
    assert!(matches!(
        resolve(&text, 3, &placed, Some(&marked.anchor), "chromium/1"),
        Resolution::Found {
            chars: [22, 30],
            ..
        }
    ));
    // An empty or outside range never holds.
    let mut empty = marked.anchor.clone();
    empty.chars = [4, 4];
    assert!(matches!(
        resolve(&text, 3, &placed, Some(&empty), ENGINE),
        Resolution::Found { .. }
    ));
    Ok(())
}

#[test]
fn the_loose_search_ignores_hyphens_and_white_space() {
    // PDFium reports a hyphen at the end of a line as U+0002, with no break after it.
    let divided = page(&["Wir com\u{2}", "pile es."]);
    assert_eq!(find_quote(&divided, &quote("compile", None, None)), None);
    assert_eq!(
        find_quote_loose(&divided, &quote("compile", None, None)),
        Some([4, 14])
    );
    let whole = page(&["Wir compile es."]);
    assert_eq!(
        find_quote_loose(&whole, &quote("com-pile", None, None)),
        Some([4, 11])
    );
    // Words joined by a break elsewhere, and the context decides between equal places.
    let broken = page(&["Ein Wort und", "noch ein Wort hier"]);
    assert_eq!(
        find_quote_loose(&broken, &quote("Wort hier", Some("noch ein "), None)),
        Some([23, 32])
    );
    assert_eq!(find_quote_loose(&broken, &quote(" - ", None, None)), None);
}

#[test]
fn a_similar_place_needs_four_fifths_of_the_quote() {
    let text = page(&["Die Varianz der Differenzen zweier Mittelwerte."]);
    let wanted = quote("Varianz der Differenz zweier Mittelwerte", None, None);
    assert_eq!(find_quote(&text, &wanted), None);
    let similar = find_similar(&text, &wanted).expect("similar");
    assert_eq!(similar.text, "Varianz der Differenzen zweier Mittelwerte");
    assert_eq!(similar.chars, [4, 46]);
    assert!((similar.similarity - 0.95).abs() < 1e-9, "{similar:?}");
    // Too different, too short or too long: no suggestion.
    let far = page(&["Die Struktur der Daten."]);
    assert_eq!(find_similar(&far, &quote("Streuung", None, None)), None);
    assert_eq!(find_similar(&text, &quote("Dee", None, None)), None);
    let long = "a".repeat(SIMILAR_MAX_CHARS + 1);
    assert_eq!(
        find_similar(&page(&[&long]), &quote(&long, None, None)),
        None
    );
    assert_eq!(find_similar(&PageText::default(), &wanted), None);
}

/// Pages of a version for [`locate`]; `None` cannot be read.
struct Pages(Vec<Option<PageText>>);

impl PageSource for Pages {
    fn page_count(&self) -> u32 {
        u32::try_from(self.0.len()).expect("pages")
    }

    fn text(&self, page: u32) -> Option<std::sync::Arc<PageText>> {
        self.0
            .get(page as usize)
            .cloned()
            .flatten()
            .map(std::sync::Arc::new)
    }
}

fn pages(texts: &[&[&str]]) -> Pages {
    Pages(texts.iter().map(|lines| Some(page(lines))).collect())
}

fn located_page(located: &Located) -> Option<(u32, How)> {
    match located {
        Located::Found { page, how, .. } => Some((*page, *how)),
        _ => None,
    }
}

#[test]
fn locate_tries_position_quote_loose_and_similar_in_this_order() -> Result<(), AnchorError> {
    let old = page(&["Die Varianz misst die Varianz."]);
    // The second "Varianz", with context.
    let marked = mark(&old, 1, 22, 29, annotation(), SHA, ENGINE)?;
    let wanted = marked.quote.clone();
    let mut previous = marked.anchor.clone();
    previous.page = 1;

    // The old position still quotes the text: kept, though the context would choose too.
    let same = pages(&[&["x"], &["Die Varianz misst die Varianz."]]);
    assert_eq!(
        located_page(&locate(&same, &wanted, 1, &[previous.clone()])),
        Some((1, How::Position))
    );
    // Moved to another page: the nearest page with the quote wins, the lower one at the
    // same distance.
    let moved = pages(&[
        &["Varianz hier"],
        &["leer"],
        &["leer"],
        &["leer"],
        &["und Varianz da"],
    ]);
    assert_eq!(
        located_page(&locate(&moved, &wanted, 3, &[previous.clone()])),
        Some((4, How::Quote))
    );
    assert_eq!(
        located_page(&locate(&moved, &wanted, 2, &[])),
        Some((0, How::Quote))
    );
    // Divided at the end of a line.
    let divided = pages(&[&["Die Vari\u{2}", "anz misst"]]);
    assert_eq!(
        located_page(&locate(&divided, &wanted, 0, &[])),
        Some((0, How::Loose))
    );
    // A start beyond the last page counts as the last page; unreadable pages are passed.
    let unreadable = Pages(vec![None, Some(page(&["die Varianz"]))]);
    assert_eq!(
        located_page(&locate(&unreadable, &wanted, 9, &[])),
        Some((1, How::Quote))
    );
    Ok(())
}

#[test]
fn locate_suggests_similar_places_only_near_the_start() {
    let wanted = quote("Varianz der Differenz zweier Mittelwerte", None, None);
    let near = pages(&[
        &["leer"],
        &["leer"],
        &["Die Varianz der Differenzen zweier Mittelwerte."],
    ]);
    match locate(&near, &wanted, 0, &[]) {
        Located::Similar {
            page, similarity, ..
        } => {
            assert_eq!(page, 2);
            assert!(similarity >= SIMILAR_MIN);
        }
        other => panic!("expected Similar, got {other:?}"),
    }
    let far = pages(&[
        &["leer"],
        &["leer"],
        &["leer"],
        &["Die Varianz der Differenzen zweier Mittelwerte."],
    ]);
    assert_eq!(locate(&far, &wanted, 0, &[]), Located::NotFound);
    assert_eq!(
        locate(&Pages(Vec::new()), &wanted, 0, &[]),
        Located::NotFound
    );
}

#[test]
fn anchor_at_builds_a_checked_anchor() -> Result<(), AnchorError> {
    let text = page(&["Die Varianz misst"]);
    let anchor = anchor_at(
        &text,
        2,
        [4, 11],
        annotation(),
        SHA,
        ENGINE,
        AnchorSource::Reanchored,
    )?;
    let marked = mark_range(&text, 4, 11)?;
    assert_eq!(anchor.quads, marked.anchor.quads);
    assert_eq!((anchor.page, anchor.source), (2, AnchorSource::Reanchored));
    assert!(matches!(
        anchor_at(
            &text,
            2,
            [4, 99],
            annotation(),
            SHA,
            ENGINE,
            AnchorSource::Reanchored
        ),
        Err(AnchorError::OutOfRange { .. })
    ));
    Ok(())
}

// Lines and steps through the text (#51).

/// Moves the boxes of the characters `range` by `dx` and `dy`.
fn shift(text: &mut PageText, range: std::ops::Range<usize>, dx: f32, dy: f32) {
    for bounds in text.chars[range]
        .iter_mut()
        .filter_map(|c| c.bounds.as_mut())
    {
        bounds.left += dx;
        bounds.right += dx;
        bounds.top += dy;
        bounds.bottom += dy;
    }
}

#[test]
fn page_lines_cover_the_text_without_gaps() {
    let text = page(&["Die Varianz", "misst"]);
    let lines = page_lines(&text);
    let ranges: Vec<_> = lines.iter().map(|l| (l.start, l.end)).collect();
    // The generated line break belongs to the first line.
    assert_eq!(ranges, [(0, 13), (13, 18)]);
    assert_eq!(lines[0].text, "Die Varianz  ");
    assert_eq!(lines[1].text, "misst");
    assert_eq!((lines[0].rect.left, lines[0].rect.right), (10.0, 120.0));
    assert_eq!((lines[1].rect.top, lines[1].rect.bottom), (30.0, 42.0));
    // The boxes are the ones a selection of the line shows.
    let rects = line_rects(&text.chars);
    assert_eq!(lines.iter().map(|l| l.rect).collect::<Vec<_>>(), rects);
    // Two edges per character; a line break stands at the end of the line.
    assert_eq!(lines[0].edges.len(), 26);
    assert_eq!(lines[0].edges[..4], [10.0, 20.0, 20.0, 30.0]);
    assert_eq!(lines[0].edges[22..], [120.0; 4]);
}

#[test]
fn page_lines_take_mixed_lines_and_pages_without_text() {
    // Generated characters before the first box belong to the first line; a wide gap cuts a
    // line in two; a hyphen at the end of a line reads as '-'.
    let mut text = page(&["ab", "cd-"]);
    let last = text.chars.len() - 1;
    text.chars[last].ch = '\u{2}';
    shift(&mut text, 1..2, 100.0, 0.0);
    text.chars.insert(
        0,
        TextChar {
            ch: '\n',
            bounds: None,
            generated: true,
        },
    );
    let lines = page_lines(&text);
    let shown: Vec<_> = lines
        .iter()
        .map(|l| (l.start, l.end, l.text.as_str()))
        .collect();
    assert_eq!(shown, [(0, 2, " a"), (2, 5, "b  "), (5, 8, "cd-")]);
    assert_eq!(lines[0].edges[..2], [10.0, 10.0], "at the left edge");

    assert!(page_lines(&PageText::default()).is_empty());
    // A page whose characters have no boxes has no place to show.
    let mut bare = page(&["ab"]);
    for c in &mut bare.chars {
        c.bounds = None;
    }
    assert!(page_lines(&bare).is_empty());
    assert_eq!(line_neighbor(&bare, 0, true, None), None);
    assert_eq!(line_neighbor(&PageText::default(), 0, true, None), None);
    assert_eq!(word_boundary(&PageText::default(), 5, true), 0);
    assert_eq!(char_boundary(&PageText::default(), 5, false), 0);
}

#[test]
fn char_boundary_takes_white_space_and_marks_in_one_step() {
    let text = page(&["ab", "cu\u{308}d"]);
    // a b \r \n c u mark d
    let forward: Vec<_> = (0..=8).map(|i| char_boundary(&text, i, true)).collect();
    assert_eq!(forward, [1, 2, 4, 4, 5, 7, 7, 8, 8]);
    let back: Vec<_> = (0..=8).map(|i| char_boundary(&text, i, false)).collect();
    assert_eq!(back, [0, 0, 1, 2, 2, 4, 5, 5, 7]);
    assert_eq!(char_boundary(&text, 99, true), 8, "cut at the end");
}

#[test]
fn word_boundary_goes_to_the_end_and_the_start_of_words() {
    let text = page(&["Die Varianz, misst", "sie"]);
    let step = |index, forward| word_boundary(&text, index, forward);
    assert_eq!(step(0, true), 3);
    assert_eq!(step(3, true), 11);
    assert_eq!(step(11, true), 18, "over the comma");
    assert_eq!(step(18, true), 23, "into the next line");
    assert_eq!(step(23, true), 23, "the end");
    assert_eq!(step(23, false), 20);
    assert_eq!(step(20, false), 13);
    assert_eq!(step(7, false), 4, "from the middle of a word");
    assert_eq!(step(4, false), 0);
    assert_eq!(step(0, false), 0);
}

#[test]
fn line_neighbor_keeps_the_place_in_the_line() {
    let text = page(&["abcdef", "gh", "ijklmn"]);
    let step = |index, down, x| line_neighbor(&text, index, down, x).map(|s| (s.index, s.x));
    // Before e (index 4, x 50): the short line ends at 30, the third line has x 50 again.
    assert_eq!(step(4, true, None), Some((10, 50.0)));
    assert_eq!(step(10, true, Some(50.0)), Some((16, 50.0)));
    assert_eq!(
        step(10, true, None),
        Some((14, 30.0)),
        "without the kept place"
    );
    assert_eq!(step(16, false, Some(50.0)), Some((10, 50.0)));
    assert_eq!(step(10, false, Some(50.0)), Some((4, 50.0)));
    // The end of the last line counts to it; at the edges there is nothing.
    assert_eq!(step(18, false, None), Some((10, 70.0)));
    assert_eq!(step(2, false, None), None);
    assert_eq!(step(14, true, None), None);
}

#[test]
fn line_neighbor_passes_over_parts_of_the_same_line() {
    // "ab" stands far right of the first line, on the same height.
    let mut text = page(&["xy", "ab", "cd"]);
    shift(&mut text, 4..6, 300.0, -20.0);
    assert_eq!(page_lines(&text).len(), 3);
    assert_eq!(
        line_neighbor(&text, 0, true, None).map(|s| s.index),
        Some(8),
        "c, not a"
    );
    assert_eq!(
        line_neighbor(&text, 8, false, None).map(|s| s.index),
        Some(4),
        "the part before it in the order of the page"
    );
}

#[test]
fn line_neighbor_passes_a_hyphen_at_the_end_of_a_line() {
    // No break after the hyphen: the end of a line is the start of the next one.
    let text = page(&["abc\u{2}", "def\u{2}", "ghij"]);
    let step = |index, down, x| line_neighbor(&text, index, down, x).map(|s| (s.index, s.x));
    // page() sets a break of two characters after every line; take them out.
    let mut joined = text.clone();
    joined.chars.retain(|c| !c.generated);
    let step_joined =
        |index, down, x| line_neighbor(&joined, index, down, x).map(|s| (s.index, s.x));
    assert_eq!(step(0, true, None), Some((6, 10.0)));
    assert_eq!(step_joined(0, true, None), Some((4, 10.0)));
    // From the end of the first line down and back up, line by line.
    assert_eq!(step_joined(4, true, Some(50.0)), Some((8, 50.0)));
    assert_eq!(step_joined(8, true, Some(50.0)), Some((12, 50.0)));
    assert_eq!(step_joined(12, false, Some(50.0)), Some((8, 50.0)));
    assert_eq!(step_joined(8, false, Some(50.0)), Some((4, 50.0)));
    // Without a kept place it is the start of the next line.
    assert_eq!(step_joined(4, true, None), Some((8, 10.0)));
}
