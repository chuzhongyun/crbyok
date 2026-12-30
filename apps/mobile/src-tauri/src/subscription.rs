//! Apply replies and pushes in control-stream order, before waking the WebView.
use remote_protocol::{SessionDelta, SessionMirrorClient};
use serde_json::{json, Value};

#[derive(Default)]
pub struct Subscription {
    current: Option<SessionMirrorClient>,
    serial: u64,
    seq: u64,
    hydrated: bool,
    before: u64,
}

impl Subscription {
    pub fn matches(&self, sid: &str, serial: u64) -> bool {
        self.serial == serial && self.current.as_ref().is_some_and(|m| m.session_id == sid)
    }
    pub fn ready(&self, sid: &str, serial: u64) -> bool {
        self.hydrated && self.matches(sid, serial)
    }
    pub fn snapshot(&self) -> Option<Value> {
        self.current.as_ref().map(|m| {
            json!({
                "hydrated":self.hydrated,"before":self.before,"session_id":m.session_id,"state":m.state,"active_turn_id":m.active_turn_id,
                "items":m.items,"pending_interactions":m.pending_interactions,"earlier":m.earlier,
                "context_usage":m.context_usage,"mode":m.mode,"file_changes":m.file_changes,
                "queued_turns":m.queued_turns,"serial":self.serial,"seq":self.seq
            })
        })
    }
    pub fn open(&mut self, sid: &str, serial: u64, value: Value) -> Result<Value, String> {
        let mut view = SessionMirrorClient::new(sid.into());
        let hydrated = value["hydrated"].as_bool().unwrap_or(false);
        let before = value["before"].as_u64().unwrap_or(0);
        if serial < self.serial
            || value["serial"].as_u64() != Some(serial)
            || serial == 0
            || value["partial"] != false
        {
            return Err("expired view".into());
        }
        view.apply_delta(serde_json::from_value(value).map_err(|_| "resync")?)
            .map_err(|_| "resync")?;
        self.hydrated = hydrated;
        self.before = before;
        self.current = Some(view);
        self.serial = serial;
        self.seq += 1;
        self.snapshot().ok_or_else(|| "resync".into())
    }
    pub fn earlier(&mut self, sid: &str, serial: u64, value: Value) -> Result<Value, String> {
        if !self.matches(sid, serial) {
            return Err("expired view".into());
        }
        let items = serde_json::from_value(value["items"].clone()).map_err(|_| "resync")?;
        let earlier = value["earlier"].as_bool().ok_or("resync")?;
        self.current
            .as_mut()
            .unwrap()
            .prepend_earlier(items, earlier);
        self.seq += 1;
        self.snapshot().ok_or_else(|| "resync".into())
    }
    pub fn close(&mut self, sid: &str, serial: u64) {
        if self.matches(sid, serial) {
            self.current = None;
        }
    }
    pub fn push(&mut self, d: Value) -> Result<Option<Value>, u64> {
        let Some(current) = self.current.as_mut() else {
            return Ok(None);
        };
        if d["session_id"].as_str() != Some(current.session_id.as_str())
            || d["serial"].as_u64() != Some(self.serial)
        {
            return Ok(None);
        }
        if d["partial"] == false {
            let sid = current.session_id.clone();
            let result = self.open(&sid, self.serial, d);
            if result.is_err() {
                self.current = None;
            }
            return result.map(Some).map_err(|_| self.serial);
        }
        let valid = serde_json::from_value::<SessionDelta>(d)
            .is_ok_and(|delta| current.apply_delta(delta).is_ok());
        if !valid {
            self.current = None;
            return Err(self.serial);
        }
        self.seq += 1;
        Ok(self.snapshot())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_full_replies_and_current_serial_events_can_reach_the_view() {
        let mut sub = Subscription::default();
        let mut v =
            json!({"session_id":"s","serial":2,"start":0,"count":0,"partial":true,"hydrated":true});
        assert!(sub.open("s", 2, v.clone()).is_err());
        v["partial"] = json!(false);
        sub.open("s", 2, v.clone()).unwrap();
        v.as_object_mut().unwrap().remove("serial");
        assert!(sub.push(v.clone()).unwrap().is_none());
        assert!(sub.open("s", 2, v).is_err());
        assert!(sub.ready("s", 2));
    }
    #[test]
    fn stale_and_invalid_messages_cannot_replace_active_view() {
        let mut sub = Subscription::default();
        let mut a = json!({"session_id":"a","start":0,"count":0,"partial":false,"serial":1});
        sub.open("a", 1, a.clone()).unwrap();
        a["serial"] = json!(3);
        sub.open("a", 3, a.clone()).unwrap();
        assert!(!sub.ready("a", 3));
        assert!(sub
            .push(json!({"session_id":"a","serial":1,"start":0,"count":0}))
            .unwrap()
            .is_none());
        let current=sub.push(json!({"session_id":"a","serial":3,"partial":false,"hydrated":true,"before":50,"start":0,"count":0})).unwrap().unwrap();
        assert!(sub.ready("a", 3));
        assert_eq!(current["before"], 50);
        sub.close("a", 1);
        assert!(sub.matches("a", 3));
        a["serial"] = json!(4);
        assert!(sub.open("b", 4, a).is_err());
        assert!(sub.push(json!({"session_id":"b"})).unwrap().is_none());
        assert!(sub
            .earlier("a", 1, json!({"items":[],"earlier":false}))
            .is_err());
        assert_eq!(
            sub.push(json!({"session_id":"a","serial":3,"start":3,"count":3})),
            Err(3)
        );
        assert!(sub.snapshot().is_none());
    }
}
