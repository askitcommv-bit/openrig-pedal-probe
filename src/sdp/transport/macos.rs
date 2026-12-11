//! macOS HID transport for the SDP loader over IOKit's `IOHIDDevice`.
//!
//! Matching is limited to NXP VID 1FC9, so no keyboard or mouse is ever touched (those are what
//! macOS guards behind Input Monitoring; a vendor-page HID device needs no prompt).
//! Output reports go out synchronously with `IOHIDDeviceSetReport` (report ID first, as on the
//! other platforms). Input reports arrive through a callback on the run loop of the thread that
//! opened the device; `read_report` runs that run loop until one arrives or the timeout passes.

#![allow(non_upper_case_globals, non_snake_case)]

use super::{classify_usb_hint, merge_hint, HidReports, UsbHint};
use crate::sdp::{SDP_PID, SDP_VID};
use anyhow::{anyhow, bail, Result};
use std::collections::VecDeque;
use std::ffi::{c_char, c_void};
use std::time::{Duration, Instant};

type CFTypeRef = *const c_void;
type CFAllocatorRef = *const c_void;
type CFStringRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFSetRef = *const c_void;
type CFRunLoopRef = *const c_void;
type CFIndex = isize;
type IOHIDManagerRef = *mut c_void;
type IOHIDDeviceRef = *mut c_void;
type IOReturn = i32;

const kCFNumberSInt32Type: CFIndex = 3;
const kCFStringEncodingUTF8: u32 = 0x0800_0100;
const kIOHIDOptionsTypeNone: u32 = 0;
const kIOHIDReportTypeOutput: u32 = 1;
const kCFRunLoopRunFinished: i32 = 1;
/// Room for the largest SDP input report (65 bytes) with margin.
const INPUT_BUFFER_BYTES: usize = 1088;

type IOHIDReportCallback = unsafe extern "C" fn(
    context: *mut c_void,
    result: IOReturn,
    sender: *mut c_void,
    report_type: u32,
    report_id: u32,
    report: *mut u8,
    report_length: CFIndex,
);

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    static kCFRunLoopDefaultMode: CFStringRef;
    fn CFStringCreateWithCString(alloc: CFAllocatorRef, s: *const c_char, encoding: u32) -> CFStringRef;
    fn CFStringGetCString(the_string: CFStringRef, buffer: *mut c_char, buffer_size: CFIndex, encoding: u32) -> u8;
    fn CFNumberCreate(alloc: CFAllocatorRef, number_type: CFIndex, value: *const c_void) -> CFTypeRef;
    fn CFNumberGetValue(number: CFTypeRef, number_type: CFIndex, value_ptr: *mut c_void) -> u8;
    fn CFDictionaryCreate(
        alloc: CFAllocatorRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        count: CFIndex,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
    fn CFSetGetCount(set: CFSetRef) -> CFIndex;
    fn CFSetGetValues(set: CFSetRef, values: *mut CFTypeRef);
    fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    fn CFRelease(cf: CFTypeRef);
    fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    fn CFRunLoopRunInMode(mode: CFStringRef, seconds: f64, return_after_source_handled: u8) -> i32;
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOHIDManagerCreate(alloc: CFAllocatorRef, options: u32) -> IOHIDManagerRef;
    fn IOHIDManagerSetDeviceMatching(manager: IOHIDManagerRef, matching: CFDictionaryRef);
    fn IOHIDManagerCopyDevices(manager: IOHIDManagerRef) -> CFSetRef;
    fn IOHIDDeviceGetProperty(device: IOHIDDeviceRef, key: CFStringRef) -> CFTypeRef;
    fn IOHIDDeviceOpen(device: IOHIDDeviceRef, options: u32) -> IOReturn;
    fn IOHIDDeviceClose(device: IOHIDDeviceRef, options: u32) -> IOReturn;
    fn IOHIDDeviceSetReport(
        device: IOHIDDeviceRef,
        report_type: u32,
        report_id: CFIndex,
        report: *const u8,
        report_length: CFIndex,
    ) -> IOReturn;
    fn IOHIDDeviceRegisterInputReportCallback(
        device: IOHIDDeviceRef,
        report: *mut u8,
        report_length: CFIndex,
        callback: Option<IOHIDReportCallback>,
        context: *mut c_void,
    );
    fn IOHIDDeviceScheduleWithRunLoop(device: IOHIDDeviceRef, run_loop: CFRunLoopRef, mode: CFStringRef);
    fn IOHIDDeviceUnscheduleFromRunLoop(device: IOHIDDeviceRef, run_loop: CFRunLoopRef, mode: CFStringRef);
    fn IOServiceMatching(name: *const c_char) -> CFDictionaryRef;
    fn IOServiceGetMatchingServices(main_port: u32, matching: CFDictionaryRef, existing: *mut u32) -> IOReturn;
    fn IOIteratorNext(iterator: u32) -> u32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: CFStringRef,
        allocator: CFAllocatorRef,
        options: u32,
    ) -> CFTypeRef;
    fn IOObjectRelease(object: u32) -> IOReturn;
}

/// Owns one Core Foundation reference.
struct Cf(CFTypeRef);

impl Drop for Cf {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: we hold exactly one reference to this object.
            unsafe { CFRelease(self.0) };
        }
    }
}

fn cf_string(s: &str) -> Cf {
    let c = std::ffi::CString::new(s).expect("no NUL in key");
    // SAFETY: NUL-terminated UTF-8 input; result owned by `Cf`.
    Cf(unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), kCFStringEncodingUTF8) })
}

fn cf_i32(v: i32) -> Cf {
    // SAFETY: reads one i32 from `v`; result owned by `Cf`.
    Cf(unsafe { CFNumberCreate(std::ptr::null(), kCFNumberSInt32Type, (&v as *const i32).cast()) })
}

/// Scans all present NXP HID devices (`VID = 1FC9`): returns `(rt106x_device, other_nxp_pid)`.
fn scan_nxp_devices() -> (Option<Cf>, Option<u16>) {
    // SAFETY: Core Foundation / IOKit calls on objects created and released here; any returned
    // device is retained before the set holding it is released.
    unsafe {
        let manager = Cf(IOHIDManagerCreate(std::ptr::null(), kIOHIDOptionsTypeNone) as CFTypeRef);
        if manager.0.is_null() {
            return (None, None);
        }
        let k_vid = cf_string("VendorID");
        let v_vid = cf_i32(SDP_VID as i32);
        let keys = [k_vid.0];
        let values = [v_vid.0];
        let matching = Cf(CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            &kCFTypeDictionaryKeyCallBacks as *const c_void,
            &kCFTypeDictionaryValueCallBacks as *const c_void,
        ));
        IOHIDManagerSetDeviceMatching(manager.0 as IOHIDManagerRef, matching.0);
        let set = Cf(IOHIDManagerCopyDevices(manager.0 as IOHIDManagerRef));
        if set.0.is_null() || CFSetGetCount(set.0) < 1 {
            return (None, None);
        }
        let count = CFSetGetCount(set.0) as usize;
        let mut devices = vec![std::ptr::null(); count];
        CFSetGetValues(set.0, devices.as_mut_ptr());

        let k_pid = cf_string("ProductID");
        let mut found = None;
        let mut other_pid = None;
        for &d in &devices {
            if d.is_null() {
                continue;
            }
            let prop = IOHIDDeviceGetProperty(d as IOHIDDeviceRef, k_pid.0);
            if prop.is_null() {
                continue;
            }
            let mut pid_val: i32 = 0;
            if CFNumberGetValue(prop, kCFNumberSInt32Type, (&mut pid_val as *mut i32).cast()) == 0 {
                continue;
            }
            let pid = pid_val as u16;
            if pid == SDP_PID {
                found = Some(Cf(CFRetain(d)));
                break;
            } else if other_pid.is_none() {
                other_pid = Some(pid);
            }
        }
        (found, other_pid)
    }
}

/// Scans IORegistry `IOUSBHostDevice` entries for relevant non-RT106x USB hints.
fn scan_usb_hints() -> Option<UsbHint> {
    unsafe {
        let class_name = std::ffi::CString::new("IOUSBHostDevice").expect("no NUL");
        let matching = IOServiceMatching(class_name.as_ptr());
        if matching.is_null() {
            return None;
        }
        let mut iter: u32 = 0;
        // `IOServiceGetMatchingServices` consumes one reference to `matching`.
        if IOServiceGetMatchingServices(0, matching, &mut iter) != 0 || iter == 0 {
            return None;
        }
        let k_vid = cf_string("idVendor");
        let k_pid = cf_string("idProduct");
        let k_prod = cf_string("USB Product Name");
        let mut best: Option<UsbHint> = None;
        loop {
            let entry = IOIteratorNext(iter);
            if entry == 0 {
                break;
            }
            let p_vid = Cf(IORegistryEntryCreateCFProperty(entry, k_vid.0, std::ptr::null(), 0));
            let p_pid = Cf(IORegistryEntryCreateCFProperty(entry, k_pid.0, std::ptr::null(), 0));
            let mut vid_val: i32 = 0;
            let mut pid_val: i32 = 0;
            let has_ids = !p_vid.0.is_null()
                && !p_pid.0.is_null()
                && CFNumberGetValue(p_vid.0, kCFNumberSInt32Type, (&mut vid_val as *mut i32).cast()) != 0
                && CFNumberGetValue(p_pid.0, kCFNumberSInt32Type, (&mut pid_val as *mut i32).cast()) != 0;
            if has_ids {
                let (vid, pid) = (vid_val as u16, pid_val as u16);
                if classify_usb_hint(vid, pid, String::new()).is_some() {
                    let p_name = Cf(IORegistryEntryCreateCFProperty(entry, k_prod.0, std::ptr::null(), 0));
                    let mut name = String::new();
                    if !p_name.0.is_null() {
                        let mut buf = [0u8; 256];
                        if CFStringGetCString(p_name.0, buf.as_mut_ptr().cast::<c_char>(), buf.len() as CFIndex, kCFStringEncodingUTF8) != 0 {
                            if let Ok(cstr) = std::ffi::CStr::from_bytes_until_nul(&buf) {
                                name = cstr.to_string_lossy().into_owned();
                            }
                        }
                    }
                    if let Some(h) = classify_usb_hint(vid, pid, name) {
                        merge_hint(&mut best, h);
                    }
                }
            }
            IOObjectRelease(entry);
        }
        IOObjectRelease(iter);
        best
    }
}

/// Whether a supported i.MX RT106x chip in SDP loader mode is plugged in.
pub fn is_present() -> bool {
    scan_nxp_devices().0.is_some()
}

/// Returns another relevant USB device (non-RT106x NXP boot ROM, IK Multimedia device, or
/// non-NXP MCU bootloader) when no i.MX RT106x SDP loader is attached.
pub fn usb_hint() -> Option<UsbHint> {
    let (rt106x, other_nxp) = scan_nxp_devices();
    if rt106x.is_some() {
        return None;
    }
    let mut best = scan_usb_hints();
    if let Some(pid) = other_nxp {
        if let Some(h) = classify_usb_hint(SDP_VID, pid, String::new()) {
            merge_hint(&mut best, h);
        }
    }
    best
}

/// `None` while no loader is plugged in; otherwise the result of opening it.
pub fn open() -> Option<Result<HidSdp>> {
    scan_nxp_devices().0.map(HidSdp::open)
}

/// Input reports collected by the IOKit callback until `read_report` takes them.
struct Inbox {
    reports: VecDeque<Vec<u8>>,
    buffer: Vec<u8>,
}

unsafe extern "C" fn on_input_report(
    context: *mut c_void,
    result: IOReturn,
    _sender: *mut c_void,
    _report_type: u32,
    _report_id: u32,
    report: *mut u8,
    report_length: CFIndex,
) {
    if result != 0 || report.is_null() || report_length <= 0 {
        return;
    }
    let inbox = &mut *(context as *mut Inbox);
    inbox.reports.push_back(std::slice::from_raw_parts(report, report_length as usize).to_vec());
}

/// An opened SDP loader. Must stay on the thread that opened it (its run loop delivers input).
pub struct HidSdp {
    device: Cf,
    run_loop: CFRunLoopRef,
    /// Boxed so the callback's context pointer stays put.
    inbox: Box<Inbox>,
}

impl HidSdp {
    fn open(device: Cf) -> Result<Self> {
        let dev = device.0 as IOHIDDeviceRef;
        // SAFETY: `dev` is retained by `device`; the callback context and buffer live in the
        // boxed inbox, which outlives the registration (cleared in `Drop` before it is freed).
        unsafe {
            let status = IOHIDDeviceOpen(dev, kIOHIDOptionsTypeNone);
            if status != 0 {
                bail!("Failed to open SDP HID device (IOKit error 0x{:08X})", status as u32);
            }
            let mut inbox = Box::new(Inbox { reports: VecDeque::new(), buffer: vec![0u8; INPUT_BUFFER_BYTES] });
            let run_loop = CFRunLoopGetCurrent();
            let ctx = (&mut *inbox as *mut Inbox).cast::<c_void>();
            let buf = inbox.buffer.as_mut_ptr();
            IOHIDDeviceRegisterInputReportCallback(dev, buf, INPUT_BUFFER_BYTES as CFIndex, Some(on_input_report), ctx);
            IOHIDDeviceScheduleWithRunLoop(dev, run_loop, kCFRunLoopDefaultMode);
            Ok(Self { device, run_loop, inbox })
        }
    }

    fn dev(&self) -> IOHIDDeviceRef {
        self.device.0 as IOHIDDeviceRef
    }
}

impl Drop for HidSdp {
    fn drop(&mut self) {
        // SAFETY: undoes `open` in reverse order on the same thread.
        unsafe {
            IOHIDDeviceRegisterInputReportCallback(
                self.dev(),
                self.inbox.buffer.as_mut_ptr(),
                INPUT_BUFFER_BYTES as CFIndex,
                None,
                std::ptr::null_mut(),
            );
            IOHIDDeviceUnscheduleFromRunLoop(self.dev(), self.run_loop, kCFRunLoopDefaultMode);
            IOHIDDeviceClose(self.dev(), kIOHIDOptionsTypeNone);
        }
    }
}

impl HidReports for HidSdp {
    fn write_report(&mut self, payload: &[u8]) -> Result<()> {
        let Some(&report_id) = payload.first() else { bail!("empty SDP report") };
        // SAFETY: `payload` is valid for its length; the call copies it synchronously.
        let status = unsafe {
            IOHIDDeviceSetReport(
                self.dev(),
                kIOHIDReportTypeOutput,
                report_id as CFIndex,
                payload.as_ptr(),
                payload.len() as CFIndex,
            )
        };
        if status != 0 {
            bail!("SDP HID write failed (IOKit error 0x{:08X})", status as u32);
        }
        Ok(())
    }

    fn read_report(&mut self, timeout_ms: u32) -> Result<Vec<u8>> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
        loop {
            if let Some(r) = self.inbox.reports.pop_front() {
                return Ok(r);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(anyhow!("SDP HID read timeout"));
            }
            // SAFETY: runs this thread's run loop, where the device's input source is scheduled.
            let why = unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, left.as_secs_f64(), 1) };
            if why == kCFRunLoopRunFinished {
                // No source on this run loop (device gone): don't spin.
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}
