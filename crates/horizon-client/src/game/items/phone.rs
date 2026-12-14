//! The smartphone: a content-mod item in the off hand, and a real web view on iOS.
//!
//! The touch Offhand button and `key.swapOffhand` swap the hands. While the off hand holds the
//! phone, that press opens or closes the page instead, and no swap packet is sent. The page is a
//! `WKWebView` over the game (`horizon_gamecontroller`), not a texture of the held item: a
//! snapshot of that view misses its video layer. The item's own model is the phone in the hand.
use super::*;

impl Game<'_> {
    /// Open or close the phone when the off hand holds it. True when this press was the phone's,
    /// so the caller must not swap the hands.
    pub(in crate::game) fn open_phone_from_offhand(&mut self) -> bool {
        #[cfg(not(target_os = "ios"))]
        {
            false
        }
        #[cfg(target_os = "ios")]
        {
            let held = self.offhand.as_ref().is_some_and(|stack| {
                stack.count > 0 && horizon_gamecontroller::is_phone_item(&stack.item)
            });
            if !held {
                return false;
            }
            if horizon_gamecontroller::toggle_phone() {
                self.swing_hand(Hand::Off, SwingAnimation::DEFAULT);
            } else {
                self.send_overlay_message(horizon_client::text::Text::literal(
                    "The phone is not ready yet. Press the off-hand button again.",
                ));
            }
            true
        }
    }
}
