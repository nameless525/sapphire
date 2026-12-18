//! Publish the completed private PNG through the activity's MediaStore writer.

use std::path::Path;

use jni_sys::{JNI_OK, JNIEnv, jobject, jvalue};
use sdl3_sys::system::{SDL_GetAndroidActivity, SDL_GetAndroidJNIEnv};

/// Called on the picture worker. SDL attaches this thread to the VM if necessary and
/// detaches it at thread exit. The local frame keeps repeated saves from retaining references.
pub(super) fn publish(path: &Path) -> Result<(), String> {
    let path: Vec<u16> = path.to_str().ok_or("the PNG path is not Unicode")?.encode_utf16().collect();
    let len = i32::try_from(path.len()).map_err(|_| "the PNG path is too long")?;
    // SAFETY: SDL permits both Android getters on any thread. All references belong to this
    // thread's local frame. NewString copies exactly len UTF-16 units, and the method signature
    // in AppActivity.java.in takes that single String and returns void. A Java exception stops
    // the call sequence and is cleared before returning the worker to the pool.
    unsafe {
        let env = SDL_GetAndroidJNIEnv().cast::<JNIEnv>();
        if env.is_null() {
            return Err(format!("no JNI environment: {}", crate::sdl::last_error()));
        }
        let jni = &(**env).v1_2;
        if (jni.PushLocalFrame)(env, 3) != JNI_OK {
            (jni.ExceptionClear)(env);
            return Err("could not open a JNI frame for the picture".into());
        }
        let result = (|| {
            let activity: jobject = SDL_GetAndroidActivity().cast();
            if (jni.ExceptionCheck)(env) || activity.is_null() {
                return Err("no activity to publish the picture");
            }
            let class = (jni.GetObjectClass)(env, activity);
            if (jni.ExceptionCheck)(env) || class.is_null() {
                return Err("could not get the activity class");
            }
            let method =
                (jni.GetMethodID)(env, class, c"publishPicture".as_ptr(), c"(Ljava/lang/String;)V".as_ptr());
            if (jni.ExceptionCheck)(env) || method.is_null() {
                return Err("the activity has no publishPicture");
            }
            let name = (jni.NewString)(env, path.as_ptr(), len);
            if (jni.ExceptionCheck)(env) || name.is_null() {
                return Err("could not pass the PNG path to the activity");
            }
            (jni.CallVoidMethodA)(env, activity, method, &jvalue { l: name });
            if (jni.ExceptionCheck)(env) {
                return Err("MediaStore could not publish the picture");
            }
            Ok(())
        })();
        if result.is_err() {
            (jni.ExceptionClear)(env);
        }
        (jni.PopLocalFrame)(env, std::ptr::null_mut());
        result.map_err(String::from)
    }
}
