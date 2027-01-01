-- Tile yield definitions for the base mod

TILE_YIELDS = {
    grassland = {food = 2, shields = 1, commerce = 0},
    plains    = {food = 1, shields = 1, commerce = 1},
    desert    = {food = 0, shields = 1, commerce = 0},
    tundra    = {food = 1, shields = 0, commerce = 0},
    hill      = {food = 1, shields = 2, commerce = 0},
    coast     = {food = 1, shields = 0, commerce = 2},
    sea       = {food = 1, shields = 0, commerce = 1},
    ocean     = {food = 0, shields = 0, commerce = 0},
    mountain  = {food = 0, shields = 1, commerce = 0},
    ice       = {food = 0, shields = 0, commerce = 0},
}

-- Vegetation overlays override base terrain yields
VEGETATION_YIELDS = {
    forest = {food = 1, shields = 2, commerce = 0},
    jungle = {food = 1, shields = 0, commerce = 0},
}

local NO_YIELDS = {food = 0, shields = 0, commerce = 0}

-- What a tile gains from a river running along it
RIVER_COMMERCE = 1

-- The tile a city stands on is worked without a citizen, and gives the city at
-- least this much whatever the land is
CITY_CENTER_MINIMUM = {food = 2, shields = 1, commerce = 1}

-- on_calculate_tile_yield: returns {food, shields, commerce} for a tile
register_hook("on_calculate_tile_yield", function(ctx)
    -- Vegetation overrides base terrain yields
    local yields = VEGETATION_YIELDS[ctx.vegetation] or TILE_YIELDS[ctx.terrain] or NO_YIELDS
    ctx.food = yields.food
    ctx.shields = yields.shields
    ctx.commerce = yields.commerce

    -- Road bonus: +1 commerce
    if ctx.road_level and ctx.road_level > 0 then
        ctx.commerce = ctx.commerce + 1
    end

    if ctx.river then
        ctx.commerce = ctx.commerce + RIVER_COMMERCE
    end

    -- Improvement bonuses
    if ctx.improvement == 1 then       -- Mine
        ctx.shields = ctx.shields + 1
    elseif ctx.improvement == 2 then   -- Irrigation
        ctx.food = ctx.food + 1
    end

    if ctx.city_id then
        ctx.food = math.max(ctx.food, CITY_CENTER_MINIMUM.food)
        ctx.shields = math.max(ctx.shields, CITY_CENTER_MINIMUM.shields)
        ctx.commerce = math.max(ctx.commerce, CITY_CENTER_MINIMUM.commerce)
    end

    return ctx
end, 50)
