-- combat.lua — Combat for the base mod: who may attack what, who answers an
-- attack on a tile, what each side fights with, and the rounds of the fight.

-- A unit attacks where it lives: one of the land a tile of land, a ship a tile
-- of water. A unit without strength in attack attacks nothing.
register_hook("on_can_attack", function(ctx)
    local at_sea = is_water(ctx.target_terrain)
    if ctx.attacker_strength <= 0 then
        ctx.blocked = true
        ctx.reason = "this unit cannot attack"
    elseif ctx.attacker_class == "land" and at_sea then
        ctx.blocked = true
        ctx.reason = "units of the land cannot attack a unit at sea"
    elseif ctx.attacker_class == "sea" and not at_sea then
        ctx.blocked = true
        ctx.reason = "ships cannot attack a unit on land"
    end
    return ctx
end)

-- Whether candidate `a` would stand an attack better than `b`: by its strength
-- against what the attacker brings, and by the hit points it has left
local function stands_better(a, b)
    return a.defender_strength * a.hp * b.attacker_strength
        > b.defender_strength * b.hp * a.attacker_strength
end

-- An attack on a tile is answered by the unit there that stands it best; among
-- equals, by the first
register_hook("on_choose_defender", function(ctx)
    local best = nil
    for _, candidate in ipairs(ctx.candidates) do
        if not best or stands_better(candidate, best) then
            best = candidate
        end
    end
    if best then
        ctx.defender_id = best.unit_id
    end
    return ctx
end)

-- What a defender gains, in percent of its strength. The gains add up: a
-- fortified unit on a hill behind a river defends with 100 + 50 + 25 + 25
-- percent of its strength.

-- From the land it stands on. Every tile gives a little; where trees stand on
-- higher ground, the better of the two counts.
FLAT_DEFENSE = 10
TERRAIN_DEFENSE = { hill = 50, mountain = 100 }
VEGETATION_DEFENSE = { forest = 25, jungle = 25 }
-- From a river the attacker has to cross
RIVER_DEFENSE = 25
-- From being fortified
FORTIFIED_DEFENSE = 25
-- From the size of the city it stands in
CITY_DEFENSE = { town = 0, city = 50, metropolis = 100 }
-- From the walls of a town. A city that has outgrown them has its size instead.
WALLS_DEFENSE = 50

-- The gains are gathered in `ctx.attack_bonus` and `ctx.defense_bonus` by
-- handlers of on_calculate_combat_strength, and then made part of the strengths
-- by the handler with this priority. A mod adds its own before it.
COMBAT_BONUSES_APPLIED = 900

function add_attack_bonus(ctx, percent)
    ctx.attack_bonus = (ctx.attack_bonus or 0) + percent
end

function add_defense_bonus(ctx, percent)
    ctx.defense_bonus = (ctx.defense_bonus or 0) + percent
end

-- The land
register_hook("on_calculate_combat_strength", function(ctx)
    local terrain = TERRAIN_DEFENSE[ctx.defender_terrain] or FLAT_DEFENSE
    local vegetation = VEGETATION_DEFENSE[ctx.defender_vegetation or "none"] or 0
    add_defense_bonus(ctx, math.max(terrain, vegetation))
    if ctx.attacker_x and ctx.defender_x
        and river_between(ctx.attacker_x, ctx.attacker_y, ctx.defender_x, ctx.defender_y) then
        add_defense_bonus(ctx, RIVER_DEFENSE)
    end
    return ctx
end)

-- Fortification
register_hook("on_calculate_combat_strength", function(ctx)
    if ctx.defender_fortified then
        add_defense_bonus(ctx, FORTIFIED_DEFENSE)
    end
    return ctx
end)

-- The city
register_hook("on_calculate_combat_strength", function(ctx)
    if ctx.defender_in_city then
        local size = city_size(ctx.defender_city_population or 1)
        local city = ctx.defender_city_id
        if size == "town" and city and City.has_building(city, "walls") then
            add_defense_bonus(ctx, WALLS_DEFENSE)
        else
            add_defense_bonus(ctx, CITY_DEFENSE[size])
        end
    end
    return ctx
end)

-- Strengths are whole numbers, and only their ratio decides a fight, so the
-- percentages are applied by multiplying and nothing is ever divided
register_hook("on_calculate_combat_strength", function(ctx)
    ctx.attacker_strength = ctx.attacker_strength * (100 + (ctx.attack_bonus or 0))
    ctx.defender_strength = ctx.defender_strength * (100 + (ctx.defense_bonus or 0))
    return ctx
end, COMBAT_BONUSES_APPLIED)

-- Combat resolution (priority 50)
-- Civ3-style: each round, attacker has (atk / (atk + def)) chance to deal 1 HP.
-- Otherwise defender deals 1 HP to attacker. Continues until one reaches 0 HP.
register_hook("on_resolve_combat", function(ctx)
    local atk_str = ctx.attacker_strength
    local def_str = ctx.defender_strength
    local atk_hp = ctx.attacker_hp
    local def_hp = ctx.defender_hp
    local rounds = {}
    -- Attacker wins a round if roll <= threshold (out of 1000)
    local total = atk_str + def_str
    local threshold = total > 0 and (atk_str * 1000 // total) or 0

    while atk_hp > 0 and def_hp > 0 do
        local roll = Engine.random(1, 1000)

        if roll <= threshold then
            def_hp = def_hp - 1
        else
            atk_hp = atk_hp - 1
        end

        rounds[#rounds + 1] = { attacker_hp = atk_hp, defender_hp = def_hp }
    end

    ctx.attacker_hp = atk_hp
    ctx.defender_hp = def_hp
    ctx.rounds = rounds
    return ctx
end, 50)

-- A conquered city loses one citizen, though never its last, and whatever it
-- had stored
register_hook("on_city_captured", function(ctx)
    local population = City.get(ctx.city_id, "population")
    City.set(ctx.city_id, "population", math.max(1, population - 1))
    City.set(ctx.city_id, "food_stockpile", 0)
    City.set(ctx.city_id, "shield_stockpile", 0)
    return ctx
end)
