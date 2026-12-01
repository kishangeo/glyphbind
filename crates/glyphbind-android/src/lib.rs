//! Glyphbind on Android: NativeActivity calls `android_main`, which starts the same app as the
//! desktop program. Settings and temporary files go to the app's private storage; documents are
//! opened with Glyphbind's own file browser, or from another app ("Open with" or "Share"), and
//! saved in Documents/Glyphbind.
//! On other systems this crate is empty.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid;

    // Glyphbind keeps settings under $HOME/.config and temporary files in the temp folder:
    // point both at the app's private storage.
    if let Some(dir) = app.internal_data_path() {
        std::env::set_var("HOME", &dir);
        let tmp = dir.join("tmp");
        let _ = std::fs::create_dir_all(&tmp);
        std::env::set_var("TMPDIR", tmp);
    }
    // The status bar at the top and the navigation bar or taskbar at the bottom: the window's
    // content rectangle says what they leave free.
    let bars = app.clone();
    glyphbind_app::set_system_bars(Box::new(move || {
        let window = bars.native_window()?;
        let r = bars.content_rect();
        let h = window.height();
        if r.bottom <= r.top || h <= 0 {
            return None;
        }
        Some((r.top.max(0) as f32, (h - r.bottom).max(0) as f32))
    }));
    // Started with a PDF from another app: copy it to the app's storage and open it.
    let files: Vec<std::ffi::OsString> = intent::opened_pdf(&app).map(|p| vec![p.into_os_string()]).unwrap_or_default();
    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(move |builder| {
            builder.with_android_app(app);
        })),
        ..Default::default()
    };
    let _ = glyphbind_app::run_with(options, files);
}

/// The PDF another app handed over: the activity's intent (ACTION_VIEW: its data; ACTION_SEND:
/// its EXTRA_STREAM) is a content:// or file:// address, read through the ContentResolver.
#[cfg(target_os = "android")]
mod intent {
    use jni::objects::{JObject, JString, JValue};
    use jni::{JNIEnv, JavaVM};
    use std::path::PathBuf;
    use winit::platform::android::activity::AndroidApp;

    pub fn opened_pdf(app: &AndroidApp) -> Option<PathBuf> {
        // SAFETY: the VM and activity pointers come from android-activity and live as long as
        // the app.
        let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }.ok()?;
        let mut env = vm.attach_current_thread().ok()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        let result = read(&mut env, &activity, app);
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
        }
        result
    }

    fn obj<'a>(env: &mut JNIEnv<'a>, on: &JObject, name: &str, sig: &str, args: &[JValue]) -> Option<JObject<'a>> {
        let o = env.call_method(on, name, sig, args).ok()?.l().ok()?;
        (!o.is_null()).then_some(o)
    }

    fn read(env: &mut JNIEnv, activity: &JObject, app: &AndroidApp) -> Option<PathBuf> {
        let intent = obj(env, activity, "getIntent", "()Landroid/content/Intent;", &[])?;
        let uri = match obj(env, &intent, "getData", "()Landroid/net/Uri;", &[]) {
            Some(u) => u,
            None => {
                let key: JObject = env.new_string("android.intent.extra.STREAM").ok()?.into();
                obj(env, &intent, "getParcelableExtra", "(Ljava/lang/String;)Landroid/os/Parcelable;", &[JValue::Object(&key)])?
            }
        };
        let resolver = obj(env, activity, "getContentResolver", "()Landroid/content/ContentResolver;", &[])?;
        let stream = obj(env, &resolver, "openInputStream", "(Landroid/net/Uri;)Ljava/io/InputStream;", &[JValue::Object(&uri)])?;
        let buf = env.new_byte_array(1 << 16).ok()?;
        let mut data = Vec::new();
        loop {
            let n = env.call_method(&stream, "read", "([B)I", &[JValue::Object(&buf)]).ok()?.i().ok()?;
            if n < 0 {
                break;
            }
            let mut chunk = vec![0i8; n as usize];
            env.get_byte_array_region(&buf, 0, &mut chunk).ok()?;
            data.extend(chunk.into_iter().map(|b| b as u8));
            if data.len() > 2_000_000_000 {
                break;
            }
        }
        let _ = env.call_method(&stream, "close", "()V", &[]);
        if data.is_empty() {
            return None;
        }
        let name = display_name(env, &resolver, &uri).unwrap_or_else(|| "Opened document.pdf".into());
        let dir = app.internal_data_path()?.join("opened");
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join(safe_name(&name));
        std::fs::write(&path, data).ok()?;
        Some(path)
    }

    /// The name the other app gives the document (OpenableColumns.DISPLAY_NAME), else the last
    /// part of its address.
    fn display_name(env: &mut JNIEnv, resolver: &JObject, uri: &JObject) -> Option<String> {
        let null = JObject::null();
        let cursor = obj(
            env,
            resolver,
            "query",
            "(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;",
            &[JValue::Object(uri), JValue::Object(&null), JValue::Object(&null), JValue::Object(&null), JValue::Object(&null)],
        );
        if let Some(c) = cursor {
            let mut name = None;
            if env.call_method(&c, "moveToFirst", "()Z", &[]).ok()?.z().ok()? {
                let col: JObject = env.new_string("_display_name").ok()?.into();
                let i = env.call_method(&c, "getColumnIndex", "(Ljava/lang/String;)I", &[JValue::Object(&col)]).ok()?.i().ok()?;
                if i >= 0 {
                    if let Some(s) = obj(env, &c, "getString", "(I)Ljava/lang/String;", &[JValue::Int(i)]) {
                        name = env.get_string(&JString::from(s)).ok().map(String::from);
                    }
                }
            }
            let _ = env.call_method(&c, "close", "()V", &[]);
            if name.is_some() {
                return name;
            }
        }
        let seg = obj(env, uri, "getLastPathSegment", "()Ljava/lang/String;", &[])?;
        env.get_string(&JString::from(seg)).ok().map(String::from)
    }

    /// A file name without folders or characters Android storage rejects, ending in .pdf.
    fn safe_name(name: &str) -> String {
        let base = name.rsplit(['/', '\\', ':']).next().unwrap_or(name);
        let mut s: String = base.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
        if s.trim().is_empty() {
            s = "Opened document".into();
        }
        if !s.to_lowercase().ends_with(".pdf") {
            s.push_str(".pdf");
        }
        s
    }
}
