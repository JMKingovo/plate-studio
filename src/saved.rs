//! 收藏车牌持久化：按颜色归档，多开实例共享同一份 JSON。
//!
//! 每次写入都先从磁盘重读再合并，避免多个实例互相覆盖；写盘用临时文件 + rename
//! 保证不会留下半截文件。

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

use crate::generator::RENDER_VERSION;

pub const STORE_FILE: &str = "saved_plates.json";

/// 简单跨进程文件锁：先创建 `saved_plates.json.lock` 成功者获得写权限；
/// 崩溃遗留的锁超过 10 秒视为过期可清理。所有写操作必须持有此锁。
struct StoreLock {
    path: PathBuf,
}

impl StoreLock {
    fn acquire(target: &Path) -> Result<Self> {
        let path = target.with_extension("json.lock");
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    let _ = writeln!(file, "{} {}", std::process::id(), Local::now().timestamp());
                    return Ok(Self { path });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| SystemTime::now().duration_since(t).ok())
                        .is_some_and(|age| age > Duration::from_secs(10));
                    if stale {
                        let _ = std::fs::remove_file(&path);
                        continue;
                    }
                    if Instant::now() >= deadline {
                        return Err(anyhow!(
                            "收藏库被其他实例占用，请稍后重试: {}",
                            path.display()
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => {
                    return Err(e).with_context(|| format!("创建收藏库锁 {}", path.display()));
                }
            }
        }
    }
}

impl Drop for StoreLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedPlate {
    pub plate: String,
    pub color: String,
    pub saved_at: DateTime<Local>,
    /// 收藏时对应生成图的路径；文件被清理后可按 plate+color 重新出图
    #[serde(default)]
    pub image_path: Option<String>,
    /// 生成该图时的视觉渲染版本；旧版本图会在展示时自动重绘
    #[serde(default)]
    pub render_version: u32,
}

#[derive(Serialize, Deserialize)]
struct StoreFile {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    plates: Vec<SavedPlate>,
}

fn default_version() -> u32 {
    1
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
}

fn stamp_of(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(FileStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

/// 读取磁盘上的收藏列表；文件缺失或为空返回空列表，解析失败则备份后返回空。
fn read_plates(path: &Path) -> Vec<SavedPlate> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    if bytes.is_empty() {
        return Vec::new();
    }
    match serde_json::from_slice::<StoreFile>(&bytes) {
        Ok(file) => file.plates,
        Err(e) => {
            let backup = path.with_extension(format!("corrupt-{}", Local::now().timestamp()));
            let renamed = std::fs::rename(path, &backup).is_ok();
            tracing::warn!(
                "收藏库解析失败({e})，{}",
                if renamed {
                    format!("已备份为 {}", backup.display())
                } else {
                    "备份失败，下次写入将覆盖".to_string()
                }
            );
            Vec::new()
        }
    }
}

fn write_plates(path: &Path, plates: &[SavedPlate]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("创建目录 {}", parent.display()))?;
    }
    let file = StoreFile {
        version: default_version(),
        plates: plates.to_vec(),
    };
    let json = serde_json::to_vec_pretty(&file)?;
    // 临时名按进程区分：多开时不会互相截断，rename 总是发布完整内容
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, &json).with_context(|| format!("写入 {}", tmp.display()))?;
    // Windows 的 std::fs::rename 会覆盖已存在目标，Linux 同样原子替换
    std::fs::rename(&tmp, path)
        .with_context(|| format!("替换 {}", path.display()))?;
    Ok(())
}

pub struct SavedStore {
    path: PathBuf,
    plates: Vec<SavedPlate>,
    stamp: Option<FileStamp>,
}

impl SavedStore {
    pub fn load(dir: impl AsRef<Path>) -> Self {
        let path = dir.as_ref().join(STORE_FILE);
        let plates = read_plates(&path);
        let stamp = stamp_of(&path);
        Self {
            path,
            plates,
            stamp,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn entries_for(&self, color: &str) -> impl Iterator<Item = &SavedPlate> + '_ {
        let color = color.to_string();
        self.plates.iter().filter(move |p| p.color == color)
    }

    pub fn count(&self, color: &str) -> usize {
        self.plates.iter().filter(|p| p.color == color).count()
    }

    pub fn total(&self) -> usize {
        self.plates.len()
    }

    pub fn contains(&self, plate: &str, color: &str) -> bool {
        self.plates
            .iter()
            .any(|p| p.plate == plate && p.color == color)
    }

    /// 收藏一条；已存在返回 `Ok(false)`。写入前会合并磁盘上的最新内容。
    pub fn add(&mut self, plate: &str, color: &str, image_path: Option<&str>) -> Result<bool> {
        let _lock = StoreLock::acquire(&self.path)?;
        let mut plates = read_plates(&self.path);
        if plates
            .iter()
            .any(|p| p.plate == plate && p.color == color)
        {
            self.sync(plates);
            return Ok(false);
        }
        plates.insert(
            0,
            SavedPlate {
                plate: plate.to_string(),
                color: color.to_string(),
                saved_at: Local::now(),
                image_path: image_path.map(str::to_string),
                render_version: RENDER_VERSION,
            },
        );
        write_plates(&self.path, &plates)?;
        self.sync(plates);
        Ok(true)
    }

    pub fn remove(&mut self, plate: &str, color: &str) -> Result<bool> {
        let _lock = StoreLock::acquire(&self.path)?;
        let mut plates = read_plates(&self.path);
        let before = plates.len();
        plates.retain(|p| !(p.plate == plate && p.color == color));
        if plates.len() == before {
            self.sync(plates);
            return Ok(false);
        }
        write_plates(&self.path, &plates)?;
        self.sync(plates);
        Ok(true)
    }

    /// 原图被清理或视觉版本过期后重新出图，把新路径/版本写回收藏项。
    pub fn set_image_path(&mut self, plate: &str, color: &str, image_path: &str) -> Result<()> {
        let _lock = StoreLock::acquire(&self.path)?;
        let mut plates = read_plates(&self.path);
        let mut changed = false;
        if let Some(entry) = plates
            .iter_mut()
            .find(|p| p.plate == plate && p.color == color)
        {
            if entry.image_path.as_deref() != Some(image_path)
                || entry.render_version != RENDER_VERSION
            {
                entry.image_path = Some(image_path.to_string());
                entry.render_version = RENDER_VERSION;
                changed = true;
            }
        } else {
            self.sync(plates);
            return Ok(());
        }
        if changed {
            write_plates(&self.path, &plates)?;
        }
        self.sync(plates);
        Ok(())
    }

    /// 其他实例改过文件时重载；返回是否发生变化。
    pub fn reload_if_changed(&mut self) -> bool {
        let current = stamp_of(&self.path);
        if current == self.stamp {
            return false;
        }
        self.stamp = current;
        self.plates = read_plates(&self.path);
        true
    }

    fn sync(&mut self, plates: Vec<SavedPlate>) {
        self.plates = plates;
        self.stamp = stamp_of(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("plate-studio-saved-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn round_trip_persists_across_loads() {
        let dir = temp_dir();
        {
            let mut store = SavedStore::load(&dir);
            assert!(store.add("粤A12345", "blue", Some("a.png")).unwrap());
            assert!(store.add("粤AD12345", "green_car", None).unwrap());
            assert_eq!(store.total(), 2);
            assert_eq!(store.count("blue"), 1);
        }
        let store = SavedStore::load(&dir);
        assert_eq!(store.total(), 2);
        assert!(store.contains("粤A12345", "blue"));
        assert!(store.contains("粤AD12345", "green_car"));
        assert_eq!(
            store.entries_for("blue").next().unwrap().image_path.as_deref(),
            Some("a.png")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_add_is_ignored() {
        let dir = temp_dir();
        let mut store = SavedStore::load(&dir);
        assert!(store.add("粤A12345", "blue", None).unwrap());
        assert!(!store.add("粤A12345", "blue", None).unwrap());
        assert_eq!(store.total(), 1);
        // 同一号码不同底色视为两条
        assert!(store.add("粤A12345", "yellow", None).unwrap());
        assert_eq!(store.total(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_instances_merge_instead_of_overwrite() {
        let dir = temp_dir();
        let mut a = SavedStore::load(&dir);
        let mut b = SavedStore::load(&dir);
        a.add("粤A11111", "blue", None).unwrap();
        // b 的内存里还没有 A 写的那条，但写入前会重读磁盘
        b.add("粤B22222", "blue", None).unwrap();

        let merged = SavedStore::load(&dir);
        assert_eq!(merged.total(), 2);
        assert!(merged.contains("粤A11111", "blue"));
        assert!(merged.contains("粤B22222", "blue"));

        // A 轮询后也能看到 B 的写入
        assert!(a.reload_if_changed());
        assert!(a.contains("粤B22222", "blue"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_threads_do_not_lose_updates() {
        let dir = temp_dir();
        let mut handles = Vec::new();
        for t in 0..4 {
            let d = dir.clone();
            handles.push(std::thread::spawn(move || {
                let mut store = SavedStore::load(&d);
                for i in 0..8 {
                    let plate = format!("粤A{:05}", t * 100 + i);
                    store.add(&plate, "blue", None).unwrap();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let merged = SavedStore::load(&dir);
        assert_eq!(merged.total(), 32);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_and_corrupt_backup() {
        let dir = temp_dir();
        let mut store = SavedStore::load(&dir);
        store.add("粤A12345", "blue", None).unwrap();
        assert!(store.remove("粤A12345", "blue").unwrap());
        assert!(!store.remove("粤A12345", "blue").unwrap());
        assert_eq!(store.total(), 0);

        std::fs::write(dir.join(STORE_FILE), b"{not json").unwrap();
        let reloaded = SavedStore::load(&dir);
        assert_eq!(reloaded.total(), 0);
        let has_backup = std::fs::read_dir(&dir).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .contains("corrupt-")
        });
        assert!(has_backup, "损坏文件应被备份");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
