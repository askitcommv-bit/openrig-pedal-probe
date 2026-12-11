//! Windows HID transport for the SDP loader: SetupDi enumeration, hid.dll caps, and
//! overlapped `WriteFile` / `ReadFile` with bounded waits (reports padded to the device's caps).

use super::{classify_usb_hint, merge_hint, parse_vid_pid_from_path, HidReports, UsbHint};
use crate::sdp::{SDP_PID, SDP_VID};
use anyhow::{bail, Result};
use std::ptr::{null, null_mut};
use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, SetupDiGetDeviceRegistryPropertyW, DIGCF_DEVICEINTERFACE,
    DIGCF_PRESENT, SPDRP_DEVICEDESC, SPDRP_FRIENDLYNAME, SP_DEVICE_INTERFACE_DATA,
    SP_DEVICE_INTERFACE_DETAIL_DATA_W, SP_DEVINFO_DATA,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid, HidD_GetPreparsedData,
    HidP_GetCaps, HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

/// Finds an NXP HID boot ROM device (`VID = 1FC9`): returns `(matching_path, other_nxp_pid)`.
fn scan_nxp_hid() -> (Option<Vec<u16>>, Option<u16>) {
    unsafe {
        let mut hid_guid: GUID = std::mem::zeroed();
        HidD_GetHidGuid(&mut hid_guid);

        let dev_info = SetupDiGetClassDevsW(
            &hid_guid,
            null(),
            null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if dev_info == INVALID_HANDLE_VALUE as isize {
            return (None, None);
        }

        let mut found = None;
        let mut other_pid = None;
        let mut idx: u32 = 0;
        loop {
            let mut if_data: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
            if_data.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
            if SetupDiEnumDeviceInterfaces(dev_info, null(), &hid_guid, idx, &mut if_data) == 0 {
                break;
            }
            idx += 1;

            let mut req_size: u32 = 0;
            SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &if_data,
                null_mut(),
                0,
                &mut req_size,
                null_mut(),
            );
            if req_size == 0 {
                continue;
            }

            let mut detail_buf = vec![0u8; req_size as usize];
            let detail = detail_buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &if_data,
                detail,
                req_size,
                null_mut(),
                null_mut(),
            ) == 0
            {
                continue;
            }

            let path_ptr = std::ptr::addr_of!((*detail).DevicePath) as *const u16;
            let mut path_len = 0usize;
            while *path_ptr.add(path_len) != 0 {
                path_len += 1;
            }
            let path: Vec<u16> =
                std::slice::from_raw_parts(path_ptr, path_len + 1).to_vec();

            // Query attributes with desired_access = 0 so we never contend with other openers
            let h = CreateFileW(
                path.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            );
            if h == INVALID_HANDLE_VALUE {
                continue;
            }
            let mut attrs: HIDD_ATTRIBUTES = std::mem::zeroed();
            attrs.Size = std::mem::size_of::<HIDD_ATTRIBUTES>() as u32;
            let ok = HidD_GetAttributes(h, &mut attrs) != 0;
            CloseHandle(h);

            if ok && attrs.VendorID == SDP_VID {
                if attrs.ProductID == SDP_PID {
                    found = Some(path);
                    break;
                } else if other_pid.is_none() {
                    other_pid = Some(attrs.ProductID);
                }
            }
        }

        SetupDiDestroyDeviceInfoList(dev_info);
        (found, other_pid)
    }
}

fn find_sdp_device_path() -> Option<Vec<u16>> {
    scan_nxp_hid().0
}

pub struct HidSdp {
    handle: HANDLE,
    ev_read: HANDLE,
    ev_write: HANDLE,
    in_len: usize,
    out_len: usize,
}

impl Drop for HidSdp {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.ev_read);
            CloseHandle(self.ev_write);
            CloseHandle(self.handle);
        }
    }
}

impl HidSdp {
    fn open(path: &[u16]) -> Result<Self> {
        unsafe {
            let handle = CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                null_mut(),
            );
            if handle == INVALID_HANDLE_VALUE {
                let err = GetLastError();
                bail!("Failed to open SDP HID device (Win32 error {err})");
            }

            let mut ppd: isize = 0;
            if HidD_GetPreparsedData(handle, &mut ppd) == 0 {
                CloseHandle(handle);
                bail!("HidD_GetPreparsedData failed on SDP device");
            }
            let mut caps: HIDP_CAPS = std::mem::zeroed();
            let st = HidP_GetCaps(ppd, &mut caps);
            HidD_FreePreparsedData(ppd);
            if st != HIDP_STATUS_SUCCESS {
                CloseHandle(handle);
                bail!("HidP_GetCaps failed on SDP device (0x{st:08X})");
            }

            let ev_read = CreateEventW(null(), 1, 0, null());
            let ev_write = CreateEventW(null(), 1, 0, null());
            if ev_read.is_null() || ev_write.is_null() {
                if !ev_read.is_null() {
                    CloseHandle(ev_read);
                }
                if !ev_write.is_null() {
                    CloseHandle(ev_write);
                }
                CloseHandle(handle);
                bail!("CreateEventW failed");
            }

            Ok(Self {
                handle,
                ev_read,
                ev_write,
                in_len: (caps.InputReportByteLength as usize).max(65),
                out_len: (caps.OutputReportByteLength as usize).max(1025),
            })
        }
    }

}

impl HidReports for HidSdp {
    fn write_report(&mut self, payload: &[u8]) -> Result<()> {
        let mut buf = vec![0u8; self.out_len];
        let n = payload.len().min(buf.len());
        buf[..n].copy_from_slice(&payload[..n]);

        unsafe {
            let mut ov: OVERLAPPED = std::mem::zeroed();
            ov.hEvent = self.ev_write;
            let mut written: u32 = 0;
            let ok = WriteFile(
                self.handle,
                buf.as_ptr(),
                buf.len() as u32,
                &mut written,
                &mut ov,
            );
            if ok == 0 {
                let err = GetLastError();
                if err != ERROR_IO_PENDING {
                    bail!("SDP HID write failed (Win32 error {err})");
                }
                let wait = WaitForSingleObject(self.ev_write, 2000);
                if wait != WAIT_OBJECT_0 {
                    CancelIoEx(self.handle, &ov);
                    let _ = WaitForSingleObject(self.ev_write, 100);
                    let _ = GetOverlappedResult(self.handle, &ov, &mut written, 0);
                    bail!("SDP HID write timeout");
                }
                if GetOverlappedResult(self.handle, &ov, &mut written, 1) == 0 {
                    bail!("SDP HID write GetOverlappedResult failed ({})", GetLastError());
                }
            }
        }
        Ok(())
    }

    fn read_report(&mut self, timeout_ms: u32) -> Result<Vec<u8>> {
        let mut buf = vec![0u8; self.in_len];
        unsafe {
            let mut ov: OVERLAPPED = std::mem::zeroed();
            ov.hEvent = self.ev_read;
            let mut read_bytes: u32 = 0;
            let ok = ReadFile(
                self.handle,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut read_bytes,
                &mut ov,
            );
            if ok == 0 {
                let err = GetLastError();
                if err != ERROR_IO_PENDING {
                    bail!("SDP HID read failed (Win32 error {err})");
                }
                let wait = WaitForSingleObject(self.ev_read, timeout_ms);
                if wait == WAIT_TIMEOUT {
                    CancelIoEx(self.handle, &ov);
                    let _ = WaitForSingleObject(self.ev_read, 100);
                    let _ = GetOverlappedResult(self.handle, &ov, &mut read_bytes, 0);
                    bail!("SDP HID read timeout");
                }
                if wait != WAIT_OBJECT_0 {
                    CancelIoEx(self.handle, &ov);
                    let _ = WaitForSingleObject(self.ev_read, 100);
                    bail!("SDP HID wait failed ({wait})");
                }
                if GetOverlappedResult(self.handle, &ov, &mut read_bytes, 1) == 0 {
                    bail!("SDP HID read GetOverlappedResult failed ({})", GetLastError());
                }
            }
            buf.truncate(read_bytes as usize);
        }
        Ok(buf)
    }
}

const GUID_DEVINTERFACE_USB_DEVICE: GUID = GUID {
    data1: 0xA5DC_BF10,
    data2: 0x6530,
    data3: 0x11D2,
    data4: [0x90, 0x1F, 0x00, 0xC0, 0x4F, 0xB9, 0x51, 0xED],
};

unsafe fn reg_string_prop(dev_info: isize, dev_data: &mut SP_DEVINFO_DATA, prop: u32) -> Option<String> {
    let mut buf = [0u8; 512];
    let mut needed: u32 = 0;
    let ok = SetupDiGetDeviceRegistryPropertyW(
        dev_info,
        dev_data,
        prop,
        null_mut(),
        buf.as_mut_ptr(),
        buf.len() as u32,
        &mut needed,
    );
    if ok == 0 || needed < 2 {
        return None;
    }
    let words_len = (needed as usize).min(buf.len()) / 2;
    let mut words = Vec::with_capacity(words_len);
    for chunk in buf[..words_len * 2].chunks_exact(2) {
        let w = u16::from_le_bytes([chunk[0], chunk[1]]);
        if w == 0 {
            break;
        }
        words.push(w);
    }
    let s = String::from_utf16_lossy(&words).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

/// Scans all present USB devices for relevant hints (other NXP boot ROMs, IK Multimedia, other MCU DFU).
fn scan_usb_hints() -> Option<UsbHint> {
    unsafe {
        let dev_info = SetupDiGetClassDevsW(
            &GUID_DEVINTERFACE_USB_DEVICE,
            null(),
            null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if dev_info == INVALID_HANDLE_VALUE as isize {
            return None;
        }
        let mut best: Option<UsbHint> = None;
        let mut idx: u32 = 0;
        loop {
            let mut if_data: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
            if_data.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
            if SetupDiEnumDeviceInterfaces(dev_info, null(), &GUID_DEVINTERFACE_USB_DEVICE, idx, &mut if_data) == 0 {
                break;
            }
            idx += 1;

            let mut req_size: u32 = 0;
            SetupDiGetDeviceInterfaceDetailW(dev_info, &if_data, null_mut(), 0, &mut req_size, null_mut());
            if req_size == 0 {
                continue;
            }
            let mut detail_buf = vec![0u8; req_size as usize];
            let detail = detail_buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            let mut dev_data: SP_DEVINFO_DATA = std::mem::zeroed();
            dev_data.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(dev_info, &if_data, detail, req_size, null_mut(), &mut dev_data) == 0 {
                continue;
            }
            let path_ptr = std::ptr::addr_of!((*detail).DevicePath) as *const u16;
            let mut path_len = 0usize;
            while *path_ptr.add(path_len) != 0 {
                path_len += 1;
            }
            let path = String::from_utf16_lossy(std::slice::from_raw_parts(path_ptr, path_len));
            if let Some((vid, pid)) = parse_vid_pid_from_path(&path) {
                if classify_usb_hint(vid, pid, String::new()).is_some() {
                    let product = reg_string_prop(dev_info, &mut dev_data, SPDRP_FRIENDLYNAME)
                        .or_else(|| reg_string_prop(dev_info, &mut dev_data, SPDRP_DEVICEDESC))
                        .unwrap_or_default();
                    if let Some(h) = classify_usb_hint(vid, pid, product) {
                        merge_hint(&mut best, h);
                    }
                }
            }
        }
        SetupDiDestroyDeviceInfoList(dev_info);
        best
    }
}

/// Whether an i.MX RT106x chip in serial-downloader mode is plugged in.
pub fn is_present() -> bool {
    find_sdp_device_path().is_some()
}

/// Returns another relevant USB device (non-RT106x NXP boot ROM, IK Multimedia device, or
/// non-NXP MCU bootloader) when no i.MX RT106x SDP loader is attached.
pub fn usb_hint() -> Option<UsbHint> {
    let (rt106x, other_nxp) = scan_nxp_hid();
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
    find_sdp_device_path().map(|path| HidSdp::open(&path))
}
