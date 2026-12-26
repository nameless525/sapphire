//! Calls into the activity from SDL's main thread and the picture worker.

use std::ffi::CStr;

use jni_sys::{JNIEnv, jmethodID, jobject};
use sdl3_sys::system::{SDL_GetAndroidActivity, SDL_GetAndroidJNIEnv};

/// SDL's JNI environment and a new local reference to the activity, which the caller releases.
///
/// # Safety
///
/// SDLActivity has loaded the app and set up SDL's JNI.
pub(crate) unsafe fn env_and_activity() -> Result<(*mut JNIEnv, jobject), String> {
    // SAFETY: SDL's getters are thread-safe and attach a worker to the VM on demand.
    let env = unsafe { SDL_GetAndroidJNIEnv() }.cast::<JNIEnv>();
    if env.is_null() {
        return Err(format!("SDL has no JNI environment: {}", crate::sdl::last_error()));
    }
    // SAFETY: as above.
    let activity: jobject = unsafe { SDL_GetAndroidActivity() }.cast();
    // SAFETY: this thread's environment, checked above.
    if unsafe { caught(env) } || activity.is_null() {
        return Err(format!("SDL has no activity: {}", crate::sdl::last_error()));
    }
    Ok((env, activity))
}

/// Clears a pending Java exception, which the JVM's log describes: whether there was one.
///
/// # Safety
///
/// `env` is valid on this thread.
pub(crate) unsafe fn caught(env: *mut JNIEnv) -> bool {
    // SAFETY: as the caller promises; the throwable is a local reference, released here.
    unsafe {
        let table = *env;
        let thrown = ((*table).v1_1.ExceptionOccurred)(env);
        if thrown.is_null() {
            return false;
        }
        ((*table).v1_1.ExceptionDescribe)(env);
        ((*table).v1_1.ExceptionClear)(env);
        ((*table).v1_1.DeleteLocalRef)(env, thrown);
        true
    }
}

/// Calls the activity's method `name` of `signature` through `call`, with its class's local references made
/// and released here.
///
/// # Safety
///
/// SDLActivity has initialized SDL's JNI. `call` uses the declared signature, releases
/// any additional local references and returns no references to the activity.
pub(crate) unsafe fn on_activity<T>(
    name: &CStr,
    signature: &CStr,
    call: impl FnOnce(*mut JNIEnv, jobject, jmethodID) -> T,
) -> Result<T, String> {
    // SAFETY: SDL's JNI is ready. The method ID is the activity's class's own, used on the
    // activity before either reference goes.
    unsafe {
        let (env, activity) = env_and_activity()?;
        let table = *env;
        let class = ((*table).v1_1.GetObjectClass)(env, activity);
        if caught(env) || class.is_null() {
            ((*table).v1_1.DeleteLocalRef)(env, activity);
            return Err("could not get the activity class".into());
        }
        let method = ((*table).v1_1.GetMethodID)(env, class, name.as_ptr(), signature.as_ptr());
        let result = if caught(env) || method.is_null() {
            Err(format!("the activity has no {}", name.to_string_lossy()))
        } else {
            let result = call(env, activity, method);
            if caught(env) { Err(format!("{} threw", name.to_string_lossy())) } else { Ok(result) }
        };
        ((*table).v1_1.DeleteLocalRef)(env, class);
        ((*table).v1_1.DeleteLocalRef)(env, activity);
        result
    }
}

/// SDL coalesces trim notifications, discarding the level. Consume the activity's pending
/// pressure level once, even when a background notification and a warning came together.
pub(crate) fn take_memory_pressure() -> bool {
    // SAFETY: event dispatch runs after SDLActivity's JNI setup. takeMemoryPressure()I
    // takes no arguments and returns one int.
    let read = unsafe {
        on_activity(c"takeMemoryPressure", c"()I", |env, activity, method| {
            ((**env).v1_1.CallIntMethodA)(env, activity, method, std::ptr::null())
        })
    };
    match read {
        Ok(0) => false,
        Ok(level) => {
            tracing::info!(target: crate::LOG_TARGET, level, "Android memory pressure");
            true
        }
        Err(error) => {
            tracing::warn!(target: crate::LOG_TARGET, %error, "could not read Android trim level");
            false
        }
    }
}
