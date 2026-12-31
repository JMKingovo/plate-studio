---
name: plate-studio
category: 车场现场与设备
description: >-
  操作 Plate Studio（中国机动车号牌图像生成软件，默认端口 18765，多开自动递增 18766、18767...）。
  在生成/更换号牌、控制指定窗口全屏、探测在线实例、查询最近与历史记录、或对接脚本与 Agent 时使用。
  触发词：plate-studio、车牌生成、号牌 API、多开实例、18765。
examples:
  - "生成一块蓝牌 :: /plate-studio 生成 粤C12345 blue :: 默认 127.0.0.1:18765，返回 plate/color/image_path"
  - "随机生成新能源牌 :: /plate-studio 随机生成 green_car :: 不指定号码，自动化建议 include_image 设 false"
  - "指定 18766 窗口生成 :: /plate-studio 18766 生成 粤C12345 :: 多开按端口定位，全屏只作用于该实例"
  - "批量生成 10 张 :: /plate-studio 批量生成 10 张 blue :: 走 /api/v1/plates/batch，count 上限 50"
  - "查最近生成记录 :: /plate-studio 查最近记录 :: GET /api/v1/plates/latest，返回最近一条"
---

# Plate Studio

桌面端中国机动车号牌图像生成软件（Rust + egui），对外提供本机/局域网 HTTP 与 WebSocket API，供脚本与 Agent 自动化调用。

## 范围界定

| 范围内 | 范围外 |
|--------|--------|
| 号牌图像生成与界面预览 | 停车场业务库、道闸控制 |
| 本机/局域网 API 与事件推送 | 云端授权或远程鉴权 |
| 通过界面或 API 控制全屏展示 | 第三方相机协议模拟与上报 |
| 多开实例自动端口递增与分别操作 | 跨物理机集群自动化调度 |
| 号牌收藏与复用（仅界面操作） | 通过 API 管理收藏 |

- 仓库：https://github.com/JMKingovo/plate-studio
- Windows 发行包：[Releases](https://github.com/JMKingovo/plate-studio/releases) → `plate-studio-windows.zip`
- Skill 发行包：[Releases](https://github.com/JMKingovo/plate-studio/releases) → `plate-studio-skills.zip`

## 运行拓扑

| 项 | 说明 |
|----|------|
| 监听地址 | `0.0.0.0:<端口>`（默认 `18765`；多开时按 `18766`、`18767`... 自动递增，亦可用 `--port <PORT>` 指定） |
| 服务基址 | `http://<主机>:<端口>`（各窗口标题及顶栏均显式标注当前实例端口） |
| 默认成图 | `1280×720` 完整车头场景，号牌按真实比例贴装（文件名包含毫秒与端口，多开并发无冲突） |

发行目录须保持同级结构：

```
plate-studio.exe
assets/plate_model/
assets/font_model/
assets/font_model_hd/             # GA 36 高清字形（缺失时回退 font_model）
assets/font_model_green_hd/       # 新能源 8 位高清字形（缺失时回退 green_*）
assets/car_model/                 # 车头场景底图
api-ms-win-core-path-l1-1-0.dll   # 打包时附带的 Windows 兼容 DLL
output/                          # 运行时自动创建
data/                            # 收藏库 saved_plates.json，运行时自动创建
```

目录不完整时（典型是缺 `assets/`）启动会弹窗报错并写 `plate-studio-error.log`；旧版 release 无提示直接退出，优先检查 `assets/` 是否与 exe 同级。

> 「无牌」预览仅在 GUI 主预览内切换，不写文件、不进历史，也不提供 API；API 生成的图始终带号牌。

## Agent 操作规范

### 1. 确定目标实例 `BASE`

Plate Studio 原生支持多开，每个实例拥有独立的端口、界面和 API 状态：

1. **单实例 / 默认**：用户未特别说明多窗口时，默认基址为 `http://127.0.0.1:18765`。
2. **按端口指定**：用户明确指定端口时（如“操作 18766 窗口”、“在 18766 上生成”），基址为 `http://127.0.0.1:<端口>`。
3. **按序号指定**：用户按相对序号称呼（如“第 1 个窗口”、“第 2 个窗口”），默认映射到从起始端口递增的端口：
   - 第 1 个窗口 → `http://127.0.0.1:18765`
   - 第 2 个窗口 → `http://127.0.0.1:18766`
   - 第 3 个窗口 → `http://127.0.0.1:18767`
4. **在线实例探测**：当多开环境未知或用户要求“查看有哪些实例/窗口”时，先探测可用实例。

### 2. 实例探测与存活检查

```bash
# 单实例存活检查
curl -sS -m 5 "$BASE/health"
# {"ok":true,"service":"plate-studio","version":"..."}

# 多实例批量探测（扫描 18765-18775）
for p in $(seq 18765 18775); do
  curl -sS -m 1 "http://127.0.0.1:$p/health" 2>/dev/null | grep -q '"ok":true' && echo "Instance online at :$p"
done
```

失败排查：对应端口的进程是否已启动、主机网络是否连通、对应端口防火墙是否放行。

### 3. 生成号牌（针对指定实例）

```bash
# 在指定实例按类型随机生成（默认 include_image: false 提高通信效率）
curl -sS -m 15 -X POST "$BASE/api/v1/plates/generate" \
  -H 'Content-Type: application/json' \
  -d '{"random":true,"color":"green_car","include_image":false}'

# 在指定实例指定号牌号码
curl -sS -m 15 -X POST "$BASE/api/v1/plates/generate" \
  -H 'Content-Type: application/json' \
  -d '{"plate":"粤C12345","color":"blue","include_image":false}'
```

返回 `4xx` 时读取响应里的 `error` 字段（通常是号码不符合编码规则），按下方「号牌编码规则」修正后重试。

### 4. 查询记录

```bash
curl -sS -m 10 "$BASE/api/v1/plates/latest"
curl -sS -m 10 "$BASE/api/v1/plates?limit=20"
```

`image_path` 是**服务端本地路径**，跨机访问时不可用；需要图片载荷时用 `include_image: true`，或读 `latest` 返回的 `image_base64`。

### 5. 全屏控制（针对指定窗口）

多开时全屏仅作用于目标实例的窗口，互不干扰：

```bash
# 进入全屏：{"enabled":true}  |  退出：{"enabled":false}  |  切换：{"toggle":true}
curl -sS -m 5 -X POST "$BASE/api/v1/ui/fullscreen" \
  -H 'Content-Type: application/json' \
  -d '{"enabled":true}'

# 查询当前实例全屏状态
curl -sS -m 5 "$BASE/api/v1/ui/fullscreen"
```

### 6. WebSocket 监听

`ws://<主机>:<端口>/api/v1/events`  
可分别订阅不同实例的实时事件推送（`plate_generated` 与 `fullscreen_changed`）。

### 7. 批量操作

**同一实例一次要 N 张**：用 `batch`，不要循环 N 次 `generate`。

```bash
curl -sS -m 60 -X POST "$BASE/api/v1/plates/batch" \
  -H 'Content-Type: application/json' \
  -d '{"count":10,"color":"blue","include_image":false}'
# 返回 {"plates":[{plate,color,image_path,created_at,source}, ...]}
```

`count` 上限 50；`include_image: true` 时上限 10（base64 很占带宽）。

> 指定号码的批量输入目前只在 GUI「指定」多行输入里支持；HTTP `batch` 端点只生成随机号码。

**每个窗口各生成一张**：先探测再逐个下发，不要假设只有 18765。

```bash
for p in $(seq 18765 18775); do
  curl -sS -m 1 "http://127.0.0.1:$p/health" >/dev/null 2>&1 || continue
  echo "== :$p =="
  curl -sS -m 15 -X POST "http://127.0.0.1:$p/api/v1/plates/generate" \
    -H 'Content-Type: application/json' \
    -d '{"random":true,"color":"blue","include_image":false}'
  echo
done
```

## HTTP API 参考

| 方法 | 路径 | 说明 |
|------|------|------|
| GET | `/api/v1` | 自描述索引：端点、`color` 枚举、请求示例 |
| GET | `/health` | 存活探测 |
| POST | `/api/v1/plates/generate` | 生成号牌 |
| POST | `/api/v1/plates/batch` | 批量随机生成（最多 50 张，带图最多 10 张） |
| GET | `/api/v1/plates/latest` | 最近一条记录 |
| GET | `/api/v1/plates?limit=N` | 历史记录（`N` ≤ 100） |
| GET | `/api/v1/ui/fullscreen` | 查询全屏状态 |
| POST | `/api/v1/ui/fullscreen` | 设置/切换全屏 |
| WS | `/api/v1/events` | 事件推送 |

> 参数不确定时先 `GET $BASE/api/v1`：它返回全部端点、颜色键和请求示例，以此为准。索引里的 `version` 用来判断客户端是否需要更新。

### `POST /api/v1/plates/generate` 请求体

| 字段 | 类型 | 说明 |
|------|------|------|
| `random` | bool | 为 `true` 时按规则随机生成，忽略 `plate` |
| `plate` | string | 非随机模式下的号牌文本 |
| `color` | string | 号牌样式键（见下表） |
| `include_image` | bool | 默认 `true`；自动化建议 `false` |

### 响应字段

`plate`、`color`、`image_path`、`image_base64`（可选）、`created_at`、`source`

批量端点返回 `{"plates":[...]}`，数组元素结构与上面一致。

### `color` 取值

| 键 | 含义 |
|----|------|
| `blue` | 蓝牌（普通民用） |
| `yellow` | 黄牌 |
| `green_car` | 新能源小型汽车 |
| `green_truck` | 新能源大型汽车 |
| `white` | 警车 |
| `white_army` | 军车 |
| `black` | 港澳 |
| `black_shi` | 使领馆 |

## 号牌编码规则

| 类型 | 规则 | 示例 |
|------|------|------|
| 普通号牌（蓝牌） | 省简称 + **字母** + 5 位序号 | 粤B12345 |
| 黄牌 | 省 + 字母 + 5 位；或 + 学/挂/试 | 粤B12345 / 粤B1234学 |
| 新能源（小型，`green_car`） | 省 + 字母 + **D/F 等** + 5 位（8 位） | 粤AD12345 |
| 新能源（大型，`green_truck`） | 省 + 字母 + 5 位 + **D/F**（D/F 在末位） | 粤A12345D |
| 警车（`white`） | 省 + 字母 + 4 位 + 警 | 京A1234警 |
| 军车（`white_army`） | 2 位字母 + 5 位数字 | VA12345 |
| 港澳（`black`） | 粤Z + 4 位 + 港/澳 | 粤Z1234港 |
| 使领馆（`black_shi`） | 使馆 6 位数字+使；领馆 省+5 位数字+领 | 123456使 / 沪12345领 |

小型新能源首位字母：纯电 `D`（优先）/`A`/`B`/`C`/`E`，非纯电 `F`（优先）/`G`/`H`/`J`/`K`，并兼容新号段 `L/M/N/P/Q/R/S/T`；末位 `Z` 为自动驾驶专用号段。

不符合所选颜色格式时返回 `400`，`error` 字段给出该颜色的具体规则与示例。把 `error` 原文转述给用户，不要只说「生成失败」。

## 图形界面说明

| 操作 | 方式 |
|------|------|
| 区分多开窗口 | 窗口标题栏与顶栏均有 `(:<端口>)` 显式标识 |
| 生成 | 左侧：随机 / 指定 → 选择颜色 → **生成车牌** |
| 指定号牌校验 | 输入框右上角显示 `已输位数/该颜色上限`（如 `6/7`），超上限变红；输入框下方**实时红字**提示格式问题；点击生成仍不合法时，按钮下方显示错误条。硬上限 8 位（任何号牌的最长位数） |
| 收藏车牌 | 「最近」行尾 `+`（已收藏为 `✓`，再点取消）；或左栏 **收藏当前** |
| 按颜色翻收藏 | 主区域顶部颜色按钮（带数量），点选后右栏列出该颜色收藏 |
| 预览收藏 | 右栏点击车牌号；行尾 `×` 移出收藏 |
| 显示 / 隐藏收藏栏 | 标题栏右侧 **收藏 / 隐藏收藏** |
| 复制号牌 | 左侧按钮、点击大号号牌文字、双击历史项，或全屏 **复制** |
| 复制 API 基址 | 点击标题栏高亮 URL，或 **复制地址** |
| 进入全屏 | `F11` 或 **全屏查看** |
| 退出全屏 | 双击 **双击退出**，或 `Esc` |

预览区单击**不会**进入全屏。

### 收藏库（仅界面）

- 位置：exe 同级 `data/saved_plates.json`；「最近」仍是会话内历史，重启清空，需重复使用的号牌请收藏。
- 多开的所有实例共享同一份收藏库，不按端口区分；任一实例修改后约 1 秒内同步到其他实例。
- 收藏项只存号码、颜色与图片路径；原图被清理时按 `plate + color` 重新合成。
- **没有收藏相关 HTTP 接口**，Agent 不能通过 API 增删收藏；需要重复使用某个号码时直接用 `plate` 参数生成即可。

## 本地开发与多开运行

```bash
cargo run --release                 # 图形界面（默认 18765，多开自动顺延 18766、18767...）
cargo run --release -- --port 18888 # 指定端口运行图形界面
cargo run --release -- --api-only   # 仅 API（可配合 --port <PORT>）

bash scripts/package-windows.sh     # 一键生成 plate-studio-windows.zip 与 plate-studio-skills.zip
```

交叉编译与打包说明见仓库根目录 `README.md`。

## Skill 获取与安装

仓库路径：`skills/plate-studio/`  
发行附件：`plate-studio-skills.zip`（解压后得到 `plate-studio/SKILL.md`）

将整个 `plate-studio` 目录复制到所用 Agent 的 skills 目录即可（不同产品路径不同，按各自文档配置）。
