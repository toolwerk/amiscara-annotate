//! Timing test: search in 500 documents under 200 ms.
//!
//! Builds an index of 500 generated documents with 30 pages of about 2000 characters each,
//! drawn from a fixed vocabulary with umlauts by a fixed random sequence, and times 20
//! queries. Runs only with `--ignored` and in release mode, as a step of
//! `scripts/check.sh`:
//!
//! `cargo test -p annotate-index --release --test bench --locked -- --ignored`

use std::error::Error;
use std::time::{Duration, Instant};

use annotate_index::TextIndex;

const DOCUMENTS: usize = 500;
const PAGES: usize = 30;
const PAGE_CHARS: usize = 2000;
const LIMIT: Duration = Duration::from_millis(200);

/// Words of the generated text. The first ones are drawn most often.
const COMMON: &[&str] = &[
    "der",
    "die",
    "und",
    "das",
    "ist",
    "mit",
    "für",
    "eine",
    "nicht",
    "auf",
    "wird",
    "über",
    "Daten",
    "Wert",
    "Modell",
    "Schätzer",
    "Verteilung",
    "Ergebnis",
    "Größe",
    "Prüfung",
];

const RARE: &[&str] = &[
    "Konfidenzintervall",
    "Regressionsanalyse",
    "Stichprobenumfang",
    "Varianzhomogenität",
    "Kovarianzmatrix",
    "Signifikanzniveau",
    "Hypothesentest",
    "Mittelwertvergleich",
    "Störgröße",
    "Maximum-Likelihood",
    "Bootstrapverfahren",
    "Überanpassung",
    "Kreuzvalidierung",
    "Freiheitsgrade",
    "Normalverteilung",
    "Ausreißererkennung",
    "Zeitreihenanalyse",
    "Äquivalenztest",
    "Quantilsfunktion",
    "Wahrscheinlichkeitsdichte",
];

/// A fixed random sequence (xorshift), the same on every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn page(random: &mut Random) -> String {
    let mut text = String::with_capacity(PAGE_CHARS + 32);
    while text.chars().count() < PAGE_CHARS {
        let word = if random.below(50) == 0 {
            RARE[random.below(RARE.len())]
        } else {
            COMMON[random.below(COMMON.len())]
        };
        text.push_str(word);
        text.push(if random.below(12) == 0 { '\n' } else { ' ' });
    }
    text
}

#[test]
#[ignore = "timing test, runs in release mode from scripts/check.sh"]
fn search_in_500_documents_under_200_ms() -> Result<(), Box<dyn Error>> {
    let dir = std::env::temp_dir().join(format!(
        "amiscara-annotate-index-bench-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let result = run(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn run(dir: &std::path::Path) -> Result<(), Box<dyn Error>> {
    let index = TextIndex::open(dir)?;
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let started = Instant::now();
    for doc in 0..DOCUMENTS {
        let pages: Vec<String> = (0..PAGES).map(|_| page(&mut random)).collect();
        index.put(
            &format!("Ordner {}/Dokument {doc:03}.pdf", doc % 10),
            1,
            1,
            &pages,
        )?;
    }
    println!(
        "{DOCUMENTS} Dokumente mit je {PAGES} Seiten indiziert in {:.1} s",
        started.elapsed().as_secs_f64()
    );

    let queries = [
        // häufig
        "der",
        "Daten",
        "Schätzer",
        "Verteilung",
        // selten
        "Konfidenzintervall",
        "Kovarianzmatrix",
        "Bootstrapverfahren",
        "Wahrscheinlichkeitsdichte",
        // Wortanfang
        "Konfidenz",
        "Regress",
        "Stich",
        "Var",
        // zwei Wörter
        "Modell Daten",
        "Hypothesentest Signifikanzniveau",
        "Wert Freiheitsgrade",
        "Prüfung Ergebnis",
        // Umlaut
        "Schatzer",
        "uberanpassung",
        "Storgroße",
        "aquivalenztest",
    ];
    let mut slowest = Duration::ZERO;
    for query in queries {
        let started = Instant::now();
        let result = index.search(query, 100)?;
        let took = started.elapsed();
        println!(
            "{query:>34}: {:>4} Dokumente, {:>6} Seiten, {:>6.1} ms",
            result.document_count,
            result.page_count,
            took.as_secs_f64() * 1000.0
        );
        if result.document_count == 0 {
            return Err(format!("no hit for {query:?}").into());
        }
        slowest = slowest.max(took);
    }
    println!("längste Suche: {:.1} ms", slowest.as_secs_f64() * 1000.0);
    if slowest >= LIMIT {
        return Err(format!("slowest search took {slowest:?}, limit {LIMIT:?}").into());
    }
    Ok(())
}
