#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
fn main() {
    if let Err(e) = openrig_pedal_probe::run_desktop() {
        eprintln!("OpenRig Pedal Probe failed to start: {e}");
    }
}

#[cfg(target_os = "android")]
fn main() {}
