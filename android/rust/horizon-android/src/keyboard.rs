//! The phone's keyboard: `Typing.java` is the text box it types into, which gives it suggestions,
//! other alphabets, emoji and pasting. What changes there comes here as backspaces and text.

use crate::java;
use horizon_client::typing::{self, Typed};
use jni::objects::{JClass, JString};
use jni::{JNIEnv, NativeMethod};

pub fn start() {
    let registered = java::activity(|env, activity| {
        let class = env.get_object_class(activity)?;
        let methods = [
            NativeMethod {
                name: "typed".into(),
                sig: "(ILjava/lang/String;)V".into(),
                fn_ptr: typed as *mut std::ffi::c_void,
            },
            NativeMethod {
                name: "enter".into(),
                sig: "()V".into(),
                fn_ptr: enter as *mut std::ffi::c_void,
            },
        ];
        // GameActivity declares both as static native methods of these signatures.
        env.register_native_methods(&class, &methods)
    });
    // Without them the game keeps the window's own way, which sends keys.
    if registered.is_some() {
        typing::on_show(|shown| {
            java::activity(|env, activity| {
                env.call_method(activity, "keyboard", "(Z)V", &[shown.into()])?
                    .v()
            });
        });
    }
}

extern "system" fn typed(mut env: JNIEnv, _: JClass, back: i32, text: JString) {
    for _ in 0..back {
        typing::push(Typed::Backspace);
    }
    if let Ok(text) = env.get_string(&text)
        && !text.to_bytes().is_empty()
    {
        typing::push(Typed::Text(text.into()));
    }
}

extern "system" fn enter(_: JNIEnv, _: JClass) {
    typing::push(Typed::Enter);
}
