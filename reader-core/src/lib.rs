//! Native reading domain: the same code is used by Android and host tests.
pub mod preferences;
pub mod legacy;
pub mod study;
pub mod store;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Chapter {
    pub title: String,
    pub paragraphs: Vec<String>,
}
#[derive(Debug, Deserialize)]
pub struct Document {
    pub chapters: Vec<Chapter>,
}
pub const PAGE_CHARS: usize = 840;

#[derive(Debug)]
pub struct Reader {
    pub id: String,
    pub titles: Vec<String>,
    pages: Vec<Vec<String>>,
    chapter_words: Vec<usize>,
    pub position: Position,
}

#[derive(Default, Debug, Deserialize, Serialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub chapter: usize,
    pub page: usize,
}

fn paginate(text: &str) -> Vec<String> {
    let mut pages = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let cap = rest
            .char_indices()
            .nth(PAGE_CHARS)
            .map_or(rest.len(), |(i, _)| i);
        let mut cut = cap;
        if cap < rest.len() {
            if let Some((i, c)) = rest[..cap]
                .char_indices()
                .rev()
                .take(PAGE_CHARS / 3)
                .find(|(_, c)| c.is_whitespace())
            {
                cut = i + c.len_utf8();
            }
        }
        pages.push(rest[..cut].to_owned());
        rest = &rest[cut..];
    }
    if pages.is_empty() {
        pages.push(String::new());
    }
    pages
}
impl Reader {
    pub fn from_document(id: &str, doc: Document, pos: Position) -> Result<Self, String> {
        if doc.chapters.is_empty() {
            return Err("В книге нет глав".into());
        }
        let (titles, pages): (Vec<String>, Vec<Vec<String>>) = doc
            .chapters
            .into_iter()
            .map(|ch| (ch.title, paginate(&ch.paragraphs.join("\n\n"))))
            .unzip();
        let chapter_words: Vec<usize> = pages.iter().map(|ch: &Vec<String>| ch.iter()
            .map(|p| p.split_whitespace().count()).sum()).collect();
        let mut r = Self {
            id: id.to_owned(),
            titles,
            pages,
            chapter_words,
            position: Position::default(),
        };
        r.seek(pos);
        Ok(r)
    }
    pub fn from_json(id: &str, data: &str, pos: Position) -> Result<Self, String> {
        Self::from_document(
            id,
            serde_json::from_str(data).map_err(|e| e.to_string())?,
            pos,
        )
    }
    pub fn seek(&mut self, pos: Position) {
        let c = pos.chapter.min(self.pages.len() - 1);
        self.position = Position {
            chapter: c,
            page: pos.page.min(self.pages[c].len() - 1),
        };
    }
    pub fn page(&self) -> &str {
        &self.pages[self.position.chapter][self.position.page]
    }
    pub fn pages_here(&self) -> usize {
        self.pages[self.position.chapter].len()
    }
    pub fn step(&mut self, forward: bool) -> bool {
        let p = self.position;
        if forward {
            if p.page + 1 < self.pages_here() {
                self.position.page += 1;
            } else if p.chapter + 1 < self.pages.len() {
                self.seek(Position {
                    chapter: p.chapter + 1,
                    page: 0,
                })
            }
        } else if p.page > 0 {
            self.position.page -= 1;
        } else if p.chapter > 0 {
            self.seek(Position {
                chapter: p.chapter - 1,
                page: usize::MAX,
            })
        }
        self.position != p
    }
    /// Доля текущей главы в постраничном режиме (для второй полосы прогресса).
    pub fn chapter_fraction(&self) -> f32 {
        if self.finished() { 1.0 }
        else { self.position.page as f32 / self.pages_here().max(1) as f32 }
    }
    pub fn total_words(&self) -> usize { self.chapter_words.iter().sum() }
    /// Слов осталось в главе и в книге при доле главы `ratio` (0..1).
    pub fn words_left(&self, ratio: f32) -> (usize, usize) {
        let ratio = if ratio.is_finite() { ratio.clamp(0.0, 1.0) } else { 0.0 };
        let here = self.chapter_words.get(self.position.chapter).copied().unwrap_or(0);
        let chapter = (here as f32 * (1.0 - ratio)).round() as usize;
        let later: usize = self.chapter_words.iter()
            .skip(self.position.chapter + 1).sum();
        (chapter, chapter + later)
    }
    pub fn finished(&self) -> bool {
        self.position.chapter + 1 == self.pages.len() && self.position.page + 1 == self.pages_here()
    }
    pub fn fraction(&self) -> f32 {
        let p = self.position;
        let ratio = if self.finished() {
            1.0
        } else {
            p.page as f32 / self.pages_here() as f32
        };
        (p.chapter as f32 + ratio) / self.pages.len() as f32
    }
    pub fn find(&self, query: &str) -> Vec<(Position, String)> {
        self.find_limited(query, usize::MAX)
    }
    /// Stop at the consumer's page limit; plain text offsets remain Unicode-safe.
    pub fn find_limited(&self, query: &str, max_pages: usize) -> Vec<(Position, String)> {
        let needle = norm(query.trim());
        if max_pages == 0 || needle.is_empty() {
            return vec![];
        }
        let mut out = Vec::new();
        // Search the original continuous chapter so a match can cross a display-page boundary.
        for (c, pages) in self.pages.iter().enumerate() {
            let text = pages.concat();
            let folded = norm(&text);
            // Lazy monotonic mapping: never allocate a map entry per Unicode scalar.
            let parts = text
                .char_indices()
                .flat_map(|(i, ch)| ch.to_lowercase().map(move |_| i));
            let mut offsets_in_source = folded
                .char_indices()
                .zip(parts)
                .map(|((f, _), source)| (f, source))
                .peekable();
            let mut offsets = vec![0];
            for p in pages {
                offsets.push(offsets.last().unwrap() + p.len());
            }
            for (fbyte, _) in folded.match_indices(&needle) {
                while offsets_in_source
                    .peek()
                    .is_some_and(|(offset, _)| *offset < fbyte)
                {
                    offsets_in_source.next();
                }
                let Some(&(_, offset)) = offsets_in_source.peek() else {
                    break;
                };
                let p = offsets
                    .partition_point(|&n| n <= offset)
                    .saturating_sub(1)
                    .min(pages.len() - 1);
                let pos = Position {
                    chapter: c,
                    page: p,
                };
                if out.last().is_some_and(|(prev, _)| *prev == pos) {
                    continue;
                }
                let preview: String = text[offset..].chars().take(78).collect();
                out.push((
                    pos,
                    format!("{} · {}", self.titles[c], preview.replace('\n', " ")),
                ));
                if out.len() == max_pages { return out; }
            }
        }
        out
    }
}
pub fn norm(s: &str) -> String {
    s.to_lowercase().replace('ё', "е")
}
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Saved {
    pub pos: Position,
    pub fraction: f32,
    pub last: u64,
}
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Mark {
    pub id: String,
    pub pos: Position,
    pub label: String,
    pub note: String,
}
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Import {
    pub title: String,
    pub chapters: Vec<Chapter>,
}
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub font: u8,
    pub theme: u8,
    pub serif: bool,
    pub margin: u8,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            font: 18,
            theme: 0,
            serif: false,
            margin: 12,
        }
    }
}
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
#[serde(default)]
pub struct Library {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_v2: Option<serde_json::Value>,
    pub progress: BTreeMap<String, Saved>,
    pub marks: Vec<Mark>,
    pub favorites: BTreeSet<String>,
    pub settings: Settings,
    pub imports: BTreeMap<String, Import>,
    pub finished: BTreeSet<String>,
    pub sequence: u64,
}
impl Library {
    pub fn visit(&mut self, r: &Reader) {
        self.sequence = self.sequence.saturating_add(1);
        self.progress.insert(
            r.id.clone(),
            Saved {
                pos: r.position,
                fraction: r.fraction(),
                last: self.sequence,
            },
        );
        if r.finished() {
            self.finished.insert(r.id.clone());
        }
    }
    pub fn toggle_mark(&mut self, r: &Reader, note: &str) {
        if let Some(i) = self
            .marks
            .iter()
            .position(|m| m.id == r.id && m.pos == r.position)
        {
            if note.trim().is_empty() {
                self.marks.remove(i);
            } else {
                self.marks[i].note = note.trim().to_owned();
            }
        } else {
            self.marks.push(Mark {
                id: r.id.clone(),
                pos: r.position,
                label: format!(
                    "{} · стр. {}",
                    r.titles[r.position.chapter],
                    r.position.page + 1
                ),
                note: note.trim().to_owned(),
            })
        }
    }
    pub fn import_txt(&mut self, title: &str, text: &str) -> Result<String, String> {
        let title = title.trim();
        if title.is_empty() || text.trim().is_empty() {
            return Err("Введите название и текст книги".into());
        }
        if text.len() > 4 * 1024 * 1024 || title.chars().count() > 256 {
            return Err("Лимит: 4 МБ текста и 256 знаков в названии".into());
        }
        let clean = text
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let chapter = Chapter {
            title: title.to_owned(),
            paragraphs: vec![clean],
        };
        let number = self
            .imports
            .keys()
            .filter_map(|id| id.strip_prefix("user-")?.parse::<u64>().ok())
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or("Лимит номеров книг")?;
        let id = format!("user-{number}");
        self.imports.insert(
            id.clone(),
            Import {
                title: title.into(),
                chapters: vec![chapter],
            },
        );
        Ok(id)
    }
    pub fn encode(&self) -> Result<String, String> {
        serde_json::to_string(&serde_json::json!({"version":1,"library":self}))
            .map_err(|e| e.to_string())
    }
    pub fn decode(s: &str) -> Result<Self, String> {
        let v: serde_json::Value = serde_json::from_str(s).map_err(|e| e.to_string())?;
        if v["version"].as_u64() != Some(1) || !v["library"].is_object() {
            return Err("Неизвестный формат библиотеки".into());
        }
        let keys = [
            "settings",
            "progress",
            "marks",
            "imports",
            "favorites",
            "finished",
            "sequence",
        ];
        if keys.iter().any(|k| v["library"].get(k).is_none()) {
            return Err("Неполная резервная копия".into());
        }
        let mut l: Self =
            serde_json::from_value(v["library"].clone()).map_err(|e| e.to_string())?;
        for (id, b) in &l.imports {
            if !(id.starts_with("user-") || id.starts_with("ext:"))
                || b.title.is_empty()
                || b.chapters.is_empty()
            {
                return Err("Повреждённая импортированная книга".into());
            }
        }
        l.settings.font = l.settings.font.clamp(12, 36);
        l.settings.margin = l.settings.margin.clamp(4, 32);
        l.settings.theme = l.settings.theme.min(2);
        Ok(l)
    }
    pub fn load(path: &Path) -> Result<Self, String> {
        match fs::read_to_string(path) {
            Ok(s) => Self::decode(&s),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or("Пустой каталог")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let data = self.encode()?;
        let temp = path.with_extension("tmp");
        let mut f = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        f.write_all(data.as_bytes())
            .and_then(|_| f.sync_all())
            .map_err(|e| e.to_string())?;
        drop(f);
        fs::rename(&temp, path)
            .and_then(|_| fs::File::open(parent)?.sync_all())
            .map_err(|e| e.to_string())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn doc(text: &str) -> Document {
        Document {
            chapters: vec![
                Chapter {
                    title: "I".into(),
                    paragraphs: vec![text.to_string()],
                },
                Chapter {
                    title: "II".into(),
                    paragraphs: vec!["последняя".into()],
                },
            ],
        }
    }
    #[test]
    fn all_pages_lossless_and_navigation_reversible() {
        let text = "аб в🦋\n".repeat(900);
        let mut r = Reader::from_document("a", doc(&text), Position::default()).unwrap();
        assert_eq!(r.pages[0].concat(), text);
        let first = r.position;
        while r.step(true) {}
        assert!(r.finished());
        while r.step(false) {}
        assert_eq!(r.position, first);
    }
    #[test]
    fn limited_search_returns_the_same_positions_without_collecting_other_pages() {
        let r = Reader::from_document("a", doc(&"Яблоко 🦋 ".repeat(1100)), Position::default()).unwrap();
        let all = r.find("яблоко");
        assert!(all.len() > 5);
        assert_eq!(r.find_limited("яблоко", 0), vec![]);
        assert_eq!(r.find_limited("яблоко", 5), all[..5]);
        assert_eq!(r.find_limited("яблоко", all.len() + 1), all);
    }
    #[test]
    fn normalized_search_handles_cross_page_and_non_ascii() {
        let text = format!("{}Ёж 🦋 конец", "я".repeat(PAGE_CHARS - 1));
        let r = Reader::from_document("a", doc(&text), Position::default()).unwrap();
        assert_eq!(r.find("Яеж 🦋")[0].0, Position::default());
        assert!(r.find("нет").is_empty());
    }
    #[test]
    fn invalid_or_partial_backup_rejected() {
        assert!(Library::decode(r#"{"version":1,"library":{}}"#).is_err());
        assert!(Library::decode("{}").is_err())
    }
    #[test]
    fn notes_marks_progress_imports_roundtrip() {
        let mut l = Library::default();
        let id = l.import_txt("Тест", "абв\r\n🦋").unwrap();
        assert_eq!(l.imports[&id].chapters[0].paragraphs[0], "абв\n🦋");
        let mut r = Reader::from_document(&id, doc("a"), Position::default()).unwrap();
        r.step(true);
        l.visit(&r);
        l.toggle_mark(&r, "заметка");
        let l = Library::decode(&l.encode().unwrap()).unwrap();
        assert_eq!(l.marks[0].note, "заметка");
        assert_eq!(l.progress[&id].pos.chapter, 1);
        assert!(l.finished.contains(&id));
    }
    #[test]
    fn bundled_books_all_chapters_reachable() {
        let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/books");
        let mut books = 0;
        let mut chapters = 0;
        for f in fs::read_dir(d).unwrap() {
            let f = f.unwrap();
            let d: Document = serde_json::from_str(&fs::read_to_string(f.path()).unwrap()).unwrap();
            chapters += d.chapters.len();
            books += 1;
            let mut r = Reader::from_document("book", d, Position::default()).unwrap();
            r.seek(Position {
                chapter: usize::MAX,
                page: usize::MAX,
            });
            assert!(r.finished());
            assert!(!r.page().trim().is_empty());
        }
        assert_eq!(books, 15);
        assert_eq!(chapters, 238);
    }
    #[test]
    fn atomic_reopen_no_truncate_on_invalid_input() {
        let dir = std::env::temp_dir().join(format!("folio-core-tests-{}", std::process::id()));
        let p = dir.join("state.json");
        let mut l = Library::default();
        l.import_txt("t", "строка").unwrap();
        l.save(&p).unwrap();
        let original = fs::read(&p).unwrap();
        assert!(Library::decode("bad").is_err());
        assert_eq!(fs::read(&p).unwrap(), original);
        assert_eq!(Library::load(&p).unwrap().imports.len(), 1);
        fs::remove_file(p).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
