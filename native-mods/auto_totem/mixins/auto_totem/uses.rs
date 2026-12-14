// The name the refill helper writes, inserted beside `Game::apply_totem`
// (`[[module]]` in horizon-mixin.toml). A helper file holds no `use` line of its
// own, so what it needs is brought in here, in the module that compiles it.
//
// `Contents` is the game's own Bundle (`BundleContents.Mutable`): its weights,
// `remove_one` and `store`, so a Bundle this mod takes a totem out of is left
// exactly as the game leaves it. `ItemStack` reaches the module already, through
// the totem file's own `use horizon_client::{..., items::ItemStack, ...}`.
pub use horizon_client::bundle::Contents;
