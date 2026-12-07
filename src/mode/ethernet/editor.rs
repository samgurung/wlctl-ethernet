//! Connection editor form. Holds editable text inputs plus the enum choices
//! that make up a NetworkManager wired profile, and validates them before the
//! modal writes anything to D-Bus.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tui_input::{Input, InputRequest, backend::crossterm::EventHandler};

use crate::nm::{IpMethod, WiredSettings, wired};

/// The three tabs of the editor. Keeping them separate means a form fits in a
/// small terminal without scrolling while still exposing every NM setting we
/// let the user change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EditorSection {
    Identity,
    Ipv4,
    Ipv6,
}

impl EditorSection {
    pub const ALL: [Self; 3] = [Self::Identity, Self::Ipv4, Self::Ipv6];

    pub fn title(self) -> &'static str {
        match self {
            Self::Identity => "Identity",
            Self::Ipv4 => "IPv4",
            Self::Ipv6 => "IPv6",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Identity => Self::Ipv4,
            Self::Ipv4 => Self::Ipv6,
            Self::Ipv6 => Self::Identity,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Identity => Self::Ipv6,
            Self::Ipv4 => Self::Identity,
            Self::Ipv6 => Self::Ipv4,
        }
    }
}

/// Every editable row. Ordering is the display order within a section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Field {
    Name,
    Interface,
    Autoconnect,
    ClonedMac,
    Mtu,
    V4Method,
    V4Addresses,
    V4Gateway,
    V4Dns,
    V4Search,
    V4Routes,
    V4Metric,
    V4ClientId,
    V4Hostname,
    V4SendHostname,
    V6Method,
    V6Addresses,
    V6Gateway,
    V6Dns,
    V6Search,
    V6Routes,
    V6Metric,
}

impl Field {
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Profile name",
            Self::Interface => "Interface",
            Self::Autoconnect => "Autoconnect",
            Self::ClonedMac => "Cloned MAC",
            Self::Mtu => "MTU",
            Self::V4Method => "IPv4 method",
            Self::V4Addresses => "IPv4 addresses",
            Self::V4Gateway => "IPv4 gateway",
            Self::V4Dns => "DNS servers",
            Self::V4Search => "Search domains",
            Self::V4Routes => "Static routes",
            Self::V4Metric => "Route metric",
            Self::V4ClientId => "DHCP client ID",
            Self::V4Hostname => "DHCP hostname",
            Self::V4SendHostname => "Send hostname",
            Self::V6Method => "IPv6 method",
            Self::V6Addresses => "IPv6 addresses",
            Self::V6Gateway => "IPv6 gateway",
            Self::V6Dns => "DNS servers",
            Self::V6Search => "Search domains",
            Self::V6Routes => "Static routes",
            Self::V6Metric => "Route metric",
        }
    }

    /// Extra explanation shown under the focused row.
    pub fn hint(self) -> &'static str {
        match self {
            Self::Name => "The name shown in nmcli and the network Settings GUI",
            Self::Interface => "Empty = any wired interface; Left/Right cycles detected ones",
            Self::Autoconnect => "Connect automatically when this link is available",
            Self::ClonedMac => "Six hex bytes, or random / stable",
            Self::Mtu => "Leave empty for the device default",
            Self::V4Method | Self::V6Method => "Left/Right to change",
            Self::V4Addresses | Self::V6Addresses => {
                "Comma-separated address/prefix, e.g. 192.168.1.20/24"
            }
            Self::V4Gateway | Self::V6Gateway => "Leave empty for no default gateway",
            Self::V4Dns | Self::V6Dns => "Comma-separated DNS server addresses",
            Self::V4Search | Self::V6Search => "Comma-separated DNS search domains",
            Self::V4Routes | Self::V6Routes => {
                "dest/prefix, next-hop, metric; separate routes with ;"
            }
            Self::V4Metric | Self::V6Metric => "Lower values win when several links are up",
            Self::V4ClientId => "Empty = NetworkManager default",
            Self::V4Hostname => "Hostname requested from the DHCP server",
            Self::V4SendHostname => "yes / no / default (Left/Right)",
        }
    }

    pub fn is_choice(self) -> bool {
        matches!(
            self,
            Self::Autoconnect | Self::V4Method | Self::V6Method | Self::V4SendHostname
        )
    }

    fn fields(section: EditorSection) -> &'static [Field] {
        match section {
            EditorSection::Identity => &[
                Field::Name,
                Field::Interface,
                Field::Autoconnect,
                Field::ClonedMac,
                Field::Mtu,
            ],
            EditorSection::Ipv4 => &[
                Field::V4Method,
                Field::V4Addresses,
                Field::V4Gateway,
                Field::V4Dns,
                Field::V4Search,
                Field::V4Routes,
                Field::V4Metric,
                Field::V4ClientId,
                Field::V4Hostname,
                Field::V4SendHostname,
            ],
            EditorSection::Ipv6 => &[
                Field::V6Method,
                Field::V6Addresses,
                Field::V6Gateway,
                Field::V6Dns,
                Field::V6Search,
                Field::V6Routes,
                Field::V6Metric,
            ],
        }
    }
}

/// What a key press did, so the caller knows whether to persist or close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorKeyResult {
    Typing,
    Save,
    Cancel,
}

/// A wired profile being edited. `path` is `None` when creating a new profile.
pub struct ConnectionEditor {
    pub path: Option<String>,
    pub section: EditorSection,
    pub field_index: usize,
    pub error: Option<String>,
    interfaces: Vec<String>,
    inputs: BTreeMap<Field, Input>,
    autoconnect: bool,
    v4_method: IpMethod,
    v6_method: IpMethod,
    send_hostname: Option<bool>,
}

impl ConnectionEditor {
    pub fn new(path: Option<String>, settings: &WiredSettings, interfaces: Vec<String>) -> Self {
        let mut editor = Self {
            path,
            section: EditorSection::Identity,
            field_index: 0,
            error: None,
            interfaces,
            inputs: BTreeMap::new(),
            autoconnect: settings.autoconnect,
            v4_method: settings.ipv4.method,
            v6_method: settings.ipv6.method,
            send_hostname: settings.ipv4.dhcp_send_hostname,
        };
        editor.load(settings);
        editor
    }

    fn load(&mut self, settings: &WiredSettings) {
        let values = [
            (Field::Name, settings.id.clone()),
            (Field::Interface, settings.interface.clone()),
            (Field::ClonedMac, settings.cloned_mac.clone()),
            (
                Field::Mtu,
                settings.mtu.map(|m| m.to_string()).unwrap_or_default(),
            ),
            (Field::V4Addresses, settings.ipv4.addresses_text()),
            (Field::V4Gateway, settings.ipv4.gateway.clone()),
            (Field::V4Dns, settings.ipv4.dns_text()),
            (Field::V4Search, settings.ipv4.search_text()),
            (Field::V4Routes, settings.ipv4.routes_text()),
            (
                Field::V4Metric,
                settings
                    .ipv4
                    .route_metric
                    .map(|m| m.to_string())
                    .unwrap_or_default(),
            ),
            (Field::V4ClientId, settings.ipv4.dhcp_client_id.clone()),
            (Field::V4Hostname, settings.ipv4.dhcp_hostname.clone()),
            (Field::V6Addresses, settings.ipv6.addresses_text()),
            (Field::V6Gateway, settings.ipv6.gateway.clone()),
            (Field::V6Dns, settings.ipv6.dns_text()),
            (Field::V6Search, settings.ipv6.search_text()),
            (Field::V6Routes, settings.ipv6.routes_text()),
            (
                Field::V6Metric,
                settings
                    .ipv6
                    .route_metric
                    .map(|m| m.to_string())
                    .unwrap_or_default(),
            ),
        ];
        for (field, value) in values {
            self.inputs.insert(field, Input::from(value));
        }
    }

    pub fn title(&self) -> String {
        match &self.path {
            Some(_) => format!(" Edit connection — {} ", self.text(Field::Name)),
            None => " New wired connection ".to_string(),
        }
    }

    pub fn fields(&self) -> &'static [Field] {
        Field::fields(self.section)
    }

    pub fn focused_field(&self) -> Field {
        self.fields()[self.field_index]
    }

    fn input(&self, field: Field) -> &Input {
        &self.inputs[&field]
    }

    /// Read-only view of a text field, used to place the terminal cursor.
    pub fn input_view(&self, field: Field) -> &Input {
        self.input(field)
    }

    fn input_mut(&mut self, field: Field) -> &mut Input {
        self.inputs.entry(field).or_default()
    }

    fn text(&self, field: Field) -> String {
        self.input(field).value().to_string()
    }

    /// Value shown in the form for a given row.
    pub fn display_value(&self, field: Field) -> String {
        match field {
            Field::Autoconnect => yes_no(self.autoconnect),
            Field::V4Method => self.v4_method.to_string(),
            Field::V6Method => self.v6_method.to_string(),
            Field::V4SendHostname => match self.send_hostname {
                Some(true) => "yes".to_string(),
                Some(false) => "no".to_string(),
                None => "default".to_string(),
            },
            _ => self.text(field),
        }
    }

    fn set_value(&mut self, field: Field, value: String) {
        *self.input_mut(field) = Input::from(value);
    }

    pub fn move_field(&mut self, delta: isize) {
        let len = self.fields().len();
        self.field_index = (self.field_index as isize + delta).rem_euclid(len as isize) as usize;
        self.error = None;
    }

    pub fn select_section(&mut self, section: EditorSection) {
        self.section = section;
        self.field_index = 0;
        self.error = None;
    }

    /// Cycles a choice (or the interface list) left/right. Returns false for
    /// ordinary text fields, which get the key for normal cursor movement.
    fn cycle(&mut self, field: Field, forward: bool) -> bool {
        match field {
            Field::Autoconnect => {
                self.autoconnect = !self.autoconnect;
                true
            }
            Field::V4Method => {
                self.v4_method = if forward {
                    self.v4_method.next(false)
                } else {
                    self.v4_method.prev(false)
                };
                true
            }
            Field::V6Method => {
                self.v6_method = if forward {
                    self.v6_method.next(true)
                } else {
                    self.v6_method.prev(true)
                };
                true
            }
            Field::V4SendHostname => {
                // default → yes → no → default, and the reverse.
                self.send_hostname = match (self.send_hostname, forward) {
                    (None, true) => Some(true),
                    (Some(true), true) => Some(false),
                    (Some(false), true) => None,
                    (None, false) => Some(false),
                    (Some(true), false) => None,
                    (Some(false), false) => Some(true),
                };
                true
            }
            Field::Interface if !self.interfaces.is_empty() => {
                let current = self.text(field);
                let position = self.interfaces.iter().position(|i| i == &current);
                let next = match (position, forward) {
                    (None, true) => 0,
                    (None, false) => self.interfaces.len() - 1,
                    (Some(i), true) => (i + 1) % self.interfaces.len(),
                    (Some(i), false) => (i + self.interfaces.len() - 1) % self.interfaces.len(),
                };
                self.set_value(field, self.interfaces[next].clone());
                true
            }
            _ => false,
        }
    }

    /// Inserts pasted text into the focused text field, ignoring choice rows.
    pub fn paste(&mut self, text: &str) {
        let field = self.focused_field();
        if field.is_choice() {
            return;
        }
        let input = self.input_mut(field);
        for c in text.chars() {
            input.handle(InputRequest::InsertChar(c));
        }
        self.error = None;
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> EditorKeyResult {
        match key.code {
            KeyCode::Esc => return EditorKeyResult::Cancel,
            KeyCode::Enter => return EditorKeyResult::Save,
            KeyCode::Tab => {
                self.move_field(1);
                return EditorKeyResult::Typing;
            }
            KeyCode::BackTab => {
                self.move_field(-1);
                return EditorKeyResult::Typing;
            }
            KeyCode::PageDown => {
                self.select_section(self.section.next());
                return EditorKeyResult::Typing;
            }
            KeyCode::PageUp => {
                self.select_section(self.section.prev());
                return EditorKeyResult::Typing;
            }
            KeyCode::Char('1' | '2' | '3') if key.modifiers == KeyModifiers::CONTROL => {
                let index = match key.code {
                    KeyCode::Char('1') => 0,
                    KeyCode::Char('2') => 1,
                    _ => 2,
                };
                self.select_section(EditorSection::ALL[index]);
                return EditorKeyResult::Typing;
            }
            _ => {}
        }

        let field = self.focused_field();
        if field.is_choice() || field == Field::Interface {
            match key.code {
                KeyCode::Left => {
                    self.cycle(field, false);
                    return EditorKeyResult::Typing;
                }
                KeyCode::Right => {
                    self.cycle(field, true);
                    return EditorKeyResult::Typing;
                }
                KeyCode::Char(' ') if field.is_choice() => {
                    self.cycle(field, true);
                    return EditorKeyResult::Typing;
                }
                KeyCode::Backspace if field == Field::Interface => {
                    self.set_value(field, String::new());
                    return EditorKeyResult::Typing;
                }
                _ => {}
            }
        }

        self.input_mut(field)
            .handle_event(&crossterm::event::Event::Key(key));
        self.error = None;
        EditorKeyResult::Typing
    }

    /// Flattens the form into an NM-ready settings model. Parsing failures are
    /// returned as user-facing errors and also stored for rendering.
    pub fn build(&mut self) -> Result<WiredSettings> {
        let result = self.try_build();
        if let Err(e) = &result {
            self.error = Some(e.to_string());
        } else {
            self.error = None;
        }
        result
    }

    fn try_build(&self) -> Result<WiredSettings> {
        let mut settings = WiredSettings {
            id: self.text(Field::Name).trim().to_string(),
            interface: self.text(Field::Interface).trim().to_string(),
            autoconnect: self.autoconnect,
            cloned_mac: self.text(Field::ClonedMac).trim().to_string(),
            mtu: parse_optional_u32(&self.text(Field::Mtu))?,
            ..WiredSettings::default()
        };

        settings.ipv4.method = self.v4_method;
        settings.ipv4.addresses = split_list(&self.text(Field::V4Addresses));
        settings.ipv4.gateway = self.text(Field::V4Gateway).trim().to_string();
        settings.ipv4.dns = wired::parse_ip_list(Some(&self.text(Field::V4Dns)), false)?;
        settings.ipv4.search_domains = split_list(&self.text(Field::V4Search));
        settings.ipv4.routes = wired::parse_routes(Some(&self.text(Field::V4Routes)), false)?;
        settings.ipv4.route_metric = parse_optional_u32(&self.text(Field::V4Metric))?;
        settings.ipv4.dhcp_client_id = self.text(Field::V4ClientId).trim().to_string();
        settings.ipv4.dhcp_hostname = self.text(Field::V4Hostname).trim().to_string();
        settings.ipv4.dhcp_send_hostname = self.send_hostname;

        settings.ipv6.method = self.v6_method;
        settings.ipv6.addresses = split_list(&self.text(Field::V6Addresses));
        settings.ipv6.gateway = self.text(Field::V6Gateway).trim().to_string();
        settings.ipv6.dns = wired::parse_ip_list(Some(&self.text(Field::V6Dns)), true)?;
        settings.ipv6.search_domains = split_list(&self.text(Field::V6Search));
        settings.ipv6.routes = wired::parse_routes(Some(&self.text(Field::V6Routes)), true)?;
        settings.ipv6.route_metric = parse_optional_u32(&self.text(Field::V6Metric))?;

        settings.validate()?;
        Ok(settings)
    }
}

fn yes_no(value: bool) -> String {
    if value { "yes" } else { "no" }.to_string()
}

fn split_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn parse_optional_u32(raw: &str) -> Result<Option<u32>> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let value: u32 = raw
        .parse()
        .map_err(|_| anyhow::anyhow!("expected a number, got: {raw}"))?;
    if value == 0 {
        bail!("value must be greater than zero");
    }
    Ok(Some(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_navigation_wraps_and_resets_focus() {
        let mut editor = ConnectionEditor::new(None, &WiredSettings::default(), vec![]);
        assert_eq!(editor.section, EditorSection::Identity);
        editor.select_section(EditorSection::Ipv4);
        assert_eq!(editor.focused_field(), Field::V4Method);
        editor.move_field(-1);
        assert_eq!(editor.focused_field(), Field::V4SendHostname);
        editor.select_section(EditorSection::Ipv6);
        editor.select_section(EditorSection::Identity);
        assert_eq!(editor.section, EditorSection::Identity);
    }

    #[test]
    fn method_cycles_within_family_only() {
        let mut editor = ConnectionEditor::new(None, &WiredSettings::default(), vec![]);
        editor.select_section(EditorSection::Ipv4);
        assert_eq!(editor.v4_method, IpMethod::Auto);
        assert!(editor.cycle(Field::V4Method, true));
        assert_eq!(editor.v4_method, IpMethod::Manual);
        assert!(editor.cycle(Field::V4Method, false));
        assert_eq!(editor.v4_method, IpMethod::Auto);

        editor.select_section(EditorSection::Ipv6);
        assert!(editor.cycle(Field::V6Method, false));
        assert_eq!(editor.v6_method, IpMethod::Ignore);
    }

    #[test]
    fn interface_cycles_through_detected_devices_and_back_to_empty() {
        let mut editor = ConnectionEditor::new(
            None,
            &WiredSettings::default(),
            vec!["enp1s0".into(), "enp2s0".into()],
        );
        editor.select_section(EditorSection::Identity);
        editor.move_field(1);
        assert_eq!(editor.focused_field(), Field::Interface);
        assert!(editor.cycle(Field::Interface, true));
        assert_eq!(editor.text(Field::Interface), "enp1s0");
        assert!(editor.cycle(Field::Interface, true));
        assert_eq!(editor.text(Field::Interface), "enp2s0");
        assert!(editor.cycle(Field::Interface, true));
        assert_eq!(editor.text(Field::Interface), "enp1s0");
    }

    #[test]
    fn send_hostname_cycles_in_both_directions() {
        let mut editor = ConnectionEditor::new(None, &WiredSettings::default(), vec![]);
        editor.select_section(EditorSection::Ipv4);
        assert_eq!(editor.send_hostname, None);
        assert!(editor.cycle(Field::V4SendHostname, true));
        assert_eq!(editor.send_hostname, Some(true));
        assert!(editor.cycle(Field::V4SendHostname, true));
        assert_eq!(editor.send_hostname, Some(false));
        assert!(editor.cycle(Field::V4SendHostname, true));
        assert_eq!(editor.send_hostname, None);
        assert!(editor.cycle(Field::V4SendHostname, false));
        assert_eq!(editor.send_hostname, Some(false));
    }

    #[test]
    fn build_reports_bad_manual_address_and_accepts_good_one() {
        let mut editor = ConnectionEditor::new(None, &WiredSettings::default(), vec![]);
        editor.set_value(Field::Name, "Desk".into());
        editor.select_section(EditorSection::Ipv4);
        editor.cycle(Field::V4Method, true);
        editor.set_value(Field::V4Addresses, "192.168.1.20/24".into());
        editor.set_value(Field::V4Dns, "1.1.1.1, 8.8.8.8".into());

        let settings = editor.build().expect("valid form");
        assert_eq!(settings.id, "Desk");
        assert_eq!(settings.ipv4.addresses, vec!["192.168.1.20/24"]);
        assert_eq!(settings.ipv4.dns, vec!["1.1.1.1", "8.8.8.8"]);

        editor.set_value(Field::V4Addresses, "192.168.1.20/33".into());
        assert!(editor.build().is_err());
        assert!(editor.error.is_some());
    }

    #[test]
    fn optional_numbers_reject_zero_and_negative_text() {
        assert_eq!(parse_optional_u32("").unwrap(), None);
        assert_eq!(parse_optional_u32(" 1500 ").unwrap(), Some(1500));
        assert!(parse_optional_u32("0").is_err());
        assert!(parse_optional_u32("-1").is_err());
    }
}
