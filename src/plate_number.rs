//! 中国车牌号码随机生成与颜色推断

use rand::seq::IndexedRandom;
use rand::Rng;

pub const PROVINCES: &[&str] = &[
    "京", "津", "冀", "晋", "蒙", "辽", "吉", "黑", "沪", "苏", "浙", "皖", "闽", "赣", "鲁",
    "豫", "鄂", "湘", "粤", "桂", "琼", "渝", "川", "贵", "云", "藏", "陕", "甘", "青", "宁",
    "新",
];

pub const DIGITS: &[char] = &['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];

/// 英文，不含 I、O
pub const LETTERS: &[char] = &[
    'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'J', 'K', 'L', 'M', 'N', 'P', 'Q', 'R', 'S', 'T',
    'U', 'V', 'W', 'X', 'Y', 'Z',
];

pub fn is_letter(ch: char) -> bool {
    LETTERS.contains(&ch)
}

fn random_digit(rng: &mut impl Rng) -> char {
    *DIGITS.choose(rng).unwrap()
}

fn random_letter(rng: &mut impl Rng) -> char {
    *LETTERS.choose(rng).unwrap()
}

fn random_alnum(rng: &mut impl Rng) -> char {
    let pool: Vec<char> = DIGITS.iter().chain(LETTERS.iter()).copied().collect();
    *pool.choose(rng).unwrap()
}

fn is_province(ch: char) -> bool {
    PROVINCES.iter().any(|p| p.chars().next() == Some(ch))
}

fn is_alnum_plate_char(ch: char) -> bool {
    DIGITS.contains(&ch) || is_letter(ch)
}

/// 普通车牌后 5 位序号：以数字为主，避免「字母乱炖」导致识别器拒识
fn generate_serial5(rng: &mut impl Rng) -> String {
    let mut s = String::new();
    let roll: f64 = rng.random();
    if roll < 0.55 {
        // 全数字：粤B12345
        for _ in 0..5 {
            s.push(random_digit(rng));
        }
    } else if roll < 0.85 {
        // 首位字母 + 4 数字：粤BA1234
        s.push(random_letter(rng));
        for _ in 0..4 {
            s.push(random_digit(rng));
        }
    } else {
        // 夹杂 1 个字母：粤B12A34
        let letter_pos = rng.random_range(0..5);
        for i in 0..5 {
            if i == letter_pos {
                s.push(random_letter(rng));
            } else {
                s.push(random_digit(rng));
            }
        }
    }
    s
}

/// 新能源后 5 位序号（D/F 之后）：数字为主
fn generate_green_serial5(rng: &mut impl Rng) -> String {
    let mut s = String::new();
    let roll: f64 = rng.random();
    if roll < 0.7 {
        for _ in 0..5 {
            s.push(random_digit(rng));
        }
    } else if roll < 0.9 {
        let letter_pos = rng.random_range(0..5);
        for i in 0..5 {
            if i == letter_pos {
                s.push(random_letter(rng));
            } else {
                s.push(random_digit(rng));
            }
        }
    } else {
        for _ in 0..5 {
            s.push(random_alnum(rng));
        }
    }
    s
}

/// 普通民用号牌：省简称 + 发牌机关代号(字母) + 序号
pub fn generate_blue(rng: &mut impl Rng, length: usize) -> String {
    assert!(length >= 2);
    let mut s = String::new();
    s.push_str(PROVINCES.choose(rng).unwrap());
    s.push(random_letter(rng));
    if length == 7 {
        s.push_str(&generate_serial5(rng));
    } else {
        for _ in 2..length {
            s.push(random_alnum(rng));
        }
    }
    s
}

/// 小型新能源首位字母：纯电 D(优先)/A/B/C/E/P…，非纯电 F(优先)/G/H/J/K/L/M/N
/// （D/F 号段用尽后各地陆续启用新字母，见 GA 36-2018 及后续号段公告）
pub const NEV_SMALL_PREFIX: &[char] = &[
    'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'J', 'K', 'L', 'M', 'N', 'P', 'Q', 'R', 'S', 'T',
];

/// 小型新能源：省 + 字母 + D/F 等 + 5 位序号
pub fn generate_green_car(rng: &mut impl Rng) -> String {
    let mut s = String::new();
    s.push_str(PROVINCES.choose(rng).unwrap());
    s.push(random_letter(rng));
    s.push(*['D', 'F'].choose(rng).unwrap());
    s.push_str(&generate_green_serial5(rng));
    s
}

/// 大型新能源：省 + 字母 + 5 位序号 + D/F（D/F 在末位）
pub fn generate_green_large(rng: &mut impl Rng) -> String {
    let mut s = String::new();
    s.push_str(PROVINCES.choose(rng).unwrap());
    s.push(random_letter(rng));
    for _ in 0..5 {
        s.push(random_alnum(rng));
    }
    s.push(*['D', 'F'].choose(rng).unwrap());
    s
}

/// 军车：2 位字母 + 5 位数字
pub fn generate_military(rng: &mut impl Rng) -> String {
    let mut s = String::new();
    s.push(random_letter(rng));
    s.push(random_letter(rng));
    for _ in 0..5 {
        s.push(random_digit(rng));
    }
    s
}

fn plate_chars(plate: &str) -> Vec<char> {
    plate.chars().collect()
}

fn all_alnum(chars: &[char]) -> bool {
    chars.iter().all(|c| is_alnum_plate_char(*c))
}

fn all_digits(chars: &[char]) -> bool {
    chars.iter().all(|c| DIGITS.contains(c))
}

/// 小型新能源：省+字母+[D/A/B/C/E/F/G/H/J/K/L/M/N/P/Q/R/S/T]+5位
pub fn is_valid_green_small(plate: &str) -> bool {
    let c = plate_chars(plate);
    c.len() == 8
        && is_province(c[0])
        && is_letter(c[1])
        && NEV_SMALL_PREFIX.contains(&c[2])
        && all_alnum(&c[3..])
}

/// 大型新能源：省+字母+5位+D/F（D/F 在末位）
pub fn is_valid_green_large(plate: &str) -> bool {
    let c = plate_chars(plate);
    c.len() == 8
        && is_province(c[0])
        && is_letter(c[1])
        && all_alnum(&c[2..7])
        && matches!(c[7], 'D' | 'F')
}

/// 新能源（小型或大型）通用校验
pub fn is_valid_green_plate(plate: &str) -> bool {
    is_valid_green_small(plate) || is_valid_green_large(plate)
}

/// 普通民用蓝牌 / 大型汽车：省 + 字母 + 5 位序号
pub fn is_valid_blue_plate(plate: &str) -> bool {
    let c = plate_chars(plate);
    c.len() == 7 && is_province(c[0]) && is_letter(c[1]) && all_alnum(&c[2..])
}

/// 黄牌：大型汽车，或 学/挂/试 专用车（末位后缀）
pub fn is_valid_yellow_plate(plate: &str) -> bool {
    let c = plate_chars(plate);
    if c.len() != 7 || !is_province(c[0]) || !is_letter(c[1]) {
        return false;
    }
    if all_alnum(&c[2..]) {
        return true;
    }
    matches!(c[6], '学' | '挂' | '试') && all_alnum(&c[2..6])
}

/// 警车：省 + 字母 + 4 位序号 + 警
pub fn is_valid_police_plate(plate: &str) -> bool {
    let c = plate_chars(plate);
    c.len() == 7 && is_province(c[0]) && is_letter(c[1]) && all_alnum(&c[2..6]) && c[6] == '警'
}

/// 军车：2 位字母 + 5 位数字
pub fn is_valid_military_plate(plate: &str) -> bool {
    let c = plate_chars(plate);
    c.len() == 7 && is_letter(c[0]) && is_letter(c[1]) && all_digits(&c[2..])
}

/// 使领馆：使馆 6 位数字+使（2017 后现行）或 使+6 位（旧）；
/// 领馆 省+5 位数字+领
pub fn is_valid_diplomatic_plate(plate: &str) -> bool {
    let c = plate_chars(plate);
    if c.len() != 7 {
        return false;
    }
    if c[6] == '使' && all_digits(&c[..6]) {
        return true;
    }
    if c[0] == '使' && all_alnum(&c[1..]) {
        return true;
    }
    is_province(c[0]) && all_digits(&c[1..6]) && c[6] == '领'
}

/// 港澳出入境：粤Z + 4 位 + 港/澳
pub fn is_valid_gangao_plate(plate: &str) -> bool {
    let c = plate_chars(plate);
    c.len() == 7
        && c[0] == '粤'
        && c[1] == 'Z'
        && all_alnum(&c[2..6])
        && matches!(c[6], '港' | '澳')
}

/// 根据车牌号推断底板颜色（v1 单层常用色）
pub fn infer_bg_color(plate: &str) -> String {
    let n = plate.chars().count();
    if n == 8 {
        return if is_valid_green_large(plate) {
            "green_truck"
        } else {
            "green_car"
        }
        .into();
    }
    if plate.contains('警') {
        return "white".into();
    }
    if plate.contains('使') || plate.contains('领') {
        return "black_shi".into();
    }
    if plate.contains('港') || plate.contains('澳') {
        return "black".into();
    }
    if plate.contains('学') || plate.contains('挂') || plate.contains('试') {
        return "yellow".into();
    }
    if is_valid_military_plate(plate) {
        return "white_army".into();
    }
    "blue".into()
}

/// 随机生成车牌号 + 颜色
pub fn generate_random(rng: &mut impl Rng, prefer_color: Option<&str>) -> (String, String) {
    if let Some(color) = prefer_color {
        let plate = match color {
            "green_car" => generate_green_car(rng),
            "green_truck" => generate_green_large(rng),
            "yellow" => {
                let mut p = generate_blue(rng, 7);
                if rng.random_bool(0.35) {
                    // 黄牌专用后缀：学/挂/试（均有高清字形）
                    let suffix = *['学', '挂', '试'].choose(rng).unwrap();
                    let chars: Vec<char> = p.chars().collect();
                    p = chars[..6].iter().collect::<String>();
                    p.push(suffix);
                }
                p
            }
            "white" => {
                let p = generate_blue(rng, 7);
                let chars: Vec<char> = p.chars().collect();
                chars[..6].iter().collect::<String>() + "警"
            }
            "white_army" => generate_military(rng),
            "black" => {
                let mut s = String::from("粤Z");
                for _ in 0..4 {
                    s.push(random_alnum(rng));
                }
                s.push(if rng.random_bool(0.5) { '港' } else { '澳' });
                s
            }
            "black_shi" => {
                if rng.random_bool(0.7) {
                    // 使馆：6 位数字 + 使
                    let mut s = String::new();
                    for _ in 0..6 {
                        s.push(random_digit(rng));
                    }
                    s.push('使');
                    s
                } else {
                    // 领馆：省 + 5 位数字 + 领
                    let mut s = String::new();
                    s.push_str(PROVINCES.choose(rng).unwrap());
                    for _ in 0..5 {
                        s.push(random_digit(rng));
                    }
                    s.push('领');
                    s
                }
            }
            "blue" => generate_blue(rng, 7),
            // 未知颜色按默认随机，避免返回不存在的颜色键
            _ => return generate_random(rng, None),
        };
        return (plate, color.to_string());
    }

    if rng.random_bool(0.35) {
        let plate = generate_green_car(rng);
        return (plate, "green_car".into());
    }

    let plate = generate_blue(rng, 7);
    let color = infer_bg_color(&plate);
    (plate, color)
}

/// 解析界面里的批量车牌输入：换行、逗号、空格等分隔，去重并保持顺序。
/// 同时去掉号牌展示里常见的「·」分隔点（如 粤C·12345 → 粤C12345）。
pub fn parse_plate_list(input: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    input
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | ';' | '；' | '、'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.replace('·', "").replace('•', ""))
        .filter(|s| !s.is_empty())
        .filter(|s| seen.insert(s.clone()))
        .collect()
}

pub fn validate_plate(plate: &str) -> Result<(), String> {
    let n = plate.chars().count();
    if !(7..=8).contains(&n) {
        return Err(format!("车牌长度应为 7 或 8，当前为 {n}"));
    }
    if n == 8 {
        if !is_valid_green_plate(plate) {
            return Err(
                "新能源车牌格式：小型 省+字母+D/F 等+5位（粤AD12345），大型 省+字母+5位+D/F（粤A12345D）".into(),
            );
        }
        return Ok(());
    }
    if is_valid_blue_plate(plate)
        || is_valid_yellow_plate(plate)
        || is_valid_police_plate(plate)
        || is_valid_military_plate(plate)
        || is_valid_diplomatic_plate(plate)
        || is_valid_gangao_plate(plate)
    {
        return Ok(());
    }
    Err(
        "车牌格式不正确：普通 省+字母+5位；军车 2 字母+5 数字；或 警/学/挂/试/使/领/港/澳 专用格式"
            .into(),
    )
}

/// 校验颜色键是否属于 `COLOR_OPTIONS`（与底板素材一致）。
pub fn validate_color(color: &str) -> Result<(), String> {
    if crate::generator::COLOR_OPTIONS
        .iter()
        .any(|(key, _)| *key == color)
    {
        return Ok(());
    }
    let keys = crate::generator::COLOR_OPTIONS
        .iter()
        .map(|(key, _)| *key)
        .collect::<Vec<_>>()
        .join(" / ");
    Err(format!("未知颜色「{color}」，可选：{keys}"))
}

/// 校验号码格式 + 与所选颜色是否匹配，供界面与 API 共用。
/// 每种颜色按自己的真实格式校验，提示文案也随之不同。
pub fn validate_plate_for_color(plate: &str, color: &str) -> Result<(), String> {
    validate_color(color)?;
    let n = plate.chars().count();
    if n != 7 && n != 8 {
        return Err(format!("车牌长度应为 7 或 8，当前为 {n}"));
    }
    if color.starts_with("green") {
        if n != 8 {
            return Err(format!("新能源号牌应为 8 位（省+字母+序号），当前 {n} 位"));
        }
    } else if n == 8 {
        return Err("8 位号牌属于新能源，请把颜色改为「新能源」或「新能源卡」".into());
    }

    let (ok, hint) = match color {
        "blue" => (
            is_valid_blue_plate(plate),
            "普通号牌格式：省+字母+5位（字母数字，不含 I/O），如 粤B12345",
        ),
        "yellow" => (
            is_valid_yellow_plate(plate),
            "黄牌格式：省+字母+5位，或 省+字母+4位+学/挂/试，如 粤B12345 / 粤B1234学",
        ),
        "green_car" => (
            is_valid_green_small(plate),
            "新能源（小型）格式：省+字母+D/F 等+5位，如 粤AD12345 / 粤AF12K34",
        ),
        "green_truck" => (
            is_valid_green_large(plate),
            "新能源（大型）格式：省+字母+5位+D/F（D/F 在末位），如 粤A12345D",
        ),
        "white" => (
            is_valid_police_plate(plate),
            "警车号牌格式：省+字母+4位+警，如 京A1234警",
        ),
        "white_army" => (
            is_valid_military_plate(plate),
            "军车号牌格式：2 位字母+5 位数字，如 VA12345",
        ),
        "black" => (
            is_valid_gangao_plate(plate),
            "港澳号牌格式：粤Z+4位+港/澳，如 粤Z1234港",
        ),
        "black_shi" => (
            is_valid_diplomatic_plate(plate),
            "使领馆号牌：使馆 6 位数字+使（如 123456使），领馆 省+5 位数字+领（如 沪12345领）",
        ),
        _ => return validate_plate(plate),
    };
    if ok {
        Ok(())
    } else {
        Err(hint.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_must_match_plate_length() {
        assert!(validate_plate_for_color("粤AD12345", "green_car").is_ok());
        assert!(validate_plate_for_color("粤A12345D", "green_truck").is_ok());
        assert!(validate_plate_for_color("粤C12345", "blue").is_ok());

        // 7 位配新能源、8 位配普通色都应报错
        assert!(validate_plate_for_color("粤C12345", "green_car").is_err());
        assert!(validate_plate_for_color("粤AD12345", "green_truck").is_err());
        assert!(validate_plate_for_color("粤AD12345", "blue").is_err());
        assert!(validate_plate_for_color("粤AD12345", "white").is_err());
    }

    #[test]
    fn each_color_has_its_own_format() {
        // 小型新能源新号段（D/F 之外）
        assert!(validate_plate_for_color("粤AA12345", "green_car").is_ok());
        assert!(validate_plate_for_color("粤AG12345", "green_car").is_ok());
        assert!(validate_plate_for_color("粤AZ12345", "green_car").is_err());
        // 大型新能源 D/F 必须在末位
        assert!(validate_plate_for_color("粤A12345F", "green_truck").is_ok());
        assert!(validate_plate_for_color("粤A1234D5", "green_truck").is_err());

        // 黄牌：普通 + 学/挂/试
        assert!(validate_plate_for_color("粤B12345", "yellow").is_ok());
        assert!(validate_plate_for_color("粤B1234学", "yellow").is_ok());
        assert!(validate_plate_for_color("粤B1234挂", "yellow").is_ok());
        assert!(validate_plate_for_color("粤B1234警", "yellow").is_err());

        // 警车必须带「警」
        assert!(validate_plate_for_color("京A1234警", "white").is_ok());
        assert!(validate_plate_for_color("京A12345", "white").is_err());

        // 军车 2 字母 + 5 数字
        assert!(validate_plate_for_color("VA12345", "white_army").is_ok());
        assert!(validate_plate_for_color("粤A12345", "white_army").is_err());

        // 港澳 粤Z + 4 位 + 港/澳
        assert!(validate_plate_for_color("粤Z1234港", "black").is_ok());
        assert!(validate_plate_for_color("粤A1234港", "black").is_err());

        // 使馆（新/旧）与领馆
        assert!(validate_plate_for_color("123456使", "black_shi").is_ok());
        assert!(validate_plate_for_color("使123456", "black_shi").is_ok());
        assert!(validate_plate_for_color("沪12345领", "black_shi").is_ok());
        assert!(validate_plate_for_color("沪A12345", "black_shi").is_err());
    }

    #[test]
    fn invalid_plate_reports_actionable_message() {
        // 新能源第 2 位不是字母
        let err = validate_plate_for_color("粤2D12345", "green_car").unwrap_err();
        assert!(err.contains("D/F"), "{err}");

        // 7 位选了新能源
        let err = validate_plate_for_color("粤A12345", "green_car").unwrap_err();
        assert!(err.contains("8 位"), "{err}");

        // 8 位选了普通色
        let err = validate_plate_for_color("粤AD12345", "blue").unwrap_err();
        assert!(err.contains("新能源"), "{err}");
    }

    #[test]
    fn random_colors_are_self_consistent() {
        let mut rng = rand::rng();
        for color in [
            "blue",
            "yellow",
            "green_car",
            "green_truck",
            "white",
            "white_army",
            "black",
            "black_shi",
        ] {
            for _ in 0..20 {
                let (plate, c) = generate_random(&mut rng, Some(color));
                assert_eq!(c, color);
                assert!(
                    validate_plate_for_color(&plate, color).is_ok(),
                    "{color} 生成了不合法号码: {plate}"
                );
            }
        }
    }

    #[test]
    fn unknown_color_is_rejected() {
        assert!(validate_color("blue").is_ok());
        let err = validate_plate_for_color("粤C12345", "purple").unwrap_err();
        assert!(err.contains("未知颜色"), "{err}");
        // 随机路径遇到未知颜色也应返回真实存在的颜色键
        let mut rng = rand::rng();
        let (plate, color) = generate_random(&mut rng, Some("purple"));
        assert!(validate_color(&color).is_ok(), "{color}");
        assert!(validate_plate_for_color(&plate, &color).is_ok(), "{plate}/{color}");
    }

    #[test]
    fn parse_plate_list_handles_separators_and_duplicates() {
        let input = "粤C12345\n粤B67890, 粤AD12345；粤C12345\t粤B67890";
        assert_eq!(
            parse_plate_list(input),
            vec!["粤C12345", "粤B67890", "粤AD12345"]
        );
        // 号牌展示里的分隔点应被去掉
        assert_eq!(parse_plate_list("粤C·12345"), vec!["粤C12345"]);
        assert!(parse_plate_list("  \n ,；、 ").is_empty());
    }
}
