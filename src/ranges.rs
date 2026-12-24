use super::{Instant, Value, RANGE, WAIT};
use anyhow::{ensure, Context, Result};

pub const EXT: &str = "nonce-range/1";

pub fn prefix(value: &Value) -> Result<u64> {
    let s = value.as_str().context("missing nonce prefix")?;
    ensure!(
        s.len() == 8 && s.bytes().all(|c| c.is_ascii_hexdigit()),
        "invalid nonce prefix"
    );
    Ok(u64::from(u32::from_str_radix(s, 16)?) << 32)
}

pub struct Ranges {
    enabled: bool,
    initial: u64,
    pub base: u64,
    pub offset: u64,
    pub submit_id: Value,
    template: Value,
    seen: Vec<u64>,
    pending: Option<(u64, Instant)>,
    next: Option<(Value, u64)>,
}

impl Ranges {
    pub fn new(sub: &Value) -> Result<Self> {
        let initial = prefix(&sub["result"][1])?;
        Ok(Self {
            enabled: sub["extensions"]
                .as_array()
                .is_some_and(|v| v.iter().any(|e| e == EXT)),
            initial,
            base: initial,
            offset: RANGE,
            submit_id: Value::Null,
            template: Value::Null,
            seen: vec![],
            pending: None,
            next: None,
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn reset(&mut self, job: &Value) {
        self.template = job.clone();
        self.submit_id = job.clone();
        self.base = self.initial;
        self.offset = 0;
        self.pending = None;
        self.next = None;
        self.seen.clear();
        self.seen.push(self.initial);
    }

    pub fn prepare(&mut self, remaining: u64, seq: &mut u64) -> Result<Option<Value>> {
        if let Some((_, at)) = self.pending {
            ensure!(at.elapsed() < WAIT, "nonce range timeout");
        }
        if self.offset == RANGE {
            if let Some((id, base)) = self.next.take() {
                self.submit_id = id;
                self.base = base;
                self.offset = 0;
            }
        }
        // Keep one spare range. Avoid a request on the final fee-budget batch.
        if self.enabled
            && self.template.is_string()
            && self.offset >= RANGE * 3 / 4
            && remaining > RANGE - self.offset
            && self.pending.is_none()
            && self.next.is_none()
            && self.seen.len() <= 256
        {
            *seq += 1;
            self.pending = Some((*seq, Instant::now()));
            return Ok(Some(serde_json::json!([self.template, self.seen.len()])));
        }
        Ok(None)
    }

    pub fn receive(&mut self, msg: &Value) -> Result<bool> {
        let Some((id, _)) = self.pending else {
            return Ok(false);
        };
        if !msg["method"].is_null() || msg["id"].as_u64() != Some(id) {
            return Ok(false);
        }
        self.pending = None;
        if !msg["error"].is_null() || msg["result"] == false {
            if msg["error"][1] != "range_expired" {
                self.enabled = false;
            } else {
                self.template = Value::Null;
            }
            return Ok(true);
        }
        let a = &msg["result"];
        let index = self.seen.len();
        ensure!(
            a[0] == self.template
                && a[1].as_u64() == Some(index as u64)
                && a[2]
                    == format!(
                        "{}@{index:04x}",
                        self.template.as_str().context("no template")?
                    ),
            "unexpected nonce range"
        );
        let base = prefix(&a[3])?;
        ensure!(!self.seen.contains(&base), "repeated nonce range");
        self.seen.push(base);
        self.next = Some((a[2].clone(), base));
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn setup() -> Ranges {
        let mut r =
            Ranges::new(&json!({"extensions":[EXT],"result":["qtmc/1","00000001",4]})).unwrap();
        r.reset(&json!("A"));
        r.offset = RANGE * 3 / 4;
        r
    }
    #[test]
    fn prefetch_and_switch_only_at_boundary() -> Result<()> {
        let mut r = setup();
        let mut seq = 2;
        assert!(r.prepare(RANGE / 4, &mut seq)?.is_none());
        assert_eq!(r.prepare(RANGE, &mut seq)?, Some(json!(["A", 1])));
        assert!(r.prepare(RANGE, &mut seq)?.is_none());
        assert!(r.receive(&json!({"id":3,"result":["A",1,"A@0001","ffffffff"]}))?);
        r.prepare(RANGE, &mut seq)?;
        assert_eq!(r.submit_id, "A");
        r.offset = RANGE;
        r.prepare(RANGE, &mut seq)?;
        assert_eq!((r.base, r.offset), (0xffffffff00000000, 0));
        assert_eq!(r.submit_id, "A@0001");
        Ok(())
    }
    #[test]
    fn stale_repeated_and_legacy_ranges() -> Result<()> {
        let mut r = setup();
        let mut seq = 2;
        r.prepare(RANGE, &mut seq)?;
        r.reset(&json!("B"));
        assert!(!r.receive(&json!({"id":3,"result":["A",1,"A@0001","00000002"]}))?);
        r.offset = RANGE;
        r.prepare(RANGE, &mut seq)?;
        assert!(r
            .receive(&json!({"id":4,"result":["B",1,"B@0001","00000001"]}))
            .is_err());
        let mut old = Ranges::new(&json!({"result":["qtmc/1","00000001",4]}))?;
        old.reset(&json!("A"));
        old.offset = RANGE;
        assert!(old.prepare(RANGE, &mut seq)?.is_none());
        Ok(())
    }
}
