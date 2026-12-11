//! OpenRig Pedal Probe (by askit.fun): maps an i.MX RT pedal's controls and flash layout by
//! running a small listen-only probe from the pedal's RAM, to help bring OpenRig to new pedals.
//!
//! Desktop binaries (`main.rs`) call [`run_desktop`]; on Android, `core/packaging/android/build-apk.ps1`
//! links this crate as `libopenrig_pedal_probe.so` and `OpenRigActivity` enters at [`android_main`].

mod abi;
mod analysis;
mod app;
mod demo;
mod flash;
mod flow;
mod pads;
mod profile;
mod report;
mod sdp;
mod view;
mod worker;

/// Runs OpenRig Pedal Probe in a desktop window (Windows, macOS, Linux).
#[cfg(not(target_os = "android"))]
pub fn run_desktop() -> eframe::Result {
    openrig_core::run_app::<app::ProbeApp>(None)
}

/// Android entry point (`OpenRigActivity` / `android-activity` calls this on the native thread).
#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: openrig_core::android::AndroidApp) {
    // SAFETY: `AndroidApp` holds a valid JNI `Activity` reference while `android_main` runs.
    let _ = unsafe { openrig_usb::android::set_activity(app.activity_as_ptr()) };
    let _ = openrig_core::run_app_android::<app::ProbeApp>(app);
}
