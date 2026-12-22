use super::*;
use folio_reader_core::preferences as prefs;
use std::time::Duration;

pub(super) fn configure(l: &Library, u: &AppWindow) {
    let v = prefs::view(l);
    u.set_flow(v.scroll);
    u.set_face(v.face.into());
    u.set_warmth(v.warmth.into());
}
pub(super) fn sync(l: &mut Library, r: &Reader, u: &AppWindow) {
    configure(l, u);
    if u.get_flow() {
        let q = prefs::resume(l, r);
        u.set_page_text(prefs::chapter_text(r).into());
        u.set_flow_ratio(q as f32 / prefs::PRECISION as f32);
        labels(r, u, u.get_flow_ratio());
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
        l.visit(r);
    }
    u.set_reader_id(r.id.clone().into());
}
fn labels(r: &Reader, u: &AppWindow, ratio: f32) {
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
    labels(r, u, ratio);
    let mark = a
        .lib
        .marks
        .iter()
        .find(|m| m.id == r.id && m.pos == r.position);
    u.set_marked(mark.is_some());
    u.set_note(mark.map(|m| m.note.as_str()).unwrap_or_default().into());
}
pub(super) fn turn(a: &mut App, u: &AppWindow, next: bool) {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;
    #[test]
    fn chapter_flow_mode_restores_resumes_and_sleep_timer_can_cancel() {
        i_slint_backend_testing::init_no_event_loop();
        let dir =
            std::env::temp_dir().join(format!("folio-prefs-lifecycle-{}", std::process::id()));
        let path = dir.join("state.json");
        let u = make_window(Some(path.clone()));
        u.invoke_nav(1);
        u.invoke_filter("Алиса".into(), 0, 1);
        u.invoke_pick(0);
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
        assert_eq!(reopened.get_books().row_count(), 1);
        reopened.invoke_pick(0);
        assert!(reopened.get_flow());
        assert!((reopened.get_flow_ratio() - 0.32).abs() < 0.00001);
        drop(reopened);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
