-- Movement cost calculation for the base mod.
-- Registers a hook that sets movement cost based on terrain type and unit class.
--
-- Movement costs use integer-thirds: 1 movement point = 3 internal units.
-- Road = 1 (1/3 of a movement point), Grassland = 3, Hill/Forest = 6.

-- One movement point, in the thirds that movement is counted in
MOVEMENT_POINT = 3

local function block(ctx)
    ctx.cost = -1
    ctx.blocked = true
    return ctx
end

local function allow(ctx, cost)
    ctx.cost = cost
    ctx.blocked = false
    return ctx
end

register_hook("on_calculate_movement_cost", function(ctx)
    local terrain = ctx.terrain
    local road_level = ctx.road_level or 0
    local class = ctx.unit_class or "land"
    local is_water = terrain == "ocean" or terrain == "coast"

    -- Ice is impassable for all unit types
    if terrain == "ice" then
        return block(ctx)
    end

    -- Ships: can only move on ocean/coast
    if class == "sea" then
        if not is_water then
            return block(ctx)
        end
        return allow(ctx, road_level > 0 and 1 or 3)
    end

    -- Land units: cannot enter ocean or coast
    if is_water then
        return block(ctx)
    end

    -- Roads override terrain cost (1/3 of a movement point)
    if road_level > 0 then
        return allow(ctx, 1)
    end

    if terrain == "mountain" then
        return block(ctx)
    end

    -- Check for ignore_terrain_cost trait (scout-type units)
    if ctx.unit_id then
        local traits = UnitType.get_traits(ctx.unit_id)
        if traits then
            for _, trait_name in ipairs(traits) do
                if trait_name == "ignore_terrain_cost" then
                    return allow(ctx, 3) -- flat 1 movement point regardless of terrain
                end
            end
        end
    end

    -- Terrain/vegetation costs (integer-thirds: 3 = 1 movement point)
    local vegetation = ctx.vegetation
    if terrain == "hill" or vegetation == "forest" or vegetation == "jungle" then
        return allow(ctx, 6)
    end
    return allow(ctx, 3)
end, 100)
