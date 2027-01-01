-- units.lua — Base game unit type definitions
--
-- A type's `icon` is its place on the sheet of unit icons of an install
-- (Art/Units/units_32.pcx), counted along the rows from 0.

UnitType.define({
    name = "warrior",
    icon = 6,
    attack = 1,
    defense = 1,
    movement = 1,
    cost = 10,
    class = "land",
    art_ini = "Art/Units/warrior/Warrior.INI",
})

UnitType.define({
    name = "spearman",
    icon = 8,
    attack = 1,
    defense = 2,
    movement = 1,
    cost = 20,
    class = "land",
    art_ini = "Art/Units/Spearman/Spearman.INI",
    can_produce = function(ctx)
        if not Tech.has_researched(ctx.player_id, "bronze_working") then
            ctx.blocked = true
            ctx.reason = "requires Bronze Working"
        end
        return ctx
    end,
})

UnitType.define({
    name = "swordsman",
    icon = 9,
    attack = 3,
    defense = 2,
    movement = 1,
    cost = 30,
    class = "land",
    art_ini = "Art/Units/Swordsman/Swordsman.INI",
    -- TODO: requires Iron Working tech + iron strategic resource
})

-- A scout neither attacks nor defends, and is not captured either: a unit that
-- attacks it destroys it
UnitType.define({
    name = "scout",
    icon = 2,
    attack = 0,
    defense = 0,
    movement = 2,
    cost = 10,
    class = "land",
    art_ini = "Art/Units/Scout/Scout.INI",
})

UnitType.define({
    name = "galley",
    icon = 29,
    attack = 1,
    defense = 1,
    movement = 3,
    cost = 30,
    class = "sea",
    art_ini = "Art/Units/Galley/Galley.INI",
    can_produce = function(ctx)
        if not is_coastal(ctx.x, ctx.y) then
            ctx.blocked = true
            ctx.reason = "requires a coastal city"
        end
        return ctx
    end,
})

-- A settler takes citizens along to found the new city with. The city that builds
-- one must be left with a citizen of its own
SETTLER_POPULATION_COST = 2

UnitType.define({
    name = "settler",
    icon = 0,
    attack = 0,
    defense = 0,
    movement = 1,
    cost = 30,
    class = "land",
    traits = {"capturable"},
    actions = {"build_city"},
    art_ini = "Art/Units/Settler/settler.INI",
    can_produce = function(ctx)
        local needed = SETTLER_POPULATION_COST + 1
        if ctx.population < needed then
            ctx.blocked = true
            ctx.reason = string.format(
                "city needs population %d or more to build a settler", needed)
        end
        return ctx
    end,
    -- The city may have shrunk since it started on the settler
    on_produced = function(ctx)
        local population = City.get(ctx.city_id, "population")
        City.set(ctx.city_id, "population",
            math.max(1, population - SETTLER_POPULATION_COST))
    end,
})

UnitType.define({
    name = "worker",
    icon = 1,
    attack = 0,
    defense = 0,
    movement = 1,
    cost = 15,
    class = "land",
    traits = {"capturable"},
    actions = {"build_road", "build_mine", "build_irrigation"},
    art_ini = "Art/Units/Worker/Worker.INI",
})
