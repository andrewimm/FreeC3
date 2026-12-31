-- Zone of control rules for the base mod.
-- A unit that moves from one tile beside an enemy to another is stopped there.

-- Which units exert a zone of control: those that can attack
register_hook("on_projects_zoc", function(ctx)
    ctx.projects_zoc = (ctx.unit_attack or 0) > 0
    return ctx
end)

-- Which units are stopped by one: all of them, until ships and aircraft have rules of their own
register_hook("on_affected_by_zoc", function(ctx)
    ctx.affected_by_zoc = true
    return ctx
end)
