use super::Engine;

impl Engine {
    /// Asks the rules which year the turn is and how it is written, and keeps
    /// both in the world.
    pub(super) fn settle_date(&self) {
        let turn = self.world.borrow().turn;
        let (year, date) = self.date_of_turn(turn);
        let mut world = self.world.borrow_mut();
        world.year = year;
        world.date = date;
    }

    /// Which year a turn is and how it is written, as the rules say in the
    /// `on_calculate_date` hook. Without a rule the year is the number of the
    /// turn.
    pub fn date_of_turn(&self, turn: u32) -> (i32, String) {
        let ask = || -> mlua::Result<(i32, Option<String>)> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("turn", turn)?;
            ctx.set("year", turn)?;
            let ctx = self.scripts.fire_hook("on_calculate_date", ctx)?;
            Ok((ctx.get("year")?, ctx.get("date")?))
        };
        let (year, date) = ask().unwrap_or((turn as i32, None));
        (year, date.unwrap_or_else(|| year.to_string()))
    }
}
