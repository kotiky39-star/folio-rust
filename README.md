# «Свеча» на Rust — полный реврайт

Отдельный проект, рабочая «Свеча» (`~/workspace/svecha-reader`, Java WebView + JS)
не трогается. Пакет прототипа `com.maxim.svecha.rust`, чтобы ставился рядом
с рабочей версией и не конфликтовал с ней.

## Стек

- Rust stable (rustup в `~/workspace/rust-toolchain`), таргеты
  `aarch64-linux-android` и `armv7-linux-androideabi`.
- UI: Slint 1.9, бэкенд `android-activity` (NativeActivity, без Java-кода).
- Android NDK r27c в `~/workspace/android-toolchain/ndk`.
- APK собирается вручную `build-apk.sh`: cargo build → aapt2 link →
  zipalign → apksigner, ключ `signing/svecha-rust.keystore`.
- minSdk 26, targetSdk 34, arm64-v8a (Redmi Note 10S).

## Что уже работает (прототип 0.1)

- Главный экран по макету: компактная шапка «Свеча», приветствие,
  «Продолжить» сеткой 3 колонки с полоской прогресса, «Книга дня» сеткой.
- Каталог списком: все 15 книг, настоящие обложки, автор/год/главы.
- Читалка: тап по книге открывает первую главу полным текстом с прокруткой.
- Нижняя навигация Полка/Каталог/Закладки/Настройки, настройки группами
  (пока плашки), закладки — заглушка.
- Тексты 15 книг (`assets/books/*.json`) и обложки (`assets/covers/*.jpg`)
  вшиты в бинарь через `include_str!`/`include_bytes!`, метаданные в
  `app/src/books.rs` сгенерированы из рабочей версии.

## План переноса партиями

1. **Читалка**: все главы, оглавление bottom sheet, прогресс и продолжение,
   настройки шрифта/темы, листание кнопками громкости, постраничный режим.
2. **Каталог и поиск**: фильтры-чипы, сортировки, полнотекстовый поиск,
   карточка книги.
3. **Локальное состояние**: прогресс, закладки, избранное, цитаты, статистика
   в файле/БД приложения (serde JSON), миграция формата совместимо с облаком.
4. **Облако Supabase**: тот же проект
   `https://juqwksdlxzhhyydudkek.supabase.co`, таблица `svecha_state`,
   тот же аккаунт, что в «Туши» и рабочей «Свече» (email+пароль,
   `/auth/v1/token`, upsert в `/rest/v1/svecha_state`). HTTP-клиент: ureq
   или reqwest с rustls.
5. **Библиотеки**: Internet Archive, Open Library, arXiv, DOAJ, Викитека —
   поиск и скачивание книг, как в рабочей версии.
6. **Перевод глав RU** и словарь по выделению.
7. **Обновления**: канал через Google Drive, как сейчас, после выхода
   на паритет — смена пакета на `com.maxim.svecha` и подписи рабочей версии.

## Сборка

```bash
./build-apk.sh   # нужен NDK и rustup из workspace, см. выше
```

Хост-проверка: `cargo check` (Slint соберётся и под десктоп).

## 0.1.1 crash fix
- Native lib was zip-compressed with extractNativeLibs unset (targetSdk 34 defaults to false): loader could not mmap libsvecha.so, instant crash. Fixed: extractNativeLibs=true, lib stored uncompressed, zipalign -p, stripped.
- Panic hook writes to logcat tag SvechaRust and crash.log in internal data dir; slint init error logged instead of expect.
- Slint features trimmed to femtovg+software renderers (no skia/wgpu).

## 0.1.2 crash fix (versionCode 3)
- Точная причина краша (найдена в «Штабе», тот же стек): Skia внутри
  Slint 1.19 собрана более новым libc++, чем NDK r27; в libsvecha.so был
  ровно один неопределённый C++-символ
  `_ZNSt6__ndk113__hash_memoryEPKvm` (std::__ndk1::__hash_memory) —
  dlopen падал с UnsatisfiedLinkError до android_main.
- Фикс: shim этого символа в app/src/lib.rs (FNV-1a + splitmix64,
  cfg android). После пересборки символ определён (T), других
  неопределённых C++-символов нет (llvm-nm).
- Упаковка без сжатия и extractNativeLibs=true сохранены, targetSdk 33,
  добавлена тема Material.NoActionBar.
