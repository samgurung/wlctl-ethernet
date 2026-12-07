<div align="center">
  <h1>wlctl-ethernet</h1>
  <p>Ethernet-first TUI for NetworkManager — for desktops with no WiFi card.</p>
</div>

## Why

`wlctl` was a WiFi TUI built on NetworkManager. This fork keeps its UI and
NetworkManager integration but turns the wired connection into the main event:
you can list, create, edit, activate and delete Ethernet profiles without
leaving the terminal. It starts normally on a machine with **no WiFi device at
all** — the upstream app refused to launch there.

Everything is done over NetworkManager's D-Bus API. No `nmcli`, no hand-editing
`/etc/NetworkManager/system-connections`, and the profiles you create show up in
the GNOME/KDE network settings GUI (and vice versa).

## Features

- **Wired connection manager** (default view): saved Ethernet profiles, live
  link state, interface/IP summary, connect/disconnect, autoconnect, delete.
- **Connection editor** covering the settings people actually change in the NM
  GUI: profile name, interface binding, autoconnect, cloned MAC, MTU, IPv4/IPv6
  method (automatic / manual / link-local / shared / disabled / ignored),
  static addresses, gateway, DNS servers, search domains, static routes, route
  metric and the usual DHCP options.
- Works with **no WiFi hardware**; WiFi Station/AP modes are still available via
  `Ctrl+R` on machines that do have an adapter.
- VPN / WireGuard modal, QR sharing, hidden networks, speed test and the
  `doctor` diagnostic command are inherited from upstream.
- Every shortcut is rebindable.

## Install

Prebuilt packages for x86_64 and aarch64 are on the
[releases page](https://github.com/samgurung/wlctl-ethernet/releases/latest).

```sh
# Debian / Ubuntu
curl -LO https://github.com/samgurung/wlctl-ethernet/releases/latest/download/wlctl-ethernet_0.2.1_amd64.deb
sudo apt install ./wlctl-ethernet_0.2.1_amd64.deb

# Fedora / RHEL / openSUSE
sudo dnf install https://github.com/samgurung/wlctl-ethernet/releases/latest/download/wlctl-ethernet-0.2.1-1.x86_64.rpm

# any distribution, from the static tarball
curl -LO https://github.com/samgurung/wlctl-ethernet/releases/latest/download/wlctl-ethernet-0.2.1-x86_64-unknown-linux-musl.tar.gz
tar -xzf wlctl-ethernet-0.2.1-x86_64-unknown-linux-musl.tar.gz
sudo install -m 0755 wlctl-ethernet-0.2.1-x86_64-unknown-linux-musl/wlctl-ethernet /usr/local/bin/
```

On ARM, swap `amd64`/`x86_64` for `arm64`/`aarch64` in the file names. The
binaries are statically linked against musl, so the tarball runs on any Linux
distribution. Every release also ships a `checksums.txt`.

```sh
# from source
git clone https://github.com/samgurung/wlctl-ethernet && cd wlctl-ethernet
cargo build --release

# Nix (run without installing)
nix run github:samgurung/wlctl-ethernet
```

Requires a running NetworkManager. Nerd Fonts are optional, for icons.

## Usage

`wlctl-ethernet` opens the wired view. `wlctl-ethernet doctor` diagnoses the
active link (WiFi if present, otherwise Ethernet).

### Wired connections (default view)

| Action | Key |
|---|---|
| Move | `j` `k` / arrows |
| Connect / disconnect | `Enter` / `Space` |
| New connection | `n` |
| Edit selected connection | `e` |
| Delete selected connection (confirm `y`/`n`) | `d` |
| Toggle autoconnect | `t` |
| Switch view (Ethernet / Station / AP) | `Ctrl+R` |
| VPN connections | `v` |
| Doctor | `?` |
| Quit | `q` / `Ctrl+C` |

The connection table shows the active profile with `●`, its interface, the
IPv4 method/address, state (`up`, `connecting`, `down`) and whether NM connects
it automatically. The **Link** panel below lists detected Ethernet interfaces
and the live IP/gateway/DNS of the active one.

### Connection editor

Press `n` for a new profile or `e` to edit the selected one. The editor has
three tabs: **Identity**, **IPv4** and **IPv6**.

| Action | Key |
|---|---|
| Next / previous field | `Tab` / `Shift+Tab` |
| Next / previous tab | `PageDown` / `PageUp` (or `Ctrl+2` / `Ctrl+3`) |
| Change a choice (method, autoconnect, interface, send-hostname) | `←` / `→` or `Space` |
| Type a value | any character; paste works too |
| Save and apply | `Enter` |
| Cancel | `Esc` |

Field formats:

- **Addresses**: comma-separated `address/prefix`, e.g.
  `192.168.1.20/24, 192.168.1.21/24`.
- **DNS servers / search domains**: comma-separated values.
- **Static routes**: semicolon-separated `destination/prefix, next-hop, metric`;
  leave the next-hop blank for an on-link route. Example:
  `10.0.0.0/24, , ;192.168.5.0/24, 192.168.1.1, 100`.
- **Cloned MAC**: six colon-separated hex bytes, or `random` / `stable`.
- **Interface**: empty means "any Ethernet device"; `←`/`→` cycles detected
  interfaces, `Backspace` clears it.

Saving updates the profile through NetworkManager and reactivates it if it was
already up, so manual IP/DNS/route changes take effect immediately. Validation
happens before anything is written and the error is shown in the editor.

### WiFi modes (optional)

On a machine with a WiFi adapter, `Ctrl+R` switches to the upstream **Station**
and **Access Point** views. Their original keybindings are unchanged: `s` to
scan, `Space`/`Enter` to connect, `t` autoconnect, `d` forget, `p` QR share,
`u` choose which link carries the default route, and so on.

### Doctor

`wlctl-ethernet doctor` walks driver → interface → IP → DNS → gateway →
internet → connectivity. Checks that only apply to WiFi (rfkill, association)
are skipped for a wired link instead of reported as failures.

## Config

`~/.config/wlctl/config.toml`. All keys rebindable; missing keys fall back to
the defaults below.

```toml
# ethernet is the default; station/ap require WiFi hardware
mode = "ethernet"
switch = "r"
esc_quit = false
vpn = "v"
refresh_interval_ms = 1000

[ethernet]
new = "n"
edit = "e"
delete = "d"
autoconnect = "t"

[device]
infos = "i"
toggle_power = "o"
doctor = "?"

[station]
start_scanning = "s"

[station.known_network]
toggle_autoconnect = "t"
remove = "d"
show_all = "a"
share = "p"
speed_test = "S"
prefer = "u"

[station.new_network]
show_all = "a"
connect_hidden = "h"
filter = "/"

[ap]
start = "n"
stop = "x"
```

## Credits

Forked from [aashish-thapa/wlctl](https://github.com/aashish-thapa/wlctl),
which was in turn forked from [pythops/impala](https://github.com/pythops/impala).
UI and architecture are theirs.

## License

GPLv3
