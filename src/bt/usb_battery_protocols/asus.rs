//! ROG OMNI keyboards and Strix Go 2.4. Read requests and frame facts adapted
//! from HaloBattery 3c2a07260ee0946879dbf4851939506ee20ef72f (MIT).
//! Exact provenance and limits: THIRD_PARTY_PERIPHERALS.txt.
use super::super::usb_hid::{self, Collection, Handle};
use std::time::{Duration, Instant};

fn exchange(handle: &mut Handle, request: &[u8], deadline: Instant) -> Option<Vec<u8>> {
    if !handle.write(request, deadline) { return None; }
    for _ in 0..12 {
        let report = handle.read(deadline)?;
        if report.starts_with(&request[..3]) { return Some(report); }
        if Instant::now() >= deadline { break; }
    }
    None
}

fn unique<'a>(collections: &'a [Collection], page: u16, id: u8) -> Option<&'a Collection> {
    let mut found = collections.iter().filter(|c| c.interface == Some(2)
        && c.usage_page == page && c.usage == 1 && c.input_len == 64
        && c.output_len == 64 && c.supports_report(id, false) && c.supports_report(id, true));
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

fn keyboard_byte(pid: u16, speednova: bool) -> Option<usize> {
    if speednova { return (pid == 0x1c12).then_some(6); }
    match pid {
        0x1a85 | 0x1b42 | 0x1cf1 | 0x1c25 | 0x1ab0 | 0x1b7a => Some(6),
        0x1b06 => Some(11),
        _ => None,
    }
}

fn paired_keyboard(report: &[u8], speednova: bool) -> Option<usize> {
    if report.len() != 64 || !report.starts_with(&[1, 0xa0, 0]) { return None; }
    let mut field = None;
    for slot in report[5..].chunks_exact(4) {
        let pid = u16::from_le_bytes([slot[0], slot[1]]);
        if pid == 0 { break; }
        if let Some(current) = keyboard_byte(pid, speednova) {
            // Never assign one keyboard's battery to an ambiguous pair list.
            if field.replace(current).is_some() { return None; }
        }
    }
    field
}

fn parse_keyboard(report: &[u8], index: usize) -> Option<(u8, Option<bool>)> {
    if report.len() != 64 || !report.starts_with(&[2, 0x12, 1]) { return None; }
    let percent = *report.get(index)?;
    let charge = report[9] != 0;
    (percent <= 100 && (percent != 0 || charge)).then_some((percent, Some(charge)))
}

pub(super) fn read_keyboard(instance: &str) -> Option<(u8, Option<bool>)> {
    let id = instance.to_ascii_uppercase();
    let speednova = id.contains("VID_0B05&PID_1AD0\\");
    if !speednova && !id.contains("VID_0B05&PID_1ACE\\") { return None; }
    let cols = usb_hid::collections(instance);
    let deadline = Instant::now() + Duration::from_millis(1500);
    let mut control = unique(&cols, 0xff02, 1)?.open()?;
    let pairs = exchange(&mut control, &[1, 0xa0, 0, 0], deadline)?;
    let index = paired_keyboard(&pairs, speednova)?;
    let mut keyboard = unique(&cols, 0xff00, 2)?.open()?;
    let reply = exchange(&mut keyboard, &[2, 0x12, 1], deadline)?;
    parse_keyboard(&reply, index)
}

fn parse_headset(report: &[u8], wired: bool) -> Option<(u8, Option<bool>)> {
    if report.len() < 13 || report[0] != 0xff || report[1] != 0x1b { return None; }
    let mut mv = u16::from_le_bytes([report[11], report[12]]);
    if !(3000..=4500).contains(&mv) { return None; }
    let charging = if wired { Some(true) } else { match report[9] { 0x0a => Some(true), 3 => Some(false), _ => None } };
    if charging == Some(true) && mv < 4100 { mv = mv.saturating_sub(160); }
    // The source is a voltage estimate, not a reported percentage (≈ in UI).
    let percent = if mv >= 4096 { 100 } else if mv >= 3800 { 75 }
        else if mv >= 3700 { 50 } else if mv >= 3500 { 25 } else { 10 };
    Some((percent, charging))
}

pub(super) fn read_headset(instance: &str) -> Option<(u8, Option<bool>)> {
    let id = instance.to_ascii_uppercase();
    let wired = id.contains("VID_0B05&PID_18D7\\");
    if !wired && !id.contains("VID_0B05&PID_18D6\\") { return None; }
    let cols = usb_hid::collections(instance);
    let mut eligible = cols.iter().filter(|c| c.feature_len == 64 && c.supports_feature(0xff));
    let collection = eligible.next()?;
    if eligible.next().is_some() { return None; }
    let mut handle = collection.open()?;
    let deadline = Instant::now() + Duration::from_millis(900);
    let request = [0xff, 8, 0, 0xfd, 4, 0x12, 0xf1, 3, 0x52, 1];
    if !handle.set_feature(&request, deadline) { return None; }
    std::thread::sleep(Duration::from_millis(35));
    parse_headset(&handle.get_feature(0xff, deadline)?, wired)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rog_pair_list_selects_only_sourced_keyboard_and_refuses_ambiguity() {
        let mut pairs = [0; 64];
        pairs[..3].copy_from_slice(&[1, 0xa0, 0]);
        pairs[5..7].copy_from_slice(&0x1b06u16.to_le_bytes());
        assert_eq!(paired_keyboard(&pairs, false), Some(11));
        assert_eq!(paired_keyboard(&pairs, true), None);
        pairs[9..11].copy_from_slice(&0x1a85u16.to_le_bytes());
        assert_eq!(paired_keyboard(&pairs, false), None);
        assert_eq!(paired_keyboard(&pairs[..63], false), None);
    }

    #[test]
    fn rog_keyboard_checks_frame_and_does_not_read_falchion_gauge_as_percent() {
        let mut r = [0; 64];
        r[..3].copy_from_slice(&[2, 0x12, 1]); r[6] = 8; r[11] = 83;
        assert_eq!(parse_keyboard(&r, 11), Some((83, Some(false))));
        r[11] = 101; assert_eq!(parse_keyboard(&r, 11), None);
        r[11] = 0; assert_eq!(parse_keyboard(&r, 11), None);
        r[9] = 1; assert_eq!(parse_keyboard(&r, 11), Some((0, Some(true))));
        r[1] = 0xff; assert_eq!(parse_keyboard(&r, 11), None);
    }

    #[test]
    fn rog_headset_voltage_is_not_constant_byte_13_and_invalid_frames_are_unknown() {
        let mut r = [0; 64]; r[0] = 0xff; r[1] = 0x1b; r[9] = 3; r[13] = 64;
        r[11..13].copy_from_slice(&3831u16.to_le_bytes());
        assert_eq!(parse_headset(&r, false), Some((75, Some(false))));
        r[11..13].copy_from_slice(&3743u16.to_le_bytes());
        assert_eq!(parse_headset(&r, false), Some((50, Some(false))));
        r[9] = 10; r[11..13].copy_from_slice(&3897u16.to_le_bytes());
        assert_eq!(parse_headset(&r, false), Some((50, Some(true))));
        r[11..13].copy_from_slice(&0u16.to_le_bytes()); assert_eq!(parse_headset(&r, false), None);
        r[1] = 0xff; assert_eq!(parse_headset(&r, false), None);
    }
}
