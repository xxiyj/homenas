use anyhow::{Context, Result, bail};
use rusqlite::{Transaction, params};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

struct Face {
    bounds: [f64; 4],
    confidence: f64,
    quality: f64,
    vector: Vec<f32>,
}
struct Previous {
    id: i64,
    person: Option<i64>,
    bounds: [f64; 4],
    confirmed: bool,
}
type References = BTreeMap<i64, Vec<Vec<f32>>>;

fn vector(bytes: &[u8]) -> Option<Vec<f32>> {
    if bytes.len() != 512 * 4 {
        return None;
    }
    normalize(
        bytes
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect(),
    )
}
fn normalize(mut v: Vec<f32>) -> Option<Vec<f32>> {
    if v.len() != 512 || v.iter().any(|x| !x.is_finite()) {
        return None;
    }
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if !norm.is_finite() || norm < 1e-6 {
        return None;
    }
    for x in &mut v {
        *x /= norm;
    }
    Some(v)
}
fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
fn overlap(a: [f64; 4], b: [f64; 4]) -> f64 {
    let area = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let height = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    let intersection = area.max(0.) * height.max(0.);
    intersection / (a[2] * a[3] + b[2] * b[3] - intersection).max(1.)
}
fn cluster(refs: &References, v: &[f32], excluded: &HashSet<i64>) -> Option<i64> {
    let mut scores = vec![];
    for (&id, vectors) in refs {
        if excluded.contains(&id) {
            continue;
        }
        let mut matches: Vec<f32> = vectors.iter().map(|reference| dot(v, reference)).collect();
        matches.sort_by(|a, b| b.total_cmp(a));
        let Some(&best) = matches.first() else {
            continue;
        };
        // Require one strong reference or support from multiple views. An unrelated early
        // reference must not veto a match, and two plausible people must remain separate.
        let support = matches.get(1).copied().unwrap_or(best);
        if best < 0.58 && !(matches.len() >= 2 && best >= 0.52 && support >= 0.48) {
            continue;
        }
        scores.push((id, best * 0.65 + support * 0.35));
    }
    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    scores
        .first()
        .filter(|x| scores.get(1).is_none_or(|y| x.1 - y.1 >= 0.06))
        .map(|x| x.0)
}

pub(crate) fn save(
    tx: &Transaction,
    owner: i64,
    root: i64,
    path: &str,
    values: &Value,
) -> Result<()> {
    let input = values.as_array().context("缺少人脸识别结果")?;
    if input.len() > 256 {
        bail!("人脸结果超过 256 个");
    }
    let mut faces = vec![];
    for value in input {
        let number = |key: &str| {
            value[key]
                .as_f64()
                .filter(|v| v.is_finite())
                .context("人脸坐标无效")
        };
        let bounds = [
            number("left")?,
            number("top")?,
            number("width")?,
            number("height")?,
        ];
        if bounds[0] < 0. || bounds[1] < 0. || bounds[2] <= 0. || bounds[3] <= 0. {
            bail!("人脸区域无效");
        }
        let confidence = number("confidence")?.clamp(0., 1.);
        let quality = number("quality")?.clamp(0., 1.);
        let raw = value["embedding"]
            .as_array()
            .context("缺少人脸向量")?
            .iter()
            .map(|v| v.as_f64().unwrap_or(f64::NAN) as f32)
            .collect();
        let vector = normalize(raw).context("人脸向量无效")?;
        faces.push(Face {
            bounds,
            confidence,
            quality,
            vector,
        });
    }
    let old = tx.prepare("SELECT f.id,f.person_id,f.left,f.top,f.width,f.height,f.assignment_source='manual' OR COALESCE(p.name!='未命名人物',0) FROM photo_faces f LEFT JOIN ai_people p ON p.id=f.person_id WHERE f.root_id=?1 AND f.relative_path=?2")?
        .query_map(params![root,path],|r| Ok(Previous { id:r.get(0)?,person:r.get(1)?,
            bounds:[r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?],confirmed:r.get(6)? }))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // Match geometry before grouping, so face IDs, user assignments and cover links survive.
    let mut pairs = vec![];
    for (i, face) in faces.iter().enumerate() {
        for (j, previous) in old.iter().enumerate() {
            let score = overlap(face.bounds, previous.bounds);
            if score >= 0.35 {
                pairs.push((i, j, score));
            }
        }
    }
    pairs.sort_by(|a, b| b.2.total_cmp(&a.2));
    let (mut used, mut matched) = (HashSet::new(), BTreeMap::new());
    for (i, j, _) in pairs {
        if !matched.contains_key(&i) && used.insert(j) {
            matched.insert(i, j);
        }
    }
    let mut refs = References::new();
    let mut photos = HashSet::new();
    let mut q = tx.prepare("SELECT person_id,embedding,root_id,relative_path FROM photo_faces WHERE person_id IS NOT NULL AND embedding IS NOT NULL AND quality>=0.55 AND NOT(root_id=?1 AND relative_path=?2) ORDER BY quality DESC,confidence DESC,id DESC")?;
    let rows = q.query_map(params![root, path], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, Vec<u8>>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    for row in rows {
        let (id, bytes, r, p) = row?;
        let group = refs.entry(id).or_default();
        if group.len() >= 12 || !photos.insert((id, r, p)) {
            continue;
        }
        if let Some(v) = vector(&bytes) {
            // Near-identical burst photos should not displace different poses in the reference set.
            if group.iter().all(|other| dot(other, &v) < 0.98) {
                group.push(v);
            }
        }
    }
    let mut order: Vec<usize> = (0..faces.len()).collect();
    order.sort_by(|a, b| {
        let confirmed = |i: &usize| matched.get(i).is_some_and(|j| old[*j].confirmed);
        confirmed(b)
            .cmp(&confirmed(a))
            .then_with(|| faces[*b].quality.total_cmp(&faces[*a].quality))
    });
    let mut assigned = HashSet::new();
    for i in order {
        let face = &faces[i];
        let previous = matched.get(&i).map(|j| &old[*j]);
        let confirmed = previous.is_some_and(|p| p.confirmed);
        let person = if confirmed {
            previous.and_then(|p| p.person)
        } else if face.quality >= 0.55 {
            cluster(&refs, &face.vector, &assigned).or_else(|| {
                previous
                    .and_then(|p| p.person)
                    .filter(|id| !assigned.contains(id))
            })
        } else {
            previous
                .and_then(|p| p.person)
                .filter(|id| !assigned.contains(id))
        };
        let person = if person.is_none() && !confirmed && face.quality >= 0.55 {
            tx.execute("INSERT INTO ai_people(name,created_by,cover_root_id,cover_relative_path) VALUES('未命名人物',?1,?2,?3)",params![owner,root,path])?;
            Some(tx.last_insert_rowid())
        } else {
            person
        };
        if let Some(id) = person {
            assigned.insert(id);
        }
        let bytes: Vec<u8> = face.vector.iter().flat_map(|v| v.to_le_bytes()).collect();
        let [left, top, width, height] = face.bounds;
        let source = if confirmed { "manual" } else { "ai" };
        if let Some(p) = previous {
            tx.execute("UPDATE photo_faces SET person_id=?1,left=?2,top=?3,width=?4,height=?5,confidence=?6,embedding=?7,quality=?8,assignment_source=?9 WHERE id=?10",
                params![person,left,top,width,height,face.confidence,bytes,face.quality,source,p.id])?;
        } else {
            tx.execute("INSERT INTO photo_faces(root_id,relative_path,person_id,left,top,width,height,confidence,embedding,quality,assignment_source) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                params![root,path,person,left,top,width,height,face.confidence,bytes,face.quality,source])?;
        }
    }
    for (j, previous) in old.iter().enumerate() {
        // A new detector missing a previously confirmed face must not erase manual work.
        if !used.contains(&j) && !previous.confirmed {
            tx.execute("DELETE FROM photo_faces WHERE id=?1", [previous.id])?;
        }
    }
    tx.execute("DELETE FROM ai_people WHERE name='未命名人物' AND NOT EXISTS(SELECT 1 FROM photo_faces WHERE person_id=ai_people.id)",[])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(x: f32, y: f32) -> Vec<f32> {
        let mut v = vec![0.; 512];
        v[0] = x;
        v[1] = y;
        normalize(v).unwrap()
    }
    #[test]
    fn multiple_views_can_match_despite_a_bad_first_reference() {
        let refs = [(1, vec![v(0., 1.), v(1., 0.), v(0.95, 0.1)])]
            .into_iter()
            .collect();
        assert_eq!(cluster(&refs, &v(1., 0.), &HashSet::new()), Some(1));
        assert_eq!(cluster(&refs, &v(1., 0.), &[1].into_iter().collect()), None);
    }
    #[test]
    fn ambiguous_people_are_not_automatically_merged() {
        let refs = [(1, vec![v(1., 0.)]), (2, vec![v(0.99, 0.01)])]
            .into_iter()
            .collect();
        assert_eq!(cluster(&refs, &v(1., 0.), &HashSet::new()), None);
        assert!(normalize(vec![0.; 512]).is_none());
        assert!(normalize(vec![f32::NAN; 512]).is_none());
    }
    #[test]
    fn reanalysis_preserves_manual_face_ids_and_missed_manual_faces() {
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../schema.sql")).unwrap();
        db.execute(
            "INSERT INTO users(id,username,password_hash,role) VALUES(1,'owner','unused','owner')",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO roots(id,name,path) VALUES(1,'photos','C:/photos')",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO photos(root_id,relative_path,size,mtime_ms) VALUES(1,'a.jpg',1,1)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO ai_people(id,name,created_by) VALUES(1,'家人',1)",
            [],
        )
        .unwrap();
        db.execute("INSERT INTO photo_faces(id,root_id,relative_path,person_id,left,top,width,height,confidence,assignment_source) VALUES(7,1,'a.jpg',1,10,20,100,100,0.9,'manual'),(8,1,'a.jpg',1,200,20,30,30,0.8,'manual')",[]).unwrap();
        let tx = db.transaction().unwrap();
        save(&tx,1,1,"a.jpg",&serde_json::json!([{"left":11,"top":21,"width":100,"height":100,"confidence":0.99,"quality":0.95,"embedding":v(1.,0.)}])).unwrap();
        tx.commit().unwrap();
        let rows: Vec<(i64, i64)> = db
            .prepare("SELECT id,person_id FROM photo_faces ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(rows, vec![(7, 1), (8, 1)]);
    }
}
