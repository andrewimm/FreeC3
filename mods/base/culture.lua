-- Culture: what a city's buildings add to it each turn.
--
-- A building has the culture its definition gives it (buildings.lua). A city
-- gathers what its buildings add, and a player has what their cities have
-- gathered: the engine keeps both numbers and adds a city's gain to its owner's.

-- on_calculate_city_culture: what a turn adds to a city's culture.
-- Context: city_id, culture (starts at 0). Asked whenever the city changes.
register_hook("on_calculate_city_culture", function(ctx)
    for _, building in ipairs(City.get(ctx.city_id, "buildings")) do
        ctx.culture = ctx.culture + Building.get(building).culture
    end
    return ctx
end, 50)

-- A city that is taken begins again: the culture it had gathered was that of
-- the people who held it. They keep it in their own count.
register_hook("on_city_captured", function(ctx)
    City.set(ctx.city_id, "culture", 0)
    return ctx
end, 50)

-- on_city_process_culture: a turn passes for the culture of a city.
-- Context: city_id, player_id, culture (what the city has), culture_before (the
-- same, for handlers that come later), culture_per_turn, border_expanded.
-- The handler leaves what the city has after the turn in ctx.culture.
register_hook("on_city_process_culture", function(ctx)
    ctx.culture = ctx.culture + ctx.culture_per_turn
    return ctx
end, 50)
