//! Optional component facade; installation, FRPC and AI workers are isolated below.
mod ai;
mod frpc;
mod install;

pub use ai::{Worker, analyze, server as ai_server};
pub use frpc::{FrpcConnectionTest, frpc, supervise};
pub use install::{install, photo_ai_model_version};

use crate::store::{App, Store};
use serde_json::{Value, json};
use std::path::PathBuf;

fn directory(s: &Store) -> PathBuf {
    s.config.cache_dir.join("components")
}
pub fn ai_ready(s: &Store) -> bool {
    let p = directory(s);
    p.join("runtime/onnxruntime.dll").is_file()
        && p.join("runtime/onnxruntime_providers_shared.dll").is_file()
        && [
            "mobilenet.onnx",
            "insightface/det_500m.onnx",
            "insightface/w600k_mbf.onnx",
            "ocr/PP-OCRv6_tiny_det_onnx/inference.onnx",
            "ocr/PP-OCRv6_tiny_rec_onnx/inference.onnx",
            "ocr/PP-OCRv6_tiny_rec_onnx/inference.yml",
        ]
        .iter()
        .all(|n| p.join("models").join(n).is_file())
}
pub fn status(app: &App, s: &Store) -> Value {
    let mut state = app.component.read().unwrap().clone();
    let ai = ai_ready(s);
    let frpc = directory(s).join("frpc.exe").is_file();
    if state["state"] == "installed"
        && ((state["component"] == "ai" && !ai) || (state["component"] == "frpc" && !frpc))
    {
        state["state"] = json!("failed");
        state["error"] = json!("组件文件缺失，请检查系统拦截记录后重试安装；基础服务仍可使用");
        state["retryable"] = json!(true);
    }
    state["aiInstalled"] = json!(ai);
    state["frpcInstalled"] = json!(frpc);
    state
}
