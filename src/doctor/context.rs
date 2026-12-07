use std::sync::Arc;

use crate::nm::NMClient;

/// Shared state passed to every diagnostic check. Checks are read-only — they
/// must not mutate the NM state while running.
pub struct DoctorContext {
    pub nm: Arc<NMClient>,
    pub device_path: String,
    pub interface: String,
    /// Whether the device under test is wireless. Association/radio checks are
    /// meaningless on a wired link and report `skip` instead of a false alarm.
    pub is_wireless: bool,
}
