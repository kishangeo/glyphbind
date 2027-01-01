//! The Android half of `mobile.rs`: calls into the Java activity
//! (crates/glyphbind-android/java/…/MainActivity.java).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use jni::objects::{JClass, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

/// Calls into MainActivity (its static methods) on this thread. On failure the reason is kept
/// for the status bar (`last_error`).
fn java<T>(f: impl FnOnce(&mut JNIEnv, &JClass) -> jni::errors::Result<T>) -> Option<T> {
    // The tests run on Android as a plain program, without the activity.
    if cfg!(test) {
        return failed("no activity".into());
    }
    let ctx = ndk_context::android_context();
    // SAFETY: both pointers come from android-activity and live as long as the activity.
    let vm = match unsafe { JavaVM::from_raw(ctx.vm().cast()) } {
        Ok(vm) => vm,
        Err(e) => return failed(format!("Java VM: {e}")),
    };
    let mut env = match vm.attach_current_thread_permanently() {
        Ok(env) => env,
        Err(e) => return failed(format!("attach: {e}")),
    };
    let r = env.with_local_frame(16, |env| {
        let global = main_activity(env, ctx.context())?;
        let class = JClass::from(env.new_local_ref(global)?);
        f(env, &class)
    });
    let mut why = r.as_ref().err().map(|e| e.to_string());
    if env.exception_check().unwrap_or(false) {
        if let Ok(ex) = env.exception_occurred() {
            let _ = env.exception_clear();
            let text = env.call_method(&ex, "toString", "()Ljava/lang/String;", &[]).and_then(|v| v.l()).ok().and_then(|o| string(&mut env, o).ok().flatten());
            why = text.or(why);
        }
        let _ = env.exception_clear();
    }
    match r {
        Ok(v) => Some(v),
        Err(_) => failed(why.unwrap_or_default()),
    }
}

extern "system" fn woken(_: JNIEnv, _: JClass) {
    super::wake();
}

/// The MainActivity class, loaded once with the app's class loader (the context android-activity
/// gives is the Application, and native threads cannot find app classes by name).
fn main_activity(env: &mut JNIEnv, context: *mut std::ffi::c_void) -> jni::errors::Result<&'static jni::objects::GlobalRef> {
    static CLASS: std::sync::OnceLock<jni::objects::GlobalRef> = std::sync::OnceLock::new();
    if let Some(c) = CLASS.get() {
        return Ok(c);
    }
    let app = unsafe { JObject::from_raw(context.cast()) };
    let loader = env.call_method(&app, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?.l()?;
    let name = env.new_string("in.kishantiwari.glyphbind.MainActivity")?;
    let class = JClass::from(env.call_method(&loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&name)])?.l()?);
    // From now on Java can say that it has an event. (Without it, events wait for the next frame.)
    let wake = jni::NativeMethod { name: "wake".into(), sig: "()V".into(), fn_ptr: woken as *mut std::ffi::c_void };
    env.register_native_methods(&class, &[wake])?;
    let global = env.new_global_ref(class)?;
    Ok(CLASS.get_or_init(|| global))
}

thread_local! {
    static LAST_ERROR: RefCell<String> = const { RefCell::new(String::new()) };
}

fn failed<T>(why: String) -> Option<T> {
    LAST_ERROR.with_borrow_mut(|e| *e = why);
    None
}

pub fn last_error() -> String {
    LAST_ERROR.with_borrow(|e| e.clone())
}

fn string(env: &mut JNIEnv, o: JObject) -> jni::errors::Result<Option<String>> {
    if o.is_null() {
        return Ok(None);
    }
    Ok(Some(env.get_string(&JString::from(o))?.into()))
}

fn call_str(name: &str, sig: &str, args: &[&str]) -> Option<String> {
    java(|env, class| {
        let strings = args.iter().map(|a| env.new_string(a).map(JObject::from)).collect::<Result<Vec<_>, _>>()?;
        let values: Vec<JValue> = strings.iter().map(JValue::Object).collect();
        let o = env.call_static_method(class, name, sig, &values)?.l()?;
        string(env, o)
    })
    .flatten()
}

/// What the system screens and the keyboard have to say, oldest first.
pub fn poll() -> Option<String> {
    call_str("poll", "()Ljava/lang/String;", &[])
}

/// Shows the system picker for files with these extensions; the answer comes as "pick".
pub fn pick(extensions: &[String], multiple: bool) -> bool {
    let mimes = crate::dialog::mimes_for(extensions).join("\n");
    java(|env, class| {
        let m = env.new_string(&mimes)?;
        env.call_static_method(class, "pick", "(Ljava/lang/String;Z)V", &[JValue::Object(&m), JValue::Bool(multiple.into())])?;
        Ok(())
    })
    .is_some()
}

/// Asks where a finished file (or the files of a folder) goes; the answer comes as "create" / "tree".
pub fn export(path: &Path, folder: bool) -> bool {
    if folder {
        return java(|env, class| env.call_static_method(class, "tree", "()V", &[]).map(|_| ())).is_some();
    }
    let name = super::name_of(path);
    java(|env, class| {
        let n = env.new_string(&name)?;
        let m = env.new_string(super::mime_of(path))?;
        env.call_static_method(class, "create", "(Ljava/lang/String;Ljava/lang/String;)V", &[JValue::Object(&n), JValue::Object(&m)]).map(|_| ())
    })
    .is_some()
}

/// Copies the document at `uri` into `dir` under its own name; its path there.
pub fn copy_in(uri: &str, dir: &Path) -> Option<PathBuf> {
    call_str("copyIn", "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", &[uri, &dir.to_string_lossy()]).map(PathBuf::from)
}

/// Creates a document in the folder the user chose; its address.
pub fn create_in(tree: &str, name: &str, mime: &str) -> Option<String> {
    call_str("createIn", "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", &[tree, name, mime])
}

pub fn copy_text(text: &str) {
    java(|env, class| {
        let t = env.new_string(text)?;
        env.call_static_method(class, "copyText", "(Ljava/lang/String;)V", &[JValue::Object(&t)]).map(|_| ())
    });
}

pub fn keyboard(show: bool) {
    java(|env, class| env.call_static_method(class, "keyboard", "(Z)V", &[JValue::Bool(show.into())]).map(|_| ()));
}

pub fn speaking() -> bool {
    java(|env, class| env.call_static_method(class, "speaking", "()Z", &[])?.z()) == Some(true)
}

/// Writes the file back to its address.
pub fn copy_out(path: &Path, uri: &str) -> bool {
    java(|env, class| {
        let p = env.new_string(path.to_string_lossy())?;
        let u = env.new_string(uri)?;
        env.call_static_method(class, "copyOut", "(Ljava/lang/String;Ljava/lang/String;)Z", &[JValue::Object(&p), JValue::Object(&u)])?.z()
    })
    .unwrap_or(false)
}

/// Opens a web, DOI or e-mail address in another app.
pub fn open_url(url: &str) -> bool {
    java(|env, class| {
        let u = env.new_string(url)?;
        env.call_static_method(class, "openUrl", "(Ljava/lang/String;)Z", &[JValue::Object(&u)])?.z()
    })
    .unwrap_or(false)
}

/// Shows the system's print screen for the PDF at `path`.
pub fn print_file(path: &Path, title: &str) -> bool {
    java(|env, class| {
        let p = env.new_string(path.to_string_lossy())?;
        let t = env.new_string(title)?;
        env.call_static_method(class, "print", "(Ljava/lang/String;Ljava/lang/String;)V", &[JValue::Object(&p), JValue::Object(&t)]).map(|_| ())
    })
    .is_some()
}

/// Hands a downloaded APK to Android's installer (it asks the user to confirm, and the first
/// time to allow installing from Glyphbind).
pub fn install_apk(path: &Path) -> Result<(), String> {
    java(|env, class| {
        let p = env.new_string(path.to_string_lossy())?;
        env.call_static_method(class, "install", "(Ljava/lang/String;)Z", &[JValue::Object(&p)])?.z()
    })
    .ok_or_else(last_error)
    .and_then(|ok| if ok { Ok(()) } else { Err("Android could not start the installation".into()) })
}

fn call(name: &str) -> bool {
    java(|env, class| env.call_static_method(class, name, "()V", &[]).map(|_| ())).is_some()
}

/// The camera app takes a photo, which comes back as a "photo" event.
pub fn photo() -> bool {
    call("photo")
}

/// A short buzz: the finger held down has selected something.
pub fn buzz() {
    call("buzz");
}

/// Puts the app in the background.
pub fn leave() {
    call("leave");
}

pub fn speak(text: &str) -> bool {
    java(|env, class| {
        let t = env.new_string(text)?;
        env.call_static_method(class, "speak", "(Ljava/lang/String;)V", &[JValue::Object(&t)]).map(|_| ())
    })
    .is_some()
}

pub fn stop_speaking() {
    call("stopSpeaking");
}
