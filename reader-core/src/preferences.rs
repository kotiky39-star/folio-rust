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
    /// Межстрочный интервал как в обычной версии: 145, 165 или 190 (%).
    pub leading: u16,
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
        leading: match v["leading"].as_f64() {
            Some(x) if x < 1.55 => 145,
            Some(x) if x > 1.75 => 190,
            _ => 165,
        },
    }
}
pub fn set(l: &mut Library, v: View) -> Result<(), String> {
    if v.face > 3 || v.warmth > 45 || !matches!(v.leading, 145 | 165 | 190) {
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
    s.insert("leading".into(), json!(v.leading as f64 / 100.0));
    l.settings.serif = matches!(v.face, 0 | 3);
    Ok(())
}
/// Оформление приложения (0.6.0): акцент, тема по времени, онбординг, движение.
/// Хранится в тех же settings, что и остальное, и переживает облако/бэкап v2.
fn setting(l: &Library, key: &str) -> serde_json::Value {
    l.legacy_v2.as_ref().unwrap_or(&Value::Null)["state"]["settings"][key].clone()
}
fn put(l: &mut Library, key: &str, v: Value) -> Result<(), String> {
    table(l, "settings")?.insert(key.into(), v);
    Ok(())
}
pub fn accent(l: &Library) -> u8 {
    setting(l, "folioAccent").as_u64().unwrap_or(0).min(3) as u8
}
pub fn set_accent(l: &mut Library, v: u8) -> Result<(), String> {
    if v > 3 { return Err("Некорректный акцент".into()); }
    put(l, "folioAccent", json!(v))
}
pub fn theme_auto(l: &Library) -> bool { setting(l, "folioThemeAuto") == true }
pub fn set_theme_auto(l: &mut Library, on: bool) -> Result<(), String> {
    put(l, "folioThemeAuto", json!(on))
}
/// Тема по времени: 07:00–19:59 светлая, ночью тёмная; ручная тема — запасная.
pub fn effective_theme(manual: u8, auto: bool, hour: u32) -> u8 {
    if auto { if (7..20).contains(&hour) { 1 } else { 0 } } else { manual.min(2) }
}
pub fn motion(l: &Library) -> bool { setting(l, "folioMotion") != false }
pub fn set_motion(l: &mut Library, on: bool) -> Result<(), String> {
    put(l, "folioMotion", json!(on))
}
pub fn onboarded(l: &Library) -> bool { setting(l, "folioOnboarded") == true }
pub fn set_onboarded(l: &mut Library) -> Result<(), String> {
    put(l, "folioOnboarded", json!(true))
}
/// Онбординг — только совсем новому читателю; у кого уже есть прогресс,
/// приветствие при обновлении не всплывает.
pub fn needs_onboarding(l: &Library) -> bool {
    !onboarded(l) && l.progress.is_empty() && l.marks.is_empty() && l.favorites.is_empty()
}
pub fn greeting(hour: u32) -> &'static str {
    match hour { 5..=10 => "ДОБРОЕ УТРО", 11..=16 => "ДОБРЫЙ ДЕНЬ",
        17..=22 => "ДОБРЫЙ ВЕЧЕР", _ => "ДОБРОЙ НОЧИ" }
}

/// --- 0.7.0: автопрокрутка, скорость чтения, тап-зоны, тёплый фильтр ---
/// Скорость автопрокрутки: 0 выкл, 1 медленно, 2 обычно, 3 быстро.
pub fn autoscroll(l: &Library) -> u8 {
    setting(l, "folioAutoscroll").as_u64().unwrap_or(0).min(3) as u8
}
pub fn set_autoscroll(l: &mut Library, v: u8) -> Result<(), String> {
    if v > 3 { return Err("Некорректная скорость автопрокрутки".into()); }
    put(l, "folioAutoscroll", json!(v))
}
/// Секунд на один экран при автопрокрутке (0 = выключена).
pub fn autoscroll_screen_seconds(speed: u8) -> f32 {
    match speed { 1 => 48.0, 2 => 32.0, 3 => 20.0, _ => 0.0 }
}
/// Личная скорость чтения для оценки времени: 140/180/220 слов в минуту.
pub fn reading_wpm(l: &Library) -> u16 {
    match setting(l, "folioWpm").as_u64() { Some(140) => 140, Some(220) => 220, _ => 180 }
}
pub fn set_reading_wpm(l: &mut Library, wpm: u16) -> Result<(), String> {
    if !matches!(wpm, 140 | 180 | 220) { return Err("Некорректная скорость чтения".into()); }
    put(l, "folioWpm", json!(wpm))
}
fn minutes_label(words: usize, wpm: u16) -> String {
    let mins = (words as f32 / wpm.max(1) as f32).ceil() as u64;
    if mins < 1 { "меньше минуты".into() }
    else if mins < 60 { format!("~{mins} мин") }
    else if mins % 60 == 0 { format!("~{} ч", mins / 60) }
    else { format!("~{} ч {} мин", mins / 60, mins % 60) }
}
/// «До конца главы ~12 мин · до конца книги ~2 ч 10 мин».
pub fn eta_label(chapter_words: usize, book_words: usize, wpm: u16) -> String {
    if book_words == 0 { return "Книга дочитана".into(); }
    format!("До конца главы {} · до конца книги {}",
        minutes_label(chapter_words, wpm), minutes_label(book_words, wpm))
}
/// Тап-зоны наоборот (для левой руки) и защита от случайных касаний.
pub fn tap_swap(l: &Library) -> bool { setting(l, "folioTapSwap") == true }
pub fn set_tap_swap(l: &mut Library, on: bool) -> Result<(), String> {
    put(l, "folioTapSwap", json!(on))
}
pub fn tap_lock(l: &Library) -> bool { setting(l, "folioTapLock") == true }
pub fn set_tap_lock(l: &mut Library, on: bool) -> Result<(), String> {
    put(l, "folioTapLock", json!(on))
}
/// Тёплый фильтр по расписанию: вечером и ночью не ниже 25%.
pub fn warm_auto(l: &Library) -> bool { setting(l, "folioWarmAuto") == true }
pub fn set_warm_auto(l: &mut Library, on: bool) -> Result<(), String> {
    put(l, "folioWarmAuto", json!(on))
}
pub fn effective_warmth(manual: u8, auto: bool, hour: u32) -> u8 {
    if auto && !(7..20).contains(&hour) { manual.max(25) } else { manual }
}
/// Грубая оценка сложности английского текста по выборке: длина слов и фраз.
/// Честная эвристика для выбора книги, а не экзамен CEFR.
pub fn english_level(sample: &str) -> Option<&'static str> {
    let words: Vec<&str> = sample.split_whitespace().take(4000).collect();
    if words.len() < 200 { return None; }
    let letters: usize = words.iter()
        .map(|w| w.chars().filter(|c| c.is_alphabetic()).count()).sum();
    let avg = letters as f32 / words.len() as f32;
    let long = words.iter()
        .filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 8).count();
    let long_share = long as f32 / words.len() as f32;
    let sentences = sample.matches(['.', '!', '?']).count().max(1);
    let per_sentence = words.len() as f32 / sentences as f32;
    let score = avg + long_share * 6.0 + (per_sentence / 18.0).min(1.5);
    Some(if score < 5.4 { "A2" } else if score < 6.2 { "B1" }
        else if score < 7.0 { "B2" } else { "C1" })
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
                warmth: 0,
                leading: 190
            }
        );
        let v = View {
            scroll: false,
            face: 3,
            warmth: 35,
            leading: 190,
        };
        set(&mut l, v).unwrap();
        assert_eq!(view(&l), v);
        assert_eq!(
            l.legacy_v2.as_ref().unwrap()["state"]["settings"]["leading"],
            1.9
        );
    }
    #[test]
    fn accent_auto_theme_onboarding_roundtrip() {
        let mut l = Library::default();
        assert!(needs_onboarding(&l));
        assert_eq!(accent(&l), 0);
        set_accent(&mut l, 2).unwrap();
        set_theme_auto(&mut l, true).unwrap();
        set_motion(&mut l, false).unwrap();
        assert!(set_accent(&mut l, 4).is_err());
        let copy = Library::decode(&l.encode().unwrap()).unwrap();
        assert_eq!(accent(&copy), 2);
        assert!(theme_auto(&copy));
        assert!(!motion(&copy));
        assert_eq!(effective_theme(2, true, 12), 1);
        assert_eq!(effective_theme(2, true, 23), 0);
        assert_eq!(effective_theme(2, true, 6), 0);
        assert_eq!(effective_theme(2, false, 12), 2);
        assert_eq!(greeting(8), "ДОБРОЕ УТРО");
        assert_eq!(greeting(2), "ДОБРОЙ НОЧИ");
        set_onboarded(&mut l).unwrap();
        assert!(!needs_onboarding(&l));
        let mut veteran = Library::default();
        veteran.favorites.insert("alice".into());
        assert!(!needs_onboarding(&veteran));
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
                warmth: 0,
                leading: 165
            }
        )
        .is_err());
    }
    #[test]
    fn reader_comfort_settings_roundtrip() {
        let mut l = Library::default();
        assert_eq!(autoscroll(&l), 0);
        assert_eq!(reading_wpm(&l), 180);
        set_autoscroll(&mut l, 2).unwrap();
        set_reading_wpm(&mut l, 220).unwrap();
        set_tap_swap(&mut l, true).unwrap();
        set_tap_lock(&mut l, true).unwrap();
        set_warm_auto(&mut l, true).unwrap();
        assert!(set_autoscroll(&mut l, 4).is_err());
        assert!(set_reading_wpm(&mut l, 999).is_err());
        let copy = Library::decode(&l.encode().unwrap()).unwrap();
        assert_eq!(autoscroll(&copy), 2);
        assert_eq!(reading_wpm(&copy), 220);
        assert!(tap_swap(&copy) && tap_lock(&copy) && warm_auto(&copy));
        assert_eq!(autoscroll_screen_seconds(0), 0.0);
        assert!(autoscroll_screen_seconds(3) < autoscroll_screen_seconds(1));
        assert_eq!(effective_warmth(0, true, 22), 25);
        assert_eq!(effective_warmth(40, true, 22), 40);
        assert_eq!(effective_warmth(0, true, 12), 0);
        assert_eq!(effective_warmth(0, false, 22), 0);
        assert_eq!(eta_label(1800, 23400, 180),
            "До конца главы ~10 мин · до конца книги ~2 ч 10 мин");
        assert_eq!(eta_label(0, 0, 180), "Книга дочитана");
        let easy = "The cat sat on the mat. ".repeat(60);
        assert_eq!(english_level(&easy), Some("A2"));
        assert_eq!(english_level("too short"), None);
    }
}
