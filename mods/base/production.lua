-- City production rules for the base mod

-- on_can_produce: validates if a city can produce the requested item
register_hook("on_can_produce", function(ctx)
    -- Placeholder: always allow for now (tech requirements not yet implemented)
    -- Check civ-specific units if requires_civ is set
    if ctx.requires_civ and ctx.requires_civ ~= "" then
        -- For now, block civ-specific units since civs aren't implemented
        ctx.blocked = true
        ctx.reason = "requires civilization: " .. ctx.requires_civ
    end
    return ctx
end, 50)

-- on_city_process_production: handles shield accumulation and completion
register_hook("on_city_process_production", function(ctx)
    if not ctx.producing then
        return ctx
    end

    ctx.shield_stockpile = ctx.shield_stockpile + ctx.shields_per_turn

    if ctx.shield_stockpile >= ctx.production_cost then
        ctx.production_complete = true
        ctx.overflow = ctx.shield_stockpile - ctx.production_cost
    end

    return ctx
end, 50)
