use super::Engine;

impl Engine {
    /// Asks the rules which year the turn is and how it is written, in the
    /// `on_calculate_date` hook, and keeps both in the world. Without a rule the
    /// year is the number of the turn.
    pub(super) fn settle_date(&self) {
        let turn = self.world.borrow().turn;
        let ask = || -> mlua::Result<(i32, Option<String>)> {
            let ctx = self.scripts.lua.create_table()?;
            ctx.set("turn", turn)?;
            ctx.set("year", turn)?;
            let ctx = self.scripts.fire_hook("on_calculate_date", ctx)?;
            Ok((ctx.get("year")?, ctx.get("date")?))
        };
        let (year, date) = ask().unwrap_or((turn as i32, None));
        let mut world = self.world.borrow_mut();
        world.year = year;
        world.date = date.unwrap_or_else(|| year.to_string());
    }
}
