use std::process::{Command, Stdio};
use std::time::Duration;

use serde::Deserialize;
use zbus::{Proxy, connection::Builder, fdo::DBusProxy};

use super::{Battery, Snapshot};

pub fn collect(snapshot: &mut Snapshot) {
    if let Ok(devices) = zbus::block_on(openrazer()) {
        snapshot.devices.extend(devices);
    }

    // HeadsetControl handles its own hardware permissions. Limit the total time
    // for older USB headsets that can leave a read waiting while powered off.
    let output = Command::new("timeout")
        .args([
            "--kill-after=0.2s",
            "2s",
            "headsetcontrol",
            "-b",
            "-o",
            "json",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    if let Ok(output) = output {
        collect_headsets(snapshot, &output.stdout);
    }
}

async fn openrazer() -> zbus::Result<Vec<Battery>> {
    let bus = Builder::session()
        .method_timeout(Duration::from_millis(350))
        .build()
        .await?;
    let service = "org.razer";
    if !DBusProxy::new(&bus)
        .await?
        .name_has_owner(service.try_into()?)
        .await?
    {
        return Ok(Vec::new());
    }
    let root = Proxy::new(&bus, service, "/org/razer", "razer.devices").await?;
    let serials: Vec<String> = root.call("getDevices", &()).await?;
    let mut devices = Vec::new();
    for serial in serials {
        let path = format!("/org/razer/device/{serial}");
        let Ok(power) = Proxy::new(&bus, service, path.as_str(), "razer.device.power").await else {
            continue;
        };
        let Ok(level) = power.call::<_, _, f64>("getBattery", &()).await else {
            continue;
        };
        if !(0.0..=100.0).contains(&level) {
            continue;
        }
        let misc = Proxy::new(&bus, service, path.as_str(), "razer.device.misc").await?;
        let kind = match misc
            .call::<_, _, String>("getDeviceType", &())
            .await
            .as_deref()
        {
            Ok("mouse") => "mouse",
            Ok("keyboard" | "keypad") => "keyboard",
            Ok("headset") => "headset",
            _ => "other",
        };
        let state = match power.call("isCharging", &()).await {
            Ok(true) => "charging",
            Ok(false) => "discharging",
            Err(_) => "unknown",
        };
        devices.push(Battery {
            id: format!("openrazer:{}", devices.len()),
            name: misc
                .call("getDeviceName", &())
                .await
                .unwrap_or_else(|_| "Razer".into()),
            kind,
            percentage: Some(level.round() as u8),
            state,
            source: "OpenRazer",
            address: None,
        });
    }
    Ok(devices)
}

#[derive(Deserialize)]
struct HeadsetOutput {
    devices: Vec<Headset>,
}

#[derive(Deserialize)]
struct Headset {
    device: String,
    id_vendor: String,
    id_product: String,
    battery: Option<HeadsetBattery>,
}

#[derive(Deserialize)]
struct HeadsetBattery {
    status: String,
    level: i32,
}

fn usb_id(value: &str) -> Option<u16> {
    u16::from_str_radix(value.trim_start_matches("0x"), 16).ok()
}

fn collect_headsets(snapshot: &mut Snapshot, output: &[u8]) {
    let Ok(report) = serde_json::from_slice::<HeadsetOutput>(output) else {
        return;
    };
    for (index, headset) in report.devices.into_iter().enumerate() {
        let (Some(vid), Some(pid), Some(battery)) = (
            usb_id(&headset.id_vendor),
            usb_id(&headset.id_product),
            headset.battery,
        ) else {
            continue;
        };
        let percentage = u8::try_from(battery.level)
            .ok()
            .filter(|level| *level <= 100);
        let state = match battery.status.as_str() {
            "BATTERY_CHARGING" => "charging",
            "BATTERY_AVAILABLE" if percentage.is_some() => "unknown",
            _ => continue,
        };
        let native_prefix = format!("hid:{vid:04x}:{pid:04x}:");
        if snapshot
            .devices
            .iter()
            .any(|device| device.id.starts_with(&native_prefix))
        {
            continue;
        }
        snapshot.devices.push(Battery {
            id: format!("headsetcontrol:{vid:04x}:{pid:04x}:{index}"),
            name: headset.device,
            kind: "headset",
            percentage,
            state,
            source: "HeadsetControl",
            address: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headsetcontrol_preserves_charging_only_and_ignores_timeouts() {
        let mut snapshot = Snapshot {
            devices: Vec::new(),
            warnings: Vec::new(),
        };
        collect_headsets(&mut snapshot, br#"{"devices":[
            {"device":"Logitech G733","id_vendor":"0x046d","id_product":"0x0afe","battery":{"status":"BATTERY_AVAILABLE","level":76}},
            {"device":"HyperX","id_vendor":"0x03f0","id_product":"0x05b7","battery":{"status":"BATTERY_CHARGING","level":-1}},
            {"device":"Corsair","id_vendor":"0x1b1c","id_product":"0x0a14","battery":{"status":"BATTERY_TIMEOUT","level":-1}}
        ]}"#);
        assert_eq!(snapshot.devices.len(), 2);
        assert_eq!(snapshot.devices[0].percentage, Some(76));
        assert_eq!(snapshot.devices[1].percentage, None);
        assert_eq!(snapshot.devices[1].state, "charging");
    }
}
