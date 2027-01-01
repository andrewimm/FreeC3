-- Borders: whose land each tile is.
--
-- A city claims the tiles around it, one ring more each time its culture
-- (culture.lua) passes a threshold. Where cities of different players claim the
-- same tile, the nearer one has it, whatever their culture: culture only decides
-- between cities that are as near. The engine asks whose each tile is in
-- on_claim_territory whenever a city is founded, changes hands or has gathered
-- the culture for another ring.

-- The culture at which a city's border grows by a ring, for each ring it can
-- gain. A mod that wants wider or slower borders changes the list.
BORDER_THRESHOLDS = { 10, 100, 1000, 10000, 20000 }

-- How many rings around it a city with this much culture claims: one more than
-- the thresholds it has reached. A city without culture has the one ring of
-- tiles that touch it.
function border_reach(culture)
    local reach = 1
    for _, threshold in ipairs(BORDER_THRESHOLDS) do
        if culture >= threshold then
            reach = reach + 1
        end
    end
    return reach
end

-- The ring around a city that a tile lies in, from the tile's offset from the
-- city. A step over an edge of a tile counts 1 and a step over a corner 1.5,
-- and halves are dropped: so the first ring is the eight tiles that touch the
-- city, and the first two are the 21 tiles that its citizens work.
function border_ring(dx, dy)
    local far, near = math.abs(dx), math.abs(dy)
    if far < near then
        far, near = near, far
    end
    return far + near // 2
end

-- The furthest ring in which a city claims a tile of a terrain, for the terrains
-- that a border does not cross freely: it reaches two rings into the ocean and
-- no further, however much culture the city has.
BORDER_TERRAIN_REACH = { ocean = 2 }

-- Whether a city's claim to a tile in the ring `ring` of it is better than the
-- claim of `other` in `other_ring`: the nearer city has the tile, of two that
-- are as near the one with more culture, and of two with as much the older.
-- Cities founded in the same turn keep the order the engine lists them in.
local function better_claim(city, ring, other, other_ring)
    if ring ~= other_ring then
        return ring < other_ring
    end
    if city.culture ~= other.culture then
        return city.culture > other.culture
    end
    return city.founded < other.founded
end

-- The owners of the tiles that cities claim, under each tile's place in the map
local function claimed_tiles()
    local holder, holder_ring = {}, {}
    for _, city_id in ipairs(City.all()) do
        local city = {
            owner = City.get(city_id, "owner"),
            culture = City.get(city_id, "culture"),
            founded = City.get(city_id, "founded"),
        }
        local reach = border_reach(city.culture)
        local x, y = City.get(city_id, "x"), City.get(city_id, "y")
        for _, tile in ipairs(Tile.around(x, y, reach)) do
            local ring = border_ring(tile.dx, tile.dy)
            local other = holder[tile.index]
            local claims = ring <= reach
            if claims and ring > 2 then
                -- Only tiles past the second ring are worth asking the terrain of
                local limit = BORDER_TERRAIN_REACH[Tile.get(tile.x, tile.y, "terrain")]
                claims = limit == nil or ring <= limit
            end
            if claims and (other == nil or better_claim(city, ring, other, holder_ring[tile.index])) then
                holder[tile.index], holder_ring[tile.index] = city, ring
            end
        end
    end
    local owners = {}
    for index, city in pairs(holder) do
        owners[index] = city.owner
    end
    return owners
end

-- The two pairs of tiles across a tile's edges from one another: the one to the
-- north-west and the one to the south-east, then north-east and south-west
local ACROSS = { { { -1, 0 }, { 1, 0 } }, { { 0, -1 }, { 0, 1 } } }

-- The player who has the tiles on both sides of an unclaimed tile, if one has
local function player_around(owners, index)
    for _, pair in ipairs(ACROSS) do
        local one = Tile.step(index, pair[1][1], pair[1][2])
        local other = Tile.step(index, pair[2][1], pair[2][2])
        local owner = one and owners[one]
        if owner ~= nil and other and owners[other] == owner then
            return owner
        end
    end
    return nil
end

-- The tiles that no city claims but that lie between two tiles of one player,
-- which are that player's too. Only tiles that cities claim count as the two.
local function enclosed_tiles(owners)
    local enclosed, looked_at = {}, {}
    for index in pairs(owners) do
        for _, pair in ipairs(ACROSS) do
            for _, step in ipairs(pair) do
                local beside = Tile.step(index, step[1], step[2])
                if beside and owners[beside] == nil and not looked_at[beside] then
                    looked_at[beside] = true
                    enclosed[beside] = player_around(owners, beside)
                end
            end
        end
    end
    return enclosed
end

-- on_claim_territory: whose land each tile is.
-- Context: owners, a table to fill with the owner of each tile that has one,
-- under the tile's place in the map (y * width + x, as Tile.around gives it).
register_hook("on_claim_territory", function(ctx)
    local owners = claimed_tiles()
    for index, owner in pairs(enclosed_tiles(owners)) do
        ctx.owners[index] = owner
    end
    for index, owner in pairs(owners) do
        ctx.owners[index] = owner
    end
    return ctx
end, 50)

-- on_calculate_border_growth: the culture at which a city's border next grows,
-- for whoever wants to tell the player how far off that is.
-- Context: city_id, player_id, culture, goal (nil as long as no rule names one:
--          the border grows no more)
register_hook("on_calculate_border_growth", function(ctx)
    for _, threshold in ipairs(BORDER_THRESHOLDS) do
        if ctx.culture < threshold and (ctx.goal == nil or threshold < ctx.goal) then
            ctx.goal = threshold
        end
    end
    return ctx
end, 100)

-- A city that has gathered the culture for another ring has a wider border
register_hook("on_city_process_culture", function(ctx)
    ctx.border_expanded = border_reach(ctx.culture) > border_reach(ctx.culture_before)
    return ctx
end, 100)
