use std::{fs, io::Cursor, path::Path};

use image::{DynamicImage, ImageFormat as RasterFormat, Rgba, RgbaImage};

pub(crate) type NormalizedPoint = (f32, f32);

const INK: Rgba<u8> = Rgba([229, 57, 53, 255]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tool {
    Pen,
    Rectangle,
    Circle,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Shape {
    Pen(Vec<NormalizedPoint>),
    Rectangle {
        start: NormalizedPoint,
        end: NormalizedPoint,
    },
    Circle {
        start: NormalizedPoint,
        end: NormalizedPoint,
    },
}

impl Shape {
    pub(crate) fn start(tool: Tool, at: NormalizedPoint) -> Self {
        match tool {
            Tool::Pen => Self::Pen(vec![at]),
            Tool::Rectangle => Self::Rectangle { start: at, end: at },
            Tool::Circle => Self::Circle { start: at, end: at },
        }
    }

    pub(crate) fn update(&mut self, at: NormalizedPoint) {
        match self {
            Self::Pen(points) => {
                if points.last() != Some(&at) {
                    points.push(at);
                }
            }
            Self::Rectangle { end, .. } | Self::Circle { end, .. } => *end = at,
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
    draw_shapes(&mut image, shapes);
    let mut encoded = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image).write_to(&mut encoded, format)?;
    fs::write(path, encoded.into_inner())?;
    Ok(())
}

pub(crate) fn draw_shapes(image: &mut RgbaImage, shapes: &[Shape]) {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return;
    }
    let stroke = ((width.min(height) as f32) * 0.006).clamp(3., 18.);
    for shape in shapes {
        match shape {
            Shape::Pen(points) => {
                if points.len() == 1 {
                    let at = pixel(points[0], width, height);
                    draw_line(image, at, at, stroke);
                } else {
                    for pair in points.windows(2) {
                        draw_line(
                            image,
                            pixel(pair[0], width, height),
                            pixel(pair[1], width, height),
                            stroke,
                        );
                    }
                }
            }
            Shape::Rectangle { start, end } => {
                let (x0, y0) = pixel(*start, width, height);
                let (x1, y1) = pixel(*end, width, height);
                let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
                for ix in 0..4 {
                    draw_line(image, corners[ix], corners[(ix + 1) % 4], stroke);
                }
            }
            Shape::Circle { start, end } => {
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
                    draw_line(image, previous, next, stroke);
                    previous = next;
                }
            }
        }
    }
}

fn pixel(at: NormalizedPoint, width: u32, height: u32) -> (f32, f32) {
    (
        at.0.clamp(0., 1.) * width.saturating_sub(1) as f32,
        at.1.clamp(0., 1.) * height.saturating_sub(1) as f32,
    )
}

fn draw_line(image: &mut RgbaImage, from: (f32, f32), to: (f32, f32), width: f32) {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let steps = dx.abs().max(dy.abs()).ceil().max(1.) as u32;
    for step in 0..=steps {
        let t = step as f32 / steps as f32;
        draw_disc(image, from.0 + dx * t, from.1 + dy * t, width / 2.);
    }
}

fn draw_disc(image: &mut RgbaImage, cx: f32, cy: f32, radius: f32) {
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
                image.put_pixel(x, y, INK);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn red_pixels(image: &RgbaImage) -> usize {
        image.pixels().filter(|pixel| **pixel == INK).count()
    }

    #[test]
    fn draws_pen_boxes_and_circles() {
        let mut image = RgbaImage::from_pixel(40, 40, Rgba([255, 255, 255, 255]));
        draw_shapes(
            &mut image,
            &[
                Shape::Pen(vec![(0.1, 0.1), (0.3, 0.3)]),
                Shape::Rectangle {
                    start: (0.5, 0.1),
                    end: (0.9, 0.4),
                },
                Shape::Circle {
                    start: (0.2, 0.5),
                    end: (0.8, 0.9),
                },
            ],
        );
        assert!(red_pixels(&image) > 100);
    }

    #[test]
    fn a_single_pen_click_draws_a_dot() {
        let mut image = RgbaImage::from_pixel(20, 20, Rgba([255, 255, 255, 255]));
        draw_shapes(&mut image, &[Shape::Pen(vec![(0.5, 0.5)])]);
        assert!(red_pixels(&image) > 0);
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
            }],
        )
        .unwrap();
        let saved = image::open(&path).unwrap().to_rgba8();
        assert!(red_pixels(&saved) > 0);
        let _ = std::fs::remove_file(path);
    }
}
