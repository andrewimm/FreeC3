-- Base building definitions

Building.define({
    id = "palace",
    name = "Palace",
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
    cost = 60,
    maintenance = 1,
    requires = {"pottery"},
})

-- Walls defend a town as a city's size defends a city: see combat.lua
Building.define({
    id = "walls",
    name = "Walls",
    cost = 20,
    maintenance = 0,
    requires = {"masonry"},
})

-- Barracks train the units of the land: see experience.lua
Building.define({
    id = "barracks",
    name = "Barracks",
    cost = 40,
    maintenance = 1,
    requires = {},
})

-- Temples and libraries are what a young city has to gather culture with: see
-- culture.lua for what culture is, and borders.lua for what it gives a city
Building.define({
    id = "temple",
    name = "Temple",
    cost = 60,
    maintenance = 1,
    requires = {"ceremonial_burial"},
    culture = 2,
})

Building.define({
    id = "library",
    name = "Library",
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
