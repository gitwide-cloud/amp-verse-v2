use jni::{
    JNIEnv, JavaVM,
    objects::{GlobalRef, JByteArray, JValue},
};

// An already attached native worker stays attached after AttachGuard drops.
// Give every callback a Java-sized lifetime, including null and error returns.
// Only owned Rust data can leave the frame.
pub(super) fn callback<T>(
    vm: &JavaVM,
    call: impl FnOnce(&mut JNIEnv) -> jni::errors::Result<Option<T>>,
) -> Option<T> {
    let mut env = vm.attach_current_thread().ok()?;
    if env.exception_check().ok()? {
        env.exception_clear().ok()?;
        return None;
    }
    let result = env.with_local_frame(16, call);
    // No Java caller can catch a worker exception. Report the failed call to
    // the host and leave this thread usable for its next request.
    if env.exception_check().ok()? {
        env.exception_clear().ok()?;
        return None;
    }
    result.ok().flatten()
}

pub(super) fn forward(vm: &JavaVM, target: &GlobalRef, bytes: &[u8]) -> Option<Vec<u8>> {
    callback(vm, |env| {
        let arg = env.byte_array_from_slice(bytes)?;
        let result = env
            .call_method(target, "forward", "([B)[B", &[JValue::Object(&arg)])?
            .l()?;
        if result.is_null() {
            return Ok(None);
        }
        env.convert_byte_array(JByteArray::from(result)).map(Some)
    })
}
