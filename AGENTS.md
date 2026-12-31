# AGENTS.md

给**在本仓库改代码**的编码 Agent。三条文档分工，不要互相复制：

| 文档 | 读者 |
|------|------|
| `README.md` | 人：安装、运行、API 速查、打包 |
| `skills/plate-studio/SKILL.md` | 调用 API 的 Agent：多开探测、生成、错误处理 |
| `AGENTS.md`（本文件） | 改代码的 Agent：结构、命令、硬约束 |

## 项目是什么

Rust + egui 桌面程序，生成中国机动车号牌图片，并内置 axum HTTP/WebSocket API 供本机/局域网调用。支持多开：首开 18765，后续自动 18766、18767… 端口自增。不连接车场软件、不控制道闸。

## 模块地图

| 文件 | 职责 |
|------|------|
| `src/main.rs` | 启动：CLI（`--api-only` / `--port`）、目录解析、端口预绑定、`fatal()` 错误出口 |
| `src/app.rs` | egui 界面（手绘控件、主题、收藏右栏、全屏、批量指定）；只关心展示，不直接合成图片 |
| `src/api.rs` | axum 路由、`do_generate` 唯一生成入口、WebSocket 广播、API 索引与批量端点 |
| `src/generator.rs` | 图片合成：底板缩放、字形硬贴、1280×720 车头场景贴牌；`COLOR_OPTIONS` 定义 |
| `src/plate_number.rs` | 号牌随机生成、格式校验、按号码推断底色 |
| `src/saved.rs` | 收藏库持久化（`data/saved_plates.json`），多实例合并写 |
| `src/state.rs` | 进程内共享状态：`latest`、100 条历史、日志、广播通道 |
| `src/netutil.rs` | 局域网 IP 探测（排除 TUN/docker 等虚拟网卡） |
| `assets/` | 底板、字形与车头底图素材，**二进制，不要改** |
| `packaging/` | 发行包附带的可选 PathCch 兼容 DLL |
| `scripts/package-windows.sh` | 一键打两个发行 zip |

## 常用命令

```bash
cargo build --release              # 产物 target/release/plate-studio.exe
cargo test                         # 需要 assets/；会往 output/ 写测试图（已 gitignore）
cargo run -- --api-only            # 无窗口，仅 API
cargo run -- --port 18888          # 指定端口
bash scripts/package-windows.sh    # 生成 plate-studio-windows.zip / plate-studio-skills.zip
```

## 硬约束（改之前先看）

1. **生成逻辑只有一个入口**：`api::do_generate`。GUI 走 `generate_from_gui`，HTTP 走 handler，二者最终都调它。新增加生成路径时必须复用它，不要把合成逻辑抄到别处。
2. **收藏库并发安全**：`saved.rs` 每次写都要「先读盘 → 合并 → 写进程唯一 tmp → rename」。多开实例共享同一文件，省掉任何一步都会丢数据或产生半截 JSON。轮询 `reload_if_changed()` 负责跨实例同步。
3. **端口**：`state::DEFAULT_PORT` 起自增（最多 +100）。绑定发生在 `main` 里、GUI 启动前，`AppState`/窗口标题/输出文件名都依赖实际端口。测试会占用端口，不要假设 18765 总是空闲。
4. **输出文件名**：`{车牌}_{时分秒_毫秒}_{端口}.png`（`api::output_image_path`）。毫秒和端口都用来防多开覆盖，不要简化。
5. **release 无控制台**：`#![cfg_attr(..., windows_subsystem = "windows")]`。启动期错误必须走 `main::fatal()`（弹窗 + `plate-studio-error.log`），只 `eprintln!` 用户看不到。
6. **素材路径**：`resolve_assets_dir()` 依次找 exe 同级、CWD、`exe/../../assets`（开发态的 target 目录）。改动时保持这套回退，否则双击 target 下的 exe 会静默失败。
7. **展示与生成解耦**：GUI 的 `display` 可以指向收藏项，不能假设它等于 `state.latest`；`latest` 只代表最近一次生成。
8. **异步生成**：GUI 通过 `std::sync::mpsc` + `ctx.request_repaint()` 回传结果，不要在 `update()` 里 `block_on` 合成图片，会卡界面。
9. **号牌格式按颜色校验**：`plate_number.rs` 里每种 `color` 有独立的 `is_valid_*`，`validate_plate_for_color` 是 GUI 与 API 的唯一入口。新增/调整格式时要同步改：对应 `is_valid_*`、`generate_random` 的生成分支、`random_colors_are_self_consistent` 测试，以及 README/SKILL 的格式表。生成器只能渲染 `assets/font_model` / `font_model_green_hd`（8 位新能源）与 `assets/font_model_hd`（7 位标准字形，含「试」）里已有的字符。
10. **车头场景安装位**：`generator.rs` 顶部的 `CAR_PLATE_*` 常量是按 `assets/car_model/audi_front.png` 量取的。有牌/无牌均使用完整车头取景，号牌按真实比例贴装（不要裁到车牌附近放大，否则车牌相对车身过大，识别器容易拒识）；换车头底图必须同步重测安装位，否则号牌会贴偏。底图缺失时自动回退旧黑底场景。
11. **中文一致性**：界面文案、注释、文档都用中文；`color` 键（`blue`/`green_car`/…）是 API 契约，不要改成中文。

## 测试约定

- 单测在各自模块底部（`saved.rs`、`generator.rs`、`main.rs`）；涉及图片的测试依赖 `assets/`，缺素材会失败。
- 新增外部行为（端点、请求字段、文件格式）时补一个纯函数级测试，避免为了测试去起 HTTP 服务。
- 提交前至少跑 `cargo test`，要求 `cargo check` 无警告。

## 不要碰

- `assets/`（底板、字形与车头底图二进制）
- `output/`（运行时产物）
- `dist/`、`plate-studio-windows.zip`、`plate-studio-skills.zip`（打包产物）
- `target/`、`.zcode/`
