use super::*;
pub use jni;
use jni::{
    JNIEnv,
    objects::{JByteArray, JObject, JString, JValue},
};
use std::sync::{Arc, OnceLock};

#[macro_export]
macro_rules! android_service {
    ($factory:ident) => {
        #[unsafe(no_mangle)]
        pub extern "system" fn Java_cloud_gitwide_ampverse_addon_AmpAddonService_boot(
            env: $crate::android::jni::JNIEnv,
            service: $crate::android::jni::objects::JObject,
            dir: $crate::android::jni::objects::JString,
        ) -> u8 {
            $crate::android::boot(env, service, dir, include_str!("../addon.json"), $factory())
                .is_some() as u8
        }
        #[unsafe(no_mangle)]
        pub extern "system" fn Java_cloud_gitwide_ampverse_addon_AmpAddonService_dispatch(
            env: $crate::android::jni::JNIEnv,
            _service: $crate::android::jni::objects::JObject,
            bytes: $crate::android::jni::objects::JByteArray,
        ) -> *mut std::ffi::c_void {
            $crate::android::dispatch(env, bytes)
                .unwrap_or(std::ptr::null_mut())
                .cast()
        }
    };
}
struct Session {
    manifests: Vec<Manifest>,
    runtime: tokio::runtime::Runtime,
    core: Core,
    id: String,
}
static SHELF: std::sync::Mutex<Option<shelf_pages::Pages>> = std::sync::Mutex::new(None);
static SESSION: OnceLock<Session> = OnceLock::new();
static BOOK_SERVICE: OnceLock<(Arc<jni::JavaVM>, jni::objects::GlobalRef)> = OnceLock::new();

/// Private local service callback. No file paths or descriptors cross Binder.
pub fn book_tree(path: &str, operation: &str) -> Option<String> {
    let (vm, service) = BOOK_SERVICE.get()?;
    let mut env = vm.attach_current_thread().ok()?;
    let path = env.new_string(path).ok()?;
    let op = env.new_string(operation).ok()?;
    let result = env
        .call_method(
            service.as_obj(),
            "bookTree",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[JValue::Object(&path), JValue::Object(&op)],
        )
        .ok()?
        .l()
        .ok()?;
    if result.is_null() {
        return None;
    }
    let s = JString::from(result);
    let data: String = env.get_string(&s).ok()?.into();
    Some(data)
}
const LIMIT: usize = 512 * 1024;
pub fn boot(
    mut env: JNIEnv,
    service: JObject,
    dir: JString,
    data: &str,
    engines: Vec<Factory>,
) -> Option<()> {
    if SESSION.get().is_some() {
        return Some(());
    }
    let path: String = env.get_string(&dir).ok()?.into();
    let mut manifest: Value = serde_json::from_str(data).ok()?;
    if manifest["id"] == "dj" {
        manifest["uses"]["genius"] = json!("*");
        manifest["uses"]["lab"] = json!("*");
    }
    // A standalone Service has no Tauri activity to initialize CPAL's NDK context.
    static APPLICATION: OnceLock<jni::objects::GlobalRef> = OnceLock::new();
    let vm = Arc::new(env.get_java_vm().ok()?);
    let app = env
        .call_method(
            &service,
            "getApplicationContext",
            "()Landroid/content/Context;",
            &[],
        )
        .ok()?
        .l()
        .ok()?;
    let reference = env.new_global_ref(app).ok()?;
    APPLICATION.get_or_init(|| {
        // SAFETY: Service.onCreate runs once on the main thread in a dedicated process.
        // The global application reference and VM stay valid until process exit.
        unsafe {
            ndk_context::initialize_android_context(
                vm.get_java_vm_pointer().cast(),
                reference.as_obj().as_raw().cast(),
            );
        }
        reference
    });
    if manifest["id"] == "bookshelf" {
        let target = env.new_global_ref(&service).ok()?;
        let _ = BOOK_SERVICE.set((vm.clone(), target));
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .ok()?;
    let manifests = engines.iter().map(|e| e().manifest()).collect();
    let (core, mut calls) = runtime
        .block_on(start(path.into(), &manifest, engines))
        .ok()?;
    let target = env.new_global_ref(service).ok()?;
    let mut events = core.subscribe();
    runtime.spawn(async move {
        loop {
            let (msg, reply) = tokio::select! {
                Some((r,tx)) = calls.recv() => (Envelope::Request(r),Some(tx)),
                event = events.recv() => match event {
                    Ok(a) => (Envelope::Announcement(a),None),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            };
            let send = |msg: &Envelope| -> Option<Reply> {
                let bytes = serde_json::to_vec(&msg).ok()?;
                if bytes.len() > LIMIT {
                    return None;
                }
                let mut env = vm.attach_current_thread().ok()?;
                let arg = env.byte_array_from_slice(&bytes).ok()?;
                let result = env
                    .call_method(&target, "forward", "([B)[B", &[JValue::Object(&arg)])
                    .ok()?
                    .l()
                    .ok()?;
                if result.is_null() {
                    return None;
                }
                let data = env.convert_byte_array(JByteArray::from(result)).ok()?;
                let Envelope::Reply(r) = serde_json::from_slice(&data).ok()? else {
                    return None;
                };
                Some(r)
            };
            let result = (|| {
                let first = send(&msg)?;
                let Envelope::Request(req) = &msg else {
                    return None;
                };
                if !shelf_pages::dj_list(req) {
                    return Some(first.outcome);
                }
                let mut reader = shelf_pages::Reader::default();
                let mut reply = first;
                loop {
                    match reader.accept(req, reply)? {
                        shelf_pages::Step::Done(outcome) => return Some(outcome),
                        shelf_pages::Step::Next(next) => reply = send(&Envelope::Request(next))?,
                    }
                }
            })();
            if let Some(tx) = reply {
                let _ = tx.send(
                    result
                        .unwrap_or_else(|| Outcome::error(ErrorCode::Failed, "Host unavailable.")),
                );
            }
        }
    });
    SESSION
        .set(Session {
            manifests,
            runtime,
            core,
            id: manifest["id"].as_str()?.to_owned(),
        })
        .ok()
}
pub fn dispatch(env: JNIEnv, bytes: JByteArray) -> Option<jni::sys::jbyteArray> {
    let s = SESSION.get()?;
    let input = env.convert_byte_array(bytes).ok()?;
    if input.len() > LIMIT {
        return None;
    }
    let Envelope::Request(mut req) = serde_json::from_slice(&input).ok()? else {
        return None;
    };
    if req.engine.as_str() != s.id && !(s.id == "dj" && req.engine.as_str() == "dj.ai") {
        return None;
    }
    if req.method == "hello" {
        let reply = Reply {
            id: req.id,
            outcome: Outcome::Ok(json!({"engines":s.manifests})),
        };
        let data = serde_json::to_vec(&Envelope::Reply(reply)).ok()?;
        return Some(env.byte_array_from_slice(&data).ok()?.into_raw());
    }
    if s.id == "dj"
        && let Some(m) = req.method.strip_prefix("ai.")
    {
        req.engine = "dj.ai".parse().ok()?;
        req.method = m.into();
    }
    if s.id == "bookshelf" && req.method == shelf_pages::NEXT {
        let offset = usize::try_from(req.params["offset"].as_u64()?).ok()?;
        let data = SHELF.lock().ok()?.as_mut()?.page(req.id, offset)?;
        return Some(env.byte_array_from_slice(&data).ok()?.into_raw());
    }
    let page = shelf_pages::supported(&req) && req.params[shelf_pages::ENABLE] == true;
    let id = req.id;
    let origin = if s.id == "downloader"
        && req.method == "sync_sources"
        && matches!(&req.origin, Origin::Engine{engine} if engine.as_str()=="server")
    {
        req.origin.clone()
    } else {
        Origin::LocalUi
    };
    let reply = s.runtime.block_on(s.core.request(req, origin));
    let data = serde_json::to_vec(&Envelope::Reply(reply)).ok()?;
    let data = if page {
        SHELF.lock().ok()?.get_or_insert_default().start(id, data)?
    } else {
        data
    };
    if data.len() > LIMIT {
        return None;
    }
    Some(env.byte_array_from_slice(&data).ok()?.into_raw())
}
