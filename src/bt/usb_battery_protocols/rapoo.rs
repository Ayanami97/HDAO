//! Passive Rapoo vendor status reports; never reads pointer/keyboard input.
//! Frame facts: HaloBattery 3c2a07260ee0946879dbf4851939506ee20ef72f (MIT).
use super::super::usb_hid;
use std::time::{Duration, Instant};

fn parse(report: &[u8], old: bool) -> Option<(u8, Option<bool>)> {
    let (state, percent) = if old {
        if !(7..=64).contains(&report.len()) || !report.starts_with(&[0xbb, 0xb0])
            || report[4] != 3 || report[7..].iter().any(|b| *b != 0) { return None; }
        (report[5], report[6])
    } else {
        if report.len() < 9 || !(report[0] == 7 || report.starts_with(&[0xbd, 1])) { return None; }
        (report[7], report[8])
    };
    (matches!(state, 1 | 2) && percent <= 100).then_some((percent, Some(state == 2)))
}

pub(super) fn read(instance: &str, old: bool) -> Option<(u8, Option<bool>)> {
    let hardware = instance.to_ascii_uppercase();
    let pid = hardware.split("VID_24AE&PID_").nth(1)?.split('\\').next()?;
    if if old { pid != "185A" } else { !["1413", "4613", "4824", "1924", "14A9"].contains(&pid) } { return None; }
    let mut cols = usb_hid::collections(instance);
    cols.retain(|c| c.usage_page == 0xff00 && matches!(c.usage, 2 | 14)
        && (!old || c.interface == Some(1)) && (9..=64).contains(&c.input_len));
    // Old report's payload may be seven bytes on a seven-byte descriptor.
    if old && cols.is_empty() {
        cols = usb_hid::collections(instance).into_iter().filter(|c| c.usage_page == 0xff00
            && matches!(c.usage, 2 | 14) && c.interface == Some(1) && c.input_len == 7).collect();
    }
    cols.sort_by_key(|c| c.usage);
    for collection in cols.iter().take(2) {
        let Some(mut handle) = collection.open_read_only() else { continue; };
        let deadline = Instant::now() + Duration::from_secs(4);
        for _ in 0..32 {
            if Instant::now() >= deadline { break; }
            let Some(report) = handle.read(deadline) else { break; };
            if let Some(value) = parse(&report, old) { return Some(value); }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rapoo_captured_vt9pro_and_gen2_reports_stay_separate() {
        let old = [0xbb, 0xb0, 0x42, 0x20, 3, 1, 100];
        let new = [7, 2, 1, 0xd0, 7, 0xd0, 7, 1, 84, 0, 1, 1, 1];
        assert_eq!(parse(&old, true), Some((100, Some(false))));
        assert_eq!(parse(&new, false), Some((84, Some(false))));
        assert_eq!(parse(&old, false), None); assert_eq!(parse(&new, true), None);
        let mut padded = old.to_vec(); padded.resize(64, 0);
        assert_eq!(parse(&padded, true), Some((100, Some(false))));
        padded[63] = 1; assert_eq!(parse(&padded, true), None);
    }
    #[test]
    fn rapoo_does_not_clamp_errors_or_unknown_state_into_battery() {
        let mut r = [0xbd, 1, 0, 7, 0, 0x46, 0, 2, 0];
        assert_eq!(parse(&r, false), Some((0, Some(true))));
        r[8] = 101; assert_eq!(parse(&r, false), None);
        r[8] = 100; r[7] = 0; assert_eq!(parse(&r, false), None);
        assert_eq!(parse(&r[..8], false), None);
    }
}
