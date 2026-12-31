//! On-screen text: labels are described per frame, and shaped only when they change.

use glyphon::cosmic_text::Align;
use glyphon::{
    Attrs, Buffer as TextBuffer, Cache as GlyphonCache, Color as TextColor, Family, FontSystem,
    Metrics, Resolution, Shaping, SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer,
    Viewport,
};

use crate::renderer::Renderer;
use crate::ui_layer::TextElement;

/// The part of a label that decides its glyph layout.
#[derive(Clone, PartialEq)]
struct TextShape {
    text: String,
    font_size: f32,
    line_height: f32,
    size: [f32; 2],
    align: Option<Align>,
}

/// A line of text at a position on screen.
pub struct Label {
    shape: TextShape,
    left: f32,
    top: f32,
    color: [u8; 3],
    /// Glyphs are cut off below this screen row; the bottom of the window if None.
    clip_bottom: Option<f32>,
}

impl Label {
    /// `metrics` is (font size, line height); `size` is the box the text is laid out in.
    pub fn new(
        text: impl Into<String>,
        metrics: (f32, f32),
        size: [f32; 2],
        [left, top]: [f32; 2],
        color: [u8; 3],
    ) -> Self {
        Label {
            shape: TextShape {
                text: text.into(),
                font_size: metrics.0,
                line_height: metrics.1,
                size,
                align: None,
            },
            left,
            top,
            color,
            clip_bottom: None,
        }
    }

    pub fn align(mut self, align: Align) -> Self {
        self.shape.align = Some(align);
        self
    }

    pub fn clip_bottom(mut self, bottom: f32) -> Self {
        self.clip_bottom = Some(bottom);
        self
    }
}

impl From<TextElement> for Label {
    fn from(element: TextElement) -> Self {
        Label::new(
            element.text,
            (element.font_size, element.line_height),
            [element.max_width, element.line_height + 4.0],
            [element.x, element.y],
            element.color,
        )
    }
}

/// Which of the two texts of a frame: that of the screen, or that of the popups, dialogs
/// and debug console, whose backgrounds cover the screen's text.
#[derive(Clone, Copy)]
pub enum TextLayer {
    Base,
    Modal,
}

struct LayerText {
    renderer: TextRenderer,
    /// The previous frame's labels, by position in the list. Most stay the same from one
    /// frame to the next.
    shaped: Vec<(TextShape, TextBuffer)>,
}

pub struct TextState {
    font_system: FontSystem,
    swash_cache: SwashCache,
    atlas: TextAtlas,
    viewport: Viewport,
    ui_font_family: Option<String>,
    /// By `TextLayer`.
    layers: [LayerText; 2],
}

impl TextState {
    pub fn new(
        renderer: &Renderer,
        font_system: FontSystem,
        ui_font_family: Option<String>,
    ) -> Self {
        let cache = GlyphonCache::new(&renderer.device);
        let mut atlas = TextAtlas::new(
            &renderer.device,
            &renderer.queue,
            &cache,
            renderer.config.format,
        );
        let viewport = Viewport::new(&renderer.device, &cache);
        let layers = [TextLayer::Base, TextLayer::Modal].map(|_| LayerText {
            renderer: TextRenderer::new(
                &mut atlas,
                &renderer.device,
                wgpu::MultisampleState::default(),
                None,
            ),
            shaped: Vec::new(),
        });
        TextState {
            font_system,
            swash_cache: SwashCache::new(),
            atlas,
            viewport,
            ui_font_family,
            layers,
        }
    }

    /// Prepare the labels of both layers for drawing.
    pub fn prepare(&mut self, renderer: &Renderer, base: &[Label], modal: &[Label]) {
        let width = renderer.config.width;
        let height = renderer.config.height;
        self.viewport
            .update(&renderer.queue, Resolution { width, height });

        self.prepare_layer(renderer, TextLayer::Base, base);
        self.prepare_layer(renderer, TextLayer::Modal, modal);
    }

    fn prepare_layer(&mut self, renderer: &Renderer, layer: TextLayer, labels: &[Label]) {
        let width = renderer.config.width;
        let height = renderer.config.height;
        let mut shaped = std::mem::take(&mut self.layers[layer as usize].shaped);
        shaped.truncate(labels.len());
        for (i, label) in labels.iter().enumerate() {
            match shaped.get(i) {
                Some((shape, _)) if *shape == label.shape => {}
                Some(_) => shaped[i] = self.shape(&label.shape),
                None => shaped.push(self.shape(&label.shape)),
            }
        }

        let areas = labels.iter().zip(&shaped).map(|(label, (_, buffer))| {
            let [r, g, b] = label.color;
            TextArea {
                buffer,
                left: label.left,
                top: label.top,
                scale: 1.0,
                bounds: TextBounds {
                    left: 0,
                    top: 0,
                    right: width as i32,
                    bottom: label.clip_bottom.map_or(height as i32, |y| y as i32),
                },
                default_color: TextColor::rgb(r, g, b),
                custom_glyphs: &[],
            }
        });
        let layer = &mut self.layers[layer as usize];
        let _ = layer.renderer.prepare(
            &renderer.device,
            &renderer.queue,
            &mut self.font_system,
            &mut self.atlas,
            &self.viewport,
            areas,
            &mut self.swash_cache,
        );
        layer.shaped = shaped;
    }

    fn shape(&mut self, shape: &TextShape) -> (TextShape, TextBuffer) {
        let family = match &self.ui_font_family {
            Some(name) => Family::Name(name),
            None => Family::Monospace,
        };
        let font_system = &mut self.font_system;
        let metrics = Metrics::new(shape.font_size, shape.line_height);
        let mut buffer = TextBuffer::new(font_system, metrics);
        let [width, height] = shape.size;
        buffer.set_size(font_system, Some(width), Some(height));
        buffer.set_text(
            font_system,
            &shape.text,
            &Attrs::new().family(family),
            Shaping::Basic,
            shape.align,
        );
        buffer.shape_until_scroll(font_system, false);
        (shape.clone(), buffer)
    }

    /// Draw the prepared labels of a layer.
    pub fn draw(&self, layer: TextLayer, pass: &mut wgpu::RenderPass) {
        let renderer = &self.layers[layer as usize].renderer;
        let _ = renderer.render(&self.atlas, &self.viewport, pass);
    }
}
