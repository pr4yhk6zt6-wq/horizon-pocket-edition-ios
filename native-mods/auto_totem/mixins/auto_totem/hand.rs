// Fill the off hand with the next death-protection item, once a totem has been
// used up.
//
// Compiled as a local function inside `Game::apply_totem`
// (`horizon-mixin.toml`, `auto_totem:refill`): `game` is `&mut *self`, `value` is
// what `apply_totem` is about to return — `None` when no totem fired — and the
// same value goes back, so the game's own behaviour (health to 1, the effects, the
// entity event, the stat) is untouched.
//
// Every way a totem is used up in this app goes through `Game::apply_totem`:
// `Game::tick` -> `tick_totem` for this window's player, and `lan_actions` for each
// LAN player after their body is swapped back in. So this one hook covers a
// single-player world, a shared world and a LAN world, and it runs only when a
// totem was really used — no tick hook, no per-tick scan.
//
// Every write goes through `Game::slot_set`, the writer the game's own menus and
// `/item` use: it journals the player first (`journal_player`) and swaps the off
// hand through `player_on_equip`, so the tick's sync reaches the client and a
// refused write is undone by the storage transaction this opens around both
// writes. Nothing is written unless the off hand is empty: a shield, or anything
// else in it, is never replaced.
//
// The source is what `checkTotemDeathProtection` itself would have looked at, one
// hand at a time: the selected hotbar slot first, then the other inventory slots,
// then the off hand. Each stack is asked the game's own death-protection test
// (`self.has_death_protection`, the one `apply_totem` uses), so a custom item
// carrying the component counts too. Bundles go through the game's own
// `bundle::Contents` (weights, `remove_one`, `store`), and Shulker Boxes are found
// by the same id test the app's own `game::world::storage::is_shulker_box` makes,
// and read and written through their `minecraft:container` component, every other
// entry keeping its slot index. A
// totem inside a Bundle that is itself inside a Shulker Box is left where it is:
// that is the one case this version does not fill, on purpose.
fn refill(
    game: &mut crate::game::Game<'_>,
    value: Option<crate::game::totem::Body>,
) -> Option<crate::game::totem::Body> {
    // Nothing was used up.
    let Some(body) = value else {
        return value;
    };

    // 1. Only this process's own player: a logical server (the integrated server
    //    thread, or a LAN host) — never a window that joined a server, whose world
    //    is not simulated here. Then only a living survival or adventure player: a
    //    spectator, creative, and a dead or dying player keep no inventory filled.
    if !game.is_logical_server() || game.remote.is_some() {
        return Some(body);
    }
    if game
        .player
        .as_ref()
        .is_none_or(|player| player.health.totem_used || player.health.health() <= 0.0)
    {
        return Some(body);
    }
    if !matches!(
        game.mode,
        horizon_client::command::args::GameMode::Survival
            | horizon_client::command::args::GameMode::Adventure
    ) {
        return Some(body);
    }
    // 2. Only an empty off hand: a shield, or anything else in it, is never
    //    replaced. `apply_totem` has just emptied it when the totem came from here.
    if game.offhand.is_some() {
        return Some(body);
    }

    // 3. Find a source, in the order the mod promises: the selected hotbar slot,
    //    then the other inventory slots (hotbar and main rows), then a Bundle,
    //    then a Shulker Box. Reads only.
    //    `(kind, slot, entry)`: 0 a plain stack, 1 a Bundle entry, 2 a Shulker Box
    //    entry.
    let selected = game.selected.min(35);
    let order = std::iter::once(selected).chain((0..game.inventory.len().min(36)).filter(|at| *at != selected));
    let mut plan: Option<(u8, usize, usize)> = None;
    for at in order {
        let Some(stack) = game.inventory[at].as_ref().filter(|stack| stack.count > 0) else {
            continue;
        };
        if game.has_death_protection(stack) {
            plan = Some((0, at, 0));
            break;
        }
        let bundle = stack
            .data()
            .is_some_and(|data| !data.bundle_contents.is_empty());
        if bundle && plan.is_none_or(|(kind, ..)| kind > 1) {
            let entry = stack.data().and_then(|data| {
                data.bundle_contents
                    .iter()
                    .position(|held| game.has_death_protection(held))
            });
            if let Some(entry) = entry {
                plan = Some((1, at, entry));
                continue;
            }
        }
        // `game::world::storage::is_shulker_box`: `name.ends_with("shulker_box")`
        if stack.item.ends_with("shulker_box") && plan.is_none_or(|(kind, ..)| kind > 2) {
            let entry = stack.data().and_then(|data| {
                data.container
                    .iter()
                    .position(|(_, held)| game.has_death_protection(held))
            });
            if let Some(entry) = entry {
                plan = Some((2, at, entry));
            }
        }
    }
    let Some((kind, at, entry)) = plan else {
        return Some(body);
    };

    // 4. Take one item out of that source. The stack is cloned first, so nothing
    //    of `game` stays borrowed while the writes below run.
    let Some(source) = game.inventory.get(at).cloned().flatten() else {
        return Some(body);
    };
    let mut moved: Option<ItemStack> = None;
    let mut left = source.clone();
    match kind {
        // A plain stack: one item off its top.
        0 => {
            let mut one = source;
            one.count = 1;
            moved = Some(one);
            left.count = left.count.saturating_sub(1);
        }
        // One entry out of the Bundle, by the game's own rules: the entry keeps its
        // place in the order, the weights follow, and `selectedItem` ends at -1, as
        // `BundleContents.Mutable.removeOne` leaves it. `remove_one` takes the
        // selected entry else the first, so the entries ahead of the totem's own are
        // taken out and put straight back, unchanged, ahead of the rest.
        1 => {
            let items = game.items();
            let inside = left
                .data()
                .map_or_else(Vec::new, |data| data.bundle_contents.clone());
            let mut contents = Contents::from_items(items, inside);
            if let Some(held) = contents
                .items()
                .get(entry)
                .filter(|held| held.count > 0)
                .cloned()
            {
                let mut one = held;
                one.count = 1;
                moved = Some(one);
                let mut taken: Option<ItemStack> = None;
                for _ in 0..=entry {
                    taken = contents.remove_one(items);
                }
                if let Some(mut rest) = taken.filter(|rest| rest.count > 1) {
                    rest.count -= 1;
                    contents.try_insert(items, &mut rest);
                }
                contents.store(&mut left);
            }
        }
        // One entry out of the Shulker Box's `minecraft:container` component; every
        // other entry keeps its slot index, and an emptied slot goes back to air.
        2 => {
            let held = left
                .data()
                .and_then(|data| data.container.get(entry))
                .map(|(_, held)| held.clone())
                .filter(|held| held.count > 0);
            if let Some(held) = held {
                let mut one = held.clone();
                one.count = 1;
                moved = Some(one);
                if let Some(data) = left.extra.as_deref_mut() {
                    match data.container.get_mut(entry) {
                        Some((_, slot)) if slot.count > 1 => slot.count -= 1,
                        Some(_) => {
                            data.container.remove(entry);
                        }
                        None => {}
                    }
                }
                left.tidy();
            }
        }
        _ => {}
    }
    let Some(moved) = moved else {
        return Some(body);
    };

    // 5. Both writes in one storage transaction: the off hand first, then what the
    //    source lost (an emptied slot is written as `None`). If either is refused,
    //    the transaction rolls back and nothing has moved.
    let rest = (left.count > 0).then_some(left);
    let seal = game.transaction_open();
    let placed = game.slot_set(&crate::game::commands::items::Slot::Offhand, Some(moved));
    let taken = placed && game.slot_set(&crate::game::commands::items::Slot::Inv(at), rest);
    game.transaction_close(&seal, taken);
    Some(body)
}
