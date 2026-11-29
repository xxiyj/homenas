//! Offline city boundaries and permission-filtered GPS photo coordinates.
use super::{excluded, exclusions, visible};
use crate::{
    api::{Reply, num, ok, strv},
    store::{Store, User},
};
use anyhow::Result;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::OnceLock};
pub(super) fn map(s: &Store, u: &User) -> Result<Reply> {
    let ids = visible(s, u)?;
    let names = exclusions(s);
    let mut cities: BTreeMap<String, Value> = BTreeMap::new();
    let lookup: BTreeMap<&str, &Value> =
        cities_data().iter().map(|c| (strv(c, "code"), c)).collect();
    let mut total = 0;
    let mut located = 0;
    let mut points = vec![];
    let mut query=s.db.prepare("SELECT p.root_id,p.relative_path,p.size,p.mtime_ms,p.taken_at,l.latitude,l.longitude,l.city_code FROM photos p LEFT JOIN photo_locations l ON l.root_id=p.root_id AND l.relative_path=p.relative_path ORDER BY p.taken_at DESC,p.relative_path,p.root_id")?;
    let rows = query.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<f64>>(5)?,
            r.get::<_, Option<f64>>(6)?,
            r.get::<_, Option<String>>(7)?,
        ))
    })?;
    for row in rows {
        let (id, path, size, mtime, date, lat, lon, code) = row?;
        if !ids.contains(&id) || excluded(&names, id, &path) {
            continue;
        }
        total += 1;
        let (Some(lat), Some(lon)) = (lat, lon) else {
            continue;
        };
        let encoded = url::form_urlencoded::byte_serialize(path.as_bytes()).collect::<String>();
        let photo = json!({"rootId":id,"path":path,"name":path.rsplit(['/', '\\']).next().unwrap_or(&path),"size":size,"mtime":mtime,"takenAt":date,"timeSource":"mtime","latitude":lat,"longitude":lon,"cityCode":code,"thumbnail":format!("/api/photos/{id}/thumbnail?path={encoded}&v={size}-{mtime}"),"original":format!("/api/photos/{id}/original?path={encoded}")});
        points.push(photo.clone());
        located += 1;
        if let Some(city) = code.as_deref().and_then(|c| lookup.get(c)) {
            let entry=cities.entry(strv(city,"code").into()).or_insert_with(||json!({"code":city["code"],"name":city["name"],"province":city["province"],"longitude":city["center"][0],"latitude":city["center"][1],"photoCount":0,"cover":photo}));
            entry["photoCount"] = json!(num(entry, "photoCount", 0) + 1);
        }
    }
    ok(
        json!({"cities":cities.into_values().collect::<Vec<_>>(),"locatedCount":located,"unlocatedCount":total-located,"total":total,"points":points,"clusters":[],"tracks":[]}),
    )
}

static CITIES: OnceLock<Vec<Value>> = OnceLock::new();
fn cities_data() -> &'static Vec<Value> {
    CITIES.get_or_init(|| {
        serde_json::from_str(include_str!("../../../src/data/china-cities.json")).unwrap()
    })
}
fn ring(ring: &Value, x: f64, y: f64) -> bool {
    let Some(points) = ring.as_array() else {
        return false;
    };
    if points.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = points.len() - 1;
    for i in 0..points.len() {
        let (xi, yi) = (
            points[i][0].as_f64().unwrap_or(0.),
            points[i][1].as_f64().unwrap_or(0.),
        );
        let (xj, yj) = (
            points[j][0].as_f64().unwrap_or(0.),
            points[j][1].as_f64().unwrap_or(0.),
        );
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}
pub(super) fn city(lat: f64, lon: f64) -> Option<&'static Value> {
    let cities = cities_data();
    cities.iter().find(|c| {
        let coords = &c["geometry"]["coordinates"];
        let polys = if strv(&c["geometry"], "type") == "Polygon" {
            vec![coords]
        } else {
            coords
                .as_array()
                .map(|a| a.iter().collect())
                .unwrap_or_default()
        };
        polys.into_iter().any(|poly| {
            poly.as_array().is_some_and(|rings| {
                !rings.is_empty()
                    && ring(&rings[0], lon, lat)
                    && !rings[1..].iter().any(|r| ring(r, lon, lat))
            })
        })
    })
}
