//! Only an explicit user gesture launches an external app. No receiver is
//! preselected for text sharing; the OS chooser allows cancellation.
use url::Url;

type Outcome = Result<(), String>;
type Complete = Box<dyn FnOnce(Outcome) + Send + 'static>;

#[derive(Debug)]
enum Request {
    View { url: String, prefer_pdf: bool },
    Share(String),
    Install(String),
    Extras { goal: bool, quote: bool, title: String, meta: String },
}

fn selected_link(input: &str) -> Result<Request, String> {
    if input.len() > 8192
        || input != input.trim()
        || input.chars().any(|c| c.is_control() || c == '\\')
    {
        return Err("Некорректная ссылка".into());
    }
    let u = Url::parse(input).map_err(|_| "Некорректная ссылка")?;
    let host = u.host_str().unwrap_or("");
    if u.scheme() != "https"
        || !u.username().is_empty()
        || u.password().is_some()
        || u.port_or_known_default() != Some(443)
        || !matches!(
            host,
            "openlibrary.org"
                | "www.openlibrary.org"
                | "archive.org"
                | "www.archive.org"
                | "arxiv.org"
                | "www.arxiv.org"
                | "export.arxiv.org"
                | "doaj.org"
                | "www.doaj.org"
                | "ru.wikisource.org"
        )
    {
        return Err("Открываются только HTTPS-ссылки поддерживаемых библиотек".into());
    }
    let pdf = u.path().to_ascii_lowercase().ends_with(".pdf")
        || (matches!(host, "arxiv.org" | "www.arxiv.org" | "export.arxiv.org")
            && u.path().starts_with("/pdf/"));
    Ok(Request::View {
        url: u.into(),
        prefer_pdf: pdf,
    })
}

fn selected_text(text: &str) -> Result<Request, String> {
    if text.trim().is_empty() {
        return Err("Нет текста для отправки".into());
    }
    // Avoid exceeding Binder's transaction limit; share files through a file
    // grant rather than forcing long documents into an Intent.
    if text.len() > 32 * 1024 || text.contains('\0') {
        return Err("Фрагмент слишком большой или содержит нулевой символ".into());
    }
    Ok(Request::Share(text.to_owned()))
}
pub(crate) fn open_url(url: &str, completion: impl FnOnce(Outcome) + Send + 'static) -> Outcome {
    dispatch(selected_link(url)?, Box::new(completion))
}
pub(crate) fn share_text(text: &str, completion: impl FnOnce(Outcome) + Send + 'static) -> Outcome {
    dispatch(selected_text(text)?, Box::new(completion))
}
/// Установка скачанного обновления через Java-мост PackageInstaller
/// (com.maxim.svecha.rust.Updater); пакет и версию проверяет Android-сторона.
/// Напоминания и виджет через Java-мост FolioExtras.
pub(crate) fn apply_extras(goal: bool, quote: bool, title: &str, meta: &str,
                           completion: impl FnOnce(Outcome) + Send + 'static) -> Outcome {
    dispatch(Request::Extras {
        goal, quote,
        title: title.chars().take(120).collect(),
        meta: meta.chars().take(120).collect(),
    }, Box::new(completion))
}
pub(crate) fn install_update(path: &str, completion: impl FnOnce(Outcome) + Send + 'static) -> Outcome {
    if path.is_empty() || path.contains('\0') {
        return Err("Некорректный путь обновления".into());
    }
    dispatch(Request::Install(path.to_owned()), Box::new(completion))
}

#[cfg(target_os = "android")]
thread_local! {static ACTIVE:std::cell::RefCell<Option<slint::android::AndroidApp>>=const{std::cell::RefCell::new(None)};}
#[cfg(target_os = "android")]
pub(crate) fn set_android(app: slint::android::AndroidApp) {
    // NativeActivity owns this dedicated native event thread. Do not retain
    // an Activity in a process-wide singleton across destruction/recreation.
    ACTIVE.with(|a| *a.borrow_mut() = Some(app));
}
#[cfg(target_os = "android")]
fn dispatch(req: Request, done: Complete) -> Outcome {
    let app = ACTIVE
        .with(|a| a.borrow().clone())
        .ok_or("Android Activity ещё не готова")?;
    let live = app.clone();
    app.run_on_java_main_thread(Box::new(move || {
        // SAFETY: live keeps the VM's *borrowed* global Activity reference
        // valid for this exact invocation on the Java main looper.
        let result = unsafe { framework::launch(live.vm_as_ptr(), live.activity_as_ptr(), &req) };
        done(result)
    }));
    Ok(())
}

#[cfg(not(target_os = "android"))]
fn dispatch(req: Request, done: Complete) -> Outcome {
    match req {
        Request::View { url, prefer_pdf } => {
            let _ = prefer_pdf; // Linux xdg-open selects a handler by URL.
                                // Never run the URL in a shell and never block the UI on the opener.
            std::thread::Builder::new()
                .name("folio-open-link".into())
                .spawn(move || {
                    let result = std::process::Command::new("xdg-open")
                        .arg(url)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status()
                        .map_err(|_| "Системный браузер недоступен".to_owned())
                        .and_then(|s| {
                            if s.success() {
                                Ok(())
                            } else {
                                Err("Не удалось открыть ссылку".into())
                            }
                        });
                    done(result)
                })
                .map_err(|_| "Не удалось запустить системный браузер")?;
            Ok(())
        }
        Request::Share(text) => {
            drop(text);
            Err("Системное меню отправки доступно в Android-версии".into())
        }
        Request::Install(_) => Err("Установка обновления доступна в Android-версии".into()),
        Request::Extras { .. } => Ok(()), // виджет/напоминания — только Android
    }
}

// Type-check the actual JNI construction/exception handling on hosts too,
// without launching Java, opening a URL, or pretending a host is a handset.
#[cfg(any(target_os = "android", test))]
mod framework {
    use super::{Outcome, Request};
    use jni::{
        errors::Error,
        objects::{JClass, JObject, JValue},
        JNIEnv, JavaVM,
    };
    use std::ffi::c_void;
    type JR<T> = jni::errors::Result<T>;
    #[derive(Debug, PartialEq, Eq)]
    enum Dispatch {
        Started,
        Missing,
        Gone,
        Refused,
    }

    fn send<'a>(env: &mut JNIEnv<'a>, activity: &JObject, intent: &JObject) -> JR<Dispatch> {
        match env.call_method(
            activity,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(intent)],
        ) {
            Ok(_) => Ok(Dispatch::Started),
            Err(Error::JavaException) => {
                let thrown = env.exception_occurred()?;
                env.exception_clear()?;
                if env.is_instance_of(&thrown, "android/content/ActivityNotFoundException")? {
                    Ok(Dispatch::Missing)
                } else {
                    Ok(Dispatch::Refused)
                }
            }
            Err(e) => Err(e),
        }
    }

    fn start<'a>(env: &mut JNIEnv<'a>, activity: &JObject, req: &Request) -> JR<Dispatch> {
        if env.call_method(activity, "isFinishing", "()Z", &[])?.z()?
            || env.call_method(activity, "isDestroyed", "()Z", &[])?.z()?
        {
            return Ok(Dispatch::Gone);
        }
        match req {
            Request::View { url, prefer_pdf } => {
                let u = env.new_string(url)?;
                let uri = env
                    .call_static_method(
                        "android/net/Uri",
                        "parse",
                        "(Ljava/lang/String;)Landroid/net/Uri;",
                        &[JValue::Object(&u)],
                    )?
                    .l()?;
                let act = env.new_string("android.intent.action.VIEW")?;
                let intent = env.new_object(
                    "android/content/Intent",
                    "(Ljava/lang/String;Landroid/net/Uri;)V",
                    &[JValue::Object(&act), JValue::Object(&uri)],
                )?;
                if *prefer_pdf {
                    let mime = env.new_string("application/pdf")?;
                    env.call_method(
                        &intent,
                        "setDataAndType",
                        "(Landroid/net/Uri;Ljava/lang/String;)Landroid/content/Intent;",
                        &[JValue::Object(&uri), JValue::Object(&mime)],
                    )?;
                    let tried = send(env, activity, &intent)?;
                    if tried != Dispatch::Missing {
                        return Ok(tried);
                    }
                    // Some browsers support VIEW/https without an explicit
                    // MIME filter, even if no native PDF viewer is installed.
                    env.call_method(
                        &intent,
                        "setData",
                        "(Landroid/net/Uri;)Landroid/content/Intent;",
                        &[JValue::Object(&uri)],
                    )?;
                }
                send(env, activity, &intent)
            }
            Request::Share(text) => {
                let act = env.new_string("android.intent.action.SEND")?;
                let intent = env.new_object(
                    "android/content/Intent",
                    "(Ljava/lang/String;)V",
                    &[JValue::Object(&act)],
                )?;
                let mime = env.new_string("text/plain")?;
                env.call_method(
                    &intent,
                    "setType",
                    "(Ljava/lang/String;)Landroid/content/Intent;",
                    &[JValue::Object(&mime)],
                )?;
                let key = env.new_string("android.intent.extra.TEXT")?;
                let value = env.new_string(text)?;
                env.call_method(
                    &intent,
                    "putExtra",
                    "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
                    &[JValue::Object(&key), JValue::Object(&value)],
                )?;
                let title = env.new_string("Поделиться из Folio")?;
                let chooser=env.call_static_method("android/content/Intent","createChooser","(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;",&[JValue::Object(&intent),JValue::Object(&title)])?.l()?;
                send(env, activity, &chooser)
            }
            Request::Install(path) => {
                let loader = env
                    .call_method(activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
                    .l()?;
                let name = env.new_string("com.maxim.svecha.rust.Updater")?;
                let class = env
                    .call_static_method(
                        "java/lang/Class",
                        "forName",
                        "(Ljava/lang/String;ZLjava/lang/ClassLoader;)Ljava/lang/Class;",
                        &[
                            JValue::Object(&name),
                            JValue::Bool(0),
                            JValue::Object(&loader),
                        ],
                    )?
                    .l()?;
                let class = JClass::from(class);
                let jpath = env.new_string(path)?;
                env.call_static_method(
                    &class,
                    "install",
                    "(Landroid/app/Activity;Ljava/lang/String;)V",
                    &[JValue::Object(activity), JValue::Object(&jpath)],
                )?;
                Ok(Dispatch::Started)
            }
            Request::Extras { goal, quote, title, meta } => {
                let loader = env
                    .call_method(activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
                    .l()?;
                let name = env.new_string("com.maxim.svecha.rust.FolioExtras")?;
                let class = env
                    .call_static_method(
                        "java/lang/Class",
                        "forName",
                        "(Ljava/lang/String;ZLjava/lang/ClassLoader;)Ljava/lang/Class;",
                        &[
                            JValue::Object(&name),
                            JValue::Bool(0),
                            JValue::Object(&loader),
                        ],
                    )?
                    .l()?;
                let class = JClass::from(class);
                let jtitle = env.new_string(title)?;
                let jmeta = env.new_string(meta)?;
                env.call_static_method(
                    &class,
                    "apply",
                    "(Landroid/app/Activity;ZZLjava/lang/String;Ljava/lang/String;)V",
                    &[
                        JValue::Object(activity),
                        JValue::Bool(u8::from(*goal)),
                        JValue::Bool(u8::from(*quote)),
                        JValue::Object(&jtitle),
                        JValue::Object(&jmeta),
                    ],
                )?;
                Ok(Dispatch::Started)
            }
        }
    }

    /// # Safety
    /// Pointers must come from the same currently live AndroidApp and be
    /// used only while that App is held. Neither borrowed pointer is adopted.
    pub(super) unsafe fn launch(vm: *mut c_void, activity: *mut c_void, req: &Request) -> Outcome {
        if vm.is_null() || activity.is_null() {
            return Err("Android Activity недоступна".into());
        }
        // SAFETY: enforced by the caller. JavaVM does not own/destroy ART.
        let vm = unsafe { JavaVM::from_raw(vm.cast()) }.map_err(|_| "Android VM недоступна")?;
        let mut env = vm
            .attach_current_thread()
            .map_err(|_| "Нет соединения с Android")?;
        let result = env.with_local_frame(20, |e| -> JR<Dispatch> {
            let raw = e.get_native_interface();
            // The *original* reference belongs to AndroidApp. Make a new local
            // reference through JNI instead of wrapping/owning the global one.
            let new_ref =
                unsafe { (**raw).NewLocalRef }.ok_or(Error::NullPtr("JNI NewLocalRef"))?;
            let local = unsafe { new_ref(raw, activity.cast()) };
            if local.is_null() {
                return Err(Error::NullPtr("Activity local reference"));
            }
            let current = unsafe { JObject::from_raw(local) };
            start(e, &current, req)
        });
        if env.exception_check().unwrap_or(true) {
            let _ = env.exception_clear();
            return Err("Системное действие недоступно".into());
        }
        match result {
            Ok(Dispatch::Started) => Ok(()),
            Ok(Dispatch::Gone) => Err("Окно приложения уже закрыто".into()),
            Ok(Dispatch::Missing) => Err("Нет приложения для этого действия".into()),
            Ok(Dispatch::Refused) | Err(_) => {
                Err("Android не разрешил или не смог открыть системное окно".into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn allowlist_handles_real_https_catalogue_and_pdf_paths() {
        for u in [
            "https://openlibrary.org/works/OL1W",
            "https://archive.org/details/test",
            "https://doaj.org/article/12",
            "https://ru.wikisource.org/?curid=12",
            "https://arxiv.org/abs/1234.5",
        ] {
            assert!(matches!(
                selected_link(u),
                Ok(Request::View {
                    prefer_pdf: false,
                    ..
                })
            ));
        }
        assert!(matches!(
            selected_link("https://arxiv.org/pdf/2512.10001"),
            Ok(Request::View {
                prefer_pdf: true,
                ..
            })
        ));
        assert!(matches!(
            selected_link("https://archive.org/example.PDF"),
            Ok(Request::View {
                prefer_pdf: true,
                ..
            })
        ));
    }
    #[test]
    fn non_public_or_non_library_destinations_never_reach_a_launcher() {
        for u in [
            "http://archive.org/path",
            "https://archive.org.evil.test",
            "https://fake@arxiv.org/pdf/x",
            "https://user:p@archive.org/",
            "https://doaj.org:81/",
            "file:///sdcard/book",
            "content://a/b",
            "intent://x",
            "javascript:alert(1)",
            "https://127.0.0.1/",
            "https://archive.org/\nabc",
            " https://doaj.org/",
            "https://doaj.org\\@evil.test/",
            "https://example.org/",
        ] {
            assert!(selected_link(u).is_err(), "{u}")
        }
    }
    #[test]
    fn bounded_text_is_preserved_and_android_liveness_errors_are_clean() {
        let text = "«До берега»\nАвтор: М. Тест";
        assert!(matches!(selected_text(text),Ok(Request::Share(s)) if s==text));
        for s in ["", "  ", "a\0b"] {
            assert!(selected_text(s).is_err())
        }
        assert!(selected_text(&"ё".repeat(20_000)).is_err());
        let r = selected_text("Пример").unwrap();
        assert!(
            unsafe { framework::launch(std::ptr::null_mut(), std::ptr::null_mut(), &r) }.is_err()
        );
    }
}
