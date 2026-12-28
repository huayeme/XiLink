use egui::emath::GuiRounding as _;
use egui::{Color32, ColorImage, Id, Painter, Pos2, Rect, TextureHandle, TextureOptions, Vec2};
use resvg::{tiny_skia, usvg};

macro_rules! svg_icons {
    ($($icon:ident => $asset:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub enum Icon {
            Original(&'static str),
            $($icon,)+
        }

        impl Icon {
            fn svg(self) -> &'static str {
                match self {
                    Self::Original(svg) => svg,
                    $(Self::$icon => include_str!(concat!("assets/", $asset)),)+
                }
            }
        }
    };
}

svg_icons! {
    Sliders => "mingcute/settings-horizontal.svg",
    Wave => "mingcute/audio-waveform.svg",
    Send => "mingcute/send-plane.svg",
    Refresh => "mingcute/refresh-2.svg",
    Down => "mingcute/arrow-down.svg",
    Up => "mingcute/arrow-up.svg",
    Trash => "mingcute/delete.svg",
    Chart => "mingcute/chart-vertical.svg",
    Copy => "mingcute/copy.svg",
    Pause => "mingcute/pause.svg",
    Play => "mingcute/play.svg",
    Close => "mingcute/close.svg",
    Maximize => "mingcute/add.svg",
    RestoreWindow => "mingcute/fullscreen-exit-2.svg",
    Minimize => "mingcute/minimize.svg",
    Settings => "mingcute/settings-3.svg",
    Clock => "clock.svg",
    Cpu => "cpu.svg",
    Memory => "memory.svg",
    Info => "info.svg",
    Download => "download.svg",
    Filter => "filter.svg",
    ChevronRight => "chevron-right.svg",
    Plus => "mingcute/add.svg",
    Edit => "mingcute/edit-2.svg",
    ChevronDown => "mingcute/down-small.svg",
    ChevronUp => "mingcute/up-small.svg",
    Success => "mingcute/check-circle.svg",
    Warning => "mingcute/alert.svg",
}

#[derive(Clone)]
struct IconTexture {
    handle: TextureHandle,
    ink_center_y: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Placement {
    Rounded,
    Caption,
    Label,
}

impl Icon {
    pub fn paint(self, painter: &Painter, center: Pos2, size: f32, color: Color32) {
        self.paint_svg(painter, center, size, color, Placement::Rounded);
    }

    pub fn paint_on_pixel_center(self, painter: &Painter, center: Pos2, size: f32, color: Color32) {
        self.paint_svg(painter, center, size, color, Placement::Caption);
    }

    pub fn paint_for_label(self, painter: &Painter, center: Pos2, size: f32, color: Color32) {
        self.paint_svg(painter, center, size, color, Placement::Label);
    }

    fn paint_svg(
        self,
        painter: &Painter,
        center: Pos2,
        size: f32,
        color: Color32,
        placement: Placement,
    ) {
        let scale = painter.pixels_per_point();
        let pixels = (size * scale).round().clamp(1.0, 256.0) as u32;
        let pixel_centered = placement == Placement::Caption;
        let canvas = if pixel_centered { pixels | 1 } else { pixels };
        let ctx = painter.ctx();
        let id = Id::unique(("svg-icon", self, pixels, pixel_centered));
        let texture = ctx.data(|data| data.get_temp::<IconTexture>(id));
        let texture = texture.unwrap_or_else(|| {
            let image = self.rasterize(pixels, canvas, pixel_centered);
            let ink_center_y = ink_center_y(&image);
            let texture = IconTexture {
                handle: ctx.load_texture(format!("icon-{id:?}"), image, TextureOptions::LINEAR),
                ink_center_y,
            };
            ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
            texture
        });
        let size = Vec2::splat(canvas as f32 / scale);
        let rect = if placement == Placement::Label {
            let x = (center.x - size.x * 0.5).round_to_pixels(scale);
            let y = center.y - texture.ink_center_y / scale;
            Rect::from_min_size(Pos2::new(x, y), size)
        } else {
            Rect::from_center_size(center, size).round_to_pixels(scale)
        };
        painter.image(
            texture.handle.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            color,
        );
    }

    fn rasterize(self, pixels: u32, canvas: u32, pixel_centered: bool) -> ColorImage {
        let tree = usvg::Tree::from_str(
            self.svg(),
            &usvg::Options::default(),
            &usvg::Resolvers::default(),
        )
        .expect("embedded SVG must be valid");
        let sampling = if pixel_centered && !matches!(self, Self::Original(_)) {
            4
        } else {
            1
        };
        let scale = (pixels * sampling) as f32 / tree.size().width();
        let inset = ((canvas - pixels) * sampling) as f32 * 0.5;
        let raster_width = canvas * sampling;
        let mut pixmap =
            tiny_skia::Pixmap::new(raster_width, raster_width).expect("bounded icon dimensions");
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale).post_translate(inset, inset),
            &mut pixmap.as_mut(),
        );
        let size = [canvas as usize; 2];

        if matches!(self, Self::Original(_)) {
            ColorImage::from_rgba_premultiplied(size, pixmap.data())
        } else if sampling > 1 {
            let width = raster_width as usize;
            let sampling = sampling as usize;
            let area = (sampling * sampling) as u32;
            let raster = pixmap.pixels();
            let mut mask = Vec::with_capacity(size[0] * size[1]);
            for y in 0..size[1] {
                for x in 0..size[0] {
                    let mut coverage = 0u32;
                    for sample_y in y * sampling..(y + 1) * sampling {
                        let start = sample_y * width + x * sampling;
                        coverage += raster[start..start + sampling]
                            .iter()
                            .map(|pixel| u32::from(pixel.alpha()))
                            .sum::<u32>();
                    }
                    mask.push(Color32::from_white_alpha(
                        ((coverage + area / 2) / area) as u8,
                    ));
                }
            }
            ColorImage::new(size, mask)
        } else {
            let mask = pixmap
                .pixels()
                .iter()
                .map(|pixel| Color32::from_white_alpha(pixel.alpha()))
                .collect();
            ColorImage::new(size, mask)
        }
    }
}

fn ink_center_y(image: &ColorImage) -> f32 {
    let mut rows = image
        .pixels()
        .chunks_exact(image.resolution()[0])
        .enumerate()
        .filter(|(_, row)| row.iter().any(|pixel| pixel.a() > 24));
    if let Some((first, _)) = rows.next() {
        let last = rows.next_back().map_or(first, |(index, _)| index);
        (first + last + 1) as f32 * 0.5
    } else {
        image.resolution()[1] as f32 * 0.5
    }
}
