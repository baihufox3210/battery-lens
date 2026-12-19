// Battery queries and wire formats adapted from Battery Hub (MIT).
// https://github.com/battery-hub/battery-hub/tree/main/src/main/hid/drivers
mod catalog;
mod flydigi_legacy;

use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::{Duration, Instant};

use hidapi::{BusType, DeviceInfo, HidApi, HidDevice, HidResult};

use super::{Battery, Snapshot};

#[derive(Clone, Copy)]
enum Protocol {
    Omni,
    AsusKeyboard,
    Flydigi(u16),
    FlydigiDock,
    FlydigiDirewolfDinput,
    EightBitDo,
    Catalog(&'static catalog::Family),
}

#[derive(Debug, PartialEq)]
enum Reading {
    Level(u8, &'static str),
    Asleep,
    Charging,
}

const ASUS_KEYBOARDS: &[u16] = &[
    0x196b, 0x1a83, 0x1a85, 0x1c24, 0x1c25, 0x1b3f, 0x1cef, 0x1aae, 0x1b78, 0x1a07,
];

fn protocol(info: &DeviceInfo) -> Option<Protocol> {
    if !matches!(info.bus_type(), BusType::Usb) {
        return None;
    }
    match (info.vendor_id(), info.product_id()) {
        (0x0b05, 0x1ace) if info.interface_number() == 2 => Some(Protocol::Omni),
        (0x0b05, pid)
            if ASUS_KEYBOARDS.contains(&pid)
                && info.usage_page() == 0xff00
                && info.usage() == 1 =>
        {
            Some(Protocol::AsusKeyboard)
        }
        (0x37d7, pid @ (0x2401 | 0x2501 | 0x2502))
            if info.usage_page() == 0xffa0 && info.usage() == 1 =>
        {
            Some(Protocol::Flydigi(pid))
        }
        (0x37d7, 0x6001) if info.usage_page() == 0xffa0 && info.usage() == 1 => {
            Some(Protocol::FlydigiDock)
        }
        (0x2dc8, 0x6011 | 0x6012 | 0x202f)
            if info.usage_page() == 1 && matches!(info.usage(), 4 | 5) =>
        {
            Some(Protocol::EightBitDo)
        }
        (0x04b4, 0x2412)
            if info.interface_number() == 2
                && info.usage_page() == 0xffa0
                && info.product_string() == Some(flydigi_legacy::PRODUCT) =>
        {
            Some(Protocol::FlydigiDirewolfDinput)
        }
        _ => catalog::FAMILIES
            .iter()
            .find(|family| family.matches(info))
            .map(Protocol::Catalog),
    }
}

fn parse_asus(frame: &[u8], report: u8) -> Option<Reading> {
    let (payload, opcode, level_index, charging_index) = match report {
        0 => (frame, 1, 5, 8),
        2 if frame.first() == Some(&2) => (&frame[1..], 1, 5, 8),
        3 if frame.first() == Some(&3) => (&frame[1..], 7, 4, 9),
        _ => return None,
    };
    if payload.starts_with(&[0xff, 0xaa])
        || (report == 0
            && payload.starts_with(&[0x12, 1])
            && payload.get(5..7) == Some(&[0xff, 0xaa]))
    {
        return Some(Reading::Asleep);
    }
    if !payload.starts_with(&[0x12, opcode]) {
        return None;
    }
    let level = *payload.get(level_index)?;
    let flag = *payload.get(charging_index)?;
    let charging = if report == 3 { flag != 0 } else { flag == 1 };
    if level > 100 || (level == 0 && (report != 3 || !charging)) {
        return None;
    }
    Some(Reading::Level(
        level,
        if charging { "charging" } else { "discharging" },
    ))
}

fn parse_flydigi(frame: &[u8], pid: u16) -> Option<Reading> {
    let payload = if frame.get(1..3) == Some(&[0x5a, 0xa5]) {
        &frame[1..]
    } else {
        frame
    };
    if !payload.starts_with(&[0x5a, 0xa5, 1]) {
        return None;
    }
    let battery = *payload.get(11)?;
    let state = match battery >> 4 {
        0 => "discharging",
        1 => "charging",
        2 => return Some(Reading::Level(100, "full")),
        _ => return None,
    };
    let percent = (battery & 0x0f) * if pid == 0x2502 { 10 } else { 20 };
    (1..=100)
        .contains(&percent)
        .then_some(Reading::Level(percent, state))
}

fn exchange(
    device: &HidDevice,
    request: &[u8],
    parse: impl Fn(&[u8]) -> Option<Reading>,
) -> HidResult<Option<Reading>> {
    device.write(request)?;
    listen(device, Duration::from_millis(600), parse)
}

fn listen(
    device: &HidDevice,
    timeout: Duration,
    parse: impl Fn(&[u8]) -> Option<Reading>,
) -> HidResult<Option<Reading>> {
    let deadline = Instant::now() + timeout;
    let mut report = [0; 128];
    loop {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            return Ok(None);
        };
        let count = device.read_timeout(&mut report, (left.as_millis() as i32).max(1))?;
        if count == 0 {
            return Ok(None);
        }
        if let Some(reading) = parse(&report[..count]) {
            return Ok(Some(reading));
        }
    }
}

fn ask_asus(device: &HidDevice, report: u8) -> HidResult<Option<Reading>> {
    let mut request = [0u8; 65];
    let opcode = if report == 3 { 7 } else { 1 };
    request[..3].copy_from_slice(&[report, 0x12, opcode]);
    let len = if report == 0 { 65 } else { 64 };
    exchange(device, &request[..len], |frame| parse_asus(frame, report))
}

fn ask_flydigi(device: &HidDevice, pid: u16) -> HidResult<Option<Reading>> {
    let report = if pid == 0x2501 { 3 } else { 0 };
    for variant in [3, 0] {
        let request = [report, 0x5a, 0xa5, 1, 2, variant];
        if let Some(reading) = exchange(device, &request, |frame| parse_flydigi(frame, pid))? {
            return Ok(Some(reading));
        }
    }
    Ok(None)
}

fn parse_flydigi_dock(frame: &[u8]) -> Option<Reading> {
    let payload = if frame.get(1..3) == Some(&[0x5a, 0xa5]) {
        &frame[1..]
    } else {
        frame
    };
    if !payload.starts_with(&[0x5a, 0xa5, 0xef]) || payload.len() < 9 {
        return None;
    }
    if payload[7] != 1 {
        return Some(Reading::Asleep);
    }
    match payload[8] {
        bars @ 1..=5 => Some(Reading::Level(bars * 20, "unknown")),
        6 => Some(Reading::Charging),
        _ => None,
    }
}

fn parse_eight_bit_do(frame: &[u8]) -> Option<Reading> {
    if frame.len() != 34 || !matches!(frame[0], 1 | 3 | 4) {
        return None;
    }
    let level = frame[14] & 0x7f;
    let state = if level == 100 {
        "full"
    } else if frame[14] & 0x80 != 0 {
        "charging"
    } else {
        "discharging"
    };
    (1..=100)
        .contains(&level)
        .then_some(Reading::Level(level, state))
}

fn device_label(info: &DeviceInfo) -> &str {
    match (info.vendor_id(), info.product_id()) {
        (0x0b05, 0x1ace) => "ROG OMNI Receiver",
        (0x37d7, 0x2401) => "Flydigi Vader Pro",
        (0x37d7, 0x2501) => "Flydigi Apex 4／5",
        (0x37d7, 0x2502) => "Flydigi Apex 6",
        (0x37d7, 0x6001) => "Flydigi Charging Dock 2 Pro",
        (0x2dc8, 0x6011 | 0x6012) => "8BitDo Ultimate 2 Wireless",
        (0x2dc8, 0x202f) => "8BitDo Ultimate 3",

        _ => info.product_string().unwrap_or("ASUS ROG 鍵盤"),
    }
}

fn read_device(api: &HidApi, info: &DeviceInfo, protocol: Protocol, snapshot: &mut Snapshot) {
    let label = match protocol {
        Protocol::FlydigiDirewolfDinput => flydigi_legacy::PRODUCT,
        Protocol::Catalog(family) => info
            .product_string()
            .filter(|name| !name.is_empty())
            .unwrap_or(family.name),
        _ => device_label(info),
    };
    let path = Path::new(std::ffi::OsStr::from_bytes(info.path().to_bytes()));
    let device = match api.open_path(info.path()) {
        Ok(device) => device,
        Err(error) => {
            let permission_denied = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)
                .is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied);
            snapshot.warnings.push(if permission_denied {
                format!("{label}：沒有 HID 存取權限，請安裝 Battery Lens 的 udev 規則")
            } else {
                format!("{label}：無法開啟 HID 裝置（{error}）")
            });
            return;
        }
    };
    let mut record = |slot, name: String, kind, result| {
        let (percentage, state) = match result {
            Ok(Some(Reading::Level(percentage, state))) => (Some(percentage), state),
            Ok(Some(Reading::Charging)) => (None, "charging"),
            Ok(Some(Reading::Asleep)) | Ok(None) => return,
            Err(error) => {
                snapshot
                    .warnings
                    .push(format!("{name}：讀取 HID 電量失敗（{error}）"));
                return;
            }
        };
        snapshot.devices.push(Battery {
            id: format!(
                "hid:{:04x}:{:04x}:{}:{slot}",
                info.vendor_id(),
                info.product_id(),
                path.display()
            ),
            name,
            kind,
            percentage,
            state,
            source: "HID",
            address: None,
        });
    };

    match protocol {
        Protocol::Omni => {
            record(3, "ROG OMNI 滑鼠".into(), "mouse", ask_asus(&device, 3));
            record(2, "ROG OMNI 鍵盤".into(), "keyboard", ask_asus(&device, 2));
        }
        Protocol::AsusKeyboard => record(0, label.into(), "keyboard", ask_asus(&device, 0)),
        Protocol::Flydigi(pid) => record(0, label.into(), "controller", ask_flydigi(&device, pid)),
        Protocol::FlydigiDirewolfDinput => {
            let result = flydigi_legacy::read(&device);
            if matches!(result, Ok(None)) {
                snapshot.devices.push(Battery {
                    id: format!("hid:04b4:2412:{}:0", path.display()),
                    name: label.into(),
                    kind: "controller",
                    percentage: None,
                    state: "unknown",
                    source: "HID",
                    address: None,
                });
            } else {
                record(0, label.into(), "controller", result);
            }
        }
        Protocol::FlydigiDock => record(
            0,
            label.into(),
            "controller",
            listen(&device, Duration::from_millis(1200), parse_flydigi_dock),
        ),
        Protocol::EightBitDo => record(
            0,
            label.into(),
            "controller",
            listen(&device, Duration::from_millis(800), parse_eight_bit_do),
        ),
        Protocol::Catalog(family) => record(
            0,
            label.into(),
            family.kind,
            family.read(&device, info.product_id()),
        ),
    }
}

pub fn list_usb() -> HidResult<()> {
    let api = HidApi::new()?;
    for info in api
        .device_list()
        .filter(|info| matches!(info.bus_type(), BusType::Usb))
    {
        println!(
            "{:04x}:{:04x} iface={} usage={:04x}:{:04x} {} {}",
            info.vendor_id(),
            info.product_id(),
            info.interface_number(),
            info.usage_page(),
            info.usage(),
            if protocol(info).is_some() {
                "battery-query"
            } else {
                "—"
            },
            info.product_string().unwrap_or_default(),
        );
    }
    Ok(())
}

pub fn read_flydigi_xinput(id: &str) -> Result<Battery, String> {
    flydigi_legacy::read_xinput(id)
}

pub fn collect(snapshot: &mut Snapshot) {
    snapshot
        .devices
        .extend(flydigi_legacy::xinput_devices(Path::new(
            "/sys/bus/usb/devices",
        )));
    let api = match HidApi::new() {
        Ok(api) => api,
        Err(error) => {
            snapshot.warnings.push(format!("HID：{error}"));
            return;
        }
    };
    let mut seen = std::collections::HashSet::new();
    std::thread::scope(|scope| {
        let mut queries = Vec::new();
        for info in api.device_list() {
            if let Some(protocol) = protocol(info) {
                // An OMNI hidraw node can appear once per top-level collection.
                if seen.insert(info.path()) {
                    let api = &api;
                    queries.push(scope.spawn(move || {
                        let mut result = Snapshot {
                            devices: Vec::new(),
                            warnings: Vec::new(),
                        };
                        read_device(api, info, protocol, &mut result);
                        result
                    }));
                }
            }
        }
        for query in queries {
            match query.join() {
                Ok(result) => {
                    snapshot.devices.extend(result.devices);
                    snapshot.warnings.extend(result.warnings);
                }
                Err(_) => snapshot.warnings.push("HID 電量查詢失敗".into()),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_bit_do_only_accepts_battery_capable_report_size() {
        let mut report = [0; 34];
        report[0] = 1;
        report[14] = 0x80 | 81;
        assert_eq!(
            parse_eight_bit_do(&report),
            Some(Reading::Level(81, "charging"))
        );
        assert_eq!(parse_eight_bit_do(&report[..15]), None);
    }

    #[test]
    fn asus_report_ids_and_offsets_are_validated() {
        assert_eq!(
            parse_asus(&[3, 0x12, 7, 0, 0, 73, 0, 0, 0, 0, 1], 3),
            Some(Reading::Level(73, "charging"))
        );
        assert_eq!(
            parse_asus(&[2, 0x12, 1, 0, 0, 0, 65, 0, 0, 0], 2),
            Some(Reading::Level(65, "discharging"))
        );
        assert_eq!(
            parse_asus(&[0x12, 1, 0, 0, 0, 44, 0, 0, 1], 0),
            Some(Reading::Level(44, "charging"))
        );
        assert_eq!(parse_asus(&[2, 0xff, 0xaa], 2), Some(Reading::Asleep));
        assert_eq!(parse_asus(&[3, 0xff, 0xaa], 2), None);
        assert_eq!(parse_asus(&[3, 0x12, 7], 3), None);
    }

    #[test]
    fn flydigi_dock_does_not_invent_a_percentage_when_charging() {
        let mut report = [0, 0x5a, 0xa5, 0xef, 0, 0, 0, 0, 1, 4];
        assert_eq!(
            parse_flydigi_dock(&report),
            Some(Reading::Level(80, "unknown"))
        );
        report[9] = 6;
        assert_eq!(parse_flydigi_dock(&report), Some(Reading::Charging));
        report[8] = 0;
        assert_eq!(parse_flydigi_dock(&report), Some(Reading::Asleep));
    }

    #[test]
    fn flydigi_decodes_report_ids_and_model_specific_steps() {
        let mut reply = [3, 0x5a, 0xa5, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0x14];
        assert_eq!(
            parse_flydigi(&reply, 0x2501),
            Some(Reading::Level(80, "charging"))
        );
        assert_eq!(
            parse_flydigi(&reply[1..], 0x2502),
            Some(Reading::Level(40, "charging"))
        );
        reply[12] = 0x20;
        assert_eq!(
            parse_flydigi(&reply, 0x2501),
            Some(Reading::Level(100, "full"))
        );
        reply[12] = 0x3f;
        assert_eq!(parse_flydigi(&reply, 0x2502), None);
    }
}
