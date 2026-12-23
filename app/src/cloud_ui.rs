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
    last_auto: Option<std::time::Instant>,
}
static DIRTY_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(super) fn mark_dirty() {
    DIRTY_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}
fn session_file(app: &Rc<RefCell<App>>) -> Option<PathBuf> {
    app.borrow().store.as_ref()?.dir().map(|d| d.join("folio-cloud-session.json"))
}
fn save_session(app: &Rc<RefCell<App>>, s: &Session) {
    if let Some(file) = session_file(app) {
        let data = serde_json::json!({"uid": s.uid(), "refresh": s.refresh_token()});
        let tmp = file.with_extension("tmp");
        if std::fs::write(&tmp, data.to_string()).is_ok() {
            let _ = std::fs::rename(&tmp, &file);
        }
    }
}
fn load_session(app: &Rc<RefCell<App>>) -> Option<Session> {
    let file = session_file(app)?;
    let v: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    Session::restore(v["uid"].as_str()?, v["refresh"].as_str()?)
}
fn drop_session(app: &Rc<RefCell<App>>) {
    if let Some(file) = session_file(app) {
        let _ = std::fs::remove_file(file);
    }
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
            if let Some(sess) = load_session(&app) {
                let mut s = state.borrow_mut();
                s.session = Some(sess);
                s.need_sync = true;
                u.set_cloud_session(true);
                u.set_cloud_info("Сессия восстановлена. Синхронизация при сети…".into());
                u.set_sync_label("Облако: синхронизация…".into());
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
    u.on_cloud_login(move |email, pwd, register| {
        let Some(u) = w.upgrade() else { return };
        let mut s = s.borrow_mut();
        if s.pending.is_some() || s.session.is_some() {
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
 match action{
 0=>{let c=Client::configured()?;let mut session=s.session.take().ok_or("Войдите в аккаунт")?;s.review=None;u.set_cloud_reviewed(false);start(&mut s,move||{let r=c.pull(&mut session);Reply::Read(session,r)})?;u.set_cloud_busy(true);u.set_cloud_info("Загружаем состояние, ничего не записываем…".into());},
 1=>{let row=s.review.as_ref().ok_or("Сначала посмотрите облачную копию")?;let Some(row)=row else{return Err("Облако пока пустое".into())};let mut a=apps.borrow_mut();let (env,data)=merged(&a.lib,Some(row))?;apply(&mut a,env,&data)?;a.refresh(&u);u.set_cloud_info("Объединено на телефоне. Копия до объединения сохранена.".into());}
 2=>{let c=Client::configured()?;let remote=s.review.clone().ok_or("Сначала посмотрите облачную копию")?;if apps.borrow().locked{return Err("Повреждённую локальную библиотеку не отправляем".into())}let (_,data)=merged(&apps.borrow().lib,remote.as_ref())?;let mut session=s.session.take().ok_or("Войдите в аккаунт")?;start(&mut s,move||{let r=c.push(&mut session,remote.as_ref(),&data);Reply::Sent(session,r)})?;u.set_cloud_busy(true);u.set_cloud_info("Сверяем версию и отправляем…".into());}
 3=>{s.session=None;s.review=None;s.need_sync=false;drop_session(&apps);u.set_cloud_session(false);u.set_cloud_reviewed(false);u.set_cloud_info("Сессия удалена с телефона".into());u.set_sync_label("Облако: вход не выполнен".into());}
 4=>{let mut a=apps.borrow_mut();if a.locked{return Err("Исходный файл повреждён; автоматическая замена отключена".into())}let store=a.store.as_mut().ok_or("Нет хранилища")?;let backup=store.read_sync_backup()?;store.books_changed();store.write(&backup)?;a.lib=backup;a.refresh(&u);u.set_cloud_info("Восстановлена копия до синхронизации".into());}
 5=>{s.need_sync=true;s.last_auto=None;u.set_cloud_info("Синхронизация запущена…".into());}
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
            if s.need_sync && s.session.is_some() && due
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
                save_session(&apps, &sess);
                s.session = Some(sess);
                s.review = None;
                s.need_sync = true;
                s.last_auto = None;
                u.set_cloud_info("Вход выполнен, сессия сохранена. Синхронизация…".into());
                u.set_sync_label("Облако: синхронизация…".into());
            }
            Reply::Auth(Ok(Login::VerifyEmail)) => {
                u.set_cloud_info("Проверьте письмо для подтверждения регистрации".into())
            }
            Reply::Auth(Err(e)) => {
                s.auto_stage = 0;
                u.set_cloud_info(e.into())
            }
            Reply::Read(sess, Ok(row)) => {
                save_session(&apps, &sess);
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
                save_session(&apps, &sess);
                s.session = Some(sess);
                s.review = Some(Some(row.clone()));
                if stage == 2 {
                    s.auto_stage = 0;
                    s.need_sync = DIRTY_GEN.load(std::sync::atomic::Ordering::Relaxed) != s.seen_gen;
                    let label = format!("Облако: синхронизировано в {}", stamp_now());
                    u.set_sync_label(label.clone().into());
                    u.set_cloud_info(format!("{label}. Сервер подтвердил обновление.").into());
                } else {
                    u.set_cloud_info(format!("Сервер подтвердил обновление: {}", row.stamp).into());
                }
            }
            Reply::Read(sess, Err(e)) | Reply::Sent(sess, Err(e)) => {
                save_session(&apps, &sess);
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
