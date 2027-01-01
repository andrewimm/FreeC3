-- How the citizens of a city are put to work when nobody has said where

-- Whether a citizen would rather work tile a than tile b: for more food, then for
-- more shields, then for more commerce
local function better(a, b)
    if a.food ~= b.food then return a.food > b.food end
    if a.shields ~= b.shields then return a.shields > b.shields end
    if a.commerce ~= b.commerce then return a.commerce > b.commerce end
    return a.order < b.order
end

-- on_assign_citizens: the engine asks which tiles a city works, when it is founded,
-- when it grows or shrinks, and when its owner leaves it to the rules.
-- Context: city_id, population, citizens (how many are to have a tile) and tiles:
--          every tile the city could work, each {x, y, food, shields, commerce,
--          worked}. `worked` says whether a citizen works the tile now, and the
--          rule sets it to say whether one shall.
register_hook("on_assign_citizens", function(ctx)
    local ranked = {}
    for order, tile in ipairs(ctx.tiles) do
        tile.order = order
        ranked[order] = tile
    end
    -- Citizens stay where they are, and those without a place take the best tiles
    -- that are left. When there are too many, those on the worst tiles leave
    table.sort(ranked, function(a, b)
        if a.worked ~= b.worked then return a.worked end
        return better(a, b)
    end)
    for rank, tile in ipairs(ranked) do
        tile.worked = rank <= ctx.citizens
    end
    return ctx
end, 50)

-- on_can_work_tile: whether a city may put a citizen on a tile of its radius.
-- Context: city_id, player_id, x, y, owner (the player whose land the tile is, if
--          anyone's), blocked, reason
-- A city works its owner's land and no other. So a new city has the eight tiles
-- around it, and the rest of its radius once its border has grown over it.
register_hook("on_can_work_tile", function(ctx)
    if not ctx.owner then
        ctx.blocked = true
        ctx.reason = "the tile is outside your borders"
    elseif ctx.owner ~= ctx.player_id then
        ctx.blocked = true
        ctx.reason = "the tile belongs to another civilization"
    end
    return ctx
end, 50)
