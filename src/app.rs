//! egui 图形界面

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontId, Frame, Key, Margin, RichText, Stroke, TextureHandle, Vec2,
};
use tokio::runtime::Handle;

use chrono::{DateTime, Local};

use crate::api;
use crate::generator::{PlateGenerator, COLOR_OPTIONS, RENDER_VERSION};
use crate::plate_number;
use crate::saved::{SavedPlate, SavedStore};
use crate::state::{AppState, PlateRecord};

// 视觉：沥青灰底 + 深蓝强调，避开常见 AI 紫/奶油陶土风
const BG: Color32 = Color32::from_rgb(236, 239, 243);
const PANEL: Color32 = Color32::from_rgb(250, 251, 253);
const INK: Color32 = Color32::from_rgb(22, 32, 48);
const MUTED: Color32 = Color32::from_rgb(110, 122, 140);
const ACCENT: Color32 = Color32::from_rgb(24, 78, 119);
const ACCENT_HOVER: Color32 = Color32::from_rgb(32, 98, 148);
const LINE: Color32 = Color32::from_rgb(214, 220, 230);
const OK: Color32 = Color32::from_rgb(36, 140, 96);
const BAD: Color32 = Color32::from_rgb(180, 64, 58);

/// 生成线程 → 界面线程：批量生成时逐张回报进度，最后回传整批结果。
enum GenMsg {
    Progress { done: usize, total: usize },
    Done(anyhow::Result<Vec<PlateRecord>>),
    /// 后台重绘旧收藏图完成
    SavedImage {
        plate: String,
        color: String,
        saved_at: DateTime<Local>,
        result: anyhow::Result<std::path::PathBuf>,
    },
}

pub struct PlateStudioApp {
    state: AppState,
    rt: Handle,
    generator: Arc<PlateGenerator>,
    saved: SavedStore,
    /// 当前选中的收藏颜色页
    saved_color: String,
    /// 左侧编辑状态（只在本实例内使用，避免每帧读写共享状态）
    use_random: bool,
    custom_plate: String,
    selected_color: String,
    /// 最近 12 条历史缓存，随 generation_seq 刷新
    history_cache: Vec<PlateRecord>,
    /// 左侧「生成」面板是否展开（隐藏后预览区可放大，便于展示/识别）
    show_left_panel: bool,
    show_saved_panel: bool,
    /// 界面正在展示的那张（可能是收藏项，与 latest 解耦）
    display: Option<PlateRecord>,
    /// 异步生成的完成回传，避免合成图片时卡住界面
    generate_tx: std::sync::mpsc::Sender<GenMsg>,
    generate_rx: std::sync::mpsc::Receiver<GenMsg>,
    generating: bool,
    /// 批量生成进度 (已完成, 总数)
    batch_progress: Option<(usize, usize)>,
    egui_ctx: egui::Context,
    preview_texture: Option<TextureHandle>,
    preview_path: Option<String>,
    /// 无牌车头预览（仅界面，不写历史/API）
    no_plate: bool,
    no_plate_texture: Option<TextureHandle>,
    last_seq: u64,
    last_saved_poll: std::time::Instant,
    status_msg: String,
    /// 最近一次生成失败的提示（成功后清除）
    last_error: Option<String>,
    plate_fullscreen: bool,
}

fn install_cjk_fonts(ctx: &egui::Context) {
    let candidates = [
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Medium.ttc",
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\msyhbd.ttc",
        "C:\\Windows\\Fonts\\simhei.ttf",
        "C:\\Windows\\Fonts\\simsun.ttc",
    ];
    let Some(path) = candidates.iter().find(|p| std::path::Path::new(p).exists()) else {
        return;
    };
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };

    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("cjk".to_owned(), egui::FontData::from_owned(bytes).into());
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, "cjk".to_owned());
    fonts
        .families
        .entry(egui::FontFamily::Monospace)
        .or_default()
        .push("cjk".to_owned());
    ctx.set_fonts(fonts);
}

fn apply_theme(ctx: &egui::Context) {
    // 必须从 light 起步，否则 ComboBox 展开态 widgets.open 仍是深色黑底
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(10.0, 8.0);
    style.spacing.button_padding = Vec2::new(14.0, 8.0);
    style.spacing.window_margin = Margin::same(0);

    let soft = Color32::from_rgb(244, 246, 249);
    let soft_hover = Color32::from_rgb(232, 238, 246);
    let soft_active = Color32::from_rgb(220, 230, 242);

    style.visuals = egui::Visuals::light();
    style.visuals.dark_mode = false;
    style.visuals.window_fill = Color32::WHITE;
    style.visuals.window_stroke = Stroke::new(1.0_f32, LINE);
    style.visuals.panel_fill = PANEL;
    style.visuals.extreme_bg_color = Color32::WHITE;
    style.visuals.faint_bg_color = soft;
    style.visuals.code_bg_color = Color32::WHITE;
    style.visuals.override_text_color = Some(INK);
    style.visuals.hyperlink_color = ACCENT;
    style.visuals.selection.bg_fill = Color32::from_rgb(210, 228, 245);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);

    let mk = |bg: Color32, stroke: Color32, fg: Color32| egui::style::WidgetVisuals {
        bg_fill: bg,
        weak_bg_fill: bg,
        bg_stroke: Stroke::new(1.0_f32, stroke),
        fg_stroke: Stroke::new(1.0_f32, fg),
        corner_radius: CornerRadius::same(6),
        expansion: 0.0,
    };
    style.visuals.widgets.noninteractive = mk(soft, LINE, MUTED);
    style.visuals.widgets.inactive = mk(soft, LINE, INK);
    style.visuals.widgets.hovered = mk(soft_hover, Color32::from_rgb(180, 196, 214), INK);
    style.visuals.widgets.active = mk(soft_active, ACCENT, INK);
    // ComboBox 展开时用的就是 open，之前漏设所以发黑
    style.visuals.widgets.open = mk(Color32::WHITE, ACCENT, INK);

    style.text_styles.insert(
        egui::TextStyle::Heading,
        FontId::new(22.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Body,
        FontId::new(15.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Button,
        FontId::new(15.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Small,
        FontId::new(12.5, egui::FontFamily::Proportional),
    );
    ctx.set_style(style);
}

fn color_label(key: &str) -> String {
    COLOR_OPTIONS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| (*v).to_string())
        .unwrap_or_else(|| key.to_string())
}

/// 批量校验指定号码；返回带序号的可读错误，空列表表示全部通过。
fn validate_plate_batch(plates: &[String], color: &str) -> Vec<String> {
    plates
        .iter()
        .enumerate()
        .filter_map(|(i, plate)| {
            plate_number::validate_plate_for_color(plate, color)
                .err()
                .map(|e| format!("第 {} 个「{}」：{}", i + 1, plate, e))
        })
        .collect()
}

/// 颜色页签的色点
fn color_swatch(key: &str) -> Color32 {
    match key {
        "blue" => Color32::from_rgb(30, 80, 162),
        "yellow" => Color32::from_rgb(206, 165, 20),
        "green_car" => Color32::from_rgb(52, 150, 92),
        "green_truck" => Color32::from_rgb(36, 116, 76),
        "white" => Color32::from_rgb(146, 156, 172),
        "white_army" => Color32::from_rgb(104, 112, 128),
        "black" => Color32::from_rgb(42, 48, 60),
        _ => Color32::from_rgb(20, 24, 30),
    }
}

fn tab_text(label: &str, count: usize, swatch: Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        "● ",
        0.0,
        egui::TextFormat {
            color: swatch,
            font_id: FontId::proportional(10.0),
            ..Default::default()
        },
    );
    job.append(
        &format!("{label} {count}"),
        0.0,
        egui::TextFormat {
            color: INK,
            font_id: FontId::proportional(13.5),
            ..Default::default()
        },
    );
    job
}

/// 小号方形按钮（+ / ✓ / ×），单独收紧内边距
fn tiny_button(ui: &mut egui::Ui, text: &str, size: Vec2, color: Color32) -> egui::Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = Vec2::new(3.0, 1.0);
        ui.add_sized(
            size,
            egui::Button::new(RichText::new(text).size(12.5).color(color)),
        )
    })
    .inner
}

fn primary_button(ui: &mut egui::Ui, text: &str, height: f32) -> egui::Response {
    let w = ui.available_width();
    let size = Vec2::new(w, height);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = response.hovered();
    let fill = if hovered { ACCENT_HOVER } else { ACCENT };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(8), fill);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        FontId::new(16.0, egui::FontFamily::Proportional),
        Color32::WHITE,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn ghost_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let response = ui.add_sized(
        Vec2::new(ui.available_width(), 32.0),
        egui::Button::new(RichText::new(text).color(ACCENT)).frame(true),
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn panel_frame() -> Frame {
    Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0_f32, LINE))
        .inner_margin(Margin::symmetric(18, 16))
        .corner_radius(CornerRadius::same(0))
}

/// 收藏右栏用更窄的内边距，让车牌号贴着面板边缘
fn saved_panel_frame() -> Frame {
    Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0_f32, LINE))
        .inner_margin(Margin::symmetric(8, 10))
        .corner_radius(CornerRadius::same(0))
}

impl PlateStudioApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        state: AppState,
        rt: Handle,
        generator: Arc<PlateGenerator>,
        data_dir: std::path::PathBuf,
    ) -> Self {
        install_cjk_fonts(&cc.egui_ctx);
        apply_theme(&cc.egui_ctx);
        let (generate_tx, generate_rx) = std::sync::mpsc::channel();

        // 车头底图启动时预渲染成纹理，切换「无牌」无需等待
        let no_plate_texture = generator.generate_no_plate().map(|img| {
            let size = [img.width() as usize, img.height() as usize];
            let color_image = egui::ColorImage::from_rgb(size, img.as_raw());
            cc.egui_ctx.load_texture(
                "scene_no_plate",
                color_image,
                egui::TextureOptions::LINEAR,
            )
        });

        Self {
            state,
            rt,
            generator,
            saved: SavedStore::load(&data_dir),
            saved_color: "blue".into(),
            use_random: true,
            custom_plate: "粤C12345".into(),
            selected_color: "blue".into(),
            history_cache: Vec::new(),
            show_left_panel: true,
            show_saved_panel: true,
            display: None,
            generate_tx,
            generate_rx,
            generating: false,
            batch_progress: None,
            egui_ctx: cc.egui_ctx.clone(),
            preview_texture: None,
            preview_path: None,
            no_plate: false,
            no_plate_texture,
            last_seq: 0,
            last_saved_poll: std::time::Instant::now(),
            status_msg: "准备就绪".into(),
            last_error: None,
            plate_fullscreen: false,
        }
    }

    /// 当前预览纹理：无牌模式显示纯车头底图
    fn active_texture(&self) -> Option<&TextureHandle> {
        if self.no_plate {
            self.no_plate_texture.as_ref()
        } else {
            self.preview_texture.as_ref()
        }
    }

    fn set_no_plate(&mut self, enabled: bool) {
        if self.no_plate == enabled {
            return;
        }
        if enabled && self.no_plate_texture.is_none() {
            return;
        }
        self.no_plate = enabled;
        self.status_msg = if enabled {
            "无牌预览".into()
        } else {
            self.display
                .as_ref()
                .map(|r| r.plate.clone())
                .unwrap_or_else(|| "准备就绪".into())
        };
    }

    fn sync_from_state(&mut self, ctx: &egui::Context) {
        // 用 try_read 不阻塞界面线程；只有 generation_seq 变化时才克隆 latest/history
        let Ok(data) = self.state.inner.try_read() else {
            return;
        };
        let seq = data.generation_seq;
        let listening = data.api_listening;
        let err = data.api_error.clone();
        let fullscreen = data.plate_fullscreen;
        let latest = if seq != self.last_seq {
            data.latest.clone()
        } else {
            None
        };
        let history = if seq != self.last_seq {
            data.history.iter().take(12).cloned().collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        drop(data);

        if fullscreen != self.plate_fullscreen {
            self.plate_fullscreen = fullscreen;
            self.egui_ctx
                .send_viewport_cmd(egui::ViewportCommand::Fullscreen(fullscreen));
        }

        if seq != self.last_seq {
            self.last_seq = seq;
            self.history_cache = history;
            if let Some(record) = latest {
                // 有新生成时回到「有牌」，避免无牌预览挡住最新结果
                self.no_plate = false;
                self.display = Some(record.clone());
                self.status_msg = record.plate.clone();
                self.update_preview(ctx, &record);
            }
        }

        if let Some(e) = err {
            if !listening {
                self.status_msg = format!("服务异常：{e}");
            }
        }
    }

    fn set_fullscreen(&mut self, enabled: bool) {
        if self.plate_fullscreen == enabled {
            return;
        }
        self.plate_fullscreen = enabled;
        // 同时切换系统窗口全屏，否则只是窗口内布局变化
        self.egui_ctx
            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(enabled));
        self.rt.block_on(self.state.set_fullscreen(enabled, "gui"));
    }

    fn current_plate(&self) -> Option<String> {
        self.display.as_ref().map(|r| r.plate.clone())
    }

    fn copy_to_clipboard(&mut self, ctx: &egui::Context, text: &str) {
        // egui 输出队列 + arboard 双写，确保能进系统剪贴板
        ctx.copy_text(text.to_string());
        match arboard::Clipboard::new().and_then(|mut c| c.set_text(text.to_string())) {
            Ok(()) => self.status_msg = format!("已复制 {text}"),
            Err(e) => {
                tracing::warn!("系统剪贴板写入失败: {e}");
                self.status_msg = format!("已复制 {text}（若粘贴失败请重试）");
            }
        }
    }

    fn copy_plate(&mut self, ctx: &egui::Context, plate: &str) {
        if plate.is_empty() || plate == "等待生成" {
            return;
        }
        self.copy_to_clipboard(ctx, plate);
    }

    /// 只切换界面展示，不写入"最近"、不推 WebSocket、不动 latest
    fn show_record(&mut self, ctx: &egui::Context, record: &PlateRecord) {
        self.no_plate = false;
        self.status_msg = record.plate.clone();
        self.update_preview(ctx, record);
        self.display = Some(record.clone());
    }

    fn toggle_saved(&mut self, plate: &str, color: &str, image_path: Option<&str>) {
        if self.saved.contains(plate, color) {
            match self.saved.remove(plate, color) {
                Ok(_) => self.status_msg = format!("已取消收藏 {plate}"),
                Err(e) => self.status_msg = format!("取消收藏失败：{e}"),
            }
        } else {
            match self.saved.add(plate, color, image_path) {
                Ok(true) => {
                    self.status_msg = format!("已收藏 {plate} · {}", color_label(color));
                    self.saved_color = color.to_string();
                    self.show_saved_panel = true;
                }
                Ok(false) => self.status_msg = format!("{plate} 已在收藏中"),
                Err(e) => self.status_msg = format!("收藏失败：{e}"),
            }
        }
    }

    fn show_saved(&mut self, ctx: &egui::Context, entry: &SavedPlate) {
        let cached = entry
            .image_path
            .as_deref()
            .filter(|p| entry.render_version == RENDER_VERSION && std::path::Path::new(p).exists())
            .map(str::to_string);
        if let Some(image_path) = cached {
            let record = PlateRecord {
                plate: entry.plate.clone(),
                color: entry.color.clone(),
                image_path,
                image_base64: None,
                created_at: entry.saved_at,
                source: "saved".into(),
            };
            self.show_record(ctx, &record);
            return;
        }

        // 旧图丢失或渲染版本过期：后台重绘，避免阻塞界面
        let plate = entry.plate.clone();
        let color = entry.color.clone();
        let saved_at = entry.saved_at;
        self.status_msg = format!("正在重绘收藏图 {plate}…");
        let generator = self.generator.clone();
        let state = self.state.clone();
        let tx = self.generate_tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let port = state.inner.read().await.api_port;
            let output_dir = state.output_dir.clone();
            let result = (|| -> anyhow::Result<std::path::PathBuf> {
                let img = generator.generate(&plate, &color)?;
                let path = api::output_image_path(&output_dir, &plate, port);
                generator.save_image(&img, &path)?;
                Ok(path)
            })();
            let _ = tx.send(GenMsg::SavedImage {
                plate,
                color,
                saved_at,
                result,
            });
            ctx.request_repaint();
        });
    }

    fn update_preview(&mut self, ctx: &egui::Context, record: &PlateRecord) {
        if self.preview_path.as_deref() == Some(record.image_path.as_str()) {
            return;
        }
        // 生成图是 RGB PNG；优先直接读文件解码成 RGB，避免 base64 + RGBA 的多余转换
        let img = if let Some(b64) = &record.image_base64 {
            match base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64)
                .ok()
                .and_then(|bytes| image::load_from_memory(&bytes).ok())
            {
                Some(i) => i.to_rgb8(),
                None => return,
            }
        } else {
            match image::open(&record.image_path) {
                Ok(i) => i.to_rgb8(),
                Err(_) => return,
            }
        };
        let size = [img.width() as usize, img.height() as usize];
        let color_image = egui::ColorImage::from_rgb(size, img.as_raw());
        self.preview_texture = Some(ctx.load_texture(
            "plate_preview",
            color_image,
            egui::TextureOptions::LINEAR,
        ));
        self.preview_path = Some(record.image_path.clone());
    }

    fn on_generate(&mut self) {
        if self.generating {
            return;
        }
        let random = self.use_random;
        let custom = self.custom_plate.clone();
        let color = self.selected_color.clone();

        self.last_error = None;

        let jobs: Vec<Option<String>> = if random {
            vec![None]
        } else {
            let plates = plate_number::parse_plate_list(&custom);
            if plates.is_empty() {
                self.last_error = Some("请先输入车牌号，或切换到「随机」".into());
                self.status_msg = "车牌号为空".into();
                return;
            }
            if plates.len() > api::MAX_BATCH {
                self.last_error = Some(format!(
                    "单次最多生成 {} 个，当前 {} 个",
                    api::MAX_BATCH,
                    plates.len()
                ));
                self.status_msg = "数量超限".into();
                return;
            }
            let errors = validate_plate_batch(&plates, &color);
            if !errors.is_empty() {
                let mut msg = errors[0].clone();
                if errors.len() > 1 {
                    msg.push_str(&format!("\n另有 {} 个不合法", errors.len() - 1));
                }
                self.last_error = Some(msg);
                self.status_msg = "车牌不合法".into();
                return;
            }
            plates.into_iter().map(Some).collect()
        };

        let total = jobs.len();
        // 合成 + 存盘放到后台；批量时逐张回报进度
        self.generating = true;
        self.batch_progress = if total > 1 { Some((0, total)) } else { None };
        self.status_msg = if total > 1 {
            format!("生成中… 0/{total}")
        } else {
            "生成中…".into()
        };

        let state = self.state.clone();
        let generator = self.generator.clone();
        let tx = self.generate_tx.clone();
        let ctx = self.egui_ctx.clone();
        self.rt.spawn(async move {
            let mut records = Vec::with_capacity(total);
            for (i, plate) in jobs.into_iter().enumerate() {
                let result = api::generate_from_gui(
                    &state,
                    generator.clone(),
                    plate,
                    Some(color.clone()),
                    random,
                )
                .await;
                match result {
                    Ok(record) => {
                        records.push(record);
                        if total > 1 {
                            let _ = tx.send(GenMsg::Progress { done: i + 1, total });
                            ctx.request_repaint();
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(GenMsg::Done(Err(e)));
                        ctx.request_repaint();
                        return;
                    }
                }
            }
            let _ = tx.send(GenMsg::Done(Ok(records)));
            // 立即唤醒界面，不用等 200ms 的轮询
            ctx.request_repaint();
        });
    }
}

impl eframe::App for PlateStudioApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.sync_from_state(ctx);
        ctx.request_repaint_after(std::time::Duration::from_millis(200));

        while let Ok(msg) = self.generate_rx.try_recv() {
            match msg {
                GenMsg::Progress { done, total } => {
                    self.batch_progress = Some((done, total));
                    if total > 1 {
                        self.status_msg = format!("生成中… {done}/{total}");
                    }
                }
                GenMsg::Done(result) => {
                    self.generating = false;
                    self.batch_progress = None;
                    match result {
                        Ok(records) => {
                            self.last_error = None;
                            self.no_plate = false;
                            self.status_msg = match records.as_slice() {
                                [] => "生成完成".into(),
                                [one] => one.plate.clone(),
                                many => format!(
                                    "已生成 {} 张 · 最后 {}",
                                    many.len(),
                                    many.last().map(|r| r.plate.as_str()).unwrap_or("")
                                ),
                            };
                        }
                        Err(e) => {
                            self.last_error = Some(format!("生成失败：{e}"));
                            self.status_msg = "生成失败".into();
                        }
                    }
                }
                GenMsg::SavedImage {
                    plate,
                    color,
                    saved_at,
                    result,
                } => match result {
                    Ok(path) => {
                        let image_path = path.display().to_string();
                        if let Err(e) = self.saved.set_image_path(&plate, &color, &image_path) {
                            tracing::warn!("回写收藏图片路径失败: {e}");
                        }
                        let record = PlateRecord {
                            plate,
                            color,
                            image_path,
                            image_base64: None,
                            created_at: saved_at,
                            source: "saved".into(),
                        };
                        self.show_record(ctx, &record);
                    }
                    Err(e) => {
                        self.status_msg = format!("收藏图重新生成失败：{e}");
                    }
                },
            }
        }

        // 多开时其他实例可能刚改过收藏库，低频轮询即可
        if self.last_saved_poll.elapsed() >= std::time::Duration::from_millis(800) {
            self.last_saved_poll = std::time::Instant::now();
            self.saved.reload_if_changed();
        }

        if ctx.input(|i| i.key_pressed(Key::F11)) && self.active_texture().is_some() {
            let next = !self.plate_fullscreen;
            self.set_fullscreen(next);
        }
        if self.plate_fullscreen && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.set_fullscreen(false);
        }

        if self.plate_fullscreen {
            egui::CentralPanel::default()
                .frame(Frame::NONE.fill(Color32::from_rgb(14, 18, 24)))
                .show(ctx, |ui| {
                    let plate_text = if self.no_plate {
                        "无牌".to_string()
                    } else {
                        self.display
                            .as_ref()
                            .map(|r| r.plate.clone())
                            .unwrap_or_default()
                    };

                    let full = ui.available_rect_before_wrap();

                    // 全屏时图片占满可用区域（保持 16:9 等比例缩放到最大）
                    if let Some(tex) = self.active_texture() {
                        let margin = 4.0_f32;
                        let max_w = (full.width() - margin * 2.0).max(200.0);
                        let max_h = (full.height() - margin * 2.0).max(120.0);
                        let aspect = tex.size()[0] as f32 / (tex.size()[1] as f32).max(1.0);
                        let mut w = max_w;
                        let mut h = w / aspect;
                        if h > max_h {
                            h = max_h;
                            w = h * aspect;
                        }
                        let img_rect =
                            egui::Rect::from_center_size(full.center(), Vec2::new(w, h));
                        ui.painter().image(
                            tex.id(),
                            img_rect,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }

                    // 顶栏按钮浮在图片左上角，不占用图片区域
                    ui.scope_builder(egui::UiBuilder::new().max_rect(full), |ui| {
                        egui::Frame::new()
                            .fill(Color32::from_rgba_unmultiplied(8, 12, 18, 150))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 5))
                            .outer_margin(Margin::same(8))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 12.0;
                                    // 双击才退出，避免展示时误触
                                    let exit = ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("双击退出").color(Color32::WHITE),
                                            )
                                            .fill(Color32::from_rgb(40, 48, 60)),
                                        )
                                        .on_hover_text("需双击；也可按 Esc");
                                    if exit.double_clicked() {
                                        self.set_fullscreen(false);
                                    }
                                    let plate_resp = ui.add(
                                        egui::Label::new(
                                            RichText::new(&plate_text)
                                                .size(22.0)
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .sense(if self.no_plate {
                                            egui::Sense::hover()
                                        } else {
                                            egui::Sense::click()
                                        }),
                                    );
                                    if self.no_plate {
                                        ui.label(
                                            RichText::new("无牌预览")
                                                .size(12.0)
                                                .color(Color32::from_gray(170)),
                                        );
                                    } else {
                                        let plate_resp =
                                            plate_resp.on_hover_text("点击复制车牌号");
                                        if plate_resp.clicked() {
                                            self.copy_plate(ui.ctx(), &plate_text);
                                        }
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("复制")
                                                        .color(Color32::WHITE),
                                                )
                                                .fill(Color32::from_rgb(40, 48, 60)),
                                            )
                                            .on_hover_text("复制车牌号")
                                            .clicked()
                                        {
                                            self.copy_plate(ui.ctx(), &plate_text);
                                        }
                                    }
                                    ui.label(
                                        RichText::new("Esc 退出")
                                            .size(12.0)
                                            .color(Color32::from_gray(180)),
                                    );
                                });
                            });
                    });
                });
            return;
        }

        // 顶栏
        egui::TopBottomPanel::top("top")
            .exact_height(56.0)
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0_f32, LINE))
                    .inner_margin(Margin::symmetric(20, 0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new("Plate Studio")
                            .size(20.0)
                            .strong()
                            .color(INK),
                    );
                    ui.add_space(18.0);

                    let (listening, port, lan_urls) = self.rt.block_on(async {
                        let d = self.state.inner.read().await;
                        (d.api_listening, d.api_port, d.lan_urls.clone())
                    });
                    // 优先显示局域网地址，方便其他设备连接
                    let display_url = lan_urls
                        .first()
                        .cloned()
                        .unwrap_or_else(|| format!("http://127.0.0.1:{port}"));
                    let (dot, status) = if listening {
                        (OK, "局域网可连")
                    } else {
                        (BAD, "服务未启动")
                    };
                    ui.painter().circle_filled(
                        ui.cursor().left_center() + Vec2::new(5.0, 0.0),
                        4.0,
                        dot,
                    );
                    ui.add_space(14.0);
                    ui.label(RichText::new(status).size(13.5).color(MUTED));
                    if listening {
                        let url_resp = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(&display_url).size(13.5).color(ACCENT),
                                )
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_text("点击复制地址");
                        if url_resp.clicked() {
                            self.copy_to_clipboard(ui.ctx(), &display_url);
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("复制地址").size(13.0).color(Color32::WHITE),
                                )
                                .fill(ACCENT)
                                .min_size(Vec2::new(72.0, 28.0)),
                            )
                            .on_hover_text(&display_url)
                            .clicked()
                        {
                            self.copy_to_clipboard(ui.ctx(), &display_url);
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(self.active_texture().is_some(), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("全屏").size(13.5).color(ACCENT),
                                    )
                                    .fill(Color32::from_rgb(236, 242, 248)),
                                )
                                .clicked()
                            {
                                self.set_fullscreen(true);
                            }
                        });
                        let saved_label = if self.show_saved_panel {
                            "隐藏收藏"
                        } else {
                            "收藏"
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(saved_label).size(13.5).color(ACCENT),
                                )
                                .fill(Color32::from_rgb(236, 242, 248)),
                            )
                            .clicked()
                        {
                            self.show_saved_panel = !self.show_saved_panel;
                        }
                        let left_label = if self.show_left_panel {
                            "隐藏生成"
                        } else {
                            "生成"
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(left_label).size(13.5).color(ACCENT),
                                )
                                .fill(Color32::from_rgb(236, 242, 248)),
                            )
                            .on_hover_text(if self.show_left_panel {
                                "收起左侧生成面板，放大预览画面"
                            } else {
                                "展开左侧生成面板"
                            })
                            .clicked()
                        {
                            self.show_left_panel = !self.show_left_panel;
                        }
                    });
                });
            });

        // 左侧控制（可收起，收起后预览区自动放大）
        if self.show_left_panel {
            egui::SidePanel::left("controls")
                .exact_width(240.0)
                .frame(panel_frame())
                .show(ctx, |ui| {
                // 左栏整体收紧：行距 8 -> 6
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(RichText::new("生成").size(13.0).color(MUTED));
                ui.add_space(6.0);

                let mut use_random = self.use_random;
                let mut custom = self.custom_plate.clone();
                let mut color = self.selected_color.clone();

                ui.horizontal(|ui| {
                    let random_sel = use_random;
                    let fixed_sel = !use_random;
                    if ui
                        .selectable_label(random_sel, RichText::new("随机").size(14.0))
                        .clicked()
                    {
                        use_random = true;
                    }
                    if ui
                        .selectable_label(fixed_sel, RichText::new("指定").size(14.0))
                        .clicked()
                    {
                        use_random = false;
                    }
                });

                let mut batch_count = 1usize;
                ui.add_space(8.0);
                if !use_random {
                    let initial_count = plate_number::parse_plate_list(&custom).len();
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("车牌号（每行一个）")
                                .size(12.0)
                                .color(MUTED),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new(format!("{initial_count} 个"))
                                        .size(11.5)
                                        .color(if initial_count > api::MAX_BATCH {
                                            BAD
                                        } else {
                                            MUTED
                                        }),
                                )
                                .on_hover_text(format!(
                                    "支持换行、逗号、空格分隔；单次最多 {} 个；相同号码自动去重",
                                    api::MAX_BATCH
                                ));
                            },
                        );
                    });
                    ui.add(
                        egui::TextEdit::multiline(&mut custom)
                            .desired_width(ui.available_width())
                            .desired_rows(3)
                            .hint_text("每行一个，如：\n粤C12345\n粤B67890")
                            .text_color(INK)
                            .font(FontId::new(15.0, egui::FontFamily::Proportional))
                            .frame(true)
                            .margin(Margin::symmetric(10, 8))
                            .char_limit(2000),
                    );

                    // 输入后按当前文本重新解析，计数与校验都不落后一帧
                    let plates = plate_number::parse_plate_list(&custom);
                    batch_count = plates.len();
                    if plates.len() > api::MAX_BATCH {
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "单次最多 {} 个，当前 {} 个",
                                    api::MAX_BATCH,
                                    plates.len()
                                ))
                                .size(11.5)
                                .color(BAD),
                            )
                            .wrap(),
                        );
                    } else if !plates.is_empty() {
                        let errors = validate_plate_batch(&plates, &color);
                        if let Some(first) = errors.first() {
                            ui.add_space(6.0);
                            ui.add(
                                egui::Label::new(RichText::new(first).size(11.5).color(BAD))
                                    .wrap(),
                            );
                            if errors.len() > 1 {
                                ui.label(
                                    RichText::new(format!("另有 {} 个不合法", errors.len() - 1))
                                        .size(11.0)
                                        .color(BAD),
                                );
                            }
                        }
                    }
                    ui.add_space(6.0);
                }

                ui.label(
                    RichText::new(if batch_count > 1 {
                        "颜色（应用到全部）"
                    } else {
                        "颜色"
                    })
                    .size(12.5)
                    .color(MUTED),
                );
                egui::ComboBox::from_id_salt("color")
                    .width(ui.available_width())
                    .selected_text(color_label(&color))
                    .show_ui(ui, |ui| {
                        for (key, label) in COLOR_OPTIONS {
                            ui.selectable_value(&mut color, (*key).to_string(), *label);
                        }
                    });

                // 只写回本实例字段，不再每帧写共享状态（只在真正操作时更新内存值）
                self.use_random = use_random;
                self.custom_plate = custom;
                self.selected_color = color;

                ui.add_space(14.0);
                let gen_label = if self.generating {
                    match self.batch_progress {
                        Some((done, total)) if total > 1 => {
                            format!("生成中… {done}/{total}")
                        }
                        _ => "生成中…".into(),
                    }
                } else if !use_random && batch_count > 1 {
                    format!("批量生成 {batch_count} 张")
                } else {
                    "生成车牌".into()
                };
                if primary_button(ui, &gen_label, 40.0).clicked() {
                    self.on_generate();
                }
                if let Some(err) = &self.last_error {
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(Color32::from_rgb(253, 243, 242))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(232, 198, 194)))
                        .inner_margin(Margin::symmetric(8, 6))
                        .corner_radius(CornerRadius::same(6))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(err.as_str()).size(11.5).color(BAD),
                                )
                                .wrap(),
                            );
                        });
                }

                ui.add_space(6.0);
                ui.add_enabled_ui(self.preview_texture.is_some(), |ui| {
                    if ghost_button(ui, "全屏查看").clicked() {
                        self.set_fullscreen(true);
                    }
                });
                ui.add_space(6.0);
                ui.add_enabled_ui(!self.no_plate && self.current_plate().is_some(), |ui| {
                    if ghost_button(ui, "复制车牌号").clicked() {
                        if let Some(p) = self.current_plate() {
                            self.copy_plate(ctx, &p);
                        }
                    }
                });
                ui.add_space(6.0);
                let display = self.display.clone();
                let display_saved = display
                    .as_ref()
                    .is_some_and(|r| self.saved.contains(&r.plate, &r.color));
                ui.add_enabled_ui(!self.no_plate && display.is_some(), |ui| {
                    if ghost_button(ui, if display_saved { "取消收藏" } else { "收藏当前" })
                        .clicked()
                    {
                        if let Some(r) = &display {
                            self.toggle_saved(&r.plate, &r.color, Some(&r.image_path));
                        }
                    }
                });

                ui.add_space(18.0);
                ui.separator();
                ui.add_space(10.0);
                ui.label(RichText::new("最近").size(13.0).color(MUTED));
                ui.add_space(4.0);

                let history = self.history_cache.clone();

                egui::ScrollArea::vertical().show(ui, |ui| {
                    if history.is_empty() {
                        ui.label(RichText::new("还没有记录").size(13.0).color(MUTED));
                    }
                    for r in &history {
                        let selected = self
                            .display
                            .as_ref()
                            .is_some_and(|d| d.plate == r.plate && d.color == r.color);
                        let saved = self.saved.contains(&r.plate, &r.color);
                        ui.horizontal(|ui| {
                            let response = ui
                                .selectable_label(
                                    selected,
                                    RichText::new(format!(
                                        "{}  ·  {}",
                                        r.plate,
                                        color_label(&r.color)
                                    ))
                                    .size(13.5)
                                    .color(if selected { ACCENT } else { INK }),
                                )
                                .on_hover_text("单击预览 · 双击复制车牌号");
                            if response.clicked() {
                                self.show_record(ctx, r);
                            }
                            if response.double_clicked() {
                                self.copy_plate(ctx, &r.plate);
                            }
                            let btn = ui
                                .with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        tiny_button(
                                            ui,
                                            if saved { "✓" } else { "+" },
                                            Vec2::new(20.0, 22.0),
                                            if saved { ACCENT } else { MUTED },
                                        )
                                        .on_hover_text(if saved {
                                            "已收藏，点击取消".to_string()
                                        } else {
                                            format!("收藏到「{}」", color_label(&r.color))
                                        })
                                    },
                                )
                                .inner;
                            if btn.clicked() {
                                self.toggle_saved(&r.plate, &r.color, Some(&r.image_path));
                            }
                        });
                    }
                });
            });
        }

        // 收藏右栏：只显示当前颜色页下的收藏
        if self.show_saved_panel {
            egui::SidePanel::right("saved")
                .exact_width(118.0)
                .frame(saved_panel_frame())
                .show(ctx, |ui| {
                    let color = self.saved_color.clone();
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("收藏·{}", color_label(&color)))
                                .size(11.0)
                                .color(MUTED),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new(self.saved.count(&color).to_string())
                                        .size(10.5)
                                        .color(MUTED),
                                )
                                .on_hover_text(format!(
                                    "收藏库：{}\n共 {} 条",
                                    self.saved.path().display(),
                                    self.saved.total()
                                ));
                            },
                        );
                    });
                    ui.add_space(6.0);

                    let entries: Vec<SavedPlate> =
                        self.saved.entries_for(&color).cloned().collect();
                    if entries.is_empty() {
                        ui.label(RichText::new("还没有收藏").size(11.5).color(MUTED));
                        ui.add_space(2.0);
                        ui.label(RichText::new("点「最近」行尾 +").size(11.0).color(MUTED));
                        return;
                    }

                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            // 紧凑列表：去掉标签自带的大内边距，行距压到 2px
                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 2.0);
                            ui.spacing_mut().button_padding = Vec2::new(2.0, 2.0);
                            for entry in &entries {
                                let selected = self.display.as_ref().is_some_and(|d| {
                                    d.plate == entry.plate && d.color == entry.color
                                });
                                ui.horizontal(|ui| {
                                    let resp = ui
                                        .selectable_label(
                                            selected,
                                            RichText::new(entry.plate.as_str()).size(12.5),
                                        )
                                        .on_hover_text(format!(
                                            "收藏于 {} · 单击预览",
                                            entry.saved_at.format("%Y-%m-%d %H:%M")
                                        ));
                                    if resp.clicked() {
                                        self.show_saved(ctx, entry);
                                    }
                                    let btn = ui
                                        .with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                tiny_button(
                                                    ui,
                                                    "×",
                                                    Vec2::new(16.0, 18.0),
                                                    MUTED,
                                                )
                                                .on_hover_text("移出收藏")
                                            },
                                        )
                                        .inner;
                                    if btn.clicked() {
                                        if let Err(e) =
                                            self.saved.remove(&entry.plate, &entry.color)
                                        {
                                            self.status_msg = format!("移除失败：{e}");
                                        } else {
                                            self.status_msg =
                                                format!("已移出收藏 {}", entry.plate);
                                        }
                                    }
                                });
                            }
                        });
                });
        }

        // 颜色分页条：位于左栏与右栏之间，窗口变窄时自动换行
        egui::TopBottomPanel::top("collections")
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0_f32, LINE))
                    .inner_margin(Margin::symmetric(14, 6)),
            )
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (key, label) in COLOR_OPTIONS {
                        let count = self.saved.count(key);
                        let selected = self.saved_color == *key;
                        let resp = ui
                            .selectable_label(selected, tab_text(label, count, color_swatch(key)))
                            .on_hover_text(format!("{label}：{count} 张收藏"));
                        if resp.clicked() {
                            self.saved_color = (*key).to_string();
                            self.show_saved_panel = true;
                        }
                    }
                });
            });

        // 主预览区
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(14, 8)),
            )
            .show(ctx, |ui| {
                // 主预览顶部：有牌 / 无牌。无牌只改界面，不写历史、不动 latest。
                if self.generator.has_car_model() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("预览").size(12.5).color(MUTED));
                        if ui
                            .selectable_label(!self.no_plate, RichText::new("有牌").size(13.5))
                            .clicked()
                        {
                            self.set_no_plate(false);
                        }
                        if ui
                            .selectable_label(self.no_plate, RichText::new("无牌").size(13.5))
                            .clicked()
                        {
                            self.set_no_plate(true);
                        }
                    });
                    ui.add_space(2.0);
                }

                let (plate_text, meta) = if self.no_plate {
                    ("无牌".to_string(), "仅车头背景，不放号牌".to_string())
                } else {
                    let plate_text = self
                        .display
                        .as_ref()
                        .map(|r| r.plate.clone())
                        .unwrap_or_else(|| "等待生成".into());
                    let meta = self
                        .display
                        .as_ref()
                        .map(|r| {
                            format!(
                                "{}  ·  {}",
                                color_label(&r.color),
                                r.created_at.format("%H:%M:%S")
                            )
                        })
                        .unwrap_or_else(|| self.status_msg.clone());
                    (plate_text, meta)
                };

                // 整块预览区水平 + 垂直居中（不响应单击，避免误进全屏）
                let area = ui.available_rect_before_wrap();
                let (resp_rect, _response) =
                    ui.allocate_exact_size(area.size(), egui::Sense::hover());
                let center = resp_rect.center();

                // 标题压缩为紧凑两行，尽量把面积让给车牌图片
                let title_h = 46.0_f32;
                let hint_h = 22.0_f32;
                let frame_pad = 6.0_f32;
                let max_w = (resp_rect.width() - 12.0).max(200.0);
                let max_h = (resp_rect.height()
                    - title_h
                    - hint_h
                    - frame_pad * 2.0
                    - 8.0)
                    .max(120.0);

                let mut pending_copy: Option<String> = None;
                if let Some(tex) = self.active_texture() {
                    let aspect = tex.size()[0] as f32 / (tex.size()[1] as f32).max(1.0);
                    let mut w = max_w;
                    let mut h = w / aspect;
                    if h > max_h {
                        h = max_h;
                        w = h * aspect;
                    }
                    let block_h = title_h + h + frame_pad * 2.0 + hint_h;
                    let top = center.y - block_h * 0.5;

                    // 车牌号可点击复制（字号缩小，给图片让空间）
                    let title_rect = egui::Rect::from_center_size(
                        egui::pos2(center.x, top + 17.0),
                        Vec2::new(
                            (plate_text.chars().count() as f32 * 18.0).max(120.0),
                            34.0,
                        ),
                    );
                    let title_id = ui.id().with("plate_title_copy");
                    let title_sense = if self.no_plate {
                        egui::Sense::hover()
                    } else {
                        egui::Sense::click()
                    };
                    let title_resp = ui.interact(title_rect, title_id, title_sense);
                    ui.painter().text(
                        title_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        &plate_text,
                        FontId::new(28.0, egui::FontFamily::Proportional),
                        if !self.no_plate && title_resp.hovered() {
                            ACCENT
                        } else {
                            INK
                        },
                    );
                    if !self.no_plate && title_resp.clicked() {
                        pending_copy = Some(plate_text.clone());
                    }
                    if !self.no_plate && title_resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        title_resp.on_hover_text("点击复制车牌号");
                    }
                    ui.painter().text(
                        egui::pos2(center.x, top + 38.0),
                        egui::Align2::CENTER_CENTER,
                        &meta,
                        FontId::new(11.5, egui::FontFamily::Proportional),
                        MUTED,
                    );

                    let pad = frame_pad;
                    let frame = egui::Rect::from_center_size(
                        egui::pos2(center.x, top + title_h + h * 0.5 + pad),
                        Vec2::new(w + pad * 2.0, h + pad * 2.0),
                    );
                    ui.painter().rect_filled(
                        frame,
                        CornerRadius::same(10),
                        Color32::from_rgb(248, 249, 251),
                    );
                    ui.painter().rect_stroke(
                        frame,
                        CornerRadius::same(10),
                        Stroke::new(1.0_f32, LINE),
                        egui::StrokeKind::Inside,
                    );
                    let img_rect = egui::Rect::from_center_size(frame.center(), Vec2::new(w, h));
                    ui.painter().image(
                        tex.id(),
                        img_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    ui.painter().text(
                        egui::pos2(center.x, frame.max.y + 14.0),
                        egui::Align2::CENTER_CENTER,
                        if self.show_left_panel {
                            "F11 或左侧「全屏查看」进入全屏"
                        } else {
                            "F11 进入全屏 · 顶部「生成」展开左栏"
                        },
                        FontId::new(11.5, egui::FontFamily::Proportional),
                        MUTED,
                    );
                } else {
                    ui.painter().text(
                        egui::pos2(center.x, center.y - 45.0),
                        egui::Align2::CENTER_CENTER,
                        &plate_text,
                        FontId::new(48.0, egui::FontFamily::Proportional),
                        INK,
                    );
                    ui.painter().text(
                        egui::pos2(center.x, center.y + 25.0),
                        egui::Align2::CENTER_CENTER,
                        if self.show_left_panel {
                            "点击左侧「生成车牌」开始"
                        } else {
                            "点击顶部「生成」展开左栏后开始"
                        },
                        FontId::new(15.0, egui::FontFamily::Proportional),
                        MUTED,
                    );
                }
                if let Some(p) = pending_copy {
                    self.copy_plate(ui.ctx(), &p);
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::validate_plate_batch;

    #[test]
    fn batch_validation_reports_bad_plate_positions() {
        let plates = vec![
            "粤C12345".to_string(),
            "粤C1234".to_string(),
            "粤B67890".to_string(),
        ];
        let errors = validate_plate_batch(&plates, "blue");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("第 2 个"), "{:?}", errors);

        // 同为 8 位，小型/大型新能源必须选对颜色
        let plates = vec!["粤AD12345".to_string(), "粤A12345D".to_string()];
        assert_eq!(validate_plate_batch(&plates, "green_car").len(), 1);
        assert_eq!(validate_plate_batch(&plates, "green_truck").len(), 1);
    }

    #[tokio::test]
    async fn batch_generation_reuses_single_generate_path() {
        use crate::generator::PlateGenerator;
        use crate::state::AppState;
        use std::sync::Arc;

        let assets = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
        let output = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("output");
        std::fs::create_dir_all(&output).unwrap();
        let generator = Arc::new(PlateGenerator::new(&assets).expect("assets"));
        let state = AppState::new(assets, output, 19999);

        let mut records = Vec::new();
        for plate in ["粤C12345", "粤B67890"] {
            let record = crate::api::generate_from_gui(
                &state,
                generator.clone(),
                Some(plate.to_string()),
                Some("blue".to_string()),
                false,
            )
            .await
            .expect("generate");
            records.push(record);
        }

        assert_eq!(records.len(), 2);
        assert!(std::path::Path::new(&records[0].image_path).exists());
        assert!(std::path::Path::new(&records[1].image_path).exists());
        let data = state.inner.read().await;
        assert_eq!(data.history.len(), 2);
        assert_eq!(data.latest.as_ref().unwrap().plate, "粤B67890");
    }
}
