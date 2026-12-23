//! ButterPDF — Android entry point.
//!
//! One crate, every platform: the app core lives in `butterpdf::app`;
//! here we only do what Android requires. The APK uses the framework's
//! `android.app.NativeActivity` (no Java code in the APK at all — see
//! docs/ANDROID.md), so the entry contract is:
//!
//! * the crate is built as a `cdylib` named `libbutterpdf.so`
//!   (meta-data `android.app.lib_name` = `butterpdf` in the manifest);
//! * the framework dlsym's `ANativeActivity_onCreate` (provided by the
//!   `android-activity` crate), which spawns the main-loop thread that
//!   calls our `#[unsafe(no_mangle)] fn android_main(app: AndroidApp)`.
//!
//! Android specifics handled here:
//! * logging → logcat (`android_logger`);
//! * the ACTION_VIEW / ACTION_SEND intent that launched us: Android only
//!   lets a native app read content:// URIs through a Java
//!   `ContentResolver`, so we use a handful of JNI calls to stream the PDF
//!   into persistent app-private storage;
//! * the MuPDF engine is compiled into `libbutterpdf.so` itself — nothing is
//!   dlopened, no extractNativeLibs gymnastics, no root, no admin.
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use jni::objects::{JObject, JString};
use jni::sys::jobject;
use jni::{jni_sig, jni_str};

use crate::app;

/// Package id from the manifest; used for the Settings deep-link URI.
const PACKAGE: &str = "io.github.disortion.butterpdf";

/// Active activities, newest last, so UI code can make JNI calls on demand.
/// NativeActivity creates another instance for each external PDF open.
static APP: OnceLock<Mutex<Vec<android_activity::AndroidApp>>> = OnceLock::new();

/// Called by the `android-activity` crate on the app's main-loop thread
/// each time an Activity instance is created.
#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_tag("ButterPDF")
            .with_max_level(log::LevelFilter::Info),
    );
    log::info!("android_main: ButterPDF {} starting", crate::VERSION);

    // The release profile uses panic = "abort": the default hook prints
    // to stderr, which never reaches logcat, so a Rust panic looks like a
    // silent SIGABRT ("app keeps crashing" with nothing in the log). Route
    // panics through the logger so the message + location land in logcat
    // under the ButterPDF tag (and in the CI smoke dump) before the abort.
    std::panic::set_hook(Box::new(|info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("unknown panic");
        match info.location() {
            Some(loc) => log::error!("PANIC {}:{}: {msg}", loc.file(), loc.line()),
            None => log::error!("PANIC: {msg}"),
        }
    }));

    let activity_ptr = app.activity_as_ptr();
    APP.get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap()
        .push(app.clone());

    // Persist settings (recents, theme) in the app's private storage:
    // NativeActivity sets no HOME, so the desktop per-user lookup has no
    // path to offer here.
    app::set_android_data_dir(imported_files_dir(&app));

    // Fold the launch intent's PDF (if any) into persistent app storage,
    // where the rest of the app treats it like a normal file.
    let (start_file, import_error) = match cache_intent_pdf(&app) {
        Ok(path) => (path, None),
        Err(error) => {
            log::error!("Could not import PDF from Android intent: {error}");
            (
                None,
                Some(format!("Could not open PDF from file app: {error}")),
            )
        }
    };

    let start_files = start_file.into_iter().collect::<Vec<PathBuf>>();

    // The Liquid Glass interface: when the user chose it in Settings, or
    // asked for it on the launch intent (`am start --es ui glass` — also how
    // the CI smoke test reaches it). It renders through wgpu on Vulkan; if
    // it cannot start, fall through to the classic interface below. This
    // runs before `app` moves into eframe's options.
    #[cfg(feature = "glass")]
    {
        let asked = launch_extra(&app);
        let glass = match asked.as_deref() {
            Some("classic") => false,
            Some("glass") => true,
            _ => crate::ui_mode::saved() == crate::ui_mode::UiMode::Glass,
        };
        if glass {
            // Liquid glass is a wgpu paint callback: this activity runs
            // on the wgpu renderer (Vulkan). If it cannot start, fall
            // through to the classic interface below, which needs only
            // OpenGL ES.
            let mut options = crate::app_glass::glass_options();
            options.android_app = Some(app.clone());
            // The classic bootstrap below still owns start_files; glass
            // takes its own copy.
            let glass_files = start_files.clone();
            match eframe::run_native(
                "ButterPDF",
                options,
                Box::new(move |cc| {
                    crate::app_glass::bootstrap_glass(glass_files, cc)
                        .map(|a| Box::new(a) as Box<dyn eframe::App>)
                        .map_err(std::convert::Into::into)
                }),
            ) {
                Ok(()) => {
                    restart_if_requested();
                    if let Some(activities) = APP.get() {
                        activities
                            .lock()
                            .unwrap()
                            .retain(|activity| activity.activity_as_ptr() != activity_ptr);
                    }
                    return;
                }
                Err(e) => {
                    // Glass is the default, so a device that cannot run it
                    // must end up in the classic interface by itself. The
                    // event loop may already be spent in this process:
                    // remember the choice and come back up fresh.
                    log::error!("the glass interface could not start: {e}");
                    crate::ui_mode::save(crate::ui_mode::UiMode::Classic);
                    request_restart();
                    restart_if_requested();
                }
            }
        }
    }

    let mut options = app::native_options();
    options.android_app = Some(app);

    if let Err(err) = eframe::run_native(
        "ButterPDF",
        options,
        Box::new(move |cc| {
            let mut a = app::bootstrap(start_files, cc);
            if let Some(error) = import_error {
                a.set_status_message(error);
            }
            Ok(Box::new(a) as Box<dyn eframe::App>)
        }),
    ) {
        log::error!("eframe::run_native failed: {err}");
    }
    restart_if_requested();
    if let Some(activities) = APP.get() {
        activities
            .lock()
            .unwrap()
            .retain(|activity| activity.activity_as_ptr() != activity_ptr);
    }
}

/// Copy the PDF referenced by the launch intent into persistent app storage.
///
/// Android usually hands third-party apps `content://` URIs; those cannot
/// be `open`ed directly, so we stream them through the Java ContentResolver
/// (openInputStream → read loop → private file). We do not hold any
/// reference open afterwards, so the document stays readable by the render
/// pool exactly like a desktop file.
fn cache_intent_pdf(app: &android_activity::AndroidApp) -> Result<Option<PathBuf>, String> {
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr() as jobject;
    let dest = imported_files_dir(app)
        .ok_or_else(|| "could not create persistent app storage".to_owned())?;
    let mut partial_path = None;
    let result = vm.attach_current_thread(
        |env| -> Result<Option<PathBuf>, Box<dyn std::error::Error>> {
            let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
            let activity = activity.as_ref();
            let intent = env
                .call_method(
                    activity,
                    jni_str!("getIntent"),
                    jni_sig!("()Landroid/content/Intent;"),
                    &[],
                )?
                .l()?;
            let action = env
                .call_method(
                    &intent,
                    jni_str!("getAction"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            let action = if action.is_null() {
                String::new()
            } else {
                let action = unsafe { env.as_cast_raw::<JString>(&action)? };
                action.try_to_string(env)?.to_string()
            };
            let mut uri = env
                .call_method(
                    &intent,
                    jni_str!("getData"),
                    jni_sig!("()Landroid/net/Uri;"),
                    &[],
                )?
                .l()?;
            if uri.is_null() {
                // WhatsApp & co put the PDF in EXTRA_STREAM, not in the
                // intent data. It is usually a bare Uri, but some senders
                // wrap it in an ArrayList even for a single file — peel
                // the first element off whichever container arrived,
                // checking types instead of blind-casting to Uri.
                let extra_stream = env.new_string("android.intent.extra.STREAM")?;
                let stream = env
                    .call_method(
                        &intent,
                        jni_str!("getParcelableExtra"),
                        jni_sig!("(Ljava/lang/String;)Landroid/os/Parcelable;"),
                        &[(&extra_stream).into()],
                    )?
                    .l()?;
                if !stream.is_null() {
                    if env.is_instance_of(&stream, jni_str!("android/net/Uri"))? {
                        uri = stream;
                    } else if env.is_instance_of(&stream, jni_str!("java/util/List"))? {
                        let first = env
                            .call_method(
                                &stream,
                                jni_str!("get"),
                                jni_sig!("(I)Ljava/lang/Object;"),
                                &[0i32.into()],
                            )?
                            .l()?;
                        if !first.is_null() {
                            uri = first;
                        }
                    }
                }
            }
            if uri.is_null() {
                let clip = env
                    .call_method(
                        &intent,
                        jni_str!("getClipData"),
                        jni_sig!("()Landroid/content/ClipData;"),
                        &[],
                    )?
                    .l()?;
                if !clip.is_null() {
                    let item = env
                        .call_method(
                            &clip,
                            jni_str!("getItemAt"),
                            jni_sig!("(I)Landroid/content/ClipData$Item;"),
                            &[0i32.into()],
                        )?
                        .l()?;
                    if !item.is_null() {
                        uri = env
                            .call_method(
                                &item,
                                jni_str!("getUri"),
                                jni_sig!("()Landroid/net/Uri;"),
                                &[],
                            )?
                            .l()?;
                    }
                }
            }
            if uri.is_null() {
                if action == "android.intent.action.MAIN" || action.is_empty() {
                    return Ok(None);
                }
                return Err(format!("intent action {action} did not include a PDF URI").into());
            }
            log::info!("Importing Android PDF from intent action {action}");
            let resolver = env
                .call_method(
                    activity,
                    jni_str!("getContentResolver"),
                    jni_sig!("()Landroid/content/ContentResolver;"),
                    &[],
                )?
                .l()?;
            // resolver.openInputStream(uri) → InputStream
            let stream = env
                .call_method(
                    &resolver,
                    jni_str!("openInputStream"),
                    jni_sig!("(Landroid/net/Uri;)Ljava/io/InputStream;"),
                    &[(&uri).into()],
                )?
                .l()?;
            if stream.is_null() {
                return Err("the file provider returned no readable stream".into());
            }
            let buffered = env.new_object(
                jni_str!("java/io/BufferedInputStream"),
                jni_sig!("(Ljava/io/InputStream;I)V"),
                &[(&stream).into(), 65536i32.into()],
            )?;
            let buffer = env.byte_array_from_slice(&[0u8; 64 * 1024][..])?;
            // Unique per share (seconds), so the same file shared twice
            // keeps both copies and their annotation sidecars apart.
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let name = format!("shared-{stamp}.pdf");
            let path = dest.join(&name);
            partial_path = Some(path.clone());
            let mut out = std::fs::File::create(&path)?;
            let mut total_bytes = 0usize;
            loop {
                let n: i32 = env
                    .call_method(
                        &buffered,
                        jni_str!("read"),
                        jni_sig!("([B)I"),
                        &[(&buffer).into()],
                    )?
                    .i()?;
                if n < 0 {
                    break;
                }
                if n == 0 {
                    continue;
                }
                let mut chunk = vec![0i8; n as usize];
                buffer.get_region(env, 0, &mut chunk)?;
                let chunk: Vec<u8> = chunk.into_iter().map(|byte| byte as u8).collect();
                total_bytes += chunk.len();
                if total_bytes > 256 * 1024 * 1024 {
                    return Err("intent PDF exceeds 256 MB".into());
                }
                out.write_all(&chunk)?;
            }
            let _ = env.call_method(&buffered, jni_str!("close"), jni_sig!("()V"), &[]);
            if total_bytes == 0 {
                return Err("the file provider returned an empty file".into());
            }
            log::info!(
                "intent PDF copied to {} ({} KB)",
                path.display(),
                total_bytes / 1024
            );
            Ok(Some(path))
        },
    );
    match result {
        Ok(path) => Ok(path),
        Err(error) => {
            if let Some(path) = partial_path {
                let _ = std::fs::remove_file(path);
            }
            Err(error.to_string())
        }
    }
}

/// Persistent private storage for PDFs opened through Android intents.
fn imported_files_dir(app: &android_activity::AndroidApp) -> Option<PathBuf> {
    // Keep imported PDFs in persistent private storage so saved annotation
    // sidecars remain available when a document was shared into the app.
    let internal = app
        .internal_data_path()
        .map(|p| p.join("files"))
        .filter(|p| std::fs::create_dir_all(p).is_ok());
    if internal.is_some() {
        return internal;
    }
    app.external_data_path()
        .map(|p| p.join("files"))
        .filter(|p| std::fs::create_dir_all(p).is_ok())
}

/// Does the app currently have storage access?
///
/// * API 30+: "All files access" (`Environment.isExternalStorageManager`).
/// * API 29 and below: `READ_EXTERNAL_STORAGE` (legacy storage is enabled in
///   the manifest, so that permission alone exposes shared folders).
pub fn storage_access_granted() -> bool {
    let Some(app) = current_app() else {
        return false;
    };
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr() as jobject;
    vm.attach_current_thread(|env| -> Result<bool, jni::errors::Error> {
        let sdk = env
            .get_static_field(
                jni_str!("android/os/Build$VERSION"),
                jni_str!("SDK_INT"),
                jni_sig!("I"),
            )?
            .i()?;
        if sdk >= 30 {
            return env
                .call_static_method(
                    jni_str!("android/os/Environment"),
                    jni_str!("isExternalStorageManager"),
                    jni_sig!("()Z"),
                    &[],
                )?
                .z();
        }
        let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
        let activity = activity.as_ref();
        let perm = env.new_string("android.permission.READ_EXTERNAL_STORAGE")?;
        let r = env
            .call_method(
                activity,
                jni_str!("checkSelfPermission"),
                jni_sig!("(Ljava/lang/String;)I"),
                &[(&perm).into()],
            )?
            .i()?;
        Ok(r == 0)
    })
    .unwrap_or(false)
}

/// Open the Settings page where the user grants storage access: the
/// "All files access" page on Android 11+, else this app's details page
/// (which has the Storage permission toggle). The result is not delivered
/// back to us — callers poll [`storage_access_granted`].
pub fn request_storage_access() {
    let sdk = sdk_int().unwrap_or(0);
    if sdk >= 30 && start_settings("android.settings.MANAGE_APP_ALL_FILES_ACCESS_PERMISSION") {
        return;
    }
    start_settings("android.settings.APPLICATION_DETAILS_SETTINGS");
}

/// Share a PDF with other apps (Gmail, WhatsApp, Drive...).
///
/// This APK has no Java, so there is no FileProvider to hand out a
/// `content://` URI. Instead the file is copied into the shared Downloads
/// collection through MediaStore (Android 10+), which returns a URI other
/// apps may read, and that URI goes out in a standard ACTION_SEND chooser.
pub fn share_pdf(path: &std::path::Path) -> Result<(), String> {
    use std::io::Read;

    if sdk_int().unwrap_or(0) < 29 {
        return Err("sharing needs Android 10 or newer".into());
    }
    let app = current_app().ok_or("no active screen")?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document.pdf".to_owned());
    let mut file = std::fs::File::open(path).map_err(|e| format!("cannot read the file: {e}"))?;
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr() as jobject;
    let mut problem: Option<String> = None;

    let result = vm.attach_current_thread(|env| -> Result<(), jni::errors::Error> {
        let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
        let activity = activity.as_ref();
        let resolver = env
            .call_method(
                activity,
                jni_str!("getContentResolver"),
                jni_sig!("()Landroid/content/ContentResolver;"),
                &[],
            )?
            .l()?;
        // ContentValues: name, type, and a folder of our own in Downloads.
        let values = env.new_object(
            jni_str!("android/content/ContentValues"),
            jni_sig!("()V"),
            &[],
        )?;
        for (key, value) in [
            ("_display_name", name.as_str()),
            ("mime_type", "application/pdf"),
            ("relative_path", "Download/ButterPDF"),
        ] {
            let key = env.new_string(key)?;
            let value = env.new_string(value)?;
            env.call_method(
                &values,
                jni_str!("put"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"),
                &[(&key).into(), (&value).into()],
            )?;
        }
        let collection = env
            .get_static_field(
                jni_str!("android/provider/MediaStore$Downloads"),
                jni_str!("EXTERNAL_CONTENT_URI"),
                jni_sig!("Landroid/net/Uri;"),
            )?
            .l()?;
        let uri = env
            .call_method(
                &resolver,
                jni_str!("insert"),
                jni_sig!("(Landroid/net/Uri;Landroid/content/ContentValues;)Landroid/net/Uri;"),
                &[(&collection).into(), (&values).into()],
            )?
            .l()?;
        if uri.is_null() {
            problem = Some("the system would not create a shareable copy".into());
            return Ok(());
        }
        let out = env
            .call_method(
                &resolver,
                jni_str!("openOutputStream"),
                jni_sig!("(Landroid/net/Uri;)Ljava/io/OutputStream;"),
                &[(&uri).into()],
            )?
            .l()?;
        if out.is_null() {
            problem = Some("the shareable copy could not be written".into());
            return Ok(());
        }
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = match file.read(&mut buf) {
                Ok(n) => n,
                Err(e) => {
                    problem = Some(format!("cannot read the file: {e}"));
                    break;
                }
            };
            if n == 0 {
                break;
            }
            let chunk = env.byte_array_from_slice(&buf[..n])?;
            env.call_method(
                &out,
                jni_str!("write"),
                jni_sig!("([B)V"),
                &[(&chunk).into()],
            )?;
        }
        env.call_method(&out, jni_str!("close"), jni_sig!("()V"), &[])?;
        if problem.is_some() {
            return Ok(());
        }

        // ACTION_SEND with the copy as EXTRA_STREAM, wrapped in a chooser.
        let action = env.new_string("android.intent.action.SEND")?;
        let intent = env.new_object(
            jni_str!("android/content/Intent"),
            jni_sig!("(Ljava/lang/String;)V"),
            &[(&action).into()],
        )?;
        let mime = env.new_string("application/pdf")?;
        env.call_method(
            &intent,
            jni_str!("setType"),
            jni_sig!("(Ljava/lang/String;)Landroid/content/Intent;"),
            &[(&mime).into()],
        )?;
        let extra = env.new_string("android.intent.extra.STREAM")?;
        env.call_method(
            &intent,
            jni_str!("putExtra"),
            jni_sig!("(Ljava/lang/String;Landroid/os/Parcelable;)Landroid/content/Intent;"),
            &[(&extra).into(), (&uri).into()],
        )?;
        // FLAG_GRANT_READ_URI_PERMISSION
        env.call_method(
            &intent,
            jni_str!("addFlags"),
            jni_sig!("(I)Landroid/content/Intent;"),
            &[1i32.into()],
        )?;
        let title = env.new_string("Share PDF")?;
        let chooser = env
            .call_static_method(
                jni_str!("android/content/Intent"),
                jni_str!("createChooser"),
                jni_sig!(
                    "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;"
                ),
                &[(&intent).into(), (&title).into()],
            )?
            .l()?;
        env.call_method(
            activity,
            jni_str!("startActivity"),
            jni_sig!("(Landroid/content/Intent;)V"),
            &[(&chooser).into()],
        )?;
        Ok(())
    });
    match (result, problem) {
        (_, Some(p)) => Err(p),
        (Err(e), None) => Err(e.to_string()),
        (Ok(()), None) => Ok(()),
    }
}

fn sdk_int() -> Option<i32> {
    let app = current_app()?;
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| -> Result<i32, jni::errors::Error> {
        env.get_static_field(
            jni_str!("android/os/Build$VERSION"),
            jni_str!("SDK_INT"),
            jni_sig!("I"),
        )?
        .i()
    })
    .ok()
}

/// `startActivity(new Intent(action, Uri.parse("package:<ours>")))`.
fn start_settings(action: &str) -> bool {
    let Some(app) = current_app() else {
        return false;
    };
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr() as jobject;
    vm.attach_current_thread(|env| -> Result<(), jni::errors::Error> {
        let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
        let activity = activity.as_ref();
        let action = env.new_string(action)?;
        let uri_text = env.new_string(format!("package:{PACKAGE}"))?;
        let uri = env
            .call_static_method(
                jni_str!("android/net/Uri"),
                jni_str!("parse"),
                jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                &[(&uri_text).into()],
            )?
            .l()?;
        let intent = env.new_object(
            jni_str!("android/content/Intent"),
            jni_sig!("(Ljava/lang/String;Landroid/net/Uri;)V"),
            &[(&action).into(), (&uri).into()],
        )?;
        // FLAG_ACTIVITY_NEW_TASK
        env.call_method(
            &intent,
            jni_str!("addFlags"),
            jni_sig!("(I)Landroid/content/Intent;"),
            &[0x1000_0000i32.into()],
        )?;
        env.call_method(
            activity,
            jni_str!("startActivity"),
            jni_sig!("(Landroid/content/Intent;)V"),
            &[(&intent).into()],
        )?;
        Ok(())
    })
    .is_ok()
}

/// The launch intent's `ui` string extra, if any (`am start --es ui glass`
/// starts the Liquid Glass interface this way).
#[cfg(feature = "glass")]
fn launch_extra(app: &android_activity::AndroidApp) -> Option<String> {
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr() as jobject;
    vm.attach_current_thread(
        |env| -> Result<Option<String>, Box<dyn std::error::Error>> {
            let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
            let activity = activity.as_ref();
            let intent = env
                .call_method(
                    activity,
                    jni_str!("getIntent"),
                    jni_sig!("()Landroid/content/Intent;"),
                    &[],
                )?
                .l()?;
            if intent.is_null() {
                return Ok(None);
            }
            let name = env.new_string("ui")?;
            let value = env
                .call_method(
                    &intent,
                    jni_str!("getStringExtra"),
                    jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                    &[(&name).into()],
                )?
                .l()?;
            if value.is_null() {
                return Ok(None);
            }
            let value = unsafe { env.as_cast_raw::<JString>(&value)? };
            Ok(Some(value.try_to_string(env)?.to_string()))
        },
    )
    .ok()
    .flatten()
}

static RESTART_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Restart the app once the running interface has shut down (`android_main`
/// does it after its loop returns, so settings are saved first). Should the
/// loop not return, a fallback does it a little later anyway.
pub fn request_restart() {
    RESTART_REQUESTED.store(true, std::sync::atomic::Ordering::SeqCst);
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(2500));
        restart_if_requested();
    });
}

/// Ask Android to launch the app again and end this process, so the launch
/// starts clean. A second event loop in the same process cannot be built:
/// staying alive left a dead app until it was force-stopped.
fn restart_if_requested() {
    if !RESTART_REQUESTED.swap(false, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    restart_activity();
    unsafe extern "C" {
        fn _exit(status: std::ffi::c_int) -> !;
    }
    // `_exit`, not `exit`: no atexit handlers running under live threads.
    unsafe { _exit(0) }
}

/// Bring up a fresh activity of this app — the launcher intent — so the
/// interface the user just picked can take over while the caller's own
/// activity finishes under the new one (see `ui_mode::switch_to`).
pub fn restart_activity() {
    let Some(app) = current_app() else {
        return;
    };
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr() as jobject;
    let started = vm
        .attach_current_thread(|env| -> Result<(), jni::errors::Error> {
            let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
            let activity = activity.as_ref();
            let action = env.new_string("android.intent.action.MAIN")?;
            let intent = env.new_object(
                jni_str!("android/content/Intent"),
                jni_sig!("(Ljava/lang/String;)V"),
                &[(&action).into()],
            )?;
            let category = env.new_string("android.intent.category.LAUNCHER")?;
            env.call_method(
                &intent,
                jni_str!("addCategory"),
                jni_sig!("(Ljava/lang/String;)Landroid/content/Intent;"),
                &[(&category).into()],
            )?;
            // An implicit MAIN/LAUNCHER intent resolves to nothing here:
            // startActivity adds CATEGORY_DEFAULT, which no launcher
            // activity declares, so the call throws
            // ActivityNotFoundException and tapping the button just exits
            // the app. With the package set it resolves to exactly this
            // app's own launcher activity.
            let package = env.new_string(PACKAGE)?;
            env.call_method(
                &intent,
                jni_str!("setPackage"),
                jni_sig!("(Ljava/lang/String;)Landroid/content/Intent;"),
                &[(&package).into()],
            )?;
            // FLAG_ACTIVITY_NEW_TASK | FLAG_ACTIVITY_CLEAR_TASK: the task
            // this activity lives in is cleared — finishing the interface
            // being switched away from — and the fresh activity starts in
            // it, so android_main runs again for the picked interface.
            env.call_method(
                &intent,
                jni_str!("addFlags"),
                jni_sig!("(I)Landroid/content/Intent;"),
                &[(0x1000_0000 | 0x0000_8000i32).into()],
            )?;
            let started = env.call_method(
                activity,
                jni_str!("startActivity"),
                jni_sig!("(Landroid/content/Intent;)V"),
                &[(&intent).into()],
            );
            if started.is_err() {
                // Leave no Java exception pending: the next JNI call on
                // this thread would abort the process.
                env.exception_clear();
            }
            started.map(|_| ())
        })
        .is_ok();
    if !started {
        log::warn!("could not restart the activity; the choice applies on the next launch");
    }
}

fn current_app() -> Option<android_activity::AndroidApp> {
    APP.get()
        .and_then(|activities| activities.lock().ok()?.last().cloned())
}
