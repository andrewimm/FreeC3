-- Culture: what a city's buildings add to it each turn.
--
-- A building has the culture its definition gives it (buildings.lua), and twice
-- that once it has stood a thousand years. A city gathers what its buildings
-- add, and a player has what their cities have gathered: the engine keeps both
-- numbers and adds a city's gain to its owner's.

-- A building that has stood this many years adds twice its culture
CULTURE_DOUBLES_AFTER_YEARS = 1000

-- How many years a city's building has stood, by the calendar (calendar.lua),
-- or nil if the city has none like it
function building_age(city_id, building)
    local built = City.buildingTurn(city_id, building)
    return built and Engine.year() - year_of_turn(built)
end

-- What a building of a city adds to the city's culture each turn
function building_culture(city_id, building)
    local culture = Building.get(building).culture
    local age = building_age(city_id, building)
    if age and age >= CULTURE_DOUBLES_AFTER_YEARS then
        culture = culture * 2
    end
    return culture
end

-- on_calculate_city_culture: what a turn adds to a city's culture.
-- Context: city_id, culture (starts at 0). Asked whenever the city changes, and
-- at the start of each turn of its owner, since buildings age.
register_hook("on_calculate_city_culture", function(ctx)
    for _, building in ipairs(City.get(ctx.city_id, "buildings")) do
        ctx.culture = ctx.culture + building_culture(ctx.city_id, building)
    end
    return ctx
end, 50)

-- A city that is taken begins again: the culture it had gathered was that of
-- the people who held it. They keep it in their own count. Its buildings are
-- new to those who took it, however long they have stood.
register_hook("on_city_captured", function(ctx)
    City.set(ctx.city_id, "culture", 0)
    for _, building in ipairs(City.get(ctx.city_id, "buildings")) do
        City.setBuildingTurn(ctx.city_id, building, Engine.turn())
    end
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
