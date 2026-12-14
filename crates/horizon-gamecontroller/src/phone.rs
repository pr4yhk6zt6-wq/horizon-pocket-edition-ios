//! The smartphone item id, shared by the content mod and the iOS web view.

/// `data/phone/horizon/item/smartphone.json`.
pub const ITEM_ID: &str = "phone:smartphone";

/// True for that item, including one renamed at an anvil (the id does not change).
pub fn is_phone(item_id: &str) -> bool {
    item_id == ITEM_ID
}

/// A page address from the phone's bar.
///
/// `javascript:`, `file:` and `data:` are refused. A bare host gets `https://`. Anything else with
/// a scheme is refused, so the bar cannot hand iOS an arbitrary URL.
pub fn browser_url(raw: &str) -> Option<String> {
    let text = raw.trim();
    if text.is_empty() || text.contains([' ', '\n', '\r', '\t']) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("javascript:")
        || lower.starts_with("file:")
        || lower.starts_with("data:")
    {
        return None;
    }
    if lower.starts_with("https://") || lower.starts_with("http://") {
        Some(text.to_owned())
    } else if lower.contains("://") {
        None
    } else {
        Some(format!("https://{text}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_phone_id_matches() {
        assert!(is_phone(ITEM_ID));
        assert!(!is_phone("minecraft:stick"));
        assert!(!is_phone("phone:smartphone_case"));
    }

    #[test]
    fn the_bar_accepts_a_host_and_refuses_a_script() {
        assert_eq!(
            browser_url("  google.com "),
            Some("https://google.com".to_owned())
        );
        assert_eq!(
            browser_url("https://m.youtube.com/"),
            Some("https://m.youtube.com/".to_owned())
        );
        assert_eq!(
            browser_url("http://192.168.1.2/"),
            Some("http://192.168.1.2/".to_owned())
        );
        assert_eq!(browser_url("javascript:alert(1)"), None);
        assert_eq!(browser_url("file:///etc/passwd"), None);
        assert_eq!(browser_url("data:text/html,hi"), None);
        assert_eq!(browser_url("not a url"), None);
        assert_eq!(browser_url(""), None);
    }
}
