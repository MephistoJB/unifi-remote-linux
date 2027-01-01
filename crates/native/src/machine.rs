use proto::setup::{Agent, PLATFORM, mac_address, version_field};
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
fn output(cmd: &str, arg: &str) -> String {
    std::process::Command::new(cmd)
        .arg(arg)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default()
}
pub fn user_agent() -> String {
    format!("Northstar/{VERSION} (macOS; {})", std::env::consts::ARCH)
}
pub fn agent() -> Agent {
    Agent {
        version: version_field(VERSION),
        platform: PLATFORM,
        os_version: version_field(&output("/usr/bin/sw_vers", "-productVersion")),
        arch: if cfg!(target_arch = "x86_64") {
            "x64"
        } else {
            "arm64"
        },
    }
}
pub fn mac_addresses() -> Vec<String> {
    // Report hardware ports once each so pairing can match either Ethernet or Wi-Fi.
    let mut out = Vec::new();
    for line in output("/usr/sbin/networksetup", "-listallhardwareports").lines() {
        if let Some(addr) = line
            .strip_prefix("Ethernet Address: ")
            .and_then(mac_address)
        {
            if !out.contains(&addr) && addr != "00:00:00:00:00:00" {
                out.push(addr)
            }
        }
    }
    out
}
