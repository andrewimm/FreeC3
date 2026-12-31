-- Levels of difficulty. A game is played at one of them. A level holds two sets
-- of the constants that the rules play by: `human` for the players that people
-- play, and `ai` for those the computer plays. A rule asks for the set of the
-- player it is about with difficulty_constants(player).

-- What a player plays by where its level says nothing else: nobody is given
-- anything, and nothing is taken from anybody
DIFFICULTY_STANDARD = {
    -- What it costs a city to grow and to build, in tenths of the cost as it is
    -- defined
    cost_factor = 10,
    -- Units kept for nothing beyond those the government allows: for the
    -- player, and for each of its cities
    free_units = 0,
    free_units_per_city = 0,
    -- Units beyond those every player begins with
    start_units = {defensive = 0, offensive = 0, settler = 0, worker = 0},
    -- Kept for the rules that are to come. No rule reads these yet:
    -- how many citizens of a city are born content
    content_citizens = 2,
    -- percent added to an attack on barbarians
    barbarian_attack_bonus = 200,
    -- percent of the cities a map allows before corruption grows
    optimal_cities_percent = 90,
    -- the most turns a change of government takes; nil is no limit
    max_anarchy_turns = nil,
}

-- A set of constants: the standard ones, but for those given
local function constants(given)
    given = given or {}
    local set = {}
    for key, value in pairs(DIFFICULTY_STANDARD) do
        set[key] = value
    end
    for key, value in pairs(given) do
        set[key] = value
    end
    set.start_units = {}
    for role, count in pairs(DIFFICULTY_STANDARD.start_units) do
        set.start_units[role] = (given.start_units and given.start_units[role]) or count
    end
    return set
end

--- Defines a level of difficulty, or defines one again under the same id.
--- `human` and `ai` say where the players of each kind leave the standard
--- constants: what they do not mention stays standard, so a level names only
--- what it changes. The computer trades with itself at `ai_trade_rate` percent,
--- which no rule reads yet. For any mod: use this, and not Difficulty.define,
--- for a level that the rules here are to play by.
function define_difficulty_level(level)
    level.human = constants(level.human)
    level.ai = constants(level.ai)
    Difficulty.define(level)
end

-- From the easiest to the hardest. The first two make things easier for the
-- people who play; from the fourth on the computer is helped along.
define_difficulty_level({
    id = "chieftain",
    name = "Chieftain",
    human = {content_citizens = 4, barbarian_attack_bonus = 800, optimal_cities_percent = 100},
    ai = {cost_factor = 20},
    ai_trade_rate = 110,
})

define_difficulty_level({
    id = "warlord",
    name = "Warlord",
    human = {content_citizens = 3, barbarian_attack_bonus = 400, optimal_cities_percent = 95},
    ai = {cost_factor = 12},
    ai_trade_rate = 120,
})

define_difficulty_level({
    id = "regent",
    name = "Regent",
    human = {content_citizens = 2, barbarian_attack_bonus = 200, optimal_cities_percent = 90},
    ai = {cost_factor = 10},
    ai_trade_rate = 130,
})

define_difficulty_level({
    id = "monarch",
    name = "Monarch",
    human = {content_citizens = 2, barbarian_attack_bonus = 100, optimal_cities_percent = 85},
    ai = {
        cost_factor = 9,
        free_units = 4,
        free_units_per_city = 1,
        start_units = {defensive = 2, offensive = 1},
        max_anarchy_turns = 4,
    },
    ai_trade_rate = 140,
})

define_difficulty_level({
    id = "emperor",
    name = "Emperor",
    human = {content_citizens = 1, barbarian_attack_bonus = 50, optimal_cities_percent = 80},
    ai = {
        cost_factor = 8,
        free_units = 8,
        free_units_per_city = 2,
        start_units = {defensive = 4, offensive = 2, worker = 1},
        max_anarchy_turns = 3,
    },
    ai_trade_rate = 150,
})

define_difficulty_level({
    id = "demigod",
    name = "Demigod",
    human = {content_citizens = 1, barbarian_attack_bonus = 25, optimal_cities_percent = 70},
    ai = {
        cost_factor = 7,
        free_units = 12,
        free_units_per_city = 3,
        start_units = {defensive = 6, offensive = 3, settler = 1, worker = 2},
        max_anarchy_turns = 2,
    },
    ai_trade_rate = 160,
})

define_difficulty_level({
    id = "deity",
    name = "Deity",
    human = {content_citizens = 1, barbarian_attack_bonus = 0, optimal_cities_percent = 60},
    ai = {
        cost_factor = 6,
        free_units = 16,
        free_units_per_city = 4,
        start_units = {defensive = 8, offensive = 4, settler = 1, worker = 2},
        max_anarchy_turns = 2,
    },
    ai_trade_rate = 170,
})

define_difficulty_level({
    id = "sid",
    name = "Sid",
    human = {content_citizens = 1, barbarian_attack_bonus = 0, optimal_cities_percent = 50},
    ai = {
        cost_factor = 4,
        free_units = 24,
        free_units_per_city = 8,
        start_units = {defensive = 12, offensive = 6, settler = 2, worker = 4},
        max_anarchy_turns = 1,
    },
    ai_trade_rate = 200,
})

-- The level of a game that names none
DEFAULT_DIFFICULTY = "regent"

--- The constants a player plays by: those its level has for it, or the standard
--- ones in a game without a level.
function difficulty_constants(player)
    return (player and Difficulty.forPlayer(player)) or DIFFICULTY_STANDARD
end

--- A cost in food or shields as a player pays it. What costs something never
--- comes to cost nothing.
function difficulty_cost(player, cost)
    if cost <= 0 then
        return cost
    end
    return math.max(1, cost * difficulty_constants(player).cost_factor // 10)
end

local function choose_default_level(ctx)
    if not Difficulty.current() then
        Difficulty.set(DEFAULT_DIFFICULTY)
    end
    return ctx
end

-- Before anything asks for a player's constants
register_hook("on_game_start", choose_default_level, 10)
register_hook("on_game_load", choose_default_level, 10)

-- The unit type of each kind of extra unit. The best that a people can build
-- when the game begins is meant, to defend and to attack with: nobody begins
-- with a technology, so that is the warrior for both.
START_UNIT_TYPES = {
    defensive = "warrior",
    offensive = "warrior",
    settler = "settler",
    worker = "worker",
}
local START_UNIT_ROLES = {"defensive", "offensive", "settler", "worker"}

-- on_game_start: the extra units of a level stand where the player's own do. A
-- player that begins with no units has no place for them, and gets none.
register_hook("on_game_start", function(ctx)
    for _, player in ipairs(Player.all()) do
        local own = Unit.ofPlayer(player)
        if #own > 0 then
            local x, y = Unit.get(own[1], "x"), Unit.get(own[1], "y")
            local extra = difficulty_constants(player).start_units
            for _, role in ipairs(START_UNIT_ROLES) do
                for _ = 1, extra[role] do
                    Unit.create(START_UNIT_TYPES[role], player, x, y)
                end
            end
        end
    end
    return ctx
end, 60)
