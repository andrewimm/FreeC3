-- Turn lifecycle hooks for the base mod.
-- Resets unit state at the start of each player's turn.

-- What a wounded unit recovers at the start of a turn
HEALING_PER_TURN = 1

-- A unit that neither moved nor attacked in its last turn recovers, unless it
-- stands on the land of another player: a hit point, or all of them in a city
-- of its owner's that trains units like it (experience.lua). This comes before
-- the unit's turn is reset, which forgets what it did.
register_hook("on_turn_start_unit", function(ctx)
    local uid = ctx.unit_id
    local hp, max_hp = Unit.get(uid, "hp"), Unit.get(uid, "max_hp")
    if hp >= max_hp or Unit.get(uid, "has_moved") or (Unit.get(uid, "attacks") or 0) > 0 then
        return ctx
    end
    local x, y, owner = Unit.get(uid, "x"), Unit.get(uid, "y"), Unit.get(uid, "owner")
    local land = Tile.get(x, y, "owner")
    if land ~= nil and land ~= owner then
        return ctx
    end
    local city = City.at(x, y)
    local class = UnitType.get(Unit.get(uid, "type_name"), "class")
    if city and City.get(city, "owner") == owner and trains_units(city, class) then
        Unit.set(uid, "hp", max_hp)
    else
        Unit.set(uid, "hp", math.min(max_hp, hp + HEALING_PER_TURN))
    end
    return ctx
end, 50)

register_hook("on_turn_start_unit", function(ctx)
    local uid = ctx.unit_id
    -- Reset movement to max
    local max_move = Unit.get(uid, "max_movement")
    Unit.set(uid, "movement", max_move)
    -- Reset has_moved flag
    Unit.set(uid, "has_moved", false)
    -- Reset skipped flag
    Unit.set(uid, "skipped", false)
    -- And what it has attacked
    Unit.set(uid, "attacks", 0)
end, 100)
