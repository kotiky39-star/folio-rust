//! No background sync or durable account token. Sign-in, pull, local merge and
//! conditional remote write are separate, explicit user actions.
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
    u.set_cloud_info(match cfg {
        Ok(_) => "Вход не выполнен".into(),
        Err(e) => e.into(),
    });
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
        let r = start(&mut s, move || {
            Reply::Auth(cfg.login(&email, &pwd, register))
        });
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
 1=>{let row=s.review.as_ref().ok_or("Сначала посмотрите облачную копию")?;let Some(row)=row else{return Err("Облако пока пустое".into())};let mut a=apps.borrow_mut();let (env,data)=merged(&a.lib,Some(row))?;apply(&mut a,env,&data)?;a.refresh(&u);u.set_cloud_info("Объединено на телефоне. Копия до объединения сохранена. На сервер ничего не отправлено.".into());}
 2=>{let c=Client::configured()?;let remote=s.review.clone().ok_or("Сначала посмотрите облачную копию")?;if apps.borrow().locked{return Err("Повреждённую локальную библиотеку не отправляем".into())}let (_,data)=merged(&apps.borrow().lib,remote.as_ref())?;let mut session=s.session.take().ok_or("Войдите в аккаунт")?;start(&mut s,move||{let r=c.push(&mut session,remote.as_ref(),&data);Reply::Sent(session,r)})?;u.set_cloud_busy(true);u.set_cloud_info("Сверяем версию и отправляем…".into());}
 3=>{s.session=None;s.review=None;u.set_cloud_session(false);u.set_cloud_reviewed(false);u.set_cloud_info("Сеанс удалён из памяти телефона".into());}
 4=>{let mut a=apps.borrow_mut();if a.locked{return Err("Исходный файл повреждён; автоматическая замена отключена".into())}let store=a.store.as_mut().ok_or("Нет хранилища")?;let backup=store.read_sync_backup()?;store.books_changed();store.write(&backup)?;a.lib=backup;a.refresh(&u);u.set_cloud_info("Восстановлена копия до синхронизации".into());}
 _=>return Err("Неизвестная операция".into())
 }Ok(())})();if let Err(e)=res{u.set_cloud_info(e.into())}
 });
    let w = u.as_weak();
    u.on_cloud_poll(move || {
        let Some(u) = w.upgrade() else { return };
        let mut s = state.borrow_mut();
        let Some(rx) = &s.pending else { return };
        let r = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Reply::Auth(Err("Запрос прерван".into())),
        };
        s.pending = None;
        u.set_cloud_busy(false);
        match r {
            Reply::Auth(Ok(Login::Ready(sess))) => {
                s.session = Some(sess);
                s.review = None;
                u.set_cloud_info("Вход выполнен. Данные не отправлялись.".into());
            }
            Reply::Auth(Ok(Login::VerifyEmail)) => {
                u.set_cloud_info("Проверьте письмо для подтверждения регистрации".into())
            }
            Reply::Auth(Err(e)) => u.set_cloud_info(e.into()),
            Reply::Read(sess, Ok(row)) => {
                s.session = Some(sess);
                u.set_cloud_info(
                    row.as_ref()
                        .map(|r| format!("Серверная копия {}\n{}", r.stamp, summarize(&r.state)))
                        .unwrap_or_else(|| "На сервере ещё нет копии".into())
                        .into(),
                );
                s.review = Some(row);
            }
            Reply::Sent(sess, Ok(row)) => {
                s.session = Some(sess);
                u.set_cloud_info(format!("Сервер подтвердил обновление: {}", row.stamp).into());
                s.review = Some(Some(row));
            }
            Reply::Read(sess, Err(e)) | Reply::Sent(sess, Err(e)) => {
                s.session = Some(sess);
                s.review = None;
                u.set_cloud_info(e.into());
            }
        }
        u.set_cloud_session(s.session.is_some());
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
            row_ids: vec![],
            last_tab: 0,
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
