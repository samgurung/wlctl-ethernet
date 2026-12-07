//! Ethernet-centric connection manager: the primary view of this fork.
//!
//! Mirrors the useful parts of NetworkManager's GUI — list saved wired
//! profiles, connect/disconnect, toggle autoconnect, delete, and edit IP/DNS/
//! routes — entirely over D-Bus, with no `nmcli` or config-file writes.

mod editor;
mod render;

pub use editor::{ConnectionEditor, EditorKeyResult, EditorSection, Field as EditorField};
pub use render::render_modal;

use anyhow::{Context, Result};

use crate::nm::{
    ActiveConnectionState, EthernetInfo, NMClient, NmSnapshot, WiredConnectionInfo, WiredSettings,
};

/// A saved wired profile joined with its live activation state.
#[derive(Debug, Clone)]
pub struct WiredEntry {
    pub info: WiredConnectionInfo,
    pub active_path: Option<String>,
    pub state: Option<ActiveConnectionState>,
    pub device_path: Option<String>,
}

impl WiredEntry {
    /// True while the profile is up or coming up; the toggle should take it down.
    pub fn is_active(&self) -> bool {
        matches!(
            self.state,
            Some(ActiveConnectionState::Activated | ActiveConnectionState::Activating)
        )
    }

    pub fn state_label(&self) -> &'static str {
        match self.state {
            Some(ActiveConnectionState::Activated) => "up",
            Some(ActiveConnectionState::Activating) => "connecting",
            Some(ActiveConnectionState::Deactivating) => "disconnecting",
            Some(ActiveConnectionState::Deactivated) | None => "down",
            Some(ActiveConnectionState::Unknown) => "unknown",
        }
    }
}

/// A wired interface known to NetworkManager.
#[derive(Debug, Clone)]
pub struct WiredDevice {
    pub path: String,
    pub interface: String,
    pub ipv4: Option<String>,
    pub is_primary: bool,
}

/// Single prompt state, so editing and deleting can't overlap.
#[derive(Debug, Clone)]
pub enum WiredPrompt {
    ConfirmDelete { path: String, id: String },
}

/// Interactive state of the wired view.
pub struct WiredModal {
    pub entries: Vec<WiredEntry>,
    pub devices: Vec<WiredDevice>,
    pub link: Option<EthernetInfo>,
    pub selected: usize,
    pub prompt: Option<WiredPrompt>,
    pub editor: Option<ConnectionEditor>,
}

impl WiredModal {
    pub async fn load(
        nm: &NMClient,
        snapshot: &NmSnapshot,
        link: Option<EthernetInfo>,
    ) -> Result<Self> {
        let profiles = nm.wired_connections(snapshot).await?;
        let entries = join_active_state(snapshot, &profiles);
        let devices = list_devices(snapshot, link.as_ref());
        Ok(Self {
            entries,
            devices,
            link,
            selected: 0,
            prompt: None,
            editor: None,
        })
    }

    /// Re-reads state from one snapshot while keeping the cursor on the same
    /// profile (identified by object path) if it still exists.
    pub async fn refresh(
        &mut self,
        nm: &NMClient,
        snapshot: &NmSnapshot,
        link: Option<EthernetInfo>,
    ) -> Result<()> {
        let selected_path = self.selected().map(|e| e.info.path.clone());
        self.link = link;
        self.entries = join_active_state(snapshot, &nm.wired_connections(snapshot).await?);
        self.devices = list_devices(snapshot, self.link.as_ref());
        self.selected = selected_path
            .and_then(|path| self.entries.iter().position(|e| e.info.path == path))
            .unwrap_or_else(|| self.selected.min(self.entries.len().saturating_sub(1)));
        Ok(())
    }

    pub fn selected(&self) -> Option<&WiredEntry> {
        self.entries.get(self.selected)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Moves the cursor with wraparound; no-op on an empty list.
    pub fn move_selection(&mut self, delta: isize) {
        let len = self.entries.len();
        if len == 0 {
            return;
        }
        self.selected = (self.selected as isize + delta).rem_euclid(len as isize) as usize;
    }

    pub fn interface_names(&self) -> Vec<String> {
        self.devices.iter().map(|d| d.interface.clone()).collect()
    }

    /// Device that should carry a profile: prefer an explicit interface
    /// binding, then the currently active wired link, then the first device.
    fn device_for(&self, interface: &str) -> String {
        if !interface.is_empty()
            && let Some(device) = self.devices.iter().find(|d| d.interface == interface)
        {
            return device.path.clone();
        }
        if let Some(path) = self.link.as_ref().and_then(|link| link.device_path.clone()) {
            return path;
        }
        self.devices
            .first()
            .map(|d| d.path.clone())
            .unwrap_or_else(|| "/".to_string())
    }

    /// Bring the selected profile up, or take it down if it is already up.
    pub async fn toggle(&self, nm: &NMClient) -> Result<String> {
        let entry = self.selected().context("No wired connection selected")?;
        if let Some(active) = &entry.active_path {
            nm.deactivate_connection(active).await?;
            Ok(format!("Disconnected {}", entry.info.id))
        } else {
            let device = self.device_for(&entry.info.settings.interface);
            nm.activate_connection(&entry.info.path, &device).await?;
            Ok(format!("Connecting {}", entry.info.id))
        }
    }

    pub async fn toggle_autoconnect(&self, nm: &NMClient) -> Result<Option<(String, bool)>> {
        let Some(entry) = self.selected() else {
            return Ok(None);
        };
        let next = !entry.info.autoconnect;
        nm.set_connection_autoconnect(&entry.info.path, next)
            .await?;
        Ok(Some((entry.info.id.clone(), next)))
    }

    pub fn begin_delete(&mut self) {
        if let Some(entry) = self.selected() {
            self.prompt = Some(WiredPrompt::ConfirmDelete {
                path: entry.info.path.clone(),
                id: entry.info.id.clone(),
            });
        }
    }

    pub fn cancel_prompt(&mut self) {
        self.prompt = None;
    }

    pub async fn delete_confirmed(&mut self, nm: &NMClient) -> Result<Option<String>> {
        let Some(WiredPrompt::ConfirmDelete { path, id }) = self.prompt.take() else {
            return Ok(None);
        };
        nm.delete_connection(&path).await?;
        Ok(Some(id))
    }

    /// Opens a fresh editor for a new profile.
    pub fn begin_new(&mut self) {
        let settings = WiredSettings {
            autoconnect: true,
            ..WiredSettings::default()
        };
        self.prompt = None;
        self.editor = Some(ConnectionEditor::new(
            None,
            &settings,
            self.interface_names(),
        ));
    }

    /// Opens the editor on a fresh read of the selected profile's settings, so
    /// changes made outside wlctl aren't overwritten by stale form values.
    pub async fn begin_edit(&mut self, nm: &NMClient) -> Result<bool> {
        let Some(path) = self.selected().map(|entry| entry.info.path.clone()) else {
            return Ok(false);
        };
        let settings = nm.wired_settings(&path).await?;
        self.prompt = None;
        self.editor = Some(ConnectionEditor::new(
            Some(path),
            &settings,
            self.interface_names(),
        ));
        Ok(true)
    }

    pub fn cancel_editor(&mut self) {
        self.editor = None;
    }

    /// Saves the editor's contents through `AddConnection` or `Update` and
    /// brings the profile up on its device. The returned third value carries a
    /// activation failure separately: the profile itself was saved, so the UI
    /// must not report the whole operation as failed.
    pub async fn save_editor(&mut self, nm: &NMClient) -> Result<(String, bool, Option<String>)> {
        let editor = self.editor.as_mut().context("No connection being edited")?;
        let mut settings = editor.build()?;
        let path = editor.path.clone();
        if path.is_none() {
            // Guard against NMTUI-style duplicate names so the new profile is
            // distinguishable in both this list and the desktop network GUI.
            let existing = nm.get_wired_connections().await?;
            settings.id = unique_name(&existing, &settings.id);
        }
        let was_active = path
            .as_ref()
            .and_then(|p| self.entries.iter().find(|e| &e.info.path == p))
            .and_then(|e| e.active_path.clone());
        let device = self.device_for(&settings.interface);
        let sections = settings.sections()?;

        let saved_path = match &path {
            Some(path) => {
                nm.update_connection(path, &sections).await?;
                path.clone()
            }
            None => nm.add_connection(&sections).await?.to_string(),
        };

        if let Some(active) = was_active {
            let _ = nm.deactivate_connection(&active).await;
        }
        let activation_error = nm
            .activate_connection(&saved_path, &device)
            .await
            .err()
            .map(|e| e.to_string());
        self.editor = None;
        Ok((settings.id.clone(), path.is_some(), activation_error))
    }
}

/// Returns `base` when no wired profile has that name, otherwise appends
/// `-2`, `-3`, … until the name is unique.
fn unique_name(existing: &[WiredConnectionInfo], base: &str) -> String {
    let taken: std::collections::HashSet<&str> = existing.iter().map(|p| p.id.as_str()).collect();
    if !taken.contains(base) {
        return base.to_string();
    }
    let mut n = 2;
    loop {
        let candidate = format!("{base}-{n}");
        if !taken.contains(candidate.as_str()) {
            return candidate;
        }
        n += 1;
    }
}

/// Joins saved profiles with the active connections reported by a snapshot.
fn join_active_state(snapshot: &NmSnapshot, profiles: &[WiredConnectionInfo]) -> Vec<WiredEntry> {
    let active: Vec<_> = snapshot
        .active_connections()
        .into_iter()
        .filter(|conn| conn.connection_type == "802-3-ethernet")
        .collect();

    profiles
        .iter()
        .map(|info| {
            let match_ = active.iter().find(|conn| conn.connection_path == info.path);
            WiredEntry {
                info: info.clone(),
                active_path: match_.map(|conn| conn.path.clone()),
                state: match_.map(|conn| conn.state),
                device_path: match_.and_then(|conn| conn.devices.first().cloned()),
            }
        })
        .collect()
}

/// Wired devices and their current IPv4 address, read from one snapshot.
fn list_devices(snapshot: &NmSnapshot, link: Option<&EthernetInfo>) -> Vec<WiredDevice> {
    snapshot
        .ethernet_devices()
        .into_iter()
        .filter_map(|path| {
            let path_str = path.as_str().to_string();
            let interface = snapshot.device_interface(&path_str)?;
            // The link summary already carries the live IP; avoid a second
            // round trip per interface just to fill this column.
            let ipv4 = link
                .as_ref()
                .filter(|info| info.device_path.as_deref() == Some(path_str.as_str()))
                .and_then(|info| info.ipv4.clone());
            Some(WiredDevice {
                path: path_str,
                interface,
                ipv4,
                is_primary: link.as_ref().and_then(|info| info.device_path.as_deref())
                    == Some(path.as_str()),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, state: Option<ActiveConnectionState>) -> WiredEntry {
        WiredEntry {
            info: WiredConnectionInfo {
                path: format!("/settings/{id}"),
                id: id.to_string(),
                uuid: String::new(),
                autoconnect: true,
                timestamp: 0,
                settings: WiredSettings {
                    id: id.to_string(),
                    ..WiredSettings::default()
                },
            },
            active_path: None,
            state,
            device_path: None,
        }
    }

    #[test]
    fn active_state_maps_to_human_labels() {
        assert_eq!(
            entry("x", Some(ActiveConnectionState::Activated)).state_label(),
            "up"
        );
        assert_eq!(
            entry("x", Some(ActiveConnectionState::Activating)).state_label(),
            "connecting"
        );
        assert_eq!(entry("x", None).state_label(), "down");
        assert!(entry("x", Some(ActiveConnectionState::Activated)).is_active());
        assert!(!entry("x", None).is_active());
    }

    #[test]
    fn new_profile_names_do_not_collide() {
        let existing = vec![entry("Desk", None).info, entry("Desk-2", None).info];
        assert_eq!(unique_name(&existing, "Other"), "Other");
        assert_eq!(unique_name(&existing, "Desk"), "Desk-3");
    }

    #[test]
    fn selection_moves_with_wraparound_and_handles_empty_list() {
        let mut modal = WiredModal {
            entries: vec![entry("a", None), entry("b", None)],
            devices: vec![],
            link: None,
            selected: 0,
            prompt: None,
            editor: None,
        };
        modal.move_selection(-1);
        assert_eq!(modal.selected, 1);
        modal.move_selection(1);
        assert_eq!(modal.selected, 0);
        modal.entries.clear();
        modal.move_selection(1);
        assert_eq!(modal.selected, 0);
    }
}
