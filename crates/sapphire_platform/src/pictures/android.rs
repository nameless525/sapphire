//! Publish the completed private PNG through the activity's MediaStore writer.

use std::path::Path;

use jni_sys::jvalue;

use crate::android_activity::on_activity;

/// Called on the picture worker. SDL attaches this thread to the VM if necessary and
/// detaches it at thread exit.
pub(super) fn publish(path: &Path) -> Result<(), String> {
    let path: Vec<u16> = path.to_str().ok_or("the PNG path is not Unicode")?.encode_utf16().collect();
    let len = i32::try_from(path.len()).map_err(|_| "the PNG path is too long")?;
    // SAFETY: SDLActivity has started the app. NewString copies exactly len UTF-16 units.
    // publishPicture takes that one String and returns void. DeleteLocalRef is permitted
    // even when publication raised an exception, which on_activity catches.
    unsafe {
        on_activity(c"publishPicture", c"(Ljava/lang/String;)V", |env, activity, method| {
            let jni = &(**env).v1_1;
            let name = (jni.NewString)(env, path.as_ptr(), len);
            if name.is_null() {
                return Err(String::from("could not pass the PNG path to the activity"));
            }
            let arg = jvalue { l: name };
            (jni.CallVoidMethodA)(env, activity, method, &raw const arg);
            (jni.DeleteLocalRef)(env, name);
            Ok(())
        })?
    }
}
