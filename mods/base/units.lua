-- units.lua — Base game unit type definitions

UnitType.define({
    name = "warrior",
    attack = 1,
    defense = 1,
    movement = 1,
    max_hp = 3,
    cost = 10,
    category = "melee",
})

UnitType.define({
    name = "swordsman",
    attack = 3,
    defense = 2,
    movement = 1,
    max_hp = 3,
    cost = 30,
    category = "melee",
})

UnitType.define({
    name = "scout",
    attack = 1,
    defense = 1,
    movement = 2,
    max_hp = 2,
    cost = 15,
    category = "melee",
    traits = {"ignore_terrain_cost"},
})

UnitType.define({
    name = "galley",
    attack = 1,
    defense = 1,
    movement = 3,
    max_hp = 2,
    cost = 30,
    category = "naval",
})

UnitType.define({
    name = "settler",
    attack = 0,
    defense = 0,
    movement = 1,
    max_hp = 1,
    cost = 30,
    category = "civilian",
    actions = {"found_city"},
})

UnitType.define({
    name = "worker",
    attack = 0,
    defense = 0,
    movement = 1,
    max_hp = 1,
    cost = 15,
    category = "civilian",
    actions = {"build_road", "build_mine", "build_irrigation"},
})
