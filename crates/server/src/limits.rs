//! How much somebody may ask for.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Fills up steadily, and every request takes something out.
#[derive(Clone, Debug)]
pub struct Bucket {
    left: f64,
    most: f64,
    a_second: f64,
    at: Instant,
}

impl Bucket {
    pub fn new(most: u32, a_second: f64) -> Self {
        Bucket {
            left: most.into(),
            most: most.into(),
            a_second,
            at: Instant::now(),
        }
    }

    pub fn take(&mut self, cost: u32) -> bool {
        let now = Instant::now();
        self.left = (self.left + (now - self.at).as_secs_f64() * self.a_second).min(self.most);
        self.at = now;
        let fits = self.left >= cost.into();
        if fits {
            self.left -= f64::from(cost);
        }
        fits
    }

    fn give_back(&mut self, cost: u32) {
        self.left = (self.left + f64::from(cost)).min(self.most);
    }

    fn full(&self) -> bool {
        self.left + self.at.elapsed().as_secs_f64() * self.a_second >= self.most
    }
}

/// One address, or for IPv6 the whole network that one customer gets.
pub fn network(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => {
            let mut parts = v6.segments();
            parts[4..].fill(0);
            IpAddr::V6(parts.into())
        }
        v4 => v4,
    }
}

/// What each address does, apart from playing.
#[derive(Default)]
pub struct Visitors(Mutex<HashMap<IpAddr, Visitor>>);

struct Visitor {
    connections: usize,
    /// Opening rooms, and trying codes, tokens and keys.
    tries: Bucket,
}

impl Visitors {
    /// Counts a connection for as long as the ticket lives, or refuses it.
    /// `tries` is what one address has in a minute.
    pub fn enter(self: &Arc<Self>, ip: IpAddr, most: usize, most_together: usize, tries: u32) -> Option<Ticket> {
        let ip = network(ip);
        let mut all = self.0.lock().unwrap();
        if all.len() > 10_000 {
            all.retain(|_, v| v.connections > 0 || !v.tries.full());
        }
        if all.values().map(|v| v.connections).sum::<usize>() >= most_together {
            return None;
        }
        let v = all.entry(ip).or_insert_with(|| Visitor {
            connections: 0,
            tries: Bucket::new(tries.max(20), f64::from(tries) / 60.0),
        });
        if v.connections >= most {
            return None;
        }
        v.connections += 1;
        Some(Ticket { ip, all: self.clone() })
    }
}

pub struct Ticket {
    ip: IpAddr,
    all: Arc<Visitors>,
}

impl Ticket {
    /// Whether this address may open another room or try another code.
    pub fn may_try(&self) -> bool {
        let mut all = self.all.0.lock().unwrap();
        all.get_mut(&self.ip).is_some_and(|v| v.tries.take(1))
    }
}

impl Ticket {
    /// It was no guess, so it does not count.
    pub fn was_right(&self) {
        let mut all = self.all.0.lock().unwrap();
        if let Some(v) = all.get_mut(&self.ip) {
            v.tries.give_back(1);
        }
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let mut all = self.all.0.lock().unwrap();
        if let Some(v) = all.get_mut(&self.ip) {
            v.connections -= 1;
            if v.connections == 0 && v.tries.full() {
                all.remove(&self.ip);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn buckets_empty_and_fill_up_again() {
        let mut b = Bucket::new(3, 1000.0);
        assert!(b.take(2) && b.take(1) && !b.take(3));
        std::thread::sleep(Duration::from_millis(5));
        assert!(b.take(3) && !b.take(3));
    }

    #[test]
    fn addresses_are_counted_while_they_are_here() {
        let all = Arc::new(Visitors::default());
        let ip: IpAddr = "2001:db8::1".parse().unwrap();
        let same: IpAddr = "2001:db8::2".parse().unwrap();
        let other: IpAddr = "::ffff:1.2.3.4".parse().unwrap();
        let first = all.enter(ip, 1, 9, 15).unwrap();
        assert!(all.enter(same, 1, 9, 15).is_none());
        let _third = all.enter(other, 1, 9, 15).unwrap();
        assert!(all.enter("1.2.3.5".parse().unwrap(), 1, 2, 15).is_none());
        while first.may_try() {}
        drop(first);
        // Coming back does not help somebody who tried too much.
        assert!(!all.enter(same, 1, 9, 15).unwrap().may_try());
    }
}
