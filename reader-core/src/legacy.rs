//! Original «Свеча» v2 JSON interchange. All changes are staged into a new
//! Library: parsing invalid input cannot mutate the open library. Known
//! chapter scroll ratios are projected to native pages; untouched original
//! ratios and extra state/metadata are retained for forwarding.
use super::{paginate, Chapter, Document, Import, Library, Mark, Position, Saved, Settings};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

const LIMIT: usize = 60 * 1024 * 1024; // same maximum accepted by the original importer
const LOCAL_PREFIX: &str = "ext:folio-rust:";
type Obj = Map<String, Value>;

fn object<'a>(v: &'a Value, what: &str) -> Result<&'a Obj, String> {
    v.as_object()
        .ok_or_else(|| format!("Некорректное поле: {what}"))
}
fn opt_obj<'a>(v: Option<&'a Value>, what: &str) -> Result<Option<&'a Obj>, String> {
    v.map(|v| object(v, what)).transpose()
}
fn table<'a>(obj: &'a mut Obj, key: &str) -> Result<&'a mut Obj, String> {
    obj.entry(key.to_string())
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| format!("Некорректное поле: {key}"))
}
fn unsigned(v: Option<&Value>, default: u64) -> Result<u64, String> {
    v.map(|x| {
        x.as_u64()
            .ok_or_else(|| "Ожидалось целое неотрицательное число".into())
    })
    .unwrap_or(Ok(default))
}
fn valid_id(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= 1024 && !id.chars().any(char::is_control)
}
fn local_id(id: &str) -> bool {
    id.strip_prefix("user-")
        .is_some_and(|s| s.parse::<u64>().is_ok_and(|v| v > 0 && v.to_string() == s))
}
fn ext_name(id: &str) -> String {
    if local_id(id) {
        format!("{LOCAL_PREFIX}{id}")
    } else {
        id.to_owned()
    }
}
fn ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}
fn iso(ms: u64) -> String {
    // Proleptic Gregorian conversion for modern Unix timestamps (UTC).
    let sec = ms / 1000;
    let z = (sec / 86400) as i64 + 719468;
    let era = z.div_euclid(146097);
    let day = z - era * 146097;
    let yoe = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let y = yoe + era * 400;
    let doy = day - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        sec / 3600 % 24,
        sec / 60 % 60,
        sec % 60,
        ms % 1000
    )
}
fn page_counts(chapters: &[Chapter]) -> Vec<usize> {
    chapters
        .iter()
        .map(|c| paginate(&c.paragraphs.join("\n\n")).len())
        .collect()
}
struct Geometry<'a, F> {
    imports: &'a BTreeMap<String, Import>,
    bundled: F,
    cache: BTreeMap<String, Option<Vec<usize>>>,
}
impl<'a, F: Fn(&str) -> Option<&'static str>> Geometry<'a, F> {
    fn get(&mut self, id: &str) -> Result<Option<&[usize]>, String> {
        if !self.cache.contains_key(id) {
            let counts = if let Some(book) = self.imports.get(id) {
                Some(page_counts(&book.chapters))
            } else if let Some(raw) = (self.bundled)(id) {
                let doc: Document =
                    serde_json::from_str(raw).map_err(|e| format!("Ошибка каталога: {e}"))?;
                Some(page_counts(&doc.chapters))
            } else {
                None
            };
            if counts.as_ref().is_some_and(Vec::is_empty) {
                return Err("Пустое оглавление".into());
            }
            self.cache.insert(id.into(), counts);
        }
        Ok(self.cache[id].as_deref())
    }
}
fn pos(v: &Value, counts: &[usize]) -> Result<(Position, f64), String> {
    let obj = object(v, "позиция")?;
    let c = usize::try_from(unsigned(obj.get("chapter"), 0)?)
        .map_err(|_| "Слишком большой номер главы")?;
    let pages = *counts.get(c).ok_or("Позиция указывает за пределы книги")?;
    let ratio = match obj.get("ratio") {
        Some(v) => v
            .as_f64()
            .filter(|x| (0.0..=1.0).contains(x))
            .ok_or("Позиция должна быть от 0 до 1")?,
        None => 0.0,
    };
    let page = ((ratio * pages as f64).floor() as usize).min(pages - 1);
    Ok((Position { chapter: c, page }, ratio))
}
fn ratio(p: Position, counts: &[usize]) -> Result<f64, String> {
    let n = *counts.get(p.chapter).ok_or("Глава отсутствует")?;
    if p.page >= n {
        return Err("Страница отсутствует".into());
    }
    Ok(if p.chapter + 1 == counts.len() && p.page + 1 == n {
        1.0
    } else {
        p.page as f64 / n as f64
    })
}
fn place_out(m: &mut Obj, p: Position, counts: &[usize]) -> Result<(), String> {
    let old = pos(&Value::Object(m.clone()), counts)
        .ok()
        .filter(|(old, _)| *old == p);
    if old.is_none() || !m.contains_key("ratio") {
        m.insert("ratio".into(), json!(ratio(p, counts)?));
    }
    m.insert("chapter".into(), json!(p.chapter));
    Ok(())
}
fn read_settings(v: &Value) -> Settings {
    let theme = match v["theme"].as_str() {
        Some("paper" | "news") => 1,
        Some("parchment") => 2,
        _ => 0,
    };
    let margin = match v["margins"].as_str() {
        Some("wide") => 24,
        Some("narrow") => 6,
        _ => 12,
    };
    let margin = v["folioRustMargin"]
        .as_u64()
        .map(|x| x.clamp(4, 32) as u8)
        .filter(|&x| margin_label(x) == margin_label(margin))
        .unwrap_or(margin);
    Settings {
        font: v["fontSize"].as_u64().unwrap_or(19).clamp(12, 36) as u8,
        theme,
        serif: !matches!(v["font"].as_str(), Some("sans" | "mono")),
        margin,
    }
}
fn margin_label(v: u8) -> &'static str {
    if v <= 8 {
        "narrow"
    } else if v >= 20 {
        "wide"
    } else {
        "normal"
    }
}
fn export_settings(st: &mut Obj, l: &Library) -> Result<(), String> {
    let m = table(st, "settings")?;
    let old = read_settings(&Value::Object(m.clone()));
    let s = &l.settings;
    if s.font != old.font || !m.contains_key("fontSize") {
        m.insert("fontSize".into(), json!(s.font));
    }
    if s.theme != old.theme || !m.contains_key("theme") {
        m.insert(
            "theme".into(),
            json!(match s.theme {
                1 => "paper",
                2 => "parchment",
                _ => "night",
            }),
        );
    }
    if s.serif != old.serif || !m.contains_key("font") {
        m.insert("font".into(), json!(if s.serif { "serif" } else { "sans" }));
    }
    if s.margin != old.margin || !m.contains_key("margins") {
        m.insert("margins".into(), json!(margin_label(s.margin)));
        m.insert("folioRustMargin".into(), json!(s.margin));
    }
    Ok(())
}

pub fn import_v2(
    raw: &str,
    bundled: impl Fn(&str) -> Option<&'static str>,
) -> Result<Library, String> {
    if raw.len() > LIMIT {
        return Err("Резервная копия превышает 60 МиБ".into());
    }
    let mut envelope: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    if envelope["app"] != "svecha" || envelope["version"].as_u64() != Some(2) {
        return Err("Ожидалась резервная копия Свечи v2".into());
    }
    let mut l = Library::default();
    let mut ids: BTreeMap<String, String> = BTreeMap::new();
    if let Some(records) = envelope.get_mut("extBooks") {
        for rec in records
            .as_array_mut()
            .ok_or("Список загруженных книг повреждён")?
        {
            let id = rec["id"].as_str().ok_or("Нет ID книги")?.to_owned();
            if !id.starts_with("ext:")
                || !valid_id(&id)
                || rec["meta"]["id"].as_str() != Some(id.as_str())
                || bundled(&id).is_some()
            {
                return Err("Несогласованный ID загруженной книги".into());
            }
            let native = id
                .strip_prefix(LOCAL_PREFIX)
                .filter(|x| local_id(x) && rec["meta"]["folioRustLocalId"].as_str() == Some(*x))
                .unwrap_or(&id)
                .to_owned();
            let title = rec["meta"]["title"]
                .as_str()
                .filter(|x| !x.trim().is_empty())
                .ok_or("У загруженной книги нет названия")?
                .to_owned();
            let chapters = rec
                .get_mut("chapters")
                .and_then(Value::as_array_mut)
                .filter(|x| !x.is_empty())
                .ok_or("У загруженной книги нет глав")?;
            let mut body = Vec::with_capacity(chapters.len());
            for ch in chapters.iter_mut() {
                let obj = ch.as_object_mut().ok_or("Глава не является объектом")?;
                let title = obj
                    .remove("title")
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .ok_or("Нет названия главы")?;
                let paragraphs: Vec<String> =
                    serde_json::from_value(obj.remove("paragraphs").ok_or("Нет абзацев")?)
                        .map_err(|_| "Некорректные абзацы")?;
                body.push(Chapter { title, paragraphs });
            }
            if l.imports
                .insert(
                    native.clone(),
                    Import {
                        title,
                        chapters: body,
                    },
                )
                .is_some()
            {
                return Err("Повтор ID книги".into());
            }
            ids.insert(id, native);
        }
    }
    let id_of = |raw: &str| ids.get(raw).cloned().unwrap_or_else(|| raw.to_owned());
    let mut geo = Geometry {
        imports: &l.imports,
        bundled,
        cache: BTreeMap::new(),
    };
    let st = object(&envelope["state"], "state")?;
    // Real v2 exports always carry these four defaults. Do not treat an
    // incomplete/mistyped backup as an explicit request to erase all data.
    for key in ["progress", "bookmarks", "favorites", "settings"] {
        if !st.contains_key(key) {
            return Err(format!("Неполная резервная копия: нет {key}"));
        }
    }
    if let Some(settings) = st.get("settings") {
        object(settings, "settings")?;
    }
    l.settings = read_settings(st.get("settings").unwrap_or(&Value::Null));
    if let Some(favs) = st.get("favorites") {
        for v in favs.as_array().ok_or("Повреждено избранное")? {
            let id = v
                .as_str()
                .filter(|x| valid_id(x))
                .ok_or("Некорректное избранное")?;
            l.favorites.insert(id_of(id));
        }
    }
    for (id, v) in opt_obj(st.get("progress"), "progress")?
        .into_iter()
        .flatten()
    {
        if !valid_id(id) {
            return Err("Недопустимый ID прогресса".into());
        }
        let id = id_of(id);
        if let Some(counts) = geo.get(&id)? {
            let (p, r) = pos(v, counts)?;
            let last = unsigned(v.get("updated"), 0)?;
            l.progress.insert(
                id,
                Saved {
                    pos: p,
                    fraction: ((p.chapter as f64 + r) / counts.len() as f64) as f32,
                    last,
                },
            );
            l.sequence = l.sequence.max(last);
        }
    }
    for (id, arr) in opt_obj(st.get("bookmarks"), "bookmarks")?
        .into_iter()
        .flatten()
    {
        let records = arr.as_array().ok_or("Некорректные закладки")?;
        if !valid_id(id) {
            return Err("Недопустимый ID закладки".into());
        }
        let id = id_of(id);
        if let Some(counts) = geo.get(&id)? {
            for m in records {
                let (p, _) = pos(m, counts)?;
                let label = m["excerpt"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Глава {} · стр. {}", p.chapter + 1, p.page + 1));
                l.marks.push(Mark {
                    id: id.clone(),
                    pos: p,
                    label,
                    note: m["folioRustNote"].as_str().unwrap_or("").into(),
                });
            }
        }
    }
    if let Some(stats) = opt_obj(st.get("stats"), "stats")? {
        if let Some(done) = opt_obj(stats.get("finished"), "stats.finished")? {
            l.finished.extend(done.keys().map(|id| id_of(id)));
        }
    }
    l.legacy_v2 = Some(envelope);
    Ok(l)
}

pub fn export_v2(
    l: &Library,
    bundled: impl Fn(&str) -> Option<&'static str>,
) -> Result<String, String> {
    let now = ms();
    let mut envelope = l.legacy_v2.clone().unwrap_or_else(|| json!({"state":{}}));
    let env = envelope
        .as_object_mut()
        .ok_or("Повреждены метаданные исходной копии")?;
    let prior = env.remove("extBooks").unwrap_or_else(|| json!([]));
    let mut records: BTreeMap<String, Value> = prior
        .as_array()
        .ok_or("Повреждён список книг")?
        .iter()
        .filter_map(|v| Some((v["id"].as_str()?.to_owned(), v.clone())))
        .collect();
    let mut out = Vec::with_capacity(l.imports.len());
    let mut exported = BTreeSet::new();
    let mut mapping = BTreeMap::new();
    for (id, book) in &l.imports {
        let wire = ext_name(id);
        if !wire.starts_with("ext:") || !valid_id(&wire) || !exported.insert(wire.clone()) {
            return Err("Несовместимый или повторный ID книги".into());
        }
        mapping.insert(wire.clone(), id.clone());
        let mut rec = records.remove(&wire).unwrap_or_else(|| json!({}));
        rec["id"] = json!(wire);
        if rec["meta"].is_null() {
            rec["meta"] = json!({});
        }
        let meta = rec["meta"]
            .as_object_mut()
            .ok_or("Повреждены метаданные книги")?;
        meta.insert("id".into(), json!(wire));
        meta.insert("title".into(), json!(book.title));
        if local_id(id) {
            meta.insert("folioRustLocalId".into(), json!(id));
        }
        let mut old_chs = rec
            .get_mut("chapters")
            .map(Value::take)
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .into_iter();
        rec["chapters"] = Value::Array(
            book.chapters
                .iter()
                .map(|ch| {
                    let mut m = old_chs
                        .next()
                        .and_then(|v| v.as_object().cloned())
                        .unwrap_or_default();
                    m.insert("title".into(), json!(ch.title));
                    m.insert("paragraphs".into(), json!(ch.paragraphs));
                    Value::Object(m)
                })
                .collect(),
        );
        out.push(rec);
    }
    env.insert("extBooks".into(), Value::Array(out));
    let st = table(env, "state")?;
    export_settings(st, l)?;
    let wire_native = |wire: &str| {
        mapping
            .get(wire)
            .map(String::as_str)
            .unwrap_or(wire)
            .to_owned()
    };
    st.insert(
        "favorites".into(),
        json!(l
            .favorites
            .iter()
            .map(|id| ext_name(id))
            .collect::<Vec<_>>()),
    );
    let mut geo = Geometry {
        imports: &l.imports,
        bundled,
        cache: BTreeMap::new(),
    };
    let progs = table(st, "progress")?;
    // Unknown-book progress from a cloud-only backup is not deleted.
    let mut removed = Vec::new();
    for wire in progs.keys() {
        let id = wire_native(wire);
        if geo.get(&id)?.is_some() && !l.progress.contains_key(&id) {
            removed.push(wire.clone());
        }
    }
    for key in removed {
        progs.remove(&key);
    }
    for (id, s) in &l.progress {
        if let Some(counts) = geo.get(id)? {
            let m = table(progs, &ext_name(id))?;
            place_out(m, s.pos, counts)?;
            if m.get("updated").and_then(Value::as_u64) != Some(s.last) {
                let ts = if s.last > 1_000_000_000_000 {
                    s.last
                } else {
                    now.saturating_sub(l.sequence.saturating_sub(s.last))
                };
                m.insert("updated".into(), json!(ts));
            }
        }
    }
    let marks = table(st, "bookmarks")?;
    let mut old_marks = BTreeMap::new();
    for wire in marks.keys().cloned().collect::<Vec<_>>() {
        let id = wire_native(&wire);
        if let Some(counts) = geo.get(&id)? {
            for (n, m) in marks
                .remove(&wire)
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
                .into_iter()
                .enumerate()
            {
                if let Ok((p, _)) = pos(&m, counts) {
                    old_marks
                        .entry((id.clone(), p))
                        .or_insert_with(Vec::new)
                        .push((n, m));
                }
            }
        }
    }
    for (n, m) in l.marks.iter().enumerate() {
        let Some(counts) = geo.get(&m.id)? else {
            return Err("Закладка без локальной книги".into());
        };
        let raw = old_marks
            .get_mut(&(m.id.clone(), m.pos))
            .filter(|v| !v.is_empty())
            .map(|v| {
                let idx = v
                    .iter()
                    .position(|(_, x)| x["excerpt"].as_str() == Some(m.label.as_str()))
                    .unwrap_or(0);
                v.remove(idx).1
            })
            .unwrap_or_else(|| json!({"id":format!("rust-{now}-{n}"),"created":now}));
        let mut r = raw
            .as_object()
            .cloned()
            .ok_or("Некорректная запись закладки")?;
        place_out(&mut r, m.pos, counts)?;
        r.insert("excerpt".into(), json!(m.label));
        if !m.note.is_empty() || r.contains_key("folioRustNote") {
            r.insert("folioRustNote".into(), json!(m.note));
        }
        marks
            .entry(ext_name(&m.id))
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or("Некорректные закладки")?
            .push(Value::Object(r));
    }
    let done = table(table(st, "stats")?, "finished")?;
    done.retain(|wire, _| l.finished.contains(&wire_native(wire)));
    for id in &l.finished {
        done.entry(ext_name(id)).or_insert(json!(now));
    }
    env.insert("app".into(), json!("svecha"));
    env.insert("version".into(), json!(2));
    env.insert("exportedAt".into(), json!(iso(now)));
    let out = serde_json::to_string(&envelope).map_err(|e| e.to_string())?;
    if out.len() > LIMIT {
        return Err("Экспорт превышает 60 МиБ исходного приложения".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn no_bundled(_: &str) -> Option<&'static str> {
        None
    }
    fn ref_books(id: &str) -> Option<&'static str> {
        match id {
            "pride" => Some(include_str!("../../assets/books/pride.json")),
            _ => None,
        }
    }
    fn fixture() -> Value {
        json!({
            "app":"svecha","version":2,"exportedAt":"2026-12-22T01:02:03.000Z",
            "futureEnvelope":{"preserve":true},
            "state":{
                "settings":{"theme":"oled","fontSize":22,"font":"mono","leading":1.9,"warmth":20,"margins":"wide"},
                "progress":{"pride":{"chapter":60,"ratio":0.654,"updated":1700000000000u64,"layoutRevision":4},
                    "ext:ia:пример":{"chapter":1,"ratio":0.45,"updated":1700000000001u64},"ext:missing":{"chapter":9,"ratio":0.5}},
                "bookmarks":{"ext:ia:пример":[{"id":"a","chapter":0,"ratio":0.31,"created":3,"excerpt":"До берега","tag":"бумага"}]},
                "favorites":["ext:ia:пример","pride"],"highlights":[{"id":18,"note":"Смысл","text":"Возврат"}],
                "cards":[{"word":"берег","known":true}],"collections":{"Мои":["pride","ext:ia:пример"]},
                "stats":{"goal":25,"days":{"2026-12-20":750},"finished":{"pride":1760000000000u64}}
            },"extBooks":[{"id":"ext:ia:пример","meta":{"id":"ext:ia:пример","title":"Тихая вода","author":"Автор","license":"PD"},
                "downloadInfo":{"edition":3},"chapters":[{"title":"Вступление","paragraphs":["До берега","🦋"],"annotation":"v3"},
                    {"title":"Финал","paragraphs":["Ясно."]}]}]})
    }
    #[test]
    fn original_to_native_to_disk_to_original_preserves_opaque_and_subpage_data() {
        let src = fixture();
        let lib = import_v2(&src.to_string(), ref_books).unwrap();
        assert_eq!(lib.imports["ext:ia:пример"].chapters[0].paragraphs[1], "🦋");
        assert_eq!(lib.progress["pride"].pos.chapter, 60);
        let round = Library::decode(&lib.encode().unwrap()).unwrap();
        let back: Value = serde_json::from_str(&export_v2(&round, ref_books).unwrap()).unwrap();
        assert_eq!(back["state"], src["state"]);
        assert_eq!(back["extBooks"], src["extBooks"]);
        assert_eq!(back["futureEnvelope"], src["futureEnvelope"]);
    }
    #[test]
    fn original_bookmarks_removed_and_edited_by_native_ui_stay_removed_or_edited() {
        let mut l = import_v2(&fixture().to_string(), ref_books).unwrap();
        l.marks[0].note = "важно".into();
        l.settings.theme = 2;
        l.favorites.remove("pride");
        let s = export_v2(&l, ref_books).unwrap();
        let back: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(back["state"]["settings"]["theme"], "parchment");
        assert_eq!(back["state"]["settings"]["font"], "mono");
        assert_eq!(
            back["state"]["bookmarks"]["ext:ia:пример"][0]["folioRustNote"],
            "важно"
        );
        assert_eq!(back["state"]["bookmarks"]["ext:ia:пример"][0]["created"], 3);
        assert_eq!(back["state"]["favorites"], json!(["ext:ia:пример"]));
        l.marks.clear();
        let clean: Value = serde_json::from_str(&export_v2(&l, ref_books).unwrap()).unwrap();
        assert!(clean["state"]["bookmarks"]["ext:ia:пример"].is_null());
        assert_eq!(clean["state"]["progress"]["ext:missing"]["chapter"], 9);
    }
    #[test]
    fn native_imported_txt_exports_as_original_readable_ext_book_and_returns_to_its_id() {
        let mut l = Library::default();
        let id = l.import_txt("Поэма", "Один\nДва 🦋").unwrap();
        let mut r = super::super::Reader::from_document(
            &id,
            Document {
                chapters: l.imports[&id].chapters.clone(),
            },
            Position::default(),
        )
        .unwrap();
        r.seek(Position::default());
        l.visit(&r);
        l.toggle_mark(&r, "да");
        l.favorites.insert(id.clone());
        let raw = export_v2(&l, no_bundled).unwrap();
        let v: Value = serde_json::from_str(&raw).unwrap();
        let wire = v["extBooks"][0]["id"].as_str().unwrap();
        assert!(wire.starts_with("ext:"));
        assert_eq!(v["extBooks"][0]["meta"]["id"], wire);
        assert_eq!(v["state"]["favorites"][0], wire);
        let b = import_v2(&raw, no_bundled).unwrap();
        assert!(b.imports.contains_key(&id));
        assert_eq!(b.marks[0].id, id);
        assert_eq!(b.marks[0].note, "да");
        assert!(b.favorites.contains(&id));
        assert!(b.finished.contains(&id));
    }
    #[test]
    fn invalid_version_chapters_ids_bounds_and_mangled_shapes_are_not_accepted() {
        for n in 0..10 {
            let mut f = fixture();
            match n {
                0 => f["version"] = json!(9),
                1 => f["app"] = json!("scroll"),
                2 => f["extBooks"][0]["meta"]["id"] = json!("ext:other"),
                3 => {
                    let first = f["extBooks"][0].clone();
                    f["extBooks"].as_array_mut().unwrap().push(first);
                }
                4 => f["state"]["progress"]["pride"]["chapter"] = json!(61),
                5 => f["state"]["progress"]["pride"]["ratio"] = json!(1.01),
                6 => f["extBooks"][0]["chapters"][0]["paragraphs"] = json!("текст"),
                7 => f["state"]["favorites"] = json!({}),
                8 => f["state"]["bookmarks"]["pride"] = json!({}),
                _ => f["extBooks"][0]["chapters"] = json!([]),
            }
            assert!(import_v2(&f.to_string(), ref_books).is_err(), "case {n}");
        }
    }
    #[test]
    fn reserved_native_id_conflict_is_rejected_rather_than_overwritten() {
        let mut l = Library::default();
        let id = l.import_txt("A", "Я").unwrap();
        let book = l.imports[&id].clone();
        l.imports.insert(ext_name(&id), book);
        assert!(export_v2(&l, no_bundled).is_err());
    }
    #[test]
    fn truncated_state_header_cannot_erase_the_current_library() {
        let v = json!({"app":"svecha","version":2,"state":{},"extBooks":[]});
        assert!(import_v2(&v.to_string(), no_bundled).is_err());
    }
    #[test]
    fn export_timestamp_is_original_compatible_utc() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1709164800001), "2024-02-29T00:00:00.001Z");
    }
}
