// Wire formats and USB IDs adapted from Battery Hub's table driver (MIT).
use hidapi::{DeviceInfo, HidDevice, HidResult};

use super::{Reading, exchange};

type Parser = fn(&[u8], u16) -> Option<Reading>;

pub(super) struct Family {
    pub name: &'static str,
    pub kind: &'static str,
    pub vendor: u16,
    pub products: &'static [u16],
    interface: Option<i32>,
    usage: Option<(u16, u16)>,
    request: &'static [u8],
    report_len: usize,
    parse: Parser,
}

const NOVA_7_DISCRETE: &[u16] = &[0x2202, 0x2206, 0x220a, 0x223a, 0x227a, 0x22a4];

pub(super) const FAMILIES: &[Family] = &[
    Family {
        name: "ASUS ROG Falchion",
        kind: "keyboard",
        vendor: 0x0b05,
        products: &[0x193c, 0x193e, 0x1b04],
        interface: None,
        usage: Some((0xff00, 1)),
        request: &[0, 0x12, 1],
        report_len: 65,
        parse: asus_falchion,
    },
    Family {
        name: "ASUS ROG / TUF wireless mouse",
        kind: "mouse",
        vendor: 0x0b05,
        products: &[
            0x1a1a, 0x1a18, 0x197f, 0x197d, 0x1a70, 0x1b0c, 0x1b0a, 0x1a94, 0x1a92, 0x1b67, 0x1b16,
            0x1a68, 0x1a66, 0x1979, 0x1977, 0x19f4, 0x1a8d, 0x1af5, 0x1af3, 0x1c57, 0x1c56,
        ],
        interface: Some(0),
        usage: None,
        request: &[0, 0x12, 7],
        report_len: 65,
        parse: asus_mouse,
    },
    Family {
        name: "ASUS ROG Gladius III AimPoint receiver",
        kind: "mouse",
        vendor: 0x0b05,
        products: &[0x1a72],
        interface: None,
        usage: Some((0xff01, 1)),
        request: &[0, 0x12, 7],
        report_len: 65,
        parse: asus_mouse,
    },
    Family {
        name: "ASUS ROG Chakram / Strix Impact II Wireless",
        kind: "mouse",
        vendor: 0x0b05,
        products: &[0x18e5, 0x18e3, 0x1949],
        interface: Some(0),
        usage: None,
        request: &[0, 0x12, 7],
        report_len: 65,
        parse: asus_mouse_quarters,
    },
    Family {
        name: "ASUS ROG Harpe II Ace receiver",
        kind: "mouse",
        vendor: 0x0b05,
        products: &[0x1ad0],
        interface: None,
        usage: Some((0xff01, 1)),
        request: &[3, 0x12, 7],
        report_len: 64,
        parse: asus_mouse,
    },
    Family {
        name: "SteelSeries Arctis Nova 3P / 5",
        kind: "headset",
        vendor: 0x1038,
        products: &[0x2269, 0x226d, 0x2232, 0x2253, 0x2255, 0x2264],
        interface: Some(3),
        usage: Some((0xffc0, 1)),
        request: &[0, 0xb0],
        report_len: 2,
        parse: nova_3p_5,
    },
    Family {
        name: "SteelSeries Arctis Nova 7",
        kind: "headset",
        vendor: 0x1038,
        products: &[
            0x2202, 0x2206, 0x223a, 0x2258, 0x227a, 0x227e, 0x229e, 0x22a1, 0x22a4, 0x22a5, 0x22a9,
            0x22ad, 0x220a, 0x22a7, 0x2298,
        ],
        interface: Some(3),
        usage: Some((0xffc0, 1)),
        request: &[0, 0xb0],
        report_len: 2,
        parse: nova_7,
    },
    Family {
        name: "SteelSeries Arctis Nova Pro Wireless",
        kind: "headset",
        vendor: 0x1038,
        products: &[0x12e0, 0x12e5, 0x225d],
        interface: Some(4),
        usage: Some((0xffc0, 1)),
        request: &[6, 0xb0],
        report_len: 2,
        parse: nova_pro,
    },
    Family {
        name: "HyperX Cloud III Wireless",
        kind: "headset",
        vendor: 0x03f0,
        products: &[0x05b7, 0x0c9d, 0x0fcc],
        interface: None,
        usage: Some((0xff13, 1)),
        request: &[0x66, 0x89],
        report_len: 52,
        parse: cloud_iii,
    },
    Family {
        name: "HyperX Cloud III S Wireless",
        kind: "headset",
        vendor: 0x03f0,
        products: &[0x06be, 0x02cc],
        interface: None,
        usage: Some((0x01c0, 1)),
        request: &[0x0c, 0x02, 0x03, 0x01, 0x00, 0x06],
        report_len: 52,
        parse: cloud_iii_s,
    },
    Family {
        name: "Logitech G325",
        kind: "headset",
        vendor: 0x046d,
        products: &[0x0b21],
        interface: Some(3),
        usage: Some((0xffa0, 1)),
        request: &[0x50, 0x23, 0x0b, 0, 3, 0x1a, 0, 3, 0, 7, 0x0a],
        report_len: 64,
        parse: g325,
    },
    Family {
        name: "Corsair Void / Virtuoso",
        kind: "headset",
        vendor: 0x1b1c,
        products: &[
            0x1b1c, 0x1b27, 0x0a14, 0x0a16, 0x0a17, 0x0a1d, 0x0a1a, 0x1b2a, 0x1b23, 0x1b29, 0x0a55,
            0x0a51, 0x0a52, 0x0a38, 0x0a4f, 0x0a2b, 0x0a75, 0x0a56,
        ],
        interface: Some(3),
        usage: Some((0xffc5, 1)),
        request: &[0xc9, 0x64],
        report_len: 2,
        parse: void_virtuoso,
    },
];

impl Family {
    pub fn matches(&self, device: &DeviceInfo) -> bool {
        self.vendor == device.vendor_id()
            && self.products.contains(&device.product_id())
            && self
                .interface
                .is_none_or(|number| number == device.interface_number())
            && self
                .usage
                .is_none_or(|usage| usage == (device.usage_page(), device.usage()))
    }

    pub fn read(&self, device: &HidDevice, product: u16) -> HidResult<Option<Reading>> {
        let mut report = [0; 65];
        report[..self.request.len()].copy_from_slice(self.request);
        exchange(device, &report[..self.report_len], |frame| {
            (self.parse)(frame, product)
        })
    }
}

fn percentage(level: u8, charge: Option<bool>) -> Option<Reading> {
    let state = match charge {
        Some(true) => "charging",
        Some(false) => "discharging",
        None => "unknown",
    };
    (level <= 100).then_some(Reading::Level(level, state))
}

fn asus_falchion(frame: &[u8], _: u16) -> Option<Reading> {
    if frame.starts_with(&[0xff, 0xaa]) {
        return Some(Reading::Asleep);
    }
    if !frame.starts_with(&[0x12, 1]) || frame.len() < 11 || frame[10] == 0 {
        return None;
    }
    percentage(frame[10], Some(frame[8] == 1))
}

fn asus_mouse(frame: &[u8], _: u16) -> Option<Reading> {
    let frame = frame.strip_prefix(&[3]).unwrap_or(frame);
    if frame.starts_with(&[0xff, 0xaa]) {
        return Some(Reading::Asleep);
    }
    if !frame.starts_with(&[0x12, 7]) || frame.len() < 10 {
        return None;
    }
    let charging = frame[9] != 0;
    if frame[4] == 0 && !charging {
        return Some(Reading::Asleep);
    }
    percentage(frame[4], Some(charging))
}

fn asus_mouse_quarters(frame: &[u8], pid: u16) -> Option<Reading> {
    match asus_mouse(frame, pid)? {
        Reading::Level(bars @ 0..=4, state) => Some(Reading::Level(bars * 25, state)),
        Reading::Asleep => Some(Reading::Asleep),
        _ => None,
    }
}

fn nova_3p_5(frame: &[u8], _: u16) -> Option<Reading> {
    if frame.first() != Some(&0xb0) || frame.len() < 5 {
        return None;
    }
    if frame[1] == 2 {
        return Some(Reading::Asleep);
    }
    percentage(frame[3], Some(frame[4] == 1))
}

fn nova_7(frame: &[u8], pid: u16) -> Option<Reading> {
    if frame.first() != Some(&0xb0) || frame.len() < 4 {
        return None;
    }
    if frame[3] == 0 {
        return Some(Reading::Asleep);
    }
    let level = if NOVA_7_DISCRETE.contains(&pid) {
        frame[2].checked_mul(25)?
    } else {
        frame[2]
    };
    percentage(level, Some(matches!(frame[3], 1 | 2)))
}

fn nova_pro(frame: &[u8], _: u16) -> Option<Reading> {
    if !frame.starts_with(&[6, 0xb0]) || frame.len() < 16 || frame[6] > 8 {
        return None;
    }
    if frame[15] == 1 {
        return Some(Reading::Asleep);
    }
    let level = (u16::from(frame[6]) * 100 + 4) / 8;
    percentage(level as u8, Some(frame[15] == 2))
}

fn cloud_iii(frame: &[u8], _: u16) -> Option<Reading> {
    if !frame.starts_with(&[0x66, 0x89]) {
        return None;
    }
    percentage(*frame.get(4)?, None)
}

fn cloud_iii_s(frame: &[u8], _: u16) -> Option<Reading> {
    if frame.first() != Some(&0x0c) || frame.get(5) != Some(&6) {
        return None;
    }
    percentage(*frame.get(6)?, None)
}

fn g325(frame: &[u8], _: u16) -> Option<Reading> {
    if !frame.starts_with(&[0x50, 0x23, 0x0b])
        || frame.len() < 14
        || frame[5] != 0x10
        || frame[9] != 7
        || frame[12] == 0
    {
        return None;
    }
    percentage(frame[12], Some(frame[13] == 2))
}

fn void_virtuoso(frame: &[u8], _: u16) -> Option<Reading> {
    if frame.first() != Some(&0x64) || frame.len() < 5 {
        return None;
    }
    if frame[4] == 0 {
        return Some(Reading::Asleep);
    }
    percentage(frame[2] & 0x7f, Some(matches!(frame[4], 4 | 5)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_are_validated_and_scaled_per_model() {
        assert_eq!(
            nova_7(&[0xb0, 0, 3, 3], 0x2202),
            Some(Reading::Level(75, "discharging"))
        );
        assert_eq!(
            nova_7(&[0xb0, 0, 3, 3], 0x2258),
            Some(Reading::Level(3, "discharging"))
        );
        assert_eq!(
            nova_3p_5(&[0xb0, 2, 0, 85, 0], 0x2269),
            Some(Reading::Asleep)
        );
        assert_eq!(
            cloud_iii(&[0x66, 0x89, 0, 0, 79], 0x05b7),
            Some(Reading::Level(79, "unknown"))
        );
        assert_eq!(cloud_iii(&[0x66, 0x89, 0, 0, 255], 0x05b7), None);
        assert_eq!(
            void_virtuoso(&[0x64, 0, 0xd0, 0, 4], 0x0a14),
            Some(Reading::Level(80, "charging"))
        );
        assert_eq!(
            asus_mouse_quarters(&[0x12, 7, 0, 0, 3, 0, 0, 0, 0, 0], 0x18e5),
            Some(Reading::Level(75, "discharging"))
        );
    }

    #[test]
    fn catalog_contains_unique_usb_ids_and_bounded_reports() {
        let mut ids = std::collections::HashSet::new();
        for family in FAMILIES {
            assert!((family.request.len()..=65).contains(&family.report_len));
            for product in family.products {
                assert!(ids.insert((family.vendor, product)));
            }
        }
    }
}
