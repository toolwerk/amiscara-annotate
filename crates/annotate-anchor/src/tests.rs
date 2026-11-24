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
        resolve(&text, 3, &marked.quote, Some(&marked.anchor)),
        Resolution::Exact { chars: [4, 11] }
    );
    // Without the anchor the quote finds the same place, with the same quads.
    assert_eq!(
        resolve(&text, 3, &marked.quote, None),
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
    // Another page: the stored anchor does not apply, the quote is searched.
    let moved = page(&["Hier misst die Varianz etwas."]);
    match resolve(&moved, 3, &marked.quote, Some(&marked.anchor)) {
        Resolution::Found { chars, quads } => {
            assert_eq!(chars, [15, 22]);
            assert_eq!(quads.len(), 1);
        }
        other => panic!("expected Found, got {other:?}"),
    }
    // The anchor on another page index does not apply either.
    assert!(matches!(
        resolve(&text, 4, &marked.quote, Some(&marked.anchor)),
        Resolution::Found { .. }
    ));
    // A stored range beyond the text does not apply.
    let mut beyond = marked.anchor.clone();
    beyond.chars = [40, 47];
    assert!(matches!(
        resolve(&text, 3, &marked.quote, Some(&beyond)),
        Resolution::Found { .. }
    ));
    let other = page(&["Kein passender Text."]);
    assert_eq!(
        resolve(&other, 3, &marked.quote, Some(&marked.anchor)),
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
            resolve(&text, 3, &marked.quote, Some(&marked.anchor)),
            Resolution::Exact { chars: marked.anchor.chars }
        );
        // Without the anchor some place with the same quote is found.
        match resolve(&text, 3, &marked.quote, None) {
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
