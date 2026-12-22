mod books;

use books::{Book, BOOKS};
use slint::{Image, ModelRc, SharedPixelBuffer, VecModel};
use std::rc::Rc;

slint::include_modules!();

fn cover_image(id: &str) -> Image {
    let bytes: &[u8] = match id {
        "dama" => include_bytes!("../../assets/covers/dama.jpg"),
        "pikovaya" => include_bytes!("../../assets/covers/pikovaya.jpg"),
        "mumu" => include_bytes!("../../assets/covers/mumu.jpg"),
        "nos" => include_bytes!("../../assets/covers/nos.jpg"),
        "belie" => include_bytes!("../../assets/covers/belie.jpg"),
        "kashtanka" => include_bytes!("../../assets/covers/kashtanka.jpg"),
        "kavkaz" => include_bytes!("../../assets/covers/kavkaz.jpg"),
        "alice" => include_bytes!("../../assets/covers/alice.jpg"),
        "pride" => include_bytes!("../../assets/covers/pride.jpg"),
        "frankenstein" => include_bytes!("../../assets/covers/frankenstein.jpg"),
        "dracula" => include_bytes!("../../assets/covers/dracula.jpg"),
        "sherlock" => include_bytes!("../../assets/covers/sherlock.jpg"),
        "dorian" => include_bytes!("../../assets/covers/dorian.jpg"),
        "treasure" => include_bytes!("../../assets/covers/treasure.jpg"),
        "gatsby" => include_bytes!("../../assets/covers/gatsby.jpg"),
        _ => &[],
    };
    match image::load_from_memory(bytes) {
        Ok(img) => {
            let rgb = img.to_rgb8();
            let buffer = SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
            );
            Image::from_rgb8(buffer)
        }
        Err(_) => Image::default(),
    }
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

fn first_chapter_text(book: &Book) -> String {
    let value: serde_json::Value =
        serde_json::from_str(book_json(book.id)).unwrap_or(serde_json::Value::Null);
    let mut out = String::new();
    if let Some(chapter) = value["chapters"].get(0) {
        if let Some(title) = chapter["title"].as_str() {
            out.push_str(title);
            out.push_str("\n\n");
        }
        if let Some(paragraphs) = chapter["paragraphs"].as_array() {
            for p in paragraphs {
                if let Some(text) = p.as_str() {
                    out.push_str(text);
                    out.push_str("\n\n");
                }
            }
        }
    }
    if out.is_empty() {
        out = "Текст главы не найден.".into();
    }
    out
}

fn item(book: &Book, progress: f32) -> BookItem {
    BookItem {
        title: book.title.into(),
        author: book.author.into(),
        meta: format!(
            "{} · {} · {} глав",
            book.author, book.year, book.chapters
        )
        .into(),
        cover: cover_image(book.id),
        progress,
    }
}

fn model(items: Vec<BookItem>) -> ModelRc<BookItem> {
    ModelRc::new(Rc::new(VecModel::from(items)))
}

pub fn run() {
    let ui = AppWindow::new().expect("create window");

    let continue_idx = [13usize, 3, 7]; // dracula, nos, alice (demo progress)
    let day_idx = [14usize, 12, 2]; // gatsby, sherlock, mumu
    ui.set_continue_books(model(
        continue_idx
            .iter()
            .enumerate()
            .map(|(i, &idx)| item(&BOOKS[idx], [0.62, 0.30, 0.85][i]))
            .collect(),
    ));
    ui.set_day_books(model(day_idx.iter().map(|&idx| item(&BOOKS[idx], 0.0)).collect()));
    ui.set_catalog_books(model(BOOKS.iter().map(|b| item(b, 0.0)).collect()));

    let ui_weak = ui.as_weak();
    ui.on_open_book(move |section, index| {
        let idx = match section {
            0 => continue_idx.get(index as usize).copied(),
            1 => day_idx.get(index as usize).copied(),
            _ => Some(index as usize),
        };
        if let (Some(idx), Some(ui)) = (idx, ui_weak.upgrade()) {
            if let Some(book) = BOOKS.get(idx) {
                ui.set_reader_title(book.title.into());
                ui.set_reader_text(first_chapter_text(book).into());
                ui.set_reading(true);
            }
        }
    });
    let ui_weak = ui.as_weak();
    ui.on_close_reader(move || {
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_reading(false);
        }
    });

    ui.run().expect("run ui");
}


#[cfg(target_os = "android")]
mod android_log {
    use std::ffi::CString;
    extern "C" {
        fn __android_log_write(prio: i32, tag: *const u8, text: *const u8) -> i32;
    }
    pub fn write(msg: &str) {
        if let (Ok(tag), Ok(text)) = (CString::new("SvechaRust"), CString::new(msg)) {
            unsafe { __android_log_write(6, tag.as_ptr() as *const u8, text.as_ptr() as *const u8) };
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
    install_panic_hook(app.internal_data_path());
    android_log::write("android_main start");
    if let Err(e) = slint::android::init(app) {
        android_log::write(&format!("slint init error: {:?}", e));
        return;
    }
    android_log::write("slint init ok, run ui");
    run();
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
