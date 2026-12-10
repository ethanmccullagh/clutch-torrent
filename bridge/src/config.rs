//! Reads values from the WireGuard config.

use base64::{engine::general_purpose, Engine as _};
use ini::Ini;
use smoltcp::wire::Ipv4Address;
use std::str::FromStr;

/// Decode a Base64 WireGuard key.
pub fn decode_key(b64: &str) -> Result<[u8; 32], String> {
    let bytes = general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| format!("Base64 error: {}", e))?;
    bytes
        .try_into()
        .map_err(|_| "Key must be 32 bytes".to_string())
}

/// The config's DNS server, which is also the VPN gateway.
pub fn dns_server(conf: &Ini) -> Ipv4Address {
    first_ipv4(conf, "DNS")
}

/// The first IPv4 entry of a comma-separated `[Interface]` key; configs often list IPv6 entries too.
pub(crate) fn first_ipv4<T: FromStr>(conf: &Ini, key: &str) -> T {
    conf.get_from(Some("Interface"), key)
        .unwrap_or_else(|| panic!("config is missing [Interface] {key}"))
        .split(',')
        .find_map(|entry| entry.trim().parse().ok())
        .unwrap_or_else(|| panic!("[Interface] {key} has no IPv4 entry"))
}

#[cfg(test)]
mod config_tests {
    use super::*;
    use smoltcp::wire::Ipv4Cidr;

    #[test]
    fn first_ipv4_skips_ipv6_entries() {
        let conf = Ini::load_from_str(
            "[Interface]\nAddress = fd00::2/128, 10.2.0.2/32\nDNS = 2606:4700::1111, 10.2.0.1, 1.1.1.1\n",
        )
        .unwrap();
        let addr: Ipv4Cidr = first_ipv4(&conf, "Address");
        assert_eq!(addr.to_string(), "10.2.0.2/32");
        assert_eq!(dns_server(&conf), Ipv4Address::new(10, 2, 0, 1));
    }
}
