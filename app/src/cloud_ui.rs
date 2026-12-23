//! Durable session (refresh token in private app storage) + automatic sync:
//! pull, non-destructive merge, conditional push. Manual actions remain.
use super::*;
use folio_cloud::{Client, Login, Row, Session};
use serde_json::Value;
use std::sync::mpsc::{self, Receiver, TryRecvError};
enum Reply {
    Auth(Result<Login, String>),
    Read(Session, Result<Option<Row>, String>),
    Sent(Session, Result<Row, String>),
}
#[derive(Default)]
struct Cloud {
    session: Option<Session>,
    review: Option<Option<Row>>,
    pending: Option<Receiver<Reply>>,
    /// 0 = manual/idle, 1 = auto pull in flight, 2 = auto push in flight.
    auto_stage: u8,
    need_sync: bool,
    seen_gen: u64,
    pushed_gen: u64,
    auto_allowed: bool,
    last_auto: Option<std::time::Instant>,
}
impl Cloud {
    fn acknowledge_push(&mut self, current_gen: u64) {
        self.auto_stage = 0;
        // A poll can already have seen an edit made while the worker was sending.
        self.need_sync = current_gen != self.pushed_gen;
    }
}
static DIRTY_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(super) fn mark_dirty() {
    DIRTY_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}
fn session_file(app: &Rc<RefCell<App>>) -> Option<PathBuf> {
    app.borrow().store.as_ref()?.dir().map(|d| d.join("folio-cloud-session.json"))
}
fn session_record(s: &Session, auto: bool) -> Value {
    serde_json::json!({"uid": s.uid(), "refresh": s.refresh_token(),
        "autoSyncFor": auto.then_some(s.uid())})
}
fn save_session(app: &Rc<RefCell<App>>, s: &Session, auto: bool) -> Result<(), String> {
    let path = session_file(app).ok_or("Недоступен каталог сессии")?;
    let mut data = session_record(s, auto);
    data["server"] = option_env!("FOLIO_SUPABASE_URL").ok_or("Не настроен сервер облака")?.into();
    write_session(&path, &data)
}
fn write_session(path: &std::path::Path, record: &Value) -> Result<(), String> {
    use std::io::Write;
    let parent = path.parent().ok_or("Недоступен каталог сессии")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    let mut options = std::fs::OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
    let result = (|| -> std::io::Result<()> {
        let mut f = options.open(&tmp)?;
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        f.write_all(record.to_string().as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() { let _ = std::fs::remove_file(&tmp); }
    result.map_err(|e| e.to_string())
}
fn decode_session(v: &Value) -> Option<(Session, bool)> {
    let s = Session::restore(v["uid"].as_str()?, v["refresh"].as_str()?)?;
    let allowed = v["autoSyncFor"].as_str() == Some(s.uid());
    Some((s, allowed))
}
fn load_session(app: &Rc<RefCell<App>>) -> Option<(Session, bool)> {
    let file = session_file(app)?;
    let v: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    decode_bound_session(&v, option_env!("FOLIO_SUPABASE_URL")?)
}
fn decode_bound_session(v: &Value, origin: &str) -> Option<(Session, bool)> {
    if v["server"].as_str() != Some(origin) { return None; }
    decode_session(v)
}
fn remove_session_files(path: &std::path::Path) -> Result<(), String> {
    for file in [path.with_extension("tmp"), path.to_path_buf()] {
        match std::fs::remove_file(file) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(format!("Не удалось удалить локальную сессию: {e}")),
        }
    }
    Ok(())
}
fn drop_session(app: &Rc<RefCell<App>>) -> Result<(), String> {
    let path = session_file(app).ok_or("Недоступен каталог сессии")?;
    remove_session_files(&path)
}
fn stamp_now() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}
fn repr(l: &Library) -> Result<Value, String> {
    let envelope = folio_reader_core::legacy::export_v2(l, bundled)?;
    serde_json::from_str(&envelope).map_err(|e| e.to_string())
}
fn merged(l: &Library, row: Option<&Row>) -> Result<(Value, Value), String> {
    let env = repr(l)?;
    let local = &env["state"];
    let result = if let Some(row) = row {
        folio_cloud::merge(local, &row.state)?
    } else {
        folio_cloud::outbound(local)?
    };
    Ok((env, result))
}
fn apply(a: &mut App, env: Value, known: &Value) -> Result<(), String> {
    if a.locked {
        return Err("Локальная библиотека повреждена: запись отключена".into());
    }
    let mut next = env;
    next["state"] = folio_cloud::apply_local(&next["state"], known);
    let parsed = folio_reader_core::legacy::import_v2(&next.to_string(), bundled)?;
    let store = a.store.as_mut().ok_or("Недоступен каталог приложения")?;
    store.backup_for_manual_sync(&a.lib)?;
    store.write(&parsed)?;
    a.lib = parsed;
    Ok(())
}
fn start(s: &mut Cloud, f: impl FnOnce() -> Reply + Send + 'static) -> Result<(), String> {
    if s.pending.is_some() {
        return Err("Дождитесь завершения запроса".into());
    }
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("folio-manual-sync".into())
        .spawn(move || {
            let _ = tx.send(f());
        })
        .map_err(|e| e.to_string())?;
    s.pending = Some(rx);
    Ok(())
}
fn summarize(v: &Value) -> String {
    format!(
        "Книг с прогрессом: {} · цитат: {} · коллекций: {}",
        v["progress"].as_object().map_or(0, |x| x.len()),
        v["highlights"].as_array().map_or(0, |x| x.len()),
        v["collections"].as_object().map_or(0, |x| x.len())
    )
}
pub(super) fn connect(u: &AppWindow, app: Rc<RefCell<App>>) {
    let state = Rc::new(RefCell::new(Cloud::default()));
    let cfg = Client::configured();
    u.set_cloud_available(cfg.is_ok());
    match cfg {
        Ok(_) => {
            if let Some((sess, allowed)) = load_session(&app) {
                let mut s = state.borrow_mut();
                u.set_cloud_account(sess.uid().into());
                s.session = Some(sess);
                s.auto_allowed = allowed;
                s.need_sync = allowed;
                u.set_cloud_session(true);
                u.set_cloud_auto(allowed);
                u.set_cloud_info(if allowed { "Сессия восстановлена. Синхронизация при сети…" }
                    else { "Сессия восстановлена. Автосинхронизация не включена." }.into());
                u.set_sync_label(if allowed { "Облако: синхронизация…" } else { "Облако: ручной режим" }.into());
            } else {
                u.set_cloud_info("Вход не выполнен".into());
                u.set_sync_label("Облако: вход не выполнен".into());
            }
        }
        Err(e) => {
            u.set_cloud_info(e.into());
            u.set_sync_label("Облако не настроено в сборке".into());
        }
    }
    let w = u.as_weak();
    let s = state.clone();
    let login_app = app.clone();
    u.on_cloud_login(move |email, pwd, register| {
        let Some(u) = w.upgrade() else { return };
        let mut s = s.borrow_mut();
        if s.pending.is_some() || s.session.is_some() {
            return;
        }
        if super::features::offline_mode(&login_app.borrow().lib) {
            u.set_cloud_info("Режим «всё офлайн»: вход и регистрация отключены".into());
            return;
        }
        let cfg = match Client::configured() {
            Ok(c) => c,
            Err(e) => {
                u.set_cloud_info(e.into());
                return;
            }
        };
        let email = email.to_string();
        let pwd = pwd.to_string();
        let r = start(&mut s, move || Reply::Auth(cfg.login(&email, &pwd, register)));
        if let Err(e) = r {
            u.set_cloud_info(e.into())
        } else {
            u.set_cloud_busy(true);
            u.set_cloud_info("Запрос входа…".into())
        }
    });
    let w = u.as_weak();
    let s = state.clone();
    let apps = app.clone();
    u.on_cloud_action(move|action|{let Some(u)=w.upgrade()else{return};let mut s=s.borrow_mut();if s.pending.is_some(){return}
 let res=(||->Result<(),String>{
 if matches!(action, 0 | 2 | 5) && super::features::offline_mode(&apps.borrow().lib) {
     return Err("Режим «всё офлайн»: сетевой запрос не отправлен".into());
 }
 match action{
 0=>{let c=Client::configured()?;let mut session=s.session.take().ok_or("Войдите в аккаунт")?;s.review=None;u.set_cloud_reviewed(false);start(&mut s,move||{let r=c.pull(&mut session);Reply::Read(session,r)})?;u.set_cloud_busy(true);u.set_cloud_info("Загружаем состояние, ничего не записываем…".into());},
 1=>{let row=s.review.as_ref().ok_or("Сначала посмотрите облачную копию")?;let Some(row)=row else{return Err("Облако пока пустое".into())};let mut a=apps.borrow_mut();let (env,data)=merged(&a.lib,Some(row))?;apply(&mut a,env,&data)?;a.refresh(&u);u.set_cloud_info("Объединено на телефоне. Копия до объединения сохранена.".into());}
 2=>{let c=Client::configured()?;let remote=s.review.clone().ok_or("Сначала посмотрите облачную копию")?;if apps.borrow().locked{return Err("Повреждённую локальную библиотеку не отправляем".into())}let (_,data)=merged(&apps.borrow().lib,remote.as_ref())?;let mut session=s.session.take().ok_or("Войдите в аккаунт")?;start(&mut s,move||{let r=c.push(&mut session,remote.as_ref(),&data);Reply::Sent(session,r)})?;u.set_cloud_busy(true);u.set_cloud_info("Сверяем версию и отправляем…".into());}
 3=>{drop_session(&apps)?;s.session=None;s.review=None;s.need_sync=false;s.auto_allowed=false;u.set_cloud_auto(false);u.set_cloud_account("".into());u.set_cloud_session(false);u.set_cloud_reviewed(false);u.set_cloud_info("Сессия удалена с телефона".into());u.set_sync_label("Облако: вход не выполнен".into());}
 4=>{let mut a=apps.borrow_mut();if a.locked{return Err("Исходный файл повреждён; автоматическая замена отключена".into())}let store=a.store.as_mut().ok_or("Нет хранилища")?;let backup=store.read_sync_backup()?;store.books_changed();store.write(&backup)?;a.lib=backup;a.refresh(&u);u.set_cloud_info("Восстановлена копия до синхронизации".into());}
 6=>{
    let session=s.session.as_ref().ok_or("Войдите в аккаунт")?;
    let allow=!s.auto_allowed;
    // Consent belongs to this login and cannot be inherited by a different account.
    save_session(&apps,session,allow)?;
    s.auto_allowed=allow;s.need_sync=allow;s.last_auto=None;
    u.set_cloud_auto(allow);
    u.set_cloud_info(if allow {"Библиотека связана. При доступной сети записи будут объединены."}
                     else {"Автосинхронизация отключена. Данные на телефоне сохранены."}.into());
    u.set_sync_label(if allow {"Облако: ожидает синхронизации"}else{"Облако: ручной режим"}.into());
 }
 5=>{if !s.auto_allowed{return Err("Сначала разрешите автосинхронизацию с текущим аккаунтом".into())} s.need_sync=true;s.last_auto=None;u.set_cloud_info("Синхронизация запущена…".into());}
 _=>return Err("Неизвестная операция".into())
 }Ok(())})();if let Err(e)=res{u.set_cloud_info(e.into())}
 });
    let w = u.as_weak();
    let apps = app.clone();
    u.on_cloud_poll(move || {
        let Some(u) = w.upgrade() else { return };
        let mut s = state.borrow_mut();
        // Pick up local changes for auto-sync.
        let gen = DIRTY_GEN.load(std::sync::atomic::Ordering::Relaxed);
        if gen != s.seen_gen {
            s.seen_gen = gen;
            if s.session.is_some() {
                s.need_sync = true;
            }
        }
        if s.pending.is_none() {
            // Maybe start an auto-sync cycle.
            let due = s.last_auto.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(45));
            if s.auto_allowed && s.need_sync && s.session.is_some() && due
                && !super::features::offline_mode(&apps.borrow().lib)
                && !apps.borrow().locked
            {
                if let Ok(c) = Client::configured() {
                    let mut session = s.session.take().unwrap();
                    s.auto_stage = 1;
                    s.last_auto = Some(std::time::Instant::now());
                    if start(&mut s, move || {
                        let r = c.pull(&mut session);
                        Reply::Read(session, r)
                    })
                    .is_ok()
                    {
                        u.set_cloud_busy(true);
                        u.set_sync_label("Облако: синхронизация…".into());
                    } else {
                        s.auto_stage = 0;
                    }
                }
            }
            return;
        }
        let r = match s.pending.as_ref().unwrap().try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Reply::Auth(Err("Запрос прерван".into())),
        };
        s.pending = None;
        u.set_cloud_busy(false);
        let stage = s.auto_stage;
        match r {
            Reply::Auth(Ok(Login::Ready(sess))) => {
                s.auto_allowed = false;
                let saved = save_session(&apps, &sess, false).is_ok();
                u.set_cloud_account(sess.uid().into());
                s.session = Some(sess);
                s.review = None;
                s.need_sync = false;
                s.last_auto = None;
                u.set_cloud_auto(false);
                u.set_cloud_info(if saved { "Вход выполнен. Автосинхронизация выключена: данные не отправлены." }
                    else { "Вход выполнен только для этого запуска. Сессию сохранить не удалось." }.into());
                u.set_sync_label("Облако: ручной режим".into());
            }
            Reply::Auth(Ok(Login::VerifyEmail)) => {
                u.set_cloud_info("Проверьте письмо для подтверждения регистрации".into())
            }
            Reply::Auth(Err(e)) => {
                s.auto_stage = 0;
                u.set_cloud_info(e.into())
            }
            Reply::Read(sess, Ok(row)) => {
                let _ = save_session(&apps, &sess, s.auto_allowed);
                if stage == 1 && super::features::offline_mode(&apps.borrow().lib) {
                    // The pull started online. Offline mode now prohibits the next push.
                    s.session = Some(sess);
                    s.auto_stage = 0;
                    s.review = None;
                    s.need_sync = true;
                    u.set_cloud_session(true);
                    u.set_cloud_reviewed(false);
                    u.set_sync_label("Облако: пауза в офлайн-режиме".into());
                    return;
                }
                if stage == 1 {
                    // Auto: merge locally, then conditional push.
                    let merged_data = {
                        let mut a = apps.borrow_mut();
                        match merged(&a.lib, row.as_ref()) {
                            Ok((env, data)) => match apply(&mut a, env, &data) {
                                Ok(()) => {
                                    a.refresh(&u);
                                    Ok(data)
                                }
                                Err(e) => Err(e),
                            },
                            Err(e) => Err(e),
                        }
                    };
                    match merged_data {
                        Ok(data) => {
                            let remote = row.clone();
                            s.review = Some(row);
                            match Client::configured() {
                                Ok(c) => {
                                    let mut session = sess;
                                    s.auto_stage = 2;
                                    s.pushed_gen = DIRTY_GEN.load(std::sync::atomic::Ordering::Relaxed);
                                    if start(&mut s, move || {
                                        let r = c.push(&mut session, remote.as_ref(), &data);
                                        Reply::Sent(session, r)
                                    })
                                    .is_ok()
                                    {
                                        u.set_cloud_busy(true);
                                    } else {
                                        s.auto_stage = 0;
                                        s.need_sync = true;
                                    }
                                }
                                Err(e) => {
                                    s.auto_stage = 0;
                                    s.session = Some(sess);
                                    u.set_cloud_info(e.into());
                                }
                            }
                        }
                        Err(e) => {
                            s.auto_stage = 0;
                            s.session = Some(sess);
                            s.need_sync = false;
                            u.set_cloud_info(format!("Автосинхронизация остановлена: {e}").into());
                            u.set_sync_label("Облако: нужна ручная проверка".into());
                        }
                    }
                } else {
                    s.session = Some(sess);
                    u.set_cloud_info(
                        row.as_ref()
                            .map(|r| format!("Серверная копия {}\n{}", r.stamp, summarize(&r.state)))
                            .unwrap_or_else(|| "На сервере ещё нет копии".into())
                            .into(),
                    );
                    s.review = Some(row);
                }
            }
            Reply::Sent(sess, Ok(row)) => {
                let _ = save_session(&apps, &sess, s.auto_allowed);
                s.session = Some(sess);
                s.review = Some(Some(row.clone()));
                if stage == 2 {
                    s.acknowledge_push(DIRTY_GEN.load(std::sync::atomic::Ordering::Relaxed));
                    let label = if s.need_sync { "Облако: новые изменения ждут отправки".to_owned() }
                        else {format!("Облако: синхронизировано в {}", stamp_now())};
                    u.set_sync_label(label.clone().into());
                    u.set_cloud_info(format!("{label}. Сервер подтвердил обновление.").into());
                } else {
                    u.set_cloud_info(format!("Сервер подтвердил обновление: {}", row.stamp).into());
                }
            }
            Reply::Read(sess, Err(e)) | Reply::Sent(sess, Err(e)) => {
                let _ = save_session(&apps, &sess, s.auto_allowed);
                s.session = Some(sess);
                s.review = None;
                if stage > 0 {
                    s.auto_stage = 0;
                    s.need_sync = true; // retry after the interval / when network returns
                    u.set_sync_label("Облако: ждёт сети, повтор позже".into());
                    u.set_cloud_info(format!("Синхронизация не удалась ({e}). Данные на телефоне целы, повторим автоматически.").into());
                } else {
                    u.set_cloud_info(e.into());
                }
            }
        }
        u.set_cloud_session(s.session.is_some() || s.pending.is_some());
        u.set_cloud_reviewed(s.review.is_some());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn logout_removes_both_private_files_and_reports_storage_errors() {
        let dir = std::env::temp_dir().join(format!("folio-private-logout-{}", std::process::id()));
        let path = dir.join("session.json");
        let tmp = path.with_extension("tmp");
        let data = serde_json::json!({"refresh":"local-fake-value"});
        write_session(&path, &data).unwrap();
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::create_dir(&tmp).unwrap(); // failure must not masquerade as logout
        assert!(remove_session_files(&path).is_err());
        assert!(path.exists());
        std::fs::remove_dir(&tmp).unwrap();
        std::fs::write(&tmp, b"local fake value").unwrap();
        remove_session_files(&path).unwrap();
        assert!(!tmp.exists() && !path.exists());
        remove_session_files(&path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn automatic_sync_is_opt_in_for_the_exact_restored_session_account() {
        let own = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
        let other = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
        let s = Session::restore(own, "synthetic-token").unwrap();
        assert!(!decode_session(&serde_json::json!({"uid":own,"refresh":"fixture"})).unwrap().1);
        assert!(!decode_session(&session_record(&s, false)).unwrap().1);
        let mut saved = session_record(&s, true);
        assert!(decode_session(&saved).unwrap().1);
        assert!(decode_bound_session(&saved, "https://one.example.invalid").is_none());
        saved["server"] = "https://one.example.invalid".into();
        assert!(decode_bound_session(&saved, "https://other.example.invalid").is_none());
        assert!(decode_bound_session(&saved, "https://one.example.invalid").unwrap().1);
        saved["uid"] = other.into();
        assert!(!decode_session(&saved).unwrap().1);
    }
    #[test]
    fn upload_acknowledgement_keeps_edits_made_while_in_flight_pending() {
        let mut cloud = Cloud { auto_stage: 2, pushed_gen: 4, seen_gen: 5, ..Default::default() };
        cloud.acknowledge_push(5);
        assert!(cloud.need_sync);
        cloud.pushed_gen = 5;
        cloud.acknowledge_push(5);
        assert!(!cloud.need_sync);
    }

    #[test]
    fn local_merge_fails_safe_and_can_recover_pre_merge_state_without_network() {
        i_slint_backend_testing::init_no_event_loop();
        let dir = std::env::temp_dir().join(format!("folio-cloud-local-{}", std::process::id()));
        let file = dir.join("state.json");
        let mut store = folio_reader_core::store::Store::new(file);
        let mut lib = Library::default();
        lib.import_txt("Записная книжка", "Мои данные").unwrap();
        lib.favorites.insert("alice".into());
        store.write(&lib).unwrap();
        let mut a = App {
            lib,
            store: Some(store),
            locked: false,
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
        };
        let row = Row {
            stamp: "2026-12-01T10:00:00Z".into(),
            state: serde_json::json!({"progress":{},"settings":{},"favorites":["gatsby"]}),
        };
        let (env, known) = merged(&a.lib, Some(&row)).unwrap();
        apply(&mut a, env, &known).unwrap();
        assert!(a.lib.favorites.contains("alice") && a.lib.favorites.contains("gatsby"));
        assert_eq!(a.lib.imports.len(), 1);
        let prev = a.store.as_ref().unwrap().read_sync_backup().unwrap();
        assert!(prev.favorites.contains("alice") && !prev.favorites.contains("gatsby"));
        assert_eq!(prev.imports.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
