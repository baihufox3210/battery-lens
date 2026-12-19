use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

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
    decode_battery(report[11])
}

fn decode_battery(raw: u8) -> Option<Reading> {
    let level = raw & 0x0f;
    match (raw >> 4, level) {
        (0, 1..=5) => Some(Reading::Level(level * 20, "discharging")),
        (1, 0..=5) => Some(Reading::Charging),
        _ => None,
    }
}

// XInput shares its VID/PID with ordinary Xbox pads. Match the USB
// descriptors before offering any vendor command.
fn known_xinput(path: &Path) -> bool {
    let matches = |attribute, expected| {
        fs::read_to_string(path.join(attribute))
            .is_ok_and(|value| value.trim().eq_ignore_ascii_case(expected))
    };
    matches("idVendor", "045e")
        && matches("idProduct", "028e")
        && matches("manufacturer", "Flydigi")
        && matches("product", PRODUCT)
        && !matches("authorized", "0")
}

fn xinput_battery(id: String) -> Battery {
    Battery {
        id,
        name: PRODUCT.into(),
        kind: "controller",
        percentage: None,
        state: "xinput",
        source: "USB XInput",
        address: None,
    }
}

pub(super) fn xinput_devices(root: &Path) -> Vec<Battery> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| known_xinput(&entry.path()))
        .map(|entry| {
            xinput_battery(format!(
                "flydigi-xinput:{}",
                entry.file_name().to_string_lossy()
            ))
        })
        .collect()
}

const XINPUT_INFO: [u8; 15] = [0xa5, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xb5];

fn parse_xinput(frame: &[u8]) -> Option<Reading> {
    if frame.get(14..16) != Some(&[0xa5, 0x10]) {
        return None;
    }
    decode_battery(*frame.get(23)?)
}

fn exchange_xinput<T: rusb::UsbContext>(
    handle: &rusb::DeviceHandle<T>,
) -> Result<Reading, rusb::Error> {
    let mut reply = [0; 64];
    for _ in 0..2 {
        let written = handle.write_interrupt(0x05, &XINPUT_INFO, Duration::from_millis(150))?;
        if written != XINPUT_INFO.len() {
            return Err(rusb::Error::Io);
        }
        let deadline = Instant::now() + Duration::from_millis(450);
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            // libusb treats a zero millisecond timeout as an infinite wait.
            let timeout = remaining.max(Duration::from_millis(1));
            match handle.read_interrupt(0x81, &mut reply, timeout) {
                Ok(len) => {
                    if let Some(reading) = parse_xinput(&reply[..len]) {
                        return Ok(reading);
                    }
                }
                Err(rusb::Error::Timeout) => break,
                Err(error) => return Err(error),
            }
        }
    }
    Err(rusb::Error::Timeout)
}

pub(super) fn read_xinput(id: &str) -> Result<Battery, String> {
    let port = id
        .strip_prefix("flydigi-xinput:")
        .filter(|port| {
            !port.is_empty()
                && port
                    .bytes()
                    .all(|c| c.is_ascii_digit() || matches!(c, b'-' | b'.'))
        })
        .filter(|port| port.bytes().any(|c| c.is_ascii_digit()))
        .ok_or("無效的飛智接收器 ID")?;
    let path = Path::new("/sys/bus/usb/devices").join(port);
    if !known_xinput(&path) {
        return Err("找不到 XInput 模式的 Flydigi Direwolf 4".into());
    }
    let number = |attribute| {
        fs::read_to_string(path.join(attribute))
            .ok()
            .and_then(|value| value.trim().parse::<u8>().ok())
            .ok_or("接收器已拔除或重新連線")
    };
    let (bus, address) = (number("busnum")?, number("devnum")?);
    let devices = rusb::devices().map_err(|error| format!("無法列出 USB 裝置：{error}"))?;
    let device = devices
        .iter()
        .find(|device| device.bus_number() == bus && device.address() == address)
        .ok_or("接收器已拔除或重新連線")?;
    let descriptor = device
        .device_descriptor()
        .map_err(|error| error.to_string())?;
    if (descriptor.vendor_id(), descriptor.product_id()) != (0x045e, 0x028e) {
        return Err("USB 裝置已更換，請重新讀取".into());
    }
    let handle = device.open().map_err(|error| match error {
        rusb::Error::Access => {
            "沒有接收器的 USB 存取權限，請套用新版 Battery Lens udev 規則".into()
        }
        _ => format!("無法開啟接收器：{error}"),
    })?;
    if handle
        .read_manufacturer_string_ascii(&descriptor)
        .as_deref()
        != Ok("Flydigi")
        || handle.read_product_string_ascii(&descriptor).as_deref() != Ok(PRODUCT)
    {
        return Err("USB 裝置已更換或無法確認型號".into());
    }

    const INTERFACE: u8 = 0;
    let was_bound = handle
        .kernel_driver_active(INTERFACE)
        .map_err(|error| error.to_string())?;
    handle
        .set_auto_detach_kernel_driver(true)
        .map_err(|error| error.to_string())?;
    handle
        .claim_interface(INTERFACE)
        .map_err(|error| format!("無法暫時取得接收器通道：{error}"))?;
    let result = exchange_xinput(&handle);
    handle
        .release_interface(INTERFACE)
        .map_err(|error| format!("無法釋放接收器通道：{error}"))?;
    if was_bound && handle.kernel_driver_active(INTERFACE) == Ok(false) {
        handle
            .attach_kernel_driver(INTERFACE)
            .map_err(|error| format!("接收器驅動未復原，請重新連接接收器：{error}"))?;
    }

    let mut battery = xinput_battery(id.into());
    match result {
        Ok(Reading::Level(level, state)) => {
            battery.percentage = Some(level);
            battery.state = state;
        }
        Ok(Reading::Charging) => battery.state = "charging",
        Ok(Reading::Asleep) | Err(rusb::Error::Timeout) => {
            return Err("接收器目前沒有回報電量，請確認手把已開機並連線".into());
        }
        Err(error) => return Err(format!("讀取 XInput 電量失敗：{error}")),
    }
    Ok(battery)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xinput_command_checksum_and_vendor_reply_are_validated() {
        assert_eq!(
            XINPUT_INFO[..14]
                .iter()
                .copied()
                .fold(0u8, u8::wrapping_add),
            XINPUT_INFO[14]
        );
        let mut reply = [0; 32];
        reply[14..16].copy_from_slice(&[0xa5, 0x10]);
        reply[23] = 4;
        assert_eq!(
            parse_xinput(&reply),
            Some(Reading::Level(80, "discharging"))
        );
        reply[23] = 0x10;
        assert_eq!(parse_xinput(&reply), Some(Reading::Charging));
        reply[15] = 0x11;
        assert_eq!(parse_xinput(&reply), None);
        assert_eq!(parse_xinput(&reply[..20]), None);
    }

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
