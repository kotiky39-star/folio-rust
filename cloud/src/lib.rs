//! Sync for Folio. Never send local book text, backup files or tokens in a
//! state payload. No redirects, no public log of body/credentials, no silent writes.
use serde_json::{json, Map, Value};
use std::io::Read;
use std::time::Duration;
use url::Url;
use zeroize::Zeroizing;
const LIMIT: usize = 6 * 1024 * 1024;
type R<T> = Result<T, String>;
pub struct Session {
    uid: String,
    access: Zeroizing<String>,
    refresh: Zeroizing<String>,
}
impl Session {
    pub fn uid(&self) -> &str {
        &self.uid
    }
    /// Refresh token for durable storage in the app's private directory.
    pub fn refresh_token(&self) -> &str {
        &self.refresh
    }
    /// Restore a persisted session; the access token is renewed on first use.
    pub fn restore(uid: &str, refresh: &str) -> Option<Self> {
        if !uuid(uid) || refresh.is_empty() || refresh.len() >= 16384
            || refresh.bytes().any(|b| b.is_ascii_control() || b == b' ') {
            return None;
        }
        Some(Self { uid: uid.into(), access: Zeroizing::new(String::new()), refresh: Zeroizing::new(refresh.into()) })
    }
}
pub enum Login {
    Ready(Session),
    VerifyEmail,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub state: Value,
    pub stamp: String,
}
pub struct Request<'a> {
    pub verb: &'a str,
    pub url: Url,
    pub public: &'a str,
    pub bearer: Option<&'a str>,
    pub body: Option<&'a str>,
    pub representation: bool,
}
pub trait Transport {
    fn request(&self, req: Request<'_>) -> R<(u16, Value)>;
}
#[derive(Clone)]
pub struct Http {
    agent: ureq::Agent,
}
impl Default for Http {
    fn default() -> Self {
        Self {
            agent: ureq::AgentBuilder::new()
                .redirects(0)
                .timeout(Duration::from_secs(22))
                .timeout_connect(Duration::from_secs(6))
                .build(),
        }
    }
}
impl Transport for Http {
    fn request(&self, req: Request<'_>) -> R<(u16, Value)> {
        let mut r = self
            .agent
            .request(req.verb, req.url.as_str())
            .set("apikey", req.public)
            .set("Accept", "application/json");
        if let Some(b) = req.bearer {
            r = r.set("Authorization", &format!("Bearer {b}"))
        }
        if req.representation {
            r = r.set("Prefer", "return=representation")
        }
        let sent = match req.body {
            Some(s) => r.set("Content-Type", "application/json").send_string(s),
            None => r.call(),
        };
        let response = match sent {
            Ok(v) | Err(ureq::Error::Status(_, v)) => v,
            Err(_) => return Err("Нет соединения с сервером Folio".into()),
        };
        let status = response.status();
        if !(200..300).contains(&status) {
            return Ok((status, Value::Null));
        }
        let mut v = Zeroizing::new(Vec::new());
        response
            .into_reader()
            .take((LIMIT + 1) as u64)
            .read_to_end(&mut v)
            .map_err(|_| "Ответ не дочитан")?;
        if v.len() > LIMIT {
            return Err("Ответ сервера слишком велик".into());
        }
        Ok((
            status,
            if v.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&v).map_err(|_| "Нечитаемый ответ сервера")?
            },
        ))
    }
}
#[derive(Clone)]
pub struct Client<T = Http> {
    transport: T,
    public: String,
    origin: Url,
}
impl Client<Http> {
    pub fn configured() -> R<Self> {
        let k = option_env!("FOLIO_SUPABASE_PUBLISHABLE_KEY")
            .ok_or("Облако не настроено в этой сборке: сборщику нужен публичный ключ проекта")?;
        let origin = option_env!("FOLIO_SUPABASE_URL").ok_or("Сборщику нужен адрес проекта Supabase")?;
        Self::new(origin, k, Http::default())
    }
}
fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
fn session(v: &Value) -> R<Session> {
    let v = v.get("session").filter(|s| s.is_object()).unwrap_or(v);
    let token = |k: &str| {
        v[k].as_str()
            .filter(|s| {
                !s.is_empty()
                    && s.len() < 16384
                    && !s.bytes().any(|b| b.is_ascii_control() || b == b' ')
            })
            .map(|s| Zeroizing::new(s.to_owned()))
            .ok_or("Сервер не вернул полноценную сессию")
    };
    let uid = v["user"]["id"]
        .as_str()
        .filter(|s| uuid(s))
        .ok_or("Не подтверждён пользователь сессии")?
        .into();
    Ok(Session {
        uid,
        access: token("access_token")?,
        refresh: token("refresh_token")?,
    })
}
fn okay(s: u16) -> R<()> {
    if (200..300).contains(&s) {
        Ok(())
    } else {
        Err(match s {
            400 | 401 => "Сессия истекла или данные входа неверны".into(),
            403 => "Сервер отказал в доступе".into(),
            409 | 412 => "Облако изменилось. Обновите просмотр перед записью".into(),
            429 => "Слишком много запросов. Попробуйте позже".into(),
            _ => format!("Сервер Folio: HTTP {s}"),
        })
    }
}
impl<T: Transport> Client<T> {
    pub fn new(origin: &str, key: &str, transport: T) -> R<Self> {
        let origin = Url::parse(origin).map_err(|_| "Неверный адрес проекта Supabase")?;
        if origin.scheme() != "https" || origin.host_str().is_none() || !origin.username().is_empty()
            || origin.password().is_some() || origin.query().is_some() || origin.fragment().is_some()
            || origin.path() != "/" { return Err("Адрес облака должен быть HTTPS origin".into()); }
        if !key.starts_with("sb_publishable_")
            || key.len() < 20
            || key.len() > 1024
            || !key
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            return Err(
                "Нужен публичный publishable key исходного проекта Supabase, не секретный ключ"
                    .into(),
            );
        }
        Ok(Self {
            transport,
            public: key.into(),
            origin,
        })
    }
    fn endpoint(&self, path: &str) -> Url { self.origin.join(path).expect("static endpoint") }
    fn call(
        &self,
        verb: &str,
        url: Url,
        auth: Option<&str>,
        body: Option<&Value>,
        rep: bool,
    ) -> R<(u16, Value)> {
        let data = body
            .map(|b| serde_json::to_string(b).map(Zeroizing::new))
            .transpose()
            .map_err(|_| "Не удалось сформировать JSON")?;
        if data.as_ref().is_some_and(|s| s.len() > LIMIT) {
            return Err("Превышен размер данных синхронизации".into());
        }
        self.transport.request(Request {
            verb,
            url,
            public: &self.public,
            bearer: auth,
            body: data.as_ref().map(|s| s.as_str()),
            representation: rep,
        })
    }
    pub fn login(&self, email: &str, password: &str, register: bool) -> R<Login> {
        if email.trim().is_empty()
            || password.is_empty()
            || email.len() > 320
            || password.len() > 4096
        {
            return Err("Введите почту и пароль".into());
        }
        let path = if register {
            "/auth/v1/signup"
        } else {
            "/auth/v1/token?grant_type=password"
        };
        let (status, v) = self.call(
            "POST",
            self.endpoint(path),
            None,
            Some(&json!({"email":email.trim(),"password":password})),
            false,
        )?;
        okay(status)?;
        if register
            && v.get("access_token").is_none()
            && v.get("session").is_none_or(|x| x.is_null())
        {
            return Ok(Login::VerifyEmail);
        }
        Ok(Login::Ready(session(&v)?))
    }
    fn scoped(
        &self,
        s: &mut Session,
        verb: &str,
        u: Url,
        body: Option<&Value>,
        rep: bool,
    ) -> R<Value> {
        let (mut status, mut out) = if s.access.is_empty() {
            (401, Value::Null)
        } else {
            self.call(verb, u.clone(), Some(s.access.as_str()), body, rep)?
        };
        if status == 401 {
            let (code, v) = self.call(
                "POST",
                self.endpoint("/auth/v1/token?grant_type=refresh_token"),
                None,
                Some(&json!({"refresh_token":s.refresh.as_str()})),
                false,
            )?;
            okay(code)?;
            let new = session(&v)?;
            if new.uid != s.uid {
                return Err("Пользователь изменился; войдите заново".into());
            }
            *s = new;
            (status, out) = self.call(verb, u, Some(s.access.as_str()), body, rep)?;
        }
        okay(status)?;
        Ok(out)
    }
    pub fn pull(&self, s: &mut Session) -> R<Option<Row>> {
        let mut u = self.endpoint("/rest/v1/svecha_state");
        u.query_pairs_mut()
            .append_pair("user_id", &format!("eq.{}", s.uid))
            .append_pair("select", "user_id,state,updated_at");
        let v = self.scoped(s, "GET", u, None, false)?;
        parse_rows(&v, &s.uid)
    }
    /// Conditional update against the exact row observed by the user. An empty table is
    /// INSERT-only: another writer winning that race must generate a conflict, not an upsert.
    pub fn push(&self, s: &mut Session, expected: Option<&Row>, local: &Value) -> R<Row> {
        let data = outbound(local)?;
        if let Some(old) = expected {
            if outbound(&old.state)? != old.state {
                return Err("В облаке есть поля неизвестного формата. Запись отключена, чтобы их не потерять; локальное объединение доступно.".into());
            }
        }
        let mut u = self.endpoint("/rest/v1/svecha_state");
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
        let mut doc = json!({"state":data,"updated_at":now});
        let verb = if let Some(row) = expected {
            u.query_pairs_mut()
                .append_pair("user_id", &format!("eq.{}", s.uid))
                .append_pair("updated_at", &format!("eq.{}", row.stamp));
            "PATCH"
        } else {
            doc["user_id"] = s.uid.clone().into();
            "POST"
        };
        u.query_pairs_mut()
            .append_pair("select", "user_id,state,updated_at");
        let v = self.scoped(s, verb, u, Some(&doc), true)?;
        parse_rows(&v, &s.uid)?
            .ok_or("Данные изменились после просмотра; ничего не перезаписано".into())
    }
}
fn parse_rows(v: &Value, uid: &str) -> R<Option<Row>> {
    let rows = v.as_array().ok_or("Сервер не вернул массив")?;
    match rows.as_slice() {
        [] => Ok(None),
        [one] if one["user_id"] == uid && one["state"].is_object() => {
            let stamp = one["updated_at"]
                .as_str()
                .filter(|s| chrono::DateTime::parse_from_rfc3339(s).is_ok())
                .ok_or("Не подтверждена версия данных")?
                .into();
            Ok(Some(Row {
                stamp,
                state: one["state"].clone(),
            }))
        }
        _ => Err("Ответ сервера не соответствует этому аккаунту".into()),
    }
}
fn obj(v: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|k| v.get(*k).map(|vv| ((*k).into(), scalars(vv))))
            .collect(),
    )
}
fn with_map(v: &Value, f: impl Fn(&Value) -> Value) -> Value {
    Value::Object(
        v.as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), f(v)))
            .collect(),
    )
}
fn arr(v: &Value, f: impl Fn(&Value) -> Value) -> Value {
    Value::Array(v.as_array().into_iter().flatten().map(f).collect())
}
fn scalars(v: &Value) -> Value {
    if v.is_string() || v.is_boolean() || v.is_number() {
        v.clone()
    } else {
        Value::Null
    }
}
/// Whitelist the original state schema; never send unknown backup fields, external text,
/// signing/config data, app directory paths or auth-session data.
pub fn outbound(v: &Value) -> R<Value> {
    if !v.is_object() {
        return Err("Некорректное состояние чтения".into());
    }
    let mut m = Map::new();
    for (k, x) in v.as_object().unwrap() {
        let out = match k.as_str() {
            "settings" => obj(
                x,
                &[
                    "theme",
                    "fontSize",
                    "leading",
                    "font",
                    "align",
                    "margins",
                    "readerMode",
                    "largeUi",
                    "accent",
                    "catalogView",
                    "folioRustVolumePages",
                    "folioRustMargin",
                    "autoTheme",
                    "haptics",
                    "soundFx",
                    "iconVariant",
                    "warmth",
                ],
            ),
            "progress" => with_map(x, |p| obj(p, &["chapter", "ratio", "updated"])),
            "favorites" => arr(x, scalars),
            "bookmarks" => with_map(x, |bs| {
                arr(bs, |b| {
                    obj(
                        b,
                        &[
                            "chapter",
                            "ratio",
                            "title",
                            "label",
                            "note",
                            "created",
                            "at",
                            "id",
                            "text",
                            "excerpt",
                            "folioRustNote",
                        ],
                    )
                })
            }),
            "collections" => with_map(x, |a| arr(a, scalars)),
            "highlights" => arr(x, |p| {
                obj(p, &["id", "bookId", "chapter", "text", "note", "created"])
            }),
            "cards" => arr(x, |p| {
                obj(p, &["id", "word", "translation", "known", "due"])
            }),
            "stats" => {
                let mut val = json!({});
                for field in ["finished", "days"] {
                    if x[field].is_object() {
                        val[field] = with_map(&x[field], scalars)
                    }
                }
                if x["goal"].is_number() {
                    val["goal"] = x["goal"].clone()
                }
                val
            }
            "achievements" => with_map(x, scalars),
            "followedAuthors" | "recentSearches" => arr(x, scalars),
            "readerLang" | "parallelText" | "updatedAt" | "design" => scalars(x),
            _ => continue,
        };
        m.insert(k.clone(), out);
    }
    if !m.contains_key("progress") || !m.contains_key("settings") {
        return Err("Нет проверяемых данных пользователя".into());
    }
    Ok(m.into())
}
/// Non-destructive manual merge. Per-book progress uses latest recorded movement;
/// local display settings stay local. Collections/bookmarks/notes/cards are unions;
/// removing something on another device is never silently treated as a local deletion.
pub fn merge(local: &Value, remote: &Value) -> R<Value> {
    fn join(a: &Value, b: &Value) -> Value {
        match (a, b) {
            (Value::Object(l), Value::Object(r)) => {
                let mut out = r.clone();
                for (k, v) in l {
                    let value = out.get(k).map(|w| join(v, w)).unwrap_or_else(|| v.clone());
                    out.insert(k.clone(), value);
                }
                Value::Object(out)
            }
            (Value::Array(l), Value::Array(r)) => {
                let mut out = l.clone();
                let mut seen: std::collections::BTreeSet<String> =
                    l.iter().map(Value::to_string).collect();
                for v in r {
                    if seen.insert(v.to_string()) {
                        out.push(v.clone())
                    }
                }
                Value::Array(out)
            }
            _ => a.clone(),
        }
    }
    let a = outbound(local)?;
    let b = outbound(remote)?;
    let mut v = join(&a, &b);
    for (id, p) in b["progress"].as_object().into_iter().flatten() {
        let l = &a["progress"][id];
        if l.is_null() || p["updated"].as_u64().unwrap_or(0) > l["updated"].as_u64().unwrap_or(0) {
            v["progress"][id] = p.clone();
        }
    }
    for (day, n) in b["stats"]["days"].as_object().into_iter().flatten() {
        if let Some(r) = n.as_u64() {
            let l = a["stats"]["days"][day].as_u64().unwrap_or(0);
            v["stats"]["days"][day] = l.max(r).into()
        }
    }
    v["updatedAt"] = chrono::Utc::now().timestamp_millis().into();
    Ok(v)
}
/// Overlay an understood merge on the full *local* backup without publishing unknown
/// keys. The local pre-merge backup is saved separately before this is applied.
pub fn apply_local(local: &Value, known: &Value) -> Value {
    match (local, known) {
        (Value::Object(a), Value::Object(b)) => {
            let mut out = a.clone();
            for (k, v) in b {
                out.insert(
                    k.clone(),
                    a.get(k)
                        .map(|old| apply_local(old, v))
                        .unwrap_or_else(|| v.clone()),
                );
            }
            Value::Object(out)
        }
        (_, b) => b.clone(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    const UID: &str = "19da47ba-9f50-473c-8e54-59ef11230000";
    struct Mock {
        out: RefCell<VecDeque<(u16, Value)>>,
        req: RefCell<Vec<(String, String, Value)>>,
    }
    impl Mock {
        fn new(out: Vec<(u16, Value)>) -> Self {
            Self {
                out: RefCell::new(out.into()),
                req: Default::default(),
            }
        }
    }
    impl Transport for Mock {
        fn request(&self, r: Request) -> R<(u16, Value)> {
            assert_eq!(r.url.host_str(), Some("project.example.invalid"));
            self.req.borrow_mut().push((
                r.verb.into(),
                r.url.as_str().into(),
                r.body
                    .map(|x| serde_json::from_str(x).unwrap())
                    .unwrap_or_default(),
            ));
            self.out
                .borrow_mut()
                .pop_front()
                .ok_or("unexpected request".into())
        }
    }
    fn account() -> Value {
        json!({"access_token":"synthetic-access","refresh_token":"synthetic-refresh","user":{"id":UID}})
    }
    fn state() -> Value {
        json!({"progress":{},"settings":{"fontSize":18},"extra":"never sent","cloudAuth":{"access_token":"not-transmitted"},"extBooks":["book text"]})
    }
    fn make(out: Vec<(u16, Value)>) -> Client<Mock> {
        Client::new("https://project.example.invalid", "sb_publishable_mock_fixture", Mock::new(out)).unwrap()
    }
    #[test]
    fn no_secret_or_book_body_is_sent_and_no_automatic_sync_on_login() {
        let c = make(vec![(200, account())]);
        let s = c
            .login("test@example.invalid", "test-fixture", false)
            .unwrap();
        assert!(matches!(s, Login::Ready(_)));
        assert_eq!(c.transport.req.borrow().len(), 1);
        let x = outbound(&state()).unwrap();
        assert_eq!(x, json!({"settings":{"fontSize":18},"progress":{}}));
    }
    #[test]
    fn conditional_update_refuses_stale_and_holds_identity() {
        let row = json!({"user_id":UID,"updated_at":"2026-12-01T10:00:00Z","state":outbound(&state()).unwrap()});
        let c = make(vec![(200, json!([row])), (200, json!([]))]);
        let mut s = session(&account()).unwrap();
        let e = c.pull(&mut s).unwrap().unwrap();
        assert!(c.push(&mut s, Some(&e), &state()).is_err());
        let p = &c.transport.req.borrow()[1];
        assert_eq!(p.0, "PATCH");
        assert!(p.1.contains("updated_at=eq."));
        assert!(!p.2.to_string().contains("not-transmitted"));
    }
    #[test]
    fn first_save_is_insert_not_unconditional_upsert_and_foreign_row_is_rejected() {
        let c = make(vec![(409, Value::Null)]);
        assert!(c
            .push(&mut session(&account()).unwrap(), None, &state())
            .is_err());
        assert_eq!(c.transport.req.borrow()[0].0, "POST");
        assert!(parse_rows(&json!([{"user_id":"not-me","state":{}}]), UID).is_err());
    }
    #[test]
    fn refresh_cannot_switch_account() {
        let mut b = account();
        b["user"]["id"] = "d7513017-db23-46c8-be3b-dcceef120000".into();
        let c = make(vec![(401, Value::Null), (200, b)]);
        assert!(c.pull(&mut session(&account()).unwrap()).is_err());
        assert_eq!(c.transport.req.borrow().len(), 2);
    }
    #[test]
    fn merge_keeps_both_sides_and_respects_progress_and_day_counts() {
        let a = json!({"settings":{"theme":"night"},"progress":{"b":{"chapter":1,"updated":8}},"favorites":["a"],"stats":{"days":{"day":90}}});
        let b = json!({"settings":{"theme":"light"},"progress":{"b":{"chapter":2,"updated":9}},"favorites":["b"],"stats":{"days":{"day":180}}});
        let v = merge(&a, &b).unwrap();
        assert_eq!(v["progress"]["b"]["chapter"], 2);
        assert_eq!(v["settings"]["theme"], "night");
        assert_eq!(v["favorites"], json!(["a", "b"]));
        assert_eq!(v["stats"]["days"]["day"], 180);
    }
    #[test]
    fn unknown_remote_fields_refuse_write_without_network_or_silently_discarding_notes() {
        let c = make(vec![]);
        let mut s = session(&account()).unwrap();
        let e = Row {
            state: state(),
            stamp: "2026-12-01T10:00:00Z".into(),
        };
        assert!(c.push(&mut s, Some(&e), &state()).is_err());
        assert!(c.transport.req.borrow().is_empty());
        let local = json!({"progress":{},"settings":{"theme":"night","futureOption":true},"bookmarks":{"a":[{"id":"a","chapter":0,"ratio":0.1,"excerpt":"глава","folioRustNote":"моя запись"}]}});
        let p = outbound(&local).unwrap();
        assert_eq!(p["bookmarks"]["a"][0]["folioRustNote"], "моя запись");
        let applied = apply_local(&local, &p);
        assert_eq!(applied["settings"]["futureOption"], true);
    }
}
