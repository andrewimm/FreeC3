-- Sight rules for the base mod.
-- The engine asks these whenever it works out what a player sees: for each kind
-- of unit on each kind of terrain, and for each player's land. The answer may
-- depend on anything in the game, and counts from the moment it changes.

-- Units see one tile around them, and one more from a hill
register_hook("on_calculate_unit_sight", function(ctx)
    ctx.range = 1
    if ctx.terrain == "hill" then
        ctx.range = ctx.range + 1
    end
    return ctx
end)

-- A player sees their land and one tile past its border, as if a unit stood on
-- every tile of it. So a city sees further as its border grows.
-- Context: player_id, range (tiles past the border; negative for no sight at all)
register_hook("on_calculate_territory_sight", function(ctx)
    ctx.range = 1
    return ctx
end)
