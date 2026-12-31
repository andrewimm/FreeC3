-- City names for the base mod.
-- Each civilization has its own list, capital first. A new city takes the first
-- name on its founder's list that no city in the game has.

CITY_NAMES = {
    rome = {
        "Rome", "Ostia", "Capua", "Neapolis", "Tarentum", "Brundisium",
        "Ravenna", "Mediolanum", "Pompeii", "Syracuse", "Arretium", "Pisae",
        "Genua", "Verona", "Aquileia", "Ariminum",
    },
    greece = {
        "Athens", "Sparta", "Corinth", "Argos", "Delphi", "Olympia",
        "Miletus", "Ephesus", "Rhodes", "Knossos", "Marathon", "Megara",
        "Chalcis", "Pylos", "Eretria", "Mycenae",
    },
    egypt = {
        "Memphis", "Thebes", "Heliopolis", "Alexandria", "Giza", "Abydos",
        "Elephantine", "Edfu", "Avaris", "Tanis", "Hermopolis", "Asyut",
        "Buto", "Dendera", "Kom Ombo", "Saqqara",
    },
    china = {
        "Beijing", "Nanjing", "Luoyang", "Chengdu", "Hangzhou", "Guangzhou",
        "Kaifeng", "Suzhou", "Tianjin", "Wuhan", "Chongqing", "Changsha",
        "Jinan", "Shenyang", "Shanghai", "Datong",
    },
    india = {
        "Delhi", "Pataliputra", "Varanasi", "Madurai", "Ujjain", "Mathura",
        "Kanchipuram", "Ayodhya", "Agra", "Jaipur", "Hampi", "Mysore",
        "Kolkata", "Mumbai", "Thanjavur", "Nalanda",
    },
    aztecs = {
        "Tenochtitlan", "Texcoco", "Tlacopan", "Tlatelolco", "Cholula",
        "Xochimilco", "Chalco", "Azcapotzalco", "Culhuacan", "Coyoacan",
        "Tlaxcala", "Tula", "Teotihuacan", "Huexotzinco", "Tepoztlan",
        "Cuauhnahuac",
    },
    default = {
        "Alexandria", "Byzantium", "Carthage", "Damascus", "Eridu",
        "Florence", "Gao", "Heliopolis", "Isin", "Jerusalem",
        "Lagos", "Memphis", "Nara", "Olympia", "Persepolis",
        "Qarth", "Rome", "Susa", "Thebes", "Uruk",
        "Venice", "Waset", "Xian", "Yerevan", "Zara",
    },
}

CityNames = {}

--- Returns a name for the next city of a player: the first on the list of the
--- player's civilization that no living city has. A civilization without a list
--- uses "default". Once a list runs out its names are numbered: "Rome 2".
function CityNames.next(player_id)
    local civ = Civilization.ofPlayer(player_id)
    local names = CITY_NAMES[civ] or CITY_NAMES.default

    local taken = {}
    for _, city_id in ipairs(City.all()) do
        taken[City.get(city_id, "name")] = true
    end

    local round = 1
    while true do
        for _, name in ipairs(names) do
            local candidate = round == 1 and name or (name .. " " .. round)
            if not taken[candidate] then
                return candidate
            end
        end
        round = round + 1
    end
end
