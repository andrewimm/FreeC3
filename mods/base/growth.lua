-- City growth rules for the base mod

-- Food consumption: 2 food per population per turn (Civ3 standard)
FOOD_PER_POP = 2

-- A city is a town up to this many citizens, a city up to the second number,
-- and a metropolis beyond
TOWN_MAX_POPULATION = 6
CITY_MAX_POPULATION = 12

function city_size(population)
    if population <= TOWN_MAX_POPULATION then
        return "town"
    elseif population <= CITY_MAX_POPULATION then
        return "city"
    end
    return "metropolis"
end

-- Growth threshold: food_needed = 10 + 2 * population, as the city's owner pays
-- it at the game's level of difficulty
function food_needed_for_growth(population, player)
    return difficulty_cost(player, 10 + 2 * population)
end

-- on_calculate_growth_threshold: what a city's owner is shown as the food it
-- needs to grow
register_hook("on_calculate_growth_threshold", function(ctx)
    ctx.threshold = food_needed_for_growth(ctx.population, City.get(ctx.city_id, "owner"))
    return ctx
end)

-- on_city_process_food: handles food accumulation, growth, and starvation
register_hook("on_city_process_food", function(ctx)
    local net_food = ctx.food_per_turn - (ctx.population * FOOD_PER_POP)
    ctx.food_stockpile = ctx.food_stockpile + net_food
    ctx.net_food = net_food

    local needed = food_needed_for_growth(ctx.population, City.get(ctx.city_id, "owner"))
    if ctx.food_stockpile >= needed then
        -- Grow
        ctx.population = ctx.population + 1
        ctx.food_stockpile = ctx.food_stockpile - needed
        ctx.grew = true
    elseif ctx.food_stockpile < 0 and ctx.population > 1 then
        -- Starve
        ctx.population = ctx.population - 1
        ctx.food_stockpile = 0
        ctx.starved = true
    elseif ctx.food_stockpile < 0 then
        -- Pop 1 cannot starve below 1
        ctx.food_stockpile = 0
    end

    return ctx
end, 50)

-- Granary effect: preserve 50% food on city growth
register_hook("on_city_process_food", function(ctx)
    if ctx.grew and City.has_building(ctx.city_id, "granary") then
        local owner = City.get(ctx.city_id, "owner")
        local needed = food_needed_for_growth(ctx.population - 1, owner)
        ctx.food_stockpile = math.floor(needed / 2)
    end
    return ctx
end, 60)
