-- Movement cost calculation for the base mod.
-- Registers a hook that sets movement cost based on terrain type.

register_hook("on_calculate_movement_cost", function(ctx)
    local terrain = ctx.terrain
    local road_level = ctx.road_level or 0

    -- Roads override terrain cost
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

    -- Terrain costs
    if terrain == "hill" or terrain == "forest" or terrain == "jungle" then
        ctx.cost = 2
    elseif terrain == "grassland" or terrain == "plains" or terrain == "desert"
        or terrain == "tundra" or terrain == "coast" then
        ctx.cost = 1
    else
        ctx.cost = 1
    end

    ctx.blocked = false
    return ctx
end, 100)
