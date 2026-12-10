//! Links the OpenRig icon on Windows and records the build label (commit) for the About line.

use std::process::Command;

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=app.rc");
        println!("cargo:rerun-if-changed=assets/logo/app.ico");
        embed_resource::compile("app.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("linking the OpenRig Pedal Probe icon");
    }
    println!("cargo:rerun-if-changed=fw/build/probe.bin");
    println!("cargo:rerun-if-changed=.git/HEAD");
    let commit = Command::new("git")
        .args(["rev-parse", "--short=8", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "local".into());
    println!("cargo:rustc-env=PROBE_COMMIT={commit}");
}
