-- experience.lua — What fighting teaches a unit: the levels of experience, what
-- a unit has from the one it is at, and how it comes to the next.

-- The levels, from the lowest to the highest. A unit of a level has so many
-- `hit_points`, besides those that are its type's own. `retreat_chance` is how
-- likely, of a hundred, a fast unit of the level is to get away from a fight it
-- is losing (combat.lua). `promotion_odds` says that one won fight in so many
-- raises a unit of the level to the one above. A city builds its units at the
-- level that is `initial`.
Experience.define({
    id = "conscript",
    name = "Conscript",
    hit_points = 2,
    retreat_chance = 34,
    promotion_odds = 2,
})
Experience.define({
    id = "regular",
    name = "Regular",
    hit_points = 3,
    retreat_chance = 50,
    promotion_odds = 4,
    initial = true,
})
Experience.define({
    id = "veteran",
    name = "Veteran",
    hit_points = 4,
    retreat_chance = 58,
    promotion_odds = 8,
})
Experience.define({
    id = "elite",
    name = "Elite",
    hit_points = 5,
    retreat_chance = 66,
})

-- What a unit's level was defined with, nil for a unit that is gone
function experience_of(unit_id)
    return Experience.get(Unit.get(unit_id, "experience"))
end

-- The id of the level above a level, nil above the highest
function next_experience(level)
    local levels = Experience.all()
    for place, id in ipairs(levels) do
        if id == level then
            return levels[place + 1]
        end
    end
    return nil
end

-- Puts a unit at a level. Its wounds stay as they are: the hit points it has
-- rise and fall with those it can have, though it is never left without any.
-- False for a unit or a level that does not exist.
function set_unit_experience(unit_id, level)
    local hp, max_hp = Unit.get(unit_id, "hp"), Unit.get(unit_id, "max_hp")
    if not Unit.set(unit_id, "experience", level) then
        return false
    end
    local gained = Unit.get(unit_id, "max_hp") - max_hp
    Unit.set(unit_id, "hp", math.max(1, hp + gained))
    return true
end

-- Raises a unit to the level above its own, which gives it a hit point more
-- than it had. False for a unit at the highest level.
function promote_unit(unit_id)
    local above = next_experience(Unit.get(unit_id, "experience"))
    return above ~= nil and set_unit_experience(unit_id, above)
end

-- The turn in which a unit won a fight and was not promoted for it
Engine.register_attribute("unit", "unrewarded_win", "int", -1)

-- What a unit learns from a fight it comes out of alive. One that has won it,
-- by destroying the other, has the chance of its level to be promoted: one in
-- `ctx.promotion_odds`. A mod that makes a promotion likelier or less likely
-- changes that number in a handler of its own, before the one with this
-- priority decides.
PROMOTION_DECIDED = 900

register_hook("on_combat_experience", function(ctx)
    local level = experience_of(ctx.unit_id)
    if ctx.won and level then
        ctx.promotion_odds = level.promotion_odds
    end
    return ctx
end)

-- A unit that won a fight without being promoted for it is promoted by the next
-- fight it comes through in the same turn, however that one goes.
register_hook("on_combat_experience", function(ctx)
    local unit = ctx.unit_id
    if not next_experience(Unit.get(unit, "experience")) then
        return ctx
    end
    local odds = ctx.promotion_odds
    local owed = Unit.get(unit, "unrewarded_win") == ctx.turn
    if owed or (odds and (odds <= 1 or Engine.random(1, math.floor(odds)) == 1)) then
        promote_unit(unit)
        Unit.set(unit, "unrewarded_win", -1)
    elseif ctx.won then
        Unit.set(unit, "unrewarded_win", ctx.turn)
    end
    return ctx
end, PROMOTION_DECIDED)

-- The building that trains the units of a class. A city that has it builds them
-- with the experience of training, and the wounded among them are whole again
-- after a turn of rest there (turn.lua).
TRAINING_BUILDING = { land = "barracks" }
TRAINED_EXPERIENCE = "veteran"

function trains_units(city_id, class)
    local building = TRAINING_BUILDING[class]
    return building ~= nil and City.has_building(city_id, building)
end

-- Training is for fighting: a unit that neither attacks nor defends has
-- nothing to learn from it
register_hook("on_unit_produced", function(ctx)
    local unit_type = ctx.unit_type
    local fights = UnitType.get(unit_type, "attack") > 0 or UnitType.get(unit_type, "defense") > 0
    if fights and trains_units(ctx.city_id, UnitType.get(unit_type, "class")) then
        set_unit_experience(ctx.unit_id, TRAINED_EXPERIENCE)
    end
    return ctx
end)
