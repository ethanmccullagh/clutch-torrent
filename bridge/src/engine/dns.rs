use super::Engine;
use smoltcp::socket::dns;
use smoltcp::wire::{DnsQueryType, IpAddress};
use std::net::Ipv4Addr;
use tokio::sync::oneshot;

impl Engine {
    pub fn resolve(&mut self, name: &str, resp: oneshot::Sender<Option<Ipv4Addr>>) {
        // smoltcp sends .local names as mDNS, including to an IPv6 multicast address we can't send from.
        if name.trim_end_matches('.').ends_with(".local") {
            let _ = resp.send(None);
            return;
        }
        let socket = self.sockets.get_mut::<dns::Socket>(self.dns);
        match socket.start_query(self.iface.context(), name, DnsQueryType::A) {
            Ok(query) => self.dns_queries.push((query, resp)),
            Err(e) => {
                eprintln!("DNS query for {name:?} not started: {e}");
                let _ = resp.send(None);
            }
        }
    }

    /// Answer DNS queries that have finished (smoltcp retries and times them out itself).
    pub(super) fn finish_queries(&mut self) -> bool {
        let socket = self.sockets.get_mut::<dns::Socket>(self.dns);
        let mut moved = false;
        for i in (0..self.dns_queries.len()).rev() {
            let (query, resp) = &self.dns_queries[i];
            let result = match socket.get_query_result(*query) {
                Err(dns::GetQueryResultError::Pending) if !resp.is_closed() => continue,
                Err(dns::GetQueryResultError::Pending) => {
                    socket.cancel_query(*query); // requester gave up
                    None
                }
                Err(dns::GetQueryResultError::Failed) => None,
                Ok(addrs) => addrs.iter().find_map(|a| match a {
                    IpAddress::Ipv4(v4) => Some(Ipv4Addr::from(v4.0)),
                    _ => None,
                }),
            };
            let (_, resp) = self.dns_queries.swap_remove(i);
            let _ = resp.send(result);
            moved = true;
        }
        moved
    }
}
