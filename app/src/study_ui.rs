use super::*;
use chrono::{Datelike, Days, Local};
use folio_reader_core::study as d;

#[cfg(target_os = "android")]
static FOREGROUND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(target_os = "android")]
static FOCUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(target_os = "android")]
pub(super) fn set_focused(on: bool) {
    FOCUSED.store(on, std::sync::atomic::Ordering::Relaxed);
}
#[cfg(target_os = "android")]
pub(super) fn set_foreground(on: bool) {
    FOREGROUND.store(on, std::sync::atomic::Ordering::Relaxed);
}
pub(super) fn active() -> bool {
    #[cfg(target_os = "android")]
    {
        FOCUSED.load(std::sync::atomic::Ordering::Relaxed)
            && FOREGROUND.load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(target_os = "android"))]
    {
        true
    }
}
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn titles(a: &App) -> std::collections::BTreeMap<String, String> {
    entries(&a.lib)
        .into_iter()
        .map(|e| (e.id, e.title))
        .collect()
}
fn views(a: &App, u: &AppWindow) {
    u.set_volume_pages(d::volume_pages(&a.lib));
    let cols = d::collections(&a.lib);
    u.set_groups(strings(cols.keys().cloned()));
    let ts = titles(a);
    let name = u.get_group().to_string();
    let ids = cols.get(&name);
    u.set_group_books(strings(
        ids.into_iter()
            .flatten()
            .map(|id| ts.get(id).unwrap_or(id).clone()),
    ));
    let quotes = d::quotes(&a.lib);
    u.set_quotes(strings(quotes.iter().map(|q| {
        format!(
            "{} · {}{}",
            ts.get(&q.id).unwrap_or(&q.id),
            q.text,
            if q.note.is_empty() {
                String::new()
            } else {
                format!(" — {}", q.note)
            }
        )
    })));
    let deck = d::deck(&a.lib);
    let i = (u.get_card_index().max(0) as usize).min(deck.len().saturating_sub(1));
    u.set_card_index(i as i32);
    u.set_card_front(
        deck.get(i)
            .map(|p| p.1.as_str())
            .unwrap_or("Все карточки пройдены")
            .into(),
    );
    u.set_card_back(deck.get(i).map(|p| p.2.as_str()).unwrap_or("").into());
    u.set_card_total(deck.len() as i32);
    let today = Local::now().date_naive();
    let day = |i: u64| today.checked_sub_days(Days::new(i)).unwrap_or(today);
    let secs = |i: u64| d::seconds(&a.lib, &day(i).format("%Y-%m-%d").to_string());
    let streak = (if secs(0) >= 60 { 0 } else { 1 }..366u64)
        .take_while(|i| secs(*i) >= 60)
        .count();
    let week = (0..7)
        .rev()
        .map(|i| {
            format!(
                "{}.{:02} · {} мин",
                day(i).day(),
                day(i).month(),
                secs(i) / 60
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let goal = d::goal(&a.lib);
    u.set_goal(goal as i32);
    u.set_stats(format!("Сегодня: {} из {} мин\nДней подряд: {} · дочитано книг: {}\nВсего: {} мин\n\nПоследние семь дней\n{}",secs(0)/60,goal,streak,a.lib.finished.len(),d::total_seconds(&a.lib)/60,week).into());
}
pub(super) fn connect(ui: &AppWindow, app: Rc<RefCell<App>>) {
    macro_rules! cb {($name:ident, |$a:ident, $u:ident $(,$arg:ident)*| $body:block)=>{{
 let w=ui.as_weak();let app=app.clone();ui.$name(move|$($arg),*|{if let Some($u)=w.upgrade(){let mut g=app.borrow_mut();let $a=&mut *g;$body}});}}}
    ui.set_volume_pages(d::volume_pages(&app.borrow().lib));
    cb!(on_volume_toggle, |a, u, v| {
        match d::set_volume_pages(&mut a.lib, v) {
            Ok(()) => {
                u.set_volume_pages(v);
                a.persist(&u);
            }
            Err(e) => u.set_status(e.into()),
        }
    });
    cb!(on_show_study, |a, u, p| {
        u.set_panel(p);
        views(a, &u);
    });
    cb!(on_select_excerpt, |a, u, start, end| {
        if a.reader.is_some() {
            let displayed = u.get_page_text();
            let t = displayed.as_str();
            let i = start.min(end).max(0) as usize;
            let j = start.max(end).max(0) as usize;
            if let Some(fragment) = t.get(i..j) {
                if !fragment.is_empty() {
                    u.set_excerpt(fragment.into());
                }
            }
        }
    });
    cb!(on_study_action, |a, u, action, key, value, index| {
        let result: Result<(), String> = (|| {
            let id = a.reader.as_ref().map(|r| r.id.clone()).unwrap_or_default();
            match action {
                0 => d::add_to(&mut a.lib, &key, &id)?,
                1 => {
                    u.set_group(key);
                    u.set_panel(6);
                }
                2 => {
                    d::rename(&mut a.lib, &key, &value)?;
                    u.set_group(value);
                }
                3 => {
                    d::remove_collection(&mut a.lib, &key)?;
                    u.set_group("".into());
                    u.set_panel(5);
                }
                4 => {
                    if let Some(id) = d::collections(&a.lib)
                        .get(key.as_str())
                        .and_then(|v| v.get(index as usize))
                        .cloned()
                    {
                        u.set_panel(0);
                        a.open(&u, &id, None);
                    }
                    return Ok(());
                }
                5 => {
                    let r = a.reader.as_ref().ok_or("Нет открытой книги")?;
                    let excerpt = u.get_excerpt();
                    if !u.get_page_text().contains(excerpt.as_str()) {
                        return Err("Фрагмент не на этой странице".into());
                    }
                    d::quote(
                        &mut a.lib,
                        &r.id,
                        r.position.chapter,
                        &excerpt,
                        &value,
                        now(),
                    )?;
                    u.set_panel(0);
                }
                6 => {
                    let q = d::quotes(&a.lib)
                        .into_iter()
                        .nth(index as usize)
                        .ok_or("Цитата не найдена")?;
                    if let Some(e) = entries(&a.lib).into_iter().find(|e| e.id == q.id) {
                        u.set_panel(0);
                        a.open(
                            &u,
                            &e.id,
                            Some(Position {
                                chapter: q.chapter,
                                page: 0,
                            }),
                        );
                        if let Some(r) = a.reader.as_mut() {
                            if let Some((pos, _)) = r
                                .find(&q.text)
                                .into_iter()
                                .find(|(pos, _)| pos.chapter == q.chapter)
                            {
                                r.seek(pos);
                                a.sync_reader(&u)
                            }
                        }
                    }
                    return Ok(());
                }
                7 => d::unquote(&mut a.lib, index as usize)?,
                8 => {
                    d::card(&mut a.lib, &key, &value, now())?;
                    u.set_panel(0);
                }
                9..=11 => {
                    let idx = u.get_card_index().max(0) as usize;
                    let cards = d::deck(&a.lib);
                    let (n, _, _) = cards.get(idx).ok_or("Нет карточки")?;
                    d::review(&mut a.lib, *n, action - 9, now())?;
                    if action == 9 {
                        u.set_card_index(((idx + 1) % cards.len()) as i32);
                    }
                    u.set_flipped(false);
                }
                12 => {
                    d::set_goal(&mut a.lib, index.clamp(1, 1440) as u64)?;
                }
                13 => {
                    let cards = d::deck(&a.lib);
                    if cards.len() > 1 {
                        let i = u.get_card_index().max(0) as usize;
                        let step = 1 + (now() as usize % (cards.len() - 1));
                        u.set_card_index(((i + step) % cards.len()) as i32);
                    }
                    u.set_flipped(false);
                }
                _ => return Err("Неизвестное действие".into()),
            }
            a.persist(&u);
            views(a, &u);
            Ok(())
        })();
        if let Err(e) = result {
            u.set_status(e.into())
        }
    });
    cb!(on_reading_tick, |a, u| {
        if active() && u.get_section() == 4 && u.get_panel() == 0 {
            let day = Local::now().format("%Y-%m-%d").to_string();
            if let Err(e) = d::tick(&mut a.lib, &day, 15) {
                u.set_status(e.into());
            } else {
                a.persist(&u);
            }
        }
    });
}
