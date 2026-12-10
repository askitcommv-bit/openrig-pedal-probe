#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! OpenRig Pedal Probe (by askit.fun): maps an i.MX RT pedal's controls and flash layout by
//! running a small listen-only probe from the pedal's RAM, to help bring OpenRig to new pedals.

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

fn main() {
    if let Err(e) = openrig_core::run_app::<app::ProbeApp>(None) {
        eprintln!("OpenRig Pedal Probe failed to start: {e}");
    }
}
