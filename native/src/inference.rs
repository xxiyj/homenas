use anyhow::{Result, bail};
use image::{DynamicImage, RgbImage, imageops::FilterType};
use ort::{session::Session, value::Tensor};
use serde_json::{Value, json};
use std::path::Path;
pub(crate) struct Output {
    pub(crate) shape: Vec<i64>,
    pub(crate) data: Vec<f32>,
}
thread_local! {static MODELS:std::cell::RefCell<std::collections::HashMap<std::path::PathBuf,Session>>=std::cell::RefCell::new(Default::default());}
pub(crate) struct Model {
    path: std::path::PathBuf,
    session: Option<Session>,
}
impl std::ops::Deref for Model {
    type Target = Session;
    fn deref(&self) -> &Session {
        self.session.as_ref().unwrap()
    }
}
impl std::ops::DerefMut for Model {
    fn deref_mut(&mut self) -> &mut Session {
        self.session.as_mut().unwrap()
    }
}
impl Drop for Model {
    fn drop(&mut self) {
        if let Some(s) = self.session.take() {
            MODELS.with(|m| {
                m.borrow_mut().insert(self.path.clone(), s);
            });
        }
    }
}
pub(crate) fn session(path: &Path) -> Result<Model> {
    let cached = MODELS.with(|m| m.borrow_mut().remove(path));
    let session = if let Some(s) = cached {
        s
    } else {
        Session::builder()?
            .with_intra_threads(2)?
            .with_inter_threads(1)?
            .commit_from_file(path)?
    };
    Ok(Model {
        path: path.into(),
        session: Some(session),
    })
}
pub(crate) fn predict(s: &mut Session, data: Vec<f32>, h: usize, w: usize) -> Result<Vec<Output>> {
    let output = s.run(ort::inputs![Tensor::from_array((
        [1, 3, h, w],
        data.into_boxed_slice()
    ))?])?;
    output
        .iter()
        .map(|(_, v)| {
            let (shape, data) = v.try_extract_tensor::<f32>()?;
            Ok(Output {
                shape: shape.to_vec(),
                data: data.to_vec(),
            })
        })
        .collect()
}
pub(crate) fn pixels(
    img: &DynamicImage,
    w: u32,
    h: u32,
    bgr: bool,
    mean: [f32; 3],
    std: [f32; 3],
) -> Vec<f32> {
    let rgb = img.resize_exact(w, h, FilterType::Triangle).to_rgb8();
    let n = (w * h) as usize;
    let mut data = vec![0.; n * 3];
    for (i, p) in rgb.pixels().enumerate() {
        for c in 0..3 {
            data[c * n + i] = (p[if bgr { 2 - c } else { c }] as f32 / 255. - mean[c]) / std[c];
        }
    }
    data
}
fn probabilities(values: &[f32]) -> Vec<(usize, f32)> {
    let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let sum: f32 = values.iter().sum();
    let probabilities = max <= 1.001 && values.iter().all(|v| *v >= 0.) && (sum - 1.).abs() < 0.02;
    let mut values: Vec<_> = values
        .iter()
        .enumerate()
        .map(|(i, v)| (i, if probabilities { *v } else { (*v - max).exp() }))
        .collect();
    if !probabilities {
        let sum: f32 = values.iter().map(|x| x.1).sum();
        for item in &mut values {
            item.1 /= sum.max(f32::EPSILON);
        }
    }
    values.sort_by(|a, b| b.1.total_cmp(&a.1));
    values
}
pub fn run(root: &Path, path: &Path, flags: &Value) -> Result<Value> {
    let dll = root.join("runtime/onnxruntime.dll");
    ort::init_from(dll.to_string_lossy())
        .with_name("HomeNAS AI")
        .commit()?;
    let img = crate::photos::oriented(path)?;
    let models = root.join("models");
    let mut result = json!({"faces":[],"labels":[],"text":"","blocks":[]});
    if flags["labels"] != false {
        let mut model = session(&models.join("mobilenet.onnx"))?;
        let output = predict(
            &mut model,
            pixels(
                &img,
                224,
                224,
                false,
                [0.485, 0.456, 0.406],
                [0.229, 0.224, 0.225],
            ),
            224,
            224,
        )?;
        result["labels"] = json!(
            probabilities(&output[0].data)
                .iter()
                .take(5)
                .filter(|x| x.1 >= 0.01)
                .map(|(i, p)| json!({"label":format!("imagenet:{i}"),"confidence":p}))
                .collect::<Vec<_>>()
        );
    }
    if flags["ocr"] != false {
        let (text, blocks) = crate::ocr::run(&models, &img, flags["quality"] != "fast")?;
        result["text"] = json!(text);
        result["blocks"] = json!(blocks);
    }
    if flags["face"] != false {
        result["faces"] = json!(faces(&models, &img, flags["quality"] != "fast")?);
    }
    Ok(result)
}
#[derive(Clone)]
struct Face {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    confidence: f32,
    points: [[f32; 2]; 5],
}
fn overlap(a: &Face, b: &Face) -> f32 {
    let intersection = ((a.left + a.width).min(b.left + b.width) - a.left.max(b.left)).max(0.)
        * ((a.top + a.height).min(b.top + b.height) - a.top.max(b.top)).max(0.);
    intersection / (a.width * a.height + b.width * b.height - intersection).max(f32::EPSILON)
}
fn detect_faces(
    detector: &mut Session,
    source: &RgbImage,
    view: [u32; 4],
    edge: usize,
) -> Result<Vec<Face>> {
    let [vx, vy, w, h] = view;
    let scale = (edge as f32 / w as f32).min(edge as f32 / h as f32);
    let (sw, sh) = (
        (w as f32 * scale).round().max(1.) as u32,
        (h as f32 * scale).round().max(1.) as u32,
    );
    let crop = image::imageops::crop_imm(source, vx, vy, w, h);
    let resized = image::imageops::resize(&crop.to_image(), sw, sh, FilterType::Triangle);
    // SCRFD expects black letterboxing, normalized with mean 127.5 and scale 128.
    let mut input = vec![-127.5 / 128.; 3 * edge * edge];
    for (x, y, p) in resized.enumerate_pixels() {
        for c in 0..3 {
            input[c * edge * edge + y as usize * edge + x as usize] = (p[c] as f32 - 127.5) / 128.;
        }
    }
    let outputs = predict(detector, input, edge, edge)?;
    let mut candidates = vec![];
    for stride in [8, 16, 32] {
        let count = (edge / stride) * (edge / stride) * 2;
        let head = |n: usize| {
            outputs
                .iter()
                .find(|o| o.shape.last() == Some(&(n as i64)) && o.data.len() == count * n)
        };
        let (Some(scores), Some(boxes), Some(points)) = (head(1), head(4), head(10)) else {
            bail!("SCRFD 输出不符合预期");
        };
        for i in 0..count {
            let confidence = scores.data[i];
            if confidence < 0.5 || !confidence.is_finite() {
                continue;
            }
            let (cx, cy) = (
                (i / 2 % (edge / stride) * stride) as f32,
                (i / 2 / (edge / stride) * stride) as f32,
            );
            if cx >= sw as f32 || cy >= sh as f32 {
                continue;
            }
            let step = stride as f32;
            let left = (cx - boxes.data[i * 4] * step) / scale;
            let top = (cy - boxes.data[i * 4 + 1] * step) / scale;
            let right = (cx + boxes.data[i * 4 + 2] * step) / scale;
            let bottom = (cy + boxes.data[i * 4 + 3] * step) / scale;
            if [left, top, right, bottom].iter().any(|v| !v.is_finite()) {
                continue;
            }
            let (left, top, right, bottom) = (
                left.max(0.),
                top.max(0.),
                right.min(w as f32),
                bottom.min(h as f32),
            );
            let mut landmarks = [[0.; 2]; 5];
            for (j, p) in landmarks.iter_mut().enumerate() {
                *p = [
                    (cx + points.data[i * 10 + j * 2] * step) / scale + vx as f32,
                    (cy + points.data[i * 10 + j * 2 + 1] * step) / scale + vy as f32,
                ];
            }
            if right - left >= 20.
                && bottom - top >= 20.
                && (right - left).min(bottom - top) * scale >= 8.
                && landmarks.iter().flatten().all(|v| v.is_finite())
            {
                candidates.push(Face {
                    left: left + vx as f32,
                    top: top + vy as f32,
                    width: right - left,
                    height: bottom - top,
                    confidence,
                    points: landmarks,
                });
            }
        }
    }
    Ok(candidates)
}
fn faces(models: &Path, img: &DynamicImage, accurate: bool) -> Result<Vec<Value>> {
    let source = img.to_rgb8();
    let (w, h) = source.dimensions();
    let mut detector = session(&models.join("insightface/det_500m.onnx"))?;
    let edge = if accurate { 1280 } else { 640 };
    // Retain the native 640 scale for close portraits; upscaling alone can
    // push large faces beyond this lightweight detector's receptive field.
    let mut candidates = detect_faces(&mut detector, &source, [0, 0, w, h], 640)?;
    if accurate {
        candidates.extend(detect_faces(&mut detector, &source, [0, 0, w, h], edge)?);
    }
    // A second scale recovers small faces in large group photos. Bound this to 16 views.
    if accurate && w.max(h) > 2560 {
        let factor = (6144. / w.max(h) as f32).min(1.);
        let (ww, wh) = (
            (w as f32 * factor).round() as u32,
            (h as f32 * factor).round() as u32,
        );
        for y in crate::ocr::tile_starts(wh, 2048, 256) {
            for x in crate::ocr::tile_starts(ww, 2048, 256) {
                let left = (x as f32 / factor).floor() as u32;
                let top = (y as f32 / factor).floor() as u32;
                let right = (((x + 2048).min(ww) as f32 / factor).ceil() as u32).min(w);
                let bottom = (((y + 2048).min(wh) as f32 / factor).ceil() as u32).min(h);
                candidates.extend(detect_faces(
                    &mut detector,
                    &source,
                    [left, top, right - left, bottom - top],
                    edge,
                )?);
            }
        }
    }
    candidates.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    let mut kept: Vec<Face> = vec![];
    for face in candidates {
        if kept.iter().all(|other| overlap(&face, other) <= 0.4) {
            kept.push(face);
        }
    }
    if kept.len() > 256 {
        bail!("人脸超过 256 个，请将合照分成多张后重试");
    }
    if kept.is_empty() {
        return Ok(vec![]);
    }
    let mut rec = session(&models.join("insightface/w600k_mbf.onnx"))?;
    let mut faces = vec![];
    for face in kept {
        // Landmark alignment samples the original, not a 2048px intermediate thumbnail.
        let input = aligned(&source, &face.points);
        let quality = face_quality(&input, &face);
        let output = predict(&mut rec, input, 112, 112)?;
        let mut vector = output[0].data.clone();
        let norm = vector.iter().map(|x| x * x).sum::<f32>().sqrt();
        if vector.len() != 512 || !norm.is_finite() || norm <= 0. {
            continue;
        }
        for v in &mut vector {
            *v /= norm;
        }
        faces.push(
            json!({"left":face.left,"top":face.top,"width":face.width,"height":face.height,
            "confidence":face.confidence,"quality":quality,"embedding":vector}),
        );
    }
    Ok(faces)
}
fn face_quality(input: &[f32], face: &Face) -> f32 {
    let gray = |x: usize, y: usize| {
        (input[y * 112 + x] + input[112 * 112 + y * 112 + x] + input[2 * 112 * 112 + y * 112 + x])
            * 127.5
            / 3.
    };
    let (mut sum, mut squares) = (0., 0.);
    let mut count = 0.;
    for y in 20..92 {
        for x in 20..92 {
            let lap =
                4. * gray(x, y) - gray(x - 1, y) - gray(x + 1, y) - gray(x, y - 1) - gray(x, y + 1);
            sum += lap;
            squares += lap * lap;
            count += 1.;
        }
    }
    let sharpness = ((squares / count - (sum / count).powi(2)).max(0.).sqrt() / 20.).min(1.);
    (face.confidence * 0.5 + (face.width.min(face.height) / 96.).min(1.) * 0.25 + sharpness * 0.25)
        .clamp(0., 1.)
}
fn aligned(img: &RgbImage, points: &[[f32; 2]; 5]) -> Vec<f32> {
    let canonical = [
        [38.2946, 51.6963],
        [73.5318, 51.5014],
        [56.0252, 71.7366],
        [41.5493, 92.3655],
        [70.7299, 92.2041],
    ];
    let mean = |p: &[[f32; 2]; 5]| {
        [
            p.iter().map(|x| x[0]).sum::<f32>() / 5.,
            p.iter().map(|x| x[1]).sum::<f32>() / 5.,
        ]
    };
    let (from, to) = (mean(&canonical), mean(points));
    let (mut den, mut a, mut b) = (0., 0., 0.);
    for i in 0..5 {
        let (x, y, u, v) = (
            canonical[i][0] - from[0],
            canonical[i][1] - from[1],
            points[i][0] - to[0],
            points[i][1] - to[1],
        );
        den += x * x + y * y;
        a += x * u + y * v;
        b += x * v - y * u;
    }
    a /= den;
    b /= den;
    let (tx, ty) = (
        to[0] - a * from[0] + b * from[1],
        to[1] - b * from[0] - a * from[1],
    );
    let mut data = vec![0.; 3 * 112 * 112];
    for y in 0..112 {
        for x in 0..112 {
            let (sx, sy) = (
                a * x as f32 - b * y as f32 + tx,
                b * x as f32 + a * y as f32 + ty,
            );
            let (ix, iy) = (sx.floor() as i32, sy.floor() as i32);
            let (dx, dy) = (sx - ix as f32, sy - iy as f32);
            for c in 0..3 {
                let mut pixel = 0.;
                for oy in 0..2 {
                    for ox in 0..2 {
                        let (px, py) = (ix + ox, iy + oy);
                        if px >= 0 && py >= 0 && px < img.width() as i32 && py < img.height() as i32
                        {
                            pixel += img.get_pixel(px as u32, py as u32)[c] as f32
                                * if ox == 0 { 1. - dx } else { dx }
                                * if oy == 0 { 1. - dy } else { dy };
                        }
                    }
                }
                data[c * 112 * 112 + y * 112 + x] = (pixel - 127.5) / 127.5;
            }
        }
    }
    data
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn probabilities_normalize_logits() {
        let t = probabilities(&[0., 1., 2.]);
        assert_eq!(t[0].0, 2);
        assert!((t.iter().map(|x| x.1).sum::<f32>() - 1.).abs() < 0.0001);
    }
}
