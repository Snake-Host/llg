use crate::assets::Layout;
use crate::logging;
use crate::platform::validate_lan_ipv4;
use std::net::Ipv4Addr;
use std::time::Duration;

use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
use windows::Win32::NetworkManagement::IpHelper::{
    CreateIpForwardEntry2, GetAdaptersAddresses, GetIpForwardTable2, SetIpForwardEntry2,
    GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IF_TYPE_TUNNEL,
    IP_ADAPTER_ADDRESSES_LH, MIB_IPFORWARD_ROW2,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{
    AF_INET, MIB_IPPROTO_NETMGMT, SOCKADDR, SOCKADDR_IN, SOCKADDR_INET,
};

const AF_UNSPEC: u32 = 0;
const TUNNEL_METRIC: u32 = 5000;

unsafe fn pwstr_to_string(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
}

unsafe fn adapter_addresses() -> Result<Vec<u8>, String> {
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    loop {
        let mut buffer = vec![0u64; ((size as usize) + 7) / 8];
        let result = GetAdaptersAddresses(
            AF_UNSPEC,
            flags,
            None,
            Some(buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
            &mut size,
        );
        if result == ERROR_SUCCESS.0 {
            let byte_len = buffer.len() * 8;
            let bytes = std::slice::from_raw_parts(buffer.as_ptr() as *const u8, byte_len).to_vec();
            return Ok(bytes);
        }
        if result == ERROR_BUFFER_OVERFLOW.0 {
            continue;
        }
        return Err(format!("GetAdaptersAddresses failed with error {result}"));
    }
}

unsafe fn adapter_ipv4(adapter: &IP_ADAPTER_ADDRESSES_LH) -> Option<Ipv4Addr> {
    let mut unicast = adapter.FirstUnicastAddress;
    while !unicast.is_null() {
        let address = &(*unicast).Address;
        if !address.lpSockaddr.is_null() {
            let sockaddr = &*(address.lpSockaddr as *const SOCKADDR);
            if sockaddr.sa_family == AF_INET {
                let sin = &*(address.lpSockaddr as *const SOCKADDR_IN);
                let ip = Ipv4Addr::new(
                    sin.sin_addr.S_un.S_un_b.s_b1,
                    sin.sin_addr.S_un.S_un_b.s_b2,
                    sin.sin_addr.S_un.S_un_b.s_b3,
                    sin.sin_addr.S_un.S_un_b.s_b4,
                );
                if !ip.is_loopback()
                    && !ip.is_unspecified()
                    && !ip.is_link_local()
                    && !ip.is_multicast()
                {
                    return Some(ip);
                }
            }
        }
        unicast = (*unicast).Next;
    }
    None
}

pub fn lan_ipv4() -> Result<String, String> {
    unsafe {
        let bytes = adapter_addresses()?;
        let mut current = bytes.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        let mut best: Option<(u32, Ipv4Addr)> = None;
        while !current.is_null() {
            let adapter = &*current;
            let name = pwstr_to_string(adapter.FriendlyName.0);
            let skip_tunnel = adapter.IfType == IF_TYPE_TUNNEL
                || adapter.OperStatus != IfOperStatusUp
                || name.eq_ignore_ascii_case("llg-wg")
                || name.to_ascii_lowercase().contains("wireguard");
            if !skip_tunnel {
                if let Some(ip) = adapter_ipv4(adapter) {
                    let metric = adapter.Ipv4Metric;
                    if best.map(|(best_metric, _)| metric < best_metric).unwrap_or(true) {
                        best = Some((metric, ip));
                    }
                }
            }
            current = adapter.Next;
        }
        let (_, ip) = best.ok_or_else(|| "no active non-loopback IPv4 adapter found".to_string())?;
        validate_lan_ipv4(&ip.to_string())
    }
}

pub fn ensure_tunnel_route(layout: &Layout) -> Result<(), String> {
    let mut attempts = 0u32;
    let result = super::windows_parse::retry_with_timeout(
        Duration::from_secs(15),
        Duration::from_millis(200),
        || {
            attempts += 1;
            match try_ensure_tunnel_route() {
                Ok(()) => {
                    logging::log_component_line(
                        layout,
                        "wireguard",
                        &format!("llg-wg adapter and route ready (attempt {attempts})"),
                    );
                    Ok(())
                }
                Err(err) => {
                    logging::log_component_line(
                        layout,
                        "wireguard",
                        &format!("waiting for llg-wg adapter/route (attempt {attempts}): {err}"),
                    );
                    Err(err)
                }
            }
        },
    );
    if let Err(err) = &result {
        logging::log_component_line(
            layout,
            "wireguard",
            &format!("llg-wg adapter/route not ready before timeout ({attempts} attempts): {err}"),
        );
    }
    result
}

fn try_ensure_tunnel_route() -> Result<(), String> {
    unsafe {
        let bytes = adapter_addresses()?;
        let mut current = bytes.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        let mut tunnel: Option<(u32, _)> = None;
        while !current.is_null() {
            let adapter = &*current;
            let name = pwstr_to_string(adapter.FriendlyName.0);
            if name.eq_ignore_ascii_case("llg-wg") {
                if adapter.OperStatus != IfOperStatusUp {
                    return Err("llg-wg WireGuard adapter is not up".to_string());
                }
                if adapter_ipv4(adapter).is_none() {
                    return Err("llg-wg WireGuard adapter has no IPv4 address".to_string());
                }
                tunnel = Some((adapter.Anonymous1.Anonymous.IfIndex, adapter.Luid));
                break;
            }
            current = adapter.Next;
        }
        let Some((if_index, luid)) = tunnel else {
            return Err("llg-wg WireGuard adapter was not found".to_string());
        };

        let mut table: *mut windows::Win32::NetworkManagement::IpHelper::MIB_IPFORWARD_TABLE2 =
            std::ptr::null_mut();
        let status = GetIpForwardTable2(AF_INET, &mut table);
        if status == ERROR_SUCCESS && !table.is_null() {
            let count = (*table).NumEntries as usize;
            let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), count);
            for row in rows {
                let dest = &row.DestinationPrefix;
                let is_default = dest.PrefixLength == 0
                    && dest.Prefix.Ipv4.sin_family == AF_INET
                    && dest.Prefix.Ipv4.sin_addr.S_un.S_addr == 0;
                if is_default && row.InterfaceIndex == if_index {
                    let mut updated = *row;
                    let mut changed = false;
                    if updated.Metric != TUNNEL_METRIC {
                        updated.Metric = TUNNEL_METRIC;
                        changed = true;
                    }
                    if changed {
                        let set = SetIpForwardEntry2(&updated);
                        windows::Win32::NetworkManagement::IpHelper::FreeMibTable(
                            table as *const core::ffi::c_void,
                        );
                        if set != ERROR_SUCCESS {
                            return Err(format!(
                                "failed to set llg-wg route metric (error {})",
                                set.0
                            ));
                        }
                    } else {
                        windows::Win32::NetworkManagement::IpHelper::FreeMibTable(
                            table as *const core::ffi::c_void,
                        );
                    }
                    return Ok(());
                }
            }
            windows::Win32::NetworkManagement::IpHelper::FreeMibTable(
                table as *const core::ffi::c_void,
            );
        }

        let mut row = MIB_IPFORWARD_ROW2::default();
        row.InterfaceLuid = luid;
        row.InterfaceIndex = if_index;
        row.DestinationPrefix.PrefixLength = 0;
        let mut prefix = SOCKADDR_INET::default();
        prefix.Ipv4.sin_family = AF_INET;
        prefix.Ipv4.sin_addr.S_un.S_addr = 0;
        row.DestinationPrefix.Prefix = prefix;
        let mut next_hop = SOCKADDR_INET::default();
        next_hop.Ipv4.sin_family = AF_INET;
        next_hop.Ipv4.sin_addr.S_un.S_addr = 0;
        row.NextHop = next_hop;
        row.Metric = TUNNEL_METRIC;
        row.Protocol = MIB_IPPROTO_NETMGMT;
        row.ValidLifetime = u32::MAX;
        row.PreferredLifetime = u32::MAX;
        let created = CreateIpForwardEntry2(&row);
        if created != ERROR_SUCCESS {
            return Err(format!(
                "failed to create llg-wg default route (error {})",
                created.0
            ));
        }
        Ok(())
    }
}
