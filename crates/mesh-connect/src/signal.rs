//! Volatile FIFO for opaque, authenticated signals. The host authorizes both
//! endpoints, translates the original deadline to a monotonic clock and owns
//! lease changes. Queue admission does not acknowledge recipient delivery.
use std::{collections::VecDeque, time::Instant};

struct Packet<K> {
    sender: K,
    target: K,
    until: Instant,
    bytes: Vec<u8>,
}

/// At most TOTAL packets, PER_ENDPOINT for each sender or recipient separately,
/// and BYTES per packet. Idle queues schedule no work.
pub struct SignalQueue<K, const TOTAL: usize, const PER_ENDPOINT: usize, const BYTES: usize> {
    packets: VecDeque<Packet<K>>,
}

impl<K, const N: usize, const P: usize, const B: usize> Default for SignalQueue<K, N, P, B> {
    fn default() -> Self {
        Self {
            packets: VecDeque::new(),
        }
    }
}

impl<K: Eq, const N: usize, const P: usize, const B: usize> SignalQueue<K, N, P, B> {
    pub fn expire(&mut self, now: Instant) {
        self.packets.retain(|packet| now < packet.until);
    }

    /// Revoke queued deliveries to this exact endpoint, including on re-registration.
    pub fn discard_target(&mut self, target: &K) {
        self.packets.retain(|packet| &packet.target != target);
    }

    pub fn pending(&self, target: &K, now: Instant) -> bool {
        self.packets
            .iter()
            .any(|p| &p.target == target && now < p.until)
    }

    /// Includes expired slots until the next expiry pass.
    pub fn retained(&self) -> usize {
        self.packets.len()
    }

    pub fn enqueue(
        &mut self,
        sender: K,
        target: K,
        bytes: &[u8],
        until: Instant,
        now: Instant,
    ) -> bool {
        self.expire(now);
        if until <= now
            || bytes.is_empty()
            || bytes.len() > B
            || self.packets.len() >= N
            || self.packets.iter().filter(|p| p.sender == sender).count() >= P
            || self.packets.iter().filter(|p| p.target == target).count() >= P
        {
            return false;
        }
        self.packets.push_back(Packet {
            sender,
            target,
            until,
            bytes: bytes.to_vec(),
        });
        true
    }

    pub fn take(&mut self, target: &K, now: Instant) -> Option<(K, Vec<u8>)> {
        self.expire(now);
        let index = self.packets.iter().position(|p| &p.target == target)?;
        self.packets.remove(index).map(|p| (p.sender, p.bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn endpoint_caps_fifo_expiry_and_revocation_are_independent() {
        let mut q = SignalQueue::<u8, 3, 2, 2>::default();
        let now = Instant::now();
        let end = now + Duration::from_secs(1);
        assert!(!q.enqueue(1, 2, &[0], now, now));
        assert!(!q.enqueue(1, 2, &[0; 3], end, now));
        assert!(q.enqueue(1, 2, &[1], end, now));
        assert!(q.enqueue(1, 3, &[2], end, now));
        assert!(!q.enqueue(1, 4, &[3], end, now));
        assert!(q.enqueue(4, 2, &[4], end, now));
        assert!(!q.enqueue(5, 6, &[5], end, now));
        q.discard_target(&3);
        assert!(!q.enqueue(5, 2, &[5], end, now));
        assert_eq!(q.take(&2, now), Some((1, vec![1])));
        assert!(q.pending(&2, now));
        assert_eq!(q.take(&2, end), None);
        assert_eq!(q.retained(), 0);
    }
}
