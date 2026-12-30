use crate::{digest, Error, Result};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Mutex as AsyncMutex;
const TTL: Duration = Duration::from_secs(300);

#[derive(Default)]
pub struct Commit {
    // A reauthentication rotates one specific existing session. It must not
    // compete with the initial sign-in or a later session rotation.
    pub winners: HashMap<Option<Vec<u8>>, Vec<u8>>,
    pub closed: bool,
}
pub type Gate = Arc<AsyncMutex<Commit>>;
struct Batch<T> {
    items: HashMap<Vec<u8>, (Instant, T)>,
    gate: Gate,
    touched: Instant,
}
pub struct Attempts<T> {
    batches: Mutex<HashMap<Vec<u8>, Batch<T>>>,
    receipts: Mutex<HashMap<String, (Instant, Vec<u8>)>>,
    limit: usize,
}
impl<T> Attempts<T> {
    pub fn new(limit: usize) -> Self {
        Self {
            batches: Mutex::default(),
            receipts: Mutex::default(),
            limit,
        }
    }
    // Browsers without Web Locks must prove that the cookie read on the
    // second request is the one created by this tab, not a racing response.
    pub(super) fn receipt(&self, key: &str) -> Result<String> {
        let mut items = self.receipts.lock().map_err(|_| Error::Unavailable)?;
        items.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(20));
        if items.len() >= self.limit {
            return Err(Error::Limit);
        }
        let id = hex::encode(crate::random()?);
        items.insert(id.clone(), (Instant::now(), digest(key.as_bytes())));
        Ok(id)
    }
    pub(super) fn confirm(&self, id: &str, key: &str) -> Result<()> {
        let (at, expected) = self
            .receipts
            .lock()
            .map_err(|_| Error::Unavailable)?
            .remove(id)
            .ok_or(Error::Conflict)?;
        if at.elapsed() >= Duration::from_secs(20) || expected != digest(key.as_bytes()) {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    pub fn start(&self, key: &str, url: &str, flow: T) -> Result<()> {
        let state = url::Url::parse(url)
            .map_err(|_| Error::Invalid)?
            .query_pairs()
            .find(|(k, _)| k == "state")
            .map(|(_, v)| v.into_owned())
            .ok_or(Error::Invalid)?;
        let mut batches = self.batches.lock().map_err(|_| Error::Unavailable)?;
        batches.retain(|_, b| {
            b.items.retain(|_, (at, _)| at.elapsed() < TTL);
            b.touched.elapsed() < TTL || Arc::strong_count(&b.gate) > 1
        });
        if batches.values().map(|b| b.items.len()).sum::<usize>() >= self.limit {
            return Err(Error::Limit);
        }
        let id = digest(key.as_bytes());
        if batches.len() >= self.limit && !batches.contains_key(&id) {
            return Err(Error::Limit);
        }
        let b = batches.entry(id).or_insert_with(|| Batch {
            items: HashMap::new(),
            gate: Gate::default(),
            touched: Instant::now(),
        });
        if b.items.len() >= 5 {
            return Err(Error::Limit);
        }
        if b.items.is_empty() && Arc::strong_count(&b.gate) == 1 {
            b.gate = Gate::default();
        }
        b.touched = Instant::now();
        b.items.insert(digest(state.as_bytes()), (b.touched, flow));
        Ok(())
    }
    pub fn take(&self, key: &str, state: &str) -> Option<(T, Gate)> {
        let mut batches = self.batches.lock().ok()?;
        let b = batches.get_mut(&digest(key.as_bytes()))?;
        let (at, item) = b.items.remove(&digest(state.as_bytes()))?;
        (at.elapsed() < TTL).then(|| (item, b.gate.clone()))
    }
    pub async fn invalidate(&self, key: &str) -> Option<tokio::sync::OwnedMutexGuard<Commit>> {
        let gate = {
            let mut batches = self.batches.lock().ok()?;
            let b = batches.get_mut(&digest(key.as_bytes()))?;
            b.items.clear();
            b.gate.clone()
        };
        let mut g = gate.lock_owned().await;
        g.closed = true;
        Some(g)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expiration_and_restart_do_not_consume_other_tabs() {
        let a = Attempts::new(3);
        a.start("x", "https://id.test/?state=old", 1).unwrap();
        a.batches
            .lock()
            .unwrap()
            .get_mut(&digest(b"x"))
            .unwrap()
            .items
            .get_mut(&digest(b"old"))
            .unwrap()
            .0 -= TTL;
        a.start("x", "https://id.test/?state=new", 2).unwrap();
        assert!(a.take("x", "old").is_none());
        assert!(Attempts::<i32>::new(3).take("x", "new").is_none());
        assert_eq!(a.take("x", "new").unwrap().0, 2);
    }

    #[tokio::test]
    async fn tabs_are_isolated_and_one_shot() {
        let a = Attempts::new(12);
        for i in 0..5 {
            a.start("x", &format!("https://id.test/?state={i}"), i)
                .unwrap();
        }
        assert!(matches!(
            a.start("x", "https://id.test/?state=f", 9),
            Err(Error::Limit)
        ));
        assert!(a.take("y", "1").is_none());
        assert!(a.take("x", "wrong").is_none());
        let (v, g) = a.take("x", "3").unwrap();
        assert_eq!(v, 3);
        assert!(a.take("x", "3").is_none());
        let (_, other) = a.take("x", "1").unwrap();
        assert!(Arc::ptr_eq(&g, &other));
        drop(a.invalidate("x").await);
        assert!(a.take("x", "2").is_none());
        assert!(g.lock().await.closed);
    }
}
