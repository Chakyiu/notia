use std::{fs, io::Cursor, path::Path};

use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use image::{DynamicImage, ImageFormat as RasterFormat, Rgba, RgbaImage};

pub(crate) type NormalizedPoint = (f32, f32);
pub(crate) type Ink = [u8; 3];

pub(crate) const RED: Ink = [229, 57, 53];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tool {
    Pen,
    Rectangle,
    Circle,
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Shape {
    Pen {
        points: Vec<NormalizedPoint>,
        color: Ink,
    },
    Rectangle {
        start: NormalizedPoint,
        end: NormalizedPoint,
        color: Ink,
    },
    Circle {
        start: NormalizedPoint,
        end: NormalizedPoint,
        color: Ink,
    },
    Text {
        at: NormalizedPoint,
        text: String,
        color: Ink,
    },
}

impl Shape {
    pub(crate) fn start(tool: Tool, at: NormalizedPoint, color: Ink) -> Self {
        match tool {
            Tool::Pen => Self::Pen {
                points: vec![at],
                color,
            },
            Tool::Rectangle => Self::Rectangle {
                start: at,
                end: at,
                color,
            },
            Tool::Circle => Self::Circle {
                start: at,
                end: at,
                color,
            },
            Tool::Text => Self::Text {
                at,
                text: String::new(),
                color,
            },
        }
    }

    pub(crate) fn text(at: NormalizedPoint, text: String, color: Ink) -> Self {
        Self::Text { at, text, color }
    }

    pub(crate) fn update(&mut self, at: NormalizedPoint) {
        match self {
            Self::Pen { points, .. } => {
                if points.last() != Some(&at) {
                    points.push(at);
                }
            }
            Self::Rectangle { end, .. } | Self::Circle { end, .. } => *end = at,
            Self::Text { .. } => {}
        }
    }
}

/// Burns the vector annotations into the image file. Raster formats keep
/// their original encoding; the image crate rejects formats it cannot write.
pub(crate) fn annotate_file(path: &Path, shapes: &[Shape]) -> anyhow::Result<()> {
    if shapes.is_empty() {
        return Ok(());
    }
    let format = RasterFormat::from_path(path)?;
    let mut image = image::open(path)?.to_rgba8();
    draw_shapes(&mut image, shapes)?;
    let mut encoded = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image).write_to(&mut encoded, format)?;
    fs::write(path, encoded.into_inner())?;
    Ok(())
}

pub(crate) fn draw_shapes(image: &mut RgbaImage, shapes: &[Shape]) -> anyhow::Result<()> {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Ok(());
    }
    let stroke = ((width.min(height) as f32) * 0.006).clamp(3., 18.);
    let font_size = ((width.min(height) as f32) * 0.04).clamp(14., 72.);
    let mut font = None;
    for shape in shapes {
        match shape {
            Shape::Pen { points, color } => {
                if points.len() == 1 {
                    let at = pixel(points[0], width, height);
                    draw_line(image, at, at, stroke, *color);
                } else {
                    for pair in points.windows(2) {
                        draw_line(
                            image,
                            pixel(pair[0], width, height),
                            pixel(pair[1], width, height),
                            stroke,
                            *color,
                        );
                    }
                }
            }
            Shape::Rectangle { start, end, color } => {
                let (x0, y0) = pixel(*start, width, height);
                let (x1, y1) = pixel(*end, width, height);
                let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
                for ix in 0..4 {
                    draw_line(image, corners[ix], corners[(ix + 1) % 4], stroke, *color);
                }
            }
            Shape::Circle { start, end, color } => {
                let (x0, y0) = pixel(*start, width, height);
                let (x1, y1) = pixel(*end, width, height);
                let cx = (x0 + x1) / 2.;
                let cy = (y0 + y1) / 2.;
                let rx = (x1 - x0).abs() / 2.;
                let ry = (y1 - y0).abs() / 2.;
                let mut previous = (cx + rx, cy);
                for step in 1..=96 {
                    let angle = step as f32 / 96. * std::f32::consts::TAU;
                    let next = (cx + rx * angle.cos(), cy + ry * angle.sin());
                    draw_line(image, previous, next, stroke, *color);
                    previous = next;
                }
            }
            Shape::Text { at, text, color } => {
                if text.trim().is_empty() {
                    continue;
                }
                if font.is_none() {
                    font = Some(load_font()?);
                }
                let at = pixel(*at, width, height);
                draw_text(
                    image,
                    font.as_ref().expect("font loaded"),
                    at,
                    text,
                    font_size,
                    *color,
                );
            }
        }
    }
    Ok(())
}

fn load_font() -> anyhow::Result<FontVec> {
    const CANDIDATES: &[&str] = &[
        "C:/Windows/Fonts/segoeui.ttf",
        "C:/Windows/Fonts/arial.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/System/Library/Fonts/Helvetica.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/dejavu/DejaVuSans.ttf",
    ];
    for path in CANDIDATES {
        if let Ok(bytes) = fs::read(path)
            && let Ok(font) = FontVec::try_from_vec(bytes)
        {
            return Ok(font);
        }
    }
    anyhow::bail!("no usable system font found for text annotations")
}

fn draw_text(
    image: &mut RgbaImage,
    font: &FontVec,
    at: (f32, f32),
    text: &str,
    size: f32,
    color: Ink,
) {
    let scale = PxScale::from(size);
    let scaled = font.as_scaled(scale);
    let baseline = at.1 + scaled.ascent();
    let mut x = at.0;
    let mut previous = None;
    for ch in text.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(previous) = previous {
            x += scaled.kern(previous, id);
        }
        let glyph = id.with_scale_and_position(scale, point(x, baseline));
        x += scaled.h_advance(id);
        previous = Some(id);
        let Some(outlined) = font.outline_glyph(glyph) else {
            continue;
        };
        let bounds = outlined.px_bounds();
        outlined.draw(|gx, gy, coverage| {
            if coverage <= 0. {
                return;
            }
            let x = bounds.min.x as i32 + gx as i32;
            let y = bounds.min.y as i32 + gy as i32;
            if x >= 0 && y >= 0 && x < image.width() as i32 && y < image.height() as i32 {
                blend_pixel(image, x as u32, y as u32, color, coverage);
            }
        });
    }
}

fn blend_pixel(image: &mut RgbaImage, x: u32, y: u32, color: Ink, alpha: f32) {
    let pixel = image.get_pixel_mut(x, y);
    for channel in 0..3 {
        let foreground = color[channel] as f32;
        let background = pixel[channel] as f32;
        pixel[channel] = (foreground * alpha + background * (1. - alpha)).round() as u8;
    }
    pixel[3] = 255;
}

fn pixel(at: NormalizedPoint, width: u32, height: u32) -> (f32, f32) {
    (
        at.0.clamp(0., 1.) * width.saturating_sub(1) as f32,
        at.1.clamp(0., 1.) * height.saturating_sub(1) as f32,
    )
}

fn draw_line(image: &mut RgbaImage, from: (f32, f32), to: (f32, f32), width: f32, color: Ink) {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let steps = dx.abs().max(dy.abs()).ceil().max(1.) as u32;
    for step in 0..=steps {
        let t = step as f32 / steps as f32;
        draw_disc(image, from.0 + dx * t, from.1 + dy * t, width / 2., color);
    }
}

fn draw_disc(image: &mut RgbaImage, cx: f32, cy: f32, radius: f32, color: Ink) {
    let ink = Rgba([color[0], color[1], color[2], 255]);
    let left = (cx - radius).floor().max(0.) as u32;
    let right = (cx + radius)
        .ceil()
        .min(image.width().saturating_sub(1) as f32) as u32;
    let top = (cy - radius).floor().max(0.) as u32;
    let bottom = (cy + radius)
        .ceil()
        .min(image.height().saturating_sub(1) as f32) as u32;
    let radius2 = radius * radius;
    for y in top..=bottom {
        for x in left..=right {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            if dx * dx + dy * dy <= radius2 {
                image.put_pixel(x, y, ink);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ink_pixels(image: &RgbaImage, color: Ink) -> usize {
        image.pixels().filter(|pixel| pixel.0[..3] == color).count()
    }

    #[test]
    fn draws_pen_boxes_and_circles_in_their_colors() {
        let mut image = RgbaImage::from_pixel(40, 40, Rgba([255, 255, 255, 255]));
        draw_shapes(
            &mut image,
            &[
                Shape::Pen {
                    points: vec![(0.1, 0.1), (0.3, 0.3)],
                    color: RED,
                },
                Shape::Rectangle {
                    start: (0.5, 0.1),
                    end: (0.9, 0.4),
                    color: [30, 100, 220],
                },
                Shape::Circle {
                    start: (0.2, 0.5),
                    end: (0.8, 0.9),
                    color: [20, 150, 70],
                },
            ],
        )
        .unwrap();
        assert!(ink_pixels(&image, RED) > 20);
        assert!(ink_pixels(&image, [30, 100, 220]) > 20);
        assert!(ink_pixels(&image, [20, 150, 70]) > 20);
    }

    #[test]
    fn a_single_pen_click_draws_a_dot() {
        let mut image = RgbaImage::from_pixel(20, 20, Rgba([255, 255, 255, 255]));
        draw_shapes(
            &mut image,
            &[Shape::Pen {
                points: vec![(0.5, 0.5)],
                color: RED,
            }],
        )
        .unwrap();
        assert!(ink_pixels(&image, RED) > 0);
    }

    #[test]
    fn annotate_file_burns_shapes_into_a_png() {
        let path = std::env::temp_dir().join(format!(
            "notia-annotate-{}-{}.png",
            std::process::id(),
            line!()
        ));
        RgbaImage::from_pixel(30, 30, Rgba([255, 255, 255, 255]))
            .save(&path)
            .unwrap();
        annotate_file(
            &path,
            &[Shape::Rectangle {
                start: (0.2, 0.2),
                end: (0.8, 0.8),
                color: RED,
            }],
        )
        .unwrap();
        let saved = image::open(&path).unwrap().to_rgba8();
        assert!(ink_pixels(&saved, RED) > 0);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn draws_text_when_a_system_font_is_available() {
        if load_font().is_err() {
            return;
        }
        let mut image = RgbaImage::from_pixel(120, 50, Rgba([255, 255, 255, 255]));
        draw_shapes(
            &mut image,
            &[Shape::Text {
                at: (0.05, 0.05),
                text: "Hi".into(),
                color: [20, 20, 20],
            }],
        )
        .unwrap();
        assert!(image.pixels().any(|pixel| pixel.0[..3] != [255, 255, 255]));
    }
}
