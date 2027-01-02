//! Calls into the app's Java side from any of the game's threads.

use horizon_client::entry::AndroidApp;
use jni::JNIEnv;
use jni::objects::JObject;
use std::sync::OnceLock;

static APP: OnceLock<AndroidApp> = OnceLock::new();

pub fn start(app: &AndroidApp) {
    let _ = APP.set(app.clone());
}

/// Runs `call` with the `GameActivity`; `None` when it fails, whose exception is dropped.
pub fn activity<T>(
    call: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<T>,
) -> Option<T> {
    let app = APP.get()?;
    // SAFETY: both pointers are android-activity's: the process's Java VM, and a global reference
    // to the activity that lives as long as the app does. The `JObject` doesn't delete it.
    let (vm, activity) = unsafe {
        (
            jni::JavaVM::from_raw(app.vm_as_ptr().cast()).ok()?,
            JObject::from_raw(app.activity_as_ptr().cast()),
        )
    };
    let mut env = vm.attach_current_thread().ok()?;
    let answer = env.with_local_frame(8, |env| call(env, &activity));
    if answer.is_err() {
        let _ = env.exception_clear();
    }
    answer.ok()
}
