//! Pinned manifests, bounded downloads, integrity checks and archive extraction.
use super::{ai_ready, directory};
use crate::store::{self, App};
use anyhow::{Context, Result, bail};
use serde_json::json;
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    sync::Arc,
    time::Duration,
};

struct Artifact {
    url: &'static str,
    sha: &'static str,
    size: u64,
    kind: &'static str,
}
const FRP: Artifact = Artifact {
    url: "https://github.com/fatedier/frp/releases/download/v0.72.0/frp_0.72.0_windows_amd64.zip",
    sha: "5197c1b69564089cdc229fc1260a0e25db1e722b1b7db45fe1542c3c43edf9ae",
    size: 14472216,
    kind: "frpc",
};
const AI: &[Artifact] = &[
    Artifact {
        url: "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.32.0/microsoft.ml.onnxruntime.1.32.0.nupkg",
        sha: "a9150bc2992cbbb6722070da9910e1ffa989a8bfc67bdd5bb8e745ca755641db",
        size: 184391411,
        kind: "runtime",
    },
    Artifact {
        url: "https://github.com/deepinsight/insightface/releases/download/v0.7/buffalo_sc.zip",
        sha: "57d31b56b6ffa911c8a73cfc1707c73cab76efe7f13b675a05223bf42de47c72",
        size: 14969382,
        kind: "face",
    },
    Artifact {
        url: "https://github.com/HoVDuc/ppocrv5-onnx/releases/download/v1.1.0/PP-OCRv6_tiny_det_onnx.zip",
        sha: "6d793dd70d290e81bec320b8536cea63527f4970e777ebe6c403bb08a4b44bb1",
        size: 1590962,
        kind: "ocr",
    },
    Artifact {
        url: "https://github.com/HoVDuc/ppocrv5-onnx/releases/download/v1.1.0/PP-OCRv6_tiny_rec_onnx.zip",
        sha: "c29131b8dec037c8a0f851023e725b9e27bc90b67064ab1be8a9806a14b7b0c2",
        size: 4126493,
        kind: "ocr",
    },
    Artifact {
        url: "https://media.githubusercontent.com/media/onnx/models/main/validated/vision/classification/mobilenet/model/mobilenetv2-7.onnx",
        sha: "c1c513582d56afceff8516c73804e484c81c6a830712ab6d682253f4a3cd042f",
        size: 14246826,
        kind: "label",
    },
];

/// Bump when photo inference preprocessing or result interpretation changes.
const PHOTO_AI_PIPELINE_VERSION: &str = "photo-pipeline-2";

pub fn photo_ai_model_version() -> String {
    let manifest = format!(
        "{}:{}",
        PHOTO_AI_PIPELINE_VERSION,
        AI.iter()
            .map(|artifact| artifact.sha)
            .collect::<Vec<_>>()
            .join(":")
    );
    format!("photo-ai-{}", &store::hash(manifest)[..12])
}

pub fn install(app: Arc<App>, component: &str) -> Result<()> {
    if !matches!(component, "ai" | "frpc") {
        bail!("未知组件");
    }
    let mut state = app.component.write().unwrap();
    if state["state"] == "downloading" {
        bail!("409:已有组件正在安装");
    }
    *state = json!({"state":"downloading","component":component,"progress":0});
    drop(state);
    let kind = component.to_owned();
    std::thread::spawn(move || {
        let result = (|| -> Result<()> {
            let (target, instance) = {
                let _gate = app.gate.blocking_read();
                let s = app.store.lock().unwrap();
                (directory(&s), s.instance.clone())
            };
            // Download/extract outside the migration gate, in the fixed profile base.
            let stage = Stage(
                app.base
                    .join(format!(".component-staging-{}", uuid::Uuid::new_v4())),
            );
            let dir = stage.0.clone();
            fs::create_dir_all(&dir)?;
            let artifacts = if kind == "frpc" {
                vec![&FRP]
            } else {
                AI.iter().collect()
            };
            let client = reqwest::blocking::Client::builder()
                .connect_timeout(Duration::from_secs(15))
                .timeout(Duration::from_secs(300))
                .build()?;
            for (i, a) in artifacts.iter().enumerate() {
                let mut last = None;
                for attempt in 0..3 {
                    match download(&app, &client, &dir, a, i, artifacts.len()) {
                        Ok(()) => {
                            last = None;
                            break;
                        }
                        Err(e) => {
                            last = Some(e);
                            if app.shutdown.is_cancelled() {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(300 * (attempt + 1)));
                        }
                    }
                }
                if let Some(e) = last {
                    return Err(e);
                }
            }
            let _guard = app.gate.blocking_read();
            {
                let s = app.store.lock().unwrap();
                if s.instance != instance || directory(&s) != target {
                    bail!("数据位置已变更，请重新安装组件");
                }
            }
            for entry in walkdir::WalkDir::new(&dir).min_depth(1) {
                let entry = entry?;
                if !entry.file_type().is_file()
                    || entry.path().extension().is_some_and(|x| x == "download")
                {
                    continue;
                }
                let dest = target.join(entry.path().strip_prefix(&dir)?);
                fs::create_dir_all(dest.parent().unwrap())?;
                store::atomic_write(&dest, &fs::read(entry.path())?)?;
            }
            let s = app.store.lock().unwrap();
            if (kind == "ai" && !ai_ready(&s))
                || (kind == "frpc" && !directory(&s).join("frpc.exe").is_file())
            {
                bail!("组件文件缺失，请检查系统拦截记录后重试安装");
            }
            Ok(())
        })();
        *app.component.write().unwrap() = match result {
            Ok(()) => json!({"state":"installed","component":kind,"progress":100}),
            Err(e) => {
                json!({"state":"failed","component":kind,"error":e.to_string(),"retryable":true})
            }
        };
        app.index.notify_one();
        app.background.notify_one();
    });
    Ok(())
}
fn download(
    app: &App,
    client: &reqwest::blocking::Client,
    dir: &Path,
    a: &Artifact,
    index: usize,
    total: usize,
) -> Result<()> {
    use sha2::{Digest, Sha256};
    let cache = dir.join(format!("{}.download", a.sha));
    let mut valid = false;
    if cache.is_file() {
        valid = store::hash(fs::read(&cache)?) == a.sha;
    }
    if !valid {
        let mut response = client.get(a.url).send()?.error_for_status()?;
        let mut f = fs::File::create(&cache)?;
        let mut hash = Sha256::new();
        let mut count = 0;
        let mut buf = [0u8; 65536];
        loop {
            if app.shutdown.is_cancelled() {
                bail!("程序正在退出");
            }
            let n = response.read(&mut buf)?;
            if n == 0 {
                break;
            }
            count += n as u64;
            if count > a.size {
                bail!("下载大小超过清单");
            }
            f.write_all(&buf[..n])?;
            hash.update(&buf[..n]);
            *app.component.write().unwrap() = json!({"state":"downloading","progress":(index as f64+count as f64/a.size as f64)*100./total as f64,"downloaded":count,"total":a.size,"url":a.url});
        }
        f.sync_all()?;
        if count != a.size || hex::encode(hash.finalize()) != a.sha {
            fs::remove_file(cache)?;
            bail!("组件大小或 SHA-256 校验失败");
        }
    }
    if a.kind == "label" {
        fs::create_dir_all(dir.join("models"))?;
        store::atomic_write(&dir.join("models/mobilenet.onnx"), &fs::read(cache)?)?;
        return Ok(());
    }
    let mut zip = zip::ZipArchive::new(fs::File::open(&cache)?)?;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        if f.is_dir() {
            continue;
        }
        let path = f.enclosed_name().context("压缩包路径越界")?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let dest = extraction_target(dir, a.kind, &path, &name);
        if let Some(dest) = dest {
            if f.size() > 300 * 1024 * 1024 {
                bail!("组件文件过大");
            }
            fs::create_dir_all(dest.parent().unwrap())?;
            let mut bytes = vec![];
            f.read_to_end(&mut bytes)?;
            store::atomic_write(&dest, &bytes)?;
        }
    }
    Ok(())
}

fn extraction_target(
    dir: &Path,
    kind: &str,
    path: &Path,
    name: &str,
) -> Option<std::path::PathBuf> {
    match kind {
        "frpc" if name == "frpc.exe" => Some(dir.join("frpc.exe")),
        "runtime" if path.starts_with("runtimes/win-x64/native") && name.ends_with(".dll") => {
            Some(dir.join("runtime").join(name))
        }
        "face" if matches!(name, "det_500m.onnx" | "w600k_mbf.onnx") => {
            Some(dir.join("models/insightface").join(name))
        }
        "ocr" => Some(dir.join("models/ocr").join(path)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::extraction_target;
    use std::path::Path;

    #[test]
    fn nuget_runtime_extraction_only_selects_windows_native_dlls() {
        let root = Path::new("stage");
        assert_eq!(
            extraction_target(
                root,
                "runtime",
                Path::new("runtimes/win-x64/native/onnxruntime.dll"),
                "onnxruntime.dll"
            ),
            Some(root.join("runtime/onnxruntime.dll"))
        );
        assert_eq!(
            extraction_target(
                root,
                "runtime",
                Path::new("runtimes/linux-x64/native/libonnxruntime.so"),
                "libonnxruntime.so"
            ),
            None
        );
        assert_eq!(
            extraction_target(
                root,
                "runtime",
                Path::new("lib/netstandard2.0/Microsoft.ML.OnnxRuntime.dll"),
                "Microsoft.ML.OnnxRuntime.dll"
            ),
            None
        );
    }
}

struct Stage(std::path::PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
