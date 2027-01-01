-- combat.lua — Combat for the base mod: who may attack what, who answers an
-- attack on a tile, what each side fights with, and the rounds of the fight.

-- How often a unit has attacked in its owner's turn
Engine.register_attribute("unit", "attacks", "int", 0)

-- Whether the type of a unit has a trait
function unit_has_trait(unit_id, trait)
    for _, name in ipairs(UnitType.get_traits(unit_id) or {}) do
        if name == trait then
            return true
        end
    end
    return false
end

-- A unit attacks where it lives: one of the land a tile of land, a ship a tile
-- of water. A unit without strength in attack attacks nothing, and the others
-- once a turn, but for those with the trait "blitz", which attack for as long
-- as they can move. Walking in on units that are only there to be captured is
-- no attack, and a unit that has attacked may still do it.
register_hook("on_can_attack", function(ctx)
    local at_sea = is_water(ctx.target_terrain)
    if ctx.attacker_strength <= 0 then
        ctx.blocked = true
        ctx.reason = "this unit cannot attack"
    elseif ctx.target_defended ~= false
        and (Unit.get(ctx.attacker_id, "attacks") or 0) > 0
        and not unit_has_trait(ctx.attacker_id, "blitz") then
        ctx.blocked = true
        ctx.reason = "this unit has attacked this turn"
    elseif ctx.attacker_class == "land" and at_sea then
        ctx.blocked = true
        ctx.reason = "units of the land cannot attack a unit at sea"
    elseif ctx.attacker_class == "sea" and not at_sea then
        ctx.blocked = true
        ctx.reason = "ships cannot attack a unit on land"
    end
    return ctx
end)

-- A unit whose type has the trait "capturable" does not fight. It answers no
-- attack, and is captured by the unit that reaches it. Every other unit answers,
-- with whatever strength it has: one without any is destroyed.
register_hook("on_can_defend", function(ctx)
    ctx.can_defend = not unit_has_trait(ctx.unit_id, "capturable")
    return ctx
end)

-- What becomes of a captured unit: it serves its captor. A settler does not
-- found cities for another people, though: the citizens it carries are put to
-- work, a worker for each.
register_hook("on_capture_unit", function(ctx)
    if ctx.unit_type == "settler" then
        ctx.kept = false
        for _ = 1, SETTLER_POPULATION_COST do
            Unit.create("worker", ctx.new_owner, ctx.x, ctx.y)
        end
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

-- An attack takes one movement point, or what the unit has left of one
register_hook("on_pre_combat", function(ctx)
    if ctx.movement_cost then
        ctx.movement_cost = math.min(ctx.movement_cost, MOVEMENT_POINT)
    end
    return ctx
end)

-- A fast unit, one whose type moves two tiles a turn or more, may break off a
-- fight with a slower one that it is losing. It has one chance in a fight, when
-- it is down to its last hit point, and how good a chance is a matter of its
-- experience (experience.lua).
local function retreat_chance(experience)
    local level = Experience.get(experience)
    return level and level.retreat_chance or 0
end

local function is_fast(type_name)
    return type_name ~= nil and (UnitType.get(type_name, "movement") or 1) >= 2
end

-- The rounds of a fight. In each, one of the two loses a hit point: the defender
-- with the chance attack / (attack + defense), the attacker otherwise. It goes
-- on until one has none left, or one breaks it off.
register_hook("on_resolve_combat", function(ctx)
    local atk_str = ctx.attacker_strength
    local def_str = ctx.defender_strength
    local hp = { attacker = ctx.attacker_hp, defender = ctx.defender_hp }
    local rounds = {}
    -- Attacker wins a round if roll <= threshold (out of 1000)
    local total = atk_str + def_str
    local threshold = total > 0 and (atk_str * 1000 // total) or 0

    local attacker_fast, defender_fast = is_fast(ctx.attacker_type), is_fast(ctx.defender_type)
    -- Who may still try to get away. A unit that comes to the fight on its last
    -- hit point has nothing to break it off with, and neither has one without
    -- strength, which cannot hold the other off while it goes.
    local may_retreat = {
        attacker = atk_str > 0 and attacker_fast and not defender_fast and hp.attacker > 1,
        defender = def_str > 0 and defender_fast and not attacker_fast and hp.defender > 1,
    }

    while hp.attacker > 0 and hp.defender > 0 do
        local hurt = Engine.random(1, 1000) <= threshold and "defender" or "attacker"
        hp[hurt] = hp[hurt] - 1
        rounds[#rounds + 1] = { attacker_hp = hp.attacker, defender_hp = hp.defender }

        if hp[hurt] == 1 and may_retreat[hurt] then
            may_retreat[hurt] = false
            if Engine.random(1, 100) <= retreat_chance(ctx[hurt .. "_experience"]) then
                ctx.retreated = hurt
                break
            end
        end
    end

    ctx.attacker_hp = hp.attacker
    ctx.defender_hp = hp.defender
    ctx.rounds = rounds
    return ctx
end, 50)

-- The attack is counted against the attacker's turn
register_hook("on_post_combat", function(ctx)
    if ctx.attacker_id then
        local attacks = Unit.get(ctx.attacker_id, "attacks") or 0
        Unit.set(ctx.attacker_id, "attacks", attacks + 1)
    end
    return ctx
end)

-- A conquered city loses one citizen, though never its last, and whatever it
-- had stored
register_hook("on_city_captured", function(ctx)
    local population = City.get(ctx.city_id, "population")
    City.set(ctx.city_id, "population", math.max(1, population - 1))
    City.set(ctx.city_id, "food_stockpile", 0)
    City.set(ctx.city_id, "shield_stockpile", 0)
    return ctx
end)
