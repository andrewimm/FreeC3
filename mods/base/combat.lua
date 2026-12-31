-- combat.lua — Combat resolution for the base mod.
-- Implements Civ3-style combat rounds and defense bonuses.

-- Strengths are whole numbers, and only their ratio decides a fight. A defense
-- bonus of num/den is therefore applied by multiplying the defender by num and
-- the attacker by den, which keeps every bonus exact without fractions.
local function scale_defender(ctx, num, den)
    ctx.defender_strength = ctx.defender_strength * num
    ctx.attacker_strength = ctx.attacker_strength * den
end

-- Terrain defense bonus (priority 40, before resolution)
register_hook("on_pre_combat", function(ctx)
    local vegetation = ctx.defender_vegetation or "none"

    -- In quarters: hills give 50%, forest and jungle 25%, a river the attacker
    -- has to cross 25%, and they add up
    local quarters = 0
    if ctx.attacker_x and ctx.defender_x
        and river_between(ctx.attacker_x, ctx.attacker_y, ctx.defender_x, ctx.defender_y) then
        quarters = quarters + 1
    end
    if ctx.defender_terrain == "hill" then
        quarters = quarters + 2
    end
    if vegetation == "forest" or vegetation == "jungle" then
        quarters = quarters + 1
    end

    if quarters > 0 then
        scale_defender(ctx, 4 + quarters, 4)
    end

    return ctx
end, 40)

-- City defense bonus of 50% (priority 42, after terrain but before fortification)
register_hook("on_pre_combat", function(ctx)
    if ctx.defender_in_city then
        scale_defender(ctx, 3, 2)
    end
    return ctx
end, 42)

-- Fortification defense bonus of 25% (priority 45, before resolution)
register_hook("on_pre_combat", function(ctx)
    if ctx.defender_fortified then
        scale_defender(ctx, 5, 4)
    end
    return ctx
end, 45)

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
