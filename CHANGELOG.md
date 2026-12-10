# Changelog

## v0.1.0 (not released yet)

First version: maps an i.MX RT pedal from RAM, read only.

- **Boot mode check**: finds the pedal in the boot ROM's serial downloader and checks that secure boot is open.
- **Quiet listen**: records what the pedal does on its own (pin levels at rest, signals from other chips), so later steps show only what you change. A stray touch is flagged and never hides a control.
- **The screen**: asks what the screen shows while the pedal's own software is off, a first clue to how it is driven.
- **First press**: one footswitch press checks the whole chain, against where it was reported.
- **Every control**: press or turn one control at a time; the app shows what moved ("was that you? which control?") with the pad, the GPIO bit or ADC input, and whether it looks like a clean switch, a bouncing contact, a knob, serial data or a clock.
- **Flash layout**: chip ID, size, status registers, boot header, boot images and their sizes, and which 64 KB blocks are in use. The contents are never copied to the computer.
- **Report**: Markdown and JSON with findings only, to attach to the GitHub issue.
- **ToneX One reference mode**: runs the same steps on a pedal OpenRig already knows and checks the probe finds every control where OpenRig's firmware reads it.
