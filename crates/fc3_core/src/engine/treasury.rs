use crate::protocol::{Event, UnitSupport};
use crate::types::PlayerId;

use super::Engine;

impl Engine {
    /// Asks the rules what a player's units cost to keep. Without an answer they
    /// cost nothing.
    fn calculate_unit_support(&self, player: PlayerId) -> UnitSupport {
        let ask = || -> mlua::Result<UnitSupport> {
            let ctx = self.scripts.lua.create_table_with_capacity(0, 4)?;
            ctx.set("player_id", player.0 as i64)?;
            ctx.set("units", 0)?;
            ctx.set("free", 0)?;
            ctx.set("cost", 0)?;
            let answer = self.scripts.fire_hook("on_calculate_unit_support", ctx)?;
            Ok(UnitSupport {
                units: answer.get("units")?,
                free: answer.get("free")?,
                cost: answer.get("cost")?,
            })
        };
        ask().unwrap_or_default()
    }

    /// Works out anew what the units of every player cost to keep, if something
    /// that it may hang on has changed since the last time: a unit came or went,
    /// a city changed, or a player came under another government. The answers are
    /// kept with the players, for their views and for the end of their turns.
    pub(super) fn settle_unit_support(&self) {
        let players = {
            let mut world = self.world.borrow_mut();
            let units = world.units.revision();
            let stale = std::mem::take(&mut world.unit_support_stale)
                || self.units_supported.replace(Some(units)) != Some(units);
            if !stale {
                return;
            }
            world.players.len()
        };
        for player in 0..players {
            let support = self.calculate_unit_support(PlayerId(player as u8));
            self.world.borrow_mut().players[player].unit_support = support;
        }
    }

    /// Closes a player's accounts for the turn: the commerce of its cities goes to
    /// the treasury and to research, and the maintenance of its buildings and the
    /// support of its units are paid from the treasury. If the treasury cannot pay,
    /// the `on_treasury_empty` hook says what becomes of the debt and what the
    /// player loses for it.
    pub(super) fn settle_accounts(&mut self, player: PlayerId, events: &mut Vec<Event>) {
        self.settle_unit_support();
        let balance = {
            let mut world = self.world.borrow_mut();
            let (commerce, maintenance) = world.commerce_and_maintenance(player);
            let Some(account) = world.players.get_mut(player.0 as usize) else {
                return;
            };
            account.gold += commerce - maintenance - account.unit_support.cost;
            if account.researching.is_some() {
                account.science += commerce;
            }
            account.gold
        };
        if balance >= 0 {
            return;
        }

        let shortfall = -balance;
        events.push(Event::TreasuryEmpty { player, shortfall });
        self.fire_hook_simple(
            "on_treasury_empty",
            &[
                ("player_id", player.0 as i64),
                ("shortfall", shortfall as i64),
            ],
        );
        events.append(&mut self.world.borrow_mut().pending_events);
        // The player may have lost buildings and units over it
        self.settle_changes();
    }
}
