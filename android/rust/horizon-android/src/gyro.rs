//! Turning the phone turns the view: `Gyro.java` reads the sensor, at the speed the player set.

use crate::java;
use jni::objects::JClass;
use jni::{JNIEnv, NativeMethod};

pub fn start() {
    java::activity(|env, activity| {
        let class = env.get_object_class(activity)?;
        // GameActivity declares it as a static native method of this signature.
        env.register_native_methods(
            &class,
            &[NativeMethod {
                name: "turned".into(),
                sig: "(FF)V".into(),
                fn_ptr: turned as *mut std::ffi::c_void,
            }],
        )?;
        env.call_method(activity, "gyro", "()V", &[])?.v()
    });
}

extern "system" fn turned(_: JNIEnv, _: JClass, yaw: f32, pitch: f32) {
    horizon_client::tilt::turn(yaw.into(), pitch.into());
}
