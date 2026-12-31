-- Tile yield definitions for the base mod

TILE_YIELDS = {
    grassland = {food = 2, shields = 1, commerce = 0},
    plains    = {food = 1, shields = 1, commerce = 1},
    desert    = {food = 0, shields = 1, commerce = 0},
    tundra    = {food = 1, shields = 0, commerce = 0},
    hill      = {food = 1, shields = 2, commerce = 0},
    coast     = {food = 1, shields = 0, commerce = 2},
    ocean     = {food = 1, shields = 0, commerce = 2},
    mountain  = {food = 0, shields = 1, commerce = 0},
    ice       = {food = 0, shields = 0, commerce = 0},
}

-- Vegetation overlays override base terrain yields
VEGETATION_YIELDS = {
    forest = {food = 1, shields = 2, commerce = 0},
    jungle = {food = 1, shields = 0, commerce = 0},
}

local NO_YIELDS = {food = 0, shields = 0, commerce = 0}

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

    -- Improvement bonuses
    if ctx.improvement == 1 then       -- Mine
        ctx.shields = ctx.shields + 1
    elseif ctx.improvement == 2 then   -- Irrigation
        ctx.food = ctx.food + 1
    end

    return ctx
end, 50)
