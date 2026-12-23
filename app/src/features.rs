//! Convenience features: chapter translation RU with cache, word translation,
//! quotes export, offline mode, optional owner-configured self-update.
use super::*;
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub(super) fn offline_mode(l: &Library) -> bool {
    l.legacy_v2.as_ref().unwrap_or(&serde_json::Value::Null)["state"]["settings"]
        ["folioOffline"]
        == true
}
fn set_offline(l: &mut Library, on: bool) -> Result<(), String> {
    let env = l
        .legacy_v2
        .get_or_insert_with(|| serde_json::json!({"state":{}}))
        .as_object_mut()
        .ok_or("Неверная оболочка данных")?;
    let state = env
        .entry("state")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or("Неверный формат данных")?;
    let settings = state
        .entry("settings")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or("Повреждены настройки")?;
    settings.insert("folioOffline".into(), on.into());
    Ok(())
}

fn chunks(text: &str, limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = String::new();
    for para in text.split("\n\n") {
        let mut rest = para;
        loop {
            if buf.chars().count() + rest.chars().count() + 2 <= limit {
                if !buf.is_empty() {
                    buf.push_str("\n\n");
                }
                buf.push_str(rest);
                break;
            }
            if !buf.is_empty() {
                out.push(std::mem::take(&mut buf));
                continue;
            }
            // Single oversized paragraph: cut at a sentence/space boundary.
            let cap = rest
                .char_indices()
                .nth(limit)
                .map_or(rest.len(), |(i, _)| i);
            let cut = rest[..cap]
                .rfind(['.', '!', '?', '\n', ' '])
                .map(|i| i + 1)
                .filter(|&i| i > cap / 2)
                .unwrap_or(cap);
            out.push(rest[..cut].trim().to_owned());
            rest = rest[cut..].trim_start();
            if rest.is_empty() {
                break;
            }
        }
    }
    if !buf.trim().is_empty() {
        out.push(buf);
    }
    out
}

fn parse_gtx(v: &serde_json::Value) -> Result<String, String> {
    let segs = v[0].as_array().ok_or("Нечитаемый ответ переводчика")?;
    let text: String = segs
        .iter()
        .filter_map(|s| s[0].as_str())
        .collect::<Vec<_>>()
        .join("");
    if text.trim().is_empty() {
        Err("Переводчик вернул пустой текст".into())
    } else {
        Ok(text)
    }
}

fn translate_text(text: &str) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(30))
        .timeout_connect(std::time::Duration::from_secs(8))
        .build();
    let mut parts = Vec::new();
    for chunk in chunks(text, 2400) {
        let url = url::Url::parse_with_params(
            "https://translate.googleapis.com/translate_a/single",
            [
                ("client", "gtx"),
                ("sl", "auto"),
                ("tl", "ru"),
                ("dt", "t"),
                ("q", chunk.as_str()),
            ],
        )
        .map_err(|e| e.to_string())?;
        let mut last_err = String::new();
        let mut done = None;
        for _ in 0..2 {
            match agent.get(url.as_str()).call() {
                Ok(r) => match r.into_string().map_err(|e| e.to_string())
                    .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).map_err(|e| e.to_string())) {
                    Ok(v) => {
                        done = Some(parse_gtx(&v)?);
                        break;
                    }
                    Err(e) => last_err = e.to_string(),
                },
                Err(e) => last_err = e.to_string(),
            }
        }
        parts.push(done.ok_or_else(|| {
            format!("Не удалось перевести: нужен интернет ({last_err})")
        })?);
    }
    Ok(parts.join("\n\n"))
}

thread_local! {
    static PENDING: RefCell<Option<Receiver<Reply>>> = const { RefCell::new(None) };
}
fn pending_busy() -> bool { PENDING.with(|p| p.borrow().is_some()) }
fn pending_set(rx: Receiver<Reply>) { PENDING.with(|p| *p.borrow_mut() = Some(rx)); }

enum Reply {
    Chapter(String, usize, Result<String, String>),
    Word(Result<String, String>),
}

fn cache_file(a: &App, id: &str, chapter: usize) -> Option<PathBuf> {
    let safe: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
        .collect();
    a.store
        .as_ref()?
        .dir()
        .map(|d| d.join("translations").join(format!("{safe}-{chapter}.txt")))
}

thread_local! {
    /// (книга, глава, оригинал, перевод, режим 1=RU 2=EN/RU)
    static TRANS: RefCell<Option<(String, usize, String, String, u8)>> =
        const { RefCell::new(None) };
}
fn parallel_text(original: &str, translated: &str) -> String {
    let orig: Vec<&str> = original.split("\n\n").collect();
    let tran: Vec<&str> = translated.split("\n\n").collect();
    if orig.len() == tran.len() && orig.len() > 1 {
        orig.iter().zip(&tran)
            .map(|(o, t)| format!("{o}\n{t}"))
            .collect::<Vec<_>>().join("\n\n")
    } else {
        format!("{original}\n\n— — —\n\n{translated}")
    }
}
fn show_translation(a: &App, u: &AppWindow, text: &str, cached: bool) {
    u.set_page_text(text.into());
    u.set_translated(true);
    u.set_page_label(
        format!(
            "Машинный перевод главы на русский{} · листайте прокруткой, EN — оригинал",
            if cached { " · из кэша, офлайн" } else { " · сохранён в кэш" }
        )
        .into(),
    );
    let _ = a;
}

pub(super) fn quotes_text(a: &App) -> String {
    let titles: std::collections::BTreeMap<String, String> = entries(&a.lib)
        .into_iter()
        .map(|e| (e.id, e.title))
        .collect();
    let quotes = folio_reader_core::study::quotes(&a.lib);
    let mut out = String::from("# Цитаты из Folio\n");
    for q in &quotes {
        out.push_str(&format!(
            "\n> {}\n>\n> — {}, глава {}{}\n",
            q.text.replace('\n', "\n> "),
            titles.get(&q.id).unwrap_or(&q.id),
            q.chapter + 1,
            if q.note.is_empty() {
                String::new()
            } else {
                format!(" · {}", q.note)
            }
        ));
    }
    if quotes.is_empty() {
        out.push_str("\nПока пусто.\n");
    }
    out
}


// --- Optional, owner-configured update channel ---
pub(super) const VERSION_CODE: i64 = 11;
pub(super) const VERSION_NAME: &str = "0.7.1";
fn update_channel(manifest: Option<&str>, apk: Option<&str>) -> Result<(String, String), String> {
    let parse = |raw: Option<&str>| -> Result<String, String> {
        let v = raw.ok_or("Канал обновлений не настроен в этой сборке")?;
        let u = url::Url::parse(v).map_err(|_| "Неверный адрес канала обновлений")?;
        if u.scheme() != "https" || u.host_str().is_none() || u.username() != "" ||
            u.password().is_some() || u.fragment().is_some() || v.trim() != v {
            return Err("Для канала обновлений нужен HTTPS без данных входа и фрагмента".into());
        }
        Ok(v.to_owned())
    };
    let pair = (parse(manifest)?, parse(apk)?);
    if pair.0 == pair.1 { return Err("Укажите отдельные URL манифеста и приложения".into()); }
    Ok(pair)
}
fn configured_update() -> Result<(String, String), String> {
    update_channel(option_env!("FOLIO_UPDATE_MANIFEST_URL"), option_env!("FOLIO_UPDATE_APK_URL"))
}
const MAX_APK: u64 = 96 * 1024 * 1024;

#[derive(Clone)]
struct Release { name: String }

fn parse_release(bytes: &[u8], current: i64, pinned_apk: &str) -> Result<Option<Release>, String> {
    if bytes.len() > 64 * 1024 { return Err("Манифест обновления слишком большой".into()); }
    let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| "Неверный манифест обновления")?;
    let code = v["versionCode"].as_i64().filter(|n| (1..=i32::MAX as i64).contains(n))
        .ok_or("В манифесте нет versionCode")?;
    let name = v["versionName"].as_str()
        .filter(|n| !n.trim().is_empty() && n.chars().count() <= 64 && !n.chars().any(char::is_control))
        .ok_or("В манифесте нет versionName")?;
    if v["apkUrl"].as_str() != Some(pinned_apk) {
        return Err("APK в манифесте не из канала Folio".into());
    }
    Ok((code > current).then(|| Release { name: name.into() }))
}

fn http_get(url: &str, secs: u64) -> Result<ureq::Response, String> {
    let r = ureq::AgentBuilder::new().redirects(5)
        .timeout(std::time::Duration::from_secs(secs))
        .timeout_connect(std::time::Duration::from_secs(8))
        .build().get(url).call()
        .map_err(|_| "Нет ответа от канала обновлений".to_owned())?;
    if r.status() != 200 { return Err(format!("Канал обновлений ответил {}", r.status())); }
    Ok(r)
}

fn check_release() -> Result<Option<Release>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    let (manifest, apk) = configured_update()?;
    http_get(&manifest, 20)?.into_reader().take(64 * 1024 + 1)
        .read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    parse_release(&bytes, VERSION_CODE, &apk)
}

fn download_apk(dir: &std::path::Path) -> Result<PathBuf, String> {
    use std::io::{Read, Write};
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join("folio-update.part");
    let dest = dir.join("folio-update.apk");
    let (_, apk) = configured_update()?;
    let body = http_get(&apk, 180)?;
    if body.header("Content-Length").and_then(|s| s.parse::<u64>().ok())
        .is_some_and(|n| n > MAX_APK) { return Err("APK обновления слишком большой".into()); }
    let write = (|| -> Result<(), String> {
        let mut reader = body.into_reader();
        let mut head = [0u8; 4];
        reader.read_exact(&mut head).map_err(|e| e.to_string())?;
        if &head != b"PK\x03\x04" { return Err("Скачанный файл не APK".into()); }
        let mut file = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        file.write_all(&head).map_err(|e| e.to_string())?;
        let copied = std::io::copy(&mut reader.take(MAX_APK - 4), &mut file).map_err(|e| e.to_string())?;
        if copied >= MAX_APK - 4 { return Err("APK обновления слишком большой".into()); }
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())
    })();
    if write.is_err() { let _ = std::fs::remove_file(&tmp); }
    write.map(|()| dest)
}

enum UpdateReply { Offer(Option<Release>), Ready(PathBuf), Err(String) }
thread_local! {
    static UPDATE_RX: RefCell<Option<Receiver<UpdateReply>>> = const { RefCell::new(None) };
    static UPDATE_OFFER: RefCell<Option<Release>> = const { RefCell::new(None) };
    static UPDATE_DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    // Already-downloaded APK waiting for install. Kept across the trip to
    // the system "install unknown apps" settings: the next tap installs
    // this file instead of checking/downloading again. The offer is kept
    // too, so if the file is gone (install started, then cancelled) the
    // next tap re-downloads rather than starting from a check.
    static UPDATE_READY: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Hand the downloaded APK to the Java installer. If Android has no
/// install permission yet, Java opens the system settings screen and
/// leaves the file in place; UPDATE_READY keeps it for the next tap.
fn start_install(u: &AppWindow, path: PathBuf) {
    u.set_update_label("Устанавливаем уже скачанное обновление…".into());
    let w = u.as_weak();
    let done = move |r: Result<(), String>| {
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(u) = w.upgrade() {
                u.set_update_label(match r {
                    Ok(()) => "Подтверди установку в окне Android. Если вместо этого открылись настройки — разреши установку, вернись и нажми ещё раз: файл уже скачан.".into(),
                    Err(e) => format!("{e} Файл обновления сохранён — нажми ещё раз.").into(),
                });
            }
        });
    };
    if let Err(e) = crate::platform_links::install_update(&path.to_string_lossy(), done) {
        u.set_update_label(format!("{e} Файл обновления сохранён — нажми ещё раз.").into());
    }
}


/// --- Недельная автокопия библиотеки (защита от порчи файла/потери места) ---
fn autobackup_dir(a: &App) -> Option<PathBuf> {
    a.store.as_ref()?.dir().map(|d| d.join("backups"))
}
fn autobackup_files(a: &App) -> Vec<(String, PathBuf)> {
    let Some(dir) = autobackup_dir(a) else { return vec![] };
    let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
        .map(|rd| rd.flatten().filter_map(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            let date = name.strip_prefix("folio-auto-")?
                .strip_suffix(".json")?.to_owned();
            chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d").ok()?;
            Some((date, f.path()))
        }).collect()).unwrap_or_default();
    out.sort();
    out
}
pub(super) fn autobackup_label(a: &App) -> String {
    match autobackup_files(a).last() {
        Some((date, _)) => format!(
            "Автокопия библиотеки раз в неделю · последняя: {date}. Хранится в данных приложения, последние 4 копии."),
        None => "Автокопия библиотеки раз в неделю появится при следующем запуске. Хранится в данных приложения, последние 4 копии.".into(),
    }
}
/// Пишет копию, если последней больше шести дней; старые сверх четырёх удаляет.
pub(super) fn maybe_autobackup(a: &App) {
    if a.locked { return; }
    let Some(dir) = autobackup_dir(a) else { return };
    let today = chrono::Local::now().date_naive();
    let files = autobackup_files(a);
    let fresh = files.last().and_then(|(date, _)| {
        chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()
    }).is_some_and(|date| (today - date).num_days() < 7);
    if fresh { return; }
    let Ok(data) = a.lib.encode() else { return };
    if std::fs::create_dir_all(&dir).is_err() { return; }
    let path = dir.join(format!("folio-auto-{}.json",
        today.format("%Y-%m-%d")));
    let tmp = dir.join("folio-auto.part");
    if std::fs::write(&tmp, data).is_ok()
        && std::fs::rename(&tmp, &path).is_ok() {
        let mut files = autobackup_files(a);
        while files.len() > 4 {
            let (_, old) = files.remove(0);
            let _ = std::fs::remove_file(old);
        }
    }
}

pub(super) fn connect(ui: &AppWindow, app: Rc<RefCell<App>>) {
    macro_rules! cb {($name:ident, |$a:ident, $u:ident $(,$arg:ident)*| $body:block)=>{{
        let w=ui.as_weak();let app=app.clone();
        ui.$name(move|$($arg),*|{if let Some($u)=w.upgrade(){let mut g=app.borrow_mut();let $a=&mut *g;$body}});}}}
    cb!(on_toggle_translate, |a, u| {
        // Цикл обычной версии: оригинал -> RU -> EN/RU параллельно -> оригинал.
        if u.get_parallel() {
            u.set_parallel(false);
            u.set_translated(false);
            TRANS.with(|t| *t.borrow_mut() = None);
            a.sync_reader(&u);
            return;
        }
        if u.get_translated() {
            let shown = TRANS.with(|t| {
                let mut slot = t.borrow_mut();
                match slot.as_mut() {
                    Some((_, _, orig, tran, mode)) => {
                        *mode = 2;
                        Some(parallel_text(orig, tran))
                    }
                    None => None,
                }
            });
            match shown {
                Some(text) => {
                    u.set_page_text(text.into());
                    u.set_parallel(true);
                    u.set_page_label(
                        "Параллельный текст: абзац оригинала, под ним перевод".into());
                }
                None => {
                    u.set_translated(false);
                    a.sync_reader(&u);
                }
            }
            return;
        }
        let Some(r) = &a.reader else { return };
        let (id, chapter) = (r.id.clone(), r.position.chapter);
        if let Some(file) = cache_file(a, &id, chapter) {
            if let Ok(text) = std::fs::read_to_string(&file) {
                if !text.trim().is_empty() {
                    let original = folio_reader_core::preferences::chapter_text(r);
                    TRANS.with(|t| *t.borrow_mut() =
                        Some((id.clone(), chapter, original, text.clone(), 1)));
                    show_translation(a, &u, &text, true);
                    return;
                }
            }
        }
        if offline_mode(&a.lib) {
            u.set_status("Режим «всё офлайн»: перевода этой главы в кэше нет".into());
            return;
        }
        if pending_busy() {
            u.set_status("Перевод уже идёт…".into());
            return;
        }
        let text = folio_reader_core::preferences::chapter_text(r);
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("folio-translate".into())
            .spawn(move || {
                let _ = tx.send(Reply::Chapter(id, chapter, translate_text(&text)));
            });
        match spawned {
            Ok(_) => {
                pending_set(rx);
                u.set_translate_busy(true);
                u.set_status("Переводим главу на русский (машинный перевод)…".into());
            }
            Err(e) => u.set_status(format!("Не удалось запустить перевод: {e}").into()),
        }
    });
    cb!(on_translate_word, |a, u| {
        let word = u.get_excerpt().trim().to_owned();
        if word.is_empty() || word.chars().count() > 500 {
            u.set_dict_text("Выделите слово или фразу до 500 символов".into());
            return;
        }
        if offline_mode(&a.lib) {
            u.set_dict_text("Режим «всё офлайн»: перевод слова недоступен".into());
            return;
        }
        if pending_busy() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("folio-dict".into())
            .spawn(move || {
                let _ = tx.send(Reply::Word(translate_text(&word)));
            })
            .is_ok()
        {
            pending_set(rx);
            u.set_translate_busy(true);
            u.set_dict_text("Переводим…".into());
        }
    });
    cb!(on_translate_poll, |a, u| {
        let reply = PENDING.with(|slot| {
            let mut slot = slot.borrow_mut();
            let Some(rx) = &*slot else { return None };
            match rx.try_recv() {
                Ok(r) => {
                    *slot = None;
                    Some(r)
                }
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    *slot = None;
                    Some(Reply::Word(Err("Перевод прерван".into())))
                }
            }
        });
        let Some(reply) = reply else { return };
        u.set_translate_busy(false);
        match reply {
            Reply::Chapter(id, chapter, Ok(text)) => {
                if let Some(file) = cache_file(a, &id, chapter) {
                    if let Some(dir) = file.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = std::fs::write(&file, &text);
                }
                let current = a
                    .reader
                    .as_ref()
                    .is_some_and(|r| r.id == id && r.position.chapter == chapter);
                if current && u.get_section() == 4 {
                    if let Some(r) = &a.reader {
                        let original =
                            folio_reader_core::preferences::chapter_text(r);
                        TRANS.with(|t| *t.borrow_mut() =
                            Some((id.clone(), chapter, original, text.clone(), 1)));
                    }
                    u.set_status("".into());
                    show_translation(a, &u, &text, false);
                } else {
                    u.set_status("Перевод главы сохранён в кэш".into());
                }
            }
            Reply::Chapter(_, _, Err(e)) => u.set_status(e.into()),
            Reply::Word(Ok(text)) => u.set_dict_text(text.into()),
            Reply::Word(Err(e)) => u.set_dict_text(e.into()),
        }
    });
    cb!(on_quotes_export, |a, u| {
        let text = quotes_text(a);
        let mut saved = false;
        if let Some(dir) = a.store.as_ref().and_then(|s| s.dir()) {
            saved = std::fs::write(dir.join("folio-quotes.md"), &text).is_ok();
        }
        if text.len() <= 30 * 1024 {
            u.invoke_external(true, text.into());
            if saved {
                u.set_status("Цитаты открыты для отправки".into());
            }
        } else if saved {
            u.set_status("Цитат много для отправки одним сообщением; экспорт частями пока недоступен".into());
        } else {
            u.set_status("Не удалось сохранить цитаты".into());
        }
    });
    cb!(on_offline_toggle, |a, u| {
        let on = !offline_mode(&a.lib);
        match set_offline(&mut a.lib, on) {
            Ok(()) => {
                u.set_offline_mode(on);
                if on && u.get_online_busy() { u.invoke_online_cancel(); }
                a.persist(&u);
                a.refresh(&u);
                u.set_status(
                    if on {
                        "Всё офлайн: онлайн-библиотеки и автосинхронизация на паузе"
                    } else {
                        "Онлайн-функции снова включены"
                    }
                    .into(),
                );
            }
            Err(e) => u.set_status(e.into()),
        }
    });
    cb!(on_check_update, |a, u| {
        if u.get_update_busy() { return; }
        // Downloaded already (e.g. permission was just granted in system
        // settings): install that file, do not check or download again.
        let ready = UPDATE_READY.with(|r| r.borrow().clone());
        if let Some(path) = ready {
            if path.is_file() {
                start_install(&u, path);
                return;
            }
            // File is gone: the install really started and was cancelled,
            // or Java rejected it. Fall through — the kept offer makes the
            // next step a re-download, not a fresh check.
            UPDATE_READY.with(|r| *r.borrow_mut() = None);
        }
        if offline_mode(&a.lib) {
            u.set_update_label("Режим «всё офлайн»: новые обновления не проверяются и не скачиваются".into());
            return;
        }
        if let Err(e) = configured_update() { u.set_update_label(e.into()); return; }
        let offer = UPDATE_OFFER.with(|o| o.borrow().clone());
        let (tx, rx) = mpsc::channel();
        let job: Box<dyn FnOnce() + Send> = match offer {
            Some(_rel) => {
                let Some(dir) = a.store.as_ref().and_then(|s| s.dir()) else {
                    u.set_status("Нет папки данных для скачивания обновления".into()); return;
                };
                UPDATE_DIR.with(|d| *d.borrow_mut() = Some(dir.clone()));
                Box::new(move || {
                    let _ = tx.send(match download_apk(&dir) {
                        Ok(p) => UpdateReply::Ready(p),
                        Err(e) => UpdateReply::Err(e),
                    });
                })
            }
            None => Box::new(move || {
                let _ = tx.send(match check_release() {
                    Ok(r) => UpdateReply::Offer(r),
                    Err(e) => UpdateReply::Err(e),
                });
            }),
        };
        match std::thread::Builder::new().name("folio-update".into()).spawn(job) {
            Ok(_) => {
                UPDATE_RX.with(|slot| *slot.borrow_mut() = Some(rx));
                u.set_update_busy(true);
                u.set_update_label(if UPDATE_OFFER.with(|o| o.borrow().is_some()) {
                    "Скачиваем обновление из канала Folio…".into()
                } else { "Проверяем обновление в канале Folio…".into() });
            }
            Err(e) => u.set_status(format!("Не удалось запустить обновление: {e}").into()),
        }
    });
    cb!(on_update_poll, |_a, u| {
        let reply = UPDATE_RX.with(|slot| {
            let mut slot = slot.borrow_mut();
            let Some(rx) = &*slot else { return None };
            match rx.try_recv() {
                Ok(r) => { *slot = None; Some(r) }
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => { *slot = None; Some(UpdateReply::Err("Проверка обновления прервана".into())) }
            }
        });
        let Some(reply) = reply else {
            // Прогресс скачивания по размеру частичного файла.
            if let Some(dir) = UPDATE_DIR.with(|d| d.borrow().clone()) {
                if let Ok(m) = std::fs::metadata(dir.join("folio-update.part")) {
                    u.set_update_label(format!(
                        "Скачиваем обновление из канала Folio… {:.1} МБ",
                        m.len() as f64 / 1048576.0).into());
                }
            }
            return;
        };
        u.set_update_busy(false);
        match reply {
            UpdateReply::Offer(Some(rel)) => {
                u.set_update_label(format!("Доступна версия {}. Нажми «Обновление приложения» ещё раз — скачается и Android предложит установить.", rel.name).into());
                UPDATE_OFFER.with(|o| *o.borrow_mut() = Some(rel));
            }
            UpdateReply::Offer(None) => {
                u.set_update_label(format!("Новых версий нет · Folio {VERSION_NAME}").into());
            }
            UpdateReply::Ready(path) => {
                // Keep UPDATE_OFFER and remember the file: if Java sends
                // the user to grant the install permission, the next tap
                // installs this download; if the install starts and is
                // cancelled (file consumed), the next tap re-downloads.
                UPDATE_READY.with(|r| *r.borrow_mut() = Some(path.clone()));
                u.set_update_label("Обновление скачано, открываем установщик Android…".into());
                start_install(&u, path);
            }
            UpdateReply::Err(e) => {
                UPDATE_READY.with(|r| *r.borrow_mut() = None);
                u.set_update_label(e.into());
            }
        }
    });
    cb!(on_clear_cache, |a, u| {
        let mut removed = 0usize;
        if let Some(dir) = a.store.as_ref().and_then(|s| s.dir()) {
            let cache = dir.join("translations");
            if let Ok(rd) = std::fs::read_dir(&cache) {
                for f in rd.flatten() {
                    if std::fs::remove_file(f.path()).is_ok() { removed += 1; }
                }
            }
        }
        a.refresh(&u);
        u.set_status(format!("Кэш переводов очищен: файлов {removed}").into());
    });
    cb!(on_reminders_toggle, |a, u, kind| {
        let quote = kind == 1;
        let on = !folio_reader_core::study::reminder(&a.lib, quote);
        match folio_reader_core::study::set_reminder(&mut a.lib, quote, on) {
            Ok(()) => {
                a.persist(&u);
                u.set_remind_goal(folio_reader_core::study::reminder(&a.lib, false));
                u.set_remind_quote(folio_reader_core::study::reminder(&a.lib, true));
                push_extras(a);
                u.set_status(if on {
                    if quote { "Цитата дня в 9:00 включена" }
                    else { "Цель чтения в 20:00 включена" }
                } else { "Напоминание выключено" }.into());
            }
            Err(e) => u.set_status(e.into()),
        }
    });
    cb!(on_autobackup_restore, |a, u| {
        if a.locked {
            u.set_status("Сначала сохраните исходный повреждённый файл вне приложения".into());
            return;
        }
        let Some((date, path)) = autobackup_files(a).pop() else {
            u.set_status("Недельной автокопии пока нет".into());
            return;
        };
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|data| Library::decode(&data)) {
            Ok(lib) => {
                a.lib = lib;
                if let Some(store) = &mut a.store { store.books_changed(); }
                a.persist(&u);
                u.set_panel(0);
                a.refresh(&u);
                u.set_status(format!("Восстановлена автокопия от {date}").into());
            }
            Err(e) => u.set_status(format!("Автокопия не принята: {e}").into()),
        }
    });
    ui.set_offline_mode(offline_mode(&app.borrow().lib));
}

/// Напоминания и виджет «Продолжить» через Java-мост FolioExtras.
pub(super) fn push_extras(a: &App) {
    let goal = folio_reader_core::study::reminder(&a.lib, false);
    let quote = folio_reader_core::study::reminder(&a.lib, true);
    let all = entries(&a.lib);
    let (title, meta) = match a.lib.progress.iter().max_by_key(|(_, p)| p.last) {
        Some((id, p)) => {
            let t = all.iter().find(|e| &e.id == id)
                .map(|e| e.title.clone()).unwrap_or_else(|| id.clone());
            (t, format!("Глава {} · {}%", p.pos.chapter + 1,
                (p.fraction * 100.).round() as i32))
        }
        None => ("Folio".into(), "Выберите книгу в каталоге".into()),
    };
    let _ = crate::platform_links::apply_extras(goal, quote, &title, &meta,
        Box::new(|_| {}));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chunks_respect_limit_and_keep_text() {
        let text = format!("{}\n\n{}", "Слово ".repeat(600), "Конец.".repeat(100));
        let parts = chunks(&text, 2400);
        assert!(parts.len() > 1);
        assert!(parts.iter().all(|p| p.chars().count() <= 2400));
        assert!(parts.join(" ").contains("Конец."));
    }
    #[test]
    fn release_parse_pins_channel_and_version() {
        let manifest = "https://updates.example.invalid/manifest.json";
        let apk = "https://updates.example.invalid/folio.apk";
        assert!(update_channel(None, Some(apk)).is_err());
        assert!(update_channel(Some(manifest), Some("http://updates.example.invalid/folio.apk")).is_err());
        assert_eq!(update_channel(Some(manifest), Some(apk)).unwrap().1, apk);
        let doc = |code: i64, url: &str| format!(
            r#"{{"versionCode":{code},"versionName":"0.6.0","apkUrl":"{url}"}}"#);
        assert!(parse_release(doc(9, apk).as_bytes(), 8, apk).unwrap().is_some());
        assert!(parse_release(doc(8, apk).as_bytes(), 8, apk).unwrap().is_none());
        assert!(parse_release(doc(9, "https://example.test/x.apk").as_bytes(), 8, apk).is_err());
        assert!(parse_release(b"{}", 7, apk).is_err());
    }
    #[test]
    fn parallel_text_interleaves_paragraphs() {
        assert_eq!(parallel_text("One\n\nTwo", "Раз\n\nДва"),
            "One\nРаз\n\nTwo\nДва");
        assert!(parallel_text("One", "Раз\n\nДва").contains("— — —"));
    }
    #[test]
    fn gtx_parse_joins_segments() {
        let v = serde_json::json!([[["Привет ", "Hello "], ["мир", "world"]], null, "en"]);
        assert_eq!(parse_gtx(&v).unwrap(), "Привет мир");
        assert!(parse_gtx(&serde_json::json!([])).is_err());
    }
}
