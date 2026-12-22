mod books;
mod catalog_ui;
mod cloud_ui;
mod covers;
mod platform_links;
mod reader_prefs;
mod study_ui;
#[cfg(test)]
#[path = "../../vendor/i-slint-backend-android-activity/folio_volume.rs"]
mod volume_pairs;
use books::BOOKS;
use covers::cover_image;
use folio_reader_core::{norm, Document, Library, Position, Reader};
use slint::{ModelRc, SharedString, VecModel};
use std::{cell::RefCell, path::PathBuf, rc::Rc};
slint::include_modules!();

fn bundled(id: &str) -> Option<&'static str> {
    BOOKS.iter().any(|b| b.id == id).then(|| book_json(id))
}
fn book_json(id: &str) -> &'static str {
    match id {
        "dama" => include_str!("../../assets/books/dama.json"),
        "pikovaya" => include_str!("../../assets/books/pikovaya.json"),
        "mumu" => include_str!("../../assets/books/mumu.json"),
        "nos" => include_str!("../../assets/books/nos.json"),
        "belie" => include_str!("../../assets/books/belie.json"),
        "kashtanka" => include_str!("../../assets/books/kashtanka.json"),
        "kavkaz" => include_str!("../../assets/books/kavkaz.json"),
        "alice" => include_str!("../../assets/books/alice.json"),
        "pride" => include_str!("../../assets/books/pride.json"),
        "frankenstein" => include_str!("../../assets/books/frankenstein.json"),
        "dracula" => include_str!("../../assets/books/dracula.json"),
        "sherlock" => include_str!("../../assets/books/sherlock.json"),
        "dorian" => include_str!("../../assets/books/dorian.json"),
        "treasure" => include_str!("../../assets/books/treasure.json"),
        "gatsby" => include_str!("../../assets/books/gatsby.json"),
        _ => "{}",
    }
}

#[cfg(target_os = "android")]
mod android_log {
    use std::ffi::CString;
    extern "C" {
        fn __android_log_write(prio: i32, tag: *const u8, text: *const u8) -> i32;
    }
    pub fn write(msg: &str) {
        if let (Ok(tag), Ok(text)) = (CString::new("SvechaRust"), CString::new(msg)) {
            unsafe {
                __android_log_write(6, tag.as_ptr() as *const u8, text.as_ptr() as *const u8)
            };
        }
    }
}

#[cfg(target_os = "android")]
fn install_panic_hook(data_dir: Option<std::path::PathBuf>) {
    std::panic::set_hook(Box::new(move |info| {
        let msg = format!("PANIC: {}", info);
        android_log::write(&msg);
        if let Some(dir) = &data_dir {
            let _ = std::fs::write(dir.join("crash.log"), &msg);
        }
    }));
}

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: slint::android::AndroidApp) {
    platform_links::set_android(app.clone());
    let data_dir = app.internal_data_path();
    install_panic_hook(data_dir.clone());
    android_log::write("android_main start");
    if let Err(e) = slint::android::init_with_event_listener(app, |event| {
        use slint::android::android_activity::{MainEvent, PollEvent};
        match event {
            PollEvent::Main(MainEvent::Resume { .. }) => study_ui::set_foreground(true),
            PollEvent::Main(MainEvent::GainedFocus) => study_ui::set_focused(true),
            PollEvent::Main(MainEvent::LostFocus) => {
                i_slint_backend_android_activity::clear_folio_pressed_keys();
                study_ui::set_focused(false);
            }
            PollEvent::Main(MainEvent::Pause | MainEvent::Stop) => {
                i_slint_backend_android_activity::clear_folio_pressed_keys();
                study_ui::set_focused(false);
                study_ui::set_foreground(false);
            }
            _ => {}
        }
    }) {
        android_log::write(&format!("slint init error: {:?}", e));
        return;
    }
    android_log::write("slint init ok, run ui");
    run_at(data_dir.map(|dir| dir.join("folio-library.json")));
}

/// Shim: Skia внутри Slint 1.19 тянет std::__ndk1::__hash_memory из более
/// нового libc++, чем NDK r27 (UnsatisfiedLinkError до android_main).
/// Детерминированный хэш под тем же именем; для unordered_map внутри Skia
/// важна только согласованность в процессе.
#[cfg(target_os = "android")]
#[export_name = "_ZNSt6__ndk113__hash_memoryEPKvm"]
pub extern "C" fn hash_memory_shim(ptr: *const u8, len: usize) -> usize {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    if !ptr.is_null() {
        for i in 0..len {
            hash ^= unsafe { *ptr.add(i) } as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash ^= hash >> 30;
    hash = hash.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    hash ^= hash >> 27;
    hash = hash.wrapping_mul(0x94d0_49bb_1331_11eb);
    hash ^= hash >> 31;
    hash as usize
}

const GENRES: &[&str] = &[
    "Все",
    "Только избранные",
    "Русская",
    "Зарубежная",
    "Рассказ",
    "Повесть",
    "Роман",
    "Сказка",
    "Импорт",
];
#[derive(Clone)]
struct Entry {
    id: String,
    title: String,
    author: String,
    genre: String,
    lang: String,
    alias: String,
    minutes: u32,
    year: u16,
    chapters: usize,
}
fn entries(lib: &Library) -> Vec<Entry> {
    let mut es: Vec<_> = BOOKS
        .iter()
        .map(|b| Entry {
            id: b.id.into(),
            title: b.title.into(),
            author: b.author.into(),
            genre: b.genre.into(),
            lang: b.lang.into(),
            alias: b.ru_title.into(),
            minutes: b.minutes,
            year: b.year,
            chapters: b.chapters,
        })
        .collect();
    es.extend(lib.imports.iter().map(|(id, b)| {
        Entry {
            id: id.clone(),
            title: b.title.clone(),
            author: "Моя книга".into(),
            genre: "Импорт".into(),
            lang: String::new(),
            alias: String::new(),
            minutes: b
                .chapters
                .iter()
                .flat_map(|ch| &ch.paragraphs)
                .map(|p| p.split_whitespace().count())
                .sum::<usize>()
                .div_ceil(190) as u32,
            year: 0,
            chapters: b.chapters.len(),
        }
    }));
    es
}
fn strings<I: IntoIterator<Item = String>>(p: I) -> ModelRc<SharedString> {
    ModelRc::from(Rc::new(VecModel::from(
        p.into_iter().map(Into::into).collect::<Vec<_>>(),
    )))
}
struct App {
    lib: Library,
    store: Option<folio_reader_core::store::Store>,
    locked: bool,
    reader: Option<Reader>,
    query: String,
    genre: i32,
    sort: i32,
    result_pos: Vec<Position>,
    row_ids: Vec<String>,
    last_tab: i32,
}
impl App {
    fn persist(&mut self, ui: &AppWindow) {
        if self.locked {
            ui.set_status(
                "Старая библиотека повреждена: запись отключена, исходный файл сохранён".into(),
            );
            return;
        }
        let Some(store) = &mut self.store else {
            ui.set_status("Нет доступа к каталогу приложения: изменения временные".into());
            return;
        };
        if let Err(e) = store.write(&self.lib) {
            ui.set_status(format!("Не удалось сохранить: {e}").into());
        }
    }
    fn sync_reader(&mut self, ui: &AppWindow) {
        let Some(r) = &self.reader else { return };
        ui.set_excerpt("".into());
        let m = self
            .lib
            .marks
            .iter()
            .find(|m| m.id == r.id && m.pos == r.position);
        ui.set_note(m.map(|v| v.note.as_str()).unwrap_or("").into());
        ui.set_marked(m.is_some());
        ui.set_chapter_names(strings(r.titles.clone()));
        ui.set_chapter_index(r.position.chapter as i32);
        ui.set_page_label(
            format!(
                "Глава {} из {} · стр. {}/{} · {}%",
                r.position.chapter + 1,
                r.titles.len(),
                r.position.page + 1,
                r.pages_here(),
                (r.fraction() * 100.).round() as i32
            )
            .into(),
        );
        ui.set_can_prev(r.position != Position::default());
        ui.set_can_next(!r.finished());
        reader_prefs::sync(&mut self.lib, r, ui);
        self.persist(ui);
    }
    fn open(&mut self, ui: &AppWindow, id: &str, pos: Option<Position>) {
        let Some(entry) = entries(&self.lib).into_iter().find(|b| b.id == id) else {
            return;
        };
        let pos =
            pos.unwrap_or_else(|| self.lib.progress.get(id).map(|p| p.pos).unwrap_or_default());
        let res = if let Some(b) = self.lib.imports.get(id) {
            Reader::from_document(
                id,
                Document {
                    chapters: b.chapters.clone(),
                },
                pos,
            )
        } else {
            Reader::from_json(id, book_json(id), pos)
        };
        match res {
            Err(e) => ui.set_status(format!("Не удалось открыть: {e}").into()),
            Ok(r) => {
                self.reader = Some(r);
                ui.set_title_text(entry.title.into());
                ui.set_starred(self.lib.favorites.contains(id));
                self.result_pos.clear();
                ui.set_matches(strings(vec![]));
                ui.set_section(4);
                self.sync_reader(ui);
            }
        }
    }
    fn refresh(&mut self, ui: &AppWindow) {
        reader_prefs::configure(&self.lib, ui);
        let all = entries(&self.lib);
        let mut es = all.clone();
        let scope = GENRES.get(self.genre.max(0) as usize).unwrap_or(&"Все");
        let q = norm(self.query.trim());
        if ui.get_section() == 0 {
            es.retain(|e| self.lib.progress.contains_key(&e.id));
            es.sort_by_key(|e| std::cmp::Reverse(self.lib.progress[&e.id].last));
        } else {
            es.retain(|e| {
                (q.is_empty()
                    || norm(&format!("{} {} {} {}", e.title, e.alias, e.author, e.genre))
                        .contains(&q))
                    && match *scope {
                        "Все" => true,
                        "Только избранные" => self.lib.favorites.contains(&e.id),
                        "Русская" => e.lang == "ru",
                        "Зарубежная" => e.lang == "en",
                        g => e.genre == g,
                    }
            });
            match self.sort {
                1 => es.sort_by_cached_key(|e| norm(&e.title)),
                2 => es.sort_by_cached_key(|e| norm(&e.author)),
                3 => es.sort_by_key(|e| e.minutes),
                4 => es.sort_by_key(|e| std::cmp::Reverse(e.minutes)),
                _ => es.sort_by_key(|e| !self.lib.imports.contains_key(&e.id)),
            }
        }
        self.row_ids = es.iter().map(|e| e.id.clone()).collect();
        let rows: Vec<_> = es
            .into_iter()
            .map(|e| BookItem {
                cover: cover_image(&e.id),
                title: e.title.into(),
                meta: if e.year == 0 {
                    e.author.clone()
                } else {
                    format!(
                        "{} · {} · {} · {} гл.",
                        e.author, e.year, e.genre, e.chapters
                    )
                }
                .into(),
                progress: (self
                    .lib
                    .progress
                    .get(&e.id)
                    .map(|p| p.fraction)
                    .unwrap_or_default()
                    * 100.)
                    .round() as i32,
            })
            .collect();
        ui.set_books(ModelRc::from(Rc::new(VecModel::from(rows))));
        ui.set_marks(strings(self.lib.marks.iter().map(|m| {
            format!(
                "{} · {}{}",
                all.iter()
                    .find(|e| e.id == m.id)
                    .map(|e| e.title.as_str())
                    .unwrap_or(&m.id),
                m.label,
                if m.note.is_empty() {
                    String::new()
                } else {
                    format!("\n{}", m.note)
                }
            )
        })));
        ui.set_summary(
            format!(
                "Книг: {} · Открыто: {} · Дочитано: {}",
                all.len(),
                self.lib.progress.len(),
                self.lib.finished.len()
            )
            .into(),
        );
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let b = &BOOKS[(now / 86400 % BOOKS.len() as u64) as usize];
        ui.set_daily(format!("Книга дня · {}", b.title).into());
        ui.set_font_size_px(self.lib.settings.font.into());
        ui.set_edge(self.lib.settings.margin.into());
        ui.set_serif(self.lib.settings.serif);
        ui.set_theme_idx(self.lib.settings.theme.into());
    }
}
pub fn run() {
    let path = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
        .map(|p| p.join("folio-rust/folio-library.json"));
    run_at(path);
}
fn run_at(path: Option<PathBuf>) {
    make_window(path).run().expect("run ui");
}
fn make_window(path: Option<PathBuf>) -> AppWindow {
    let ui = AppWindow::new().expect("create window");
    let mut store = path.map(folio_reader_core::store::Store::new);
    let loaded = store.as_mut().map(|s| s.read()).transpose();
    let locked = loaded.is_err();
    if let Err(e) = &loaded {
        ui.set_status(format!("Библиотека не загружена; исходный файл сохранён: {e}").into())
    }
    let app = Rc::new(RefCell::new(App {
        lib: loaded.ok().flatten().unwrap_or_default(),
        store,
        locked,
        reader: None,
        query: String::new(),
        genre: 0,
        sort: 0,
        result_pos: vec![],
        row_ids: vec![],
        last_tab: 0,
    }));
    app.borrow_mut().refresh(&ui);
    study_ui::connect(&ui, app.clone());
    reader_prefs::connect(&ui, app.clone());
    catalog_ui::connect(&ui, app.clone());
    cloud_ui::connect(&ui, app.clone());
    #[cfg(target_os = "android")]
    {
        let weak = ui.as_weak();
        let app = app.clone();
        i_slint_backend_android_activity::set_folio_page_callback(move |next| {
            let Some(u) = weak.upgrade() else {
                return false;
            };
            if !study_ui::active() || u.get_section() != 4 || u.get_panel() != 0 {
                return false;
            }
            let Ok(a) = app.try_borrow() else {
                return false;
            };
            let enabled = folio_reader_core::study::volume_pages(&a.lib);
            drop(a);
            if enabled {
                u.invoke_turn(next);
            }
            enabled
        });
    }
    macro_rules! callback { ($event:ident, |$a:ident, $u:ident $(,$arg:ident)*| $body:block) => {{
        let weak=ui.as_weak();let app=app.clone(); ui.$event(move |$($arg),*| {if let Some($u)=weak.upgrade(){let mut guard=app.borrow_mut();let $a=&mut *guard;$body}}); }}}
    callback!(on_nav, |a, u, t| {
        if (0..=3).contains(&t) {
            a.reader = None;
            a.last_tab = t;
            u.set_origin_tab(t);
            u.set_section(t);
            u.set_panel(0);
            a.refresh(&u);
        }
    });
    callback!(on_pick, |a, u, i| {
        if let Some(id) = a.row_ids.get(i as usize).cloned() {
            u.set_panel(0);
            a.open(&u, &id, None)
        }
    });
    callback!(on_open_day, |a, u| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let id = BOOKS[(now / 86400 % BOOKS.len() as u64) as usize].id;
        u.set_panel(0);
        a.open(&u, id, None)
    });
    callback!(on_filter, |a, u, q, g, s| {
        a.query = q.into();
        a.genre = g;
        a.sort = s;
        a.refresh(&u)
    });
    callback!(on_turn, |a, u, next| {
        reader_prefs::turn(a, &u, next);
    });
    callback!(on_chapter, |a, u, i| {
        if let Some(r) = a.reader.as_mut() {
            if i >= 0 && (i as usize) < r.titles.len() {
                r.seek(Position {
                    chapter: i as usize,
                    page: 0,
                });
                a.sync_reader(&u)
            }
        }
    });
    callback!(on_find, |a, u, q| {
        if let Some(r) = &a.reader {
            let hits = r.find(&q);
            let (pos, labels): (Vec<_>, Vec<_>) = hits.into_iter().unzip();
            a.result_pos = pos;
            u.set_matches(strings(labels));
        }
    });
    callback!(on_pick_hit, |a, u, i| {
        if let Some(pos) = a.result_pos.get(i as usize).copied() {
            if let Some(r) = a.reader.as_mut() {
                r.seek(pos);
                u.set_panel(0);
                a.sync_reader(&u)
            }
        }
    });
    callback!(on_toggle_mark, |a, u, note| {
        if let Some(r) = &a.reader {
            a.lib.toggle_mark(r, &note);
            u.set_panel(0);
            a.sync_reader(&u);
        }
    });
    callback!(on_pick_mark, |a, u, i| {
        if let Some(m) = a.lib.marks.get(i as usize).cloned() {
            u.set_panel(0);
            a.open(&u, &m.id, Some(m.pos))
        }
    });
    callback!(on_delete_mark, |a, u, i| {
        if (i as usize) < a.lib.marks.len() {
            a.lib.marks.remove(i as usize);
            a.persist(&u);
            a.refresh(&u);
        }
    });
    callback!(on_toggle_star, |a, u| {
        if let Some(r) = &a.reader {
            if !a.lib.favorites.remove(&r.id) {
                a.lib.favorites.insert(r.id.clone());
            }
            u.set_starred(a.lib.favorites.contains(&r.id));
            a.persist(&u)
        }
    });
    callback!(on_prefs, |a, u, font, theme, serif, edge| {
        a.lib.settings.font = font.clamp(12, 36) as u8;
        a.lib.settings.theme = theme.clamp(0, 2) as u8;
        a.lib.settings.serif = serif;
        a.lib.settings.margin = edge.clamp(4, 32) as u8;
        a.persist(&u);
        a.refresh(&u)
    });
    callback!(on_add_book, |a, u, title, txt| {
        match a.lib.import_txt(&title, &txt) {
            Ok(id) => {
                if let Some(store) = &mut a.store {
                    store.books_changed();
                }
                a.persist(&u);
                u.set_import_title("".into());
                u.set_input_text("".into());
                u.set_panel(0);
                a.open(&u, &id, None)
            }
            Err(e) => u.set_status(e.into()),
        }
    });
    callback!(on_backup, |a, u, legacy| {
        match if legacy {
            folio_reader_core::legacy::export_v2(&a.lib, bundled)
        } else {
            a.lib.encode()
        } {
            Ok(s) => u.set_input_text(s.into()),
            Err(e) => u.set_status(e.into()),
        }
    });
    callback!(on_restore, |a, u, s| {
        match if serde_json::from_str::<serde_json::Value>(&s)
            .map(|v| v.get("app").and_then(|a| a.as_str()) == Some("svecha"))
            .unwrap_or(false)
        {
            folio_reader_core::legacy::import_v2(&s, bundled)
        } else {
            Library::decode(&s)
        } {
            Ok(lib) => {
                if a.locked {
                    u.set_status(
                        "Сначала сохраните исходный повреждённый файл вне приложения".into(),
                    );
                } else {
                    a.lib = lib;
                    if let Some(store) = &mut a.store {
                        store.books_changed();
                    }
                    a.persist(&u);
                    u.set_input_text("".into());
                    u.set_panel(0);
                    a.refresh(&u)
                }
            }
            Err(e) => u.set_status(format!("Копия не принята: {e}").into()),
        }
    });
    ui
}

#[cfg(test)]
mod interaction {
    use super::*;
    use slint::Model;
    #[test]
    fn actual_slint_callbacks_roundtrip_in_private_storage() {
        i_slint_backend_testing::init_no_event_loop();
        let dir = std::env::temp_dir().join(format!("folio-ui-{}", std::process::id()));
        let file = dir.join("state.json");
        let u = make_window(Some(file.clone()));
        assert_eq!(u.get_books().row_count(), 0);
        u.invoke_nav(1);
        assert_eq!(u.get_books().row_count(), 15);
        u.invoke_filter("Алиса".into(), 0, 1);
        assert_eq!(u.get_books().row_count(), 1);
        u.invoke_pick(0);
        assert_eq!(u.get_section(), 4);
        assert_eq!(u.get_chapter_names().row_count(), 12);
        u.invoke_chapter(5);
        assert_eq!(u.get_chapter_index(), 5);
        let text = u.get_page_text();
        u.invoke_toggle_mark("домик".into());
        u.invoke_toggle_star();
        u.invoke_nav(2);
        assert_eq!(u.get_marks().row_count(), 1);
        u.invoke_pick_mark(0);
        assert_eq!(u.get_chapter_index(), 5);
        assert_eq!(u.get_page_text(), text);
        u.invoke_nav(3);
        u.invoke_prefs(25, 2, true, 20);
        u.invoke_add_book("Записная книжка".into(), "Вступление\nВторой абзац".into());
        assert_eq!(u.get_title_text(), "Записная книжка");
        u.invoke_find("ВТОРОЙ".into());
        assert_eq!(u.get_matches().row_count(), 1);
        u.invoke_pick_hit(0);
        assert!(u.get_page_text().contains("абзац"));
        drop(u);
        let restored = make_window(Some(file.clone()));
        assert_eq!(restored.get_font_size_px(), 25);
        assert_eq!(restored.get_theme_idx(), 2);
        restored.invoke_nav(2);
        restored.invoke_pick_mark(0);
        assert_eq!(restored.get_note(), "домик");
        assert_eq!(restored.get_chapter_index(), 5);
        assert!(restored.get_starred());
        drop(restored);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod frame_tests {
    use super::*;
    #[test]
    fn software_frames_show_distinct_catalog_reader_and_theme_at_phone_width() {
        slint::platform::set_platform(Box::new(i_slint_backend_testing::TestingBackend::new(
            i_slint_backend_testing::TestingBackendOptions {
                mock_time: true,
                threading: false,
                renderer_name: Some("software".into()),
            },
        )))
        .unwrap();
        let dir = std::env::temp_dir().join(format!("folio-frame-{}", std::process::id()));
        let u = make_window(Some(dir.join("state.json")));
        u.show().unwrap();
        u.window().set_size(slint::PhysicalSize::new(393, 800));
        let frame = |name: &str| {
            slint::platform::update_timers_and_animations();
            let img = u.window().take_snapshot().unwrap();
            assert_eq!((img.width(), img.height()), (393, 800));
            if let Some(dir) = std::env::var_os("FOLIO_FRAME_DIR") {
                let path = PathBuf::from(dir);
                std::fs::create_dir_all(&path).unwrap();
                let rgb: Vec<u8> = img
                    .as_slice()
                    .iter()
                    .flat_map(|p| [p.r, p.g, p.b])
                    .collect();
                image::save_buffer_with_format(
                    path.join(format!("folio-{name}.jpg")),
                    &rgb,
                    img.width(),
                    img.height(),
                    image::ColorType::Rgb8,
                    image::ImageFormat::Jpeg,
                )
                .unwrap();
            }
            img.as_slice()
                .iter()
                .map(|p| [p.r, p.g, p.b])
                .collect::<Vec<_>>()
        };
        u.invoke_nav(1);
        let a = frame("catalog");
        u.invoke_pick(0);
        let b = frame("reader");
        assert!(a.iter().zip(&b).filter(|(l, r)| l != r).count() > 3000);
        u.invoke_nav(3);
        u.invoke_prefs(24, 1, true, 16);
        u.invoke_nav(0);
        u.invoke_pick(0);
        let c = frame("reader-light");
        assert!(b.iter().zip(c).filter(|(l, r)| *l != r).count() > 20000);
        u.hide().unwrap();
        drop(u);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
