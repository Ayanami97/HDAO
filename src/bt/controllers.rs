//! The documented XInput battery API returns ordinal levels, not percentages.
//! Slot rows are explicitly named as routes and never merged with a BT device
//! by name/VID/PID. No input polling, rumble, or device configuration is used.
use super::{Device, DeviceKind};
use windows::Win32::UI::Input::XboxController::*;

fn battery_status(kind: BATTERY_TYPE, level: BATTERY_LEVEL) -> Option<&'static str> {
    match kind {
        BATTERY_TYPE_DISCONNECTED => None,
        BATTERY_TYPE_WIRED => Some("USB 供电"),
        BATTERY_TYPE_ALKALINE | BATTERY_TYPE_NIMH => Some(match level {
            BATTERY_LEVEL_EMPTY => "电量耗尽",
            BATTERY_LEVEL_LOW => "电量低",
            BATTERY_LEVEL_MEDIUM => "电量中等",
            BATTERY_LEVEL_FULL => "电量充足",
            _ => "电量未知",
        }),
        _ => Some("电量未知"),
    }
}

pub(super) fn snapshot() -> Vec<Device> {
    (0..XUSER_MAX_COUNT).filter_map(|slot| {
        let mut report = XINPUT_BATTERY_INFORMATION::default();
        if unsafe { XInputGetBatteryInformation(slot, BATTERY_DEVTYPE_GAMEPAD, &mut report) } != 0 { return None; }
        let status = battery_status(report.BatteryType, report.BatteryLevel)?;
        Some(Device {
            id: format!("xinput-slot:{slot}"),
            name: format!("Xbox / XInput 手柄 {}", slot + 1),
            kind: DeviceKind::Gamepad,
            battery_status: Some(status),
            ..Default::default()
        })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn xbox_ordinal_and_unknown_states_never_become_percentages() {
        assert_eq!(battery_status(BATTERY_TYPE_ALKALINE, BATTERY_LEVEL_LOW),Some("电量低"));
        assert_eq!(battery_status(BATTERY_TYPE_NIMH, BATTERY_LEVEL_FULL),Some("电量充足"));
        assert_eq!(battery_status(BATTERY_TYPE_WIRED, BATTERY_LEVEL_EMPTY),Some("USB 供电"));
        assert_eq!(battery_status(BATTERY_TYPE_DISCONNECTED, BATTERY_LEVEL_FULL),None);
        assert_eq!(battery_status(BATTERY_TYPE_UNKNOWN, BATTERY_LEVEL_FULL),Some("电量未知"));
        assert_eq!(battery_status(BATTERY_TYPE_NIMH, BATTERY_LEVEL(255)),Some("电量未知"));
        let d=Device{battery_status:Some("电量低"),..Default::default()};
        assert_eq!(d.battery,None); assert!(!d.battery_text().contains('%'));
    }
}
