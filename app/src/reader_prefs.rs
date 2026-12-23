use super::*;
use folio_reader_core::preferences as prefs;
use std::time::Duration;

pub(super) fn configure(l: &Library, u: &AppWindow) {
    let v = prefs::view(l);
    u.set_flow(v.scroll);
    u.set_face(v.face.into());
    u.set_warmth(v.warmth.into());
    use chrono::Timelike;
    u.set_warmth_effective(prefs::effective_warmth(
        v.warmth, prefs::warm_auto(l), chrono::Local::now().hour()).into());
    u.set_leading(v.leading.into());
    u.set_autoscroll(prefs::autoscroll(l).into());
    u.set_wpm(prefs::reading_wpm(l).into());
    u.set_tap_swap(prefs::tap_swap(l));
    u.set_tap_lock(prefs::tap_lock(l));
    u.set_warm_auto(prefs::warm_auto(l));
}
pub(super) fn sync(l: &mut Library, r: &Reader, u: &AppWindow) {
    configure(l, u);
    if u.get_flow() {
        let q = prefs::resume(l, r);
        u.set_page_text(prefs::chapter_text(r).into());
        u.set_flow_ratio(q as f32 / prefs::PRECISION as f32);
        labels(l, r, u, u.get_flow_ratio());
        let already = l.finished.contains(&r.id);
        l.visit(r);
        if !already && q < prefs::PRECISION {
            l.finished.remove(&r.id);
        }
        if let Some(s) = l.progress.get_mut(&r.id) {
            s.fraction = (r.position.chapter as f32 + u.get_flow_ratio()) / r.titles.len() as f32;
        }
    } else {
        u.set_page_text(r.page().into());
        u.set_flow_ratio(0.0);
        let ratio = r.chapter_fraction();
        u.set_chapter_pct((ratio * 100.).round() as i32);
        let (ch, book) = r.words_left(ratio);
        u.set_reader_eta(prefs::eta_label(ch, book, prefs::reading_wpm(l)).into());
        l.visit(r);
    }
    u.set_chapter_note(folio_reader_core::study::chapter_note(
        l, &r.id, r.position.chapter).into());
    u.set_reader_id(r.id.clone().into());
}
fn labels(l: &Library, r: &Reader, u: &AppWindow, ratio: f32) {
    let percent =
        ((r.position.chapter as f32 + ratio) * 100.0 / r.titles.len() as f32).round() as i32;
    u.set_page_label(
        format!(
            "Глава {} из {} · {}% главы · {}% книги",
            r.position.chapter + 1,
            r.titles.len(),
            (ratio * 100.).round() as i32,
            percent
        )
        .into(),
    );
    u.set_reader_pct(percent);
    u.set_chapter_pct((ratio * 100.).round() as i32);
    let (ch, book) = r.words_left(ratio);
    u.set_reader_eta(prefs::eta_label(ch, book, prefs::reading_wpm(l)).into());
    u.set_can_next(
        r.position.chapter + 1 < r.titles.len() || (u.get_flow_has_range() && ratio < 0.99999),
    );
    u.set_can_prev(r.position.chapter > 0 || ratio > 0.00001);
}
fn remember(a: &mut App, u: &AppWindow, f: f32) {
    let Some(r) = &mut a.reader else { return };
    let q = prefs::units(f);
    if let Err(e) = prefs::record(&mut a.lib, r, q) {
        u.set_status(e.into());
        return;
    }
    let ratio = q as f32 / prefs::PRECISION as f32;
    u.set_flow_ratio(ratio);
    labels(&a.lib, r, u, ratio);
    let mark = a
        .lib
        .marks
        .iter()
        .find(|m| m.id == r.id && m.pos == r.position);
    u.set_marked(mark.is_some());
    u.set_note(mark.map(|m| m.note.as_str()).unwrap_or_default().into());
}
/// The same owner check is used for hardware volume keys, keyboard shortcuts
/// and callbacks; translated text is a view, not a cursor into the original.
pub(super) fn owns_page_keys(u: &AppWindow) -> bool {
    u.get_section() == 4 && u.get_panel() == 0 && !u.get_translated() && !u.get_onboard()
}
pub(super) fn turn(a: &mut App, u: &AppWindow, next: bool) {
    if !owns_page_keys(u) { return; }
    if u.get_flow() {
        let ratio = u.get_flow_ratio();
        if u.get_flow_has_range() && ((next && ratio < 0.99999) || (!next && ratio > 0.00001)) {
            let unit = u.get_flow_unit().clamp(0.000001, 1.0);
            remember(a, u, ratio + if next { unit } else { -unit });
            a.persist(u);
            return;
        }
        let Some(r) = a.reader.as_mut() else { return };
        if prefs::step_chapter(r, next) {
            let ratio = if next { 0 } else { prefs::PRECISION };
            if let Err(e) = prefs::record(&mut a.lib, r, ratio) {
                u.set_status(e.into());
                return;
            }
            a.sync_reader(u)
        }
    } else if a.reader.as_mut().is_some_and(|r| r.step(next)) {
        a.sync_reader(u);
    }
}
pub(super) fn connect(u: &AppWindow, a: Rc<RefCell<App>>) {
    let save = Rc::new(slint::Timer::default());
    let sleep = Rc::new(slint::Timer::default());
    {
        let ui = u.as_weak();
        let app = a.clone();
        let save = save.clone();
        u.on_flow_scroll(move |f| {
            let Some(u) = ui.upgrade() else { return };
            if !u.get_flow() || u.get_section() != 4 || u.get_panel() != 0 {
                return;
            }
            if prefs::units(u.get_flow_ratio()) == prefs::units(f) {
                return;
            }
            remember(&mut app.borrow_mut(), &u, f);
            // Coalesce a single fling instead of syncing storage on each input event.
            let ui = ui.clone();
            let app = app.clone();
            save.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(300),
                move || {
                    if let Some(u) = ui.upgrade() {
                        app.borrow_mut().persist(&u);
                    }
                },
            );
        });
    }
    {
        let ui = u.as_weak();
        let app = a.clone();
        u.on_reader_style(move |flow, face, warmth| {
            let Some(u) = ui.upgrade() else { return };
            let mut a = app.borrow_mut();
            let Ok(face) = u8::try_from(face) else { return };
            let Ok(warmth) = u8::try_from(warmth) else {
                return;
            };
            let v = prefs::View {
                scroll: flow,
                face,
                warmth,
                leading: u.get_leading().clamp(145, 190) as u16,
            };
            if let Err(e) = prefs::set(&mut a.lib, v) {
                u.set_status(e.into());
                return;
            }
            configure(&a.lib, &u);
            u.set_serif(a.lib.settings.serif);
            if a.reader.is_some() {
                a.sync_reader(&u)
            } else {
                a.persist(&u)
            }
        });
    }
    {
        let ui = u.as_weak();
        let app = a.clone();
        u.on_reader_leading(move |leading| {
            let Some(u) = ui.upgrade() else { return };
            let mut a = app.borrow_mut();
            let mut v = prefs::view(&a.lib);
            v.leading = match leading { 145 => 145, 190 => 190, _ => 165 };
            if let Err(e) = prefs::set(&mut a.lib, v) {
                u.set_status(e.into());
                return;
            }
            configure(&a.lib, &u);
            a.persist(&u);
        });
    }
    {
        let ui = u.as_weak();
        let timer = sleep.clone();
        u.on_cancel_reader_sleep(move || {
            timer.stop();
            if let Some(u) = ui.upgrade() {
                u.set_sleep_minutes(0);
            }
        });
    }
    {
        let ui = u.as_weak();
        let timer = sleep.clone();
        let app = a.clone();
        u.on_reader_sleep(move |minutes| {
            let Some(u) = ui.upgrade() else { return };
            if !matches!(minutes, 0 | 15 | 30 | 60) || u.get_section() != 4 {
                return;
            }
            timer.stop();
            u.set_sleep_minutes(minutes);
            u.set_panel(0);
            if minutes > 0 {
                let id = u.get_reader_id();
                let ui = ui.clone();
                let app = app.clone();
                timer.start(
                    slint::TimerMode::SingleShot,
                    Duration::from_secs(minutes as u64 * 60),
                    move || {
                        if let Some(u) = ui.upgrade() {
                            u.set_sleep_minutes(0);
                            if u.get_section() == 4 && u.get_reader_id() == id {
                                app.borrow_mut().persist(&u);
                                u.set_focus_reading(false);
                                u.set_panel(14);
                            }
                        }
                    },
                );
            }
        });
    }
    macro_rules! comfort { ($name:ident, |$a:ident, $u:ident $(,$arg:ident)*| $body:block) => {{
        let ui = u.as_weak(); let app = a.clone();
        u.$name(move |$($arg),*| {
            if let Some($u) = ui.upgrade() {
                let mut guard = app.borrow_mut(); let $a = &mut *guard; $body
            }
        });
    }}}
    comfort!(on_autoscroll_set, |a, u, v| {
        match u8::try_from(v).map_err(|_| "Некорректная скорость".to_string())
            .and_then(|v| prefs::set_autoscroll(&mut a.lib, v)) {
            Ok(()) => {
                u.set_autoscroll_paused(false);
                configure(&a.lib, &u);
                a.persist(&u);
                if v > 0 && !u.get_flow() {
                    u.set_status("Автопрокрутка заработает в режиме «Прокрутка главы»".into());
                }
            }
            Err(e) => u.set_status(e.into()),
        }
    });
    comfort!(on_wpm_set, |a, u, v| {
        match u16::try_from(v).map_err(|_| "Некорректная скорость".to_string())
            .and_then(|v| prefs::set_reading_wpm(&mut a.lib, v)) {
            Ok(()) => {
                configure(&a.lib, &u);
                if a.reader.is_some() { a.sync_reader(&u); } else { a.persist(&u); }
            }
            Err(e) => u.set_status(e.into()),
        }
    });
    comfort!(on_tap_swap_toggle, |a, u| {
        let on = !prefs::tap_swap(&a.lib);
        if prefs::set_tap_swap(&mut a.lib, on).is_ok() {
            configure(&a.lib, &u); a.persist(&u);
        }
    });
    comfort!(on_tap_lock_toggle, |a, u| {
        let on = !prefs::tap_lock(&a.lib);
        if prefs::set_tap_lock(&mut a.lib, on).is_ok() {
            configure(&a.lib, &u); a.persist(&u);
            u.set_status(if on {
                "Края страницы больше не листают; кнопки и громкость работают"
            } else { "Листание краями страницы включено" }.into());
        }
    });
    comfort!(on_warm_auto_toggle, |a, u| {
        let on = !prefs::warm_auto(&a.lib);
        if prefs::set_warm_auto(&mut a.lib, on).is_ok() {
            configure(&a.lib, &u); a.persist(&u);
            u.set_status(if on {
                "Тёплый фильтр сам усилится вечером и ночью"
            } else { "Тёплый фильтр только вручную" }.into());
        }
    });
    comfort!(on_seek_chapter, |a, u, f| {
        if u.get_translated() || a.reader.is_none() { return; }
        let f = f.clamp(0.0, 1.0);
        if u.get_flow() {
            remember(a, &u, f);
            a.persist(&u);
        } else if let Some(r) = a.reader.as_mut() {
            let page = ((f * r.pages_here() as f32) as usize)
                .min(r.pages_here() - 1);
            let chapter = r.position.chapter;
            r.seek(Position { chapter, page });
            a.sync_reader(&u);
        }
    });
    {
        // Автопрокрутка: тик 100 мс из Slint, запись на диск — не чаще раза в 5 с.
        let ui = u.as_weak();
        let app = a.clone();
        let save = save.clone();
        u.on_autoscroll_tick(move || {
            let Some(u) = ui.upgrade() else { return };
            if !u.get_flow() || u.get_section() != 4 || u.get_panel() != 0
                || u.get_translated() || u.get_autoscroll_paused() {
                return;
            }
            let mut guard = app.borrow_mut();
            let a = &mut *guard;
            let secs = prefs::autoscroll_screen_seconds(prefs::autoscroll(&a.lib));
            if secs <= 0.0 { return; }
            let unit = u.get_flow_unit().clamp(0.000001, 1.0);
            let next = u.get_flow_ratio() + unit * 0.1 / secs;
            if next >= 1.0 {
                let stepped = a.reader.as_mut()
                    .is_some_and(|r| prefs::step_chapter(r, true));
                if stepped {
                    if let Some(r) = a.reader.as_mut() {
                        let _ = prefs::record(&mut a.lib, r, 0);
                    }
                    a.sync_reader(&u);
                } else {
                    remember(a, &u, 1.0);
                    u.set_autoscroll_paused(true);
                    a.persist(&u);
                    u.set_status("Книга дочитана, автопрокрутка на паузе".into());
                }
                return;
            }
            remember(a, &u, next);
            if !save.running() {
                let ui = ui.clone();
                let app = app.clone();
                save.start(slint::TimerMode::SingleShot,
                    Duration::from_secs(5), move || {
                        if let Some(u) = ui.upgrade() {
                            app.borrow_mut().persist(&u);
                        }
                    });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;
    #[test]
    fn translated_view_and_reader_panels_never_turn_the_original_page() {
        i_slint_backend_testing::init_no_event_loop();
        let dir = std::env::temp_dir().join(format!("folio-turn-owner-{}", std::process::id()));
        let u = make_window(Some(dir.join("state.json")));
        u.invoke_onboard_done(1);
        u.invoke_filter("Алиса".into(), 0, 1);
        u.invoke_pick(0);
        u.invoke_card_read();
        let page = u.get_page_label();
        assert!(u.get_can_next());
        u.set_translated(true);
        u.invoke_turn(true);
        assert_eq!(u.get_page_label(), page, "translation must not page the underlying reader");
        u.set_translated(false);
        u.set_panel(20);
        u.invoke_turn(true);
        assert_eq!(u.get_page_label(), page, "reading panels do not own page keys");
        u.set_panel(0);
        u.invoke_turn(true);
        assert_ne!(u.get_page_label(), page);
        drop(u);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn chapter_flow_mode_restores_resumes_and_sleep_timer_can_cancel() {
        i_slint_backend_testing::init_no_event_loop();
        let dir =
            std::env::temp_dir().join(format!("folio-prefs-lifecycle-{}", std::process::id()));
        let path = dir.join("state.json");
        let u = make_window(Some(path.clone()));
        u.invoke_onboard_done(1);
        u.invoke_nav(1);
        u.invoke_filter("Алиса".into(), 0, 1);
        u.invoke_pick(0);
        u.invoke_card_read();
        let page = u.get_page_text();
        u.invoke_reader_style(true, 2, 15);
        assert!(u.get_flow());
        assert_eq!(u.get_face(), 2);
        assert_eq!(u.get_warmth(), 15);
        let chapter = u.get_page_text();
        assert!(chapter.starts_with(page.as_str()));
        assert!(chapter.len() > page.len());
        u.invoke_flow_scroll(0.52);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(330));
        assert!((u.get_flow_ratio() - 0.52).abs() < 0.00001);
        let pos = chapter.rfind(' ').unwrap();
        u.invoke_select_excerpt(pos as i32, chapter.len() as i32);
        assert_eq!(u.get_excerpt().as_str(), &chapter[pos..]);
        u.set_flow_has_range(true);
        u.set_flow_unit(0.125);
        u.invoke_turn(true);
        assert!((u.get_flow_ratio() - 0.645).abs() < 0.00001);
        u.invoke_autoscroll_set(3);
        assert_eq!(u.get_autoscroll(), 3);
        u.set_flow_unit(0.32);
        let before = u.get_flow_ratio();
        u.invoke_autoscroll_tick();
        assert!(u.get_flow_ratio() > before);
        u.invoke_wpm_set(140);
        assert_eq!(u.get_wpm(), 140);
        assert!(u.get_reader_eta().contains("До конца"));
        u.invoke_tap_swap_toggle();
        assert!(u.get_tap_swap());
        u.invoke_tap_lock_toggle();
        assert!(u.get_tap_lock());
        u.invoke_warm_auto_toggle();
        assert!(u.get_warm_auto());
        u.invoke_seek_chapter(0.25);
        assert!((u.get_flow_ratio() - 0.25).abs() < 0.001);
        u.invoke_reader_sleep(15);
        u.invoke_reader_sleep(0);
        assert_eq!(u.get_sleep_minutes(), 0);
        u.invoke_reader_sleep(30);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(31 * 60));
        assert_eq!(u.get_panel(), 14);
        u.set_panel(0); // Actual «Ещё почитать» action after the dim screen.
        u.invoke_reader_style(false, 3, 25);
        assert!(!u.get_flow());
        assert!(u.get_page_text().len() < chapter.len());
        u.invoke_reader_style(true, 2, 20);
        u.invoke_flow_scroll(0.32);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(350));
        drop(u);
        let reopened = make_window(Some(path));
        assert_eq!(reopened.get_books().row_count(), 0);
        assert!(!reopened.get_continue_title().is_empty());
        reopened.invoke_open_continue();
        assert!(reopened.get_flow());
        assert!((reopened.get_flow_ratio() - 0.32).abs() < 0.00001);
        drop(reopened);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
