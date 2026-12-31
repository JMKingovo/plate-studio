//! 车牌图片合成（复用 plate_model / font_model / car_model 素材）
//! 高清硬贴字 + 车头场景贴牌（便于相机识别）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use image::{imageops, DynamicImage, GrayImage, ImageEncoder, Rgb, RgbImage};

use crate::plate_number::{self, is_letter, DIGITS, LETTERS};

/// 视觉渲染版本：调整底板配色、字形或场景合成后递增，
/// 收藏库据此判断旧图是否需要重绘。
pub const RENDER_VERSION: u32 = 1;

/// 高清：相对标准 440×140 / 480×140 放大倍数
pub const RENDER_SCALE: u32 = 3;

/// 可选号牌样式：`(API 键, 中文名)`。键同时决定底板文件名 `{key}_140.PNG`，
/// GUI、API 文档与索引共用这份定义。
pub const COLOR_OPTIONS: &[(&str, &str)] = &[
    ("blue", "蓝牌"),
    ("yellow", "黄牌"),
    ("green_car", "新能源"),
    ("green_truck", "新能源卡"),
    ("white", "警车"),
    ("white_army", "军车"),
    ("black", "港澳"),
    ("black_shi", "使领馆"),
];

/// 场景图尺寸（车牌贴在车头安装位，方便相机/识别器定位）
pub const SCENE_W: u32 = 1280;
pub const SCENE_H: u32 = 720;

/// 车头底图文件名（位于 assets/car_model/）
const CAR_MODEL_FILE: &str = "audi_front.png";

/// 号牌安装位（基于完整 audi_front.png 画面换算的归一化坐标；
/// 对应原车牌去除补丁，牌高约 103/395，与中网比例一致）
const CAR_PLATE_CENTER_X: f32 = 0.5100;
const CAR_PLATE_CENTER_Y: f32 = 0.5557;
const CAR_PLATE_HEIGHT_RATIO: f32 = 0.2609;

/// 车牌外沿圆角半径占牌高的比例（按底板素材量取：1320×420 时约 30px）
const PLATE_CORNER_RADIUS_RATIO: f32 = 30.0 / 420.0;

/// 现行 GA 36-2018 蓝牌底色（按实拍反光观感校准；旧底板为 2007 标准偏暗的 #001B7A）
const LEGACY_BLUE: [u8; 3] = [0, 27, 122];
const CURRENT_BLUE: [u8; 3] = [16, 82, 168];

/// 警用红字颜色（GA 36-2018 大红 R03 观感，替换原来的纯红）
const POLICE_RED: [u8; 3] = [232, 24, 32];

/// 新能源渐变绿在现行号牌上的色标（上浅下绿）
const GREEN_CAR_GRADIENT: &[(f32, [f32; 3])] = &[
    (0.00, [235.0, 247.0, 230.0]),
    (0.15, [219.0, 241.0, 211.0]),
    (0.35, [184.0, 228.0, 175.0]),
    (0.55, [150.0, 216.0, 140.0]),
    (0.75, [126.0, 206.0, 120.0]),
    (1.00, [120.0, 205.0, 116.0]),
];

/// 大型新能源号牌左右底色（旧素材为高饱和橙/荧光绿）
const LEGACY_NEV_ORANGE: [u8; 3] = [254, 170, 0];
const LEGACY_NEV_GREEN: [u8; 3] = [19, 215, 109];
const CURRENT_NEV_ORANGE: [u8; 3] = [233, 158, 52];
const CURRENT_NEV_GREEN: [u8; 3] = [120, 205, 116];

#[derive(Clone)]
pub struct PlateGenerator {
    plate_model_dir: PathBuf,
    /// 启动时预缩放并校准好底色的底板（避免每次生成重复读盘/缩放/逐像素上色）
    plate_models: HashMap<String, RgbImage>,
    fonts: HashMap<String, GrayImage>,
    /// GA 36 标准高清字形（白色墨迹蒙版，按需加载；缺失时回退 font_model）
    fonts_hd: HashMap<char, GrayImage>,
    /// 新能源 8 位号牌高清字形（由旧字形平滑放大生成；缺失时回退 green_*）
    fonts_green_hd: HashMap<char, GrayImage>,
    /// 预缩放到 SCENE_W×SCENE_H 的完整车头底图；缺失时回退旧黑底场景
    car_scene: Option<RgbImage>,
}

impl PlateGenerator {
    pub fn new(assets_dir: impl AsRef<Path>) -> Result<Self> {
        let assets = assets_dir.as_ref();
        let plate_model_dir = assets.join("plate_model");
        let font_dir = assets.join("font_model");
        if !plate_model_dir.is_dir() {
            return Err(anyhow!("缺少底板素材目录: {}", plate_model_dir.display()));
        }
        if !font_dir.is_dir() {
            return Err(anyhow!("缺少字符素材目录: {}", font_dir.display()));
        }

        let mut fonts = HashMap::new();
        for entry in std::fs::read_dir(&font_dir).with_context(|| format!("读取 {}", font_dir.display()))? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jpg") {
                continue;
            }
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or_else(|| anyhow!("无效字体文件名: {}", path.display()))?
                .to_string();

            let mut img = image::open(&path)
                .with_context(|| format!("打开字体 {}", path.display()))?
                .to_luma8();

            // 与 Python 预缩放一致（再按 bbox 放大到高清）
            if stem.contains("140") {
                img = imageops::resize(&img, 45, 90, imageops::FilterType::Triangle);
            } else if stem.contains("220") {
                img = imageops::resize(&img, 65, 110, imageops::FilterType::Triangle);
            } else if let Some(ch) = stem.rsplit('_').next() {
                let c = ch.chars().next().unwrap_or('\0');
                if ch.len() == 1 && (DIGITS.contains(&c) || LETTERS.contains(&c)) {
                    img = imageops::resize(&img, 43, 90, imageops::FilterType::Triangle);
                }
            }

            fonts.insert(stem, img);
        }

        let fonts_hd = load_hd_fonts(&assets.join("font_model_hd")).unwrap_or_else(|e| {
            tracing::warn!("高清字形不可用({e})，回退 font_model");
            HashMap::new()
        });
        let fonts_green_hd =
            load_hd_fonts(&assets.join("font_model_green_hd")).unwrap_or_else(|e| {
                tracing::warn!("新能源高清字形不可用({e})，回退 green_* 素材");
                HashMap::new()
            });

        let plate_models = load_plate_models(&plate_model_dir);
        let car_scene = load_car_scene(assets);
        Ok(Self {
            plate_model_dir,
            plate_models,
            fonts,
            fonts_hd,
            fonts_green_hd,
            car_scene,
        })
    }

    /// 生成高清车牌本体（不含场景底）
    pub fn generate_plate_only(&self, plate: &str, bg_color: &str) -> Result<RgbImage> {
        plate_number::validate_plate(plate).map_err(|e| anyhow!(e))?;
        let chars: Vec<char> = plate.chars().collect();
        let length = chars.len();
        let base_h = 140u32;
        let base_w = if length == 7 { 440 } else { 480 };
        let scale = RENDER_SCALE;
        let height = base_h * scale;
        let width = base_w * scale;

        let Some(model) = self.plate_models.get(bg_color) else {
            let model_path = self.plate_model_dir.join(format!("{bg_color}_{base_h}.PNG"));
            return Err(anyhow!("底板不存在: {}", model_path.display()));
        };
        let mut plate_img = if model.dimensions() == (width, height) {
            model.clone()
        } else {
            imageops::resize(model, width, height, imageops::FilterType::Lanczos3)
        };

        let locations = location_data(length, split_id(plate), base_h as i32, scale);

        for (i, ch) in chars.iter().enumerate() {
            let bbox = locations[i];
            let color = plate_char_color(*ch, i, bg_color);
            // 7 位普通号牌用 GA 36 高清字形，8 位新能源用专用高清字形；
            // 素材缺失时回退旧字体，兼容旧版 assets。
            let hd_font = if length == 7 {
                self.fonts_hd.get(ch)
            } else if length == 8 {
                self.fonts_green_hd.get(ch)
            } else {
                None
            };
            if let Some(font) = hd_font {
                paste_font_hd(&mut plate_img, font, bbox, color);
                continue;
            }
            let font = self.load_font_for_char(plate, *ch, base_h)?;
            paste_font(&mut plate_img, font, bbox, color);
        }

        Ok(plate_img)
    }

    /// 默认输出：号牌贴在车头安装位；底图缺失时回退到居中黑底场景。
    pub fn generate(&self, plate: &str, bg_color: &str) -> Result<RgbImage> {
        let plate_img = self.generate_plate_only(plate, bg_color)?;
        Ok(match &self.car_scene {
            Some(scene) => compose_car_scene(scene, &plate_img),
            None => compose_centered_scene(&plate_img),
        })
    }

    /// 无牌车头场景（仅界面预览用）；完整车头底图，底图缺失时返回 None。
    pub fn generate_no_plate(&self) -> Option<RgbImage> {
        self.car_scene.clone()
    }

    pub fn has_car_model(&self) -> bool {
        self.car_scene.is_some()
    }

    fn load_font_for_char(&self, plate: &str, ch: char, base_h: u32) -> Result<&GrayImage> {
        let key = if plate.chars().count() == 8 {
            format!("green_{ch}")
        } else {
            format!("{base_h}_{ch}")
        };
        self.fonts
            .get(&key)
            .ok_or_else(|| anyhow!("缺少字符素材: {key}"))
    }

    pub fn save_image(&self, img: &RgbImage, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        DynamicImage::ImageRgb8(img.clone())
            .save(path)
            .with_context(|| format!("保存 {}", path.display()))?;
        Ok(())
    }

    pub fn encode_png_base64(img: &RgbImage) -> Result<String> {
        use base64::Engine;
        let mut buf = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut buf);
        encoder.write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgb8,
        )?;
        Ok(base64::engine::general_purpose::STANDARD.encode(buf))
    }
}

/// 预加载全部号牌底板：按 3 倍渲染尺寸缩放并完成现行配色校准。
fn load_plate_models(plate_model_dir: &Path) -> HashMap<String, RgbImage> {
    let mut models = HashMap::new();
    for (key, _) in COLOR_OPTIONS {
        let base_w = if key.starts_with("green") { 480 } else { 440 };
        let base_h = 140u32;
        let path = plate_model_dir.join(format!("{key}_{base_h}.PNG"));
        let img = match image::open(&path) {
            Ok(img) => img.to_rgb8(),
            Err(e) => {
                tracing::warn!("底板不可用({e})，跳过 {}：{}", key, path.display());
                continue;
            }
        };
        let mut resized = imageops::resize(
            &img,
            base_w * RENDER_SCALE,
            base_h * RENDER_SCALE,
            imageops::FilterType::Lanczos3,
        );
        recolor_plate_model(&mut resized, key);
        models.insert((*key).to_string(), resized);
    }
    models
}

/// 载入完整车头底图并缩放到场景尺寸；缺失时回退旧黑底场景。
fn load_car_scene(assets: &Path) -> Option<RgbImage> {
    let path = assets.join("car_model").join(CAR_MODEL_FILE);
    match image::open(&path) {
        Ok(img) => Some(imageops::resize(
            &img.to_rgb8(),
            SCENE_W,
            SCENE_H,
            imageops::FilterType::Lanczos3,
        )),
        Err(e) => {
            tracing::warn!(
                "车头底图不可用({e})，回退黑底场景：{}",
                path.display()
            );
            None
        }
    }
}

/// 载入 GA 36 标准高清字形（PNG 白字黑底蒙版）。
fn load_hd_fonts(font_dir: &Path) -> Result<HashMap<char, GrayImage>> {
    if !font_dir.is_dir() {
        return Err(anyhow!("缺少高清字形目录: {}", font_dir.display()));
    }
    let mut fonts = HashMap::new();
    for entry in std::fs::read_dir(font_dir)
        .with_context(|| format!("读取 {}", font_dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("png") {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(|| anyhow!("无效高清字形文件名: {}", path.display()))?;
        let mut chars = stem.chars();
        let ch = match (chars.next(), chars.next()) {
            (Some(ch), None) => ch,
            _ => continue,
        };
        let img = image::open(&path)
            .with_context(|| format!("打开高清字形 {}", path.display()))?
            .to_luma8();
        fonts.insert(ch, img);
    }
    if fonts.is_empty() {
        return Err(anyhow!("高清字形目录为空: {}", font_dir.display()));
    }
    Ok(fonts)
}

/// 当前号牌文字颜色：警/领/首位字母等红字，蓝牌/黑牌白字，其余黑字。
fn plate_char_color(ch: char, index: usize, bg_color: &str) -> Rgb<u8> {
    // 警/领 恒为红色；使馆新式（末位「使」）为白色，旧式（首位「使」）为红色；
    // 军车等以字母开头的号牌，首位字头为红色
    let is_red = ch == '警'
        || ch == '领'
        || (ch == '使' && index == 0)
        || (index == 0 && is_letter(ch));
    if is_red {
        Rgb(POLICE_RED)
    } else if bg_color.contains("blue") || bg_color.contains("black") {
        Rgb([255, 255, 255])
    } else {
        Rgb([0, 0, 0])
    }
}

/// 把旧版底板映射到现行 GA 36-2018 号牌配色，保留白色边框/字符与黑色边框。
fn recolor_plate_model(img: &mut RgbImage, bg_color: &str) {
    match bg_color {
        "blue" => remap_linear(img, LEGACY_BLUE, CURRENT_BLUE, [255, 255, 255]),
        "green_car" => recolor_green_car(img),
        "green_truck" => recolor_green_truck(img),
        _ => {}
    }
}

/// 沿旧底色→目标色方向做线性重映射；旧素材的抗锯齿边缘会自然过渡。
fn remap_linear(img: &mut RgbImage, old_bg: [u8; 3], new_bg: [u8; 3], target: [u8; 3]) {
    let old = old_bg.map(|v| v as f32);
    let new = new_bg.map(|v| v as f32);
    let dst = target.map(|v| v as f32);
    let d = [dst[0] - old[0], dst[1] - old[1], dst[2] - old[2]];
    let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    if dd <= f32::EPSILON {
        return;
    }
    for p in img.pixels_mut() {
        let px = p.0.map(|v| v as f32);
        let t = (((px[0] - old[0]) * d[0]
            + (px[1] - old[1]) * d[1]
            + (px[2] - old[2]) * d[2])
            / dd)
            .clamp(0.0, 1.0);
        let blend = [
            new[0] + (dst[0] - new[0]) * t,
            new[1] + (dst[1] - new[1]) * t,
            new[2] + (dst[2] - new[2]) * t,
        ];
        p.0 = blend.map(|v| v.round().clamp(0.0, 255.0) as u8);
    }
}

/// 返回 (沿 old 方向的比例 k, 到 old 色射线的垂直距离)。
fn project_color(px: [f32; 3], old: [f32; 3]) -> (f32, f32) {
    let denom = old[0] * old[0] + old[1] * old[1] + old[2] * old[2];
    if denom <= f32::EPSILON {
        return (0.0, f32::MAX);
    }
    let k = (px[0] * old[0] + px[1] * old[1] + px[2] * old[2]) / denom;
    let dx = px[0] - k * old[0];
    let dy = px[1] - k * old[1];
    let dz = px[2] - k * old[2];
    (k, (dx * dx + dy * dy + dz * dz).sqrt())
}

fn green_car_gradient(t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    for pair in GREEN_CAR_GRADIENT.windows(2) {
        let (t0, c0) = pair[0];
        let (t1, c1) = pair[1];
        if t <= t1 {
            let k = if t1 > t0 { (t - t0) / (t1 - t0) } else { 0.0 };
            return [
                c0[0] + (c1[0] - c0[0]) * k,
                c0[1] + (c1[1] - c0[1]) * k,
                c0[2] + (c1[2] - c0[2]) * k,
            ];
        }
    }
    GREEN_CAR_GRADIENT
        .last()
        .map(|s| s.1)
        .unwrap_or([120.0, 205.0, 116.0])
}

fn median_rgb(samples: &[[u8; 3]]) -> [u8; 3] {
    let mut out = [0u8; 3];
    for (c, slot) in out.iter_mut().enumerate() {
        let mut vals: Vec<u8> = samples.iter().map(|s| s[c]).collect();
        vals.sort_unstable();
        *slot = vals[vals.len() / 2];
    }
    out
}

/// 小型新能源：旧素材为荧光绿，按现行号牌的浅白→柔绿渐变重映射。
fn recolor_green_car(img: &mut RgbImage) {
    let w = img.width();
    let h = img.height();
    if w < 4 || h < 2 {
        return;
    }
    let sx = (((w as f32) * 0.90).round() as u32).min(w - 1);
    for y in 0..h {
        // 取右侧纯渐变区域的本行底色（避开圆点、标识与边框）
        let mut samples = Vec::with_capacity(5);
        for dx in -2i32..=2 {
            let x = (sx as i32 + dx).clamp(0, w as i32 - 1) as u32;
            samples.push(img.get_pixel(x, y).0);
        }
        let old = median_rgb(&samples);
        if old.iter().copied().max().unwrap_or(0) < 120 {
            continue; // 顶部/底部深色边框
        }
        let target = green_car_gradient(y as f32 / (h - 1) as f32);
        let old_f = old.map(|v| v as f32);
        for x in 0..w {
            let px = img.get_pixel(x, y).0.map(|v| v as f32);
            let (k, resid) = project_color(px, old_f);
            if resid < 46.0 {
                let k = k.clamp(0.0, 1.05);
                img.put_pixel(
                    x,
                    y,
                    Rgb([
                        (k * target[0]).round().clamp(0.0, 255.0) as u8,
                        (k * target[1]).round().clamp(0.0, 255.0) as u8,
                        (k * target[2]).round().clamp(0.0, 255.0) as u8,
                    ]),
                );
            }
        }
    }
}

/// 大型新能源：旧素材左右为高饱和橙/荧光绿，映射到现行标准色。
fn recolor_green_truck(img: &mut RgbImage) {
    let old_a = LEGACY_NEV_ORANGE.map(|v| v as f32);
    let old_b = LEGACY_NEV_GREEN.map(|v| v as f32);
    let new_a = CURRENT_NEV_ORANGE.map(|v| v as f32);
    let new_b = CURRENT_NEV_GREEN.map(|v| v as f32);
    for p in img.pixels_mut() {
        let px = p.0.map(|v| v as f32);
        let (ka, ra) = project_color(px, old_a);
        let (kb, rb) = project_color(px, old_b);
        let (k, new) = if ra <= rb { (ka, new_a) } else { (kb, new_b) };
        if ra.min(rb) < 46.0 {
            let k = k.clamp(0.0, 1.05);
            p.0 = [
                (k * new[0]).round().clamp(0.0, 255.0) as u8,
                (k * new[1]).round().clamp(0.0, 255.0) as u8,
                (k * new[2]).round().clamp(0.0, 255.0) as u8,
            ];
        }
    }
}

/// 号牌按安装位高度等比缩放；7 位与 8 位新能源的宽度差自然保留。
fn plate_target_size(plate_w: u32, plate_h: u32) -> (u32, u32) {
    let target_h = ((SCENE_H as f32) * CAR_PLATE_HEIGHT_RATIO).round() as u32;
    let target_h = target_h.max(1);
    let target_w = ((target_h as f32) * plate_w as f32 / plate_h.max(1) as f32).round() as u32;
    (target_w.max(1), target_h)
}

/// 把车牌贴到车头底图的安装位，并给白边加一圈深色框。
pub fn compose_car_scene(scene: &RgbImage, plate: &RgbImage) -> RgbImage {
    let mut canvas = scene.clone();
    let (target_w, target_h) = plate_target_size(plate.width(), plate.height());
    let resized = imageops::resize(plate, target_w, target_h, imageops::FilterType::Lanczos3);

    let cx = (SCENE_W as f32 * CAR_PLATE_CENTER_X).round() as i64;
    let cy = (SCENE_H as f32 * CAR_PLATE_CENTER_Y).round() as i64;
    let x = cx - target_w as i64 / 2;
    let y = cy - target_h as i64 / 2;

    draw_plate_frame(&mut canvas, x, y, target_w, target_h, 3);
    overlay_plate(&mut canvas, &resized, x, y, plate_corner_radius(target_h));
    canvas
}

/// 圆角矩形覆盖率：1=牌面内，0=牌外，边界 1px 抗锯齿。
fn rounded_rect_coverage(px: f32, py: f32, w: f32, h: f32, r: f32) -> f32 {
    let r = r.min(w * 0.5).min(h * 0.5);
    let qx = (px - w * 0.5).abs() - (w * 0.5 - r);
    let qy = (py - h * 0.5).abs() - (h * 0.5 - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let dist = outside + qx.max(qy).min(0.0) - r;
    (0.5 - dist).clamp(0.0, 1.0)
}

fn plate_corner_radius(plate_h: u32) -> f32 {
    (plate_h as f32 * PLATE_CORNER_RADIUS_RATIO).max(1.0)
}

/// 按圆角裁切贴牌，避免底板素材四角的白底露在车头上。
fn overlay_plate(canvas: &mut RgbImage, plate: &RgbImage, x: i64, y: i64, radius: f32) {
    let w = plate.width();
    let h = plate.height();
    for py in 0..h {
        for px in 0..w {
            let cov = rounded_rect_coverage(
                px as f32 + 0.5,
                py as f32 + 0.5,
                w as f32,
                h as f32,
                radius,
            );
            if cov <= 0.0 {
                continue;
            }
            let dx = x + px as i64;
            let dy = y + py as i64;
            if dx < 0 || dy < 0 || dx as u32 >= canvas.width() || dy as u32 >= canvas.height() {
                continue;
            }
            let (dxu, dyu) = (dx as u32, dy as u32);
            let src = *plate.get_pixel(px, py);
            if cov >= 1.0 {
                canvas.put_pixel(dxu, dyu, src);
            } else {
                let bg = *canvas.get_pixel(dxu, dyu);
                canvas.put_pixel(
                    dxu,
                    dyu,
                    Rgb([
                        (src[0] as f32 * cov + bg[0] as f32 * (1.0 - cov)).round() as u8,
                        (src[1] as f32 * cov + bg[1] as f32 * (1.0 - cov)).round() as u8,
                        (src[2] as f32 * cov + bg[2] as f32 * (1.0 - cov)).round() as u8,
                    ]),
                );
            }
        }
    }
}

/// 在车牌外沿画 pad 像素深色框，模拟原车号牌支架。
fn draw_plate_frame(canvas: &mut RgbImage, x: i64, y: i64, w: u32, h: u32, pad: i64) {
    let color = Rgb([8, 10, 12]);
    let (x0, y0) = (x - pad, y - pad);
    let (x1, y1) = (x + w as i64 + pad, y + h as i64 + pad);
    for yy in y0..y1 {
        for xx in x0..x1 {
            if xx >= x && xx < x + w as i64 && yy >= y && yy < y + h as i64 {
                continue;
            }
            if xx >= 0 && yy >= 0 && (xx as u32) < canvas.width() && (yy as u32) < canvas.height() {
                canvas.put_pixel(xx as u32, yy as u32, color);
            }
        }
    }
}

/// 回退方案：把车牌居中贴到暗色场景，宽度约占画面 72%。
pub fn compose_centered_scene(plate: &RgbImage) -> RgbImage {
    let mut canvas = RgbImage::from_pixel(SCENE_W, SCENE_H, Rgb([18, 22, 28]));
    let target_w = ((SCENE_W as f32) * 0.72).round() as u32;
    let target_h =
        ((target_w as f32) * (plate.height() as f32) / (plate.width() as f32).max(1.0)).round() as u32;
    let target_h = target_h.max(1).min(SCENE_H - 40);
    let target_w = target_w.max(1);
    let resized = imageops::resize(plate, target_w, target_h, imageops::FilterType::Lanczos3);
    let x = ((SCENE_W - target_w) / 2) as i64;
    let y = ((SCENE_H - target_h) / 2) as i64;
    overlay_plate(&mut canvas, &resized, x, y, plate_corner_radius(target_h));
    canvas
}

fn split_id(plate: &str) -> usize {
    if plate.contains('警') {
        1
    } else if plate.contains('使') || plate.contains('领') {
        // 使馆/领馆号牌的分隔点在第 4 字之后，与底板圆点对齐
        4
    } else {
        2
    }
}

fn location_data(length: usize, split_id: usize, base_height: i32, scale: u32) -> Vec<[i32; 4]> {
    let mut location_xy = vec![[0i32; 4]; length];
    let s = scale as i32;
    if base_height == 140 {
        for row in &mut location_xy {
            row[1] = 25 * s;
            row[3] = 115 * s;
        }
        let step_split = if length == 7 { 34 } else { 49 };
        let step_font = if length == 7 { 12 } else { 9 };
        let mut width_font = 45;
        for i in 0..length {
            if i == 0 {
                location_xy[i][0] = 15 * s;
            } else if i == split_id {
                location_xy[i][0] = location_xy[i - 1][2] + step_split * s;
            } else {
                location_xy[i][0] = location_xy[i - 1][2] + step_font * s;
            }
            if length == 8 && i > 0 {
                width_font = 43;
            }
            location_xy[i][2] = location_xy[i][0] + width_font * s;
        }
    }
    location_xy
}

/// 高清字形贴字：直接按蒙版 alpha 混合，边缘平滑无锯齿。
fn paste_font_hd(img: &mut RgbImage, mask: &GrayImage, bbox: [i32; 4], color: Rgb<u8>) {
    let (x1, y1, x2, y2) = (bbox[0], bbox[1], bbox[2], bbox[3]);
    let w = (x2 - x1).max(1) as u32;
    let h = (y2 - y1).max(1) as u32;
    let mask_resized = imageops::resize(mask, w, h, imageops::FilterType::Lanczos3);
    for fy in 0..h {
        for fx in 0..w {
            let alpha = mask_resized.get_pixel(fx, fy)[0] as f32 / 255.0;
            if alpha <= 0.002 {
                continue;
            }
            let dx = x1 as i64 + fx as i64;
            let dy = y1 as i64 + fy as i64;
            if dx < 0 || dy < 0 || dx as u32 >= img.width() || dy as u32 >= img.height() {
                continue;
            }
            let (dxu, dyu) = (dx as u32, dy as u32);
            let bg = *img.get_pixel(dxu, dyu);
            img.put_pixel(
                dxu,
                dyu,
                Rgb([
                    (color[0] as f32 * alpha + bg[0] as f32 * (1.0 - alpha))
                        .round()
                        .clamp(0.0, 255.0) as u8,
                    (color[1] as f32 * alpha + bg[1] as f32 * (1.0 - alpha))
                        .round()
                        .clamp(0.0, 255.0) as u8,
                    (color[2] as f32 * alpha + bg[2] as f32 * (1.0 - alpha))
                        .round()
                        .clamp(0.0, 255.0) as u8,
                ]),
            );
        }
    }
}

fn paste_font(img: &mut RgbImage, font: &GrayImage, bbox: [i32; 4], color: Rgb<u8>) {
    let (x1, y1, x2, y2) = (bbox[0], bbox[1], bbox[2], bbox[3]);
    let w = (x2 - x1).max(1) as u32;
    let h = (y2 - y1).max(1) as u32;
    let font_resized = imageops::resize(font, w, h, imageops::FilterType::Lanczos3);

    // 旧素材为低清二值图：放大后按灰度做平滑 alpha，去掉硬阈值造成的锯齿
    for fy in 0..h {
        for fx in 0..w {
            let px = font_resized.get_pixel(fx, fy)[0] as f32;
            let alpha = ((220.0 - px) / 80.0).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            let dx = x1 as u32 + fx;
            let dy = y1 as u32 + fy;
            if dx >= img.width() || dy >= img.height() {
                continue;
            }
            let bg = *img.get_pixel(dx, dy);
            img.put_pixel(
                dx,
                dy,
                Rgb([
                    (color[0] as f32 * alpha + bg[0] as f32 * (1.0 - alpha))
                        .round()
                        .clamp(0.0, 255.0) as u8,
                    (color[1] as f32 * alpha + bg[1] as f32 * (1.0 - alpha))
                        .round()
                        .clamp(0.0, 255.0) as u8,
                    (color[2] as f32 * alpha + bg[2] as f32 * (1.0 - alpha))
                        .round()
                        .clamp(0.0, 255.0) as u8,
                ]),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assets_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets")
    }

    #[test]
    fn target_size_scales_by_height() {
        let (w7, h7) = plate_target_size(1320, 420);
        let (w8, h8) = plate_target_size(1440, 420);
        assert_eq!(h7, h8);
        assert!(w8 > w7, "8 位号牌应比 7 位更宽：{w8} vs {w7}");
        assert_eq!(h7, (SCENE_H as f32 * CAR_PLATE_HEIGHT_RATIO).round() as u32);
    }

    #[test]
    fn blue_plate_uses_current_color_and_hd_glyphs() {
        let gen = PlateGenerator::new(assets_dir()).expect("assets");
        assert!(gen.fonts_hd.len() >= 70, "高清字形数量不足: {}", gen.fonts_hd.len());
        for ch in ['粤', 'C', '1', '5', '警', '使', '挂', '试'] {
            assert!(gen.fonts_hd.contains_key(&ch), "缺少高清字形: {ch}");
        }

        let plate = gen.generate_plate_only("粤C12345", "blue").expect("plate");
        assert_eq!(plate.width(), 440 * RENDER_SCALE);
        assert_eq!(plate.height(), 140 * RENDER_SCALE);
        // 牌面左侧留白处应为现行蓝底
        assert_eq!(plate.get_pixel(30, 200).0, CURRENT_BLUE);
        // 白色字符/边框仍保持纯白
        assert!(plate.pixels().any(|p| p.0 == [255, 255, 255]));

        // 补了「试」高清字形后可正常生成黄牌
        let trial = gen
            .generate_plate_only("粤B1234试", "yellow")
            .expect("yellow trial plate");
        assert_eq!(trial.width(), 440 * RENDER_SCALE);

        // 新能源 8 位高清字形
        assert!(gen.fonts_green_hd.len() >= 60, "新能源高清字形不足");
        for ch in ['粤', 'A', 'D', '1', '5'] {
            assert!(gen.fonts_green_hd.contains_key(&ch), "缺少新能源高清字形: {ch}");
        }
        let green = gen
            .generate_plate_only("粤AD12345", "green_car")
            .expect("green plate");
        assert_eq!(green.width(), 480 * RENDER_SCALE);
    }

    #[test]
    fn current_palette_and_rounded_mask() {
        // 蓝底旧色 → 现行蓝，白色不变
        let mut img = RgbImage::from_pixel(3, 1, Rgb(LEGACY_BLUE));
        img.put_pixel(1, 0, Rgb([255, 255, 255]));
        img.put_pixel(2, 0, Rgb([128, 141, 189]));
        remap_linear(&mut img, LEGACY_BLUE, CURRENT_BLUE, [255, 255, 255]);
        assert_eq!(img.get_pixel(0, 0).0, CURRENT_BLUE);
        assert_eq!(img.get_pixel(1, 0).0, [255, 255, 255]);
        let mid = img.get_pixel(2, 0).0;
        assert!(mid[0] > CURRENT_BLUE[0] && mid[0] < 255);

        assert_eq!(green_car_gradient(1.0), [120.0, 205.0, 116.0]);
        assert!(green_car_gradient(0.0)[0] > 220.0);

        // 圆角外（车牌四角）不透明度为 0，中心不透明
        assert!(rounded_rect_coverage(0.5, 0.5, 1320.0, 420.0, 30.0) < 0.5);
        assert!(rounded_rect_coverage(660.0, 210.0, 1320.0, 420.0, 30.0) > 0.99);
    }

    #[test]
    fn car_scene_has_plate_and_no_plate_variants() {
        let gen = PlateGenerator::new(assets_dir()).expect("assets");
        assert!(gen.has_car_model(), "缺少 assets/car_model/audi_front.png");

        let with_plate = gen.generate("粤C12345", "blue").expect("generate");
        let no_plate = gen.generate_no_plate().expect("car scene");
        assert_eq!((with_plate.width(), with_plate.height()), (SCENE_W, SCENE_H));
        assert_eq!((no_plate.width(), no_plate.height()), (SCENE_W, SCENE_H));
        assert_ne!(with_plate.as_raw(), no_plate.as_raw());

        // 车牌左上圆角外侧应露出深色支架，而不是底板素材的白角
        let (tw, th) = plate_target_size(1320, 420);
        let x = ((SCENE_W as f32 * CAR_PLATE_CENTER_X).round() as i64) - tw as i64 / 2;
        let y = ((SCENE_H as f32 * CAR_PLATE_CENTER_Y).round() as i64) - th as i64 / 2;
        let corner = with_plate.get_pixel(x as u32, y as u32);
        assert!(
            corner.0.iter().all(|&v| v < 40),
            "圆角外侧露出白底: {:?}",
            corner.0
        );

        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("output/test_无牌.png");
        gen.save_image(&no_plate, &out).expect("save no plate");
    }
}
