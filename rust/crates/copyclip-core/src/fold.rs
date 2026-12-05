//! Folding of identical consecutive log records, as core/logsetup.FoldingHandler does it.
//!
//! NOTE: The first record always passes. Repeats within the window of the last emission are counted, not written.
//! NOTE: A different record, or one after the window, first flushes a "(previous message repeated N more times)" line.

#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub logger: String,
    pub level: String,
    pub message: String,
    /// Exception type name, part of the identity like in Python.
    pub exc: String,
}

pub struct Folder {
    pub window_s: f64,
    last_sig: Option<(String, String, String, String)>,
    last_record: Option<Record>,
    last_emit: f64,
    suppressed: u64,
}

impl Folder {
    pub fn new(window_s: f64) -> Self {
        Folder { window_s, last_sig: None, last_record: None, last_emit: 0.0, suppressed: 0 }
    }

    /// Records to write now, in order, for one incoming record at monotonic time `now`.
    pub fn push(&mut self, rec: Record, now: f64) -> Vec<Record> {
        let sig = (rec.logger.clone(), rec.level.clone(), rec.message.clone(), rec.exc.clone());
        if self.last_sig.as_ref() == Some(&sig) && now - self.last_emit < self.window_s {
            self.suppressed += 1;
            self.last_record = Some(rec);
            return Vec::new();
        }
        let mut out = Vec::new();
        if let Some(summary) = self.flush() {
            out.push(summary);
        }
        self.last_sig = Some(sig);
        self.last_record = Some(rec.clone());
        self.last_emit = now;
        out.push(rec);
        out
    }

    /// The pending summary line, if any repeats were counted.
    pub fn flush(&mut self) -> Option<Record> {
        if self.suppressed == 0 {
            return None;
        }
        let r = self.last_record.as_ref()?;
        let summary = Record {
            logger: r.logger.clone(),
            level: r.level.clone(),
            message: format!("(previous message repeated {} more times)", self.suppressed),
            exc: String::new(),
        };
        self.suppressed = 0;
        Some(summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vectors() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../../tests/vectors/logfold.json")).unwrap();
        let mut f = Folder::new(v["window_s"].as_f64().unwrap());
        let mut lines = Vec::new();
        for r in v["records"].as_array().unwrap() {
            let rec = Record {
                logger: r["logger"].as_str().unwrap().into(),
                level: r["level"].as_str().unwrap().into(),
                message: r["message"].as_str().unwrap().into(),
                exc: String::new(),
            };
            for out in f.push(rec, r["t"].as_f64().unwrap()) {
                lines.push(format!("{} {}: {}", out.level, out.logger, out.message));
            }
        }
        if let Some(out) = f.flush() {
            lines.push(format!("{} {}: {}", out.level, out.logger, out.message));
        }
        let want: Vec<&str> = v["expected"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
        assert_eq!(lines, want);
    }
}
