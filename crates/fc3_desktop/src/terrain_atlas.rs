//! The terrain texture atlas: Civ3's terrain art sheets packed into one texture, and
//! the lookups that turn map state into a sprite on one of those sheets.

use std::collections::BTreeMap;
use std::path::Path;

use fc3_core::tile::{Terrain, Vegetation};

/// Base terrain sheets. Each is a 9×9 grid of junction sprites covering every
/// arrangement of three terrains around a junction. A terrain listed twice fills two
/// slots; lookups use the first.
///
/// The land sheets know only one kind of water. The water sheet has three depths, of
/// which the game has two: coast and, in the deepest slot, ocean.
const BASE_SHEETS: [(&str, [Terrain; 3]); 7] = [
    (
        "xggc.pcx",
        [Terrain::Grassland, Terrain::Grassland, Terrain::Coast],
    ),
    (
        "xtgc.pcx",
        [Terrain::Tundra, Terrain::Grassland, Terrain::Coast],
    ),
    (
        "xdgc.pcx",
        [Terrain::Desert, Terrain::Grassland, Terrain::Coast],
    ),
    (
        "xdgp.pcx",
        [Terrain::Desert, Terrain::Grassland, Terrain::Plains],
    ),
    (
        "xdpc.pcx",
        [Terrain::Desert, Terrain::Plains, Terrain::Coast],
    ),
    (
        "xpgc.pcx",
        [Terrain::Plains, Terrain::Grassland, Terrain::Coast],
    ),
    ("wCSO.pcx", [Terrain::Coast, Terrain::Coast, Terrain::Ocean]),
];

/// Every other sheet the map is drawn from.
const OVERLAY_SHEETS: [(Sheet, &str); 13] = [
    (Sheet::Fog, "FogOfWar.pcx"),
    (Sheet::Hills, "xhills.pcx"),
    (Sheet::HillForests, "hill forests.pcx"),
    (Sheet::HillJungle, "hill jungle.pcx"),
    (Sheet::Mountains, "Mountains.pcx"),
    (Sheet::MountainsSnow, "Mountains-snow.pcx"),
    (Sheet::MountainForests, "mountain forests.pcx"),
    (Sheet::MountainJungles, "mountain jungles.pcx"),
    (Sheet::GrasslandForests, "grassland forests.pcx"),
    (Sheet::PlainsForests, "plains forests.pcx"),
    (Sheet::TundraForests, "tundra forests.pcx"),
    (Sheet::IceCaps, "polarICEcaps-final.pcx"),
    (Sheet::Territory, "Territory.pcx"),
];

/// Sheets are packed into columns no taller than this.
const MAX_COLUMN_HEIGHT: u32 = 4096;

/// Base terrain and fog sheets are 9×9 grids: three states at each of four corners.
const JUNCTION_GRID: u32 = 9;

/// Hill and mountain sheets are 4×4 grids: one bit per edge neighbor.
const RELIEF_GRID: u32 = 4;

/// Cell size of the forest sheets, which hold rows of differing lengths.
const FOREST_CELL: (u32, u32) = (128, 88);

/// The ice sheet is four rows of eight tile-sized diamonds.
const ICE_CELL: (u32, u32) = (128, 64);
const ICE_COLUMNS: u32 = 8;

/// Cell size of the territory border sheet: a row per tile edge, with a flat and a
/// raised border in each.
const BORDER_CELL: (u32, u32) = (128, 72);

/// How much darker the outline of a border dash is than its middle.
const BORDER_OUTLINE_SHADE: f32 = 0.6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Sheet {
    /// Index into `BASE_SHEETS`.
    Base(usize),
    Fog,
    Hills,
    HillForests,
    HillJungle,
    Mountains,
    MountainsSnow,
    MountainForests,
    MountainJungles,
    GrasslandForests,
    PlainsForests,
    TundraForests,
    IceCaps,
    Territory,
}

/// Raised terrain, drawn as a sprite over the base terrain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relief {
    Hill,
    Mountain,
    /// A mountain in the cold, with snow on its peak.
    SnowMountain,
}

/// The groups of sprites on a forest sheet. Each group is two rows of cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForestKind {
    LargeJungle,
    SmallJungle,
    LargeForest,
    SmallForest,
    Pine,
}

impl ForestKind {
    /// (column, row) on the sheet of one of this group's sprites. `variant` is any
    /// number; the group's sprites are interchangeable.
    fn cell(self, variant: u32) -> (u32, u32) {
        let (first_row, per_row) = match self {
            ForestKind::LargeJungle => (0, 4),
            ForestKind::SmallJungle => (2, 6),
            ForestKind::LargeForest => (4, 4),
            ForestKind::SmallForest => (6, 5),
            ForestKind::Pine => (8, 6),
        };
        let variant = variant % (per_row * 2);
        (variant % per_row, first_row + variant / per_row)
    }
}

/// The sprites of the ice sheet: solid ice for an ice tile, and the ragged edge of the
/// ice for the tile next to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IcePart {
    /// The whole tile is ice.
    Solid,
    /// Ice along the top of the tile, for a tile in front of the ice.
    BehindEdge,
    /// Ice along the bottom of the tile, for a tile behind the ice.
    FrontEdge,
}

impl IcePart {
    /// (column, row) on the sheet of one of this part's interchangeable sprites.
    fn cell(self, variant: u32) -> (u32, u32) {
        let row = match self {
            // Rows 0 and 2 are both solid
            IcePart::Solid => (variant / ICE_COLUMNS % 2) * 2,
            IcePart::BehindEdge => 1,
            IcePart::FrontEdge => 3,
        };
        (variant % ICE_COLUMNS, row)
    }
}

/// The ice sheet is drawn with open water around the ice. Make that water
/// transparent, so that the ice can lie over whatever terrain is really there. Ice is
/// near white and the water a strong teal, so the red channel tells them apart.
fn keep_ice_only(rgba: &mut [u8]) {
    for pixel in rgba.chunks_exact_mut(4) {
        if pixel[0] < 128 {
            pixel[3] = 0;
        }
    }
}

/// Encode a linear brightness as an sRGB byte, as the atlas texture stores them.
fn srgb_byte(linear: f32) -> u8 {
    let encoded = if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    (encoded.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Turn the territory border sheet into a mask to be multiplied by a player's color.
///
/// The sheet is drawn in placeholder colors: yellow for the middle of each dash, red
/// for its outline, and two pinks for the band the dashes sit on, over a gray tile
/// that only shows where the border goes. In the mask the dashes are opaque (white,
/// with a darker outline) and the band is translucent, fainter where the pink is
/// paler. Everything else is transparent.
fn territory_to_tint_mask(rgba: &mut [u8]) {
    let outline = srgb_byte(BORDER_OUTLINE_SHADE);
    for pixel in rgba.chunks_exact_mut(4) {
        let [r, g, b, a] = [pixel[0], pixel[1], pixel[2], pixel[3]];
        let (shade, alpha) = if a == 0 || r < 200 {
            (0, 0)
        } else if b < 100 && g > 200 {
            (255, 255) // yellow
        } else if b < 100 && g < 100 {
            (outline, 255) // red
        } else if b > 200 {
            (255, 255 - g) // pink
        } else {
            (0, 0)
        };
        pixel.copy_from_slice(&[shade, shade, shade, alpha]);
    }
}

/// A sprite in the atlas, with its size in pixels at 1:1 scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sprite {
    /// [u, v, w, h] in atlas UV space.
    pub atlas_rect: [f32; 4],
    pub width: u32,
    pub height: u32,
}

/// Where one sheet sits in the atlas, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Placement {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

/// Which sheets are in the atlas and where.
#[derive(Debug)]
struct AtlasLayout {
    width: u32,
    height: u32,
    sheets: BTreeMap<Sheet, Placement>,
}

impl AtlasLayout {
    fn empty() -> Self {
        AtlasLayout {
            width: 1,
            height: 1,
            sheets: BTreeMap::new(),
        }
    }

    /// Lay sheets out in columns, widest sheets first so that each column holds
    /// sheets of similar width.
    fn pack(sizes: &[(Sheet, u32, u32)], max_column_height: u32) -> Self {
        let mut order = sizes.to_vec();
        order.sort_by(|a, b| b.1.cmp(&a.1));

        let mut sheets = BTreeMap::new();
        let (mut column_x, mut column_width, mut y, mut height) = (0, 0, 0, 0);
        for (sheet, sheet_width, sheet_height) in order {
            if y > 0 && y + sheet_height > max_column_height {
                column_x += column_width;
                column_width = 0;
                y = 0;
            }
            sheets.insert(
                sheet,
                Placement {
                    x: column_x,
                    y,
                    width: sheet_width,
                    height: sheet_height,
                },
            );
            column_width = column_width.max(sheet_width);
            y += sheet_height;
            height = height.max(y);
        }

        AtlasLayout {
            width: (column_x + column_width).max(1),
            height: height.max(1),
            sheets,
        }
    }

    fn has(&self, sheet: Sheet) -> bool {
        self.sheets.contains_key(&sheet)
    }

    /// The cell at (col, row) of a sheet cut into cells of the given pixel size.
    fn cell(&self, sheet: Sheet, cell: (u32, u32), col: u32, row: u32) -> Option<Sprite> {
        let placement = self.sheets.get(&sheet)?;
        let (cell_width, cell_height) = cell;
        if (col + 1) * cell_width > placement.width || (row + 1) * cell_height > placement.height {
            return None;
        }
        Some(Sprite {
            atlas_rect: [
                (placement.x + col * cell_width) as f32 / self.width as f32,
                (placement.y + row * cell_height) as f32 / self.height as f32,
                cell_width as f32 / self.width as f32,
                cell_height as f32 / self.height as f32,
            ],
            width: cell_width,
            height: cell_height,
        })
    }

    /// Cell `index` (row-major) of a sheet that is a `grid`×`grid` array of equal cells.
    fn grid_cell(&self, sheet: Sheet, grid: u32, index: u32) -> Option<Sprite> {
        let placement = self.sheets.get(&sheet)?;
        let cell = (placement.width / grid, placement.height / grid);
        self.cell(sheet, cell, index % grid, index / grid)
    }
}

/// The sheets that can draw a raised tile, best first: the wooded one for its cover,
/// the snow-capped one, then the bare one, which stands in where the others are
/// missing or do not apply.
fn relief_sheets(relief: Relief, cover: Vegetation) -> [Option<Sheet>; 3] {
    let mountain = matches!(relief, Relief::Mountain | Relief::SnowMountain);
    let wooded = match (mountain, cover) {
        (_, Vegetation::None) => None,
        (false, Vegetation::Forest) => Some(Sheet::HillForests),
        (false, Vegetation::Jungle) => Some(Sheet::HillJungle),
        (true, Vegetation::Forest) => Some(Sheet::MountainForests),
        (true, Vegetation::Jungle) => Some(Sheet::MountainJungles),
    };
    let snowy = (relief == Relief::SnowMountain).then_some(Sheet::MountainsSnow);
    let bare = if mountain {
        Sheet::Mountains
    } else {
        Sheet::Hills
    };
    [wooded, snowy, Some(bare)]
}

/// Choose the base terrain sheet and the sprite on it for a junction whose corner
/// tiles are `terrains`, ordered [N, W, E, S]. `loaded` says which of `BASE_SHEETS`
/// are available.
fn junction_sprite(terrains: [Terrain; 4], loaded: impl Fn(usize) -> bool) -> Option<(usize, u32)> {
    // Where land is involved the sprite comes from a land sheet, on which ocean can
    // only be drawn as coast
    let is_water = |t: &Terrain| matches!(t, Terrain::Coast | Terrain::Ocean);
    let terrains = if terrains.iter().all(is_water) {
        terrains
    } else {
        terrains.map(|t| {
            if t == Terrain::Ocean {
                Terrain::Coast
            } else {
                t
            }
        })
    };

    // The sheet covering the most corners wins; among equals, one that has the N
    // corner's terrain
    let mut best: Option<(usize, usize)> = None;
    for (index, (_, slots)) in BASE_SHEETS.iter().enumerate() {
        if !loaded(index) {
            continue;
        }
        let score = terrains.iter().filter(|t| slots.contains(t)).count();
        let better = match best {
            None => score > 0,
            Some((best_score, _)) => {
                score > best_score || (score == best_score && slots.contains(&terrains[0]))
            }
        };
        if better {
            best = Some((score, index));
        }
    }
    let (_, sheet) = best?;
    let slots = &BASE_SHEETS[sheet].1;

    // A corner whose terrain the sheet lacks borrows the terrain of one that it has
    let slot_of = |terrain: Terrain| slots.iter().position(|&s| s == terrain);
    let fallback = terrains.iter().find_map(|&t| slot_of(t)).unwrap_or(0);
    let [n, w, e, s] = terrains.map(|t| slot_of(t).unwrap_or(fallback) as u32);
    Some((sheet, n + w * 3 + e * 9 + s * 27))
}

/// Holds the GPU texture atlas of terrain art and finds sprites in it.
pub struct TerrainAtlas {
    pub bind_group_layout: wgpu::BindGroupLayout,
    pub bind_group: wgpu::BindGroup,
    layout: AtlasLayout,
}

struct RawSheet {
    sheet: Sheet,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

fn load_sheet(dir: &Path, sheet: Sheet, filename: &str) -> Option<RawSheet> {
    let path = dir.join(filename);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) => {
            log::warn!("Failed to read {}: {}", path.display(), e);
            return None;
        }
    };
    match fc3_pcx::read_pcx(&bytes) {
        Ok(mut image) => {
            match sheet {
                Sheet::IceCaps => keep_ice_only(&mut image.data),
                Sheet::Territory => territory_to_tint_mask(&mut image.data),
                _ => {}
            }
            Some(RawSheet {
                sheet,
                width: image.width as u32,
                height: image.height as u32,
                rgba: image.data,
            })
        }
        Err(e) => {
            log::warn!("Failed to decode {}: {}", path.display(), e);
            None
        }
    }
}

impl TerrainAtlas {
    /// Create a 1×1 white fallback texture (no terrain textures loaded).
    pub fn fallback(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let (bind_group_layout, bind_group) =
            create_atlas_texture(device, queue, 1, 1, &[255, 255, 255, 255]);
        TerrainAtlas {
            bind_group_layout,
            bind_group,
            layout: AtlasLayout::empty(),
        }
    }

    /// Load the terrain sheets from a Civ3 resource directory and build the atlas.
    /// Missing sheets are skipped; without any base terrain the atlas is the fallback.
    pub fn from_resource_dir(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        resource_dir: &Path,
    ) -> Self {
        let dir = resource_dir.join("Art").join("Terrain");

        let mut raws: Vec<RawSheet> = Vec::new();
        for (index, (filename, _)) in BASE_SHEETS.iter().enumerate() {
            raws.extend(load_sheet(&dir, Sheet::Base(index), filename));
        }
        if raws.is_empty() {
            log::warn!("No terrain PCX files loaded, using fallback");
            return Self::fallback(device, queue);
        }
        for (sheet, filename) in OVERLAY_SHEETS {
            raws.extend(load_sheet(&dir, sheet, filename));
        }

        let sizes: Vec<(Sheet, u32, u32)> =
            raws.iter().map(|r| (r.sheet, r.width, r.height)).collect();
        let layout = AtlasLayout::pack(&sizes, MAX_COLUMN_HEIGHT);
        let limit = device.limits().max_texture_dimension_2d;
        if layout.width > limit || layout.height > limit {
            log::warn!(
                "Terrain atlas of {}x{} exceeds the {} pixel texture limit, using fallback",
                layout.width,
                layout.height,
                limit
            );
            return Self::fallback(device, queue);
        }

        let mut atlas = vec![0u8; (layout.width * layout.height * 4) as usize];
        for raw in &raws {
            let Some(placement) = layout.sheets.get(&raw.sheet) else {
                continue;
            };
            let row_bytes = (raw.width * 4) as usize;
            for (row, src) in raw.rgba.chunks_exact(row_bytes).enumerate() {
                let dst = (((placement.y + row as u32) * layout.width + placement.x) * 4) as usize;
                atlas[dst..dst + row_bytes].copy_from_slice(src);
            }
        }

        log::info!(
            "Built terrain atlas: {}x{} from {} PCX file(s)",
            layout.width,
            layout.height,
            raws.len(),
        );

        let (bind_group_layout, bind_group) =
            create_atlas_texture(device, queue, layout.width, layout.height, &atlas);

        TerrainAtlas {
            bind_group_layout,
            bind_group,
            layout,
        }
    }

    /// Whether any terrain sheets were loaded. Without them the map falls back to
    /// flat-colored tiles.
    pub fn has_terrain(&self) -> bool {
        (0..BASE_SHEETS.len()).any(|index| self.layout.has(Sheet::Base(index)))
    }

    /// Returns atlas UV rect for the base terrain at a junction between 4 tiles, or
    /// all zeros when no sheet covers it.
    ///
    /// `terrains` = [N, W, E, S]: the terrain of the tile at each corner of the sprite.
    pub fn get_junction_rect(&self, terrains: [Terrain; 4]) -> [f32; 4] {
        junction_sprite(terrains, |index| self.layout.has(Sheet::Base(index)))
            .and_then(|(sheet, index)| {
                self.layout
                    .grid_cell(Sheet::Base(sheet), JUNCTION_GRID, index)
            })
            .map_or([0.0; 4], |sprite| sprite.atlas_rect)
    }

    /// Returns atlas UV rect for a fog-of-war junction sprite, or all zeros without
    /// the fog sheet.
    ///
    /// `vis` = [N, W, E, S]: the visibility of the tile at each corner of the
    /// sprite, where 0=Unseen (black), 1=Revealed (gray), 2=Visible (clear).
    pub fn get_fog_rect(&self, vis: [u32; 4]) -> [f32; 4] {
        let index = vis[0] + vis[1] * 3 + vis[2] * 9 + vis[3] * 27;
        self.layout
            .grid_cell(Sheet::Fog, JUNCTION_GRID, index)
            .map_or([0.0; 4], |sprite| sprite.atlas_rect)
    }

    /// The sprite for a hill or mountain tile.
    ///
    /// `mask` has a bit for each edge neighbor that is also raised, which the sprite
    /// runs into instead of sloping down to the ground: NW = 1, NE = 2, SW = 4, SE = 8.
    /// `cover` picks the wooded variant of the sheet.
    pub fn relief_sprite(&self, relief: Relief, cover: Vegetation, mask: u32) -> Option<Sprite> {
        let sheet = relief_sheets(relief, cover)
            .into_iter()
            .flatten()
            .find(|sheet| self.layout.has(*sheet))?;
        self.layout
            .grid_cell(sheet, RELIEF_GRID, mask % (RELIEF_GRID * RELIEF_GRID))
    }

    /// Whether territory borders can be drawn as sprites.
    pub fn has_borders(&self) -> bool {
        self.layout.has(Sheet::Territory)
    }

    /// The territory border along one edge of a tile, as a mask to tint with the
    /// owner's color. `edge` counts NW, NE, SW, SE; `raised` picks the border that
    /// climbs over a ridge instead of lying flat.
    pub fn border_sprite(&self, edge: usize, raised: bool) -> Option<Sprite> {
        self.layout
            .cell(Sheet::Territory, BORDER_CELL, raised as u32, edge as u32)
    }

    /// An ice sprite, the size of a tile. `variant` is any number: it picks one of the
    /// interchangeable sprites of that part.
    pub fn ice_sprite(&self, part: IcePart, variant: u32) -> Option<Sprite> {
        let (col, row) = part.cell(variant);
        self.layout.cell(Sheet::IceCaps, ICE_CELL, col, row)
    }

    /// A forest or jungle sprite for flat land. Each base terrain has its own sheet;
    /// terrains without one use grassland's. `variant` is any number: it picks one of
    /// the interchangeable sprites of that kind.
    pub fn forest_sprite(&self, base: Terrain, kind: ForestKind, variant: u32) -> Option<Sprite> {
        let own = match base {
            Terrain::Plains => Sheet::PlainsForests,
            Terrain::Tundra => Sheet::TundraForests,
            _ => Sheet::GrasslandForests,
        };
        let sheet = if self.layout.has(own) {
            own
        } else {
            Sheet::GrasslandForests
        };
        let (col, row) = kind.cell(variant);
        self.layout.cell(sheet, FOREST_CELL, col, row)
    }
}

/// Create a GPU texture + sampler + bind group for the terrain atlas.
fn create_atlas_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    width: u32,
    height: u32,
    rgba_data: &[u8],
) -> (wgpu::BindGroupLayout, wgpu::BindGroup) {
    let texture_size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };

    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("terrain_atlas"),
        size: texture_size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba_data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * width),
            rows_per_image: Some(height),
        },
        texture_size,
    );

    let texture_view = texture.create_view(&wgpu::TextureViewDescriptor::default());

    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("terrain_sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        mipmap_filter: wgpu::MipmapFilterMode::Nearest,
        ..Default::default()
    });

    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("terrain_atlas_layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    multisampled: false,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });

    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("terrain_atlas_bind_group"),
        layout: &bind_group_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&texture_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
    });

    (bind_group_layout, bind_group)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Terrain::*;

    const ALL_LOADED: fn(usize) -> bool = |_| true;

    fn sheet_named(name: &str) -> usize {
        BASE_SHEETS
            .iter()
            .position(|(filename, _)| *filename == name)
            .unwrap()
    }

    #[test]
    fn test_pack_starts_a_new_column_when_one_is_full() {
        let sizes = [
            (Sheet::Base(0), 1152, 576),
            (Sheet::Hills, 512, 288),
            (Sheet::Fog, 1152, 576),
            (Sheet::Mountains, 512, 352),
        ];
        let layout = AtlasLayout::pack(&sizes, 1200);

        // Widest first: the two 1152-wide sheets fill the first column
        assert_eq!(layout.sheets[&Sheet::Base(0)].y, 0);
        assert_eq!(layout.sheets[&Sheet::Fog].y, 576);
        // Hills (288 tall) do not fit under them, so they start the second column
        assert_eq!(
            layout.sheets[&Sheet::Hills],
            Placement {
                x: 1152,
                y: 0,
                width: 512,
                height: 288
            }
        );
        assert_eq!(layout.sheets[&Sheet::Mountains].y, 288);
        assert_eq!((layout.width, layout.height), (1152 + 512, 1152));
    }

    #[test]
    fn test_relief_sheets_prefer_cover_then_snow_then_bare() {
        assert_eq!(
            relief_sheets(Relief::SnowMountain, Vegetation::None),
            [None, Some(Sheet::MountainsSnow), Some(Sheet::Mountains)]
        );
        assert_eq!(
            relief_sheets(Relief::SnowMountain, Vegetation::Forest),
            [
                Some(Sheet::MountainForests),
                Some(Sheet::MountainsSnow),
                Some(Sheet::Mountains)
            ]
        );
        assert_eq!(
            relief_sheets(Relief::Mountain, Vegetation::Jungle),
            [Some(Sheet::MountainJungles), None, Some(Sheet::Mountains)]
        );
        assert_eq!(
            relief_sheets(Relief::Hill, Vegetation::Forest),
            [Some(Sheet::HillForests), None, Some(Sheet::Hills)]
        );
        assert_eq!(
            relief_sheets(Relief::Hill, Vegetation::None),
            [None, None, Some(Sheet::Hills)]
        );
    }

    #[test]
    fn test_packed_sheets_do_not_overlap() {
        let sizes: Vec<(Sheet, u32, u32)> = (0..6)
            .map(|i| (Sheet::Base(i), 1152, 576))
            .chain([
                (Sheet::Fog, 1152, 576),
                (Sheet::GrasslandForests, 1000, 884),
                (Sheet::PlainsForests, 1000, 884),
                (Sheet::Hills, 512, 288),
                (Sheet::Mountains, 512, 352),
            ])
            .collect();
        let layout = AtlasLayout::pack(&sizes, 2048);

        let placed: Vec<Placement> = layout.sheets.values().copied().collect();
        assert_eq!(placed.len(), sizes.len());
        for (i, a) in placed.iter().enumerate() {
            assert!(a.x + a.width <= layout.width && a.y + a.height <= layout.height);
            assert!(a.y + a.height <= 2048);
            for b in &placed[i + 1..] {
                let apart = a.x + a.width <= b.x
                    || b.x + b.width <= a.x
                    || a.y + a.height <= b.y
                    || b.y + b.height <= a.y;
                assert!(apart, "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn test_cell_is_offset_by_the_sheet_placement() {
        let layout = AtlasLayout::pack(
            &[(Sheet::Base(0), 1152, 576), (Sheet::Hills, 512, 288)],
            576,
        );
        assert_eq!((layout.width, layout.height), (1664, 576));

        // Hill sheets are 4×4: index 6 is column 2, row 1 of 128×72 cells
        let sprite = layout.grid_cell(Sheet::Hills, RELIEF_GRID, 6).unwrap();
        assert_eq!((sprite.width, sprite.height), (128, 72));
        assert_eq!(
            sprite.atlas_rect,
            [
                (1152.0 + 256.0) / 1664.0,
                72.0 / 576.0,
                128.0 / 1664.0,
                72.0 / 576.0
            ]
        );
    }

    #[test]
    fn test_cell_outside_the_sheet_is_none() {
        let layout = AtlasLayout::pack(&[(Sheet::GrasslandForests, 1000, 884)], 4096);
        assert!(layout
            .cell(Sheet::GrasslandForests, FOREST_CELL, 6, 9)
            .is_some());
        assert!(layout
            .cell(Sheet::GrasslandForests, FOREST_CELL, 7, 0)
            .is_none());
        assert!(layout
            .cell(Sheet::GrasslandForests, FOREST_CELL, 0, 10)
            .is_none());
        assert!(layout.cell(Sheet::Hills, (128, 72), 0, 0).is_none());
    }

    #[test]
    fn test_junction_index_weights_corners_n_w_e_s() {
        // xtgc slots: Tundra = 0, Grassland = 1, Coast = 2
        let xtgc = sheet_named("xtgc.pcx");
        assert_eq!(
            junction_sprite([Tundra, Grassland, Coast, Tundra], ALL_LOADED),
            Some((xtgc, 1 * 3 + 2 * 9))
        );
        assert_eq!(
            junction_sprite([Grassland, Tundra, Tundra, Coast], ALL_LOADED),
            Some((xtgc, 1 + 2 * 27))
        );
    }

    #[test]
    fn test_junction_uses_the_sheet_covering_the_most_corners() {
        let (sheet, _) = junction_sprite([Desert, Plains, Coast, Coast], ALL_LOADED).unwrap();
        assert_eq!(sheet, sheet_named("xdpc.pcx"));
    }

    #[test]
    fn test_junction_corner_missing_from_the_sheet_borrows_a_neighbor() {
        // No sheet has ice: the ice corner is drawn as the first terrain that fits
        let with_ice = junction_sprite([Tundra, Ice, Tundra, Tundra], ALL_LOADED);
        let without = junction_sprite([Tundra, Tundra, Tundra, Tundra], ALL_LOADED);
        assert_eq!(with_ice, without);
        assert_eq!(junction_sprite([Ice; 4], ALL_LOADED), None);
    }

    #[test]
    fn test_open_water_junctions_use_the_water_sheet() {
        // wCSO slots: Coast = 0, Ocean = 2
        let water = sheet_named("wCSO.pcx");
        assert_eq!(
            junction_sprite([Ocean; 4], ALL_LOADED),
            Some((water, 2 + 2 * 3 + 2 * 9 + 2 * 27))
        );
        assert_eq!(
            junction_sprite([Coast, Ocean, Coast, Ocean], ALL_LOADED),
            Some((water, 2 * 3 + 2 * 27))
        );
        assert_eq!(junction_sprite([Coast; 4], ALL_LOADED), Some((water, 0)));
    }

    #[test]
    fn test_ocean_touching_land_is_drawn_as_coast() {
        let with_ocean = junction_sprite([Grassland, Ocean, Coast, Ocean], ALL_LOADED);
        let with_coast = junction_sprite([Grassland, Coast, Coast, Coast], ALL_LOADED);
        assert_eq!(with_ocean, with_coast);
        let (sheet, _) = with_ocean.unwrap();
        assert_ne!(sheet, sheet_named("wCSO.pcx"));
    }

    #[test]
    fn test_open_ocean_has_no_sprite_without_the_water_sheet() {
        // The caller falls back to a flat color
        let water = sheet_named("wCSO.pcx");
        assert_eq!(junction_sprite([Ocean; 4], |index| index != water), None);
    }

    #[test]
    fn test_junction_skips_sheets_that_are_not_loaded() {
        let xdgp = sheet_named("xdgp.pcx");
        let (sheet, _) = junction_sprite([Plains; 4], |index| index == xdgp).unwrap();
        assert_eq!(sheet, xdgp);
        assert_eq!(junction_sprite([Plains; 4], |_| false), None);
    }

    #[test]
    fn test_forest_variants_cycle_through_both_rows_of_their_group() {
        // Small forests: rows 6 and 7, five sprites each
        assert_eq!(ForestKind::SmallForest.cell(0), (0, 6));
        assert_eq!(ForestKind::SmallForest.cell(4), (4, 6));
        assert_eq!(ForestKind::SmallForest.cell(7), (2, 7));
        assert_eq!(ForestKind::SmallForest.cell(10), (0, 6));
        // Large jungle: rows 0 and 1, four each; pines: rows 8 and 9, six each
        assert_eq!(ForestKind::LargeJungle.cell(7), (3, 1));
        assert_eq!(ForestKind::Pine.cell(11), (5, 9));
    }

    #[test]
    fn test_ice_parts_use_their_rows_of_the_sheet() {
        assert_eq!(IcePart::Solid.cell(3), (3, 0));
        assert_eq!(IcePart::Solid.cell(8), (0, 2));
        assert_eq!(IcePart::Solid.cell(16), (0, 0));
        assert_eq!(IcePart::BehindEdge.cell(9), (1, 1));
        assert_eq!(IcePart::FrontEdge.cell(7), (7, 3));

        let layout = AtlasLayout::pack(&[(Sheet::IceCaps, 1024, 256)], 4096);
        let (col, row) = IcePart::FrontEdge.cell(7);
        assert!(layout.cell(Sheet::IceCaps, ICE_CELL, col, row).is_some());
    }

    #[test]
    fn test_water_around_the_ice_is_made_transparent() {
        // Ice white, water teal, and an already transparent key pixel
        let mut rgba = [233, 246, 245, 255, 63, 158, 134, 255, 255, 0, 255, 0];
        keep_ice_only(&mut rgba);
        assert_eq!(rgba, [233, 246, 245, 255, 63, 158, 134, 0, 255, 0, 255, 0]);
    }

    #[test]
    fn test_territory_mask_keeps_dashes_and_band_and_drops_the_rest() {
        let mut rgba = [
            236, 255, 0, 255, // dash middle
            255, 0, 0, 255, // dash outline
            255, 163, 255, 255, // band, inner
            255, 218, 255, 255, // band, outer
            177, 177, 177, 255, // guide tile
            128, 0, 128, 0, // background
        ];
        territory_to_tint_mask(&mut rgba);
        let pixels: Vec<&[u8]> = rgba.chunks_exact(4).collect();
        assert_eq!(pixels[0], [255, 255, 255, 255]);
        assert_eq!(pixels[1][3], 255);
        assert!(pixels[1][0] < 255 && pixels[1][0] > 128);
        assert_eq!(pixels[2], [255, 255, 255, 92]);
        assert_eq!(pixels[3], [255, 255, 255, 37]);
        assert_eq!(pixels[4], [0, 0, 0, 0]);
        assert_eq!(pixels[5], [0, 0, 0, 0]);
    }

    #[test]
    fn test_srgb_byte_encodes_linear_brightness() {
        assert_eq!(srgb_byte(0.0), 0);
        assert_eq!(srgb_byte(1.0), 255);
        // Linear 0.6 is well above the halfway byte
        assert_eq!(srgb_byte(0.6), 203);
    }

    #[test]
    fn test_border_sheet_has_a_row_per_edge_and_a_column_per_shape() {
        let layout = AtlasLayout::pack(&[(Sheet::Territory, 256, 288)], 4096);
        let cell = |col, row| layout.cell(Sheet::Territory, BORDER_CELL, col, row);
        assert_eq!(cell(1, 3).map(|s| (s.width, s.height)), Some((128, 72)));
        assert_eq!(cell(1, 3).unwrap().atlas_rect, [0.5, 0.75, 0.5, 0.25]);
        assert!(cell(2, 0).is_none());
        assert!(cell(0, 4).is_none());
    }

    #[test]
    fn test_every_forest_variant_is_on_the_sheet() {
        let layout = AtlasLayout::pack(&[(Sheet::GrasslandForests, 1000, 884)], 4096);
        for kind in [
            ForestKind::LargeJungle,
            ForestKind::SmallJungle,
            ForestKind::LargeForest,
            ForestKind::SmallForest,
            ForestKind::Pine,
        ] {
            for variant in 0..12 {
                let (col, row) = kind.cell(variant);
                assert!(
                    layout
                        .cell(Sheet::GrasslandForests, FOREST_CELL, col, row)
                        .is_some(),
                    "{kind:?} variant {variant}"
                );
            }
        }
    }
}
