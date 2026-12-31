-- What the rules need to know about where a tile lies

-- Whether a tile is beside the sea: one of the eight tiles around it is coast
-- or ocean. Ships are built and harbors make sense only in cities on such a tile.
function is_coastal(x, y)
    for _, neighbor in ipairs(Tile.neighbors(x, y)) do
        local terrain = Tile.get(neighbor.x, neighbor.y, "terrain")
        if terrain == "coast" or terrain == "ocean" then
            return true
        end
    end
    return false
end
