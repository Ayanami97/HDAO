//! AULA L5 Ultra receiver: only connection, identity and device-info queries.
//! Independently implemented from the vendor web driver's protocol facts.
//! See THIRD_PARTY_PERIPHERALS.txt for source URLs and verification details.
use super::super::usb_hid::{self, Handle};
use std::time::{Duration, Instant};

// Verified directional HID value capabilities on FFA8:0002. WebHID sendReport
// uses 0B; the receiver returns input report 0A on the same collection.
const REPORT_ID: u8 = 0x0a;
const OUTPUT_REPORT_ID: u8 = 0x0b;

fn exchange(handle: &mut Handle, command: u8, deadline: Instant) -> Option<Vec<u8>> {
    if !handle.write(&[OUTPUT_REPORT_ID, command, 0], deadline) {
        return None;
    }
    for _ in 0..32 {
        let report = handle.read(deadline)?;
        #[cfg(test)]
        {
            println!("AULA vendor header={:02X?} bytes={}", &report[..report.len().min(4)], report.len());
            if report.get(1)==Some(&0x81) { println!("AULA charge/level/full={:?}",report.get(17..20)); }
            if report.get(1)==Some(&0xa0) { println!("AULA paired VID/PID={:02X?}",report.get(4..8)); }
            if report.get(1)==Some(&0xd0) { println!("AULA connected={:?}",report.get(4)); }
        }
        // Read only this vendor collection; Windows prefixes the WebHID payload
        // with its report ID. Unrelated vendor events cannot satisfy a query.
        if report.first() == Some(&REPORT_ID) && report.get(1) == Some(&command) {
            return Some(report);
        }
        if Instant::now() >= deadline { break; }
    }
    None
}

fn connected(report: &[u8]) -> bool {
    report.len() >= 5 && report[..2] == [REPORT_ID, 0xd0]
        && report[3] == 0 && report[4] == 1
}

fn is_l5_ultra(report: &[u8]) -> bool {
    report.len() >= 8 && report[..2] == [REPORT_ID,0xa0] && report[3] == 0
        && report[4..8] == [0xa6,0x38,0x0c,0x2f]
}

fn parse_info(report: &[u8]) -> Option<(u8, Option<bool>)> {
    // Header = report ID, command, payload length, success. Device info payload
    // offsets 13/14/15 = charging/percent/full (vendor parseDevInfoData).
    if report.len() < 22 || report[..2] != [REPORT_ID, 0x81] || report[3] != 0
        || report[2] < 18 || usize::from(report[2]) + 4 > report.len()
        || report[17] > 1 || report[18] > 100 || report[19] > 1 {
        return None;
    }
    Some((report[18], Some(report[17] == 1)))
}

fn parse_status(report: &[u8]) -> Option<(u8,Option<bool>)> {
    // DevStateReport / batteryChange. All indexes count the HID report ID.
    if report.len()!=64 || report[..2]!=[REPORT_ID,0x80] || report[3]!=4
        || report[4]>100 || report[5]>1 || report[6]>1 {return None;}
    Some((report[4],Some(report[6]==1)))
}

fn passive(collection:&usb_hid::Collection)->Option<(u8,Option<bool>)> {
    let mut handle=collection.open_read_only()?;
    let deadline=Instant::now()+Duration::from_secs(3);
    for _ in 0..32 {
        if Instant::now()>=deadline {break;}
        let report=handle.read(deadline)?;
        if let Some(battery)=parse_status(&report) {return Some(battery);}
    }
    None
}

pub(super) fn read(instance: &str) -> Option<(u8, Option<bool>)> {
    if !instance.to_ascii_uppercase().contains("VID_38A6&PID_2F1A\\") { return None; }
    let collections=usb_hid::collections(instance);
    let mut candidates=collections.iter().filter(|c| c.usage_page==0xffa8 && c.usage==2
        && (22..=65).contains(&c.input_len) && (3..=65).contains(&c.output_len)
        && c.supports_report(OUTPUT_REPORT_ID, true) && c.supports_report(REPORT_ID, false));
    let collection=candidates.next()?;
    if candidates.next().is_some() { return None; }
    let Some(mut handle)=collection.open() else {
        #[cfg(test)] println!("AULA open vendor collection failed: {:?}", windows::core::Error::from_win32());
        return None;
    };
    let deadline=Instant::now()+Duration::from_secs(3);
    let connection=exchange(&mut handle,0xd0,deadline)?;
    if !connected(&connection) { return None; }
    // 2F1A is shared by a receiver family. Confirm the paired mouse model
    // through DevGetMouseConfigExt before labeling its sample as L5 Ultra.
    if !is_l5_ultra(&exchange(&mut handle,0xa0,deadline)?) { return None; }
    let reading=exchange(&mut handle,0x81,deadline).and_then(|report|parse_info(&report));
    if reading.is_some() { return reading; }
    // Passive battery events may only be used after the paired mouse identity
    // has been checked; 2F1A alone does not identify the mouse model.
    drop(handle);
    passive(collection)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aula_info_rejects_wrong_command_truncation_invalid_percentage_and_flags() {
        let mut report=[0;65];report[..4].copy_from_slice(&[REPORT_ID,0x81,18,0]);
        report[18]=83;
        assert_eq!(parse_info(&report),Some((83,Some(false))));
        report[17]=1;assert_eq!(parse_info(&report),Some((83,Some(true))));
        report[18]=0;assert_eq!(parse_info(&report),Some((0,Some(true))));
        report[18]=101;assert_eq!(parse_info(&report),None);
        report[18]=100;report[17]=2;assert_eq!(parse_info(&report),None);
        report[17]=0;report[1]=0x80;assert_eq!(parse_info(&report),None);
        report[1]=0x81;assert_eq!(parse_info(&report[..21]),None);
        report[3]=1;assert_eq!(parse_info(&report),None);
        assert!(connected(&[REPORT_ID,0xd0,1,0,1]));
        assert!(!connected(&[REPORT_ID,0xd0,1,0,0]));
        assert!(!connected(&[REPORT_ID,0xd0,1,1,1]));
        assert!(is_l5_ultra(&[REPORT_ID,0xa0,4,0,0xa6,0x38,0x0c,0x2f]));
        assert!(!is_l5_ultra(&[REPORT_ID,0xa0,4,0,0xa6,0x38,0x08,0x2f]));
    }

    #[test]
    fn aula_observed_l5_ultra_reply_uses_distinct_input_and_output_ids() {
        // Successful physical-device capture on 2026-11-27: 64-byte input,
        // payload length 47, charging=false, battery=46, full=false.
        let mut report=[0;64];
        report[..4].copy_from_slice(&[0x0a,0x81,47,0]);
        report[18]=46;
        assert_eq!(OUTPUT_REPORT_ID,0x0b);
        assert_eq!(parse_info(&report),Some((46,Some(false))));
        report[0]=OUTPUT_REPORT_ID;
        assert_eq!(parse_info(&report),None);
    }

    #[test]
    fn aula_passive_accepts_only_battery_status_not_other_vendor_events() {
        let mut r=[0;64];r[..7].copy_from_slice(&[REPORT_ID,0x80,4,4,72,0,0]);
        assert_eq!(parse_status(&r),Some((72,Some(false))));
        r[3]=1;assert_eq!(parse_status(&r),None);
        r[3]=4;r[4]=255;assert_eq!(parse_status(&r),None);
        r[4]=0;r[6]=1;assert_eq!(parse_status(&r),Some((0,Some(true))));
        assert_eq!(parse_status(&r[..63]),None);
    }

    #[test]
    #[ignore = "Requires the user's AULA L5 Ultra receiver; read-only battery queries"]
    fn aula_live_battery_read_only() {
        let instance=crate::bt::receivers::present_usb_instances().unwrap().into_iter()
            .find(|id|id.to_ascii_uppercase().starts_with(r"USB\VID_38A6&PID_2F1A\"))
            .expect("AULA L5 Ultra receiver must be connected");
        for c in usb_hid::collections(&instance) {
            if c.usage_page!=0xffa8 || c.usage!=2 {continue;}
            println!("vendor collection {:04X}:{:04X} interface={:?} input={} output={} feature={} report0A in={} out={}",
                c.usage_page,c.usage,c.interface,c.input_len,c.output_len,c.feature_len,
                c.supports_report(REPORT_ID,false),c.supports_report(REPORT_ID,true));
            assert!(c.supports_report(0x0a,false));
            assert!(c.supports_report(0x0b,true));
            assert!(!c.supports_report(0x0a,true));
            assert!(!c.supports_report(0x0b,false));
        }
        let reading=read(&instance);
        println!("AULA L5 Ultra battery = {reading:?}");
        assert!(reading.is_some(),"Mouse must be awake; only documented D0/A0/81 read queries are sent");
    }
}
