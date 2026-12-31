-- Governments, and what a player's units cost to keep under each.

-- A settlement is a town up to this population, a city up to the next, and a
-- metropolis beyond
TOWN_MAX_POPULATION = 6
CITY_MAX_POPULATION = 12

function settlement_size(population)
    if population <= TOWN_MAX_POPULATION then
        return "town"
    elseif population <= CITY_MAX_POPULATION then
        return "city"
    end
    return "metropolis"
end

Government.define({
    id = "despotism",
    name = "Despotism",
    -- Units that each settlement keeps for nothing, by its size
    free_units = {town = 4, city = 4, metropolis = 4},
    -- Gold a turn for every unit beyond those
    unit_cost = 1,
})

-- What every player is under when the game begins
STARTING_GOVERNMENT = "despotism"

register_hook("on_game_start", function(ctx)
    for _, player in ipairs(Player.all()) do
        Government.set(player, STARTING_GOVERNMENT)
    end
    return ctx
end, 50)

-- on_calculate_unit_support: how many units a player has, how many of them its
-- settlements keep for nothing, and the gold a turn that the rest cost
register_hook("on_calculate_unit_support", function(ctx)
    local player = ctx.player_id
    local government = Government.get(Government.ofPlayer(player))
    local cities = City.cities_for_player(player)
    ctx.units = #Unit.ofPlayer(player)

    -- A people with no settlement yet keeps its own units, and so does one that
    -- nobody governs
    if not government or #cities == 0 then
        ctx.free = ctx.units
        ctx.cost = 0
        return ctx
    end

    -- What the level of difficulty lets the player keep, and then what each
    -- settlement keeps under the government
    local constants = difficulty_constants(player)
    local free = constants.free_units + constants.free_units_per_city * #cities
    for _, city in ipairs(cities) do
        local size = settlement_size(City.get(city, "population"))
        free = free + (government.free_units[size] or 0)
    end
    ctx.free = free
    ctx.cost = math.max(0, ctx.units - free) * government.unit_cost
    return ctx
end, 50)

-- The building of a player's that costs the most to maintain, if any costs
-- anything: the city and the building's id
local function costliest_building(player)
    local found_city, found_building, found_cost = nil, nil, 0
    for _, city in ipairs(City.cities_for_player(player)) do
        for _, building in ipairs(City.get(city, "buildings")) do
            local definition = Building.get(building)
            if definition and definition.maintenance > found_cost then
                found_city, found_building, found_cost = city, building, definition.maintenance
            end
        end
    end
    return found_city, found_building
end

-- The unit of a player's that is cheapest to build again, the newest of them
local function cheapest_unit(player)
    local found, found_cost = nil, nil
    for _, unit in ipairs(Unit.ofPlayer(player)) do
        local cost = UnitType.get(Unit.get(unit, "type_name"), "cost") or 0
        if not found_cost or cost <= found_cost then
            found, found_cost = unit, cost
        end
    end
    return found
end

-- on_treasury_empty: a turn's costs came to more than the treasury held. The debt
-- is not carried, but something that costs gold is given up for it each turn: a
-- building that needs maintenance while there is one, and then a unit, if units
-- are what the player pays for.
register_hook("on_treasury_empty", function(ctx)
    local player = ctx.player_id
    Player.set(player, "gold", 0)

    local city, building = costliest_building(player)
    if city then
        City.removeBuilding(city, building, "the treasury is empty")
        return ctx
    end

    local support = fire_hook("on_calculate_unit_support", {player_id = player})
    if (support.cost or 0) > 0 then
        local unit = cheapest_unit(player)
        if unit then
            Unit.disband(unit, "the treasury is empty")
        end
    end
    return ctx
end, 50)
