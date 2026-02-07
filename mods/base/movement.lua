-- Movement cost calculation for the base mod.
-- Registers a hook that sets movement cost based on terrain type.
--
-- Movement costs use integer-thirds: 1 movement point = 3 internal units.
-- Road = 1 (1/3 of a movement point), Grassland = 3, Hill/Forest = 6.

register_hook("on_calculate_movement_cost", function(ctx)
    local terrain = ctx.terrain
    local road_level = ctx.road_level or 0

    -- Roads override terrain cost (1/3 of a movement point)
    if road_level > 0 then
        ctx.cost = 1
        ctx.blocked = false
        return ctx
    end

    -- Impassable terrain
    if terrain == "mountain" or terrain == "ocean" then
        ctx.cost = -1
        ctx.blocked = true
        return ctx
    end

    -- Terrain costs (integer-thirds: 3 = 1 movement point)
    if terrain == "hill" or terrain == "forest" or terrain == "jungle" then
        ctx.cost = 6
    elseif terrain == "grassland" or terrain == "plains" or terrain == "desert"
        or terrain == "tundra" or terrain == "coast" then
        ctx.cost = 3
    else
        ctx.cost = 3
    end

    ctx.blocked = false
    return ctx
end, 100)
