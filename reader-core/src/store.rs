//! Keep imported books in an immutable catalog generation, separate from the tiny
//! reading position file. Turning pages must never rewrite all downloaded books.
use super::{Import, Library};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub struct Store {
    index: PathBuf,
    catalog: Option<String>,
    dirty: bool,
}
fn name_ok(s: &str) -> bool {
    s.strip_prefix("folio-books-")
        .and_then(|v| v.strip_suffix(".json"))
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit() || c == b'-'))
}
fn json<W: Write, T: Serialize>(writer: W, value: &T) -> Result<(), String> {
    serde_json::to_writer(writer, value).map_err(|e| e.to_string())
}
impl Store {
    pub fn new(path: PathBuf) -> Self {
        Self {
            index: path,
            catalog: None,
            dirty: true,
        }
    }
    pub fn dir(&self) -> Option<PathBuf> {
        self.index.parent().filter(|x| !x.as_os_str().is_empty()).map(|x| x.to_owned())
    }
    fn parent(&self) -> Result<&Path, String> {
        self.index
            .parent()
            .filter(|x| !x.as_os_str().is_empty())
            .ok_or_else(|| "Нет каталога данных".into())
    }
    pub fn read(&mut self) -> Result<Library, String> {
        let s = match fs::read_to_string(&self.index) {
            Ok(s) => s,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Library::default()),
            Err(e) => return Err(e.to_string()),
        };
        let doc: serde_json::Value = serde_json::from_str(&s).map_err(|e| e.to_string())?;
        if doc["storage"].as_u64() != Some(2) {
            return Library::decode(&s);
        }
        let state = doc.get("index").ok_or("Нет состояния чтения")?;
        let mut l = Library::decode(&serde_json::to_string(state).map_err(|e| e.to_string())?)?;
        if let Some(name) = doc.get("catalog").filter(|v| !v.is_null()) {
            let name = name
                .as_str()
                .filter(|s| name_ok(s))
                .ok_or("Неизвестный каталог книг")?;
            let f = fs::File::open(self.parent()?.join(name))
                .map_err(|e| format!("Не удалось прочитать каталог книг: {e}"))?;
            let mut reader = std::io::BufReader::new(f);
            let imports: BTreeMap<String, Import> = serde_json::from_reader(&mut reader)
                .map_err(|e| format!("Повреждён каталог книг: {e}"))?;
            if imports.iter().any(|(id, b)| {
                !(id.starts_with("ext:") || id.starts_with("user-"))
                    || b.title.is_empty()
                    || b.chapters.is_empty()
            }) {
                return Err("Неверная запись каталога".into());
            }
            l.imports = imports;
            self.catalog = Some(name.into());
        }
        self.dirty = false;
        Ok(l)
    }
    pub fn backup_for_manual_sync(&self, local: &Library) -> Result<(), String> {
        local.save(&self.parent()?.join("before-cloud.json"))
    }
    pub fn read_sync_backup(&self) -> Result<Library, String> {
        let s = fs::read_to_string(self.parent()?.join("before-cloud.json"))
            .map_err(|e| format!("Нет читаемой копии перед синхронизацией: {e}"))?;
        Library::decode(&s)
    }
    pub fn books_changed(&mut self) {
        self.dirty = true
    }
    pub fn write(&mut self, l: &Library) -> Result<(), String> {
        let dir = self.parent()?.to_owned();
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let old = self.catalog.clone();
        let pending = if self.dirty && l.imports.is_empty() {
            None
        } else if self.dirty {
            let stamp = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let mut id = 0u32;
            let (name, mut f) = loop {
                let name = format!("folio-books-{stamp}-{id}.json");
                match fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(dir.join(&name))
                {
                    Ok(file) => break (name, file),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        id = id.checked_add(1).ok_or("Нет свободного номера каталога")?
                    }
                    Err(e) => return Err(e.to_string()),
                }
            };
            let res = (|| {
                let mut b = io::BufWriter::new(&mut f);
                json(&mut b, &l.imports)?;
                b.flush().map_err(|e| e.to_string())?;
                drop(b);
                f.sync_all().map_err(|e| e.to_string())?;
                fs::File::open(&dir)
                    .and_then(|x| x.sync_all())
                    .map_err(|e| e.to_string())
            })();
            if let Err(e) = res {
                let _ = fs::remove_file(dir.join(name));
                return Err(e);
            }
            Some(name)
        } else {
            old.clone()
        };
        let meta = serde_json::json!({"version":1,"library":{"progress":l.progress,"marks":l.marks,"favorites":l.favorites,"settings":l.settings,"imports":{},"finished":l.finished,"sequence":l.sequence,"legacy_v2":l.legacy_v2}});
        let temp = self.index.with_extension("tmp");
        let commit = (|| {
            let mut f = fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&temp)
                .map_err(|e| e.to_string())?;
            {
                let mut out = io::BufWriter::new(&mut f);
                json(
                    &mut out,
                    &serde_json::json!({"storage":2,"catalog":pending,"index":meta}),
                )?;
                out.flush().map_err(|e| e.to_string())?;
            }
            f.sync_all().map_err(|e| e.to_string())?;
            drop(f);
            fs::rename(&temp, &self.index).map_err(|e| e.to_string())
        })();
        if let Err(e) = commit {
            if pending != old {
                if let Some(n) = pending {
                    let _ = fs::remove_file(dir.join(n));
                }
            }
            return Err(e);
        }
        // The new index already names pending; never delete it after rename, even if directory fsync fails.
        self.catalog = pending;
        self.dirty = false;
        fs::File::open(&dir)
            .and_then(|x| x.sync_all())
            .map_err(|e| e.to_string())?;
        if self.catalog != old {
            if let Some(n) = old {
                let _ = fs::remove_file(dir.join(n));
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reading_state_never_rewrites_books_and_missing_catalog_is_not_success() {
        let base = std::env::temp_dir().join(format!("folio-storage-split-{}", std::process::id()));
        let idx = base.join("s.json");
        let mut s = Store::new(idx.clone());
        let mut l = s.read().unwrap();
        l.import_txt("Большая", &"длинная строка".repeat(9000))
            .unwrap();
        s.write(&l).unwrap();
        let cat = s.catalog.clone().unwrap();
        let c = base.join(&cat);
        let orig = fs::metadata(&c).unwrap().modified().unwrap();
        l.settings.font = 30;
        s.write(&l).unwrap();
        assert_eq!(s.catalog.as_ref(), Some(&cat));
        assert_eq!(fs::metadata(&c).unwrap().modified().unwrap(), orig);
        assert!(fs::metadata(&idx).unwrap().len() < 2048);
        let mut reopened = Store::new(idx.clone());
        let r = reopened.read().unwrap();
        assert_eq!(r.settings.font, 30);
        assert_eq!(r.imports.len(), 1);
        fs::remove_file(&c).unwrap();
        assert!(Store::new(idx.clone()).read().is_err());
        fs::remove_file(idx).unwrap();
        fs::remove_dir(base).unwrap();
    }
    #[test]
    fn immutable_generation_replaced_and_v1_migrated_without_losing_text() {
        let base =
            std::env::temp_dir().join(format!("folio-storage-migrate-{}", std::process::id()));
        let idx = base.join("s.json");
        let mut l = Library::default();
        l.import_txt("Книга", "текст").unwrap();
        l.save(&idx).unwrap();
        let mut s = Store::new(idx.clone());
        let mut lib = s.read().unwrap();
        s.write(&lib).unwrap();
        let orig = s.catalog.clone().unwrap();
        lib.import_txt("Другая", "ещё").unwrap();
        s.books_changed();
        s.write(&lib).unwrap();
        assert!(!base.join(orig).exists());
        let rec = Store::new(idx.clone()).read().unwrap();
        assert_eq!(rec.imports.len(), 2);
        fs::remove_file(base.join(s.catalog.unwrap())).unwrap();
        fs::remove_file(idx).unwrap();
        fs::remove_dir(base).unwrap();
    }
}
