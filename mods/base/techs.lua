-- Base technology definitions (no prerequisites — era 1 techs)

Tech.define({ id = "bronze_working", name = "Bronze Working", cost = 40, requires = {} })
Tech.define({ id = "masonry", name = "Masonry", cost = 40, requires = {} })
Tech.define({ id = "alphabet", name = "Alphabet", cost = 40, requires = {} })
Tech.define({ id = "pottery", name = "Pottery", cost = 40, requires = {} })
Tech.define({ id = "the_wheel", name = "The Wheel", cost = 40, requires = {} })
Tech.define({ id = "warrior_code", name = "Warrior Code", cost = 40, requires = {} })
Tech.define({ id = "ceremonial_burial", name = "Ceremonial Burial", cost = 40, requires = {} })

-- And the two that lead from the alphabet to the library
Tech.define({ id = "writing", name = "Writing", cost = 40, requires = {"alphabet"} })
Tech.define({ id = "literature", name = "Literature", cost = 40, requires = {"writing"} })
