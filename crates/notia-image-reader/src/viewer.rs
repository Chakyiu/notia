use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::{img, *};
use notia_plugin::{Notia, core::VaultPath};

use crate::annotate::{self, Ink, NormalizedPoint, Shape, Tool};
use crate::ui;

const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "tif", "tiff", "ico",
];
const COLORS: &[(&str, &str, Ink)] = &[
    ("red", "Red", annotate::RED),
    ("blue", "Blue", [30, 100, 220]),
    ("green", "Green", [20, 150, 70]),
    ("yellow", "Yellow", [240, 180, 20]),
    ("black", "Black", [30, 30, 30]),
    ("white", "White", [255, 255, 255]),
];

enum LoadState {
    Loading,
    Ready(Arc<Image>),
    Failed(SharedString),
}

pub struct ImageViewer {
    path: VaultPath,
    abs: PathBuf,
    state: LoadState,
    tool: Tool,
    ink: Ink,
    text_input: Entity<InputState>,
    shapes: Vec<Shape>,
    draft: Option<Shape>,
    image_bounds: Rc<Cell<Bounds<Pixels>>>,
    saving: bool,
    notice: Option<SharedString>,
    save_task: Option<Task<()>>,
    _load_task: Task<()>,
}

impl ImageViewer {
    pub fn new(path: VaultPath, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let vault = Notia::vault(cx);
        let abs = vault.read(cx).vault().abs_path(&path);
        let load_task = Self::spawn_load(abs.clone(), path.clone(), cx);
        Self {
            path,
            abs,
            state: LoadState::Loading,
            tool: Tool::Pen,
            ink: annotate::RED,
            text_input: cx.new(|cx| InputState::new(window, cx).placeholder("Text to place")),
            shapes: Vec::new(),
            draft: None,
            image_bounds: Rc::new(Cell::new(Bounds::default())),
            saving: false,
            notice: None,
            save_task: None,
            _load_task: load_task,
        }
    }

    fn spawn_load(abs: PathBuf, path_label: VaultPath, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let file = abs.clone();
            let result = smol::unblock(move || load_image(&file)).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(image) => this.state = LoadState::Ready(image),
                    Err(error) => {
                        log::error!("could not open {}: {error:#}", path_label.as_str());
                        this.state =
                            LoadState::Failed(format!("Could not open this image: {error}").into());
                    }
                }
                cx.notify();
            });
        })
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.state = LoadState::Loading;
        self._load_task = Self::spawn_load(self.abs.clone(), self.path.clone(), cx);
    }

    fn normalized_at(&self, position: Point<Pixels>) -> Option<NormalizedPoint> {
        let bounds = self.image_bounds.get();
        let width = bounds.size.width.as_f32();
        let height = bounds.size.height.as_f32();
        if width <= 0. || height <= 0. {
            return None;
        }
        Some((
            ((position.x.as_f32() - bounds.origin.x.as_f32()) / width).clamp(0., 1.),
            ((position.y.as_f32() - bounds.origin.y.as_f32()) / height).clamp(0., 1.),
        ))
    }

    fn begin_shape(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left || self.saving {
            return;
        }
        let bounds = self.image_bounds.get();
        if !bounds.contains(&event.position) {
            return;
        }
        let Some(at) = self.normalized_at(event.position) else {
            return;
        };
        if self.tool == Tool::Text {
            let text = self.text_input.read(cx).value().trim().to_string();
            if text.is_empty() {
                self.notice = Some("Type text in the toolbar first".into());
            } else {
                self.shapes.push(Shape::text(at, text, self.ink));
                self.text_input.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                });
                self.notice = None;
            }
        } else {
            self.draft = Some(Shape::start(self.tool, at, self.ink));
            self.notice = None;
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn update_shape(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let Some(at) = self.normalized_at(event.position) else {
            return;
        };
        if let Some(draft) = &mut self.draft {
            draft.update(at);
            cx.notify();
        }
    }

    fn finish_shape(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left {
            return;
        }
        if let Some(at) = self.normalized_at(event.position)
            && let Some(draft) = &mut self.draft
        {
            draft.update(at);
        }
        if let Some(shape) = self.draft.take() {
            self.shapes.push(shape);
            cx.notify();
        }
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        if self.draft.take().is_none() {
            self.shapes.pop();
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.saving || self.shapes.is_empty() {
            return;
        }
        self.saving = true;
        self.notice = Some("Saving image…".into());
        let shapes = self.shapes.clone();
        let abs = self.abs.clone();
        self.save_task = Some(cx.spawn(async move |this, cx| {
            let file = abs.clone();
            let result = smol::unblock(move || annotate::annotate_file(&file, &shapes)).await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                this.save_task = None;
                match result {
                    Ok(()) => {
                        this.shapes.clear();
                        this.draft = None;
                        this.notice = Some("Saved".into());
                        this.reload(cx);
                    }
                    Err(error) => {
                        log::error!("could not save {}: {error:#}", this.path.as_str());
                        this.notice = Some(format!("Could not save this image: {error}").into());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn tool_button(
        &self,
        cx: &mut Context<Self>,
        id: &'static str,
        icon: gpui_kit::assets::IconName,
        tooltip: &'static str,
        tool: Tool,
    ) -> impl IntoElement {
        Button::new((id, cx.entity_id().as_u64()))
            .icon(Icon::new(icon))
            .ghost()
            .small()
            .selected(self.tool == tool)
            .tooltip(tooltip)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.tool = tool;
                if tool == Tool::Text {
                    this.text_input
                        .update(cx, |input, cx| input.focus(window, cx));
                }
                cx.notify();
            }))
    }

    fn color_button(
        &self,
        cx: &mut Context<Self>,
        id: &'static str,
        tooltip: &'static str,
        color: Ink,
    ) -> impl IntoElement {
        Button::new((id, cx.entity_id().as_u64()))
            .icon(Icon::new(Lucide::Circle).text_color(ink_hsla(color)))
            .ghost()
            .small()
            .selected(self.ink == color)
            .tooltip(tooltip)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.ink = color;
                cx.notify();
            }))
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let can_undo = !self.shapes.is_empty() || self.draft.is_some();
        let can_save = !self.shapes.is_empty() && !self.saving;
        h_flex()
            .id("image-editor-toolbar")
            .gap_1()
            .items_center()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .child(self.tool_button(cx, "image-tool-pen", Lucide::Brush, "Pen", Tool::Pen))
            .child(self.tool_button(cx, "image-tool-box", Lucide::Square, "Box", Tool::Rectangle))
            .child(self.tool_button(
                cx,
                "image-tool-circle",
                Lucide::Circle,
                "Circle",
                Tool::Circle,
            ))
            .child(self.tool_button(cx, "image-tool-text", Lucide::Type, "Text box", Tool::Text))
            .child(
                Input::new(&self.text_input)
                    .appearance(true)
                    .small()
                    .w(px(140.)),
            )
            .child(self.color_button(cx, "image-color-red", "Red", COLORS[0].2))
            .child(self.color_button(cx, "image-color-blue", "Blue", COLORS[1].2))
            .child(self.color_button(cx, "image-color-green", "Green", COLORS[2].2))
            .child(self.color_button(cx, "image-color-yellow", "Yellow", COLORS[3].2))
            .child(self.color_button(cx, "image-color-black", "Black", COLORS[4].2))
            .child(self.color_button(cx, "image-color-white", "White", COLORS[5].2))
            .child(
                Button::new(("image-undo", cx.entity_id().as_u64()))
                    .icon(Icon::new(Lucide::Undo2))
                    .ghost()
                    .small()
                    .disabled(!can_undo)
                    .tooltip("Undo")
                    .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
            )
            .child(
                Button::new(("image-save", cx.entity_id().as_u64()))
                    .icon(Icon::new(Lucide::Save))
                    .outline()
                    .small()
                    .disabled(!can_save)
                    .tooltip("Save annotations")
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(self.notice.clone().unwrap_or_default()),
            )
    }

    fn render_ready(&self, image: Arc<Image>, cx: &mut Context<Self>) -> impl IntoElement {
        let shapes = self.shapes.clone();
        let draft = self.draft.clone();
        let image_bounds = self.image_bounds.clone();
        let weak = cx.weak_entity();
        let drawing = self.draft.is_some();
        let text_items = self
            .shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Text { at, text, color } => Some(
                    div()
                        .absolute()
                        .left(relative(at.0.clamp(0., 1.)))
                        .top(relative(at.1.clamp(0., 1.)))
                        .text_sm()
                        .text_color(ink_hsla(*color))
                        .child(text.clone())
                        .into_any_element(),
                ),
                _ => None,
            })
            .collect::<Vec<_>>();
        div()
            .id("image-editor-surface")
            .relative()
            .max_w_full()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::begin_shape))
            .child(
                img(ImageSource::Image(image))
                    .max_w_full()
                    .id("image-viewer-content"),
            )
            .children(text_items)
            .child(
                canvas(
                    move |bounds, _, _| image_bounds.set(bounds),
                    move |bounds, _, window, _| {
                        paint_annotations(window, bounds, &shapes, draft.as_ref());
                        if drawing {
                            let weak_move = weak.clone();
                            window.on_mouse_event::<MouseMoveEvent>(move |event, phase, _, cx| {
                                if phase == DispatchPhase::Capture {
                                    let _ = weak_move
                                        .update(cx, |this, cx| this.update_shape(event, cx));
                                }
                            });
                            let weak_up = weak.clone();
                            window.on_mouse_event::<MouseUpEvent>(move |event, phase, _, cx| {
                                if phase == DispatchPhase::Capture {
                                    let _ =
                                        weak_up.update(cx, |this, cx| this.finish_shape(event, cx));
                                }
                            });
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}

fn load_image(path: &std::path::Path) -> anyhow::Result<Arc<Image>> {
    let format = image_format(path)?;
    let bytes = std::fs::read(path)?;
    Ok(Arc::new(Image::from_bytes(format, bytes)))
}

pub(crate) fn image_format(path: &std::path::Path) -> anyhow::Result<ImageFormat> {
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .ok_or_else(|| anyhow::anyhow!("missing file extension"))?;
    match ext.to_ascii_lowercase().as_str() {
        "png" => Ok(ImageFormat::Png),
        "jpg" | "jpeg" => Ok(ImageFormat::Jpeg),
        "gif" => Ok(ImageFormat::Gif),
        "webp" => Ok(ImageFormat::Webp),
        "svg" => Ok(ImageFormat::Svg),
        "bmp" => Ok(ImageFormat::Bmp),
        "tif" | "tiff" => Ok(ImageFormat::Tiff),
        "ico" => Ok(ImageFormat::Ico),
        other => anyhow::bail!("unsupported image extension: {other}"),
    }
}

pub(crate) fn is_image_extension(ext: &str) -> bool {
    IMAGE_EXTENSIONS
        .iter()
        .any(|known| ext.eq_ignore_ascii_case(known))
}

fn canvas_point(bounds: Bounds<Pixels>, at: NormalizedPoint) -> Point<Pixels> {
    point(
        px(bounds.origin.x.as_f32() + at.0.clamp(0., 1.) * bounds.size.width.as_f32()),
        px(bounds.origin.y.as_f32() + at.1.clamp(0., 1.) * bounds.size.height.as_f32()),
    )
}

fn ink_hsla(color: Ink) -> Hsla {
    rgb(((color[0] as u32) << 16) | ((color[1] as u32) << 8) | color[2] as u32).into()
}

fn paint_annotations(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    shapes: &[Shape],
    draft: Option<&Shape>,
) {
    for shape in shapes.iter().chain(draft) {
        match shape {
            Shape::Pen { points, color } => paint_polyline(
                window,
                points.iter().map(|at| canvas_point(bounds, *at)).collect(),
                ink_hsla(*color),
            ),
            Shape::Rectangle { start, end, color } => {
                let first = canvas_point(bounds, *start);
                let last = canvas_point(bounds, *end);
                paint_polyline(
                    window,
                    vec![
                        first,
                        point(last.x, first.y),
                        last,
                        point(first.x, last.y),
                        first,
                    ],
                    ink_hsla(*color),
                );
            }
            Shape::Circle { start, end, color } => {
                let first = canvas_point(bounds, *start);
                let last = canvas_point(bounds, *end);
                let cx = (first.x.as_f32() + last.x.as_f32()) / 2.;
                let cy = (first.y.as_f32() + last.y.as_f32()) / 2.;
                let rx = (last.x.as_f32() - first.x.as_f32()).abs() / 2.;
                let ry = (last.y.as_f32() - first.y.as_f32()).abs() / 2.;
                let points = (0..=64)
                    .map(|step| {
                        let angle = step as f32 / 64. * std::f32::consts::TAU;
                        point(px(cx + rx * angle.cos()), px(cy + ry * angle.sin()))
                    })
                    .collect();
                paint_polyline(window, points, ink_hsla(*color));
            }
            Shape::Text { .. } => {}
        }
    }
}

fn paint_polyline(window: &mut Window, points: Vec<Point<Pixels>>, color: Hsla) {
    let Some(first) = points.first().copied() else {
        return;
    };
    if points.len() == 1 {
        let radius = px(2.5);
        window.paint_quad(
            fill(
                Bounds {
                    origin: point(first.x - radius, first.y - radius),
                    size: size(radius * 2., radius * 2.),
                },
                color,
            )
            .corner_radii(radius.as_f32()),
        );
        return;
    }
    let mut path = PathBuilder::stroke(px(3.));
    path.move_to(first);
    for at in points.iter().skip(1) {
        path.line_to(*at);
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

impl Render for ImageViewer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let body = match &self.state {
            LoadState::Loading => ui::empty_message("Loading image…", muted).into_any_element(),
            LoadState::Failed(message) => {
                ui::empty_message(message.as_ref(), muted).into_any_element()
            }
            LoadState::Ready(image) => self.render_ready(image.clone(), cx).into_any_element(),
        };
        v_flex()
            .id("image-viewer")
            .size_full()
            .bg(theme.background)
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .child(body)
                    .overflow_y_scrollbar(),
            )
    }
}
