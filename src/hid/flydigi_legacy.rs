use std::{fs, path::Path};

use hidapi::{HidDevice, HidResult};

use super::{Battery, Reading, exchange};

pub(super) const PRODUCT: &str = "Flydigi Direwolf 4";

// Classic Flydigi device-info query on the DInput vendor HID interface.
// https://github.com/uiltonlopes/flydigi-space-station-mac/blob/main/docs/protocol.md
const DEVICE_INFO_REQUEST: [u8; 12] = [5, 0xec, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

pub(super) fn read(device: &HidDevice) -> HidResult<Option<Reading>> {
    exchange(device, &DEVICE_INFO_REQUEST, parse)
}

fn parse(report: &[u8]) -> Option<Reading> {
    if report.len() != 32 || report[0] != 4 || report[15] != 0xec {
        return None;
    }
    let level = report[11] & 0x0f;
    match (report[11] >> 4, level) {
        (0, 1..=5) => Some(Reading::Level(level * 20, "discharging")),
        (1, 0..=5) => Some(Reading::Charging),
        _ => None,
    }
}

// XInput shares its VID/PID with ordinary Xbox pads. Identify the Direwolf
// from its USB strings and leave the interface bound to xpad for gaming.
pub(super) fn xinput_devices(root: &Path) -> Vec<Battery> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let matches = |attribute, expected| {
                fs::read_to_string(path.join(attribute))
                    .is_ok_and(|value| value.trim().eq_ignore_ascii_case(expected))
            };
            if !matches("idVendor", "045e")
                || !matches("idProduct", "028e")
                || !matches("manufacturer", "Flydigi")
                || !matches("product", PRODUCT)
                || matches("authorized", "0")
            {
                return None;
            }
            Some(Battery {
                id: format!("flydigi-xinput:{}", entry.file_name().to_string_lossy()),
                name: PRODUCT.into(),
                kind: "controller",
                percentage: None,
                state: "xinput",
                source: "USB XInput",
                address: None,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_device_info_uses_battery_byte_and_ignores_startup_zero() {
        let mut report = [0; 32];
        report[0] = 4;
        report[15] = 0xec;
        assert_eq!(parse(&report), None);
        report[11] = 3;
        assert_eq!(parse(&report), Some(Reading::Level(60, "discharging")));
        report[11] = 0x10;
        assert_eq!(parse(&report), Some(Reading::Charging));
        report[15] = 0xeb;
        assert_eq!(parse(&report), None);
        assert_eq!(parse(&report[..16]), None);
    }

    #[test]
    fn shared_xinput_id_alone_does_not_identify_a_direwolf() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("6-5.3");
        fs::create_dir(&path).unwrap();
        for (attribute, value) in [
            ("idVendor", "045e\n"),
            ("idProduct", "028e\n"),
            ("manufacturer", "Microsoft\n"),
            ("product", "Xbox 360 Controller\n"),
        ] {
            fs::write(path.join(attribute), value).unwrap();
        }
        assert!(xinput_devices(root.path()).is_empty());
        fs::write(path.join("manufacturer"), "Flydigi\n").unwrap();
        fs::write(path.join("product"), format!("{PRODUCT}\n")).unwrap();
        let devices = xinput_devices(root.path());
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].percentage, None);
        assert_eq!(devices[0].state, "xinput");
    }
}
