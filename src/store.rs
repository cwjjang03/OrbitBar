use anyhow::{ensure, Result};
use rusty_leveldb::{LdbIterator, Options, DB};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

pub fn home() -> PathBuf {
    PathBuf::from(env::var_os("LOCALAPPDATA").unwrap()).join("OrbitBar")
}
pub fn legacy() -> PathBuf {
    PathBuf::from(env::var_os("USERPROFILE").unwrap()).join(".glzr/zebar/starter-local")
}
pub fn get<T: DeserializeOwned>(p: impl AsRef<Path>) -> Option<T> {
    let b = fs::read(p).ok()?;
    serde_json::from_slice(b.strip_prefix(&[239, 187, 191]).unwrap_or(&b)).ok()
}
pub fn save(path: impl AsRef<Path>, obj: &impl Serialize) -> Result<()> {
    let p = path.as_ref();
    let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, serde_json::to_vec(obj)?)?;
    fs::rename(tmp, p)?;
    Ok(())
}
fn chrome(b: &[u8]) -> Option<String> {
    match b.split_first()? {
        (1, bytes) => Some(bytes.iter().map(|b| char::from(*b)).collect()),
        (0, bytes) if bytes.len() % 2 == 0 => String::from_utf16(
            &bytes
                .chunks_exact(2)
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .collect::<Vec<_>>(),
        )
        .ok(),
        _ => None,
    }
}
// Only open a temporary copy. WebView2's live LevelDB must never be locked or repaired by us.
fn preferences(dir: &Path) -> Result<Vec<String>> {
    let src = PathBuf::from(env::var_os("APPDATA").unwrap())
        .join("zebar/webview-cache/starter-local/EBWebView/Default/Local Storage/leveldb");
    let tmp = tempfile::tempdir()?;
    for f in fs::read_dir(src)? {
        let f = f?;
        let name = f.file_name();
        let n = name.to_string_lossy();
        if (n == "CURRENT"
            || n.starts_with("MANIFEST-")
            || n.ends_with(".ldb")
            || n.ends_with(".log"))
            && f.metadata()?.len() < 32 * 1024 * 1024
        {
            fs::copy(f.path(), tmp.path().join(&name))?;
        }
    }
    let mut db = DB::open(
        tmp.path(),
        Options {
            create_if_missing: false,
            ..Default::default()
        },
    )?;
    let mut it = db.new_iter()?;
    let mut done = Vec::new();
    while let Some((key, v)) = it.next() {
        let Some(i) = key.iter().position(|x| *x == 0) else {
            continue;
        };
        let Some(k) = chrome(&key[i + 1..]) else {
            continue;
        };
        let file = match k.as_str() {
            "dock-order" => "order.json",
            "zbar-tray-settings-v1" => "tray.json",
            "zbar.metrics.thresholds.v1" => "thresholds.json",
            "network-events-seen-v1" => "seen.json",
            _ => continue,
        };
        if let Some(value) = chrome(&v).and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
            if !dir.join(file).exists() {
                save(dir.join(file), &value)?;
                done.push(file.to_string());
            }
        }
    }
    Ok(done)
}
pub fn migrate(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir.join("icons"))?;
    if dir.join("import.json").exists() {
        return Ok(());
    }
    let old = legacy();
    let mut imported = vec![];
    for name in [
        "dock-pins.json",
        "dock-settings.json",
        "network-history.json",
        "network-settings.json",
        "network-events.jsonl",
        "network-events.previous.jsonl",
    ] {
        if old.join(name).is_file() && !dir.join(name).exists() {
            fs::copy(old.join(name), dir.join(name))?;
            imported.push(name.to_string());
        }
    }
    if let Some(state) = get::<Value>(old.join("dock-state.json")) {
        for group in ["pins", "windows"] {
            for pin in state[group].as_array().into_iter().flatten() {
                if let (Some(k), Some(icon)) = (pin["key"].as_str(), pin["icon"].as_str()) {
                    if k.len() == 32
                        && k.bytes().all(|c| c.is_ascii_hexdigit())
                        && Path::new(icon).parent() == Some(Path::new("dock-icons"))
                    {
                        let to = dir.join("icons").join(format!("{k}.png"));
                        if !to.exists() {
                            let _ = fs::copy(old.join(icon), to);
                        }
                    }
                }
            }
        }
    }
    let mut ok = false;
    for _ in 0..3 {
        if let Ok(p) = preferences(dir) {
            imported.extend(p);
            ok = true;
            break;
        }
    }
    if !dir.join("order.json").exists() {
        if let Some(v) = get::<Value>(old.join("dock-pin-order.json")) {
            save(dir.join("order.json"), &v["keys"])?;
        }
    }
    if old.join("dock-pins.json").exists() {
        ensure!(
            get::<Vec<Value>>(dir.join("dock-pins.json")).is_some(),
            "고정 앱을 읽지 못했습니다"
        );
    }
    save(
        dir.join("import.json"),
        &serde_json::json!({"imported":imported,"preferencesRead":ok}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encoding() {
        assert_eq!(chrome(&[0, 0x5c, 0xd5]).unwrap(), "한");
        assert_eq!(chrome(&[1, 65]).unwrap(), "A");
        assert!(chrome(&[0, 0]).is_none());
    }
    #[test]
    fn no_overwrite() {
        let d = tempfile::tempdir().unwrap();
        save(d.path().join("import.json"), &true).unwrap();
        save(d.path().join("seen.json"), &3).unwrap();
        migrate(d.path()).unwrap();
        assert_eq!(get::<u64>(d.path().join("seen.json")), Some(3));
    }
}
