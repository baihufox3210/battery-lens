mod hid;
mod providers;

use std::collections::HashMap;
use std::process::ExitCode;

use serde::Serialize;
use zbus::fdo::ObjectManagerProxy;
use zbus::{Connection, ObjectPath, OwnedObjectPath, OwnedVariant, Proxy, Variant};

type Properties = HashMap<String, OwnedVariant>;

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

fn value<'a, T: TryFrom<&'a OwnedVariant>>(props: &'a Properties, key: &str) -> Option<T> {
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

async fn upower(bus: &Connection) -> zbus::Result<Vec<Battery>> {
    let service = "org.freedesktop.UPower";
    let root = Proxy::new(bus, service, "/org/freedesktop/UPower", service).await?;
    let paths: Vec<OwnedObjectPath> = root.call("EnumerateDevices", &()).await?;
    let mut devices = Vec::new();
    for path in paths {
        let proxy = Proxy::new(bus, service, &path, "org.freedesktop.DBus.Properties").await?;
        match proxy
            .call("GetAll", &("org.freedesktop.UPower.Device",))
            .await
        {
            Ok(props) => devices.extend(upower_battery(path.as_str(), &props)),
            // A device can disappear between enumeration and GetAll.
            Err(zbus::Error::FDO(error))
                if matches!(
                    *error,
                    zbus::fdo::Error::UnknownObject(_) | zbus::fdo::Error::UnknownMethod(_)
                ) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(devices)
}

// Some Bluetooth HID devices publish a kernel battery without a BlueZ
// Battery1 object. Keep missing readings distinct from a measured 0%.
fn bluetooth_hid_battery(
    root: &std::path::Path,
    address: &str,
) -> Option<(Option<u8>, &'static str)> {
    let prefix = format!("hid-{address}-battery");
    let mut fallback = None;
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let name = entry.file_name();
        let Some(suffix) = name.to_str().and_then(|name| name.strip_prefix(&prefix)) else {
            continue;
        };
        if !suffix.is_empty()
            && !suffix.strip_prefix('-').is_some_and(|suffix| {
                !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
            })
        {
            continue;
        }
        let path = entry.path();
        let read = |attribute| std::fs::read_to_string(path.join(attribute)).ok();
        if read("present").is_some_and(|value| value.trim() == "0")
            || read("online").is_some_and(|value| value.trim() == "0")
        {
            continue;
        }
        let percentage = read("capacity")
            .and_then(|value| value.trim().parse::<u8>().ok())
            .filter(|value| *value <= 100);
        let state = match read("status").as_deref().map(str::trim) {
            Some("Charging") => "charging",
            Some("Discharging" | "Not charging") => "discharging",
            Some("Full") => "full",
            _ => "unknown",
        };
        if percentage.is_some() {
            return Some((percentage, state));
        }
        fallback = Some((None, state));
    }
    fallback
}

fn bluetooth_kind(props: &Properties) -> &'static str {
    match value::<&str>(props, "Icon").unwrap_or_default() {
        "input-mouse" => "mouse",
        "input-keyboard" => "keyboard",
        "input-gaming" => "controller",
        "audio-headset" | "audio-headphones" => "headset",
        _ => "other",
    }
}

const BATTERY_SERVICE_UUID: &str = "0000180f-0000-1000-8000-00805f9b34fb";
const BATTERY_LEVEL_UUID: &str = "00002a19-0000-1000-8000-00805f9b34fb";
const GATT_CHARACTERISTIC: &str = "org.bluez.GattCharacteristic1";

fn gatt_battery_characteristic<'a>(
    objects: &'a zbus::fdo::ManagedObjects,
    device: &ObjectPath<'_>,
) -> Option<&'a OwnedObjectPath> {
    let mut levels = objects.iter().filter_map(|(path, interfaces)| {
        let characteristic = interfaces.get(GATT_CHARACTERISTIC)?;
        if value::<&str>(characteristic, "UUID")? != BATTERY_LEVEL_UUID {
            return None;
        }
        let service_path = value::<&ObjectPath<'_>>(characteristic, "Service")?;
        let service = objects.get(service_path)?.get("org.bluez.GattService1")?;
        let owner = value::<&ObjectPath<'_>>(service, "Device")?;
        (owner == device && value::<&str>(service, "UUID")? == BATTERY_SERVICE_UUID).then_some(path)
    });
    let level = levels.next()?;
    levels.next().is_none().then_some(level)
}

fn parse_gatt_battery_level(bytes: &[u8]) -> Option<u8> {
    match bytes {
        [level @ 0..=100] => Some(*level),
        _ => None,
    }
}

async fn read_gatt_battery(path: &OwnedObjectPath) -> Option<u8> {
    let bus = zbus::connection::Builder::system()
        .method_timeout(std::time::Duration::from_secs(1))
        .build()
        .await
        .ok()?;
    let proxy = Proxy::new(&bus, "org.bluez", path, GATT_CHARACTERISTIC)
        .await
        .ok()?;
    let options = HashMap::<&str, Variant<'_>>::new();
    let bytes: Vec<u8> = proxy.call("ReadValue", &(options,)).await.ok()?;
    parse_gatt_battery_level(&bytes)
}

async fn bluetooth(bus: &Connection) -> zbus::Result<Vec<Battery>> {
    let proxy = ObjectManagerProxy::builder(bus)
        .destination("org.bluez")
        .path("/")
        .build()
        .await?;
    let objects = proxy.get_managed_objects().await?;
    let mut devices = Vec::new();
    for (path, interfaces) in &objects {
        let Some(battery) = interfaces.get("org.bluez.Battery1") else {
            continue;
        };
        let parent = value::<&ObjectPath<'_>>(battery, "Device").unwrap_or(path);
        let Some(device) = objects
            .get(parent)
            .and_then(|interfaces| interfaces.get("org.bluez.Device1"))
        else {
            continue;
        };
        if value::<bool>(device, "Connected") != Some(true) {
            continue;
        }
        let mut label = name(device, "Alias").unwrap_or_else(|| "藍牙裝置".into());
        let component = name(battery, "Identifier");
        if let Some(component) = &component {
            label = format!("{label} · {component}");
        }
        devices.push(Battery {
            id: path.to_string(),
            name: label,
            kind: bluetooth_kind(device),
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
    for (path, interfaces) in &objects {
        let Some(device) = interfaces.get("org.bluez.Device1") else {
            continue;
        };
        if value::<bool>(device, "Connected") != Some(true) {
            continue;
        }
        let Some(address) = value::<&str>(device, "Address").and_then(bluetooth_address) else {
            continue;
        };
        // Component reports (for example earbuds plus their case) already
        // describe this device. A generic battery would duplicate them.
        let component_prefix = format!("{path}/");
        if devices
            .iter()
            .any(|battery| battery.id.starts_with(&component_prefix))
        {
            continue;
        }
        let existing = devices
            .iter_mut()
            .find(|battery| battery.id == path.as_str());
        let kernel =
            bluetooth_hid_battery(std::path::Path::new("/sys/class/power_supply"), &address);
        let (kernel_percentage, state) = kernel.unwrap_or((None, "unknown"));
        let gatt = if kernel_percentage.is_none()
            && existing
                .as_ref()
                .is_none_or(|battery| battery.percentage.is_none())
            && value::<bool>(device, "ServicesResolved") == Some(true)
        {
            match gatt_battery_characteristic(&objects, path) {
                Some(characteristic) => read_gatt_battery(characteristic).await,
                None => None,
            }
        } else {
            None
        };
        let percentage = kernel_percentage.or(gatt);
        let source = if gatt.is_some() {
            "Bluetooth GATT"
        } else {
            "Linux HID"
        };

        if let Some(battery) = existing {
            if battery.percentage.is_none() && percentage.is_some() {
                battery.percentage = percentage;
                battery.source = source;
            }
            if battery.state == "unknown" {
                battery.state = state;
            }
        } else if kernel.is_some() || percentage.is_some() {
            devices.push(Battery {
                id: path.to_string(),
                name: name(device, "Alias").unwrap_or_else(|| "藍牙裝置".into()),
                kind: bluetooth_kind(device),
                percentage,
                state,
                source,
                address: Some(address),
            });
        }
    }
    Ok(devices)
}

// UPower and BlueZ share one system bus connection. The other sources run
// outside this future because OpenRazer drives its own session bus call.
async fn dbus_sources() -> zbus::Result<(Vec<Battery>, Vec<String>)> {
    let bus = Connection::system().await?;
    let mut warnings = Vec::new();
    let mut devices = match upower(&bus).await {
        Ok(devices) => devices,
        Err(error) => {
            warnings.push(format!("UPower: {error}"));
            Vec::new()
        }
    };
    match bluetooth(&bus).await {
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
    Ok((devices, warnings))
}

fn snapshot() -> zbus::Result<Snapshot> {
    let (devices, warnings) = zbus::block_on(dbus_sources())?;
    let mut snapshot = Snapshot { devices, warnings };
    hid::collect(&mut snapshot);
    providers::collect(&mut snapshot);
    snapshot.devices.sort_by(|a, b| {
        (a.kind == "computer", &a.name, &a.id).cmp(&(b.kind == "computer", &b.name, &b.id))
    });
    Ok(snapshot)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("--read-flydigi-xinput") => {
            let Some(id) = args.next().filter(|_| args.next().is_none()) else {
                eprintln!("Usage: battery-lens --read-flydigi-xinput <device-id>");
                return ExitCode::from(2);
            };
            return match hid::read_flydigi_xinput(&id) {
                Ok(battery) => {
                    println!(
                        "{}",
                        serde_json::to_string(&battery).expect("serializable battery")
                    );
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            };
        }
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
                "Battery Lens — Linux battery monitor\n\nUsage: battery-lens [--version | --usb-hid | --read-flydigi-xinput <device-id>]\nOutputs a JSON snapshot of devices and source warnings."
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
    fn gatt_battery_level_requires_one_valid_percent_byte() {
        assert_eq!(parse_gatt_battery_level(&[0]), Some(0));
        assert_eq!(parse_gatt_battery_level(&[100]), Some(100));
        assert_eq!(parse_gatt_battery_level(&[101]), None);
        assert_eq!(parse_gatt_battery_level(&[53, 0]), None);
        assert_eq!(parse_gatt_battery_level(&[]), None);
    }

    #[test]
    fn bluetooth_hid_battery_distinguishes_missing_zero_and_offline() {
        let root = tempfile::tempdir().unwrap();
        let address = "aa:bb:cc:dd:ee:ff";
        let path = root.path().join(format!("hid-{address}-battery-4"));
        std::fs::create_dir(&path).unwrap();
        assert_eq!(
            bluetooth_hid_battery(root.path(), address),
            Some((None, "unknown"))
        );

        std::fs::write(path.join("capacity"), "0\n").unwrap();
        std::fs::write(path.join("status"), "Charging\n").unwrap();
        assert_eq!(
            bluetooth_hid_battery(root.path(), address),
            Some((Some(0), "charging"))
        );

        std::fs::write(path.join("online"), "0\n").unwrap();
        assert_eq!(bluetooth_hid_battery(root.path(), address), None);
    }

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
