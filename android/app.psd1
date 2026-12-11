# What core/packaging/android/build-apk.ps1 builds for OpenRig Pedal Probe. Paths are relative to
# pedal-probe/.
@{
    Name           = "OpenRig Pedal Probe"
    # dist/android/OpenRig-Pedal-Probe-v<version>-android.<N>.apk (core's updater looks for it on GitHub).
    DistName       = "OpenRig-Pedal-Probe"
    DistFolder     = "android"
    Package        = "fun.askit.openrig.pedalprobe"
    Crate          = "openrig-pedal-probe"
    LibName        = "openrig_pedal_probe"
    # Android 8.0: USB host HID transfers and OpenGL ES 3.
    MinSdk         = 26
    TargetSdk      = 35
    Workspace      = "."
    # Parent workspace holds both pedal-probe/ and sibling core/, so remap both cleanly.
    RemapRoot      = ".."
    Abis           = @("arm64-v8a")
    # OpenRig's Java helpers driven over JNI: activity/window/prompt/files/updater (openrig-core)
    # and Android USB host API (openrig-usb).
    Java           = @("../core/crates/openrig-core/android/java", "../core/crates/openrig-usb/android/java")
    Res            = "android/res"
    Manifest       = "android/AndroidManifest.xml"
    LaunchActivity = "fun.askit.openrig.core.OpenRigActivity"
}
