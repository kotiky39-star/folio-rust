//! Original, bundled jackets: the reader does not depend on network cover URLs.
//! Cache by a *closed* resource ID; downloaded books cannot grow this cache.

use slint::{Image, SharedPixelBuffer};
use std::cell::RefCell;
use std::collections::HashMap;

macro_rules! jacket_assets {
    ($($id:literal),+ $(,)?) => {
        const JACKETS: &[(&str, &[u8])] = &[
            $(($id, include_bytes!(concat!("../../assets/covers/", $id, ".jpg")))),+
        ];
    };
}

jacket_assets!(
    "dama",
    "pikovaya",
    "mumu",
    "nos",
    "belie",
    "kashtanka",
    "kavkaz",
    "alice",
    "pride",
    "frankenstein",
    "dracula",
    "sherlock",
    "dorian",
    "treasure",
    "gatsby"
);

thread_local! {
    static CACHE: RefCell<HashMap<&'static str, Image>> = RefCell::new(HashMap::new());
}

fn local_resource(id: &str) -> Option<(&'static str, &'static [u8])> {
    JACKETS.iter().copied().find(|&(key, _)| key == id)
}

// Generic line-art jacket only for unbundled books without source-provided art.
// Contains no borrowed jacket art, remote URL, or user content.
fn open_book_image() -> Image {
    const W: u32 = 96;
    const H: u32 = 144;
    let mut buffer = SharedPixelBuffer::<slint::Rgb8Pixel>::new(W, H);
    for (offset, p) in buffer.make_mut_slice().iter_mut().enumerate() {
        let x = (offset as u32 % W) as i32;
        let y = (offset as u32 / W) as i32;
        let center = 48;
        let d = (x - center).abs();
        let top = 43 - d / 4;
        let bottom = 94 - d / 4;
        let cover = d <= 30
            && (y == top
                || y == top + 1
                || y == bottom
                || y == bottom - 1
                || ((d == 30 || d == 29 || d <= 1) && y >= top && y <= bottom));
        let page_line =
            (5..=24).contains(&d) && y > top + 9 && y < bottom - 8 && (y - top) % 8 == 3;
        let rule = (10..=85).contains(&x) && (y == 18 || y == 125);
        let shade = if cover || rule {
            230
        } else if page_line {
            150
        } else {
            31
        };
        *p = slint::Rgb8Pixel {
            r: shade,
            g: shade,
            b: shade,
        };
    }
    Image::from_rgb8(buffer)
}

pub(crate) fn cover_image(id: &str) -> Image {
    let source = local_resource(id);
    let key = source.map_or("", |(id, _)| id);
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache
            .entry(key)
            .or_insert_with(|| {
                source
                    .and_then(|(_, bytes)| image::load_from_memory(bytes).ok())
                    .map(|decoded| {
                        let rgb = decoded.into_rgb8();
                        let b = SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(
                            rgb.as_raw(),
                            rgb.width(),
                            rgb.height(),
                        );
                        Image::from_rgb8(b)
                    })
                    .unwrap_or_else(open_book_image)
            })
            .clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_catalog_record_has_an_independently_decodable_edition_jacket() {
        assert_eq!(JACKETS.len(), crate::books::BOOKS.len());
        for book in crate::books::BOOKS {
            let (id, jpeg) = local_resource(book.id).expect("catalog book without jacket");
            assert_eq!(id, book.id);
            let image = image::load_from_memory(jpeg).unwrap();
            assert_eq!((image.width(), image.height()), (320, 480));
        }
    }

    #[test]
    fn arbitrary_external_ids_are_not_resource_keys() {
        assert!(local_resource("ext:ia:example").is_none());
        assert!(local_resource("").is_none());
    }
}
