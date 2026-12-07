# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.1] - 2026-12-07

### Added
- Prebuilt `.deb` and `.rpm` packages on the release page, for x86_64 and
  aarch64. They install `/usr/bin/wlctl-ethernet` and depend on
  `networkmanager`

## [0.2.0] - 2026-12-07

### Added
- Ethernet is now the default view and the app starts on machines with no WiFi
  adapter; WiFi Station/AP remain selectable with `Ctrl+R` when hardware exists
- Wired connection manager: list saved `802-3-ethernet` profiles with live
  state, connect/disconnect, autoconnect toggle and deletion with confirmation
- Wired connection editor (`n` / `e`) for profile name, interface binding,
  cloned MAC, MTU, IPv4/IPv6 method, static addresses, gateway, DNS, search
  domains, static routes, route metric and DHCP options. Changes are written
  with NetworkManager's `AddConnection`/`Update` D-Bus calls and reactivated
- `wlctl-ethernet doctor` falls back to the wired device on systems without WiFi

### Changed
- Default config `mode` is `ethernet`; new `[ethernet]` section binds the
  `new`, `edit`, `delete` and `autoconnect` shortcuts
- Binary is renamed to `wlctl-ethernet` (the library crate keeps the `wlctl`
  name)

### Fixed
- Saving a profile from the wired editor could fail with
  `Ipv4.address-data: IP address requires fields "address" and "prefix"`.
  The address and route prefix length were sent with the wrong D-Bus type
- Setting a cloned MAC address failed because the value was sent as a string
  instead of a byte array; `random` and `stable` were rejected too
- IPv6 static routes could not be saved for the same prefix-length reason, and
  the destination was encoded in the legacy binary form
- Editing a profile silently dropped its route metric, because NetworkManager
  returns the value as a 64-bit signed integer and the reader only accepted
  unsigned types

## [0.1.10] - 2026-08-20

### Added
- `refresh_interval_ms` config option controlling how often the UI re-reads
  NetworkManager (defaults to 1000, floored at 250)

### Changed
- Read NetworkManager state from a single ObjectManager snapshot per refresh
  instead of one D-Bus round trip per object. Idle CPU drops sharply on
  machines with many saved profiles — per-refresh D-Bus work measured at 8.6ms
  before and ~1ms after
- Cache saved WiFi profiles and re-read them only when NetworkManager reports a
  new `VersionId`

### Fixed
- Notifications expire on elapsed time rather than refresh ticks, so their
  lifetime no longer stretches when the refresh interval is slowed
- Expired notifications are dropped before every draw, not only when a refresh
  tick fires

### Credits
- Idle CPU investigation and the initial batching work by
  [@Macavirus](https://github.com/Macavirus)

## [0.1.9] - 2026-06-28

### Added
- Show which link carries internet traffic: when WiFi and Ethernet are both up,
  the active default-route link is highlighted in green, with a box-footer
  caption naming it
- Switch the internet path with `u` — make the Ethernet row or connected WiFi
  the default route while keeping the other link up
- Filter the New Networks scan list by SSID with `/`
- Device box footer shows the active adapter's LAN IP (handy for SSH)

### Fixed
- Surface WiFi connect outcomes as notifications: report success, wrong
  password, SSID-not-found (out of range), and timeouts instead of failing
  silently
- Validate WPA/WPA2 passphrase length (8+ characters) before connecting,
  matching the existing hotspot check
- Esc now clears an applied SSID filter on the New Networks list
- Show Ethernet status when the WiFi radio is off, and the WiFi connected
  indicator when Ethernet is also active

## [0.1.8] - 2026-06-16

### Added
- VPN connections modal (press `v`): list saved VPN/WireGuard profiles and
  toggle them on/off
- Toggle a profile's autoconnect (`a`) and delete profiles (`d`) from the modal
- Always-on badge in the top-right showing active tunnels, plus assigned IP and
  uptime for the selected tunnel
- Import a WireGuard config with `i` — paste it directly or point at a `.conf`
  file (creates the NetworkManager profile, no `nmcli` needed)

## [0.1.4] - 2026-02-15

### Added
- Hidden network connection support (press `h` on New Networks)
- All-in-one dialog with SSID, security type, and password fields

### Fixed
- WPA3 now uses correct `sae` key management instead of `wpa-psk`

## [0.1.0] - 2024-12-24

### Added
- Initial release as `wlctl`
- NetworkManager D-Bus integration (replacing iwd)
- WPA Enterprise (802.1X) support via D-Bus API
- Station mode for WiFi client operations
- Access Point mode for hotspot functionality
- QR Code network sharing
- Known networks management
- Unit tests for core types

### Changed
- Migrated from iwd to NetworkManager backend
- Config location moved to `~/.config/wlctl/config.toml`
- 802.1X auth no longer requires root (uses D-Bus/PolicyKit)

### Credits
- Forked from [pythops/impala](https://github.com/pythops/impala)
