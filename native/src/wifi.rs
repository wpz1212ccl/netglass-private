use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows::core::GUID;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::{
    wlan_interface_state_connected, wlan_intf_opcode_current_connection,
    wlan_intf_opcode_radio_state, WlanCloseHandle, WlanEnumInterfaces, WlanFreeMemory,
    WlanGetNetworkBssList, WlanOpenHandle, WlanQueryInterface, WlanRegisterNotification,
    DOT11_SSID, L2_NOTIFICATION_DATA, WLAN_BSS_LIST, WLAN_CONNECTION_ATTRIBUTES,
    WLAN_INTERFACE_INFO, WLAN_INTERFACE_INFO_LIST, WLAN_NOTIFICATION_SOURCE_ACM, WLAN_RADIO_STATE,
};

use crate::facts::{Band, WifiFacts};

const REFRESH: Duration = Duration::from_secs(10);

static EVENTS: AtomicU64 = AtomicU64::new(0);

unsafe extern "system" fn on_event(
    _data: *mut L2_NOTIFICATION_DATA,
    _context: *mut core::ffi::c_void,
) {
    EVENTS.fetch_add(1, Ordering::Relaxed);
}

pub struct WifiSampler {
    client: Option<HANDLE>,
    cached: Option<WifiFacts>,
    read_at: Option<Instant>,
    seen_events: u64,
}

impl WifiSampler {
    pub fn new() -> Self {
        Self {
            client: None,
            cached: None,
            read_at: None,
            seen_events: 0,
        }
    }

    pub fn facts(&mut self, now: Instant) -> WifiFacts {
        let events = EVENTS.load(Ordering::Relaxed);
        if let (Some(cached), Some(at)) = (&self.cached, self.read_at) {
            if !refresh_due(now, Some(at), self.seen_events, events) {
                return cached.clone();
            }
        }
        let facts = self.read();
        self.seen_events = EVENTS.load(Ordering::Relaxed);
        self.read_at = Some(now);
        self.cached = Some(facts.clone());
        facts
    }

    fn client(&mut self) -> Option<HANDLE> {
        if let Some(client) = self.client {
            return Some(client);
        }
        unsafe {
            let mut negotiated = 0u32;
            let mut client = HANDLE::default();
            if WlanOpenHandle(2, None, &mut negotiated, &mut client) != 0 {
                return None;
            }
            let _ = WlanRegisterNotification(
                client,
                WLAN_NOTIFICATION_SOURCE_ACM,
                true,
                Some(on_event),
                None,
                None,
                None,
            );
            self.client = Some(client);
            Some(client)
        }
    }

    fn read(&mut self) -> WifiFacts {
        let Some(client) = self.client() else {
            return WifiFacts::unknown();
        };
        let Some(infos) = interfaces(client) else {
            if let Some(handle) = self.client.take() {
                unsafe {
                    let _ = WlanCloseHandle(handle, None);
                }
            }
            return WifiFacts::unknown();
        };
        if infos.is_empty() {
            return WifiFacts {
                hardware: Some(false),
                ..WifiFacts::unknown()
            };
        }
        let iface = infos
            .iter()
            .find(|info| info.isState.0 == wlan_interface_state_connected.0)
            .unwrap_or(&infos[0]);
        let radio_on = query_radio(client, &iface.InterfaceGuid);
        let connected = iface.isState.0 == wlan_interface_state_connected.0;
        let mut facts = WifiFacts {
            hardware: Some(true),
            radio_on,
            associated: Some(connected && radio_on != Some(false)),
            ..WifiFacts::unknown()
        };
        if !connected || radio_on == Some(false) {
            return facts;
        }
        let Some(attributes) = query_connection(client, &iface.InterfaceGuid) else {
            return facts;
        };
        let association = attributes.wlanAssociationAttributes;
        facts.ssid = ssid_text(&association.dot11Ssid);
        facts.signal_percent = Some(association.wlanSignalQuality.min(100) as u8);
        facts.rx_bps = (association.ulRxRate > 0).then(|| association.ulRxRate as u64 * 1000);
        facts.tx_bps = (association.ulTxRate > 0).then(|| association.ulTxRate as u64 * 1000);
        facts.band = query_band(
            client,
            &iface.InterfaceGuid,
            &association.dot11Ssid,
            association.dot11BssType,
            &association.dot11Bssid,
        );
        facts
    }
}

impl Default for WifiSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WifiSampler {
    fn drop(&mut self) {
        if let Some(client) = self.client.take() {
            unsafe {
                let _ = WlanCloseHandle(client, None);
            }
        }
    }
}

pub fn refresh_due(now: Instant, last: Option<Instant>, seen: u64, events: u64) -> bool {
    let Some(last) = last else {
        return true;
    };
    events != seen || now.saturating_duration_since(last) >= REFRESH
}

pub fn radio_state(phys: &[(i32, i32)]) -> Option<bool> {
    if phys.is_empty() {
        return None;
    }
    Some(
        phys.iter()
            .any(|&(software, hardware)| software == 1 && hardware != 2),
    )
}

pub fn band_of_khz(khz: u32) -> Option<Band> {
    if khz == 0 {
        return None;
    }
    if khz < 3_000_000 {
        Some(Band::B2_4G)
    } else if khz < 5_925_000 {
        Some(Band::B5G)
    } else {
        Some(Band::B6G)
    }
}

fn ssid_text(ssid: &DOT11_SSID) -> Option<String> {
    let len = (ssid.uSSIDLength as usize).min(ssid.ucSSID.len());
    let text = String::from_utf8_lossy(&ssid.ucSSID[..len])
        .trim()
        .to_string();
    (!text.is_empty()).then_some(text)
}

fn interfaces(client: HANDLE) -> Option<Vec<WLAN_INTERFACE_INFO>> {
    unsafe {
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(client, None, &mut list) != 0 || list.is_null() {
            return None;
        }
        let count = (*list).dwNumberOfItems as usize;
        let infos = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), count).to_vec();
        WlanFreeMemory(list as *const core::ffi::c_void);
        Some(infos)
    }
}

fn query_radio(client: HANDLE, guid: &GUID) -> Option<bool> {
    unsafe {
        let mut size = 0u32;
        let mut data: *mut core::ffi::c_void = std::ptr::null_mut();
        if WlanQueryInterface(
            client,
            guid,
            wlan_intf_opcode_radio_state,
            None,
            &mut size,
            &mut data,
            None,
        ) != 0
            || data.is_null()
        {
            return None;
        }
        let state = &*(data as *const WLAN_RADIO_STATE);
        let count = (state.dwNumberOfPhys as usize).min(state.PhyRadioState.len());
        let phys: Vec<(i32, i32)> = std::slice::from_raw_parts(state.PhyRadioState.as_ptr(), count)
            .iter()
            .map(|phy| (phy.dot11SoftwareRadioState.0, phy.dot11HardwareRadioState.0))
            .collect();
        WlanFreeMemory(data);
        radio_state(&phys)
    }
}

fn query_connection(client: HANDLE, guid: &GUID) -> Option<WLAN_CONNECTION_ATTRIBUTES> {
    unsafe {
        let mut size = 0u32;
        let mut data: *mut core::ffi::c_void = std::ptr::null_mut();
        if WlanQueryInterface(
            client,
            guid,
            wlan_intf_opcode_current_connection,
            None,
            &mut size,
            &mut data,
            None,
        ) != 0
            || data.is_null()
        {
            return None;
        }
        let attributes = *(data as *const WLAN_CONNECTION_ATTRIBUTES);
        WlanFreeMemory(data);
        Some(attributes)
    }
}

fn query_band(
    client: HANDLE,
    guid: &GUID,
    ssid: &DOT11_SSID,
    bss_type: windows::Win32::NetworkManagement::WiFi::DOT11_BSS_TYPE,
    bssid: &[u8; 6],
) -> Option<Band> {
    unsafe {
        let mut list: *mut WLAN_BSS_LIST = std::ptr::null_mut();
        if WlanGetNetworkBssList(
            client,
            guid,
            Some(ssid as *const _),
            bss_type,
            false,
            None,
            &mut list,
        ) != 0
            || list.is_null()
        {
            return None;
        }
        let count = (*list).dwNumberOfItems as usize;
        let entries = std::slice::from_raw_parts((*list).wlanBssEntries.as_ptr(), count);
        let khz = entries
            .iter()
            .find(|entry| &entry.dot11Bssid == bssid)
            .map(|entry| entry.ulChCenterFrequency);
        WlanFreeMemory(list as *const core::ffi::c_void);
        band_of_khz(khz?)
    }
}

#[cfg(test)]
mod tests {
    use super::{band_of_khz, radio_state, refresh_due};
    use crate::facts::Band;
    use std::time::{Duration, Instant};

    #[test]
    fn refresh_waits_ten_seconds_without_events() {
        let t0 = Instant::now();
        assert!(refresh_due(t0, None, 0, 0));
        assert!(!refresh_due(t0 + Duration::from_secs(9), Some(t0), 3, 3));
        assert!(refresh_due(t0 + Duration::from_secs(10), Some(t0), 3, 3));
    }

    #[test]
    fn notification_forces_refresh_before_deadline() {
        let t0 = Instant::now();
        assert!(refresh_due(t0 + Duration::from_millis(200), Some(t0), 3, 4));
    }

    #[test]
    fn radio_on_requires_any_phy_not_switched_off() {
        assert_eq!(radio_state(&[]), None);
        assert_eq!(radio_state(&[(1, 1)]), Some(true));
        assert_eq!(radio_state(&[(2, 1)]), Some(false));
        assert_eq!(radio_state(&[(1, 2)]), Some(false));
        assert_eq!(radio_state(&[(2, 1), (1, 1)]), Some(true));
    }

    #[test]
    fn centre_frequency_maps_to_band() {
        assert_eq!(band_of_khz(2_412_000), Some(Band::B2_4G));
        assert_eq!(band_of_khz(5_180_000), Some(Band::B5G));
        assert_eq!(band_of_khz(5_955_000), Some(Band::B6G));
        assert_eq!(band_of_khz(0), None);
    }
}
