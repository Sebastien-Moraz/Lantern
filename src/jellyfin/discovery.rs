//! Search for Jellyfin servers on the local network.
//!
//! Jellyfin's discovery protocol: we broadcast "who is JellyfinServer?" over UDP
//! on port 7359; each server replies with a small JSON (its name, its address).
//! Nothing leaves the local network: broadcasts do not cross routers.

use crate::i18n::tr;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use serde::Deserialize;

const PORT: u16 = 7359;
const QUESTION: &[u8] = b"who is JellyfinServer?";

/// A server that replied.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub name: String,
    /// Address to enter ("http://192.168.1.10:8096").
    pub address: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Answer {
    #[serde(default)]
    address: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
}

/// Broadcast addresses of the active network interfaces (excluding loopback).
fn broadcast_addresses() -> Vec<Ipv4Addr> {
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut out = vec![Ipv4Addr::BROADCAST];
    // (elsewhere: the general broadcast address only, sent on the default interface)
    #[cfg(target_os = "linux")]
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return out;
        }
        let mut cur = list;
        while !cur.is_null() {
            let ifa = &*cur;
            cur = ifa.ifa_next;
            let wanted = libc::IFF_UP | libc::IFF_BROADCAST;
            let flags = ifa.ifa_flags as i32;
            if flags & wanted != wanted || flags & libc::IFF_LOOPBACK != 0 {
                continue;
            }
            // (on Linux, `ifa_ifu` is the broadcast address when IFF_BROADCAST is set)
            let addr = ifa.ifa_ifu;
            if addr.is_null() || (*addr).sa_family as i32 != libc::AF_INET {
                continue;
            }
            let ip = Ipv4Addr::from(u32::from_be((*(addr as *const libc::sockaddr_in)).sin_addr.s_addr));
            if !ip.is_unspecified() && !out.contains(&ip) {
                out.push(ip);
            }
        }
        libc::freeifaddrs(list);
    }
    out
}

/// Queries the local network and waits for replies for `wait`.
pub fn discover(wait: Duration) -> Result<Vec<Found>, String> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .map_err(|e| trf!("Réseau indisponible : {e}", "Network unavailable: {e}"))?;
    socket.set_broadcast(true).map_err(|e| trf!("Réseau indisponible : {e}", "Network unavailable: {e}"))?;
    let sent = broadcast_addresses().into_iter().filter(|ip| socket.send_to(QUESTION, (*ip, PORT)).is_ok()).count();
    if sent == 0 {
        return Err(tr("Aucun réseau local où chercher.", "No local network to search.").into());
    }
    let end = Instant::now() + wait;
    let mut found: Vec<(String, Found)> = Vec::new();
    let mut buf = [0u8; 2048];
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() || socket.set_read_timeout(Some(left)).is_err() {
            break;
        }
        let (n, from) = match socket.recv_from(&mut buf) {
            Ok(received) => received,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
            // (a machine that refuses the port says so here: the others may still answer)
            Err(_) => {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
        };
        let Ok(answer) = serde_json::from_slice::<Answer>(&buf[..n]) else { continue };
        // address advertised by the server; failing that, the one the reply came from
        let address = if answer.address.starts_with("http") {
            answer.address.trim_end_matches('/').to_string()
        } else {
            match from {
                SocketAddr::V4(a) => format!("http://{}:8096", a.ip()),
                SocketAddr::V6(a) => format!("http://[{}]:8096", a.ip()),
            }
        };
        let key = if answer.id.is_empty() { address.clone() } else { answer.id };
        if !found.iter().any(|(k, _)| *k == key) {
            let name = if answer.name.is_empty() { "Jellyfin".to_string() } else { answer.name };
            found.push((key, Found { name, address }));
        }
    }
    Ok(found.into_iter().map(|(_, f)| f).collect())
}
