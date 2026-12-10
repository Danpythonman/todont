//! JNI entry point for the Android app: `com.daniel.todont.Core.call`.
//!
//! The app makes every call through this one function, passing a JSON
//! request and getting a JSON reply; see [`bridge`]. One process-wide
//! state behind a mutex serves the UI, alarms and background sync alike.

pub mod bridge;

use std::sync::{Mutex, OnceLock};

use jni::JNIEnv;
use jni::objects::{JClass, JString};
use jni::sys::jstring;

fn state() -> &'static Mutex<bridge::State> {
    static STATE: OnceLock<Mutex<bridge::State>> = OnceLock::new();
    STATE.get_or_init(Default::default)
}

/// `external fun call(request: String): String` on `object Core`, with
/// `@JvmStatic`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_daniel_todont_Core_call<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass<'a>,
    request: JString<'a>,
) -> jstring {
    let request: String = match env.get_string(&request) {
        Ok(s) => s.into(),
        Err(_) => String::new(),
    };
    let reply = {
        let mut state = state().lock().unwrap_or_else(|e| e.into_inner());
        bridge::handle(&mut state, &request)
    };
    match env.new_string(reply) {
        Ok(s) => s.into_raw(),
        // Only on out-of-memory; the JVM has an exception pending.
        Err(_) => std::ptr::null_mut(),
    }
}
