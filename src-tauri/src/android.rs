//! The Android side of the shell.
//!
//! Android may destroy the window at any time and keep the process, or start the process
//! with no window at all (after a reboot, or to bring a killed service back). So the
//! assistant is not opened by the window: the app's Kotlin object `Axon` opens it through
//! `open` below, from whichever comes first, the activity or the foreground service.
//!
//!   Kotlin → Rust   Axon.open(context, dir, locale)
//!                   Axon.woke()              the alarm of a scheduled task rang
//!   Rust → Kotlin   Axon.ready(...)          the texts of the notification channels
//!                   Axon.show(title, body, level)
//!                   Axon.unrestricted() / Axon.askUnrestricted()
//!                   Axon.wakeAt(ms)          the alarm for the next task (-1: none)
//!                   Axon.release()           the work the alarm woke us for is done
//!                   Axon.exactAlarms() / Axon.askExactAlarms()
//!                   Axon.speakerOn(…) and the rest of a call's sound: see phone_sound
//!
//! When the phone sleeps, the CPU stops and no timer of ours runs: the scheduler says
//! when its next task is due (`schedule.next`), Android's alarm wakes the phone then,
//! holding it awake until the task has run (`schedule.check`).
//!
//! HTTPS certificates are checked by Android's own trust store, which needs the app's
//! context; it is handed over here, before the assistant makes its first connection.

use jni::errors::{LogErrorAndDefault, Result};
use jni::objects::{Global, JObject, JString};
use jni::{jni_sig, jni_str, EnvUnowned, JValue, JavaVM};
use std::sync::OnceLock;

/// The Java VM and the `Axon` object, for calls that start on our side.
static BRIDGE: OnceLock<(JavaVM, Global<JObject<'static>>)> = OnceLock::new();

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_evanscery_axon_Axon_open<'caller>(
    mut env: EnvUnowned<'caller>,
    this: JObject<'caller>,
    context: JObject<'caller>,
    dir: JString<'caller>,
    locale: JString<'caller>,
) {
    env.with_env(|env| -> Result<()> {
        let dir = dir.try_to_string(env)?;
        let locale = locale.try_to_string(env)?;
        rustls_platform_verifier::android::init_with_env(env, context)?;
        let axon = env.new_global_ref(this)?;
        let _ = BRIDGE.set((env.get_java_vm()?, axon));
        axon_audio_device::sound::provide(std::sync::Arc::new(super::phone_sound::PhoneSound));

        match tauri::async_runtime::block_on(super::open(dir.into(), super::language(&locale))) {
            Ok(host) => {
                let i18n = host.kernel().i18n();
                let mut texts = Vec::new();
                for key in ["service-running", "channel-status", "channel-urgent", "channel-briefs", "channel-digest"] {
                    texts.push(env.new_string(i18n.t(key, &[]))?);
                }
                let Some((_, axon)) = BRIDGE.get() else { return Ok(()) };
                env.call_method(
                    axon,
                    jni_str!("ready"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"),
                    &[(&texts[0]).into(), (&texts[1]).into(), (&texts[2]).into(), (&texts[3]).into(), (&texts[4]).into()],
                )?;
            }
            // The window still opens and shows why.
            Err(e) => tracing::error!(error = %e, "the assistant did not start"),
        }
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}

/// Calls the `Axon` object from whatever thread we are on.
pub(crate) fn with_axon<T>(call: impl FnOnce(&mut jni::Env, &Global<JObject<'static>>) -> Result<T>) -> Option<T> {
    let (vm, axon) = BRIDGE.get()?;
    match vm.attach_current_thread(|env| call(env, axon)) {
        Ok(value) => Some(value),
        Err(e) => {
            tracing::warn!(error = %e, "a call into the Android side failed");
            None
        }
    }
}

/// Shows what the assistant wrote as a system notification.
pub fn show(title: &str, body: &str, urgency: &str) {
    let level = match urgency {
        "urgent" => 2,
        "digest" => 0,
        _ => 1,
    };
    with_axon(|env, axon| {
        let title = env.new_string(title)?;
        let body = env.new_string(body)?;
        env.call_method(
            axon,
            jni_str!("show"),
            jni_sig!("(Ljava/lang/String;Ljava/lang/String;I)V"),
            &[(&title).into(), (&body).into(), JValue::Int(level)],
        )?;
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_evanscery_axon_Axon_woke<'caller>(_env: EnvUnowned<'caller>, _this: JObject<'caller>) {
    tauri::async_runtime::spawn(async {
        super::woke().await;
        release();
    });
}

/// Sets the alarm for the next scheduled task, or clears it.
pub fn wake_at(at: Option<i64>) {
    with_axon(|env, axon| {
        env.call_method(axon, jni_str!("wakeAt"), jni_sig!("(J)V"), &[JValue::Long(at.unwrap_or(-1))])?;
        Ok(())
    });
}

/// Lets the phone sleep again.
fn release() {
    with_axon(|env, axon| {
        env.call_method(axon, jni_str!("release"), jni_sig!("()V"), &[])?;
        Ok(())
    });
}

/// Whether alarms ring on the minute (Android 12 on asks the user).
pub fn exact_alarms() -> Option<bool> {
    with_axon(|env, axon| env.call_method(axon, jni_str!("exactAlarms"), jni_sig!("()Z"), &[])?.z())
}

/// Opens the system's page that allows alarms on the minute.
pub fn ask_exact_alarms() {
    with_axon(|env, axon| {
        env.call_method(axon, jni_str!("askExactAlarms"), jni_sig!("()V"), &[])?;
        Ok(())
    });
}

/// Whether the system lets the app work while the phone sleeps (no battery restriction).
pub fn unrestricted() -> Option<bool> {
    with_axon(|env, axon| env.call_method(axon, jni_str!("unrestricted"), jni_sig!("()Z"), &[])?.z())
}

/// Opens the system's question about lifting the battery restriction.
pub fn ask_unrestricted() {
    with_axon(|env, axon| {
        env.call_method(axon, jni_str!("askUnrestricted"), jni_sig!("()V"), &[])?;
        Ok(())
    });
}
