//! Wired (802-3-ethernet) connection settings.
//!
//! This module holds the translation between the editor's plain-data model and
//! NetworkManager's D-Bus settings dictionaries. All parsing/validation lives
//! in pure functions so it can be tested without a system bus; the `NMClient`
//! methods at the bottom are thin `GetSettings`/`Update` calls.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, MutexGuard};

use anyhow::{Context, Result, bail};
use zbus::zvariant::{OwnedValue, Value};

use super::{
    IpConfig, IpMethod, IpRoute, NMClient, NmSnapshot, WiredConnectionCache, WiredConnectionInfo,
    WiredSettings, ipv4_dns_words, ipv6_dns_bytes, setting_bool, setting_str, setting_u64,
};

/// Wraps any D-Bus-encodable value in its owned form for a settings dictionary.
fn val<T: Into<Value<'static>>>(value: T) -> OwnedValue {
    value
        .into()
        .try_into_owned()
        .expect("network settings values are all D-Bus encodable")
}

/// Parses `address/prefix`, enforcing the prefix range of the chosen family.
pub fn parse_cidr(raw: &str, ipv6: bool) -> Result<(String, u8)> {
    let (address, prefix) = raw
        .split_once('/')
        .with_context(|| format!("expected CIDR notation (address/prefix): {raw}"))?;
    let address: IpAddr = address
        .trim()
        .parse()
        .with_context(|| format!("invalid IP address: {address}"))?;
    if address.is_ipv4() == ipv6 {
        bail!(
            "expected an IPv{} address: {address}",
            if ipv6 { 6 } else { 4 }
        );
    }
    let prefix: u8 = prefix
        .trim()
        .parse()
        .with_context(|| format!("invalid prefix length: {prefix}"))?;
    if prefix > if ipv6 { 128 } else { 32 } {
        bail!(
            "prefix length must be at most {}",
            if ipv6 { 128 } else { 32 }
        );
    }
    Ok((address.to_string(), prefix))
}

/// Parses a comma-separated list of bare IP addresses of one family.
pub fn parse_ip_list(raw: Option<&str>, ipv6: bool) -> Result<Vec<String>> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let ip: IpAddr = s
                .parse()
                .with_context(|| format!("invalid IP address: {s}"))?;
            if ip.is_ipv4() == ipv6 {
                bail!("expected an IPv{} address: {s}", if ipv6 { 6 } else { 4 });
            }
            Ok(ip.to_string())
        })
        .collect()
}

/// Parses the editor's route shorthand: `dest/prefix, next-hop, metric`, with
/// several routes separated by semicolons. Empty next-hop means on-link.
pub fn parse_routes(raw: Option<&str>, ipv6: bool) -> Result<Vec<IpRoute>> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    raw.split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|row| {
            let mut parts = row.split(',');
            let (address, prefix) = parse_cidr(parts.next().unwrap_or("").trim(), ipv6)?;
            let destination = format!("{address}/{prefix}");
            let next_hop = parts.next().unwrap_or("").trim();
            if !next_hop.is_empty() {
                let hop: IpAddr = next_hop
                    .parse()
                    .with_context(|| format!("invalid next hop: {next_hop}"))?;
                if hop.is_ipv4() == ipv6 {
                    bail!(
                        "next hop must be an IPv{} address",
                        if ipv6 { 6 } else { 4 }
                    );
                }
            }
            let metric = match parts.next().map(str::trim) {
                Some("") | None => None,
                Some(value) => Some(
                    value
                        .parse::<u32>()
                        .with_context(|| format!("invalid route metric: {value}"))?,
                ),
            };
            Ok(IpRoute {
                destination,
                next_hop: next_hop.to_string(),
                metric,
            })
        })
        .collect()
}

/// Validates a cloned MAC address. NetworkManager also accepts the special
/// values `random` and `stable`, which are passed through verbatim.
pub fn validate_mac(raw: &str) -> Result<()> {
    if raw.is_empty() || matches!(raw.to_ascii_lowercase().as_str(), "random" | "stable") {
        return Ok(());
    }
    let bytes: Vec<&str> = raw.split(':').collect();
    if bytes.len() != 6
        || bytes
            .iter()
            .any(|b| b.len() != 2 || !b.chars().all(|c| c.is_ascii_hexdigit()))
    {
        bail!("MAC address must be six colon-separated hex bytes, random or stable");
    }
    Ok(())
}

impl WiredSettings {
    /// Validates every user-entered field, returning the first problem in a
    /// form the UI can show verbatim.
    pub fn validate(&self) -> Result<()> {
        if self.id.trim().is_empty() {
            bail!("Profile name cannot be empty");
        }
        if self.interface.contains(char::is_whitespace) {
            bail!("Interface name cannot contain spaces");
        }
        validate_mac(&self.cloned_mac)?;
        if let Some(mtu) = self.mtu
            && !(128..=65_536).contains(&mtu)
        {
            bail!("MTU must be between 128 and 65536");
        }

        for (config, ipv6) in [(&self.ipv4, false), (&self.ipv6, true)] {
            for address in &config.addresses {
                parse_cidr(address, ipv6)?;
            }
            if !config.gateway.is_empty() {
                let gateway: IpAddr = config
                    .gateway
                    .trim()
                    .parse()
                    .with_context(|| format!("invalid gateway: {}", config.gateway))?;
                if gateway.is_ipv4() == ipv6 {
                    bail!("gateway must be an IPv{} address", if ipv6 { 6 } else { 4 });
                }
            }
            parse_ip_list(Some(&config.dns_text()), ipv6)?;
            parse_routes(Some(&config.routes_text()), ipv6)?;
            if config.method == IpMethod::Manual && config.addresses.is_empty() {
                bail!(
                    "Manual IPv{} requires at least one address",
                    if ipv6 { 6 } else { 4 }
                );
            }
        }
        Ok(())
    }

    /// Builds the complete settings dictionary for `AddConnection` / `Update`.
    pub fn sections(&self) -> Result<HashMap<String, HashMap<String, OwnedValue>>> {
        self.validate()?;
        let mut sections = HashMap::new();

        let mut connection = HashMap::new();
        connection.insert("type".to_string(), val("802-3-ethernet".to_string()));
        connection.insert("id".to_string(), val(self.id.clone()));
        connection.insert("autoconnect".to_string(), val(self.autoconnect));
        if !self.interface.is_empty() {
            connection.insert("interface-name".to_string(), val(self.interface.clone()));
        }
        sections.insert("connection".to_string(), connection);

        let mut ethernet = HashMap::new();
        if let Some(mac) = encode_cloned_mac(&self.cloned_mac) {
            ethernet.insert("cloned-mac-address".to_string(), mac);
        }
        if let Some(mtu) = self.mtu {
            ethernet.insert("mtu".to_string(), val(mtu));
        }
        sections.insert("802-3-ethernet".to_string(), ethernet);

        sections.insert("ipv4".to_string(), ip_sections(&self.ipv4, false)?);
        sections.insert("ipv6".to_string(), ip_sections(&self.ipv6, true)?);
        Ok(sections)
    }
}

/// Converts one family's editor model into an NM `ipv4`/`ipv6` section.
fn ip_sections(config: &IpConfig, ipv6: bool) -> Result<HashMap<String, OwnedValue>> {
    let mut section = HashMap::new();
    section.insert("method".to_string(), val(config.method.as_nm().to_string()));

    if config.method.uses_manual_settings() {
        let mut addresses = Vec::new();
        for raw in &config.addresses {
            let (address, prefix) = parse_cidr(raw, ipv6)?;
            let mut entry = HashMap::new();
            entry.insert("address".to_string(), val(address));
            entry.insert("prefix".to_string(), val(u32::from(prefix)));
            addresses.push(entry);
        }
        section.insert("address-data".to_string(), val(addresses));
        if !config.gateway.is_empty() {
            section.insert("gateway".to_string(), val(config.gateway.clone()));
        }
    }

    let dns = parse_ip_list(Some(&config.dns_text()), ipv6)?;
    if !dns.is_empty() {
        let words: Vec<IpAddr> = dns
            .iter()
            .filter_map(|s| s.parse::<IpAddr>().ok())
            .collect();
        if ipv6 {
            section.insert("dns".to_string(), val(ipv6_dns_bytes(&words)));
        } else {
            section.insert("dns".to_string(), val(ipv4_dns_words(&words)));
        }
    }

    let search: Vec<String> = config
        .search_domains
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if !search.is_empty() {
        section.insert("dns-search".to_string(), val(search));
    }

    let routes = parse_routes(Some(&config.routes_text()), ipv6)?;
    if !routes.is_empty() {
        let mut rows = Vec::new();
        for route in routes {
            let (address, prefix) = parse_cidr(&route.destination, ipv6)?;
            let mut row = HashMap::new();
            // NM stores the destination of both families as a textual address
            // in `route-data`; only the legacy binary `routes` property uses
            // raw bytes.
            row.insert("dest".to_string(), val(address));
            row.insert("prefix".to_string(), val(u32::from(prefix)));
            if !route.next_hop.is_empty() {
                row.insert("next-hop".to_string(), val(route.next_hop));
            }
            if let Some(metric) = route.metric {
                row.insert("metric".to_string(), val(metric));
            }
            rows.push(row);
        }
        section.insert("route-data".to_string(), val(rows));
    }

    if let Some(metric) = config.route_metric {
        section.insert("route-metric".to_string(), val(metric));
    }
    if !config.dhcp_client_id.is_empty() {
        section.insert(
            "dhcp-client-id".to_string(),
            val(config.dhcp_client_id.clone()),
        );
    }
    if !config.dhcp_hostname.is_empty() {
        section.insert(
            "dhcp-hostname".to_string(),
            val(config.dhcp_hostname.clone()),
        );
    }
    if let Some(send) = config.dhcp_send_hostname {
        section.insert("dhcp-send-hostname".to_string(), val(send));
    }
    Ok(section)
}

/// Encodes `802-3-ethernet.cloned-mac-address` in the `ay` form NM expects: six
/// raw bytes for a literal address, or the ASCII spelling of a special value
/// such as `random` / `stable`. Returns `None` when the field is left blank so
/// the key is omitted instead of clearing the property.
fn encode_cloned_mac(raw: &str) -> Option<OwnedValue> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if matches!(raw.to_ascii_lowercase().as_str(), "random" | "stable") {
        return Some(val(raw.to_ascii_lowercase().into_bytes()));
    }
    let bytes: Option<Vec<u8>> = raw
        .split(':')
        .map(|byte| u8::from_str_radix(byte, 16).ok())
        .collect();
    bytes.map(val)
}

/// Decodes `cloned-mac-address` back into the editor's text form. NM stores a
/// literal address as its six raw bytes but the special values as the ASCII
/// spelling of the word, so those have to be recognised first — `random` and
/// `stable` are themselves six bytes long and would otherwise look like an
/// address.
fn decode_cloned_mac(section: &HashMap<String, OwnedValue>) -> String {
    let Some(value) = section
        .get("cloned-mac-address")
        .and_then(|v| v.try_clone().ok())
    else {
        return String::new();
    };
    let Ok(bytes) = Vec::<u8>::try_from(value) else {
        return String::new();
    };
    if let Ok(word) = String::from_utf8(bytes.clone())
        && matches!(
            word.as_str(),
            "random" | "stable" | "permanent" | "preserve"
        )
    {
        return word;
    }
    match bytes.as_slice() {
        [a, b, c, d, e, f] => format!("{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}"),
        _ => String::new(),
    }
}

/// Reads a string list out of a settings section, tolerating keys NM omits.
fn strings(section: &HashMap<String, OwnedValue>, key: &str) -> Vec<String> {
    section
        .get(key)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<String>::try_from(v).ok())
        .unwrap_or_default()
}

/// NM exports most numeric settings as `u`, but `route-metric` comes back as
/// `x` (signed 64-bit) and older properties may use `t`. Accept the signed and
/// unsigned spellings rather than silently dropping the value.
fn u32_value(section: &HashMap<String, OwnedValue>, key: &str) -> Option<u32> {
    let value = section.get(key)?.try_clone().ok()?;
    if let Ok(small) = u32::try_from(value.clone()) {
        return Some(small);
    }
    if let Ok(signed) = i64::try_from(value.clone()) {
        return u32::try_from(signed).ok();
    }
    u64::try_from(value)
        .ok()
        .and_then(|wide| u32::try_from(wide).ok())
}

fn u32s(section: &HashMap<String, OwnedValue>, key: &str) -> Vec<u32> {
    section
        .get(key)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<u32>::try_from(v).ok())
        .unwrap_or_default()
}

fn byte_arrays(section: &HashMap<String, OwnedValue>, key: &str) -> Vec<Vec<u8>> {
    section
        .get(key)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<Vec<u8>>::try_from(v).ok())
        .unwrap_or_default()
}

fn structs(section: &HashMap<String, OwnedValue>, key: &str) -> Vec<HashMap<String, OwnedValue>> {
    section
        .get(key)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<HashMap<String, OwnedValue>>::try_from(v).ok())
        .unwrap_or_default()
}

fn decode_ip_config(section: Option<&HashMap<String, OwnedValue>>, ipv6: bool) -> IpConfig {
    let Some(section) = section else {
        return IpConfig {
            method: IpMethod::Auto,
            ..IpConfig::default()
        };
    };

    let addresses = structs(section, "address-data")
        .iter()
        .filter_map(|entry| {
            let address = setting_str(entry, "address")?;
            let prefix = u32_value(entry, "prefix").unwrap_or(0);
            Some(format!("{address}/{prefix}"))
        })
        .collect();

    let dns: Vec<String> = if ipv6 {
        byte_arrays(section, "dns")
            .into_iter()
            .filter_map(|bytes| {
                let octets: [u8; 16] = bytes.try_into().ok()?;
                Some(IpAddr::V6(Ipv6Addr::from(octets)).to_string())
            })
            .collect()
    } else {
        u32s(section, "dns")
            .into_iter()
            .map(|word| IpAddr::V4(Ipv4Addr::from(word.to_ne_bytes())).to_string())
            .collect()
    };

    let routes = structs(section, "route-data")
        .iter()
        .filter_map(|row| {
            let destination = setting_str(row, "dest")?;
            let prefix = u32_value(row, "prefix").unwrap_or(0);
            Some(IpRoute {
                destination: format!("{destination}/{prefix}"),
                next_hop: setting_str(row, "next-hop").unwrap_or_default(),
                metric: u32_value(row, "metric"),
            })
        })
        .collect();

    IpConfig {
        method: IpMethod::from_nm(&setting_str(section, "method").unwrap_or_default(), ipv6),
        addresses,
        gateway: setting_str(section, "gateway").unwrap_or_default(),
        dns,
        search_domains: strings(section, "dns-search"),
        routes,
        route_metric: u32_value(section, "route-metric"),
        dhcp_client_id: setting_str(section, "dhcp-client-id").unwrap_or_default(),
        dhcp_hostname: setting_str(section, "dhcp-hostname").unwrap_or_default(),
        dhcp_send_hostname: section
            .get("dhcp-send-hostname")
            .and_then(|v| v.try_clone().ok())
            .and_then(|v| bool::try_from(v).ok()),
    }
}

impl NMClient {
    /// Saved wired profiles described by `snapshot`, cached by profile version.
    pub async fn wired_connections(
        &self,
        snapshot: &NmSnapshot,
    ) -> Result<Arc<[WiredConnectionInfo]>> {
        let versions = snapshot.connection_versions();
        if let Some(cached) = self.cached_wired_connections(&versions) {
            return Ok(cached);
        }

        let mut profiles = Vec::new();
        for (path, _) in &versions {
            let Ok(settings) = self.get_connection_settings(path).await else {
                continue;
            };
            let Some(connection) = settings.get("connection") else {
                continue;
            };
            if setting_str(connection, "type").as_deref() != Some("802-3-ethernet") {
                continue;
            }

            profiles.push(WiredConnectionInfo {
                path: path.clone(),
                id: setting_str(connection, "id").unwrap_or_default(),
                uuid: setting_str(connection, "uuid").unwrap_or_default(),
                autoconnect: setting_bool(connection, "autoconnect").unwrap_or(true),
                timestamp: setting_u64(connection, "timestamp").unwrap_or(0),
                settings: WiredSettings {
                    id: setting_str(connection, "id").unwrap_or_default(),
                    interface: setting_str(connection, "interface-name").unwrap_or_default(),
                    autoconnect: setting_bool(connection, "autoconnect").unwrap_or(true),
                    cloned_mac: settings
                        .get("802-3-ethernet")
                        .map(decode_cloned_mac)
                        .unwrap_or_default(),
                    mtu: settings
                        .get("802-3-ethernet")
                        .and_then(|s| u32_value(s, "mtu")),
                    ipv4: decode_ip_config(settings.get("ipv4"), false),
                    ipv6: decode_ip_config(settings.get("ipv6"), true),
                },
            });
        }

        profiles.sort_by(|a, b| {
            b.timestamp
                .cmp(&a.timestamp)
                .then_with(|| a.id.to_lowercase().cmp(&b.id.to_lowercase()))
        });

        let profiles: Arc<[WiredConnectionInfo]> = profiles.into();
        self.store_wired_connections(versions, &profiles);
        Ok(profiles)
    }

    /// Convenience wrapper for callers that don't hold a snapshot.
    pub async fn get_wired_connections(&self) -> Result<Arc<[WiredConnectionInfo]>> {
        let snapshot = NmSnapshot::fetch(self).await?;
        self.wired_connections(&snapshot).await
    }

    /// Reads one profile into the editable model. Bypasses the cache so the
    /// editor always opens against the latest saved settings.
    pub async fn wired_settings(&self, path: &str) -> Result<WiredSettings> {
        let settings = self
            .get_connection_settings(path)
            .await
            .with_context(|| format!("reading connection {path}"))?;
        let connection = settings
            .get("connection")
            .context("profile has no connection section")?;
        if setting_str(connection, "type").as_deref() != Some("802-3-ethernet") {
            bail!("connection is not a wired Ethernet profile");
        }

        Ok(WiredSettings {
            id: setting_str(connection, "id").unwrap_or_default(),
            interface: setting_str(connection, "interface-name").unwrap_or_default(),
            autoconnect: setting_bool(connection, "autoconnect").unwrap_or(true),
            cloned_mac: settings
                .get("802-3-ethernet")
                .map(decode_cloned_mac)
                .unwrap_or_default(),
            mtu: settings
                .get("802-3-ethernet")
                .and_then(|s| u32_value(s, "mtu")),
            ipv4: decode_ip_config(settings.get("ipv4"), false),
            ipv6: decode_ip_config(settings.get("ipv6"), true),
        })
    }

    fn cached_wired_connections(
        &self,
        versions: &[(String, Option<u64>)],
    ) -> Option<Arc<[WiredConnectionInfo]>> {
        let guard = self.lock_wired_connection_cache();
        let cache = guard.as_ref()?;
        (cache.versions == versions).then(|| Arc::clone(&cache.connections))
    }

    fn store_wired_connections(
        &self,
        versions: Vec<(String, Option<u64>)>,
        profiles: &Arc<[WiredConnectionInfo]>,
    ) {
        if versions.iter().any(|(_, version)| version.is_none()) {
            return;
        }
        *self.lock_wired_connection_cache() = Some(WiredConnectionCache {
            versions,
            connections: Arc::clone(profiles),
        });
    }

    fn lock_wired_connection_cache(&self) -> MutexGuard<'_, Option<WiredConnectionCache>> {
        self.wired_connection_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cidr(raw: &str, ipv6: bool) -> (String, u8) {
        parse_cidr(raw, ipv6).expect("valid CIDR")
    }

    #[test]
    fn parse_cidr_accepts_both_families() {
        assert_eq!(cidr("192.168.1.20/24", false), ("192.168.1.20".into(), 24));
        assert_eq!(cidr("2001:db8::1/64", true), ("2001:db8::1".into(), 64));
        assert!(parse_cidr("10.0.0.1", false).is_err());
        assert!(parse_cidr("10.0.0.1/33", false).is_err());
        assert!(parse_cidr("2001:db8::1/129", true).is_err());
        assert!(parse_cidr("2001:db8::1/64", false).is_err());
    }

    #[test]
    fn parse_ip_list_trims_and_rejects_wrong_family() {
        assert_eq!(
            parse_ip_list(Some(" 1.1.1.1, 8.8.8.8 "), false).unwrap(),
            vec!["1.1.1.1", "8.8.8.8"]
        );
        assert!(parse_ip_list(Some("1.1.1.1, 2001:db8::1"), false).is_err());
        assert!(parse_ip_list(Some("nope"), false).is_err());
    }

    #[test]
    fn parse_routes_handles_onlink_via_and_metric() {
        let routes = parse_routes(
            Some("10.0.0.0/24, , ;192.168.5.0/24, 192.168.1.1, 100"),
            false,
        )
        .unwrap();
        assert_eq!(routes.len(), 2);
        assert_eq!(routes[0].destination, "10.0.0.0/24");
        assert_eq!(routes[0].next_hop, "");
        assert_eq!(routes[0].metric, None);
        assert_eq!(routes[1].destination, "192.168.5.0/24");
        assert_eq!(routes[1].next_hop, "192.168.1.1");
        assert_eq!(routes[1].metric, Some(100));
    }

    #[test]
    fn parse_routes_rejects_bad_gateway_and_prefix() {
        assert!(parse_routes(Some("10.0.0.0/24, 2001:db8::1, 10"), false).is_err());
        assert!(parse_routes(Some("10.0.0.0/33"), false).is_err());
        assert!(parse_routes(Some("10.0.0.0/24, , abc"), false).is_err());
    }

    #[test]
    fn validate_mac_allows_special_values_and_real_addresses() {
        for ok in ["", "random", "STABLE", "00:1a:2b:3c:4d:5e"] {
            assert!(validate_mac(ok).is_ok(), "{ok}");
        }
        for bad in [
            "00:1a:2b:3c:4d",
            "00:1a:2b:3c:4d:5e:6f",
            "aa:bb:cc:dd:ee:zz",
        ] {
            assert!(validate_mac(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn settings_round_trip_manual_ipv4_fields() {
        let mut profile = WiredSettings {
            id: "Desk".into(),
            interface: "enp3s0".into(),
            autoconnect: true,
            cloned_mac: "00:11:22:33:44:55".into(),
            mtu: Some(1500),
            ..WiredSettings::default()
        };
        profile.ipv4 = IpConfig {
            method: IpMethod::Manual,
            addresses: vec!["192.168.1.20/24".into()],
            gateway: "192.168.1.1".into(),
            dns: vec!["1.1.1.1".into(), "8.8.8.8".into()],
            search_domains: vec!["lan".into()],
            routes: vec![IpRoute {
                destination: "10.0.0.0/24".into(),
                next_hop: "192.168.1.1".into(),
                metric: Some(100),
            }],
            route_metric: Some(50),
            dhcp_client_id: String::new(),
            dhcp_hostname: String::new(),
            dhcp_send_hostname: None,
        };

        let sections = profile.sections().expect("valid settings");
        let ipv4 = &sections["ipv4"];
        assert_eq!(setting_str(ipv4, "method").as_deref(), Some("manual"));
        assert_eq!(setting_str(ipv4, "gateway").as_deref(), Some("192.168.1.1"));
        assert_eq!(strings(ipv4, "dns-search"), vec!["lan"]);
        assert_eq!(u32s(ipv4, "dns").len(), 2);
        assert_eq!(structs(ipv4, "address-data").len(), 1);
        assert_eq!(structs(ipv4, "route-data").len(), 1);
        assert_eq!(u32_value(ipv4, "route-metric"), Some(50));
    }

    #[test]
    fn manual_method_requires_an_address() {
        let mut profile = WiredSettings {
            id: "Desk".into(),
            ..WiredSettings::default()
        };
        profile.ipv4.method = IpMethod::Manual;
        assert!(profile.sections().is_err());
        profile.ipv4.addresses.push("10.0.0.5/24".into());
        assert!(profile.sections().is_ok());
    }

    #[test]
    fn ipv6_sections_encode_dns_and_routes_as_bytes() {
        let mut profile = WiredSettings {
            id: "Desk".into(),
            ..WiredSettings::default()
        };
        profile.ipv6.method = IpMethod::Manual;
        profile.ipv6.addresses.push("2001:db8::5/64".into());
        profile.ipv6.dns.push("2001:4860:4860::8888".into());
        profile.ipv6.routes.push(IpRoute {
            destination: "2001:db8:1::/48".into(),
            next_hop: "2001:db8::1".into(),
            metric: None,
        });

        let sections = profile.sections().expect("valid settings");
        let ipv6 = &sections["ipv6"];
        assert_eq!(byte_arrays(ipv6, "dns")[0].len(), 16);
        let routes = structs(ipv6, "route-data");
        assert_eq!(routes.len(), 1);
        // NM reads/writes the destination of both families as text.
        assert_eq!(
            setting_str(&routes[0], "dest").as_deref(),
            Some("2001:db8:1::")
        );
        assert_eq!(u32_value(&routes[0], "prefix"), Some(48));
    }

    #[test]
    fn ipv6_route_destination_round_trips_as_text() {
        let mut ipv6 = HashMap::new();
        ipv6.insert("method".to_string(), val("manual".to_string()));
        ipv6.insert(
            "route-data".to_string(),
            val(vec![HashMap::from([
                ("dest".to_string(), val("2001:db8:1::".to_string())),
                ("prefix".to_string(), val(48u32)),
                ("next-hop".to_string(), val("2001:db8::1".to_string())),
            ])]),
        );
        let decoded = decode_ip_config(Some(&ipv6), true);
        assert_eq!(decoded.routes.len(), 1);
        assert_eq!(decoded.routes[0].destination, "2001:db8:1::/48");
        assert_eq!(decoded.routes[0].next_hop, "2001:db8::1");
    }

    #[test]
    fn address_and_route_prefixes_are_encoded_as_u32() {
        // NetworkManager rejects `ay`/`y` for `prefix` with
        // "IP address requires fields \"address\" and \"prefix\"".
        let mut profile = WiredSettings {
            id: "Desk".into(),
            ..WiredSettings::default()
        };
        profile.ipv4.method = IpMethod::Manual;
        profile.ipv4.addresses.push("192.168.1.20/24".into());
        profile.ipv4.routes.push(IpRoute {
            destination: "10.0.0.0/24".into(),
            next_hop: String::new(),
            metric: None,
        });

        let sections = profile.sections().expect("valid settings");
        let address = &structs(&sections["ipv4"], "address-data")[0];
        assert_eq!(
            address["prefix"]
                .try_clone()
                .unwrap()
                .value_signature()
                .to_string(),
            "u"
        );
        let route = &structs(&sections["ipv4"], "route-data")[0];
        assert_eq!(
            route["prefix"]
                .try_clone()
                .unwrap()
                .value_signature()
                .to_string(),
            "u"
        );
    }

    #[test]
    fn cloned_mac_is_encoded_as_bytes_and_decoded_back() {
        let literal = encode_cloned_mac("00:1A:2B:3C:4D:5E").expect("literal mac");
        assert_eq!(
            Vec::<u8>::try_from(literal).unwrap(),
            vec![0x00, 0x1a, 0x2b, 0x3c, 0x4d, 0x5e]
        );

        let special = encode_cloned_mac("RANDOM").expect("special value");
        assert_eq!(Vec::<u8>::try_from(special).unwrap(), b"random".to_vec());

        assert!(encode_cloned_mac("").is_none());

        let mut section = HashMap::new();
        section.insert(
            "cloned-mac-address".to_string(),
            val(vec![0x00u8, 0x1a, 0x2b, 0x3c, 0x4d, 0x5e]),
        );
        assert_eq!(decode_cloned_mac(&section), "00:1a:2b:3c:4d:5e");

        section.insert("cloned-mac-address".to_string(), val(b"stable".to_vec()));
        assert_eq!(decode_cloned_mac(&section), "stable");
    }

    #[test]
    fn u32_value_accepts_the_int64_route_metric_nm_returns() {
        let mut section = HashMap::new();
        section.insert("route-metric".to_string(), val(700i64));
        assert_eq!(u32_value(&section, "route-metric"), Some(700));

        section.insert("route-metric".to_string(), val(-1i64));
        assert_eq!(u32_value(&section, "route-metric"), None);
    }

    #[test]
    fn route_metric_round_trips_through_decode() {
        let mut ipv4 = HashMap::new();
        ipv4.insert("method".to_string(), val("auto".to_string()));
        ipv4.insert("route-metric".to_string(), val(700i64));
        let decoded = decode_ip_config(Some(&ipv4), false);
        assert_eq!(decoded.route_metric, Some(700));
    }
}
