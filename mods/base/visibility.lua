-- Sight rules for the base mod.
-- The engine asks these whenever it works out what a player sees: for each kind
-- of unit on each kind of terrain, and for each city. The answer may depend on
-- anything in the game, and counts from the moment it changes.

-- Units see one tile around them, and one more from a hill
register_hook("on_calculate_unit_sight", function(ctx)
    ctx.range = 1
    if ctx.terrain == "hill" then
        ctx.range = ctx.range + 1
    end
    return ctx
end)

-- Cities see two tiles past the border of their radius
register_hook("on_calculate_city_sight", function(ctx)
    ctx.range = 2
    return ctx
end)
