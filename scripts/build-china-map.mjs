// Refresh the bundled, offline map and prefecture boundaries from DataV.
import fs from 'node:fs/promises';

const base = 'https://geo.datav.aliyun.com/areas_v3/bound/';
async function load(code) {
  const response = await fetch(`${base}${code}_full.json`, { signal: AbortSignal.timeout(30_000) });
  if (!response.ok) throw new Error(`${code}: HTTP ${response.status}`);
  return response.json();
}
const country = await load('100000');
const direct = new Set([110000, 120000, 310000, 500000, 710000, 810000, 820000]);
const provinces = country.features.filter(f => Number.isInteger(f.properties.adcode));
const cities = [];
for (let i = 0; i < provinces.length; i += 4) {
  const batches = await Promise.all(provinces.slice(i, i + 4).map(async province => {
    const features = direct.has(province.properties.adcode) ? [province] : (await load(province.properties.adcode)).features;
    return features.filter(f => f.properties.name && f.geometry).map(f => ({
      code: String(f.properties.adcode), name: f.properties.name, province: province.properties.name,
      center: f.properties.center || f.properties.centroid, geometry: f.geometry
    }));
  }));
  cities.push(...batches.flat());
}
// Retain boundary vertices; round only beyond about one metre.
const round = (_, value) => typeof value === 'number' ? Math.round(value * 100000) / 100000 : value;
await fs.mkdir(new URL('../public/data/', import.meta.url), { recursive: true });
await fs.mkdir(new URL('../src/data/', import.meta.url), { recursive: true });
await fs.writeFile(new URL('../public/data/china-map.json', import.meta.url), JSON.stringify({
  source: `${base}100000_full.json`,
  features: country.features.map(f => ({ name: f.properties.name, center: f.properties.centroid || f.properties.center, geometry: f.geometry }))
}, round));
await fs.writeFile(new URL('../src/data/china-cities.json', import.meta.url), JSON.stringify(cities, round));
console.log(`Bundled ${provinces.length} provinces and ${cities.length} cities/regions.`);
