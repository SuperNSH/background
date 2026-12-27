use std::{
    collections::{BTreeMap, BTreeSet},
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use jni::{
    JNIEnv,
    objects::{GlobalRef, JClass, JObject, JString, JValue},
    sys::{JNI_FALSE, JNI_TRUE, jboolean},
};

use crate::{
    error::{BackgroundError, ErrorKind},
    job::Store,
    local::LocalBackend,
    options::{Constraints, ForegroundOptions, ForegroundType, NetworkType, Status},
    system::{Check, Planned, System},
};

const JOBS: &str = "dev.supernsh.nsh.background.JobBridge";
const FOREGROUND: &str = "dev.supernsh.nsh.background.ForegroundBridge";
const RUN_TIMEOUT: Duration = Duration::from_secs(9 * 60);

static CONTEXT: OnceLock<GlobalRef> = OnceLock::new();
static RUNNING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
static SCHEDULED: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn with_context<R>(
    call: impl FnOnce(&mut JNIEnv<'_>, &JObject<'_>) -> jni::errors::Result<R>,
) -> Result<R, BackgroundError> {
    nsh::with_env(|env| match CONTEXT.get() {
        Some(context) => call(env, context.as_obj()),
        None => {
            let raw = ndk_context::android_context().context();
            // SAFETY: ndk-context holds a global reference to the application
            // context for the life of the process.
            let context = unsafe { JObject::from_raw(raw.cast()) };
            call(env, &context)
        }
    })
    .map_err(|error| {
        log::error!("nsh-background: a call into Android failed: {error}");
        BackgroundError::new(ErrorKind::Backend)
    })
}

fn class<'local>(
    env: &mut JNIEnv<'local>,
    context: &JObject<'_>,
    name: &str,
) -> jni::errors::Result<JClass<'local>> {
    let loader = env
        .call_method(context, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
        .l()?;
    let name = env.new_string(name)?;
    let class = env
        .call_method(
            &loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&name)],
        )?
        .l()?;
    Ok(JClass::from(class))
}

fn text_of(env: &mut JNIEnv<'_>, object: JObject<'_>) -> jni::errors::Result<String> {
    if object.is_null() {
        return Ok(String::new());
    }
    Ok(env.get_string(&JString::from(object))?.into())
}

fn ask_text(method: &str) -> Result<String, BackgroundError> {
    with_context(|env, context| {
        let class = class(env, context, JOBS)?;
        let text = env
            .call_static_method(
                &class,
                method,
                "(Landroid/content/Context;)Ljava/lang/String;",
                &[JValue::Object(context)],
            )?
            .l()?;
        text_of(env, text)
    })
}

fn job_id(key: &str) -> i32 {
    let hash = key.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    ((hash & 0x3fff_ffff) | 0x4000_0000) as i32
}

struct Jobs {
    stored: bool,
}

pub(crate) fn backend() -> LocalBackend {
    let dir = ask_text("directory")
        .ok()
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from);
    let boot = ask_text("boot").unwrap_or_default();
    let store = dir.map(|dir| Store::new(dir, boot));
    let system = Arc::new(Jobs {
        stored: store.is_some(),
    });
    LocalBackend::on_system(super::limits(), system, store)
}

fn schedule(job: &Planned, latency_ms: u64) -> Result<bool, BackgroundError> {
    let Constraints {
        requires_battery_not_low,
        requires_charging,
        requires_device_idle,
        requires_storage_not_low,
        required_network_type,
    } = job.constraints;
    let network = i32::from(required_network_type.unwrap_or(NetworkType::None).as_int());
    with_context(|env, context| {
        let class = class(env, context, JOBS)?;
        let key = env.new_string(&job.key)?;
        env.call_static_method(
            &class,
            "schedule",
            "(Landroid/content/Context;Ljava/lang/String;IJIZZZZZZ)Z",
            &[
                JValue::Object(context),
                JValue::Object(&key),
                JValue::Int(job_id(&job.key)),
                JValue::Long(i64::try_from(latency_ms).unwrap_or(i64::MAX)),
                JValue::Int(network),
                JValue::Bool(requires_charging.into()),
                JValue::Bool(requires_battery_not_low.into()),
                JValue::Bool(requires_storage_not_low.into()),
                JValue::Bool(requires_device_idle.into()),
                JValue::Bool(job.reboot.into()),
                JValue::Bool(job.alarm.into()),
            ],
        )?
        .z()
    })
}

fn cancel(key: &str) -> Result<(), BackgroundError> {
    with_context(|env, context| {
        let class = class(env, context, JOBS)?;
        env.call_static_method(
            &class,
            "cancel",
            "(Landroid/content/Context;I)V",
            &[JValue::Object(context), JValue::Int(job_id(key))],
        )?
        .v()
    })
}

fn retain(keys: &[&str]) -> Result<(), BackgroundError> {
    let ids: Vec<i32> = keys.iter().map(|key| job_id(key)).collect();
    with_context(|env, context| {
        let class = class(env, context, JOBS)?;
        let kept = env.new_int_array(i32::try_from(ids.len()).unwrap_or(0))?;
        env.set_int_array_region(&kept, 0, &ids)?;
        env.call_static_method(
            &class,
            "retain",
            "(Landroid/content/Context;[I)V",
            &[JValue::Object(context), JValue::Object(&kept)],
        )?
        .v()
    })
}

fn foreground(options: &ForegroundOptions) -> Result<String, BackgroundError> {
    with_context(|env, context| {
        let class = class(env, context, FOREGROUND)?;
        let title = env.new_string(&options.title)?;
        let text = env.new_string(&options.text)?;
        let answer = env
            .call_static_method(
                &class,
                "start",
                "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Z)Ljava/lang/String;",
                &[
                    JValue::Object(context),
                    JValue::Object(&title),
                    JValue::Object(&text),
                    JValue::Bool((options.kind == ForegroundType::DataSync).into()),
                ],
            )?
            .l()?;
        text_of(env, answer)
    })
}

impl System for Jobs {
    fn status(&self) -> Status {
        let restricted = with_context(|env, context| {
            let class = class(env, context, JOBS)?;
            env.call_static_method(
                &class,
                "restricted",
                "(Landroid/content/Context;)Z",
                &[JValue::Object(context)],
            )?
            .z()
        });
        if restricted == Ok(true) {
            Status::Denied
        } else {
            Status::Available
        }
    }

    fn check(&self, constraints: &Constraints) -> Check {
        if *constraints == Constraints::default() {
            Check::Met
        } else {
            Check::LeaveToOs
        }
    }

    fn persistence(&self) -> Result<(), BackgroundError> {
        if self.stored {
            Ok(())
        } else {
            Err(BackgroundError::new(ErrorKind::NotAvailable))
        }
    }

    fn apply(&self, plan: &[Planned]) -> Result<(), BackgroundError> {
        let running = held(&RUNNING).clone();
        let mut scheduled = held(&SCHEDULED);
        static SWEPT: OnceLock<()> = OnceLock::new();
        if SWEPT.get().is_none() {
            let keys: Vec<&str> = plan
                .iter()
                .map(|job| job.key.as_str())
                .chain(running.iter().map(String::as_str))
                .collect();
            retain(&keys)?;
            let _ = SWEPT.set(());
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, crate::job::millis);
        for job in plan.iter().filter(|job| !running.contains(&job.key)) {
            let wanted = format!(
                "{} {:?} {} {}",
                job.due_ms, job.constraints, job.reboot, job.alarm
            );
            if scheduled.get(&job.key) == Some(&wanted) {
                continue;
            }
            if !schedule(job, job.due_ms.saturating_sub(now))? {
                log::error!("nsh-background: Android refused a job");
                return Err(BackgroundError::new(ErrorKind::Backend));
            }
            scheduled.insert(job.key.clone(), wanted);
        }
        let gone: Vec<String> = scheduled
            .keys()
            .filter(|key| !running.contains(*key) && !plan.iter().any(|job| job.key == **key))
            .cloned()
            .collect();
        for key in gone {
            cancel(&key)?;
            scheduled.remove(&key);
        }
        Ok(())
    }

    fn remove_all(&self) -> Result<(), BackgroundError> {
        held(&SCHEDULED).clear();
        retain(&[])?;
        self.stop_foreground()
    }

    fn completed(&self, key: &str, _: bool) {
        if !held(&RUNNING).remove(key) {
            return;
        }
        let _ = with_context(|env, context| {
            let class = class(env, context, JOBS)?;
            let key = env.new_string(key)?;
            env.call_static_method(
                &class,
                "finish",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&key)],
            )?
            .v()
        });
    }

    fn start_foreground(&self, options: &ForegroundOptions) -> Result<(), BackgroundError> {
        let refusal = foreground(options)?;
        if refusal.is_empty() {
            return Ok(());
        }
        log::error!("nsh-background: the foreground service did not start: {refusal}");
        let kind = if refusal.starts_with("permission") {
            ErrorKind::NotAvailable
        } else {
            ErrorKind::Backend
        };
        Err(BackgroundError::new(kind))
    }

    fn stop_foreground(&self) -> Result<(), BackgroundError> {
        with_context(|env, context| {
            let class = class(env, context, FOREGROUND)?;
            env.call_static_method(
                &class,
                "stop",
                "(Landroid/content/Context;)V",
                &[JValue::Object(context)],
            )?
            .v()
        })
    }

    fn run_timeout(&self) -> Duration {
        RUN_TIMEOUT
    }
}

fn started(env: &mut JNIEnv<'_>, context: &JObject<'_>, key: &JString<'_>) -> bool {
    let Ok(key) = env.get_string(key).map(String::from) else {
        return false;
    };
    if CONTEXT.get().is_none()
        && let Ok(global) = env.new_global_ref(context)
    {
        let _ = CONTEXT.set(global);
    }
    held(&RUNNING).insert(key.clone());
    let backend = super::local();
    held(&SCHEDULED).remove(&key);
    if !backend.inner.heard() {
        crate::headless::run();
    }
    backend
        .inner
        .os_wake(|job, _| job == key, Some(&key), |_| {});
    true
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_supernsh_nsh_background_JobBridge_nativeStartJob<'local>(
    mut env: JNIEnv<'local>,
    _: JClass<'local>,
    context: JObject<'local>,
    key: JString<'local>,
) -> jboolean {
    let taken = catch_unwind(AssertUnwindSafe(|| started(&mut env, &context, &key)));
    if taken.unwrap_or(false) {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_supernsh_nsh_background_JobBridge_nativeStopJob<'local>(
    mut env: JNIEnv<'local>,
    _: JClass<'local>,
    key: JString<'local>,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Ok(key) = env.get_string(&key).map(String::from) {
            held(&RUNNING).remove(&key);
            super::local().inner.os_expired(|job| job == key);
        }
    }));
}
