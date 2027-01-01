-- Movement cost calculation for the base mod.
-- Registers a hook that sets movement cost based on terrain type and unit class.
--
-- Movement costs use integer-thirds: 1 movement point = 3 internal units.
-- A step along a road = 1 (1/3 of a movement point), Grassland = 3,
-- Hill/Forest = 6, Mountain/Jungle = 9.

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

-- What it costs a land unit to enter a tile, in movement points: by the terrain
-- and by what grows on it, whichever is more. What is not named costs one.
TERRAIN_MOVEMENT = { hill = 2, mountain = 3 }
VEGETATION_MOVEMENT = { forest = 2, jungle = 3 }

-- Where a unit on wheels (the trait "wheeled") cannot go without a road, by the
-- terrain or by what grows on it.
WHEELS_STOP_AT = { mountain = true, jungle = true }

local function has_trait(unit_id, wanted)
    for _, name in ipairs(unit_id and UnitType.get_traits(unit_id) or {}) do
        if name == wanted then
            return true
        end
    end
    return false
end

-- A step along a road costs a third of a movement point, whatever the land. It
-- is a step from a tile with a road to another: a unit that comes onto a road
-- from open ground, or leaves one, pays for the land it enters. The tile a city
-- stands on is as good as a road.
ROAD_MOVEMENT = 1

local function has_road(road_level, x, y)
    return (road_level or 0) > 0 or City.at(x, y) ~= nil
end

-- A unit with any movement left can always make its next step, whatever the
-- step costs: the engine takes what the unit has. So a cost of three does not
-- keep a unit of one movement point off a mountain; it ends its turn there.
--
-- Context: unit_id, unit_class, from_x, from_y, to_x, to_y, terrain, vegetation
-- and road_level of the tile entered, from_road_level of the tile left; the
-- answer is cost, in thirds of a movement point, or blocked.
register_hook("on_calculate_movement_cost", function(ctx)
    local terrain = ctx.terrain
    local vegetation = ctx.vegetation
    local class = ctx.unit_class or "land"
    local on_water = is_water(terrain)
    local road = has_road(ctx.road_level, ctx.to_x, ctx.to_y)

    -- Ice is impassable for all unit types
    if terrain == "ice" then
        return block(ctx)
    end

    -- Ships: can only move on water
    if class == "sea" then
        if not on_water then
            return block(ctx)
        end
        return allow(ctx, MOVEMENT_POINT)
    end

    -- Land units: cannot enter water
    if on_water then
        return block(ctx)
    end

    if road and has_road(ctx.from_road_level, ctx.from_x, ctx.from_y) then
        return allow(ctx, ROAD_MOVEMENT)
    end

    if not road and (WHEELS_STOP_AT[terrain] or WHEELS_STOP_AT[vegetation])
        and has_trait(ctx.unit_id, "wheeled") then
        return block(ctx)
    end

    local points = math.max(
        TERRAIN_MOVEMENT[terrain] or 1,
        VEGETATION_MOVEMENT[vegetation] or 1)
    return allow(ctx, points * MOVEMENT_POINT)
end, 100)
