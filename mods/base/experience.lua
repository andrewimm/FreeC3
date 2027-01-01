-- experience.lua — What fighting has taught a unit: the levels of experience,
-- and what a unit has from the one it is at.

-- The levels, from the lowest to the highest. A unit of a level has so many
-- `hit_points`, besides those that are its type's own. `retreat_chance` is how
-- likely, of a hundred, a fast unit of the level is to get away from a fight it
-- is losing (combat.lua). A city builds its units at the level that is
-- `initial`.
Experience.define({ id = "conscript", name = "Conscript", hit_points = 2, retreat_chance = 34 })
Experience.define({ id = "regular", name = "Regular", hit_points = 3, retreat_chance = 50, initial = true })
Experience.define({ id = "veteran", name = "Veteran", hit_points = 4, retreat_chance = 58 })
Experience.define({ id = "elite", name = "Elite", hit_points = 5, retreat_chance = 66 })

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
