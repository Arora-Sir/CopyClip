//! Whether a clip may leave this machine at all. Every rejection carries a readable reason.

use crate::model::{is_text_mime, ClipPayload};

pub struct Policy {
    pub max_chars: u64,
    pub allow_non_text: bool,
    pub allow_sensitive: bool,
    pub allow_images: bool,
    pub max_image_bytes: u64,
    denylist: Vec<fancy_regex::Regex>,
}

impl Default for Policy {
    fn default() -> Self {
        Policy { max_chars: 800_000, allow_non_text: false, allow_sensitive: false, allow_images: false, max_image_bytes: 62_914_560, denylist: Vec::new() }
    }
}

impl Policy {
    /// Replace the denylist. An invalid pattern leaves the old list in place and returns the error.
    pub fn set_denylist(&mut self, patterns: &[String]) -> Result<(), Box<fancy_regex::Error>> {
        let compiled = patterns.iter().map(|p| fancy_regex::Regex::new(p).map_err(Box::new)).collect::<Result<Vec<_>, _>>()?;
        self.denylist = compiled;
        Ok(())
    }

    /// None means allowed.
    pub fn reject_reason(&self, p: &ClipPayload) -> Option<String> {
        if p.size() == 0 {
            return Some("empty".into());
        }
        if p.sensitive && !self.allow_sensitive {
            return Some("flagged sensitive by the source app".into());
        }
        if p.is_image() {
            if !self.allow_images {
                return Some("images disabled (allow_images is false)".into());
            }
            if p.size() as u64 > self.max_image_bytes {
                return Some(format!("image too large ({} > {})", p.size(), self.max_image_bytes));
            }
            return None;
        }
        if !self.allow_non_text && !is_text_mime(&p.mime) {
            return Some(format!("non-text ({}); v1 syncs text only", p.mime));
        }
        if p.char_len() as u64 > self.max_chars {
            return Some(format!("too large ({} > {})", p.char_len(), self.max_chars));
        }
        if let Some(text) = p.text() {
            for re in &self.denylist {
                if re.is_match(&text).unwrap_or(false) {
                    return Some(format!("denylist:{}", re.as_str()));
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_in_order() {
        let mut pol = Policy::default();
        assert_eq!(pol.reject_reason(&ClipPayload::from_text("", "x")).as_deref(), Some("empty"));
        assert_eq!(pol.reject_reason(&ClipPayload::from_text("1", "x").with_sensitive(true)).as_deref(), Some("flagged sensitive by the source app"));
        let img = ClipPayload::new("image/png", vec![1u8; 10], "x");
        assert_eq!(pol.reject_reason(&img).as_deref(), Some("images disabled (allow_images is false)"));
        pol.allow_images = true;
        pol.max_image_bytes = 5;
        assert_eq!(pol.reject_reason(&img).as_deref(), Some("image too large (10 > 5)"));
        assert_eq!(pol.reject_reason(&ClipPayload::new("application/x", vec![1u8], "x")).as_deref(), Some("non-text (application/x); v1 syncs text only"));
        pol.max_chars = 2;
        assert_eq!(pol.reject_reason(&ClipPayload::from_text("héé", "x")).as_deref(), Some("too large (3 > 2)"));
        pol.max_chars = 100;
        pol.set_denylist(&["^pass(?=word)".to_string()]).unwrap();
        assert_eq!(pol.reject_reason(&ClipPayload::from_text("password", "x")).as_deref(), Some("denylist:^pass(?=word)"));
        assert!(pol.set_denylist(&["(".to_string()]).is_err());
        assert_eq!(pol.reject_reason(&ClipPayload::from_text("password", "x")).as_deref(), Some("denylist:^pass(?=word)"));
    }
}
