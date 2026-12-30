#[tauri::command]
pub fn local_device_name() -> String {
    name()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_default()
        .trim()
        .chars()
        .take(48)
        .collect()
}

#[cfg(target_os = "ios")]
fn name() -> Option<String> {
    use objc2::{class, msg_send, runtime::AnyObject};
    // Synchronous Tauri command on the UI thread. Copy the NSString before returning.
    unsafe {
        let device: *mut AnyObject = msg_send![class!(UIDevice), currentDevice];
        let name: *mut AnyObject = msg_send![device, name];
        let utf8: *const std::ffi::c_char = msg_send![name, UTF8String];
        (!utf8.is_null()).then(|| {
            std::ffi::CStr::from_ptr(utf8)
                .to_string_lossy()
                .into_owned()
        })
    }
}

#[cfg(target_os = "android")]
fn name() -> Option<String> {
    use jni::{
        objects::{JObject, JString, JValue},
        JavaVM,
    };
    let context = ndk_context::android_context();
    // The activity and VM are owned by Android for the lifetime of this call.
    let vm = unsafe { JavaVM::from_raw(context.vm().cast()).ok()? };
    let mut env = vm.attach_current_thread().ok()?;
    let activity = unsafe { JObject::from_raw(context.context().cast()) };
    let configured = (|| {
        let resolver = env
            .call_method(
                &activity,
                "getContentResolver",
                "()Landroid/content/ContentResolver;",
                &[],
            )
            .ok()?
            .l()
            .ok()?;
        let key = env.new_string("device_name").ok()?;
        let value = env
            .call_static_method(
                "android/provider/Settings$Global",
                "getString",
                "(Landroid/content/ContentResolver;Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&resolver), JValue::Object(&key)],
            )
            .ok()?
            .l()
            .ok()?;
        if value.is_null() {
            return None;
        }
        let name: String = env.get_string(&JString::from(value)).ok()?.into();
        (!name.trim().is_empty()).then_some(name)
    })();
    configured.or_else(|| {
        let _ = env.exception_clear();
        let model = env
            .get_static_field("android/os/Build", "MODEL", "Ljava/lang/String;")
            .ok()?
            .l()
            .ok()?;
        let text: String = env.get_string(&JString::from(model)).ok()?.into();
        Some(text)
    })
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn name() -> Option<String> {
    std::env::var("HOSTNAME").ok()
}
