//! What the client tells TDLib about the machine it runs on: the device
//! model and system version for `setTdlibParameters` (shown in the list of
//! active sessions), and the network type for `setNetworkType`.

use tdlib::enums::NetworkType;

/// What `gio::NetworkMonitor` knows about the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NetworkStatus {
    /// Whether the monitor has a real backend (NetworkManager, the portal,
    /// netlink). The fallback implementation always reports "available".
    pub(crate) is_known: bool,
    pub(crate) is_available: bool,
    pub(crate) is_metered: bool,
}

/// Maps the monitor's state to TDLib's network type: no network is `None`
/// (TDLib stops trying to connect and resumes at once when the type
/// changes), a metered network counts as mobile, anything else as Wi-Fi.
/// Without a backend nothing is known, which is `Other`.
pub(crate) fn network_type(status: NetworkStatus) -> NetworkType {
    if !status.is_known {
        NetworkType::Other
    } else if !status.is_available {
        NetworkType::None
    } else if status.is_metered {
        NetworkType::Mobile
    } else {
        NetworkType::WiFi
    }
}

/// Reads the state of the default `gio::NetworkMonitor`.
pub(crate) fn network_status() -> NetworkStatus {
    use gtk::gio;
    use gtk::prelude::*;

    let monitor = gio::NetworkMonitor::default();
    NetworkStatus {
        is_known: monitor.type_().name() != "GNetworkMonitorBase",
        is_available: monitor.is_network_available(),
        is_metered: monitor.is_network_metered(),
    }
}

/// DMI fields vendors leave unset carry placeholder text instead of a name.
fn is_placeholder(value: &str) -> bool {
    const PLACEHOLDERS: [&str; 8] = [
        "to be filled by o.e.m.",
        "system product name",
        "system manufacturer",
        "default string",
        "not specified",
        "not applicable",
        "unknown",
        "none",
    ];
    let lower = value.to_ascii_lowercase();
    PLACEHOLDERS.contains(&lower.as_str())
}

/// Trims a sysfs or device-tree string (the device tree terminates with NUL)
/// and drops empty or placeholder values.
fn clean(value: &str) -> Option<String> {
    let value = value.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    (!value.is_empty() && !is_placeholder(value)).then(|| value.to_owned())
}

/// Picks the device model from what the system offers, best first: the
/// device-tree model (ARM phones and boards: "Pine64 PinePhone Pro"), the
/// DMI product name, optionally prefixed with the vendor ("LENOVO 20XW…"
/// becomes "LENOVO ThinkPad…" through the product family when it reads
/// better), then the host name.
pub(crate) fn pick_device_model(
    device_tree_model: Option<&str>,
    dmi_vendor: Option<&str>,
    dmi_product_family: Option<&str>,
    dmi_product_name: Option<&str>,
    host_name: Option<&str>,
) -> String {
    if let Some(model) = device_tree_model.and_then(clean) {
        return model;
    }

    let vendor = dmi_vendor.and_then(clean);
    // Some vendors (Lenovo) put a part number in the product name and the
    // marketing name in the family.
    let product = dmi_product_family
        .and_then(clean)
        .filter(|family| family.contains(' '))
        .or_else(|| dmi_product_name.and_then(clean));
    if let Some(product) = product {
        return match vendor {
            Some(vendor)
                if !product
                    .to_ascii_lowercase()
                    .contains(&vendor.to_ascii_lowercase()) =>
            {
                format!("{vendor} {product}")
            }
            _ => product,
        };
    }

    host_name
        .and_then(clean)
        .filter(|name| name != "localhost")
        .unwrap_or_else(|| "Desktop".to_owned())
}

/// Extracts `PRETTY_NAME` (falling back to `NAME`) from os-release text.
pub(crate) fn parse_os_release(text: &str) -> Option<String> {
    let field = |key: &str| {
        text.lines().find_map(|line| {
            let value = line.trim().strip_prefix(key)?.strip_prefix('=')?;
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .or_else(|| {
                    value
                        .strip_prefix('\'')
                        .and_then(|value| value.strip_suffix('\''))
                })
                .unwrap_or(value);
            // os-release escapes `"`, `$`, `` ` `` and `\` with a backslash.
            let mut unescaped = String::with_capacity(value.len());
            let mut chars = value.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    if let Some(next) = chars.next() {
                        unescaped.push(next);
                    }
                } else {
                    unescaped.push(c);
                }
            }
            let unescaped = unescaped.trim();
            (!unescaped.is_empty()).then(|| unescaped.to_owned())
        })
    };
    field("PRETTY_NAME").or_else(|| field("NAME"))
}

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// The device model for `setTdlibParameters`.
pub(crate) fn device_model() -> String {
    let host_name = gtk::glib::host_name();
    pick_device_model(
        read("/sys/firmware/devicetree/base/model")
            .or_else(|| read("/proc/device-tree/model"))
            .as_deref(),
        read("/sys/devices/virtual/dmi/id/sys_vendor").as_deref(),
        read("/sys/devices/virtual/dmi/id/product_family").as_deref(),
        read("/sys/devices/virtual/dmi/id/product_name").as_deref(),
        Some(host_name.as_str()),
    )
}

/// The system version for `setTdlibParameters`: the distribution's pretty
/// name. Inside Flatpak `/etc/os-release` describes the runtime, the host's
/// file is at `/run/host/os-release`.
pub(crate) fn system_version() -> String {
    ["/run/host/os-release", "/etc/os-release", "/usr/lib/os-release"]
        .iter()
        .find_map(|path| read(path).as_deref().and_then(parse_os_release))
        .or_else(|| gtk::glib::os_info("PRETTY_NAME").map(|name| name.to_string()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(is_known: bool, is_available: bool, is_metered: bool) -> NetworkStatus {
        NetworkStatus {
            is_known,
            is_available,
            is_metered,
        }
    }

    #[test]
    fn network_type_mapping() {
        assert_eq!(network_type(status(true, false, false)), NetworkType::None);
        // No network wins over a stale metered flag.
        assert_eq!(network_type(status(true, false, true)), NetworkType::None);
        assert_eq!(network_type(status(true, true, true)), NetworkType::Mobile);
        assert_eq!(network_type(status(true, true, false)), NetworkType::WiFi);
    }

    #[test]
    fn unknown_network_is_other() {
        // The fallback monitor claims the network is available; TDLib must
        // never be told `None` on its word, nor Wi-Fi.
        assert_eq!(network_type(status(false, true, false)), NetworkType::Other);
        assert_eq!(network_type(status(false, false, false)), NetworkType::Other);
    }

    #[test]
    fn device_tree_model_wins() {
        assert_eq!(
            pick_device_model(
                Some("Pine64 PinePhone Pro\0"),
                Some("ignored"),
                None,
                Some("ignored"),
                Some("phone"),
            ),
            "Pine64 PinePhone Pro"
        );
    }

    #[test]
    fn dmi_product_gets_the_vendor() {
        assert_eq!(
            pick_device_model(None, Some("Dell Inc.\n"), None, Some("XPS 13 9310\n"), None),
            "Dell Inc. XPS 13 9310"
        );
        // No doubled vendor.
        assert_eq!(
            pick_device_model(None, Some("Framework"), None, Some("Framework Laptop 13"), None),
            "Framework Laptop 13"
        );
    }

    #[test]
    fn marketing_family_beats_a_part_number() {
        assert_eq!(
            pick_device_model(
                None,
                Some("LENOVO"),
                Some("ThinkPad X1 Carbon Gen 9"),
                Some("20XW00A1GE"),
                None,
            ),
            "LENOVO ThinkPad X1 Carbon Gen 9"
        );
        // A one-word family ("Surface") says less than the product name.
        assert_eq!(
            pick_device_model(None, None, Some("Surface"), Some("Surface Laptop 4"), None),
            "Surface Laptop 4"
        );
    }

    #[test]
    fn placeholders_fall_back_to_the_host_name() {
        assert_eq!(
            pick_device_model(
                None,
                Some("To Be Filled By O.E.M."),
                Some("Default string"),
                Some("System Product Name"),
                Some("workstation"),
            ),
            "workstation"
        );
        assert_eq!(
            pick_device_model(None, None, None, None, Some("localhost")),
            "Desktop"
        );
        assert_eq!(pick_device_model(None, None, None, None, None), "Desktop");
    }

    #[test]
    fn os_release_pretty_name() {
        let text = "NAME=\"Fedora Linux\"\nVERSION_ID=41\nPRETTY_NAME=\"Fedora Linux 41 (Workstation Edition)\"\n";
        assert_eq!(
            parse_os_release(text).as_deref(),
            Some("Fedora Linux 41 (Workstation Edition)")
        );
    }

    #[test]
    fn os_release_fallbacks_and_quoting() {
        assert_eq!(
            parse_os_release("ID=alpine\nNAME=postmarketOS\n").as_deref(),
            Some("postmarketOS")
        );
        assert_eq!(
            parse_os_release("PRETTY_NAME='ALT Regular'\n").as_deref(),
            Some("ALT Regular")
        );
        assert_eq!(
            parse_os_release("PRETTY_NAME=\"A \\\"quoted\\\" name\"\n").as_deref(),
            Some("A \"quoted\" name")
        );
        // `NAME=` must not match `PRETTY_NAME=`'s suffix or other keys.
        assert_eq!(parse_os_release("CPE_NAME=\"cpe:/o:x\"\nID=x\n"), None);
        assert_eq!(parse_os_release("PRETTY_NAME=\"\"\n"), None);
    }
}
