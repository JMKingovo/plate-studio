# Plate Studio

中国车牌生成桌面软件（Rust）。图形界面可生成/预览车牌并大字显示号码；内置本机 HTTP API，供其他 AI 或脚本连接。

**不连接任何车场软件。**

## 功能

- 生成蓝牌 / 黄牌 / 新能源绿牌 / 白牌 / 黑牌等单层车牌图片
- 默认输出完整车头场景：号牌按真实比例贴装，保留车灯/中网等车身语境；主预览可切换「无牌」纯车头（仅界面预览）
- 界面大字显示最新车牌号与预览
- 「指定」支持批量输入：每行一个车牌（也支持逗号/空格分隔、自动去重），一次生成多张
- 收藏车牌：按颜色归档、落盘保存，重启不丢；多开实例共享同一份收藏库
- 支持多开：首开默认监听 `18765`，后续多开实例端口自动按 `18766`、`18767`... 依次顺延递增（窗口标题与顶栏同步显示所属端口）
- HTTP API：监听 `0.0.0.0:<端口>`（本机 + 局域网可访问），支持通过 `--port <端口>` 手动指定
- 输出目录默认只保留最近 500 张生成图，启动时清理更早的生成图（可用环境变量 `PLATE_STUDIO_OUTPUT_KEEP` 调整数量，设为 `0` 关闭清理）
- WebSocket 推送：有新车牌或全屏状态变更时实时通知订阅方

## Agent Skill

中文操作规范：`skills/plate-studio/SKILL.md`（原生支持多开探测与分别控制不同实例）。

也可从 [Releases](https://github.com/JMKingovo/plate-studio/releases) 下载 `plate-studio-skills.zip`，解压后将 `plate-studio` 目录放入所用 Agent 的 skills 目录。

| 附件 | 说明 |
|------|------|
| `plate-studio-windows.zip` | Windows 可执行包 |
| `plate-studio-skills.zip` | Agent Skill（中文） |

## 运行

依赖：Rust 1.75+，素材目录 `assets/plate_model`、`assets/font_model`、`assets/font_model_hd` 与 `assets/font_model_green_hd`（已随项目提供；高清字形目录缺失时会自动回退旧字形）。

```bash
cd plate-studio
# 正常启动（默认 18765，再次启动自动使用 18766、18767...）
cargo run --release

# 指定端口启动
cargo run --release -- --port 18888

# 仅 API（无窗口，适合服务器/自动化，支持多开或指定端口）：
cargo run --release -- --api-only
cargo run --release -- --api-only --port 18888
```

## 收藏车库

- 「最近」列表每行右侧的 `+` 把该车牌存入对应颜色的收藏；已收藏显示 `✓`，再点取消。
- 主区域顶部按颜色分页（蓝牌 / 黄牌 / 新能源…），点击切换右栏列表；右栏点车牌即在主预览显示，`×` 移出收藏。
- 重启后收藏仍在；同一安装目录下多开的所有实例共享同一份收藏库，任一侧修改约 1 秒内同步。
- 收藏只保存号码、颜色与图片路径，不复制图片；原图被清理时按 `plate + color` 自动重新出图。
- 数据文件：exe 同级的 `data/saved_plates.json`（`cargo run` 下位于 `target/<profile>/data/`）。收藏仅由界面管理，不提供 HTTP 接口。

## HTTP API

| 方法 | 路径 | 说明 |
|------|------|------|
| GET | `/api/v1` | 自描述索引：全部端点、`color` 枚举、请求示例（Agent 首选） |
| GET | `/health` | 探活 |
| POST | `/api/v1/plates/generate` | 生成车牌 |
| POST | `/api/v1/plates/batch` | 批量随机生成：`{"count":5,"color":"blue"}`（最多 50，带图最多 10） |
| GET | `/api/v1/plates/latest` | 最近一次车牌 |
| GET | `/api/v1/plates?limit=20` | 历史 |
| GET | `/api/v1/ui/fullscreen` | 查询是否全屏 |
| POST | `/api/v1/ui/fullscreen` | 控制全屏：`{"enabled":true}` 或 `{"toggle":true}` |
| WS | `/api/v1/events` | 新车牌 / 全屏变更事件推送 |

### 生成示例

```bash
# 先看自描述索引（端点、颜色枚举、示例一次拿全）
curl -s http://127.0.0.1:18765/api/v1

# 随机蓝牌
curl -s http://127.0.0.1:18765/api/v1/plates/generate \
  -H 'Content-Type: application/json' \
  -d '{"random": true, "color": "blue"}'

# 批量随机 5 张（默认不带图，返回 plates 数组）
curl -s http://127.0.0.1:18765/api/v1/plates/batch \
  -H 'Content-Type: application/json' \
  -d '{"count": 5, "color": "blue"}'

# 指定号码
curl -s http://127.0.0.1:18765/api/v1/plates/generate \
  -H 'Content-Type: application/json' \
  -d '{"plate": "粤C12345", "color": "blue"}'

# 只要元数据、不要 base64
curl -s http://127.0.0.1:18765/api/v1/plates/generate \
  -H 'Content-Type: application/json' \
  -d '{"random": true, "include_image": false}'

curl -s http://127.0.0.1:18765/api/v1/plates/latest

# 全屏控制（需 GUI 正在运行）
curl -s http://127.0.0.1:18765/api/v1/ui/fullscreen \
  -H 'Content-Type: application/json' \
  -d '{"enabled": true}'

curl -s http://127.0.0.1:18765/api/v1/ui/fullscreen
# → {"enabled":true}

# 切换全屏
curl -s http://127.0.0.1:18765/api/v1/ui/fullscreen \
  -H 'Content-Type: application/json' \
  -d '{"toggle": true}'
```

响应字段：`plate`、`color`、`image_path`、`image_base64`（可选）、`created_at`、`source`。

`color` 与号牌格式一一对应，`POST /generate` 会按所选颜色校验，不匹配返回 `400` + `error`：

| color | 格式 | 示例 |
|-------|------|------|
| `blue` | 省 + 字母 + 5 位 | 粤B12345 |
| `yellow` | 省 + 字母 + 5 位，或 省+字母+4位+学/挂/试 | 粤B12345 / 粤B1234学 |
| `green_car` | 省 + 字母 + D/F 等 + 5 位（8 位） | 粤AD12345 |
| `green_truck` | 省 + 字母 + 5 位 + D/F（8 位，D/F 在末位） | 粤A12345D |
| `white` | 省 + 字母 + 4 位 + 警 | 京A1234警 |
| `white_army` | 2 位字母 + 5 位数字 | VA12345 |
| `black` | 粤Z + 4 位 + 港/澳 | 粤Z1234港 |
| `black_shi` | 使馆 6 位数字+使；领馆 省+5 位数字+领 | 123456使 / 沪12345领 |

小型新能源首位字母：纯电 `D`（优先）/`A`/`B`/`C`/`E`，非纯电 `F`（优先）/`G`/`H`/`J`/`K`，并兼容新号段 `L/M/N/P/Q/R/S/T`；末位 `Z` 为自动驾驶专用号段。

### WebSocket

```bash
# 需 websocat 或类似工具
websocat ws://127.0.0.1:18765/api/v1/events
```

推送示例：

```json
{
  "type": "plate_generated",
  "plate": "粤C12345",
  "color": "blue",
  "image_path": ".../output/粤C12345_173000.jpg",
  "ts": "2026-07-30T17:30:00+08:00",
  "source": "api"
}
```

## Windows 构建与打包

```bash
cargo build --release

# 一键生成两个发行包（输出到仓库根目录）
bash scripts/package-windows.sh
```

Windows 下也可直接双击仓库根目录的 `package-windows.bat`，它会自动调用 Git Bash 执行同一脚本，结束后暂停显示结果（打包会覆盖 `dist/` 和两个发行 zip，不改动源码）。

产物：

| 文件 | 内容 |
|------|------|
| `target/release/plate-studio.exe` | 单独运行需保证 `assets/` 与它同级；在仓库内直接运行会自动向上找到根目录的 `assets/` |
| `plate-studio-windows.zip` | `plate-studio.exe` + `assets/` + `output/` + `使用说明.txt` + PathCch 兼容 DLL |
| `plate-studio-skills.zip` | `plate-studio/SKILL.md` |

`scripts/package-windows.sh` 会把 `packaging/api-ms-win-core-path-l1-1-0.dll`（Win7/8 的 PathCch API shim）一起打入发行包，文件缺失时自动跳过。

> **双击 exe 没反应？** release 版是无控制台的 GUI 子系统。请确认 `assets/` 与 exe 同级——目录缺失时启动会弹窗提示，并把详情写到 exe 同级的 `plate-studio-error.log`。

在 Linux 上交叉编译（需安装目标与链接器）：

```bash
rustup target add x86_64-pc-windows-gnu
# Arch 示例：sudo pacman -S mingw-w64-gcc
cargo build --release --target x86_64-pc-windows-gnu
```

分发时打包（等价于脚本做的事）：

```
plate-studio.exe
assets/plate_model/
assets/font_model/
assets/font_model_hd/   # 可选：GA 36 高清字形（缺失时回退 font_model）
assets/font_model_green_hd/  # 可选：新能源 8 位高清字形
output/          # 可空，运行时自动创建
data/            # 可空，收藏库运行时自动创建
api-ms-win-core-path-l1-1-0.dll   # 可选，旧版 Windows 的 PathCch shim
使用说明.txt
```

## 目录

```
plate-studio/
  assets/           # 车牌底板、字符素材与车头底图（car_model/）
  output/           # 生成的图片
  data/             # 收藏库 saved_plates.json（运行时自动创建）
  src/
    main.rs
    app.rs          # egui 界面
    api.rs          # HTTP / WebSocket
    generator.rs    # 图片合成
    plate_number.rs # 号码规则
    saved.rs        # 收藏持久化
    state.rs        # 共享状态
```

## 素材来源

底板与字体素材来自开源项目 [chinese_license_plate_generator](https://github.com/Pengfei8324/chinese_license_plate_generator)；本软件用 Rust 重写了合成与对外 API，不依赖 Python。`assets/font_model_hd` 的高清字形按 GA 36 标准字样提取并做抗锯齿处理，`assets/font_model_green_hd` 由原新能源字形平滑放大生成；蓝牌底色按现行 GA 36-2018 与真实车牌实拍观感校准（替代旧素材偏暗的 2007 标准色），新能源绿牌同步改为现行配色。车头场景底图位于 `assets/car_model/audi_front.png`，由车辆照片裁剪并去除原号牌后生成。
