//! Finding the fonts a drawing asks for among the installed ones.
//!
//! A drawing names a font by file (`swisski.ttf`, `txt.shx`) or by family
//! (`Swis721 Lt BT`). The lookup is, in order: a file of that name, a family
//! of that name, then a look-alike from the same class (sans, serif,
//! monospace, script) when the original is not installed, which is the
//! normal case for fonts that ship with AutoCAD.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fontdb::{Database, Family, Query, Source, Stretch, Style, Weight};

use crate::scene::FontSpec;

/// The font database and the extra folders loaded into it.
struct Fonts {
    /// Set once the installed fonts are scanned; replaced (not changed) when
    /// a folder is added, so a reader keeps a consistent one.
    db: Option<Arc<Database>>,
    /// Folders added with [`add_dirs`], in order.
    extra: Vec<PathBuf>,
    scanning: bool,
}

static FONTS: Mutex<Fonts> = Mutex::new(Fonts {
    db: None,
    extra: Vec::new(),
    scanning: false,
});

fn fonts() -> std::sync::MutexGuard<'static, Fonts> {
    FONTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Loads a folder of TrueType/OpenType fonts (and its subfolders).
fn load_dir(db: &mut Database, dir: &Path) {
    if !dir.is_dir() {
        eprintln!("fonts: no folder {}", dir.display());
        return;
    }
    let before = db.len();
    db.load_fonts_dir(dir);
    if db.len() == before {
        eprintln!("fonts: no fonts in {}", dir.display());
    }
}

/// Scan the installed fonts on a background thread (thousands of files can
/// take seconds). The folders given to [`add_dirs`] are loaded with them.
pub fn warm_up() {
    {
        let mut f = fonts();
        if f.scanning || f.db.is_some() {
            return;
        }
        f.scanning = true;
    }
    std::thread::spawn(|| {
        let mut db = Database::new();
        db.load_system_fonts();
        // fontdb knows no font folder on Android.
        #[cfg(target_os = "android")]
        db.load_fonts_dir("/system/fonts");
        let mut f = fonts();
        // Added while the scan ran.
        for dir in &f.extra {
            load_dir(&mut db, dir);
        }
        f.db = Some(Arc::new(db));
        f.scanning = false;
    });
}

/// Adds folders of TrueType/OpenType fonts (such as the ones an app ships)
/// to those the drawings' fonts are looked up in, after the installed ones.
/// A folder already added is not loaded again. Before the scan has finished
/// the folders are loaded with it; after, the new fonts are usable at once.
pub fn add_dirs(dirs: &[PathBuf]) {
    let mut f = fonts();
    let new: Vec<PathBuf> = dirs
        .iter()
        .filter(|d| !f.extra.contains(d))
        .cloned()
        .collect();
    if new.is_empty() {
        return;
    }
    f.extra.extend(new.iter().cloned());
    if let Some(old) = &f.db {
        let mut db = Database::clone(old);
        for dir in &new {
            load_dir(&mut db, dir);
        }
        f.db = Some(Arc::new(db));
        drop(f);
        // A script's fallback may now be one of the new fonts.
        *FALLBACKS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// Scans the installed fonts and waits for it (for a program with no window
/// to keep responsive, which needs the fonts before it draws text).
pub fn load_now() {
    if !ready() {
        warm_up();
        while !ready() {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

/// The font database, once the scan has finished.
fn database() -> Option<Arc<Database>> {
    fonts().db.clone()
}

/// Whether the installed-font scan has finished.
pub fn ready() -> bool {
    fonts().db.is_some()
}

/// A font ready to be handed to egui.
#[derive(Clone)]
pub struct Found {
    /// The font file's bytes.
    pub data: Vec<u8>,
    /// The face's index within the font file (for font collections).
    pub index: u32,
    /// Italic was asked for but the face found is upright: shear it.
    pub synth_italic: bool,
    /// The family actually used.
    pub family: String,
    /// The drawing's font itself (by file or family name), not a look-alike.
    pub exact: bool,
}

/// Lowercase letters and digits only, without a font-file extension.
fn norm(s: &str) -> String {
    let lower = s.trim().to_lowercase();
    let stem = ["ttf", "otf", "ttc", "shx", "pfb", "pfm"]
        .iter()
        .find_map(|e| lower.strip_suffix(&format!(".{e}")))
        .unwrap_or(&lower);
    stem.chars().filter(|c| c.is_alphanumeric()).collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    Sans,
    Serif,
    Mono,
    Script,
}

fn classify(name: &str) -> (Class, bool, bool, Option<u16>) {
    let n = name.to_lowercase();
    let shx = n.ends_with(".shx");
    let has = |ws: &[&str]| ws.iter().any(|w| n.contains(w));
    let class = if has(&["mono", "courier", "consol", "terminal", "typewriter"]) {
        Class::Mono
    } else if has(&[
        "script",
        "corsiva",
        "chancery",
        "handwrit",
        "architect",
        "stylus",
        "vineta",
    ]) {
        Class::Script
    } else if !shx
        && !n.contains("sans")
        && has(&[
            "dutch", "times", "serif", "georgia", "garamond", "palatino", "bookman", "century",
            "roman",
        ])
    {
        Class::Serif
    } else {
        Class::Sans
    };
    let words: Vec<&str> = n
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let any = |ws: &[&str]| words.iter().any(|w| ws.contains(w));
    let bold = any(&["bold", "bd", "blk", "black", "heavy", "hvy"]) || n.contains("bold");
    let italic = any(&["italic", "ital", "it", "obl", "oblique"]) || n.contains("italic");
    let weight = if any(&["lt", "light", "thin"]) || n.contains("light") {
        Some(300)
    } else {
        None
    };
    (class, bold, italic, weight)
}

/// The free family drawn to the same metrics as a common Windows font, by
/// file or family name (normalised), with the style its file name implies
/// (`arialbd` is Arial Bold): `(family, bold, italic)`.
fn metric_twin(want: &str) -> Option<(&'static str, bool, bool)> {
    const TWINS: &[(&str, &str, bool, bool)] = &[
        ("arial", "Liberation Sans", false, false),
        ("arialmt", "Liberation Sans", false, false),
        ("arialbd", "Liberation Sans", true, false),
        ("ariali", "Liberation Sans", false, true),
        ("arialbi", "Liberation Sans", true, true),
        ("helvetica", "Liberation Sans", false, false),
        ("timesnewroman", "Liberation Serif", false, false),
        ("timesnewromanps", "Liberation Serif", false, false),
        ("times", "Liberation Serif", false, false),
        ("timesbd", "Liberation Serif", true, false),
        ("timesi", "Liberation Serif", false, true),
        ("timesbi", "Liberation Serif", true, true),
        ("couriernew", "Liberation Mono", false, false),
        ("courier", "Liberation Mono", false, false),
        ("cour", "Liberation Mono", false, false),
        ("courbd", "Liberation Mono", true, false),
        ("couri", "Liberation Mono", false, true),
        ("courbi", "Liberation Mono", true, true),
        ("calibri", "Carlito", false, false),
        ("calibrib", "Carlito", true, false),
        ("calibrii", "Carlito", false, true),
        ("calibriz", "Carlito", true, true),
        ("cambria", "Caladea", false, false),
        ("cambriab", "Caladea", true, false),
        ("cambriai", "Caladea", false, true),
        ("cambriaz", "Caladea", true, true),
    ];
    TWINS
        .iter()
        .find(|t| t.0 == want)
        .map(|&(_, fam, b, i)| (fam, b, i))
}

fn candidates(class: Class) -> &'static [&'static str] {
    match class {
        Class::Sans => &[
            "Liberation Sans",
            "Arial",
            "Helvetica",
            "Nimbus Sans",
            "Nimbus Sans L",
            "DejaVu Sans",
            "Noto Sans",
            "Open Sans",
            "Roboto",
        ],
        Class::Serif => &[
            "Liberation Serif",
            "Times New Roman",
            "Nimbus Roman",
            "Nimbus Roman No9 L",
            "DejaVu Serif",
            "Noto Serif",
        ],
        Class::Mono => &[
            "Liberation Mono",
            "Courier New",
            "Nimbus Mono",
            "DejaVu Sans Mono",
            "Noto Sans Mono",
        ],
        Class::Script => &[
            "URW Chancery L",
            "Z003",
            "Monotype Corsiva",
            "Comic Sans MS",
            "Liberation Serif",
        ],
    }
}

/// The installed font for what the drawing asks, if any.
pub fn resolve(spec: &FontSpec) -> Option<Found> {
    let db = database()?;
    let (id, family, exact, synth_italic) = pick(&db, spec)?;
    load(&db, id, synth_italic, family, exact)
}

/// What [`resolve`] would use, without reading the font file: the family and
/// whether it is the drawing's own font rather than a look-alike.
pub fn describe(spec: &FontSpec) -> Option<(String, bool)> {
    let db = database()?;
    let (_, family, exact, _) = pick(&db, spec)?;
    Some((family, exact))
}

/// The face for a font: `(face, family, exact, synthesised italic)`.
fn pick(db: &Database, spec: &FontSpec) -> Option<(fontdb::ID, String, bool, bool)> {
    let want = norm(&spec.name);
    if want.is_empty() {
        return None;
    }
    let (class, name_bold, name_italic, light) = classify(&spec.name);

    // 1. A font file of that name; then the same family at the weight and
    //    slant asked for (so `arial.ttf` with bold finds Arial Bold).
    let by_file = db.faces().find(|f| {
        let path = match &f.source {
            Source::File(p) | Source::SharedFile(p, _) => p,
            _ => return false,
        };
        path.file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|s| norm(s) == want)
    });
    // 2. A family of that name.
    let by_family = || {
        db.faces()
            .find(|f| f.families.iter().any(|(n, _)| norm(n) == want))
    };
    let found = by_file.or_else(by_family);
    let exact = found.is_some();
    let (family, bold, italic, weight) = match found {
        Some(face) => (
            face.families.first().map(|f| f.0.clone())?,
            spec.bold,
            spec.italic,
            None,
        ),
        None => {
            let installed = |c: &str| {
                let c = norm(c);
                db.faces()
                    .any(|f| f.families.iter().any(|(n, _)| norm(n) == c))
            };
            // 3. A font made to the same metrics (Liberation Sans for
            //    Arial), so text keeps its length; then 4. a look-alike of
            //    the same class, by the first installed candidate.
            let twin = metric_twin(&want).filter(|t| installed(t.0));
            let (name_bold, name_italic) = match twin {
                Some((_, b, i)) => (name_bold || b, name_italic || i),
                None => (name_bold, name_italic),
            };
            let fam = match twin {
                Some((fam, _, _)) => fam,
                None => *candidates(class).iter().find(|c| installed(c))?,
            };
            (
                (*fam).to_string(),
                spec.bold || name_bold,
                spec.italic || name_italic,
                light,
            )
        }
    };
    let weight = Weight(match (bold, weight) {
        (true, _) => 700,
        (false, Some(w)) => w,
        (false, None) => 400,
    });
    let style = if italic { Style::Italic } else { Style::Normal };
    let id = db.query(&Query {
        families: &[Family::Name(&family)],
        weight,
        stretch: Stretch::Normal,
        style,
    })?;
    let face = db.face(id)?;
    let synth_italic = italic && face.style == Style::Normal;
    Some((id, family, exact, synth_italic))
}

/// Writing systems the default fonts do not cover, for which a font that does
/// is looked up.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Script {
    /// Arabic script.
    Arabic,
    /// Hebrew script.
    Hebrew,
    /// Chinese and Japanese ideographs and kana.
    Cjk,
    /// Korean Hangul.
    Hangul,
    /// Thai script.
    Thai,
    /// Devanagari script.
    Devanagari,
}

impl Script {
    /// The script `c` belongs to, or `None` when the default fonts cover it.
    pub fn of(c: char) -> Option<Script> {
        Some(match c as u32 {
            0x0600..=0x06FF
            | 0x0750..=0x077F
            | 0x08A0..=0x08FF
            | 0xFB50..=0xFDFF
            | 0xFE70..=0xFEFF => Script::Arabic,
            0x0590..=0x05FF | 0xFB1D..=0xFB4F => Script::Hebrew,
            0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF => Script::Cjk,
            0xAC00..=0xD7AF | 0x1100..=0x11FF => Script::Hangul,
            0x0E00..=0x0E7F => Script::Thai,
            0x0900..=0x097F => Script::Devanagari,
            _ => return None,
        })
    }

    /// Characters a font must have to be of use for the script. For Arabic
    /// that includes the joined forms the shaper produces.
    fn probes(self) -> &'static [char] {
        match self {
            Script::Arabic => &['\u{0627}', '\u{FE8E}', '\u{FEDF}', '\u{FEFB}'],
            Script::Hebrew => &['\u{05D0}'],
            Script::Cjk => &['\u{4E00}', '\u{3042}'],
            Script::Hangul => &['\u{D55C}'],
            Script::Thai => &['\u{0E01}'],
            Script::Devanagari => &['\u{0905}'],
        }
    }

    fn preferred(self) -> &'static [&'static str] {
        match self {
            Script::Arabic => &[
                "Vazirmatn",
                "Noto Sans Arabic",
                "Noto Naskh Arabic",
                "DejaVu Sans",
                "Arial",
                "Tahoma",
                "Segoe UI",
                "Amiri",
            ],
            Script::Hebrew => &["Noto Sans Hebrew", "DejaVu Sans", "Arial", "David"],
            Script::Cjk => &[
                "Noto Sans CJK SC",
                "Noto Sans SC",
                "Noto Sans CJK JP",
                "Source Han Sans",
                "WenQuanYi Micro Hei",
                "Microsoft YaHei",
                "SimSun",
                "PingFang SC",
            ],
            Script::Hangul => &["Noto Sans CJK KR", "Noto Sans KR", "Malgun Gothic"],
            Script::Thai => &["Noto Sans Thai", "Tahoma", "Leelawadee UI"],
            Script::Devanagari => &["Noto Sans Devanagari", "Mangal", "Nirmala UI"],
        }
    }
}

/// The scripts used by a text.
pub fn scripts_in(text: &str, out: &mut HashSet<Script>) {
    for c in text.chars() {
        if (c as u32) >= 0x0590 {
            out.extend(Script::of(c));
        }
    }
}

/// Where a script's fallback font search stands.
pub enum Lookup {
    /// The search has not finished (or has not started); ask again later.
    Pending,
    /// The search is done: the font found, or `None` when no installed font covers the script.
    Ready(Option<Found>),
}

static FALLBACKS: Mutex<Option<HashMap<Script, Option<Option<Found>>>>> = Mutex::new(None);

/// The fallback font for a script. The search (which may read many font files)
/// runs on a worker thread; call again until it is no longer pending.
pub fn fallback(script: Script) -> Lookup {
    let mut guard = FALLBACKS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    match map.get(&script) {
        Some(Some(r)) => return Lookup::Ready(r.clone()),
        Some(None) => return Lookup::Pending,
        None => {}
    }
    map.insert(script, None);
    drop(guard);
    std::thread::spawn(move || {
        // Wait for the font scan.
        let db = loop {
            if let Some(db) = database() {
                break db;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        let found = find_covering(&db, script);
        let mut guard = FALLBACKS.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .get_or_insert_with(HashMap::new)
            .insert(script, Some(found));
    });
    Lookup::Pending
}

fn covers(db: &Database, id: fontdb::ID, probes: &[char]) -> bool {
    db.with_face_data(id, |data, index| {
        ttf_parser::Face::parse(data, index)
            .ok()
            .is_some_and(|f| probes.iter().all(|&c| f.glyph_index(c).is_some()))
    })
    .unwrap_or(false)
}

fn find_covering(db: &Database, script: Script) -> Option<Found> {
    let probes = script.probes();
    let regular = |f: &fontdb::FaceInfo| {
        f.style == Style::Normal && f.weight == Weight::NORMAL && f.stretch == Stretch::Normal
    };
    // 1. The preferred families, in order.
    for name in script.preferred() {
        let want = norm(name);
        let hit = db.faces().find(|f| {
            regular(f)
                && f.families.iter().any(|(n, _)| norm(n) == want)
                && covers(db, f.id, probes)
        });
        if let Some(f) = hit {
            return load(db, f.id, false, f.families.first()?.0.clone(), false);
        }
    }
    // 2. Whatever regular, proportional face covers it.
    let hit = db
        .faces()
        .find(|f| regular(f) && !f.monospaced && covers(db, f.id, probes))?;
    load(db, hit.id, false, hit.families.first()?.0.clone(), false)
}

fn load(
    db: &Database,
    id: fontdb::ID,
    synth_italic: bool,
    family: String,
    exact: bool,
) -> Option<Found> {
    let (data, index) = db.with_face_data(id, |d, i| (d.to_vec(), i))?;
    Some(Found {
        data,
        index,
        synth_italic,
        family,
        exact,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_normalised() {
        assert_eq!(norm("Swis721 BT.TTF"), "swis721bt");
        assert_eq!(norm("txt.shx"), "txt");
        assert_eq!(norm(" Arial "), "arial");
    }

    #[test]
    fn classes_and_styles() {
        assert_eq!(classify("Monospace821 BT").0, Class::Mono);
        assert_eq!(classify("Dutch801 Rm BT").0, Class::Serif);
        assert_eq!(classify("romans.shx").0, Class::Sans);
        assert_eq!(classify("Commercial Script BT").0, Class::Script);
        assert_eq!(classify("Swis721 Lt BT").3, Some(300));
        let (_, bold, italic, _) = classify("Swis721 BlkCn BT Italic");
        assert!(italic && !bold);
        assert!(classify("Swis721 Blk BT").1);
    }

    #[test]
    fn metric_twins_keep_the_style_of_the_file_name() {
        assert_eq!(
            metric_twin("arial"),
            Some(("Liberation Sans", false, false))
        );
        assert_eq!(
            metric_twin(&norm("ARIALBD.TTF")),
            Some(("Liberation Sans", true, false))
        );
        assert_eq!(
            metric_twin(&norm("Times New Roman")),
            Some(("Liberation Serif", false, false))
        );
        assert_eq!(
            metric_twin(&norm("calibriz.ttf")),
            Some(("Carlito", true, true))
        );
        assert_eq!(metric_twin("swis721bt"), None);
    }

    /// The free fonts the Android app ships (in git).
    fn shipped() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../android/app/fonts-free")
    }

    /// The shipped fonts are outside this crate: a packaged crate has none,
    /// and the tests that need them are skipped.
    fn shipped_missing() -> bool {
        let missing = !shipped().is_dir();
        if missing {
            eprintln!("skipped: {} not found", shipped().display());
        }
        missing
    }

    fn spec(name: &str) -> FontSpec {
        FontSpec {
            name: name.into(),
            bold: false,
            italic: false,
        }
    }

    /// Without the Windows fonts, their metric twins stand in, in the style
    /// the file name implies; a font with no twin gets its class look-alike.
    #[test]
    fn metric_twins_stand_in_for_windows_fonts() {
        if shipped_missing() {
            return;
        }
        let mut db = Database::new();
        db.load_fonts_dir(shipped());
        let picked = |name: &str| {
            let (id, family, exact, _) = pick(&db, &spec(name)).unwrap();
            (
                family,
                exact,
                db.face(id).unwrap().weight,
                db.face(id).unwrap().style,
            )
        };
        let (n, b, i) = (Weight::NORMAL, Weight::BOLD, Style::Italic);
        assert_eq!(
            picked("arial.ttf"),
            ("Liberation Sans".into(), false, n, Style::Normal)
        );
        assert_eq!(
            picked("ARIALBD.TTF"),
            ("Liberation Sans".into(), false, b, Style::Normal)
        );
        assert_eq!(
            picked("timesi.ttf"),
            ("Liberation Serif".into(), false, n, i)
        );
        assert_eq!(
            picked("Courier New"),
            ("Liberation Mono".into(), false, n, Style::Normal)
        );
        assert_eq!(
            picked("calibrib.ttf"),
            ("Carlito".into(), false, b, Style::Normal)
        );
        assert_eq!(picked("Cambria").0, "Caladea");
        // No twin: the sans look-alike, Liberation Sans being the first.
        assert_eq!(picked("Swis721 BT").0, "Liberation Sans");
    }

    /// A folder added after the scan is searched at once: its fonts are found
    /// by file and by family name, and the Windows fonts it stands in for get
    /// their metric twins. Adding it again loads nothing.
    #[test]
    fn added_folders_are_searched() {
        if shipped_missing() {
            return;
        }
        // A copy under a name no installed font has.
        let dir = std::env::temp_dir().join(format!("behin-dwg-render-ttf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(
            shipped().join("Caladea-Regular.ttf"),
            dir.join("ZzShippedFont.ttf"),
        )
        .unwrap();
        load_now();
        add_dirs(&[dir.clone(), shipped()]);
        let faces = database().unwrap().len();
        add_dirs(&[shipped()]);
        assert_eq!(
            database().unwrap().len(),
            faces,
            "a folder was loaded twice"
        );

        let (family, exact) = describe(&spec("zzshippedfont.ttf")).unwrap();
        assert_eq!((family.as_str(), exact), ("Caladea", true));
        let found = resolve(&spec("Liberation Serif")).unwrap();
        assert!(found.exact && !found.data.is_empty());
        // Unless the host has the real fonts, the twins stand in.
        let has = |n: &str| {
            database()
                .unwrap()
                .faces()
                .any(|f| f.families.iter().any(|(f, _)| f == n))
        };
        if !has("Arial") {
            assert_eq!(
                describe(&spec("arial.ttf")).unwrap(),
                ("Liberation Sans".into(), false)
            );
            let bold = pick(&database().unwrap(), &spec("arialbd.ttf")).unwrap();
            assert_eq!(
                database().unwrap().face(bold.0).unwrap().weight,
                Weight::BOLD
            );
        }
        if !has("Calibri") {
            assert_eq!(describe(&spec("Calibri")).unwrap().0, "Carlito");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
