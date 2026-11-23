use std::time::{Duration, Instant};

use windows::core::IUnknown;
use windows::Win32::Networking::NetworkListManager::{
    INetworkListManager, NetworkListManager, NLM_CONNECTIVITY_IPV4_INTERNET,
    NLM_CONNECTIVITY_IPV4_LOCALNETWORK, NLM_CONNECTIVITY_IPV4_NOTRAFFIC,
    NLM_CONNECTIVITY_IPV4_SUBNET, NLM_CONNECTIVITY_IPV6_INTERNET,
    NLM_CONNECTIVITY_IPV6_LOCALNETWORK, NLM_CONNECTIVITY_IPV6_NOTRAFFIC,
    NLM_CONNECTIVITY_IPV6_SUBNET,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
};

use crate::facts::Connectivity;

const RETRY: Duration = Duration::from_secs(30);

pub struct ConnectivitySampler {
    manager: Option<INetworkListManager>,
    retry_at: Option<Instant>,
}

impl ConnectivitySampler {
    pub fn new() -> Self {
        Self {
            manager: None,
            retry_at: None,
        }
    }

    pub fn sample(&mut self, now: Instant) -> Connectivity {
        if self.manager.is_none() {
            if self.retry_at.is_some_and(|t| now < t) {
                return Connectivity::Unknown;
            }
            self.manager = connect();
            if self.manager.is_none() {
                self.retry_at = Some(now + RETRY);
                return Connectivity::Unknown;
            }
        }
        let bits = match self.manager.as_ref() {
            Some(manager) => unsafe { manager.GetConnectivity() },
            None => return Connectivity::Unknown,
        };
        match bits {
            Ok(bits) => classify(bits.0),
            Err(_) => {
                self.manager = None;
                self.retry_at = Some(now + RETRY);
                Connectivity::Unknown
            }
        }
    }
}

impl Default for ConnectivitySampler {
    fn default() -> Self {
        Self::new()
    }
}

fn connect() -> Option<INetworkListManager> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&NetworkListManager, None::<&IUnknown>, CLSCTX_ALL).ok()
    }
}

pub fn classify(bits: i32) -> Connectivity {
    const INTERNET: i32 = NLM_CONNECTIVITY_IPV4_INTERNET.0 | NLM_CONNECTIVITY_IPV6_INTERNET.0;
    const LOCAL: i32 = NLM_CONNECTIVITY_IPV4_LOCALNETWORK.0
        | NLM_CONNECTIVITY_IPV6_LOCALNETWORK.0
        | NLM_CONNECTIVITY_IPV4_SUBNET.0
        | NLM_CONNECTIVITY_IPV6_SUBNET.0;
    const NO_TRAFFIC: i32 = NLM_CONNECTIVITY_IPV4_NOTRAFFIC.0 | NLM_CONNECTIVITY_IPV6_NOTRAFFIC.0;

    if bits & INTERNET != 0 {
        Connectivity::Internet
    } else if bits & LOCAL != 0 {
        Connectivity::LocalOnly
    } else if bits == 0 || bits & NO_TRAFFIC != 0 {
        Connectivity::None
    } else {
        Connectivity::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::classify;
    use crate::facts::Connectivity;

    #[test]
    fn internet_bit_wins_over_local_bits() {
        let internet = 64 | 32;
        assert_eq!(classify(internet), Connectivity::Internet);
        assert_eq!(classify(1024), Connectivity::Internet);
    }

    #[test]
    fn local_network_and_subnet_are_local_only() {
        assert_eq!(classify(32), Connectivity::LocalOnly);
        assert_eq!(classify(512), Connectivity::LocalOnly);
        assert_eq!(classify(16), Connectivity::LocalOnly);
        assert_eq!(classify(256), Connectivity::LocalOnly);
    }

    #[test]
    fn zero_and_no_traffic_mean_none() {
        assert_eq!(classify(0), Connectivity::None);
        assert_eq!(classify(1), Connectivity::None);
        assert_eq!(classify(2 | 1), Connectivity::None);
    }

    #[test]
    fn unexpected_bits_stay_unknown() {
        assert_eq!(classify(1 << 20), Connectivity::Unknown);
    }
}
