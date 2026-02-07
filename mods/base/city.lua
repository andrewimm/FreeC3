-- City founding rules for the base mod

-- on_can_found_city: validates whether a city can be founded at the given location
register_hook("on_can_found_city", function(ctx)
    -- Block founding on ocean, coast, mountain
    if ctx.terrain == "ocean" or ctx.terrain == "coast" or ctx.terrain == "mountain" then
        ctx.blocked = true
        ctx.reason = "cannot found a city on " .. ctx.terrain
        return ctx
    end

    -- Block founding within 2 tiles of an existing city (Civ3 minimum spacing)
    if ctx.existing_cities then
        for _, city_pos in ipairs(ctx.existing_cities) do
            local dx = math.abs(ctx.x - city_pos.x)
            if ctx.wrap_x and ctx.map_width then
                dx = math.min(dx, ctx.map_width - dx)
            end
            local dy = math.abs(ctx.y - city_pos.y)
            local dist = math.max(dx, dy)
            if dist <= 2 then
                ctx.blocked = true
                ctx.reason = "too close to an existing city"
                return ctx
            end
        end
    end

    return ctx
end, 50)
