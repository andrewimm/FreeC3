use rand::Rng;
use rand_chacha::ChaCha8Rng;

use crate::city::ProductionItem;
use crate::id::{CityId, UnitId};
use crate::pathfinding::chebyshev_heuristic;
use crate::protocol::{
    AvailableCommand, CitySnapshot, Command, PlayerView, ProductionOption, TileSnapshot,
    UnitSnapshot,
};
use crate::tile::{Terrain, Vegetation, Visibility};
use crate::types::TileCoord;

/// The sizes of the map along the axes it wraps around, for measuring distances.
#[derive(Clone, Copy)]
struct Wrap {
    width: Option<u32>,
    height: Option<u32>,
}

impl Wrap {
    fn of(view: &PlayerView) -> Self {
        Wrap {
            width: view.wrap_x.then_some(view.map_width),
            height: view.wrap_y.then_some(view.map_height),
        }
    }
}

/// Answers what a city of the agent's player may produce, as
/// `Engine::production_options` does. An agent asks when it has a city to give
/// work to.
pub type ProductionOptions<'a> = dyn Fn(CityId) -> Vec<ProductionOption> + 'a;

/// Trait for AI agents that can decide on commands.
pub trait Agent {
    fn decide(
        &mut self,
        view: &PlayerView,
        available: &[AvailableCommand],
        production_options: &ProductionOptions,
    ) -> Command;
}

/// A simple AI agent that explores, fights, founds cities, and produces units.
pub struct SimpleAgent {
    rng: ChaCha8Rng,
    /// The turn in which the agent last looked at what its cities build, and
    /// the cities it has looked at in that turn
    reviewed: (u32, Vec<CityId>),
}

impl SimpleAgent {
    pub fn new(rng: ChaCha8Rng) -> Self {
        Self {
            rng,
            reviewed: (0, Vec::new()),
        }
    }

    /// Find the unit snapshot for a given ID.
    fn find_unit(view: &PlayerView, uid: UnitId) -> Option<&UnitSnapshot> {
        view.known_units.iter().find(|u| u.id == uid)
    }

    /// Chebyshev distance between two positions, around the map's edges where it wraps.
    fn distance(a: TileCoord, b: TileCoord, wrap: Wrap) -> i32 {
        chebyshev_heuristic(
            a,
            b,
            wrap.width.unwrap_or(0),
            wrap.width.is_some(),
            wrap.height.unwrap_or(0),
            wrap.height.is_some(),
        )
    }

    /// Pick the destination closest to a target.
    fn move_toward(destinations: &[TileCoord], target: TileCoord, wrap: Wrap) -> Option<TileCoord> {
        destinations
            .iter()
            .min_by_key(|d| Self::distance(**d, target, wrap))
            .copied()
    }

    /// Pick the best move destination away from a threat.
    fn move_away(destinations: &[TileCoord], threat: TileCoord, wrap: Wrap) -> Option<TileCoord> {
        destinations
            .iter()
            .max_by_key(|d| Self::distance(**d, threat, wrap))
            .copied()
    }

    /// Whether the player has a unit of the named type.
    fn has_unit(view: &PlayerView, unit_type: &str) -> bool {
        view.known_units
            .iter()
            .any(|u| u.owner == view.player && u.unit_type.name == unit_type)
    }

    /// Whether a land unit can stand on this terrain.
    fn is_passable_land(terrain: Terrain) -> bool {
        !matches!(
            terrain,
            Terrain::Ocean | Terrain::Sea | Terrain::Coast | Terrain::Mountain | Terrain::Ice
        )
    }

    /// Picks where a unit with nothing better to do should head.
    fn pick_exploration_goal(&mut self, view: &PlayerView, unit_pos: TileCoord) -> TileCoord {
        let wrap = Wrap::of(view);
        let passable = view
            .visible_tiles
            .iter()
            .filter(|t| Self::is_passable_land(t.terrain));

        // The nearest tile that has been revealed but is no longer in sight
        let fogged = passable
            .clone()
            .filter(|t| t.visibility == Visibility::Revealed)
            .min_by_key(|t| Self::distance(unit_pos, t.coord, wrap));
        if let Some(tile) = fogged {
            return tile.coord;
        }

        // No passable revealed tiles — pick a random passable visible tile
        let passable: Vec<TileCoord> = passable.map(|t| t.coord).collect();
        if !passable.is_empty() {
            return passable[self.rng.gen_range(0..passable.len())];
        }

        // Absolute fallback: random tile on the map
        TileCoord {
            x: self.rng.gen_range(0..view.map_width),
            y: self.rng.gen_range(0..view.map_height),
        }
    }

    /// Find the best city founding location for a settler.
    fn pick_city_site(view: &PlayerView, settler_pos: TileCoord) -> Option<TileCoord> {
        let wrap = Wrap::of(view);
        let width = view.map_width;

        // Food value of each tile by position, so that a site is scored from its
        // surroundings alone. Tiles that are not in the view are worth nothing.
        let mut food = vec![0; (width * view.map_height) as usize];
        for tile in &view.visible_tiles {
            food[(tile.coord.y * width + tile.coord.x) as usize] = Self::tile_food(tile);
        }

        let mut best_tile = None;
        let mut best_score = i32::MIN;

        for tile_snap in &view.visible_tiles {
            let coord = tile_snap.coord;

            if !Self::is_passable_land(tile_snap.terrain) {
                continue;
            }

            // Must be > 4 tiles from any existing city
            if Self::has_nearby_city(view, coord, 4) {
                continue;
            }

            // Score: food potential of adjacent tiles (simple heuristic)
            let score = Self::estimate_food_score(&food, view, coord, wrap);

            // Tiebreak by distance from settler (prefer closer)
            let dist = Self::distance(settler_pos, coord, wrap);
            let adjusted = score * 100 - dist;

            if adjusted > best_score {
                best_score = adjusted;
                best_tile = Some(coord);
            }
        }

        best_tile
    }

    /// Rough food value of one tile.
    fn tile_food(tile: &TileSnapshot) -> i32 {
        let terrain = match tile.terrain {
            Terrain::Grassland => 2,
            Terrain::Plains => 1,
            Terrain::Coast | Terrain::Sea => 1,
            _ => 0,
        };
        // Forest and jungle yield less food than the ground under them
        let wooded = i32::from(tile.vegetation != Vegetation::None);
        terrain - wooded
    }

    /// Rough food score for a potential city site: the food within 2 tiles of it.
    fn estimate_food_score(food: &[i32], view: &PlayerView, center: TileCoord, wrap: Wrap) -> i32 {
        let width = view.map_width;
        // Which columns and rows are in reach depends on how the map wraps
        let in_reach = |pos: TileCoord| Self::distance(center, pos, wrap) <= 2;
        let columns = (0..width).filter(|&x| in_reach(TileCoord { x, y: center.y }));
        let rows: Vec<u32> = (0..view.map_height)
            .filter(|&y| in_reach(TileCoord { x: center.x, y }))
            .collect();
        columns
            .flat_map(|x| rows.iter().map(move |y| food[(y * width + x) as usize]))
            .sum()
    }

    /// Check if there's a friendly city within a given distance of a position.
    fn has_nearby_city(view: &PlayerView, pos: TileCoord, max_dist: i32) -> bool {
        let wrap = Wrap::of(view);
        view.own_cities
            .iter()
            .any(|c| Self::distance(pos, c.position, wrap) <= max_dist)
    }

    /// Count the player's military (non-civilian) units visible in the view.
    fn count_military_units(view: &PlayerView) -> usize {
        view.known_units
            .iter()
            .filter(|u| u.owner == view.player && !Self::is_civilian(u))
            .count()
    }

    fn is_civilian(unit: &UnitSnapshot) -> bool {
        unit.unit_type.name == "settler" || unit.unit_type.name == "worker"
    }

    /// Research the cheapest available tech.
    fn set_research(available: &[AvailableCommand]) -> Option<Command> {
        available.iter().find_map(|cmd| {
            let AvailableCommand::SetResearch { options } = cmd else {
                return None;
            };
            let cheapest = options.iter().min_by_key(|o| o.cost)?;
            Some(Command::SetResearch {
                tech_id: cheapest.id.clone(),
            })
        })
    }

    /// Found a city with a settler that has no city within 4 tiles.
    fn found_city(view: &PlayerView, available: &[AvailableCommand]) -> Option<Command> {
        available.iter().find_map(|cmd| {
            let AvailableCommand::UnitAction {
                unit_id, action_id, ..
            } = cmd
            else {
                return None;
            };
            if action_id != "build_city" {
                return None;
            }
            let unit = Self::find_unit(view, *unit_id)?;
            (!Self::has_nearby_city(view, unit.position, 4)).then(|| Command::PerformAction {
                unit_id: *unit_id,
                action_id: action_id.clone(),
            })
        })
    }

    /// Have a worker improve its tile.
    fn improve_tile(available: &[AvailableCommand]) -> Option<Command> {
        available.iter().find_map(|cmd| match cmd {
            AvailableCommand::UnitAction {
                unit_id, action_id, ..
            } if matches!(
                action_id.as_str(),
                "build_mine" | "build_irrigation" | "build_road"
            ) =>
            {
                Some(Command::PerformAction {
                    unit_id: *unit_id,
                    action_id: action_id.clone(),
                })
            }
            _ => None,
        })
    }

    /// Whether one more unit would cost the player nothing, or no more than the
    /// treasury gains in a turn.
    fn can_support_another_unit(view: &PlayerView) -> bool {
        view.unit_support.units < view.unit_support.free || view.gold_per_turn > 0
    }

    /// What a city should build, of what it may build: the first of these that it
    /// can. Warriors up to 3 military units, a worker if there is none, a settler
    /// if there are under 3 cities and none waiting, the cheapest building that
    /// adds to its culture if the city gathers none, more warriors, the cheapest
    /// building, wealth. A settler pays for itself with the city it founds; any
    /// other unit has to be one that the cities keep for nothing or that the
    /// income covers, and so does a building.
    fn choose_production<'a>(
        view: &PlayerView,
        city: &CitySnapshot,
        options: &'a [ProductionOption],
    ) -> Option<&'a ProductionOption> {
        let unit = |name: &str| options.iter().find(|o| o.name == name);
        let can_support = Self::can_support_another_unit(view);

        let warrior = unit("warrior").filter(|_| can_support);
        let first_warriors = warrior.filter(|_| Self::count_military_units(view) < 3);
        let worker = || unit("worker").filter(|_| can_support && !Self::has_unit(view, "worker"));
        let settler = || {
            let wanted = view.own_cities.len() < 3 && !Self::has_unit(view, "settler");
            unit("settler").filter(|_| wanted)
        };
        let building = || {
            let buildings = options
                .iter()
                .filter(|o| matches!(o.item, ProductionItem::Building { .. }));
            buildings
                .filter(|_| view.gold_per_turn > 0)
                .min_by_key(|o| o.cost)
        };
        // Without culture a city keeps the border it was founded with
        let culture = || {
            let gathers_none = city.culture_per_turn.unwrap_or(0) <= 0;
            let cultured = options.iter().filter(|o| o.culture > 0);
            cultured
                .filter(|_| gathers_none && view.gold_per_turn > 0)
                .min_by_key(|o| o.cost)
        };
        let wealth = || {
            options
                .iter()
                .find(|o| matches!(o.item, ProductionItem::Wealth))
        };

        first_warriors
            .or_else(worker)
            .or_else(settler)
            .or_else(culture)
            .or(warrior)
            .or_else(building)
            .or_else(wealth)
    }

    /// Give a city something to produce: one that builds nothing, and once a turn
    /// one that would better build something else. That is a city with next to
    /// nothing in its shield box, which loses nothing by the change, and a city
    /// that builds a unit the player cannot keep.
    fn set_production(
        &mut self,
        view: &PlayerView,
        available: &[AvailableCommand],
        production_options: &ProductionOptions,
    ) -> Option<Command> {
        if self.reviewed.0 != view.turn {
            self.reviewed = (view.turn, Vec::new());
        }
        for cmd in available {
            let AvailableCommand::SetProduction { city_id } = cmd else {
                continue;
            };
            let Some(city) = view.own_cities.iter().find(|c| c.id == *city_id) else {
                continue;
            };
            let current = city.producing.as_deref();
            let just_begun = city.shield_stockpile < city.shields_per_turn;
            if current.is_some() {
                if self.reviewed.1.contains(city_id) {
                    continue;
                }
                self.reviewed.1.push(*city_id);
                if !just_begun && Self::can_support_another_unit(view) {
                    continue;
                }
            }

            let options = production_options(*city_id);
            let Some(chosen) = Self::choose_production(view, city, &options) else {
                continue;
            };
            if current == Some(chosen.name.as_str()) {
                continue;
            }
            // Shields that the city has gathered are only given up for a unit
            // that would cost more than the player has
            let builds_unit = options.iter().any(|o| {
                current == Some(o.name.as_str())
                    && o.name != "settler"
                    && matches!(o.item, ProductionItem::Unit { .. })
            });
            if current.is_some() && !just_begun && !builds_unit {
                continue;
            }
            return Some(Command::SetProduction {
                city_id: *city_id,
                item: chosen.item.clone(),
            });
        }
        None
    }

    /// Attack the weakest adjacent enemy, or retreat from it if badly wounded.
    fn attack(view: &PlayerView, available: &[AvailableCommand]) -> Option<Command> {
        available.iter().find_map(|cmd| {
            let AvailableCommand::Attack { unit_id, targets } = cmd else {
                return None;
            };
            let unit = Self::find_unit(view, *unit_id)?;
            if Self::is_civilian(unit) {
                return None;
            }

            if unit.hp <= 1 {
                if let Some(destination) = Self::retreat_from(view, available, unit, targets) {
                    return Some(Command::MoveUnit {
                        unit_id: *unit_id,
                        destination,
                    });
                }
            }

            // The tile with the most wounded of the enemy units in sight
            let enemies = view.known_units.iter();
            let weakest = enemies
                .filter(|enemy| enemy.owner != view.player && targets.contains(&enemy.position))
                .min_by_key(|enemy| enemy.hp)?;
            Some(Command::Attack {
                unit_id: *unit_id,
                target: weakest.position,
            })
        })
    }

    /// Where a unit can move to get away from the nearest of its attack targets.
    fn retreat_from(
        view: &PlayerView,
        available: &[AvailableCommand],
        unit: &UnitSnapshot,
        targets: &[TileCoord],
    ) -> Option<TileCoord> {
        let wrap = Wrap::of(view);
        let destinations = available.iter().find_map(|cmd| match cmd {
            AvailableCommand::Move {
                unit_id,
                valid_destinations,
            } if *unit_id == unit.id => Some(valid_destinations),
            _ => None,
        })?;
        let threat = targets
            .iter()
            .min_by_key(|&&tile| Self::distance(unit.position, tile, wrap))?;
        Self::move_away(destinations, *threat, wrap)
    }

    /// Move (or fortify) the first unit that has somewhere to go.
    fn move_unit(&mut self, view: &PlayerView, available: &[AvailableCommand]) -> Option<Command> {
        for cmd in available {
            let AvailableCommand::Move {
                unit_id,
                valid_destinations,
            } = cmd
            else {
                continue;
            };
            let Some(unit) = Self::find_unit(view, *unit_id) else {
                continue;
            };

            let destination = match unit.unit_type.name.as_str() {
                "worker" => self.explore_step(view, unit, valid_destinations),
                "settler" => self.settler_step(view, unit, valid_destinations),
                _ => {
                    // Badly wounded: dig in
                    if unit.hp <= 1
                        && !unit.fortified
                        && available.iter().any(|c| {
                            matches!(c, AvailableCommand::Fortify { unit_id: fid } if *fid == *unit_id)
                        })
                    {
                        return Some(Command::FortifyUnit { unit_id: *unit_id });
                    }
                    Self::chase_step(view, unit, valid_destinations)
                        .or_else(|| self.explore_step(view, unit, valid_destinations))
                }
            };

            if let Some(destination) = destination {
                return Some(Command::MoveUnit {
                    unit_id: *unit_id,
                    destination,
                });
            }
        }
        None
    }

    /// Head for the exploration goal.
    fn explore_step(
        &mut self,
        view: &PlayerView,
        unit: &UnitSnapshot,
        destinations: &[TileCoord],
    ) -> Option<TileCoord> {
        let goal = self.pick_exploration_goal(view, unit.position);
        Self::move_toward(destinations, goal, Wrap::of(view))
    }

    /// Head for the best city site, or explore if there is none.
    fn settler_step(
        &mut self,
        view: &PlayerView,
        unit: &UnitSnapshot,
        destinations: &[TileCoord],
    ) -> Option<TileCoord> {
        let wrap = Wrap::of(view);
        let toward_site = Self::pick_city_site(view, unit.position)
            .and_then(|site| Self::move_toward(destinations, site, wrap));
        // Exploring can draw from the RNG, so only do it if the unit can move at all
        if toward_site.is_some() || destinations.is_empty() {
            return toward_site;
        }
        self.explore_step(view, unit, destinations)
    }

    /// Head for the nearest visible enemy within 10 tiles.
    fn chase_step(
        view: &PlayerView,
        unit: &UnitSnapshot,
        destinations: &[TileCoord],
    ) -> Option<TileCoord> {
        let wrap = Wrap::of(view);
        let enemy = view
            .known_units
            .iter()
            .filter(|u| u.owner != view.player)
            .min_by_key(|e| Self::distance(unit.position, e.position, wrap))
            .filter(|e| Self::distance(unit.position, e.position, wrap) <= 10)?;
        Self::move_toward(destinations, enemy.position, wrap)
    }

    /// Skip a unit that none of the other steps handled.
    fn skip_unit(available: &[AvailableCommand]) -> Option<Command> {
        available.iter().find_map(|cmd| match cmd {
            AvailableCommand::Skip { unit_id } => Some(Command::SkipUnit { unit_id: *unit_id }),
            _ => None,
        })
    }
}

impl Agent for SimpleAgent {
    /// Returns the first command that one of these steps wants, in order of priority.
    fn decide(
        &mut self,
        view: &PlayerView,
        available: &[AvailableCommand],
        production_options: &ProductionOptions,
    ) -> Command {
        Self::set_research(available)
            .or_else(|| Self::found_city(view, available))
            .or_else(|| Self::improve_tile(available))
            .or_else(|| self.set_production(view, available, production_options))
            .or_else(|| Self::attack(view, available))
            .or_else(|| self.move_unit(view, available))
            .or_else(|| Self::skip_unit(available))
            .unwrap_or(Command::EndTurn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Engine, GameConfig};
    use crate::types::PlayerId;
    use crate::world::WorldConfig;
    use rand::SeedableRng;

    fn test_config() -> GameConfig {
        GameConfig {
            world: WorldConfig {
                width: 10,
                height: 10,
                wrap_x: true,
                wrap_y: false,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec![],
            max_turns: None,
            difficulty: None,
            human_players: Vec::new(),
        }
    }

    fn spawn_unit(engine: &Engine, name: &str, owner: PlayerId, pos: TileCoord) -> UnitId {
        let mut world = engine.world().borrow_mut();
        let id = world.unit_types.get_by_name(name).unwrap().id;
        world.spawn_unit(id, owner, pos).unwrap()
    }

    fn spawn_warrior(engine: &Engine, owner: PlayerId, pos: TileCoord) -> UnitId {
        spawn_unit(engine, "warrior", owner, pos)
    }

    fn spawn_settler(engine: &Engine, owner: PlayerId, pos: TileCoord) -> UnitId {
        spawn_unit(engine, "settler", owner, pos)
    }

    #[test]
    fn test_ai_produces_valid_commands() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        engine.update_visibility(PlayerId(0));

        let mut agent = SimpleAgent::new(ChaCha8Rng::seed_from_u64(42));

        let mut iterations = 0;
        loop {
            let view = engine.player_view(PlayerId(0));
            let available = engine.available_commands(PlayerId(0));
            let cmd = agent.decide(&view, &available, &|city| {
                engine.production_options(PlayerId(0), city)
            });

            // Verify the command is valid
            let is_valid = match &cmd {
                Command::EndTurn => true,
                // MoveUnit: engine supports pathfinding to any reachable tile,
                // so the AI can issue moves to non-adjacent destinations.
                // We just verify the unit has a Move available command.
                Command::MoveUnit { unit_id, .. } => available
                    .iter()
                    .any(|c| matches!(c, AvailableCommand::Move { unit_id: uid, .. } if *uid == *unit_id)),
                Command::Attack { unit_id, target } => available.iter().any(|c| match c {
                    AvailableCommand::Attack {
                        unit_id: uid,
                        targets,
                    } => *uid == *unit_id && targets.contains(target),
                    _ => false,
                }),
                Command::FortifyUnit { unit_id } => available.iter().any(
                    |c| matches!(c, AvailableCommand::Fortify { unit_id: uid } if *uid == *unit_id),
                ),
                Command::PerformAction { unit_id, action_id } => available.iter().any(
                    |c| matches!(c, AvailableCommand::UnitAction { unit_id: uid, action_id: aid, .. } if *uid == *unit_id && aid == action_id),
                ),
                Command::SetProduction { city_id, .. } => available.iter().any(
                    |c| matches!(c, AvailableCommand::SetProduction { city_id: cid, .. } if *cid == *city_id),
                ),
                Command::SkipUnit { unit_id } => available.iter().any(
                    |c| matches!(c, AvailableCommand::Skip { unit_id: uid } if *uid == *unit_id),
                ),
                Command::SetResearch { .. } => available
                    .iter()
                    .any(|c| matches!(c, AvailableCommand::SetResearch { .. })),
                // The AI leaves its citizens to the rules
                Command::WorkTile { .. }
                | Command::LeaveTile { .. }
                | Command::ArrangeCitizens { .. } => false,
            };
            assert!(
                is_valid,
                "AI should only produce valid commands, got: {:?}",
                cmd
            );

            engine.submit_command(PlayerId(0), cmd.clone());
            if matches!(cmd, Command::EndTurn) {
                break;
            }
            iterations += 1;
            assert!(iterations < 1000, "AI should not loop forever");
        }
    }

    #[test]
    fn test_ai_explores() {
        let config = GameConfig {
            world: WorldConfig {
                width: 10,
                height: 10,
                wrap_x: false,
                wrap_y: false,
                num_players: 2,
                seed: 42,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec![],
            max_turns: None,
            difficulty: None,
            human_players: Vec::new(),
        };
        let mut engine = Engine::new_game(&config).unwrap();
        let uid = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        spawn_warrior(&engine, PlayerId(1), TileCoord { x: 9, y: 9 });
        engine.update_visibility(PlayerId(0));
        engine.update_visibility(PlayerId(1));

        let initial_pos = {
            engine.world().borrow().units.position[engine.world().borrow().units.get(uid).unwrap()]
        };

        let mut agent0 = SimpleAgent::new(ChaCha8Rng::seed_from_u64(100));
        let mut agent1 = SimpleAgent::new(ChaCha8Rng::seed_from_u64(200));

        // Run 20 turns
        for _ in 0..20 {
            for player_idx in 0..2u8 {
                let player = PlayerId(player_idx);
                if engine.current_player() != player {
                    continue;
                }
                let agent: &mut dyn Agent = if player_idx == 0 {
                    &mut agent0
                } else {
                    &mut agent1
                };
                let mut iterations = 0;
                loop {
                    let view = engine.player_view(player);
                    let available = engine.available_commands(player);
                    let cmd = agent.decide(&view, &available, &|city| {
                        engine.production_options(player, city)
                    });
                    engine.submit_command(player, cmd.clone());
                    if matches!(cmd, Command::EndTurn) {
                        break;
                    }
                    iterations += 1;
                    if iterations > 100 {
                        engine.submit_command(player, Command::EndTurn);
                        break;
                    }
                }
            }
        }

        // Verify the unit moved
        let world = engine.world().borrow();
        if let Some(idx) = world.units.get(uid) {
            let final_pos = world.units.position[idx];
            assert_ne!(
                final_pos, initial_pos,
                "AI unit should have moved from starting position"
            );
        }
    }

    #[test]
    fn test_ai_attacks_adjacent_enemy() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let _attacker = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        let _defender = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 5, y: 6 });
        engine.update_visibility(PlayerId(0));

        let mut agent = SimpleAgent::new(ChaCha8Rng::seed_from_u64(42));
        let view = engine.player_view(PlayerId(0));
        let available = engine.available_commands(PlayerId(0));
        let cmd = agent.decide(&view, &available, &|city| {
            engine.production_options(PlayerId(0), city)
        });

        assert!(
            matches!(cmd, Command::Attack { .. }),
            "AI should attack adjacent enemy, got: {:?}",
            cmd
        );
    }

    #[test]
    fn test_ai_founds_city_with_settler() {
        let engine = Engine::new_game(&test_config()).unwrap();
        let _settler = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        engine.update_visibility(PlayerId(0));

        let mut agent = SimpleAgent::new(ChaCha8Rng::seed_from_u64(42));
        let view = engine.player_view(PlayerId(0));
        let available = engine.available_commands(PlayerId(0));
        let cmd = agent.decide(&view, &available, &|city| {
            engine.production_options(PlayerId(0), city)
        });

        assert!(
            matches!(cmd, Command::PerformAction { ref action_id, .. } if action_id == "build_city"),
            "AI should found a city with settler, got: {:?}",
            cmd
        );
    }

    #[test]
    fn test_ai_settler_moves_if_city_nearby() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Found a city first
        let settler1 = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        engine.update_visibility(PlayerId(0));
        engine.submit_command(
            PlayerId(0),
            Command::PerformAction {
                unit_id: settler1,
                action_id: "build_city".to_string(),
            },
        );

        // Spawn another settler near the city
        let _settler2 = spawn_settler(&engine, PlayerId(0), TileCoord { x: 6, y: 5 });
        engine.update_visibility(PlayerId(0));

        let mut agent = SimpleAgent::new(ChaCha8Rng::seed_from_u64(42));
        let view = engine.player_view(PlayerId(0));
        let available = engine.available_commands(PlayerId(0));
        let cmd = agent.decide(&view, &available, &|city| {
            engine.production_options(PlayerId(0), city)
        });

        // Should set research, move the settler, or set production (but not found a city — too close)
        assert!(
            matches!(
                cmd,
                Command::MoveUnit { .. } | Command::SetProduction { .. } | Command::SetResearch { .. }
            ),
            "AI should set research, move settler, or set production when city is nearby, got: {:?}",
            cmd
        );
    }

    #[test]
    fn test_ai_sets_production() {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        // Found a city — production is auto-set by the engine
        let settler = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        engine.update_visibility(PlayerId(0));
        engine.submit_command(
            PlayerId(0),
            Command::PerformAction {
                unit_id: settler,
                action_id: "build_city".to_string(),
            },
        );

        // Verify city has auto-set production
        {
            let world = engine.world().borrow();
            let city = world
                .cities
                .iter_alive()
                .find(|(_, idx)| world.cities.owner[*idx] == PlayerId(0));
            assert!(city.is_some(), "City should exist after founding");
            let (_, idx) = city.unwrap();
            assert!(
                world.cities.producing[idx].is_some(),
                "City should have auto-set production after founding"
            );
        }

        let mut agent = SimpleAgent::new(ChaCha8Rng::seed_from_u64(42));

        // AI will set research (its step 0 priority, before other actions)
        let view = engine.player_view(PlayerId(0));
        let available = engine.available_commands(PlayerId(0));
        let cmd = agent.decide(&view, &available, &|city| {
            engine.production_options(PlayerId(0), city)
        });
        assert!(
            matches!(cmd, Command::SetResearch { .. }),
            "AI should set research first, got: {:?}",
            cmd
        );
        engine.submit_command(PlayerId(0), cmd);

        // With auto-production set and research set, AI should be able to EndTurn
        let view = engine.player_view(PlayerId(0));
        let available = engine.available_commands(PlayerId(0));
        let cmd = agent.decide(&view, &available, &|city| {
            engine.production_options(PlayerId(0), city)
        });
        assert!(
            matches!(cmd, Command::EndTurn),
            "AI should end turn when production is auto-set, got: {:?}",
            cmd
        );
    }

    #[test]
    fn test_ai_full_game_with_cities() {
        let config = GameConfig {
            world: WorldConfig {
                width: 15,
                height: 10,
                wrap_x: true,
                wrap_y: false,
                num_players: 2,
                seed: 777,
            },
            mod_paths: vec!["base".to_string()],
            units_per_player: vec!["warrior".to_string(), "settler".to_string()],
            max_turns: Some(100),
            difficulty: None,
            human_players: Vec::new(),
        };
        let mut engine = Engine::new_game(&config).unwrap();
        let num_players = config.world.num_players;

        let mut agents: Vec<Box<dyn Agent>> = (0..num_players)
            .map(|i| {
                Box::new(SimpleAgent::new(ChaCha8Rng::seed_from_u64(100 + i as u64)))
                    as Box<dyn Agent>
            })
            .collect();

        loop {
            if engine.is_game_over().is_some() {
                break;
            }

            let current = engine.current_player();
            if !engine.is_player_alive(current) {
                engine.submit_command(current, Command::EndTurn);
                continue;
            }

            let agent_idx = current.0 as usize;
            let mut commands_this_turn = 0u32;

            loop {
                let view = engine.player_view(current);
                let available = engine.available_commands(current);
                let cmd = agents[agent_idx].decide(&view, &available, &|city| {
                    engine.production_options(current, city)
                });
                let is_end = matches!(cmd, Command::EndTurn);
                engine.submit_command(current, cmd);
                if is_end {
                    break;
                }
                commands_this_turn += 1;
                if commands_this_turn > 500 {
                    engine.submit_command(current, Command::EndTurn);
                    break;
                }
            }
        }

        // Verify at least one player founded a city and the game progressed
        let world = engine.world().borrow();
        let total_cities = world.cities.iter_alive().count();
        let total_units = world.units.iter_alive().count();

        assert!(
            total_cities >= 1,
            "At least one city should have been founded"
        );
        assert!(
            total_units >= 2 || engine.current_turn() > 10,
            "Game should have progressed: {} units, {} turns",
            total_units,
            engine.current_turn()
        );
    }

    /// Founds a city for player 0 and returns it with the engine. The city builds
    /// what the engine picked for it.
    fn game_with_city() -> (Engine, CityId) {
        let mut engine = Engine::new_game(&test_config()).unwrap();
        let settler = spawn_settler(&engine, PlayerId(0), TileCoord { x: 5, y: 5 });
        engine.update_visibility(PlayerId(0));
        let founded = engine.submit_command(
            PlayerId(0),
            Command::PerformAction {
                unit_id: settler,
                action_id: "build_city".to_string(),
            },
        );
        let city_id = founded.events.iter().find_map(|event| match event {
            crate::protocol::Event::CityFounded { city_id, .. } => Some(*city_id),
            _ => None,
        });
        (engine, city_id.expect("the settler founds a city"))
    }

    /// What the agent would have a city build, if it would change it.
    fn production_choice(engine: &Engine, city_id: CityId) -> Option<ProductionItem> {
        let mut agent = SimpleAgent::new(ChaCha8Rng::seed_from_u64(42));
        let view = engine.player_view(PlayerId(0));
        let available = [AvailableCommand::SetProduction { city_id }];
        let command = agent.set_production(&view, &available, &|city| {
            engine.production_options(PlayerId(0), city)
        });
        command.map(|command| match command {
            Command::SetProduction { item, .. } => item,
            other => panic!("not a production command: {other:?}"),
        })
    }

    fn unit_item(engine: &Engine, name: &str) -> ProductionItem {
        let world = engine.world().borrow();
        ProductionItem::Unit {
            unit_type_id: world.unit_types.get_by_name(name).unwrap().id,
        }
    }

    fn set_producing(engine: &Engine, city_id: CityId, item: Option<ProductionItem>) {
        let mut world = engine.world().borrow_mut();
        let idx = world.cities.get(city_id).unwrap();
        world.cities.producing[idx] = item;
    }

    #[test]
    fn test_ai_does_not_build_settler_when_one_exists() {
        let (engine, city_id) = game_with_city();
        // A city that could build a settler, and three warriors to guard it
        {
            let mut world = engine.world().borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.population[idx] = 4;
        }
        engine.update_city(city_id);
        for x in 3..6 {
            spawn_warrior(&engine, PlayerId(0), TileCoord { x, y: 3 });
        }
        spawn_unit(&engine, "worker", PlayerId(0), TileCoord { x: 5, y: 5 });
        set_producing(&engine, city_id, None);
        assert_eq!(
            production_choice(&engine, city_id),
            Some(unit_item(&engine, "settler")),
            "with no settler about, the city builds one"
        );

        spawn_settler(&engine, PlayerId(0), TileCoord { x: 6, y: 5 });
        let choice = production_choice(&engine, city_id);
        assert!(choice.is_some(), "the city is given something to build");
        assert_ne!(
            choice,
            Some(unit_item(&engine, "settler")),
            "with a settler waiting, the city builds something else"
        );
    }

    #[test]
    fn test_ai_builds_a_temple_in_a_city_that_gathers_no_culture() {
        let (engine, city_id) = game_with_city();
        // Guarded, with a worker, too small for a settler, and with the advance
        // for temples
        for x in 3..6 {
            spawn_warrior(&engine, PlayerId(0), TileCoord { x, y: 3 });
        }
        spawn_unit(&engine, "worker", PlayerId(0), TileCoord { x: 5, y: 5 });
        {
            let mut world = engine.world().borrow_mut();
            let burial = "ceremonial_burial".to_string();
            world.players[0].researched_techs.push(burial);
            world.players[0].gold = 100;
        }
        let temple = ProductionItem::Building {
            building_id: "temple".to_string(),
        };

        // The palace gives the city culture already
        set_producing(&engine, city_id, None);
        assert_ne!(production_choice(&engine, city_id), Some(temple.clone()));

        {
            let mut world = engine.world().borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.buildings[idx].clear();
        }
        engine.update_city(city_id);
        assert_eq!(production_choice(&engine, city_id), Some(temple));
    }

    #[test]
    fn test_ai_builds_no_unit_that_it_cannot_support() {
        let (engine, city_id) = game_with_city();
        set_producing(&engine, city_id, None);
        assert_eq!(
            production_choice(&engine, city_id),
            Some(unit_item(&engine, "warrior"))
        );

        // As many units as the city keeps and the income pays for
        let income = engine.player_view(PlayerId(0)).gold_per_turn;
        for _ in 0..4 + income {
            spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 6 });
        }
        let view = engine.player_view(PlayerId(0));
        assert_eq!(view.gold_per_turn, 0);
        assert_eq!(
            production_choice(&engine, city_id),
            Some(ProductionItem::Wealth)
        );
    }

    #[test]
    fn test_ai_takes_a_city_off_a_unit_that_it_cannot_support() {
        let (engine, city_id) = game_with_city();
        let income = engine.player_view(PlayerId(0)).gold_per_turn;
        for _ in 0..4 + income {
            spawn_warrior(&engine, PlayerId(0), TileCoord { x: 5, y: 6 });
        }
        // The city is well on its way to a warrior
        set_producing(&engine, city_id, Some(unit_item(&engine, "warrior")));
        {
            let mut world = engine.world().borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.shield_stockpile[idx] = 8;
        }
        assert_eq!(
            production_choice(&engine, city_id),
            Some(ProductionItem::Wealth)
        );
    }

    #[test]
    fn test_ai_leaves_a_city_to_finish_what_it_has_begun() {
        let (engine, city_id) = game_with_city();
        // Nothing guards the city, so warriors are wanted, but the city has
        // gathered shields for a worker
        set_producing(&engine, city_id, Some(unit_item(&engine, "worker")));
        {
            let mut world = engine.world().borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.shield_stockpile[idx] = 8;
        }
        assert_eq!(production_choice(&engine, city_id), None);

        // With an empty shield box, the change costs nothing
        {
            let mut world = engine.world().borrow_mut();
            let idx = world.cities.get(city_id).unwrap();
            world.cities.shield_stockpile[idx] = 0;
        }
        assert_eq!(
            production_choice(&engine, city_id),
            Some(unit_item(&engine, "warrior"))
        );
    }

    #[test]
    fn test_ai_looks_at_what_a_city_builds_once_a_turn() {
        let (engine, city_id) = game_with_city();
        let asked = std::cell::Cell::new(0);
        let options = |city| {
            asked.set(asked.get() + 1);
            engine.production_options(PlayerId(0), city)
        };
        let mut agent = SimpleAgent::new(ChaCha8Rng::seed_from_u64(42));
        let view = engine.player_view(PlayerId(0));
        let available = [AvailableCommand::SetProduction { city_id }];

        // The city builds warriors already, which is what the agent wants of it
        for _ in 0..5 {
            assert!(agent.set_production(&view, &available, &options).is_none());
        }
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn test_ai_wrapping_distance() {
        // Verify the distance function accounts for wrapping
        let a = TileCoord { x: 1, y: 5 };
        let b = TileCoord { x: 9, y: 5 };

        let wrap_x = |width| Wrap {
            width,
            height: None,
        };

        // Without wrapping: distance is 8
        assert_eq!(SimpleAgent::distance(a, b, wrap_x(None)), 8);

        // With wrapping on map width 10: distance is 2
        assert_eq!(SimpleAgent::distance(a, b, wrap_x(Some(10))), 2);

        // With wrapping on map width 20: distance is still 8 (non-wrapped is shorter)
        assert_eq!(SimpleAgent::distance(a, b, wrap_x(Some(20))), 8);

        // The same along y: rows 1 and 9 of a map 10 high are 2 apart
        let (top, bottom) = (TileCoord { x: 5, y: 1 }, TileCoord { x: 5, y: 9 });
        let wrap_y = Wrap {
            width: None,
            height: Some(10),
        };
        assert_eq!(SimpleAgent::distance(top, bottom, wrap_y), 2);
    }

    #[test]
    fn test_ai_does_not_count_ice_as_passable_land() {
        assert!(!SimpleAgent::is_passable_land(Terrain::Ice));
        assert!(SimpleAgent::is_passable_land(Terrain::Tundra));
    }

    #[test]
    fn test_ai_chases_visible_enemy() {
        // AI should move toward a visible enemy within 10 tiles
        let engine = Engine::new_game(&test_config()).unwrap();
        let p0_unit = spawn_warrior(&engine, PlayerId(0), TileCoord { x: 2, y: 5 });
        let _enemy = spawn_warrior(&engine, PlayerId(1), TileCoord { x: 7, y: 5 });

        // Set all tiles to grassland and visible so the path is clear
        {
            let mut world = engine.world().borrow_mut();
            for y in 0..world.tiles.height {
                for x in 0..world.tiles.width {
                    let idx = world.tiles.idx(x, y);
                    world.tiles.terrain[idx] = crate::tile::Terrain::Grassland;
                    world
                        .tiles
                        .set_visibility(PlayerId(0), x, y, crate::tile::Visibility::Visible);
                }
            }
        }

        let mut agent = SimpleAgent::new(ChaCha8Rng::seed_from_u64(42));
        let view = engine.player_view(PlayerId(0));
        let available = engine.available_commands(PlayerId(0));
        let cmd = agent.decide(&view, &available, &|city| {
            engine.production_options(PlayerId(0), city)
        });

        // Should issue a move toward the enemy (adjacent step, closer than start)
        match &cmd {
            Command::MoveUnit {
                unit_id,
                destination,
            } => {
                assert_eq!(*unit_id, p0_unit);
                let wrap = Wrap::of(&view);
                let enemy_pos = TileCoord { x: 7, y: 5 };
                let initial_dist = SimpleAgent::distance(TileCoord { x: 2, y: 5 }, enemy_pos, wrap);
                let new_dist = SimpleAgent::distance(*destination, enemy_pos, wrap);
                assert!(
                    new_dist < initial_dist,
                    "AI should move closer to enemy: initial_dist={}, new_dist={}, dest={:?}",
                    initial_dist,
                    new_dist,
                    destination
                );
            }
            _ => panic!("AI should move toward visible enemy, got: {:?}", cmd),
        }
    }
}
