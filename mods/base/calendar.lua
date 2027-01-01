-- The calendar: which year each turn is.
--
-- The game begins in the year CALENDAR.start_year and goes through the spans
-- in turn: each lasts so many turns, and each of its turns takes so many years.
-- Early turns leap over decades and late ones go year by year. Past the last
-- span a turn takes CALENDAR.years_after.

CALENDAR = {
    start_year = -4000,
    spans = {
        { turns = 25, years = 50 },
        { turns = 25, years = 40 },
        { turns = 40, years = 25 },
        { turns = 50, years = 20 },
        { turns = 100, years = 10 },
        { turns = 100, years = 5 },
        { turns = 100, years = 2 },
    },
    years_after = 1,
}

-- The year that a turn is. The first turn is the start year; years before the
-- year 0 are negative.
function year_of_turn(turn)
    local year, left = CALENDAR.start_year, math.max(turn - 1, 0)
    for _, span in ipairs(CALENDAR.spans) do
        local turns = math.min(left, span.turns)
        year = year + turns * span.years
        left = left - turns
    end
    return year + left * CALENDAR.years_after
end

-- How a year is written: "4000 BC", "1950 AD"
function year_name(year)
    if year < 0 then
        return tostring(-year) .. " BC"
    end
    return tostring(year) .. " AD"
end

-- on_calculate_date: the year that a turn is, and how it is written.
-- Context: turn, year (the number of the turn, until a rule says), date (the
-- text that players are shown; the year as a number if no rule gives one).
-- Asked when a turn begins. The engine keeps both: Engine.year().
register_hook("on_calculate_date", function(ctx)
    ctx.year = year_of_turn(ctx.turn)
    ctx.date = year_name(ctx.year)
    return ctx
end, 50)
