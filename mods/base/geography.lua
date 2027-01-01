-- What the rules need to know about where a tile lies

-- Whether a river runs between two tiles: along the edge they share. Tiles that
-- touch only at a corner have no edge between them, and so no river.
function river_between(ax, ay, bx, by)
    for _, river in ipairs(Tile.rivers(ax, ay)) do
        if river.x == bx and river.y == by then
            return true
        end
    end
    return false
end

-- Whether a terrain is water, where ships sail and nothing walks. Water has
-- three depths: coast touches land, the ocean lies far from it, and sea is
-- between them.
function is_water(terrain)
    return terrain == "coast" or terrain == "sea" or terrain == "ocean"
end

-- Whether a tile is beside the water: one of the eight tiles around it is.
-- Ships are built and harbors make sense only in cities on such a tile.
function is_coastal(x, y)
    for _, neighbor in ipairs(Tile.neighbors(x, y)) do
        if is_water(Tile.get(neighbor.x, neighbor.y, "terrain")) then
            return true
        end
    end
    return false
end
