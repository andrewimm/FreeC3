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
    name = "settler",
    attack = 0,
    defense = 0,
    movement = 1,
    max_hp = 1,
    cost = 30,
    category = "civilian",
    traits = {"found_city"},
})
