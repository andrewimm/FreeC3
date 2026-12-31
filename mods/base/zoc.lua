-- Zone of control rules for the base mod.
-- A unit that moves from one tile beside an enemy to another is stopped there.

-- Which units exert a zone of control: everything but civilians
register_hook("on_projects_zoc", function(ctx)
    ctx.projects_zoc = ctx.unit_category ~= "civilian"
    return ctx
end)

-- Which units are stopped by one: all of them, until there are naval and air units
register_hook("on_affected_by_zoc", function(ctx)
    ctx.affected_by_zoc = true
    return ctx
end)
