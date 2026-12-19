mod hid;
mod providers;

use std::collections::HashMap;
use std::process::ExitCode;

use serde::Serialize;
use zbus::blocking::{Connection, Proxy, fdo::ObjectManagerProxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

type Properties = HashMap<String, OwnedValue>;

#[derive(Debug, Serialize)]
struct Battery {
    id: String,
    name: String,
    kind: &'static str,
    percentage: Option<u8>,
    state: &'static str,
    source: &'static str,
    #[serde(skip)]
    address: Option<String>,
}

#[derive(Serialize)]
struct Snapshot {
    devices: Vec<Battery>,
    warnings: Vec<String>,
}

fn value<'a, T: TryFrom<&'a OwnedValue>>(props: &'a Properties, key: &str) -> Option<T> {
    T::try_from(props.get(key)?).ok()
}

fn name(props: &Properties, key: &str) -> Option<String> {
    value::<&str>(props, key)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

fn bluetooth_address(text: &str) -> Option<String> {
    let text = text.replace(['_', '-'], ":");
    let bytes: Vec<_> = text.split(':').collect();
    (bytes.len() == 6
        && bytes
            .iter()
            .all(|byte| byte.len() == 2 && byte.bytes().all(|b| b.is_ascii_hexdigit())))
    .then(|| text.to_ascii_lowercase())
}

fn upower_battery(path: &str, props: &Properties) -> Option<Battery> {
    let kind = match value::<u32>(props, "Type")? {
        0 | 1 | 3 | 4 => return None,
        2 => "computer",
        5 | 14 => "mouse",
        6 => "keyboard",
        17 | 19 => "headset",
        12 => "controller",
        _ => "other",
    };
    if value::<bool>(props, "IsPresent") == Some(false) {
        return None;
    }
    let percentage = value::<f64>(props, "Percentage")
        .filter(|percent| (0.0..=100.0).contains(percent))
        .map(|percent| percent.round() as u8);
    let model = name(props, "Model");
    let vendor = name(props, "Vendor");
    let name = match (vendor, model) {
        (Some(vendor), Some(model))
            if !model.to_lowercase().starts_with(&vendor.to_lowercase()) =>
        {
            format!("{vendor} {model}")
        }
        (_, Some(model)) => model,
        (Some(vendor), None) => vendor,
        _ if kind == "computer" => "系統電池".into(),
        _ => "周邊裝置".into(),
    };
    Some(Battery {
        id: path.into(),
        name,
        kind,
        percentage,
        state: match value::<u32>(props, "State").unwrap_or_default() {
            1 | 5 => "charging",
            2 | 6 => "discharging",
            3 => "empty",
            4 => "full",
            _ => "unknown",
        },
        source: "UPower",
        address: value::<&str>(props, "Serial")
            .and_then(bluetooth_address)
            .or_else(|| {
                value::<&str>(props, "NativePath")
                    .and_then(|path| path.rsplit_once("/dev_"))
                    .and_then(|(_, tail)| bluetooth_address(tail))
            }),
    })
}

fn upower(bus: &Connection) -> zbus::Result<Vec<Battery>> {
    let service = "org.freedesktop.UPower";
    let root = Proxy::new(bus, service, "/org/freedesktop/UPower", service)?;
    let paths: Vec<OwnedObjectPath> = root.call("EnumerateDevices", &())?;
    let mut devices = Vec::new();
    for path in paths {
        let proxy = Proxy::new(bus, service, &path, "org.freedesktop.DBus.Properties")?;
        match proxy.call("GetAll", &("org.freedesktop.UPower.Device",)) {
            Ok(props) => devices.extend(upower_battery(path.as_str(), &props)),
            // A device can disappear between enumeration and GetAll.
            Err(zbus::Error::MethodError(error, _, _))
                if matches!(
                    error.as_str(),
                    "org.freedesktop.DBus.Error.UnknownObject"
                        | "org.freedesktop.DBus.Error.UnknownMethod"
                ) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(devices)
}

fn bluetooth(bus: &Connection) -> zbus::Result<Vec<Battery>> {
    let proxy = ObjectManagerProxy::builder(bus)
        .destination("org.bluez")?
        .path("/")?
        .build()?;
    let objects = proxy.get_managed_objects()?;
    let mut devices = Vec::new();
    for (path, interfaces) in &objects {
        let Some(battery) = interfaces.get("org.bluez.Battery1") else {
            continue;
        };
        let parent = value::<&zbus::zvariant::ObjectPath<'_>>(battery, "Device").unwrap_or(path);
        let Some(device) = objects
            .get(parent)
            .and_then(|interfaces| interfaces.get("org.bluez.Device1"))
        else {
            continue;
        };
        if value::<bool>(device, "Connected") != Some(true) {
            continue;
        }
        let icon = value::<&str>(device, "Icon").unwrap_or_default();
        let mut label = name(device, "Alias").unwrap_or_else(|| "藍牙裝置".into());
        let component = name(battery, "Identifier");
        if let Some(component) = &component {
            label = format!("{label} · {component}");
        }
        devices.push(Battery {
            id: path.to_string(),
            name: label,
            kind: match icon {
                "input-mouse" => "mouse",
                "input-keyboard" => "keyboard",
                "input-gaming" => "controller",
                "audio-headset" | "audio-headphones" => "headset",
                _ => "other",
            },
            percentage: value::<u8>(battery, "Percentage").filter(|percent| *percent <= 100),
            state: if value::<bool>(battery, "Charging") == Some(true) {
                "charging"
            } else {
                "unknown"
            },
            source: "BlueZ",
            address: component
                .is_none()
                .then(|| value::<&str>(device, "Address").and_then(bluetooth_address))
                .flatten(),
        });
    }
    Ok(devices)
}

fn snapshot() -> zbus::Result<Snapshot> {
    let bus = Connection::system()?;
    let mut warnings = Vec::new();
    let mut devices = match upower(&bus) {
        Ok(devices) => devices,
        Err(error) => {
            warnings.push(format!("UPower: {error}"));
            Vec::new()
        }
    };
    match bluetooth(&bus) {
        Ok(bluetooth) => {
            for battery in bluetooth {
                let existing = battery.address.as_ref().and_then(|address| {
                    devices
                        .iter_mut()
                        .find(|device| device.address.as_ref() == Some(address))
                });
                if let Some(existing) = existing {
                    if existing.percentage.is_none() && battery.percentage.is_some() {
                        existing.percentage = battery.percentage;
                        existing.source = battery.source;
                    }
                    if existing.state == "unknown" {
                        existing.state = battery.state;
                    }
                    if existing.kind == "other" {
                        existing.kind = battery.kind;
                    }
                } else {
                    devices.push(battery);
                }
            }
        }
        Err(error) => warnings.push(format!("BlueZ: {error}")),
    }
    let mut snapshot = Snapshot { devices, warnings };
    hid::collect(&mut snapshot);
    providers::collect(&mut snapshot);
    snapshot.devices.sort_by(|a, b| {
        (a.kind == "computer", &a.name, &a.id).cmp(&(b.kind == "computer", &b.name, &b.id))
    });
    Ok(snapshot)
}

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("--usb-hid") => {
            return match hid::list_usb() {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("無法列出 USB HID 裝置：{error}");
                    ExitCode::FAILURE
                }
            };
        }
        Some("-h" | "--help") => {
            println!(
                "Battery Lens — Linux battery monitor\n\nUsage: battery-lens [--version | --usb-hid]\nOutputs a JSON snapshot of devices and source warnings."
            );
            return ExitCode::SUCCESS;
        }
        Some("--version") => {
            println!("battery-lens {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some(arg) => {
            eprintln!("Unknown argument: {arg}");
            return ExitCode::from(2);
        }
        None => {}
    }
    match snapshot() {
        Ok(snapshot) => {
            println!(
                "{}",
                serde_json::to_string(&snapshot).expect("serializable snapshot")
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("無法連接系統 D-Bus：{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upower_continuous_readings_keep_zero_and_other_percentages() {
        for percentage in [0.0, 34.6, 100.0] {
            let props = Properties::from([
                ("Type".into(), 6u32.into()),
                ("Percentage".into(), percentage.into()),
                ("BatteryLevel".into(), 1u32.into()),
            ]);
            let battery = upower_battery("/keyboard", &props).unwrap();
            assert_eq!(battery.kind, "keyboard");
            assert_eq!(battery.percentage, Some(percentage.round() as u8));
        }
    }

    #[test]
    fn absent_devices_and_invalid_percentages_are_handled() {
        let mut props = Properties::from([
            ("Type".into(), 12u32.into()),
            ("Percentage".into(), f64::NAN.into()),
        ]);
        let battery = upower_battery("/controller", &props).unwrap();
        assert_eq!(battery.kind, "controller");
        assert_eq!(battery.percentage, None);
        props.insert("IsPresent".into(), false.into());
        assert!(upower_battery("/controller", &props).is_none());
    }
}
