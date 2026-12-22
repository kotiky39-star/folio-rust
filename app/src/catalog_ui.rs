//! One explicit request at a time; the UI thread never blocks on a remote provider.
use super::*;
use folio_catalog::{Client, Downloaded, Hit, Provider};
use folio_reader_core::Import;
use std::sync::mpsc::{self, Receiver, TryRecvError};
enum Reply {
    Search(Result<Vec<Hit>, String>),
    Book(Result<Downloaded, String>),
}
#[derive(Default)]
struct Net {
    pending: Option<Receiver<Reply>>,
    hits: Vec<Hit>,
}
impl Net {
    fn launch(&mut self, work: impl FnOnce() -> Reply + Send + 'static) -> Result<(), String> {
        if self.pending.is_some() {
            return Err("Дождитесь текущего запроса".into());
        }
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("folio-public-catalog".into())
            .spawn(move || {
                let _ = tx.send(work());
            })
            .map_err(|e| e.to_string())?;
        self.pending = Some(rx);
        Ok(())
    }
}
fn titles(n: &Net) -> ModelRc<SharedString> {
    strings(n.hits.iter().map(|h| {
        format!(
            "{} · {}{}\n{}",
            h.source.label(),
            h.year,
            if h.may_download() {
                " · текст"
            } else {
                ""
            },
            h.title
        )
    }))
}
fn keep_book(app: &mut App, b: Downloaded) -> Result<String, String> {
    if !b.id.starts_with("ext:") || b.chapters.is_empty() {
        return Err("Источник вернул некорректную книгу".into());
    }
    let id = b.id;
    if !app.lib.imports.contains_key(&id) {
        let env = app
            .lib
            .legacy_v2
            .get_or_insert_with(|| serde_json::json!({"state":{}}))
            .as_object_mut()
            .ok_or("Повреждён заголовок библиотеки")?;
        let metas = env
            .entry("extBooks")
            .or_insert_with(|| serde_json::json!([]))
            .as_array_mut()
            .ok_or("Неверный список загруженных книг")?;
        metas.push(serde_json::json!({"id":id,"meta":{"id":id,"title":b.title,"author":b.author,"sourceUrl":b.source_url},"chapters":[]}));
        if let Some(store) = &mut app.store {
            store.books_changed();
        }
        app.lib.imports.insert(
            id.clone(),
            Import {
                title: b.title,
                chapters: b.chapters,
            },
        );
    }
    Ok(id)
}
pub(super) fn connect(ui: &AppWindow, app: Rc<RefCell<App>>) {
    let weak = ui.as_weak();
    ui.on_external(move |is_share, text| {
        let Some(u) = weak.upgrade() else { return };
        let w = u.as_weak();
        let completion = move |r: Result<(), String>| {
            if let Err(e) = r {
                let _ = w.upgrade_in_event_loop(move |u| u.set_status(e.into()));
            }
        };
        let r = if is_share {
            super::platform_links::share_text(&text, completion)
        } else {
            super::platform_links::open_url(&text, completion)
        };
        if let Err(e) = r {
            u.set_status(e.into());
        }
    });
    let state = Rc::new(RefCell::new(Net::default()));
    let n = state.clone();
    let w = ui.as_weak();
    ui.on_online_search(move |provider, q| {
        let Some(u) = w.upgrade() else { return };
        let Some(&p) = Provider::ALL.get(provider as usize) else {
            return;
        };
        let query = q.trim().to_owned();
        if query.chars().count() < 2 {
            u.set_online_info("Введите хотя бы два символа".into());
            return;
        }
        let mut n = n.borrow_mut();
        match n.launch(move || {
            Reply::Search(Client::new().search(p, &query).map_err(|e| e.to_string()))
        }) {
            Err(e) => u.set_online_info(e.into()),
            Ok(()) => {
                n.hits.clear();
                u.set_online_rows(titles(&n));
                u.set_online_busy(true);
                u.set_online_can_download(false);
                u.set_online_url("".into());
                u.set_online_pdf("".into());
                u.set_online_info(format!("Поиск: {}…", p.label()).into());
            }
        }
    });
    let n = state.clone();
    let w = ui.as_weak();
    ui.on_online_pick(move |idx| {
        let Some(u) = w.upgrade() else { return };
        let n = n.borrow();
        let Some(h) = n.hits.get(idx as usize) else {
            return;
        };
        u.set_online_selected(idx);
        u.set_online_can_download(h.may_download());
        u.set_online_info(
            format!(
                "{}\n{} · {} · {}",
                h.title,
                h.author,
                h.year,
                h.source.label()
            )
            .into(),
        );
        u.set_online_url(h.page.as_ref().map(|x| x.as_str()).unwrap_or("").into());
        u.set_online_pdf(h.pdf.as_ref().map(|x| x.as_str()).unwrap_or("").into());
    });
    let n = state.clone();
    let w = ui.as_weak();
    ui.on_online_get(move |idx| {
        let Some(u) = w.upgrade() else { return };
        let mut n = n.borrow_mut();
        let Some(h) = n
            .hits
            .get(idx as usize)
            .filter(|h| h.may_download())
            .cloned()
        else {
            return;
        };
        match n.launch(move || Reply::Book(Client::new().download(&h).map_err(|e| e.to_string()))) {
            Ok(()) => {
                u.set_online_busy(true);
                u.set_online_info("Загружаем текст…".into());
            }
            Err(e) => u.set_online_info(e.into()),
        }
    });
    let w = ui.as_weak();
    ui.on_online_poll(move || {
        let Some(u) = w.upgrade() else { return };
        let mut n = state.borrow_mut();
        let Some(rx) = &n.pending else { return };
        let msg = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Reply::Search(Err("Запрос прерван".into())),
        };
        n.pending = None;
        u.set_online_busy(false);
        match msg {
            Reply::Search(Ok(h)) => {
                n.hits = h;
                u.set_online_info(format!("Найдено: {}", n.hits.len()).into());
                u.set_online_rows(titles(&n));
            }
            Reply::Book(Ok(b)) => {
                let mut a = app.borrow_mut();
                match keep_book(&mut a, b) {
                    Err(e) => u.set_online_info(e.into()),
                    Ok(id) => {
                        a.persist(&u);
                        if u.get_section() == 1 && u.get_panel() == 12 {
                            u.set_panel(0);
                            a.open(&u, &id, None)
                        } else {
                            u.set_status("Книга сохранена в каталоге".into());
                            a.refresh(&u);
                        }
                    }
                }
            }
            Reply::Search(Err(e)) | Reply::Book(Err(e)) => {
                u.set_online_info(format!("Не удалось получить данные: {e}").into())
            }
        }
    });
}
