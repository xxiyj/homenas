中国行政区边界来源：阿里云 DataV GeoAtlas，https://datav.aliyun.com/portal/school/atlas/area_selector 。

`china-cities.json` 是各省 `https://geo.datav.aliyun.com/areas_v3/bound/{adcode}_full.json` 的地级行政区边界，用于本地照片 GPS 城市归属；直辖市、港澳及台湾使用对应区域边界。未命中边界的 GPS 不推测城市，也不会发送到外部服务。

`public/data/china-map.json` 为同一来源的全国省级底图，包含南海诸岛。运行 `node scripts/build-china-map.mjs` 可同步更新两个文件。当前数据下载日期：2026-11-08。行政区划以数据源提供的版本为准。
