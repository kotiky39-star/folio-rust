//! Public book catalogs; credentials, cookies and reader history are never sent.
//! Blocking I/O: call on a worker, never on Android's UI/event thread.
use folio_reader_core::Chapter;
use serde_json::Value;
use std::fmt;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use url::Url;

const SEARCH_BYTES: usize = 2 * 1024 * 1024;
const BOOK_BYTES: usize = 12 * 1024 * 1024;
const RESULTS: usize = 24;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Provider {
    OpenLibrary,
    InternetArchive,
    Arxiv,
    Doaj,
    Wikisource,
}
impl Provider {
    pub const ALL: [Self; 5] = [
        Self::OpenLibrary,
        Self::InternetArchive,
        Self::Arxiv,
        Self::Doaj,
        Self::Wikisource,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::OpenLibrary => "Open Library",
            Self::InternetArchive => "Internet Archive",
            Self::Arxiv => "arXiv",
            Self::Doaj => "DOAJ",
            Self::Wikisource => "Викитека",
        }
    }
}
#[derive(Clone, Debug)]
enum DownloadKey {
    Archive(String),
    Wiki { page: u64, title: String },
}
#[derive(Clone, Debug)]
pub struct Hit {
    pub source: Provider,
    pub title: String,
    pub author: String,
    pub year: String,
    pub page: Option<Url>,
    pub pdf: Option<Url>,
    key: Option<DownloadKey>,
}
impl Hit {
    pub fn may_download(&self) -> bool {
        self.key.is_some()
    }
}
pub struct Downloaded {
    pub id: String,
    pub title: String,
    pub author: String,
    pub source_url: String,
    pub chapters: Vec<Chapter>,
}
#[derive(Debug)]
pub struct CatalogError(String);
impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for CatalogError {}
type R<T> = Result<T, CatalogError>;
fn err(s: impl Into<String>) -> CatalogError {
    CatalogError(s.into())
}

/// Управление идущим запросом из UI: пауза чтения, отмена, прогресс в байтах.
/// Пауза останавливает чтение тела; отмена прерывает между порциями.
#[derive(Default)]
pub struct Control {
    cancelled: AtomicBool,
    paused: AtomicBool,
    done: AtomicUsize,
    total: AtomicUsize,
}
impl Control {
    pub fn cancel(&self) { self.cancelled.store(true, Ordering::Relaxed); }
    pub fn cancelled(&self) -> bool { self.cancelled.load(Ordering::Relaxed) }
    pub fn set_paused(&self, on: bool) { self.paused.store(on, Ordering::Relaxed); }
    pub fn paused(&self) -> bool { self.paused.load(Ordering::Relaxed) }
    /// (скачано, всего или 0 если сервер не сказал размер)
    pub fn progress(&self) -> (usize, usize) {
        (self.done.load(Ordering::Relaxed), self.total.load(Ordering::Relaxed))
    }
    fn wait(&self) -> R<()> {
        while self.paused() {
            if self.cancelled() { return Err(err("Загрузка отменена")); }
            std::thread::sleep(Duration::from_millis(100));
        }
        if self.cancelled() { return Err(err("Загрузка отменена")); }
        Ok(())
    }
}
pub trait Transport {
    fn get(&self, url: &Url, max_bytes: usize) -> R<Vec<u8>>;
}
#[derive(Clone)]
pub struct Https {
    agent: ureq::Agent,
    control: Option<Arc<Control>>,
}
pub struct Client<T = Https> {
    http: T,
}
impl Default for Client<Https> {
    fn default() -> Self {
        Self::new()
    }
}
impl Client<Https> {
    pub fn new() -> Self { Self::with_control(None) }
    pub fn new_controlled(control: Arc<Control>) -> Self {
        Self::with_control(Some(control))
    }
    fn with_control(control: Option<Arc<Control>>) -> Self {
        Self {
            http: Https {
                agent: ureq::AgentBuilder::new()
                    .redirects(0)
                    .timeout(Duration::from_secs(22))
                    .timeout_connect(Duration::from_secs(6))
                    .user_agent("FolioRust/0.1 (https://github.com/kotiky39-star/folio-rust)")
                    .build(),
                control,
            },
        }
    }
}
fn host_family(u: &Url) -> Option<u8> {
    if u.scheme() != "https"
        || !u.username().is_empty()
        || u.password().is_some()
        || u.port_or_known_default() != Some(443)
    {
        return None;
    }
    let h = u.host_str()?;
    match h {
        "openlibrary.org" | "www.openlibrary.org" => Some(0),
        "archive.org" => Some(1),
        "export.arxiv.org" | "arxiv.org" | "www.arxiv.org" => Some(2),
        "doaj.org" | "www.doaj.org" => Some(3),
        "ru.wikisource.org" => Some(4),
        _ if h.ends_with(".archive.org") => Some(1),
        _ => None,
    }
}
fn allowed_redirect(from: &Url, to: &Url) -> bool {
    host_family(from).is_some() && host_family(from) == host_family(to)
}
impl Transport for Https {
    fn get(&self, start: &Url, max: usize) -> R<Vec<u8>> {
        let family = host_family(start).ok_or_else(|| err("Неизвестный адрес каталога"))?;
        if family == 2 {
            // arXiv's fair-use interval applies across instances of this client.
            static LAST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
            let slot = LAST.get_or_init(|| Mutex::new(None));
            let mut last = slot
                .lock()
                .map_err(|_| err("Каталог временно недоступен"))?;
            if let Some(t) = *last {
                if let Some(wait) = Duration::from_secs(3).checked_sub(t.elapsed()) {
                    std::thread::sleep(wait);
                }
            }
            *last = Some(Instant::now());
            drop(last);
        }
        let ctl = self.control.clone();
        let mut deadline = Instant::now() + Duration::from_secs(90);
        let mut u = start.clone();
        let mut out: Vec<u8> = Vec::new();
        let mut resumes = 0u8;
        'request: loop {
            if let Some(c) = &ctl { c.wait()?; }
            let time = deadline
                .checked_duration_since(Instant::now())
                .filter(|x| !x.is_zero())
                .ok_or_else(|| err("Каталог не ответил вовремя"))?;
            // identity: иначе gzip ломает и прогресс, и byte-range докачку.
            let mut req = self.agent.get(u.as_str())
                .set("Accept-Encoding", "identity")
                .timeout(time.min(Duration::from_secs(30)));
            if !out.is_empty() {
                // Докачка после обрыва: просим остаток, а не книгу заново.
                req = req.set("Range", &format!("bytes={}-", out.len()));
            }
            let resp = match req.call() {
                Ok(r) => r,
                Err(ureq::Error::Status(416, _)) if !out.is_empty() => return Ok(out),
                Err(ureq::Error::Status(n, _)) => {
                    return Err(err(format!("Каталог вернул HTTP {n}")))
                }
                Err(_) => {
                    if !out.is_empty() && resumes < 3
                        && !ctl.as_ref().is_some_and(|c| c.cancelled()) {
                        resumes += 1;
                        deadline = Instant::now() + Duration::from_secs(60);
                        continue 'request;
                    }
                    return Err(err("Нет связи с каталогом"));
                }
            };
            let status = resp.status();
            if (300..400).contains(&status) {
                let next = resp
                    .header("Location")
                    .and_then(|s| u.join(s).ok())
                    .ok_or_else(|| err("Пустой переход каталога"))?;
                if !allowed_redirect(start, &next) {
                    return Err(err("Переход за пределы каталога не выполнен"));
                }
                u = next;
                continue 'request;
            }
            if status == 200 && !out.is_empty() {
                out.clear(); // сервер проигнорировал Range — начинаем честно
            } else if status != 200 && status != 206 {
                return Err(err("Неожиданный ответ каталога"));
            }
            if let Some(c) = &ctl {
                let total = resp.header("Content-Length")
                    .and_then(|x| x.parse::<usize>().ok())
                    .map(|n| n + if status == 206 { out.len() } else { 0 })
                    .unwrap_or(0);
                if total > 0 { c.total.store(total, Ordering::Relaxed); }
                c.done.store(out.len(), Ordering::Relaxed);
            }
            if resp.header("Content-Length")
                .and_then(|x| x.parse::<usize>().ok())
                .is_some_and(|s| s + out.len() > max)
            {
                return Err(err("Ответ слишком большой"));
            }
            let mut reader = resp.into_reader();
            let mut buf = [0u8; 16384];
            loop {
                if let Some(c) = &ctl {
                    let paused_at = Instant::now();
                    c.wait()?;
                    deadline += paused_at.elapsed();
                }
                match reader.read(&mut buf) {
                    Ok(0) => return Ok(out),
                    Ok(n) => {
                        out.extend_from_slice(&buf[..n]);
                        if out.len() > max {
                            return Err(err("Ответ слишком большой"));
                        }
                        if let Some(c) = &ctl {
                            c.done.store(out.len(), Ordering::Relaxed);
                        }
                        if Instant::now() > deadline {
                            return Err(err("Каталог не ответил вовремя"));
                        }
                    }
                    Err(_) => {
                        if ctl.as_ref().is_some_and(|c| c.cancelled()) {
                            return Err(err("Загрузка отменена"));
                        }
                        if !out.is_empty() && resumes < 3 {
                            resumes += 1;
                            deadline = Instant::now() + Duration::from_secs(60);
                            continue 'request;
                        }
                        return Err(err("Не удалось прочитать ответ"));
                    }
                }
            }
        }
    }
}
fn strv(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .or_else(|| v.as_i64().map(|n| n.to_string()))
        .unwrap_or_default()
}
fn person(v: &Value) -> String {
    if let Some(a) = v.as_array() {
        a.iter()
            .take(6)
            .map(strv)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        strv(v)
    }
}
fn year(v: &Value) -> String {
    strv(v).chars().take(4).collect()
}
fn root(s: &str) -> Url {
    Url::parse(s).expect("static URLs are valid")
}
fn path(base: &str, segs: &[&str]) -> Url {
    let mut u = root(base);
    u.path_segments_mut()
        .expect("static hierarchical URL")
        .pop_if_empty()
        .extend(segs);
    u
}
fn archive_id(s: &str) -> bool {
    (1..=256).contains(&s.len())
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn ol_key(k: &str) -> Option<Url> {
    let id = k.strip_prefix("/works/")?;
    let num = id.strip_prefix("OL")?.strip_suffix("W")?;
    if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(path("https://openlibrary.org", &["works", id]))
}
fn paper_url(raw: &str) -> Option<Url> {
    let mut u = Url::parse(raw).ok()?;
    if u.scheme() == "http" {
        u.set_scheme("https").ok()?
    }
    if host_family(&u) != Some(2) {
        return None;
    }
    Some(u)
}
fn compact(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn make_hit(
    p: Provider,
    title: String,
    author: String,
    year: String,
    page: Option<Url>,
    key: Option<DownloadKey>,
) -> Option<Hit> {
    if title.trim().is_empty() {
        return None;
    }
    Some(Hit {
        source: p,
        title,
        author,
        year,
        page,
        pdf: None,
        key,
    })
}
fn wanted(q: &str) -> R<&str> {
    let q = q.trim();
    if !(2..=256).contains(&q.chars().count()) || q.chars().any(char::is_control) {
        Err(err("Введите от 2 до 256 знаков"))
    } else {
        Ok(q)
    }
}
fn request(p: Provider, q: &str) -> Url {
    match p {
        Provider::OpenLibrary => {
            let mut u = root("https://openlibrary.org/search.json");
            u.query_pairs_mut().extend_pairs([
                ("q", q),
                ("limit", "24"),
                (
                    "fields",
                    "key,title,author_name,first_publish_year,ia,ebook_access",
                ),
            ]);
            u
        }
        Provider::InternetArchive => {
            let escaped = q.replace('\\', "\\\\").replace('"', "\\\"");
            let term =
                format!("mediatype:texts AND (title:\"{escaped}\" OR creator:\"{escaped}\")");
            let mut u = root("https://archive.org/advancedsearch.php");
            u.query_pairs_mut().append_pair("q", &term).extend_pairs([
                ("fl[]", "identifier"),
                ("fl[]", "title"),
                ("fl[]", "creator"),
                ("fl[]", "date"),
                ("fl[]", "access-restricted-item"),
                ("sort[]", "downloads desc"),
                ("rows", "24"),
                ("output", "json"),
            ]);
            u
        }
        Provider::Arxiv => {
            let term = if q.strip_prefix("cat:").is_some_and(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
            }) {
                q.to_owned()
            } else {
                format!("all:\"{}\"", q.replace(['"', '\\'], " "))
            };
            let mut u = root("https://export.arxiv.org/api/query");
            u.query_pairs_mut()
                .append_pair("search_query", &term)
                .extend_pairs([
                    ("start", "0"),
                    ("max_results", "10"),
                    ("sortBy", "relevance"),
                ]);
            u
        }
        Provider::Doaj => {
            let mut u = path("https://doaj.org/api/search/articles", &[q]);
            u.query_pairs_mut().append_pair("pageSize", "10");
            u
        }
        Provider::Wikisource => {
            let mut u = root("https://ru.wikisource.org/w/api.php");
            u.query_pairs_mut().extend_pairs([
                ("action", "query"),
                ("format", "json"),
                ("list", "search"),
                ("srnamespace", "0"),
                ("srlimit", "12"),
                ("srsearch", q),
            ]);
            u
        }
    }
}
impl<T: Transport> Client<T> {
    pub fn with_transport(http: T) -> Self {
        Self { http }
    }
    fn bytes(&self, url: &Url, max: usize) -> R<Vec<u8>> {
        let v = self.http.get(url, max)?;
        if v.len() > max {
            return Err(err("Ответ слишком большой"));
        }
        Ok(v)
    }
    fn json(&self, url: &Url, max: usize) -> R<Value> {
        serde_json::from_slice(&self.bytes(url, max)?)
            .map_err(|_| err("Каталог вернул нечитаемый JSON"))
    }
    pub fn search(&self, source: Provider, query: &str) -> R<Vec<Hit>> {
        let u = request(source, wanted(query)?);
        if source == Provider::Arxiv {
            return atom(&self.bytes(&u, SEARCH_BYTES)?);
        }
        let v = self.json(&u, SEARCH_BYTES)?;
        let rows = match source {
            Provider::OpenLibrary => &v["docs"],
            Provider::InternetArchive => &v["response"]["docs"],
            Provider::Wikisource => &v["query"]["search"],
            Provider::Doaj => &v["results"],
            Provider::Arxiv => unreachable!(),
        };
        let rows = rows
            .as_array()
            .ok_or_else(|| err("Ответ каталога не содержит списка результатов"))?;
        Ok(rows
            .iter()
            .take(RESULTS)
            .filter_map(|r| match source {
                Provider::OpenLibrary => {
                    let key = if r["ebook_access"] == "public" {
                        r["ia"]
                            .as_array()
                            .and_then(|a| {
                                a.iter().find_map(|v| v.as_str().filter(|s| archive_id(s)))
                            })
                            .map(|s| DownloadKey::Archive(s.into()))
                    } else {
                        None
                    };
                    make_hit(
                        source,
                        strv(&r["title"]),
                        person(&r["author_name"]),
                        year(&r["first_publish_year"]),
                        r["key"].as_str().and_then(ol_key),
                        key,
                    )
                }
                Provider::InternetArchive => {
                    let id = r["identifier"].as_str().filter(|s| archive_id(s))?;
                    let key = (!truth(&r["access-restricted-item"]))
                        .then(|| DownloadKey::Archive(id.into()));
                    make_hit(
                        source,
                        strv(&r["title"]),
                        person(&r["creator"]),
                        year(&r["date"]),
                        Some(path("https://archive.org", &["details", id])),
                        key,
                    )
                }
                Provider::Doaj => {
                    let id = r["id"].as_str().filter(|s| archive_id(s))?;
                    let b = &r["bibjson"];
                    let authors = b["author"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .take(6)
                        .filter_map(|a| a["name"].as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    make_hit(
                        source,
                        strv(&b["title"]),
                        authors,
                        year(&b["year"]),
                        Some(path("https://doaj.org", &["article", id])),
                        None,
                    )
                }
                Provider::Wikisource => {
                    let title = r["title"].as_str()?;
                    let page = r["pageid"].as_u64().filter(|x| *x > 0)?;
                    let mut url = root("https://ru.wikisource.org/");
                    url.query_pairs_mut()
                        .append_pair("curid", &page.to_string());
                    make_hit(
                        source,
                        title.into(),
                        source.label().into(),
                        String::new(),
                        Some(url),
                        Some(DownloadKey::Wiki {
                            page,
                            title: title.into(),
                        }),
                    )
                }
                Provider::Arxiv => unreachable!(),
            })
            .collect())
    }

    pub fn download(&self, hit: &Hit) -> R<Downloaded> {
        let (id, source_url, text) = match &hit.key {
            Some(DownloadKey::Archive(id)) => {
                let meta = self.json(
                    &path("https://archive.org", &["metadata", id]),
                    SEARCH_BYTES,
                )?;
                if meta["metadata"]["identifier"].as_str() != Some(id)
                    || truth(&meta["is_dark"])
                    || truth(&meta["metadata"]["access-restricted-item"])
                {
                    return Err(err("Нет открытого текста"));
                }
                if !public_domain(&meta["metadata"]) {
                    return Err(err("У записи нет явной отметки public domain / CC0; доступна страница источника"));
                }
                let name = select_text_file(&meta["files"])?;
                let url = path("https://archive.org", &["download", id, name]);
                let b = self.bytes(&url, BOOK_BYTES)?;
                let text = String::from_utf8(b).map_err(|_| err("Текст не в UTF-8"))?;
                (
                    format!("ext:ia:{id}"),
                    path("https://archive.org", &["details", id]).to_string(),
                    text,
                )
            }
            Some(DownloadKey::Wiki { page, title }) => {
                let mut u = root("https://ru.wikisource.org/w/api.php");
                u.query_pairs_mut()
                    .extend_pairs([
                        ("action", "query"),
                        ("format", "json"),
                        ("prop", "extracts"),
                        ("explaintext", "1"),
                        ("redirects", "1"),
                        ("formatversion", "2"),
                    ])
                    .append_pair("pageids", &page.to_string());
                let v = self.json(&u, BOOK_BYTES)?;
                let article = v["query"]["pages"]
                    .as_array()
                    .and_then(|a| a.first())
                    .ok_or_else(|| err("Текст страницы недоступен"))?;
                let text = article["extract"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| err("У Викитеки нет читаемого текста этой страницы"))?;
                // Match JavaScript encodeURIComponent used by the original.
                let escaped = title
                    .bytes()
                    .map(|b| {
                        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
                            (b as char).to_string()
                        } else {
                            format!("%{b:02X}")
                        }
                    })
                    .collect::<String>();
                (
                    format!("ext:wiki:{escaped}"),
                    hit.page
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default(),
                    text.to_owned(),
                )
            }
            None => return Err(err("Источник предоставляет ссылку, а не загружаемый текст")),
        };
        let chapters = parse_book_text(&text)?;
        Ok(Downloaded {
            id,
            title: hit.title.clone(),
            author: hit.author.clone(),
            source_url,
            chapters,
        })
    }
}
fn truth(v: &Value) -> bool {
    v.as_bool().unwrap_or_else(|| {
        v.as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("true") || s == "1")
            || v.as_u64() == Some(1)
            || v.as_array().is_some_and(|a| a.iter().any(truth))
    })
}
// Only material explicitly tagged public domain/CC0 is downloaded from
// Internet Archive. Unclear rights, loans and publisher-only papers remain links.
fn public_domain(metadata: &Value) -> bool {
    fn licensed(raw: &str) -> bool {
        let Ok(url) = Url::parse(raw.trim()) else {
            return false;
        };
        matches!(url.scheme(), "http" | "https")
            && matches!(
                url.host_str(),
                Some("creativecommons.org" | "www.creativecommons.org")
            )
            && url.username().is_empty()
            && url.password().is_none()
            && (url.path().trim_end_matches('/') == "/publicdomain/mark/1.0"
                || url.path().trim_end_matches('/') == "/publicdomain/zero/1.0")
    }
    let licenses = &metadata["licenseurl"];
    let explicitly_licensed = licenses.as_str().is_some_and(licensed)
        || licenses
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v.as_str().is_some_and(licensed)));
    let rights = metadata["rights"].as_str().unwrap_or("").trim();
    explicitly_licensed
        || rights.eq_ignore_ascii_case("public domain")
        || rights.eq_ignore_ascii_case("cc0")
}
fn select_text_file(v: &Value) -> R<&str> {
    let rows = v.as_array().ok_or_else(|| err("В каталоге нет файлов"))?;
    rows.iter()
        .filter(|f| !truth(&f["private"]) && !truth(&f["restricted"]))
        .filter_map(|f| {
            let name = f["name"].as_str()?;
            let lower = name.to_ascii_lowercase();
            if !lower.ends_with(".txt")
                || lower.ends_with("_meta.txt")
                || lower.contains("_scandata")
                || name.contains(['\\', '/'])
                || name.chars().any(char::is_control)
            {
                return None;
            }
            let size = f["size"]
                .as_u64()
                .or_else(|| f["size"].as_str().and_then(|s| s.parse().ok()))
                .unwrap_or(0);
            if size > BOOK_BYTES as u64 {
                return None;
            }
            let rank = if lower.ends_with("-0.txt") {
                0u8
            } else if lower.ends_with("-8.txt") {
                1
            } else if lower.ends_with("_djvu.txt") {
                2
            } else {
                3
            };
            Some(((rank, std::cmp::Reverse(size)), name))
        })
        .min_by_key(|(k, _)| *k)
        .map(|(_, n)| n)
        .ok_or_else(|| err("Открытого текстового файла нет"))
}
fn atom(bytes: &[u8]) -> R<Vec<Hit>> {
    let s = std::str::from_utf8(bytes).map_err(|_| err("Ответ arXiv не в UTF-8"))?;
    let doc = roxmltree::Document::parse(s).map_err(|_| err("Повреждён ответ arXiv"))?;
    let feed = doc.root_element();
    if feed.tag_name().name() != "feed" {
        return Err(err("Ответ arXiv не является Atom"));
    }
    let mut hits = Vec::new();
    for entry in feed
        .children()
        .filter(|n| n.has_tag_name(("http://www.w3.org/2005/Atom", "entry")))
        .take(RESULTS)
    {
        let tag = |name| {
            entry
                .children()
                .find(|c| c.is_element() && c.tag_name().name() == name)
                .and_then(|c| c.text())
                .unwrap_or("")
        };
        let page = paper_url(tag("id"));
        if page.as_ref().is_some_and(|u| u.path().contains("/errors/")) {
            return Err(err("arXiv отклонил запрос"));
        }
        let authors = entry
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "author")
            .filter_map(|a| {
                a.children()
                    .find(|n| n.is_element() && n.tag_name().name() == "name")
                    .and_then(|n| n.text())
            })
            .take(6)
            .collect::<Vec<_>>()
            .join(", ");
        if let Some(mut h) = make_hit(
            Provider::Arxiv,
            compact(tag("title")),
            authors,
            tag("published").chars().take(4).collect(),
            page,
            None,
        ) {
            h.pdf = entry
                .children()
                .filter(|n| {
                    n.is_element()
                        && n.tag_name().name() == "link"
                        && n.attribute("type") == Some("application/pdf")
                })
                .find_map(|n| paper_url(n.attribute("href")?));
            hits.push(h);
        }
    }
    Ok(hits)
}
fn heading(s: &str) -> bool {
    if s.len() > 180 || s.lines().count() > 1 {
        return false;
    }
    let mut w = s.split_whitespace();
    let first = w
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| !c.is_alphabetic())
        .to_uppercase();
    w.next().is_some()
        && matches!(
            first.as_str(),
            "ГЛАВА"
                | "ЧАСТЬ"
                | "ПИСЬМО"
                | "ДЕЙСТВИЕ"
                | "ЯВЛЕНИЕ"
                | "ПЕСНЯ"
                | "CHAPTER"
                | "PART"
                | "BOOK"
                | "LETTER"
                | "ACT"
                | "SCENE"
                | "CANTO"
        )
}
pub fn parse_book_text(input: &str) -> R<Vec<Chapter>> {
    let normalized = input
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let sniff = normalized
        .trim_start()
        .chars()
        .take(100)
        .collect::<String>()
        .to_ascii_lowercase();
    if sniff.starts_with("<!doctype html")
        || sniff.starts_with("<html")
        || normalized.contains('\0')
    {
        return Err(err("Скачанный файл не является книгой"));
    }
    let mut start = 0;
    let mut end = normalized.len();
    let mut offset = 0;
    for line in normalized.split_inclusive('\n') {
        let x = line.trim_start().to_ascii_uppercase();
        let marker = x.starts_with("***") && x.contains("PROJECT GUTENBERG");
        if marker && x.contains("START OF ") {
            start = offset + line.len();
        }
        if marker && x.contains("END OF ") {
            end = offset;
            break;
        }
        offset += line.len();
    }
    let body = normalized.get(start..end).unwrap_or("");
    if body.trim().is_empty() {
        return Err(err("В книге не найден текст"));
    }
    let mut chapters = Vec::new();
    let mut current = Chapter {
        title: "Начало".into(),
        paragraphs: vec![],
    };
    let mut block: Vec<&str> = Vec::new();
    for line in body.lines().chain(std::iter::once("")) {
        if !line.trim().is_empty() {
            block.push(line.trim_end());
            continue;
        }
        if block.is_empty() {
            continue;
        }
        let verse = block.len() > 2 && block.iter().all(|s| s.chars().count() < 70);
        let para = block.join(if verse { "\n" } else { " " }).trim().to_owned();
        block.clear();
        if heading(&para) {
            if !current.paragraphs.is_empty() {
                chapters.push(current);
                current = Chapter {
                    title: para,
                    paragraphs: vec![],
                };
            } else if current.title == "Начало" {
                current.title = para;
            } else {
                current.paragraphs.push(para);
            }
        } else {
            if current.paragraphs.len() >= 120
                && (current.title.starts_with("Часть ") || current.title == "Начало")
            {
                chapters.push(current);
                current = Chapter {
                    title: format!("Часть {}", chapters.len() + 1),
                    paragraphs: vec![],
                };
            }
            current.paragraphs.push(para);
        }
    }
    if !current.paragraphs.is_empty() {
        chapters.push(current);
    }
    if chapters.is_empty() {
        return Err(err("Книга не содержит абзацев"));
    }
    Ok(chapters)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::VecDeque};
    struct Fake {
        replies: RefCell<VecDeque<Vec<u8>>>,
        seen: RefCell<Vec<Url>>,
    }
    impl Fake {
        fn with(s: &[&str]) -> Self {
            Self {
                replies: RefCell::new(s.iter().map(|x| x.as_bytes().to_vec()).collect()),
                seen: RefCell::new(vec![]),
            }
        }
    }
    impl Transport for Fake {
        fn get(&self, u: &Url, _: usize) -> R<Vec<u8>> {
            self.seen.borrow_mut().push(u.clone());
            self.replies
                .borrow_mut()
                .pop_front()
                .ok_or_else(|| err("unexpected fixture request"))
        }
    }
    const OL: &str = include_str!("../tests/fixtures/openlibrary.json");
    const IA: &str = include_str!("../tests/fixtures/archive.json");
    const META: &str = r#"{"metadata":{"identifier":"open-test","rights":"public domain"},"files":[{"name":"test_meta.txt","size":"40"},{"name":"private-0.txt","private":"true"},{"name":"book-0.txt","size":"101"}]}"#;
    #[test]
    fn all_five_providers_construct_search_and_parse_real_wire_shapes() {
        for (p, s, t, num) in [
            (Provider::OpenLibrary, OL, "The Open Book", 3),
            (Provider::InternetArchive, IA, "The Open Book", 2),
            (
                Provider::Arxiv,
                include_str!("../tests/fixtures/arxiv.xml"),
                "Example Article",
                1,
            ),
            (
                Provider::Doaj,
                include_str!("../tests/fixtures/doaj.json"),
                "First article",
                1,
            ),
            (
                Provider::Wikisource,
                include_str!("../tests/fixtures/wiki.json"),
                "Глава о море/Часть 1",
                1,
            ),
        ] {
            let c = Client::with_transport(Fake::with(&[s]));
            let hits = c.search(p, "Книга & test").unwrap();
            assert_eq!(hits.len(), num);
            assert_eq!(hits[0].title, t);
            assert_eq!(hits[0].source, p);
            assert_eq!(hits[0].page.as_ref().unwrap().scheme(), "https");
            if p == Provider::Arxiv {
                assert_eq!(hits[0].pdf.as_ref().unwrap().scheme(), "https");
            }
            let seen = c.http.seen.borrow();
            assert_eq!(seen.len(), 1);
            assert!(!seen[0].as_str().contains(" & "));
            assert!(host_family(&seen[0]).is_some());
        }
    }
    #[test]
    fn public_archive_download_prefers_utf8_and_keeps_real_chapters_without_gutenberg_boilerplate()
    {
        let text="Project header\r\n*** START OF THE PROJECT GUTENBERG EBOOK X ***\r\n\r\nCHAPTER I\r\n\r\nFirst paragraph.\r\n\r\nCHAPTER II\r\n\r\nSecond paragraph.\r\n\r\n*** END OF THE PROJECT GUTENBERG EBOOK X ***\r\nTail";
        let c = Client::with_transport(Fake::with(&[OL, META, text]));
        let hits = c.search(Provider::OpenLibrary, "test").unwrap();
        assert!(hits[0].may_download());
        assert!(!hits[1].may_download());
        assert!(!hits[2].may_download());
        let d = c.download(&hits[0]).unwrap();
        assert_eq!(d.id, "ext:ia:open-test");
        assert_eq!(d.chapters.len(), 2);
        assert_eq!(d.chapters[1].paragraphs, ["Second paragraph."]);
        assert_eq!(
            c.http.seen.borrow()[2].path(),
            "/download/open-test/book-0.txt"
        );
    }
    #[test]
    fn restricted_unknown_rights_or_mismatched_metadata_results_never_fetch_the_file() {
        for bad in [
            META.replace("public domain", "unknown"),
            META.replace("public domain", "not public domain"),
            META.replace("open-test", "other"),
            META.replace("\"rights\"", "\"access-restricted-item\":true,\"rights\""),
            META.replace("\"rights\"", "\"is_dark\":false,\"rights\"")
                .replace("{\"metadata\"", "{\"is_dark\":true,\"metadata\""),
        ] {
            let c = Client::with_transport(Fake::with(&[IA, &bad]));
            let hits = c.search(Provider::InternetArchive, "test").unwrap();
            assert!(!hits[1].may_download());
            assert!(c.download(&hits[0]).is_err());
            assert_eq!(c.http.seen.borrow().len(), 2);
        }
        let c = Client::with_transport(Fake::with(&[OL]));
        let h = c.search(Provider::OpenLibrary, "test").unwrap();
        assert!(c.download(&h[1]).is_err());
        assert_eq!(c.http.seen.borrow().len(), 1);
    }
    #[test]
    fn wiki_uses_returned_page_id_and_matches_existing_offline_book_id() {
        let body = r#"{"query":{"pages":[{"pageid":123,"extract":"Глава I\n\nМы начали читать книгу.\n\nГлава II\n\nмы дошли до конца."}]}}"#;
        let c = Client::with_transport(Fake::with(&[
            include_str!("../tests/fixtures/wiki.json"),
            body,
        ]));
        let h = c.search(Provider::Wikisource, "текст").unwrap();
        let d = c.download(&h[0]).unwrap();
        assert!(d.id.starts_with("ext:wiki:%D0%93"));
        assert!(d.id.contains("%2F"));
        assert_eq!(d.chapters.len(), 2);
        assert!(c.http.seen.borrow()[1]
            .query_pairs()
            .any(|(k, v)| k == "pageids" && v == "123"));
    }
    #[test]
    fn network_bounds_and_non_book_responses_are_rejected() {
        let c = Client::with_transport(Fake::with(&[]));
        assert!(c.search(Provider::Arxiv, "a").is_err());
        assert!(c.http.seen.borrow().is_empty());
        let c = Client::with_transport(Fake::with(&["bad json"]));
        assert!(c.search(Provider::Doaj, "ok").is_err());
        let c = Client::with_transport(Fake::with(&["{}"]));
        assert!(c.search(Provider::Doaj, "ok").is_err());
        let c = Client::with_transport(Fake::with(&["12345"]));
        assert!(c.bytes(&root("https://archive.org"), 4).is_err());
        for v in ["\0data", "<HTML>not a book", "<!DOCTYPE html>", "  "] {
            assert!(parse_book_text(v).is_err())
        }
    }
    #[test]
    fn provider_redirects_and_external_open_links_have_boundaries() {
        let u = root("https://archive.org/download/x/test.txt");
        assert!(allowed_redirect(
            &u,
            &root("https://ia801111.us.archive.org/book")
        ));
        for to in [
            "http://archive.org/path",
            "https://anything.example/",
            "https://archive.org.example/",
            "https://user@archive.org/",
            "https://archive.org:7200/",
        ] {
            assert!(!allowed_redirect(&u, &root(to)));
        }
        assert!(ol_key("//example.org").is_none());
        assert!(paper_url("https://example.org/pdf").is_none());
        assert!(public_domain(
            &serde_json::json!({"licenseurl":"https://creativecommons.org/publicdomain/zero/1.0/"})
        ));
        assert!(!public_domain(
            &serde_json::json!({"licenseurl":"https://creativecommons.org.invalid/publicdomain/mark/1.0/"})
        ));
    }
    #[test]
    fn no_partial_failed_download_returns_a_book() {
        let c = Client::with_transport(Fake::with(&[IA, META, "<html>Unavailable</html>"]));
        let hs = c.search(Provider::InternetArchive, "test").unwrap();
        assert!(c.download(&hs[0]).is_err());
        let c = Client::with_transport(Fake::with(&[
            include_str!("../tests/fixtures/wiki.json"),
            r#"{"query":{"pages":[{"title":"Missing"}]}}"#,
        ]));
        let hs = c.search(Provider::Wikisource, "title").unwrap();
        assert!(c.download(&hs[0]).is_err());
    }
    #[test]
    fn control_pause_cancel_and_progress_are_observable() {
        let c = Control::default();
        assert_eq!(c.progress(), (0, 0));
        c.set_paused(true);
        assert!(c.paused());
        c.cancel();
        assert!(c.wait().is_err());
        c.set_paused(false);
        assert!(c.wait().is_err());
    }
    #[test]
    fn plain_text_verse_and_unheaded_long_books_remain_readable() {
        let s = "Птичка поёт\nВетер зовёт\nСолнце встаёт";
        let b = parse_book_text(s).unwrap();
        assert_eq!(b[0].paragraphs, [s]);
        let text = std::iter::repeat_n("Paragraph", 121)
            .collect::<Vec<_>>()
            .join("\n\n");
        assert_eq!(parse_book_text(&text).unwrap().len(), 2);
    }
}
