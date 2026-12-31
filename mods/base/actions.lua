-- actions.lua — Action definitions for the base mod

-- Improvement type constants (must match yields.lua)
IMPROVEMENT_MINE = 1
IMPROVEMENT_IRRIGATION = 2

-- Marks an action as unavailable, with the reason shown to the player
local function block(ctx, reason)
    ctx.blocked = true
    ctx.reason = reason
    return ctx
end

-- Terrain that neither cities nor roads can be built on
local function is_unbuildable(terrain)
    return terrain == "ocean" or terrain == "coast" or terrain == "mountain"
end

Action.define({
    id = "build_city",
    name = "Build City",
    hotkey = "B",
    turns = 0,
    consumes_unit = true,
    animation_name = "BUILD",
    icon = {7, 1},
    valid_conditions = function(ctx)
        if is_unbuildable(ctx.terrain) then
            return block(ctx, "cannot found a city on " .. ctx.terrain)
        end
        -- Block within 2 tiles of an existing city, measured around the map's
        -- edges where it wraps
        for _, pos in ipairs(City.all_positions()) do
            local dx = math.abs(ctx.x - pos.x)
            if ctx.wrap_x then
                dx = math.min(dx, ctx.map_width - dx)
            end
            local dy = math.abs(ctx.y - pos.y)
            if ctx.wrap_y then
                dy = math.min(dy, ctx.map_height - dy)
            end
            if math.max(dx, dy) <= 2 then
                return block(ctx, "too close to an existing city")
            end
        end
        return ctx
    end,
    on_complete = function(ctx)
        local name = CityNames.next(ctx.player_id)
        City.create(name, ctx.player_id, ctx.x, ctx.y)
    end,
})

Action.define({
    id = "build_road",
    name = "Build Road",
    hotkey = "R",
    turns = 2,
    consumes_unit = false,
    animation_name = "ROAD",
    icon = {0, 2},
    valid_conditions = function(ctx)
        if is_unbuildable(ctx.terrain) then
            return block(ctx, "cannot build a road on " .. ctx.terrain)
        end
        local road = Tile.get(ctx.x, ctx.y, "road_level")
        if road and road > 0 then
            return block(ctx, "road already exists")
        end
        return ctx
    end,
    on_complete = function(ctx)
        Tile.set(ctx.x, ctx.y, "road_level", 1)
    end,
})

Action.define({
    id = "build_mine",
    name = "Build Mine",
    hotkey = "M",
    turns = 3,
    consumes_unit = false,
    animation_name = "MINE",
    icon = {3, 2},
    valid_conditions = function(ctx)
        if ctx.terrain ~= "hill" then
            return block(ctx, "mines can only be built on hills")
        end
        local imp = Tile.get(ctx.x, ctx.y, "improvement")
        if imp ~= nil then
            return block(ctx, "improvement already exists")
        end
        return ctx
    end,
    on_complete = function(ctx)
        Tile.set(ctx.x, ctx.y, "improvement", IMPROVEMENT_MINE)
    end,
})

Action.define({
    id = "build_irrigation",
    name = "Build Irrigation",
    hotkey = "I",
    turns = 3,
    consumes_unit = false,
    animation_name = "IRRIGATE",
    icon = {4, 2},
    valid_conditions = function(ctx)
        if ctx.terrain ~= "grassland" and ctx.terrain ~= "plains" and ctx.terrain ~= "desert" then
            return block(ctx, "irrigation can only be built on grassland, plains, or desert")
        end
        local vegetation = ctx.vegetation or "none"
        if vegetation ~= "none" then
            return block(ctx, "must clear vegetation before irrigating")
        end
        local imp = Tile.get(ctx.x, ctx.y, "improvement")
        if imp ~= nil then
            return block(ctx, "improvement already exists")
        end
        return ctx
    end,
    on_complete = function(ctx)
        Tile.set(ctx.x, ctx.y, "improvement", IMPROVEMENT_IRRIGATION)
    end,
})
