-- Base building definitions
--
-- A building's `icon` is its row on the sheets of building pictures of an
-- install (Art/city screen/buildings-small.pcx and buildings-large.pcx),
-- counted from 0.

Building.define({
    id = "palace",
    name = "Palace",
    icon = 0,
    cost = 200,
    maintenance = 0,
    requires = {},
    culture = 1,
    can_produce = function(ctx)
        ctx.blocked = true
        ctx.reason = "cannot build Palace"
        return ctx
    end,
})

Building.define({
    id = "granary",
    name = "Granary",
    icon = 2,
    cost = 60,
    maintenance = 1,
    requires = {"pottery"},
})

-- Walls defend a town as a city's size defends a city: see combat.lua
Building.define({
    id = "walls",
    name = "Walls",
    icon = 7,
    cost = 20,
    maintenance = 0,
    requires = {"masonry"},
})

-- Barracks train the units of the land: see experience.lua
Building.define({
    id = "barracks",
    name = "Barracks",
    icon = 1,
    cost = 40,
    maintenance = 1,
    requires = {},
})

-- Temples and libraries are what a young city has to gather culture with: see
-- culture.lua for what culture is, and borders.lua for what it gives a city
Building.define({
    id = "temple",
    name = "Temple",
    icon = 3,
    cost = 60,
    maintenance = 1,
    requires = {"ceremonial_burial"},
    culture = 2,
})

Building.define({
    id = "library",
    name = "Library",
    icon = 5,
    cost = 80,
    maintenance = 1,
    requires = {"literature"},
    culture = 3,
})

-- Auto-add Palace when founding the player's first city
register_hook("on_city_founded", function(ctx)
    local cities = City.cities_for_player(ctx.player_id)
    if #cities == 1 then
        City.add_building(ctx.city_id, "palace")
    end
    return ctx
end, 50)
