//! Paddle DB detection and CTC recognition. Coordinates always refer to the oriented original.
use crate::inference::{Output, pixels, predict, session};
use anyhow::{Context, Result, bail};
use image::{DynamicImage, Rgb, RgbImage, imageops::FilterType};
use ort::session::Session;
use serde_json::{Value, json};
use std::{fs, path::Path};

#[derive(Clone, Debug)]
struct Region {
    corners: [[f32; 2]; 4],
    score: f32,
    clipped: bool,
}
impl Region {
    fn bounds(&self) -> [f32; 4] {
        let mut b = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for p in self.corners {
            b[0] = b[0].min(p[0]);
            b[1] = b[1].min(p[1]);
            b[2] = b[2].max(p[0]);
            b[3] = b[3].max(p[1]);
        }
        b
    }
}

// Include the last tile at the far edge; overlap prevents cutting a word at a tile boundary.
pub(crate) fn tile_starts(length: u32, tile: u32, overlap: u32) -> Vec<u32> {
    if length <= tile {
        return vec![0];
    }
    let mut starts = vec![0];
    while *starts.last().unwrap() + tile < length {
        starts.push((starts.last().unwrap() + tile - overlap).min(length - tile));
    }
    starts
}

pub(crate) fn run(
    models: &Path,
    img: &DynamicImage,
    accurate: bool,
) -> Result<(String, Vec<Value>)> {
    let mut detector = session(&models.join("ocr/PP-OCRv6_tiny_det_onnx/inference.onnx"))?;
    // Keep long screenshots legible without unbounded model inputs or tensor allocations.
    let limit = if accurate { 24_000_000. } else { 4_000_000. };
    let max_side = if accurate { 20_000. } else { 4096. };
    let scale = (limit / (img.width() as f64 * img.height() as f64))
        .sqrt()
        .min(max_side / img.width().max(img.height()) as f64)
        .min(1.);
    let (ww, wh) = (
        (img.width() as f64 * scale).round().max(1.) as u32,
        (img.height() as f64 * scale).round().max(1.) as u32,
    );
    let work = if scale < 1. {
        img.resize_exact(ww, wh, FilterType::Lanczos3)
    } else {
        img.clone()
    };
    let edge = if accurate { 1536 } else { 960 };
    let mut regions = vec![];
    for y in tile_starts(wh, edge, 256) {
        for x in tile_starts(ww, edge, 256) {
            let crop = work.crop_imm(x, y, edge.min(ww - x), edge.min(wh - y));
            for mut region in detect(&mut detector, &crop, edge)? {
                let b = region.bounds();
                region.clipped = (x > 0 && b[0] <= 2.)
                    || (y > 0 && b[1] <= 2.)
                    || (x + crop.width() < ww && b[2] >= crop.width() as f32 - 2.)
                    || (y + crop.height() < wh && b[3] >= crop.height() as f32 - 2.);
                for p in &mut region.corners {
                    p[0] = (p[0] + x as f32) * img.width() as f32 / ww as f32;
                    p[1] = (p[1] + y as f32) * img.height() as f32 / wh as f32;
                }
                regions.push(region);
            }
        }
    }
    // Prefer complete detections to fragments produced by an overlapping tile.
    regions.sort_by(|a, b| {
        a.clipped.cmp(&b.clipped).then_with(|| {
            let area = |r: &Region| {
                let b = r.bounds();
                (b[2] - b[0]) * (b[3] - b[1])
            };
            area(b)
                .total_cmp(&area(a))
                .then_with(|| b.score.total_cmp(&a.score))
        })
    });
    let mut kept: Vec<Region> = vec![];
    for region in regions {
        if kept
            .iter()
            .all(|other| coverage(region.bounds(), other.bounds()) < 0.7)
        {
            kept.push(region);
        }
    }
    if kept.len() > 2048 {
        bail!("文字区域超过 2048 个，请将图片分成多张后重试");
    }
    if kept.is_empty() {
        return Ok((String::new(), vec![]));
    }
    let charset = charset(&fs::read_to_string(
        models.join("ocr/PP-OCRv6_tiny_rec_onnx/inference.yml"),
    )?)?;
    let mut recognizer = session(&models.join("ocr/PP-OCRv6_tiny_rec_onnx/inference.onnx"))?;
    let rgb = img.to_rgb8();
    let mut recognized = vec![];
    for region in kept {
        let crop = rectify(&rgb, &region);
        let mut text = recognize(&mut recognizer, &crop, &charset)?;
        if accurate && text.1 < 0.85 {
            let reverse = recognize(&mut recognizer, &crop.rotate180(), &charset)?;
            if reverse.1 > text.1 + 0.03 {
                text = reverse;
            }
        }
        if !text.0.trim().is_empty() && text.1 >= 0.45 {
            recognized.push((region, text));
        }
    }
    // Sort by text line, allowing small vertical differences between words on the same line.
    recognized.sort_by(|a, b| a.0.bounds()[1].total_cmp(&b.0.bounds()[1]));
    let mut lines: Vec<Vec<(Region, (String, f32))>> = vec![];
    for entry in recognized {
        let b = entry.0.bounds();
        let center = (b[1] + b[3]) / 2.;
        if let Some(line) = lines.last_mut() {
            let a = line[0].0.bounds();
            if (center - (a[1] + a[3]) / 2.).abs() <= (a[3] - a[1]).min(b[3] - b[1]) * 0.5 {
                line.push(entry);
                continue;
            }
        }
        lines.push(vec![entry]);
    }
    let mut blocks = vec![];
    let mut text_lines = vec![];
    for mut line in lines {
        line.sort_by(|a, b| a.0.bounds()[0].total_cmp(&b.0.bounds()[0]));
        text_lines.push(
            line.iter()
                .map(|(_, t)| t.0.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        );
        for (r, (text, confidence)) in line {
            let b = r.bounds();
            let left = b[0].floor().max(0.).min(img.width() as f32);
            let top = b[1].floor().max(0.).min(img.height() as f32);
            let right = b[2].ceil().min(img.width() as f32).max(left);
            let bottom = b[3].ceil().min(img.height() as f32).max(top);
            blocks.push(
                json!({"text":text,"confidence":confidence,"left":left,"top":top,
                "width":right-left,"height":bottom-top,"points":r.corners}),
            );
        }
    }
    let text = text_lines.join("\n");
    if text.chars().count() > 100_000 {
        bail!("识别文字超过 10 万字，请将图片分成多张后重试");
    }
    Ok((text, blocks))
}

fn coverage(a: [f32; 4], b: [f32; 4]) -> f32 {
    let intersection =
        (a[2].min(b[2]) - a[0].max(b[0])).max(0.) * (a[3].min(b[3]) - a[1].max(b[1])).max(0.);
    intersection
        / ((a[2] - a[0]) * (a[3] - a[1]))
            .min((b[2] - b[0]) * (b[3] - b[1]))
            .max(1.)
}

fn detect(detector: &mut Session, img: &DynamicImage, edge: u32) -> Result<Vec<Region>> {
    let scale = (edge as f32 / img.width().max(img.height()) as f32).min(2.);
    let (w, h) = (
        (img.width() as f32 * scale).round().max(1.) as u32,
        (img.height() as f32 * scale).round().max(1.) as u32,
    );
    let (pw, ph) = (w.div_ceil(32) * 32, h.div_ceil(32) * 32);
    let resized = img.resize_exact(w, h, FilterType::Triangle).to_rgb8();
    let mut canvas = RgbImage::from_pixel(pw, ph, Rgb([255; 3]));
    image::imageops::replace(&mut canvas, &resized, 0, 0);
    let output = predict(
        detector,
        pixels(
            &DynamicImage::ImageRgb8(canvas),
            pw,
            ph,
            true,
            [0.485, 0.456, 0.406],
            [0.229, 0.224, 0.225],
        ),
        ph as usize,
        pw as usize,
    )?;
    let output = output.first().context("OCR 检测输出缺失")?;
    let shape = &output.shape;
    if shape.len() != 4 || shape[0] != 1 || shape[1] != 1 {
        bail!("OCR 检测维度无效");
    }
    let (mw, mh) = (shape[3] as usize, shape[2] as usize);
    if mw * mh != output.data.len() || mw * mh > 4_000_000 {
        bail!("OCR 检测大小无效");
    }
    let mut regions = regions(&output.data, mw, mh);
    for region in &mut regions {
        for p in &mut region.corners {
            p[0] *= pw as f32 / mw as f32 * img.width() as f32 / w as f32;
            p[1] *= ph as f32 / mh as f32 * img.height() as f32 / h as f32;
        }
    }
    Ok(regions
        .into_iter()
        .filter(|r| {
            let b = r.bounds();
            b[0] < img.width() as f32 && b[1] < img.height() as f32 && b[2] > 0. && b[3] > 0.
        })
        .collect())
}

fn regions(map: &[f32], w: usize, h: usize) -> Vec<Region> {
    let mut seen = vec![false; map.len()];
    let mut result = vec![];
    for start in 0..map.len() {
        if seen[start] || !(map[start] >= 0.3) {
            continue;
        }
        seen[start] = true;
        let mut queue = vec![start];
        let mut boundary = vec![];
        let mut sum = 0.;
        let mut i = 0;
        while i < queue.len() {
            let pos = queue[i];
            i += 1;
            let (x, y) = ((pos % w) as i32, (pos / w) as i32);
            sum += map[pos];
            let mut edge = false;
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                    edge = true;
                    continue;
                }
                let n = ny as usize * w + nx as usize;
                if !(map[n] >= 0.3) {
                    edge = true;
                } else if !seen[n] {
                    seen[n] = true;
                    queue.push(n);
                }
            }
            if edge {
                boundary.push([x as f32, y as f32]);
            }
        }
        let score = sum / queue.len() as f32;
        if queue.len() < 6 || score < 0.5 {
            continue;
        }
        if let Some(corners) = text_rectangle(&boundary) {
            result.push(Region {
                corners,
                score,
                clipped: false,
            });
        }
    }
    result
}

fn cross(o: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}
fn text_rectangle(points: &[[f32; 2]]) -> Option<[[f32; 2]; 4]> {
    if points.len() < 3 {
        return None;
    }
    let mut points = points.to_vec();
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then_with(|| a[1].total_cmp(&b[1])));
    points.dedup();
    let mut hull = vec![];
    for p in &points {
        while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], *p) <= 0. {
            hull.pop();
        }
        hull.push(*p);
    }
    let lower = hull.len();
    for p in points.iter().rev().skip(1) {
        while hull.len() > lower && cross(hull[hull.len() - 2], hull[hull.len() - 1], *p) <= 0. {
            hull.pop();
        }
        hull.push(*p);
    }
    hull.pop();
    let mut best = None;
    let mut area = f32::INFINITY;
    for i in 0..hull.len() {
        let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
        let mut angle = (b[1] - a[1]).atan2(b[0] - a[0]);
        while angle > std::f32::consts::FRAC_PI_4 {
            angle -= std::f32::consts::FRAC_PI_2;
        }
        while angle < -std::f32::consts::FRAC_PI_4 {
            angle += std::f32::consts::FRAC_PI_2;
        }
        let (s, c) = angle.sin_cos();
        let mut bounds = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for p in &hull {
            let (x, y) = (p[0] * c + p[1] * s, -p[0] * s + p[1] * c);
            bounds[0] = bounds[0].min(x);
            bounds[1] = bounds[1].min(y);
            bounds[2] = bounds[2].max(x);
            bounds[3] = bounds[3].max(y);
        }
        let (w, h) = (bounds[2] - bounds[0] + 1., bounds[3] - bounds[1] + 1.);
        if w * h < area && w.min(h) >= 2. {
            area = w * h;
            // DB predicts a contracted polygon; unclip before recognizing the original pixels.
            let pad = (w * h / (2. * (w + h)) * 1.5).max(1.);
            let [l, t, r, b] = [
                bounds[0] - pad,
                bounds[1] - pad,
                bounds[2] + pad,
                bounds[3] + pad,
            ];
            best = Some([
                [l * c - t * s, l * s + t * c],
                [r * c - t * s, r * s + t * c],
                [r * c - b * s, r * s + b * c],
                [l * c - b * s, l * s + b * c],
            ]);
        }
    }
    best
}

fn sample(img: &RgbImage, x: f32, y: f32) -> Rgb<u8> {
    let (ix, iy) = (x.floor() as i32, y.floor() as i32);
    let (dx, dy) = (x - ix as f32, y - iy as f32);
    let mut pixel = [0.; 3];
    for oy in 0..2 {
        for ox in 0..2 {
            let (px, py) = (ix + ox, iy + oy);
            let color = if px >= 0 && py >= 0 && px < img.width() as i32 && py < img.height() as i32
            {
                *img.get_pixel(px as u32, py as u32)
            } else {
                Rgb([255; 3])
            };
            let weight = if ox == 0 { 1. - dx } else { dx } * if oy == 0 { 1. - dy } else { dy };
            for c in 0..3 {
                pixel[c] += color[c] as f32 * weight;
            }
        }
    }
    Rgb(pixel.map(|v| v.round().clamp(0., 255.) as u8))
}
fn rectify(img: &RgbImage, region: &Region) -> DynamicImage {
    let p = region.corners;
    let distance =
        |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
    let (w, h) = (distance(p[0], p[1]).max(1.), distance(p[0], p[3]).max(1.));
    // Recognition consumes 48 pixel text height; avoid allocating a full-resolution strip.
    let scale = (64. / w.min(h)).min(1.);
    let (cw, ch) = (
        (w * scale).ceil().clamp(1., 4096.) as u32,
        (h * scale).ceil().clamp(1., 4096.) as u32,
    );
    let crop = RgbImage::from_fn(cw, ch, |x, y| {
        let (u, v) = ((x as f32 + 0.5) / cw as f32, (y as f32 + 0.5) / ch as f32);
        sample(
            img,
            p[0][0] + u * (p[1][0] - p[0][0]) + v * (p[3][0] - p[0][0]),
            p[0][1] + u * (p[1][1] - p[0][1]) + v * (p[3][1] - p[0][1]),
        )
    });
    let crop = DynamicImage::ImageRgb8(crop);
    if h / w > 1.5 { crop.rotate270() } else { crop }
}

fn charset(yml: &str) -> Result<Vec<String>> {
    let mut chars = vec![];
    let mut active = false;
    for line in yml.lines() {
        if line.trim() == "character_dict:" {
            active = true;
            continue;
        }
        if !active {
            continue;
        }
        // Strip YAML indentation only. Unicode whitespace (notably U+3000) is
        // a real dictionary entry; dropping it shifts every following class.
        let trim = line.trim_start_matches([' ', '\t']);
        if let Some(v) = trim.strip_prefix("- ") {
            chars.push(if v.starts_with('\'') && v.ends_with('\'') {
                v[1..v.len() - 1].replace("''", "'")
            } else if v.starts_with('"') {
                serde_json::from_str::<String>(v)?
            } else {
                v.to_owned()
            });
        } else if !line.starts_with(' ') {
            break;
        }
    }
    if chars.is_empty() {
        bail!("OCR 字符表为空");
    }
    chars.push(" ".into());
    Ok(chars)
}
fn recognize(model: &mut Session, crop: &DynamicImage, chars: &[String]) -> Result<(String, f32)> {
    let width = (48. * crop.width() as f64 / crop.height() as f64)
        .ceil()
        .clamp(1., 3200.) as u32;
    let canvas = width.max(320).div_ceil(32) * 32;
    let resized = pixels(crop, width, 48, true, [0.5; 3], [0.5; 3]);
    let mut input = vec![0.; (3 * 48 * canvas) as usize];
    for c in 0..3 {
        for y in 0..48 {
            let src = ((c * 48 + y) * width) as usize;
            let dst = ((c * 48 + y) * canvas) as usize;
            input[dst..dst + width as usize].copy_from_slice(&resized[src..src + width as usize]);
        }
    }
    let output = predict(model, input, 48, canvas as usize)?;
    decode(output.first().context("OCR 识别输出缺失")?, chars)
}
fn decode(out: &Output, chars: &[String]) -> Result<(String, f32)> {
    if out.shape.len() != 3 || out.shape[0] != 1 || out.shape[2] != chars.len() as i64 + 1 {
        bail!(
            "OCR 字符表与识别模型不匹配：输出 {:?}，字符数 {}",
            out.shape,
            chars.len()
        );
    }
    let classes = out.shape[2] as usize;
    if out.data.len() != out.shape[1] as usize * classes {
        bail!("OCR 识别输出大小无效");
    }
    let (mut last, mut sum, mut count) = (0, 0., 0);
    let mut text = String::new();
    for row in out.data.chunks_exact(classes) {
        if row.iter().any(|v| !v.is_finite()) {
            bail!("OCR 识别输出包含无效数值");
        }
        let (index, &value) = row
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap();
        if index != 0 && index != last {
            let total: f32 = row.iter().sum();
            let p = if row.iter().all(|v| *v >= 0.) && (total - 1.).abs() < 0.02 {
                value
            } else {
                1. / row.iter().map(|v| (*v - value).exp()).sum::<f32>()
            };
            text.push_str(&chars[index - 1]);
            sum += p;
            count += 1;
        }
        last = index;
    }
    Ok((text, sum / count.max(1) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ctc_keeps_uncertain_characters_and_ignores_blank_confidence() {
        let out = Output {
            shape: vec![1, 5, 4],
            data: vec![
                0.01, 0.96, 0.02, 0.01, 0.01, 0.96, 0.02, 0.01, 1., 0., 0., 0., 0.1, 0.1, 0.45,
                0.35, 1., 0., 0., 0.,
            ],
        };
        let (text, confidence) = decode(&out, &["中".into(), "文".into(), " ".into()]).unwrap();
        assert_eq!(text, "中文");
        assert!((confidence - 0.705).abs() < 0.0001);
        assert!(decode(&out, &["错".into()]).is_err());
    }
    #[test]
    fn dictionary_preserves_ideographic_space_and_class_offsets() {
        let chars = charset("PostProcess:\n  character_dict:\n  - 中\n  - 　\n  - 文\n").unwrap();
        assert_eq!(chars, vec!["中", "　", "文", " "]);
    }
    #[test]
    fn long_screenshot_tiles_cover_all_pixels_with_overlap() {
        let starts = tile_starts(9000, 1536, 256);
        assert_eq!(starts[0], 0);
        assert_eq!(*starts.last().unwrap() + 1536, 9000);
        assert!(
            starts
                .windows(2)
                .all(|p| p[1] > p[0] && p[1] - p[0] <= 1280)
        );
    }
    #[test]
    fn detection_keeps_more_than_32_lines() {
        let (w, h) = (128, 1000);
        let mut map = vec![0.; w * h];
        for line in 0..50 {
            for y in line * 20 + 3..line * 20 + 9 {
                for x in 5..110 {
                    map[y * w + x] = 0.95;
                }
            }
        }
        assert_eq!(regions(&map, w, h).len(), 50);
    }
    #[test]
    fn rotated_text_is_cropped_along_its_baseline() {
        let points = [[10., 20.], [110., 70.], [105., 80.], [5., 30.]];
        let r = Region {
            corners: text_rectangle(&points).unwrap(),
            score: 1.,
            clipped: false,
        };
        let dx = r.corners[1][0] - r.corners[0][0];
        let dy = r.corners[1][1] - r.corners[0][1];
        assert!((dy / dx - 0.5).abs() < 0.01);
        let img = RgbImage::from_pixel(140, 100, Rgb([255; 3]));
        let crop = rectify(&img, &r);
        assert!(crop.width() > crop.height() * 3);
    }
}
