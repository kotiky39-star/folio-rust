//! Mutate the documented v2 sections in place: older backup fields not used by Rust survive.
use super::{norm, Library};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

fn state(l: &Library) -> Option<&Map<String, Value>> {
    l.legacy_v2.as_ref()?.get("state")?.as_object()
}
fn state_mut(l: &mut Library) -> Result<&mut Map<String, Value>, String> {
    let env = l
        .legacy_v2
        .get_or_insert_with(|| json!({"state":{}}))
        .as_object_mut()
        .ok_or("Неверная оболочка данных")?;
    env.entry("state")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| "Неверный формат данных".into())
}
fn obj<'a>(l: &'a mut Library, name: &str) -> Result<&'a mut Map<String, Value>, String> {
    state_mut(l)?
        .entry(name)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| format!("Повреждено поле {name}"))
}
fn array<'a>(l: &'a mut Library, name: &str) -> Result<&'a mut Vec<Value>, String> {
    state_mut(l)?
        .entry(name)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| format!("Повреждено поле {name}"))
}
fn list<'a>(l: &'a Library, name: &str) -> &'a [Value] {
    state(l)
        .and_then(|s| s.get(name))
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[])
}
fn wire(id: &str) -> String {
    if id.starts_with("user-") {
        format!("ext:folio-rust:{id}")
    } else {
        id.into()
    }
}
fn native(l: &Library, id: &str) -> String {
    id.strip_prefix("ext:folio-rust:")
        .filter(|short| l.imports.contains_key(*short))
        .unwrap_or(id)
        .to_owned()
}
pub fn collections(l: &Library) -> BTreeMap<String, Vec<String>> {
    state(l)
        .and_then(|s| s.get("collections")?.as_object())
        .into_iter()
        .flatten()
        .map(|(k, v)| {
            (
                k.clone(),
                v.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.as_str().map(|s| native(l, s)))
                    .collect(),
            )
        })
        .collect()
}
pub fn add_to(l: &mut Library, name: &str, id: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err("Название коллекции: 1–80 знаков".into());
    }
    let c = obj(l, "collections")?;
    let key = c
        .keys()
        .find(|k| norm(k) == norm(name))
        .cloned()
        .unwrap_or(name.into());
    let ids = c
        .entry(key)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or("Повреждена коллекция")?;
    let key = wire(id);
    if !ids.iter().any(|v| v == &key) {
        ids.push(key.into())
    };
    Ok(())
}
pub fn rename(l: &mut Library, name: &str, new: &str) -> Result<(), String> {
    let new = new.trim();
    if new.is_empty() || new.chars().count() > 80 {
        return Err("Название коллекции: 1–80 знаков".into());
    }
    let c = obj(l, "collections")?;
    if c.keys().any(|k| k != name && norm(k) == norm(new)) {
        return Err("Такая коллекция уже есть".into());
    }
    let ids = c.remove(name).ok_or("Коллекция не найдена")?;
    c.insert(new.into(), ids);
    Ok(())
}
pub fn remove_collection(l: &mut Library, name: &str) -> Result<(), String> {
    obj(l, "collections")?
        .remove(name)
        .ok_or("Коллекция не найдена")?;
    Ok(())
}

pub struct Quote {
    pub id: String,
    pub chapter: usize,
    pub text: String,
    pub note: String,
}
pub fn quotes(l: &Library) -> Vec<Quote> {
    list(l, "highlights")
        .iter()
        .filter_map(|q| {
            Some(Quote {
                id: native(l, q["bookId"].as_str()?),
                chapter: q["chapter"].as_u64().unwrap_or(0) as usize,
                text: q["text"].as_str()?.into(),
                note: q["note"].as_str().unwrap_or("").into(),
            })
        })
        .collect()
}
pub fn quote(
    l: &mut Library,
    id: &str,
    ch: usize,
    selected: &str,
    note: &str,
    ts: u64,
) -> Result<(), String> {
    let text = selected.trim();
    if text.is_empty() || text.chars().count() > 600 {
        return Err("Выделите от 1 до 600 символов".into());
    }
    let a = array(l, "highlights")?;
    let n = a
        .iter()
        .filter_map(|v| v["id"].as_u64())
        .max()
        .map_or(ts, |m| ts.max(m.saturating_add(1)));
    a.insert(
        0,
        json!({"id":n,"created":ts,"bookId":wire(id),"chapter":ch,"text":text,"note":note.trim()}),
    );
    Ok(())
}
pub fn unquote(l: &mut Library, index: usize) -> Result<(), String> {
    let a = array(l, "highlights")?;
    let ix = a
        .iter()
        .enumerate()
        .filter(|(_, v)| v["bookId"].is_string() && v["text"].is_string())
        .nth(index)
        .map(|x| x.0)
        .ok_or("Цитата не найдена")?;
    a.remove(ix);
    Ok(())
}
pub fn card(l: &mut Library, word: &str, tr: &str, ts: u64) -> Result<(), String> {
    let (w, t) = (word.trim(), tr.trim());
    if w.is_empty() || t.is_empty() || w.chars().count() > 600 || t.chars().count() > 1200 {
        return Err("Нужны слово и перевод".into());
    }
    let c = array(l, "cards")?;
    if c.iter()
        .any(|v| v["word"].as_str().is_some_and(|x| norm(x) == norm(w)))
    {
        return Err("Карточка уже существует".into());
    }
    c.insert(0, json!({"id":ts,"word":w,"translation":t,"known":false}));
    Ok(())
}
pub fn deck(l: &Library) -> Vec<(usize, String, String)> {
    list(l, "cards")
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            if c["known"].as_bool().unwrap_or_default() {
                return None;
            }
            Some((
                i,
                c["word"].as_str()?.into(),
                c["translation"].as_str()?.into(),
            ))
        })
        .collect()
}
pub fn review(l: &mut Library, idx: usize, action: i32, ts: u64) -> Result<(), String> {
    let c = array(l, "cards")?;
    let v = c.get_mut(idx).ok_or("Карточка не найдена")?;
    match action {
        0 | 1 => {
            v["known"] = (action == 1).into();
            v["due"] = ts
                .saturating_add(if action == 1 { 259200000 } else { 86400000 })
                .into();
        }
        2 => {
            c.remove(idx);
        }
        _ => return Err("Неверное действие".into()),
    };
    Ok(())
}
pub fn goal(l: &Library) -> u64 {
    state(l)
        .and_then(|s| s.get("stats")?["goal"].as_u64())
        .unwrap_or(20)
        .clamp(1, 1440)
}
pub fn set_goal(l: &mut Library, minutes: u64) -> Result<(), String> {
    obj(l, "stats")?.insert("goal".into(), minutes.clamp(1, 1440).into());
    Ok(())
}
pub fn seconds(l: &Library, key: &str) -> u64 {
    state(l)
        .and_then(|s| s.get("stats")?["days"][key].as_u64())
        .unwrap_or(0)
}
pub fn tick(l: &mut Library, date: &str, delta: u64) -> Result<(), String> {
    let st = obj(l, "stats")?;
    let days = st
        .entry("days")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or("Повреждён календарь")?;
    let val = days
        .get(date)
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .saturating_add(delta);
    days.insert(date.into(), val.into());
    Ok(())
}
pub fn total_seconds(l: &Library) -> u64 {
    state(l)
        .and_then(|s| s.get("stats")?["days"].as_object())
        .into_iter()
        .flat_map(|days| days.values().filter_map(Value::as_u64))
        .fold(0, u64::saturating_add)
}
pub fn volume_pages(l: &Library) -> bool {
    state(l)
        .and_then(|s| s.get("settings")?["folioRustVolumePages"].as_bool())
        .unwrap_or(false)
}
pub fn set_volume_pages(l: &mut Library, on: bool) -> Result<(), String> {
    obj(l, "settings")?.insert("folioRustVolumePages".into(), on.into());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modifications_survive_legacy_roundtrip() {
        let mut l = Library::default();
        let id = l.import_txt("Пример", "Текст").unwrap();
        add_to(&mut l, "Мои", &id).unwrap();
        add_to(&mut l, "мои", &id).unwrap();
        assert_eq!(collections(&l)["Мои"].len(), 1);
        rename(&mut l, "Мои", "Любимые").unwrap();
        quote(&mut l, &id, 0, "Текст", "пометка", 1).unwrap();
        card(&mut l, "Ёж", "hedgehog", 2).unwrap();
        assert!(card(&mut l, "еж", "hedgehog", 3).is_err());
        tick(&mut l, "2026-12-22", 15).unwrap();
        set_goal(&mut l, 30).unwrap();
        let data = crate::legacy::export_v2(&l, |_| None).unwrap();
        let mut b = crate::legacy::import_v2(&data, |_| None).unwrap();
        assert_eq!(collections(&b)["Любимые"], vec![id.clone()]);
        assert_eq!(quotes(&b)[0].id, id);
        assert_eq!(goal(&b), 30);
        assert_eq!(total_seconds(&b), 15);
        let (i, ..) = deck(&b)[0];
        review(&mut b, i, 1, 1).unwrap();
        assert!(deck(&b).is_empty());
        unquote(&mut b, 0).unwrap();
        assert!(quotes(&b).is_empty());
        remove_collection(&mut b, "Любимые").unwrap();
        assert!(b.imports.contains_key(&id));
    }
}
