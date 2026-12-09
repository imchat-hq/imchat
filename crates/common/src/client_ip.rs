//! 真实客户端 IP 解析（审计 S-02）
//!
//! 安全原则：
//! - 只信任来自受信代理（LB / Ingress）的 `X-Forwarded-For`；
//! - 未配置 `EIM_TRUSTED_PROXIES` 时一律使用 TCP 对端地址，忽略客户端自带的 XFF；
//! - 网关解析后覆盖写入内部头 `x-eim-client-ip`，下游 auth-service 只读该头，
//!   从而阻断“客户端伪造 XFF 绕过 IP 限流/锁定”。

use axum::http::HeaderMap;
use std::net::{IpAddr, Ipv6Addr};

/// 网关 → 下游服务的真实客户端 IP 头（网关会覆盖客户端同名头）
pub const CLIENT_IP_HEADER: &str = "x-eim-client-ip";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpNet {
    addr: IpAddr,
    prefix: u8,
}

impl IpNet {
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.addr, ip) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                let mask = if self.prefix == 0 {
                    0
                } else {
                    u32::MAX << (32 - self.prefix as u32)
                };
                (u32::from(net) & mask) == (u32::from(ip) & mask)
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                let mask = if self.prefix == 0 {
                    0
                } else {
                    u128::MAX << (128 - self.prefix as u32)
                };
                (u128::from(net) & mask) == (u128::from(ip) & mask)
            }
            _ => false,
        }
    }
}

/// 解析单个 CIDR / IP（无 `/` 视为单主机）
pub fn parse_ip_net(spec: &str) -> Option<IpNet> {
    let spec = spec.trim();
    if spec.is_empty() {
        return None;
    }
    let (addr, prefix) = match spec.split_once('/') {
        Some((a, p)) => (a, Some(p.parse::<u8>().ok()?)),
        None => (spec, None),
    };
    let addr: IpAddr = addr.trim().parse().ok()?;
    let max = if addr.is_ipv4() { 32 } else { 128 };
    let prefix = prefix.unwrap_or(max);
    if prefix > max {
        return None;
    }
    Some(IpNet { addr, prefix })
}

/// 读取 `EIM_TRUSTED_PROXIES`（逗号分隔 CIDR）；未配置返回空。
pub fn trusted_proxies_from_env() -> Vec<IpNet> {
    std::env::var("EIM_TRUSTED_PROXIES")
        .unwrap_or_default()
        .split(',')
        .filter_map(parse_ip_net)
        .collect()
}

/// 解析真实客户端 IP。
///
/// - `peer`：TCP 对端地址；
/// - `trusted`：允许携带 XFF 的代理网段（空 = 不信任任何 XFF）。
pub fn resolve_client_ip(headers: &HeaderMap, peer: IpAddr, trusted: &[IpNet]) -> IpAddr {
    if trusted.is_empty() || !trusted.iter().any(|n| n.contains(peer)) {
        return peer;
    }
    // XFF 可能是多个头、每个头内逗号分隔；按从左到右顺序拼接，末尾追加对端。
    let mut chain: Vec<IpAddr> = Vec::new();
    for value in headers.get_all("x-forwarded-for").iter() {
        let Ok(text) = value.to_str() else { continue };
        for part in text.split(',') {
            if let Ok(ip) = part.trim().parse::<IpAddr>() {
                chain.push(ip);
            }
        }
    }
    chain.push(peer);
    // 从右向左跳过受信代理，第一个非受信地址即真实客户端。
    for ip in chain.iter().rev() {
        if trusted.iter().any(|n| n.contains(*ip)) {
            continue;
        }
        return *ip;
    }
    chain.first().copied().unwrap_or(peer)
}

/// 对端是否属于内部网络（loopback / 私网 / 链路本地）。
///
/// auth-service 只在内网端口暴露时信任 `x-eim-client-ip`；公网直连对端无法伪造。
pub fn is_internal_peer(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || (v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1]))
            // CGNAT 100.64/10
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
                || v6 == Ipv6Addr::LOCALHOST
        }
    }
}

/// 从请求头读取网关写入的真实客户端 IP（仅当对端为内部网络时信任）
pub fn client_ip_from_header(headers: &HeaderMap, peer: Option<IpAddr>) -> Option<IpAddr> {
    if let Some(peer) = peer {
        if !is_internal_peer(peer) {
            return peer.into();
        }
    }
    headers
        .get(CLIENT_IP_HEADER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<IpAddr>().ok())
        .or(peer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(xff: &[&str]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for v in xff {
            h.append("x-forwarded-for", HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn parses_cidr_and_single_ip() {
        let n = parse_ip_net("10.0.0.0/8").unwrap();
        assert!(n.contains("10.1.2.3".parse().unwrap()));
        assert!(!n.contains("11.1.2.3".parse().unwrap()));
        let n = parse_ip_net("192.168.1.10").unwrap();
        assert!(n.contains("192.168.1.10".parse().unwrap()));
        assert!(!n.contains("192.168.1.11".parse().unwrap()));
        assert!(parse_ip_net("10.0.0.0/33").is_none());
        assert!(parse_ip_net("not-an-ip").is_none());
    }

    #[test]
    fn ignores_xff_when_peer_not_trusted() {
        let trusted = vec![parse_ip_net("10.0.0.0/8").unwrap()];
        let peer = "198.51.100.7".parse().unwrap();
        let got = resolve_client_ip(&headers(&["1.2.3.4"]), peer, &trusted);
        assert_eq!(got, peer, "非受信对端不得使用 XFF");
    }

    #[test]
    fn trusts_xff_from_load_balancer() {
        let trusted = vec![parse_ip_net("10.0.0.0/8").unwrap()];
        let peer = "10.0.0.5".parse().unwrap();
        let got = resolve_client_ip(&headers(&["203.0.113.9"]), peer, &trusted);
        assert_eq!(got, "203.0.113.9".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn walks_chain_from_right_skipping_trusted() {
        let trusted = vec![parse_ip_net("10.0.0.0/8").unwrap()];
        let peer = "10.0.0.5".parse().unwrap();
        let got = resolve_client_ip(
            &headers(&["198.51.100.1, 203.0.113.9, 10.0.0.8"]),
            peer,
            &trusted,
        );
        assert_eq!(got, "203.0.113.9".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn no_trusted_proxies_means_ignore_xff() {
        let peer = "10.0.0.5".parse().unwrap();
        let got = resolve_client_ip(&headers(&["203.0.113.9"]), peer, &[]);
        assert_eq!(got, peer);
    }

    #[test]
    fn header_only_from_internal_peer() {
        let mut h = HeaderMap::new();
        h.insert(CLIENT_IP_HEADER, HeaderValue::from_static("203.0.113.9"));
        assert_eq!(
            client_ip_from_header(&h, Some("10.0.0.5".parse().unwrap())),
            Some("203.0.113.9".parse().unwrap())
        );
        assert_eq!(
            client_ip_from_header(&h, Some("198.51.100.7".parse().unwrap())),
            Some("198.51.100.7".parse().unwrap()),
            "公网对端不得信任内部头"
        );
        assert_eq!(
            client_ip_from_header(&h, None),
            Some("203.0.113.9".parse().unwrap())
        );
    }
}
