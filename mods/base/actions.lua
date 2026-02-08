-- actions.lua — Action definitions for the base mod

Action.define({
    id = "found_city",
    name = "Found City",
    hotkey = "F",
    turns = 0,
    consumes_unit = true,
    valid_conditions = function(ctx)
        -- Block on ocean, coast, mountain
        if ctx.terrain == "ocean" or ctx.terrain == "coast" or ctx.terrain == "mountain" then
            ctx.blocked = true
            ctx.reason = "cannot found a city on " .. ctx.terrain
            return ctx
        end
        -- Block within 2 tiles of existing city (Chebyshev distance)
        local cities = City.all_positions()
        local map_width = ctx.map_width
        local wrap_x = ctx.wrap_x
        for _, pos in ipairs(cities) do
            local dx = math.abs(ctx.x - pos.x)
            if wrap_x and map_width then
                dx = math.min(dx, map_width - dx)
            end
            local dy = math.abs(ctx.y - pos.y)
            if math.max(dx, dy) <= 2 then
                ctx.blocked = true
                ctx.reason = "too close to an existing city"
                return ctx
            end
        end
        return ctx
    end,
    on_complete = function(ctx)
        local name = CityNames.next(ctx.player_id)
        City.create(name, ctx.player_id, ctx.x, ctx.y)
    end,
})
