# The Folio / «Свеча» classics series

These are original study jackets for the fifteen bundled books, not scans of
historical editions. Each book has its own hand-authored geometric engraving
(parasol over water, falling key, split portrait, compass rose, etc.) and
the real catalog title, author and year. The cover images and designs do not
depend on an image service or the network. Typography is rasterized using
the SIL Open Font License Noto family; font files are not redistributed here.

Shipping artwork: 320 × 480 grayscale JPEG, 2:3 aspect ratio, suitable for
both shelf cards and thumbnails. Only final images are embedded in the app.
Imported books without their own cover can use a separate neutral line-art
jacket. Repeated static covers are cached per UI thread under known resource
IDs (not per untrusted book ID).

To regenerate: use Python 3 + Pillow (shipped set generated with Pillow 13.0.0),
and the static NotoSerifDisplay-Bold, NotoSans-Medium and NotoSansMono-Regular
TTFs. Set FOLIO_FONT_DIR to their directory (default /usr/share/fonts/noto).
Run `python3 tools/make_covers.py`. Inputs are the catalog metadata in
`app/src/books.rs` and per-title vector geometry in the generator. No
packaging or signing step is involved. Run `python3 tests/test_covers.py`
with Pillow to validate the existing output (font files are not needed for
those checks). JPEG bytes may differ across versions of fonts or encoders.
