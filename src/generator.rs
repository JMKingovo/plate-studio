//! 车牌图片合成（复用 plate_model / font_model / car_model 素材）
//! 高清硬贴字 + 车头场景贴牌（便于相机识别）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use image::{imageops, DynamicImage, GrayImage, ImageEncoder, Rgb, RgbImage};

use crate::plate_number::{self, is_letter, DIGITS, LETTERS};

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

/// 贴牌模式的车头裁剪区（相对 audi_front.png 的像素坐标），裁到车牌附近放大号牌
const CAR_ZOOM_RECT: (u32, u32, u32, u32) = (108, 55, 500, 281);

/// 号牌安装位（基于裁剪后的车头画面量取的归一化坐标）
const CAR_PLATE_CENTER_X: f32 = 0.5000;
const CAR_PLATE_CENTER_Y: f32 = 0.5854;
const CAR_PLATE_HEIGHT_RATIO: f32 = 0.3667;

#[derive(Clone)]
pub struct PlateGenerator {
    plate_model_dir: PathBuf,
    fonts: HashMap<String, GrayImage>,
    /// 预缩放到 SCENE_W×SCENE_H 的贴牌用车头底图；缺失时回退旧黑底场景
    car_scene: Option<RgbImage>,
    /// 完整车头底图，用于无牌预览，避免放大车牌附近的修补痕迹
    car_scene_wide: Option<RgbImage>,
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

        let (car_scene, car_scene_wide) = load_car_scenes(assets);
        Ok(Self {
            plate_model_dir,
            fonts,
            car_scene,
            car_scene_wide,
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

        let model_path = self.plate_model_dir.join(format!("{bg_color}_{base_h}.PNG"));
        if !model_path.exists() {
            return Err(anyhow!("底板不存在: {}", model_path.display()));
        }
        let plate_img = image::open(&model_path)
            .with_context(|| format!("打开底板 {}", model_path.display()))?
            .to_rgb8();
        let mut plate_img =
            imageops::resize(&plate_img, width, height, imageops::FilterType::Lanczos3);

        let locations = location_data(length, split_id(plate), base_h as i32, scale);

        for (i, ch) in chars.iter().enumerate() {
            let font = self.load_font_for_char(plate, *ch, base_h)?;
            let bbox = locations[i];
            // 警/领 恒为红色；使馆新式（末位「使」）为白色，旧式（首位「使」）为红色；
            // 军车等以字母开头的号牌，首位字头为红色
            let is_red = *ch == '警'
                || *ch == '领'
                || (*ch == '使' && i == 0)
                || (i == 0 && is_letter(*ch));
            paste_font(&mut plate_img, font, bbox, bg_color, is_red);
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

    /// 无牌车头场景（仅界面预览用）；保留完整车头，底图缺失时返回 None。
    pub fn generate_no_plate(&self) -> Option<RgbImage> {
        self.car_scene_wide.clone()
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

/// 载入车头底图：贴牌用紧凑裁剪，无牌预览保留完整车头；缺失时回退旧黑底场景。
fn load_car_scenes(assets: &Path) -> (Option<RgbImage>, Option<RgbImage>) {
    let path = assets.join("car_model").join(CAR_MODEL_FILE);
    let full = match image::open(&path) {
        Ok(img) => img.to_rgb8(),
        Err(e) => {
            tracing::warn!(
                "车头底图不可用({e})，回退黑底场景：{}",
                path.display()
            );
            return (None, None);
        }
    };

    let wide = imageops::resize(&full, SCENE_W, SCENE_H, imageops::FilterType::Lanczos3);
    let (x, y, w, h) = CAR_ZOOM_RECT;
    if x.saturating_add(w) > full.width() || y.saturating_add(h) > full.height() {
        tracing::warn!(
            "车头底图尺寸 {}x{} 与裁剪参数不符，贴牌模式回退完整图",
            full.width(),
            full.height()
        );
        return (Some(wide.clone()), Some(wide));
    }

    let zoom = imageops::crop_imm(&full, x, y, w, h).to_image();
    let zoomed = imageops::resize(&zoom, SCENE_W, SCENE_H, imageops::FilterType::Lanczos3);
    (Some(zoomed), Some(wide))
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
    imageops::overlay(&mut canvas, &resized, x, y);
    canvas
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
    imageops::overlay(&mut canvas, &resized, x, y);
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

fn paste_font(img: &mut RgbImage, font: &GrayImage, bbox: [i32; 4], bg_color: &str, is_red: bool) {
    let (x1, y1, x2, y2) = (bbox[0], bbox[1], bbox[2], bbox[3]);
    let w = (x2 - x1).max(1) as u32;
    let h = (y2 - y1).max(1) as u32;
    let font_resized = imageops::resize(font, w, h, imageops::FilterType::Lanczos3);

    let color = if is_red {
        Rgb([255, 0, 0])
    } else if bg_color.contains("blue") || bg_color.contains("black") {
        Rgb([255, 255, 255])
    } else {
        Rgb([0, 0, 0])
    };

    // 硬阈值贴字（清晰锐利），边缘用轻度 alpha 仅抗锯齿
    for fy in 0..h {
        for fx in 0..w {
            let px = font_resized.get_pixel(fx, fy)[0];
            if px >= 200 {
                continue;
            }
            let dx = x1 as u32 + fx;
            let dy = y1 as u32 + fy;
            if dx >= img.width() || dy >= img.height() {
                continue;
            }
            if px < 160 {
                img.put_pixel(dx, dy, color);
            } else {
                // 窄边缘抗锯齿，保持主体清晰
                let alpha = (200u16.saturating_sub(px as u16)) as f32 / 40.0;
                let alpha = alpha.clamp(0.0, 1.0);
                let bg = img.get_pixel(dx, dy);
                img.put_pixel(
                    dx,
                    dy,
                    Rgb([
                        ((color[0] as f32) * alpha + (bg[0] as f32) * (1.0 - alpha)) as u8,
                        ((color[1] as f32) * alpha + (bg[1] as f32) * (1.0 - alpha)) as u8,
                        ((color[2] as f32) * alpha + (bg[2] as f32) * (1.0 - alpha)) as u8,
                    ]),
                );
            }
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
    fn car_scene_has_plate_and_no_plate_variants() {
        let gen = PlateGenerator::new(assets_dir()).expect("assets");
        assert!(gen.has_car_model(), "缺少 assets/car_model/audi_front.png");

        let with_plate = gen.generate("粤C12345", "blue").expect("generate");
        let no_plate = gen.generate_no_plate().expect("car scene");
        assert_eq!((with_plate.width(), with_plate.height()), (SCENE_W, SCENE_H));
        assert_eq!((no_plate.width(), no_plate.height()), (SCENE_W, SCENE_H));
        assert_ne!(with_plate.as_raw(), no_plate.as_raw());

        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("output/test_无牌.png");
        gen.save_image(&no_plate, &out).expect("save no plate");
    }
}
