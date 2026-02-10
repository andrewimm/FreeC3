use std::any::{Any, TypeId};
use std::collections::HashMap;

use winit::keyboard::KeyCode;

use crate::instances::UITexturedRectInstance;
use crate::ui_layer::{Rect, RectElement, TextElement};

// ── 9-Slice Registry ─────────────────────────────────────────────────

/// Describes a single 9-slice image within an atlas.
pub struct NineSliceImage {
    /// Normalized UV rect in atlas: (u, v, w, h)
    pub uv_rect: (f32, f32, f32, f32),
    /// Pixel dimensions of the source image.
    pub pixel_width: u32,
    pub pixel_height: u32,
}

/// Identifier for a registered 9-slice image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NineSliceId(pub usize);

pub struct NineSliceRegistry {
    pub images: Vec<NineSliceImage>,
}

impl NineSliceRegistry {
    pub fn new() -> Self {
        NineSliceRegistry { images: Vec::new() }
    }

    pub fn register(&mut self, image: NineSliceImage) -> NineSliceId {
        let id = NineSliceId(self.images.len());
        self.images.push(image);
        id
    }

    pub fn get(&self, id: NineSliceId) -> Option<&NineSliceImage> {
        self.images.get(id.0)
    }
}

// ── Element Tree ─────────────────────────────────────────────────────

/// Background style for a Box element.
pub enum Background {
    None,
    Color([f32; 4]),
    NineSlice { image_id: NineSliceId, border: f32 },
}

/// Style for a Box element.
pub struct BoxStyle {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub background: Background,
}

/// An element in the UI tree.
pub enum Element {
    Box {
        style: BoxStyle,
        children: Vec<Element>,
    },
    Text {
        text: String,
        x: f32,
        y: f32,
        font_size: f32,
        max_width: f32,
        color: [u8; 3],
    },
}

// ── State Store ──────────────────────────────────────────────────────

type ComponentPath = Vec<(TypeId, usize)>;

/// Stores component state keyed by tree position.
pub struct StateStore {
    states: HashMap<ComponentPath, Box<dyn Any>>,
}

impl StateStore {
    pub fn new() -> Self {
        StateStore {
            states: HashMap::new(),
        }
    }

    fn get_or_default<S: Default + 'static>(&mut self, path: &ComponentPath) -> S {
        match self.states.remove(path) {
            Some(boxed) => match boxed.downcast::<S>() {
                Ok(s) => *s,
                Err(_) => S::default(),
            },
            None => S::default(),
        }
    }

    fn put<S: 'static>(&mut self, path: ComponentPath, state: S) {
        self.states.insert(path, Box::new(state));
    }
}

// ── BuildCtx ─────────────────────────────────────────────────────────

/// Context passed to Component::build(), tracks tree position and input.
pub struct BuildCtx<'a> {
    path: ComponentPath,
    sibling_counters: Vec<HashMap<TypeId, usize>>,
    pub state_store: &'a mut StateStore,
    pub mouse_pos: (f32, f32),
    pub mouse_clicked: bool,
    pub key_pressed: Option<KeyCode>,
    pub scroll_delta: f32,
    pub screen_width: f32,
    pub screen_height: f32,
}

impl<'a> BuildCtx<'a> {
    pub fn new(
        state_store: &'a mut StateStore,
        mouse_pos: (f32, f32),
        mouse_clicked: bool,
        key_pressed: Option<KeyCode>,
        scroll_delta: f32,
        screen_width: f32,
        screen_height: f32,
    ) -> Self {
        BuildCtx {
            path: Vec::new(),
            sibling_counters: vec![HashMap::new()],
            state_store,
            mouse_pos,
            mouse_clicked,
            key_pressed,
            scroll_delta,
            screen_width,
            screen_height,
        }
    }

    /// Hit-test: is the mouse within the given screen-space rectangle?
    pub fn is_hovered_rect(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        let (mx, my) = self.mouse_pos;
        mx >= x && mx < x + w && my >= y && my < y + h
    }

    /// Click-test: was the mouse clicked within the given screen-space rectangle?
    pub fn is_clicked_rect(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        self.mouse_clicked && self.is_hovered_rect(x, y, w, h)
    }

    /// Build a child component, managing path and state automatically.
    pub fn component<C: Component>(&mut self, props: &C::Props) -> (Element, Option<C::Action>) {
        let type_id = TypeId::of::<C>();

        // Assign sibling index
        let counter = self
            .sibling_counters
            .last_mut()
            .expect("sibling counter stack empty");
        let sibling_idx = *counter.entry(type_id).or_insert(0);
        *counter.get_mut(&type_id).unwrap() += 1;

        // Push path
        self.path.push((type_id, sibling_idx));
        self.sibling_counters.push(HashMap::new());

        // Get or create state
        let mut state: C::State = self.state_store.get_or_default(&self.path);

        // Build
        let result = C::build(props, &mut state, self);

        // Store state back
        let path_clone = self.path.clone();
        self.state_store.put(path_clone, state);

        // Pop path
        self.sibling_counters.pop();
        self.path.pop();

        result
    }
}

// ── Component Trait ──────────────────────────────────────────────────

pub trait Component: 'static {
    type Props;
    type State: Default + 'static;
    type Action;

    fn build(
        props: &Self::Props,
        state: &mut Self::State,
        ctx: &mut BuildCtx,
    ) -> (Element, Option<Self::Action>);
}

// ── Flatten ──────────────────────────────────────────────────────────

/// Flattened render output from the element tree.
pub struct FlattenedUI {
    pub rects: Vec<RectElement>,
    pub texts: Vec<TextElement>,
    pub textured_rects: Vec<UITexturedRectInstance>,
}

impl FlattenedUI {
    pub fn new() -> Self {
        FlattenedUI {
            rects: Vec::new(),
            texts: Vec::new(),
            textured_rects: Vec::new(),
        }
    }
}

/// Walk the element tree and emit render primitives.
pub fn flatten(
    element: &Element,
    parent_x: f32,
    parent_y: f32,
    vp: [f32; 2],
    registry: &NineSliceRegistry,
    out: &mut FlattenedUI,
) {
    match element {
        Element::Box { style, children } => {
            let abs_x = parent_x + style.x;
            let abs_y = parent_y + style.y;

            match &style.background {
                Background::None => {}
                Background::Color(color) => {
                    out.rects.push(RectElement {
                        rect: Rect {
                            x: abs_x,
                            y: abs_y,
                            w: style.width,
                            h: style.height,
                        },
                        color: *color,
                    });
                }
                Background::NineSlice { image_id, border } => {
                    emit_nine_slice(
                        registry,
                        *image_id,
                        abs_x,
                        abs_y,
                        style.width,
                        style.height,
                        *border,
                        vp,
                        out,
                    );
                }
            }

            for child in children {
                flatten(child, abs_x, abs_y, vp, registry, out);
            }
        }
        Element::Text {
            text,
            x,
            y,
            font_size,
            max_width,
            color,
        } => {
            out.texts.push(TextElement {
                text: text.clone(),
                x: parent_x + x,
                y: parent_y + y,
                font_size: *font_size,
                line_height: *font_size + 4.0,
                max_width: *max_width,
                color: *color,
            });
        }
    }
}

/// Emit 9 textured quads for a 9-slice panel.
#[allow(clippy::too_many_arguments)]
fn emit_nine_slice(
    registry: &NineSliceRegistry,
    image_id: NineSliceId,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    border: f32,
    vp: [f32; 2],
    out: &mut FlattenedUI,
) {
    let image = match registry.get(image_id) {
        Some(img) => img,
        None => return,
    };

    let (uv_x, uv_y, uv_w, uv_h) = image.uv_rect;
    let pw = image.pixel_width as f32;
    let ph = image.pixel_height as f32;

    // Border in UV space
    let bu = border / pw * uv_w;
    let bv = border / ph * uv_h;

    // Clamp border to half the destination size
    let bx = border.min(w / 2.0);
    let by = border.min(h / 2.0);

    // Source UV regions:
    //   left col:   uv_x .. uv_x + bu
    //   center col: uv_x + bu .. uv_x + uv_w - bu
    //   right col:  uv_x + uv_w - bu .. uv_x + uv_w
    //   top row:    uv_y .. uv_y + bv
    //   center row: uv_y + bv .. uv_y + uv_h - bv
    //   bottom row: uv_y + uv_h - bv .. uv_y + uv_h

    let col_uv = [uv_x, uv_x + bu, uv_x + uv_w - bu];
    let col_uv_w = [bu, uv_w - 2.0 * bu, bu];
    let row_uv = [uv_y, uv_y + bv, uv_y + uv_h - bv];
    let row_uv_h = [bv, uv_h - 2.0 * bv, bv];

    // Destination screen regions
    let col_x = [x, x + bx, x + w - bx];
    let col_w = [bx, w - 2.0 * bx, bx];
    let row_y = [y, y + by, y + h - by];
    let row_h = [by, h - 2.0 * by, by];

    for r in 0..3 {
        for c in 0..3 {
            let dw = col_w[c];
            let dh = row_h[r];
            if dw <= 0.0 || dh <= 0.0 {
                continue;
            }
            out.textured_rects.push(UITexturedRectInstance {
                rect: [col_x[c], row_y[r], dw, dh],
                atlas_rect: [col_uv[c], row_uv[r], col_uv_w[c], row_uv_h[r]],
                viewport: vp,
            });
        }
    }
}
