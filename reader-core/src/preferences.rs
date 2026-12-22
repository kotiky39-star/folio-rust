//! Reader settings share the original v2 backup envelope; no account or network is involved.
use super::{Library, Position, Reader};
use serde_json::{json, Map, Value};

pub const PRECISION: u32 = 1_000_000;
pub fn units(r: f32) -> u32 {
    if r.is_finite() {
        (r.clamp(0.0, 1.0) * PRECISION as f32).round() as u32
    } else {
        0
    }
}
fn state_mut(l: &mut Library) -> Result<&mut Map<String, Value>, String> {
    let doc = l
        .legacy_v2
        .get_or_insert_with(|| json!({"state":{}}))
        .as_object_mut()
        .ok_or("Некорректная оболочка данных")?;
    doc.entry("state")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or("Некорректные данные чтения".into())
}
fn table<'a>(l: &'a mut Library, key: &str) -> Result<&'a mut Map<String, Value>, String> {
    state_mut(l)?
        .entry(key)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or("Не удалось сохранить настройки чтения".into())
}
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub scroll: bool,
    pub face: u8,
    pub warmth: u8,
}
pub fn view(l: &Library) -> View {
    let v = &l.legacy_v2.as_ref().unwrap_or(&Value::Null)["state"]["settings"];
    let face = match v["font"].as_str() {
        Some("mono") if !l.settings.serif => 2,
        Some("large") if l.settings.serif => 3,
        _ if l.settings.serif => 0,
        _ => 1,
    };
    View {
        scroll: v["readerMode"] == "scroll",
        face,
        warmth: v["warmth"].as_u64().unwrap_or(0).min(45) as u8,
    }
}
pub fn set(l: &mut Library, v: View) -> Result<(), String> {
    if v.face > 3 || v.warmth > 45 {
        return Err("Некорректное оформление".into());
    }
    let s = table(l, "settings")?;
    s.insert(
        "readerMode".into(),
        json!(if v.scroll { "scroll" } else { "pages" }),
    );
    s.insert(
        "font".into(),
        json!(["serif", "sans", "mono", "large"][v.face as usize]),
    );
    s.insert("warmth".into(), json!(v.warmth));
    l.settings.serif = matches!(v.face, 0 | 3);
    Ok(())
}
pub fn chapter_text(r: &Reader) -> String {
    r.pages[r.position.chapter].concat()
}
pub fn resume(l: &Library, r: &Reader) -> u32 {
    let a = &l.legacy_v2.as_ref().unwrap_or(&Value::Null)["state"]["folioRustScroll"][&r.id];
    if a["chapter"].as_u64() == Some(r.position.chapter as u64)
        && a["page"].as_u64() == Some(r.position.page as u64)
    {
        if let Some(q) = a["units"].as_u64().filter(|n| *n <= PRECISION as u64) {
            return q as u32;
        }
    }
    ((r.position.page as u64 * PRECISION as u64) / r.pages_here().max(1) as u64) as u32
}
pub fn record(l: &mut Library, r: &mut Reader, q: u32) -> Result<(), String> {
    let q = q.min(PRECISION);
    let pages = r.pages_here();
    let page = ((q as u64 * pages as u64 / PRECISION as u64) as usize).min(pages - 1);
    let chapter = r.position.chapter;
    table(l, "folioRustScroll")?.insert(
        r.id.clone(),
        json!({"chapter":chapter,"page":page,"units":q}),
    );
    r.seek(Position { chapter, page });
    let was_finished = l.finished.contains(&r.id);
    l.visit(r);
    if !was_finished && q < PRECISION {
        l.finished.remove(&r.id);
    }
    if let Some(saved) = l.progress.get_mut(&r.id) {
        saved.fraction = (chapter as f32 + q as f32 / PRECISION as f32) / r.titles.len() as f32;
    }
    Ok(())
}
pub fn step_chapter(r: &mut Reader, forward: bool) -> bool {
    let c = r.position.chapter;
    if forward && c + 1 < r.titles.len() {
        r.seek(Position {
            chapter: c + 1,
            page: 0,
        });
        true
    } else if !forward && c > 0 {
        r.seek(Position {
            chapter: c - 1,
            page: usize::MAX,
        });
        true
    } else {
        false
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn book() -> Reader {
        Reader::from_document(
            "x",
            super::super::Document {
                chapters: vec![super::super::Chapter {
                    title: "Глава".into(),
                    paragraphs: vec!["бабочка ".repeat(600)],
                }],
            },
            Position::default(),
        )
        .unwrap()
    }
    #[test]
    fn chapter_does_not_lose_utf8_or_spaces() {
        let r = book();
        assert_eq!(chapter_text(&r), "бабочка ".repeat(600));
    }
    #[test]
    fn scroll_reopens_and_only_end_marks_complete() {
        let mut r = book();
        let mut l = Library::default();
        for q in [0, 660000, 990000] {
            record(&mut l, &mut r, q).unwrap();
            assert_eq!(resume(&l, &r), q);
            assert!(!l.finished.contains("x"))
        }
        let copy = Library::decode(&l.encode().unwrap()).unwrap();
        assert_eq!(resume(&copy, &r), 990000);
        record(&mut l, &mut r, PRECISION).unwrap();
        assert!(l.finished.contains("x"));
        record(&mut l, &mut r, 0).unwrap();
        assert!(l.finished.contains("x"));
    }
    #[test]
    fn old_reader_pref_and_unknown_fields_survive() {
        let mut l = Library {
            legacy_v2: Some(
                json!({"state":{"settings":{"readerMode":"scroll","font":"mono","leading":1.9}}}),
            ),
            ..Default::default()
        };
        assert_eq!(
            view(&l),
            View {
                scroll: true,
                face: 2,
                warmth: 0
            }
        );
        let v = View {
            scroll: false,
            face: 3,
            warmth: 35,
        };
        set(&mut l, v).unwrap();
        assert_eq!(view(&l), v);
        assert_eq!(
            l.legacy_v2.as_ref().unwrap()["state"]["settings"]["leading"],
            1.9
        );
    }
    #[test]
    fn range_checks() {
        assert_eq!(units(f32::NAN), 0);
        assert_eq!(units(2.4), PRECISION);
        assert!(set(
            &mut Library::default(),
            View {
                scroll: true,
                face: 4,
                warmth: 0
            }
        )
        .is_err());
    }
}
