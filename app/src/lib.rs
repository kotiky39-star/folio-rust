mod books;
mod catalog_ui;
mod cloud_ui;
mod features;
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
    "Скачанные",
    "Ещё не читал",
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
    // Автор скачанной книги — из метаданных библиотеки, минуты считаем
    // лениво на карточке: entries() зовётся на каждый refresh.
    let metas = &lib.legacy_v2.as_ref().unwrap_or(&serde_json::Value::Null)["extBooks"];
    es.extend(lib.imports.iter().map(|(id, b)| {
        let author = metas.as_array().into_iter().flatten()
            .find(|m| m["id"].as_str() == Some(id.as_str()))
            .and_then(|m| m["meta"]["author"].as_str())
            .filter(|a| !a.trim().is_empty())
            .unwrap_or(if id.starts_with("ext:") { "Онлайн-библиотека" } else { "Моя книга" });
        Entry {
            id: id.clone(),
            title: b.title.clone(),
            author: author.into(),
            genre: if id.starts_with("ext:") { "Скачанные".into() } else { String::new() },
            lang: String::new(),
            alias: String::new(),
            minutes: 0,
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
    result_books: Vec<String>,
    similar_ids: Vec<String>,
    quote_query: String,
    quote_indices: Vec<usize>,
    row_ids: Vec<String>,
    last_tab: i32,
    continue_id: Option<String>,
    card_id: Option<String>,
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
        } else {
            cloud_ui::mark_dirty();
        }
    }
    fn sync_reader(&mut self, ui: &AppWindow) {
        ui.set_translated(false);
        ui.set_parallel(false);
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
        ui.set_chapter_label(format!("Глава {} из {} · {}",
            r.position.chapter + 1, r.titles.len(),
            r.titles.get(r.position.chapter).cloned().unwrap_or_default()).into());
        ui.set_reader_pct((r.fraction() * 100.).round() as i32);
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
                features::push_extras(self);
            }
        }
    }
    fn downloaded(&self, id: &str) -> bool {
        id.starts_with("ext:")
            || self.lib.legacy_v2.as_ref().unwrap_or(&serde_json::Value::Null)["state"]
                ["folioDownloaded"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == id))
    }
    fn set_downloaded(&mut self, id: &str) -> Result<(), String> {
        let env = self.lib.legacy_v2.get_or_insert_with(|| serde_json::json!({"state":{}}))
            .as_object_mut().ok_or("Неверная оболочка данных")?;
        let state = env.entry("state").or_insert_with(|| serde_json::json!({}))
            .as_object_mut().ok_or("Неверный формат данных")?;
        let list = state.entry("folioDownloaded").or_insert_with(|| serde_json::json!([]))
            .as_array_mut().ok_or("Повреждён список офлайн-книг")?;
        if !list.iter().any(|v| v == id) { list.push(id.into()); }
        Ok(())
    }
    fn show_card(&mut self, ui: &AppWindow, id: &str) {
        let Some(e) = entries(&self.lib).into_iter().find(|b| b.id == id) else { return };
        self.card_id = Some(id.to_owned());
        let progress = self.lib.progress.get(id);
        let pct = progress.map(|p| (p.fraction * 100.).round() as i32).unwrap_or(0);
        let chapter = progress.map(|p| p.pos.chapter + 1).unwrap_or(1);
        ui.set_card_title(e.title.clone().into());
        ui.set_card_cover(cover_image(&e.id));
        ui.set_card_meta(if e.year == 0 {
            format!("{} · {} гл.", e.author, e.chapters)
        } else {
            format!("{} · {} · {} · {} гл. · ~{} мин чтения{}", e.author, e.year, e.genre, e.chapters, e.minutes,
                if e.alias.is_empty() { String::new() } else { format!("\n{}", e.alias) })
        }.into());
        // Opening lines as an honest preview instead of invented blurbs.
        let preview = if let Some(b) = self.lib.imports.get(id) {
            b.chapters.first().and_then(|c| c.paragraphs.first()).cloned().unwrap_or_default()
        } else {
            serde_json::from_str::<serde_json::Value>(book_json(id)).ok()
                .and_then(|v| v["chapters"][0]["paragraphs"][0].as_str().map(str::to_owned))
                .unwrap_or_default()
        };
        let preview: String = preview.chars().take(420).collect();
        ui.set_card_desc(format!("Начало книги:\n{preview}…").into());
        ui.set_card_progress(if pct > 0 {
            format!("Вы на главе {chapter} из {} · {pct}%", e.chapters)
        } else { "Ещё не начинали".into() }.into());
        ui.set_card_starred(self.lib.favorites.contains(id));
        let offline = self.downloaded(id);
        ui.set_card_offline(if id.starts_with("ext:") {
            "Скачана из онлайн-библиотеки · читается офлайн".into()
        } else if offline {
            "Встроена в приложение · читается без сети".into()
        } else {
            "Встроена в приложение · читается без сети".into()
        });
        ui.set_card_downloaded(true);
        let _ = offline;
        let minutes = if e.minutes > 0 { e.minutes } else {
            self.lib.imports.get(id).map(|b| b.chapters.iter()
                .flat_map(|ch| &ch.paragraphs)
                .map(|p| p.split_whitespace().count()).sum::<usize>()
                .div_ceil(190) as u32).unwrap_or(0)
        };
        let mut chips = Vec::new();
        if e.year > 0 { chips.push(e.year.to_string()); }
        if !e.genre.is_empty() { chips.push(e.genre.clone()); }
        chips.push(format!("{} гл.", e.chapters));
        if minutes > 0 { chips.push(format!("~{minutes} мин")); }
        if e.lang == "en" {
            // Сложность английского по выборке начала книги (эвристика).
            let sample: String = if let Some(b) = self.lib.imports.get(id) {
                b.chapters.iter().take(2)
                    .flat_map(|c| c.paragraphs.iter().cloned())
                    .collect::<Vec<_>>().join("\n\n")
            } else {
                serde_json::from_str::<serde_json::Value>(book_json(id)).ok()
                    .and_then(|v| v["chapters"].as_array().map(|chs| chs.iter()
                        .take(2).flat_map(|c| c["paragraphs"].as_array()
                            .into_iter().flatten()
                            .filter_map(|p| p.as_str().map(str::to_owned)))
                        .collect::<Vec<_>>().join("\n\n")))
                    .unwrap_or_default()
            };
            if let Some(level) = folio_reader_core::preferences::english_level(
                &sample.chars().take(24000).collect::<String>()) {
                chips.push(format!("англ. ~{level}"));
            }
        }
        ui.set_card_chips(strings(chips));
        ui.set_card_following(
            folio_reader_core::study::followed_authors(&self.lib).contains(&e.author));
        ui.set_card_deletable(id.starts_with("ext:"));
        // Похожее: сначала тот же автор, затем тот же жанр и язык.
        let all = entries(&self.lib);
        let mut similar: Vec<Entry> = Vec::new();
        for pass in 0..5 {
            for x in &all {
                if x.id == e.id || similar.iter().any(|y| y.id == x.id) {
                    continue;
                }
                let hit = match pass {
                    0 => x.author == e.author,
                    1 => !e.genre.is_empty() && x.genre == e.genre
                        && x.lang == e.lang,
                    2 => !e.genre.is_empty() && x.genre == e.genre,
                    3 => !e.lang.is_empty() && x.lang == e.lang,
                    _ => true,
                };
                if hit { similar.push(x.clone()); }
                if similar.len() >= 6 { break; }
            }
            if similar.len() >= 6 { break; }
        }
        self.similar_ids = similar.iter().map(|x| x.id.clone()).collect();
        ui.set_card_similar(strings(similar.into_iter()
            .map(|x| format!("{} · {}", x.title, x.author))));
        ui.set_panel(18);
    }
    fn refresh(&mut self, ui: &AppWindow) {
        reader_prefs::configure(&self.lib, ui);
        let all = entries(&self.lib);
        let mut es = all.clone();
        let scope = GENRES.get(self.genre.max(0) as usize).unwrap_or(&"Все");
        let q = norm(self.query.trim());
        // A shelf hero and an "also reading" row should never denote the same book.
        let recent = all.iter()
            .filter_map(|e| self.lib.progress.get(&e.id).map(|p| (&e.id, p)))
            .max_by_key(|(id, p)| (p.last, *id));
        if ui.get_section() == 0 {
            es.retain(|e| self.lib.progress.contains_key(&e.id)
                && recent.is_none_or(|(id, _)| id != &e.id));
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
                        "Скачанные" => self.downloaded(&e.id),
                        "Ещё не читал" => !self.lib.progress.contains_key(&e.id),
                        g => e.genre == g,
                    }
            });
            match self.sort {
                1 => es.sort_by_cached_key(|e| norm(&e.title)),
                2 => es.sort_by_cached_key(|e| norm(&e.author)),
                3 => es.sort_by_key(|e| e.minutes),
                4 => es.sort_by_key(|e| std::cmp::Reverse(e.minutes)),
                5 => es.sort_by_cached_key(|e| std::cmp::Reverse(
                    (self.lib.progress.get(&e.id).map(|p| p.fraction)
                        .unwrap_or_default() * 10000.) as i32)),
                _ => es.sort_by_key(|e| !self.lib.imports.contains_key(&e.id)),
            }
        }
        self.row_ids = es.iter().map(|e| e.id.clone()).collect();
        let rows: Vec<_> = es
            .into_iter()
            .map(|e| BookItem {
                cover: cover_image(&e.id),
                author: e.author.clone().into(),
                title: e.title.into(),
                meta: if e.year == 0 {
                    if e.id.starts_with("ext:") { format!("{} · офлайн", e.author) } else { e.author.clone() }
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
        let grid: Vec<BookRow> = rows.chunks(3).map(|c| {
            let blank = || BookItem { title: "".into(), author: "".into(), meta: "".into(), cover: cover_image(""), progress: 0 };
            BookRow {
                n: c.len() as i32,
                a: c.first().cloned().unwrap_or_else(blank),
                b: c.get(1).cloned().unwrap_or_else(blank),
                c: c.get(2).cloned().unwrap_or_else(blank),
            }
        }).collect();
        ui.set_result_count(rows.len() as i32);
        ui.set_recents(strings(folio_reader_core::study::recent_searches(&self.lib)));
        ui.set_remind_goal(folio_reader_core::study::reminder(&self.lib, false));
        ui.set_remind_quote(folio_reader_core::study::reminder(&self.lib, true));
        ui.set_grid_rows(ModelRc::from(Rc::new(VecModel::from(grid))));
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
        // Книга дня — по локальной дате, а не по UTC-суткам.
        let today = chrono::Local::now().date_naive();
        use chrono::Datelike;
        let b = &BOOKS[(today.year() as usize * 366 + today.ordinal() as usize)
            % BOOKS.len()];
        ui.set_daily(b.title.into());
        ui.set_daily_author(b.author.into());
        ui.set_daily_meta(format!("{} · ~{} мин", b.author, b.minutes).into());
        ui.set_shelf_total(all.len() as i32);
        ui.set_shelf_opened(self.lib.progress.len() as i32);
        ui.set_shelf_finished(self.lib.finished.len() as i32);
        ui.set_daily_cover(cover_image(b.id));
        self.continue_id = recent.map(|(id, _)| id.clone());
        match recent {
            Some((id, p)) => {
                let e = all.iter().find(|e| &e.id == id);
                let title = e.map(|e| e.title.as_str()).unwrap_or(id);
                let chapters = e.map(|e| e.chapters).unwrap_or(0);
                ui.set_continue_title(title.into());
                ui.set_continue_author(
                    e.map(|e| e.author.as_str()).unwrap_or("").into());
                ui.set_continue_cover(cover_image(id));
                ui.set_continue_pct((p.fraction * 100.).round() as i32);
                ui.set_continue_meta(format!("Глава {}/{}",
                    p.pos.chapter + 1, chapters).into());
                ui.set_continue_label(format!("Продолжить: {title}").into());
            }
            None => {
                ui.set_continue_author("".into());
                ui.set_continue_title("".into());
                ui.set_continue_label("".into());
            }
        }
        let ext = self.lib.imports.keys().filter(|id| id.starts_with("ext:")).count();
        let cache_bytes: u64 = self.store.as_ref().and_then(|s| s.dir())
            .map(|d| std::fs::read_dir(d.join("translations")).map(|rd| rd.flatten()
                .filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum()).unwrap_or(0))
            .unwrap_or(0);
        ui.set_offline_info(format!(
            "Офлайн: 15 встроенных книг · скачано из библиотек: {ext} · кэш переводов: {} КБ",
            cache_bytes / 1024
        ).into());
        ui.set_offline_mode(features::offline_mode(&self.lib));
        ui.set_autobackup_label(features::autobackup_label(self).into());
        ui.set_font_size_px(self.lib.settings.font.into());
        ui.set_edge(self.lib.settings.margin.into());
        ui.set_serif(self.lib.settings.serif);
        // Тема по времени перекрывает ручную, пока включена; акцент и
        // движение — из тех же settings, что переживают облако и бэкап.
        use chrono::Timelike;
        let hour = chrono::Local::now().hour();
        use folio_reader_core::preferences as pref;
        ui.set_theme_idx(pref::effective_theme(
            self.lib.settings.theme, pref::theme_auto(&self.lib), hour).into());
        ui.set_theme_auto(pref::theme_auto(&self.lib));
        ui.set_accent_idx(pref::accent(&self.lib).into());
        ui.set_motion(pref::motion(&self.lib));
        ui.set_greeting(pref::greeting(hour).into());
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
        result_books: vec![],
        similar_ids: vec![],
        quote_query: String::new(),
        quote_indices: vec![],
        row_ids: vec![],
        last_tab: 0,
        continue_id: None,
        card_id: None,
    }));
    app.borrow_mut().refresh(&ui);
    features::maybe_autobackup(&app.borrow());
    ui.set_onboard(folio_reader_core::preferences::needs_onboarding(
        &app.borrow().lib));
    study_ui::connect(&ui, app.clone());
    reader_prefs::connect(&ui, app.clone());
    catalog_ui::connect(&ui, app.clone());
    cloud_ui::connect(&ui, app.clone());
    features::connect(&ui, app.clone());
    #[cfg(target_os = "android")]
    {
        let weak = ui.as_weak();
        let app = app.clone();
        i_slint_backend_android_activity::set_folio_page_callback(move |next| {
            let Some(u) = weak.upgrade() else {
                return false;
            };
            if !study_ui::active() || !reader_prefs::owns_page_keys(&u) {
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
            a.show_card(&u, &id)
        }
    });
    callback!(on_open_continue, |a, u| {
        if let Some(id) = a.continue_id.clone() {
            u.set_panel(0);
            a.open(&u, &id, None)
        }
    });
    callback!(on_card_read, |a, u| {
        if let Some(id) = a.card_id.clone() {
            u.set_panel(0);
            a.open(&u, &id, None)
        }
    });
    callback!(on_card_author, |a, u| {
        if let Some(id) = a.card_id.clone() {
            if let Some(e) = entries(&a.lib).into_iter().find(|e| e.id == id) {
                a.query = e.author.clone();
                a.genre = 0;
                a.sort = 2;
                a.reader = None;
                a.last_tab = 1;
                u.set_origin_tab(1);
                u.set_section(1);
                u.set_panel(0);
                u.set_query(e.author.into());
                a.refresh(&u);
            }
        }
    });
    callback!(on_card_star, |a, u| {
        if let Some(id) = a.card_id.clone() {
            if !a.lib.favorites.remove(&id) {
                a.lib.favorites.insert(id.clone());
            }
            a.persist(&u);
            a.show_card(&u, &id);
        }
    });
    callback!(on_card_download, |a, u| {
        if let Some(id) = a.card_id.clone() {
            match a.set_downloaded(&id) {
                Ok(()) => {
                    a.persist(&u);
                    a.show_card(&u, &id);
                    u.set_status("Книга уже доступна офлайн".into());
                }
                Err(e) => u.set_status(e.into()),
            }
        }
    });
    callback!(on_open_day, |a, u| {
        let today = chrono::Local::now().date_naive();
        use chrono::Datelike;
        let id = BOOKS[(today.year() as usize * 366 + today.ordinal() as usize)
            % BOOKS.len()].id;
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
            if u.get_panel() == 19 {
                if let Some(id) = a.result_books.get(i as usize).cloned() {
                    u.set_panel(0);
                    a.open(&u, &id, Some(pos));
                }
            } else if let Some(r) = a.reader.as_mut() {
                r.seek(pos);
                u.set_panel(0);
                a.sync_reader(&u)
            }
        }
    });
    callback!(on_find_all, |a, u, q| {
        // Полнотекстовый поиск по всем книгам, как в обычной версии.
        let query = q.trim().to_owned();
        if query.chars().count() < 2 {
            u.set_status("Введите хотя бы два символа".into());
            return;
        }
        let mut labels = Vec::new();
        let mut positions = Vec::new();
        let mut books = Vec::new();
        for e in entries(&a.lib) {
            if labels.len() >= 50 { break; }
            let doc = if let Some(b) = a.lib.imports.get(&e.id) {
                Some(Document { chapters: b.chapters.clone() })
            } else {
                serde_json::from_str::<Document>(book_json(&e.id)).ok()
            };
            let Some(doc) = doc else { continue };
            if let Ok(r) = Reader::from_document(&e.id, doc, Position::default()) {
                for (pos, label) in r.find_limited(&query, 5.min(50 - labels.len())) {
                    labels.push(format!("{} · {}", e.title, label));
                    positions.push(pos);
                    books.push(e.id.clone());
                    if labels.len() >= 50 { break; }
                }
            }
        }
        a.result_pos = positions;
        a.result_books = books;
        u.set_matches(strings(labels));
        u.set_panel(19);
    });
    callback!(on_remember_search, |a, u, q| {
        if folio_reader_core::study::remember_search(&mut a.lib, &q).is_ok() {
            a.persist(&u);
            u.set_recents(strings(
                folio_reader_core::study::recent_searches(&a.lib)));
        }
    });
    callback!(on_card_follow, |a, u| {
        if let Some(id) = a.card_id.clone() {
            if let Some(e) = entries(&a.lib).into_iter().find(|e| e.id == id) {
                match folio_reader_core::study::toggle_follow(&mut a.lib, &e.author) {
                    Ok(on) => {
                        a.persist(&u);
                        u.set_card_following(on);
                        u.set_status(if on {
                            format!("Подписка на автора: {}", e.author)
                        } else {
                            format!("Подписка снята: {}", e.author)
                        }.into());
                    }
                    Err(e) => u.set_status(e.into()),
                }
            }
        }
    });
    callback!(on_card_delete, |a, u| {
        if let Some(id) = a.card_id.clone() {
            if id.starts_with("ext:") && a.lib.imports.remove(&id).is_some() {
                if let Some(metas) = a.lib.legacy_v2.as_mut()
                    .and_then(|v| v.get_mut("extBooks"))
                    .and_then(|v| v.as_array_mut())
                {
                    metas.retain(|m| m["id"].as_str() != Some(id.as_str()));
                }
                a.lib.progress.remove(&id);
                a.lib.favorites.remove(&id);
                a.lib.finished.remove(&id);
                a.lib.marks.retain(|m| m.id != id);
                if let Some(store) = &mut a.store { store.books_changed(); }
                a.persist(&u);
                u.set_panel(0);
                a.refresh(&u);
                u.set_status("Скачанная книга удалена".into());
            }
        }
    });
    callback!(on_pick_similar, |a, u, i| {
        if let Some(id) = a.similar_ids.get(i as usize).cloned() {
            a.show_card(&u, &id);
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
        // Шрифт/поля зовут prefs с эффективной темой: при авто-теме ручную
        // тему не трогаем, иначе смена шрифта ломала бы авто-режим.
        if !folio_reader_core::preferences::theme_auto(&a.lib) {
            a.lib.settings.theme = theme.clamp(0, 2) as u8;
        }
        a.lib.settings.serif = serif;
        a.lib.settings.margin = edge.clamp(4, 32) as u8;
        a.persist(&u);
        a.refresh(&u)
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
    callback!(on_theme_set, |a, u, theme| {
        // Явный выбор темы выключает авто-тему, иначе выбор «не срабатывал» бы.
        let _ = folio_reader_core::preferences::set_theme_auto(&mut a.lib, false);
        a.lib.settings.theme = theme.clamp(0, 2) as u8;
        a.persist(&u);
        a.refresh(&u);
    });
    callback!(on_accent_set, |a, u, v| {
        if let Ok(v) = u8::try_from(v) {
            match folio_reader_core::preferences::set_accent(&mut a.lib, v) {
                Ok(()) => { a.persist(&u); a.refresh(&u); }
                Err(e) => u.set_status(e.into()),
            }
        }
    });
    callback!(on_theme_auto_toggle, |a, u| {
        let on = !folio_reader_core::preferences::theme_auto(&a.lib);
        match folio_reader_core::preferences::set_theme_auto(&mut a.lib, on) {
            Ok(()) => { a.persist(&u); a.refresh(&u);
                u.set_status(if on {
                    "Тема по времени: светлая с 7 до 20, тёмная ночью"
                } else { "Тема по времени выключена" }.into()); }
            Err(e) => u.set_status(e.into()),
        }
    });
    callback!(on_motion_toggle, |a, u| {
        let on = !folio_reader_core::preferences::motion(&a.lib);
        match folio_reader_core::preferences::set_motion(&mut a.lib, on) {
            Ok(()) => { a.persist(&u); a.refresh(&u); }
            Err(e) => u.set_status(e.into()),
        }
    });
    callback!(on_theme_tick, |a, u| {
        // Раз в минуту: тема по времени и приветствие не отстают от часов.
        a.refresh(&u);
    });
    callback!(on_onboard_done, |a, u, dest| {
        let _ = folio_reader_core::preferences::set_onboarded(&mut a.lib);
        a.persist(&u);
        u.set_onboard(false);
        if dest == 1 {
            a.reader = None; a.last_tab = 1;
            u.set_origin_tab(1); u.set_section(1); u.set_panel(0);
            a.refresh(&u);
        } else {
            let today = chrono::Local::now().date_naive();
            use chrono::Datelike;
            let id = BOOKS[(today.year() as usize * 366 + today.ordinal() as usize)
                % BOOKS.len()].id;
            u.set_panel(0);
            a.open(&u, id, None);
        }
    });
    callback!(on_onboard_show, |a, u| {
        let _ = a;
        u.set_onboard(true);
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
        assert!(u.get_onboard());
        u.invoke_onboard_done(1);
        assert!(!u.get_onboard());
        assert_eq!(u.get_section(), 1);
        u.invoke_nav(0);
        assert_eq!(u.get_books().row_count(), 0);
        u.invoke_nav(1);
        assert_eq!(u.get_books().row_count(), 15);
        u.invoke_offline_toggle();
        u.invoke_cloud_login("reader@example.invalid".into(), "".into(), false);
        assert!(u.get_cloud_info().contains("офлайн"));
        assert!(!u.get_cloud_busy());
        u.invoke_cloud_action(0);
        assert!(u.get_cloud_info().contains("не отправлен"));
        u.invoke_cloud_action(2);
        assert!(u.get_cloud_info().contains("не отправлен"));
        u.invoke_online_search(0, "offline".into());
        assert!(!u.get_online_busy());
        assert!(u.get_online_info().contains("офлайн"));
        u.invoke_online_get(0);
        assert!(u.get_online_info().contains("офлайн"));
        u.invoke_check_update();
        assert!(!u.get_update_busy());
        assert!(u.get_update_label().contains("офлайн"));
        u.invoke_offline_toggle();
        u.invoke_filter("Алиса".into(), 0, 1);
        assert_eq!(u.get_books().row_count(), 1);
        u.invoke_pick(0);
        assert_eq!(u.get_panel(), 18);
        assert!(!u.get_card_title().is_empty());
        assert!(u.get_card_similar().row_count() > 0);
        u.invoke_card_author();
        assert_eq!(u.get_section(), 1);
        assert!(u.get_books().row_count() >= 1);
        u.invoke_pick(0);
        u.invoke_card_read();
        assert_eq!(u.get_section(), 4);
        assert_eq!(u.get_chapter_names().row_count(), 12);
        u.invoke_chapter(5);
        assert_eq!(u.get_chapter_index(), 5);
        assert!(u.get_reader_eta().contains("До конца главы"));
        u.invoke_seek_chapter(0.5);
        assert!(u.get_chapter_pct() >= 40);
        u.invoke_chapter(5);
        u.invoke_chapter_note_save("кролик опаздывает".into());
        assert_eq!(u.get_chapter_note(), "кролик опаздывает");
        let text = u.get_page_text();
        u.invoke_toggle_mark("домик".into());
        u.invoke_toggle_star();
        u.invoke_nav(2);
        assert_eq!(u.get_marks().row_count(), 1);
        u.invoke_pick_mark(0);
        assert_eq!(u.get_chapter_index(), 5);
        assert_eq!(u.get_page_text(), text);
        u.invoke_nav(3);
        u.invoke_accent_set(2);
        assert_eq!(u.get_accent_idx(), 2);
        u.invoke_theme_auto_toggle();
        assert!(u.get_theme_auto());
        u.invoke_prefs(25, 2, true, 20);
        assert!(u.get_theme_auto());
        u.invoke_theme_set(2);
        assert!(!u.get_theme_auto());
        assert_eq!(u.get_theme_idx(), 2);
        u.invoke_find_all("Гуров".into());
        assert_eq!(u.get_panel(), 19);
        assert!(u.get_matches().row_count() >= 1);
        u.invoke_pick_hit(0);
        assert_eq!(u.get_section(), 4);
        u.invoke_remember_search("Гуров".into());
        assert_eq!(u.get_recents().row_count(), 1);
        drop(u);
        let restored = make_window(Some(file.clone()));
        assert_eq!(restored.get_font_size_px(), 25);
        assert_eq!(restored.get_theme_idx(), 2);
        assert_eq!(restored.get_accent_idx(), 2);
        assert!(!restored.get_onboard());
        assert!(!restored.get_continue_label().is_empty());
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
        let dims = std::env::var("FOLIO_FRAME_SIZE").unwrap_or_else(|_| "393x800".into());
        let (w,h) = dims.split_once('x').unwrap();
        let size = (w.parse::<u32>().unwrap(),h.parse::<u32>().unwrap());
        u.window().set_size(slint::PhysicalSize::new(size.0, size.1));
        let frame = |name: &str| {
            i_slint_backend_testing::mock_elapsed_time(
                std::time::Duration::from_millis(400));
            slint::platform::update_timers_and_animations();
            let img = u.window().take_snapshot().unwrap();
            assert_eq!((img.width(), img.height()), size);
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
        let tap = |x: f32, y: f32| {
            use slint::platform::{PointerEventButton, WindowEvent};
            let position = slint::LogicalPosition::new(x, y);
            u.window().dispatch_event(WindowEvent::PointerPressed { button: PointerEventButton::Left, position });
            u.window().dispatch_event(WindowEvent::PointerReleased { button: PointerEventButton::Left, position });
        };
        // The pale primary CTA is the only wide, solid light region on the welcome screen.
        let welcome = frame("onboarding");
        let primary_rows: Vec<usize> = welcome.chunks_exact(size.0 as usize).enumerate()
            .filter(|(_, row)| row.iter().filter(|p| p[0] > 170 && p[1] > 170 && p[2] > 160).count() * 2 > row.len())
            .map(|(y, _)| y).collect();
        assert!(primary_rows.len() >= 24, "no visible welcome CTA: {size:?}");
        let catalog_y = *primary_rows.last().unwrap() as f32 + 32.;
        assert!(catalog_y < size.1 as f32, "second welcome action is offscreen");
        tap(size.0 as f32 * 0.75, catalog_y);
        assert!(!u.get_onboard() && u.get_section() == 1, "welcome catalog button was not actionable");
        u.invoke_nav(0);
        frame("shelf");
        tap(size.0 as f32 * 0.4, size.1 as f32 - 40.);
        assert_eq!(u.get_section(), 1, "shelf tab bar clipped or intercepted input at {size:?}");
        u.invoke_nav(2);
        frame("marks");
        u.invoke_show_study(5);
        frame("collections");
        u.invoke_show_study(7);
        frame("quotes");
        u.invoke_show_study(10);
        frame("stats");
        u.set_panel(0);
        u.invoke_nav(3);
        frame("settings");
        u.set_panel(17);
        frame("cloud");
        u.set_panel(13);
        frame("reader-prefs");
        u.set_panel(0);
        u.invoke_nav(1);
        u.set_grid_view(false);
        let a = frame("catalog");
        u.set_grid_view(true);
        frame("grid");
        u.set_grid_view(false);
        u.set_panel(12);
        u.set_online_busy(true);
        frame("loading");
        u.set_online_busy(false);
        frame("online");
        u.set_panel(0);
        u.invoke_pick(0);
        frame("card");
        u.invoke_card_download();
        u.invoke_nav(1);
        u.invoke_filter("".into(), 8, 0);
        assert_eq!(u.get_result_count(), 1);
        u.invoke_pick(0);
        u.invoke_card_read();
        let b = frame("reader");
        let page_before = u.get_page_label();
        assert!(u.get_can_next());
        tap(size.0 as f32 - 50., size.1 as f32 - 32.);
        assert_ne!(u.get_page_label(), page_before, "next page not reachable at {size:?}");
        u.invoke_turn(false);
        u.set_panel(20);
        frame("chapters");
        u.set_panel(0);
        assert!(a.iter().zip(&b).filter(|(l, r)| l != r).count() > 3000);
        u.invoke_nav(0);
        assert_eq!(u.get_result_count(), 0, "the only open book is already the shelf hero");
        assert!(!u.get_continue_label().is_empty());
        frame("shelf-continue");
        u.invoke_nav(3);
        u.invoke_prefs(24, 1, true, 16);
        u.invoke_nav(0);
        u.invoke_open_continue();
        let c = frame("reader-light");
        assert!(b.iter().zip(c).filter(|(l, r)| *l != r).count() > 20000);
        u.invoke_nav(3);
        u.invoke_prefs(36, 1, true, 16);
        u.invoke_nav(0);
        u.invoke_open_continue();
        u.set_title_text("Очень длинное название книги, которое не должно сдвигать навигацию и обложки".into());
        assert_eq!(u.get_font_size_px(), 36);
        frame("reader-large-long-title");
        let large_before = u.get_page_label();
        tap(size.0 as f32 - 50., size.1 as f32 - 32.);
        assert_ne!(u.get_page_label(), large_before, "36px reader next action not reachable");
        u.hide().unwrap();
        drop(u);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
