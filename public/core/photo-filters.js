// Each library, person, or smart-album selection starts a new photo query.
export function resetPhotoFilters(state, filters = {}) {
  for (const key of ['personId', 'personName', 'cityCode', 'cityName', 'label', 'text', 'hasLocation', 'from', 'before']) delete state[key];
  Object.assign(state, { albumId: null, favoriteOnly: false, year: null }, filters);
}

export function describePhotoFilters(state) {
  const filters = [];
  if (state.personId) filters.push(state.personName ? `人物：${state.personName}` : '人物筛选');
  if (state.cityCode) filters.push(`城市：${state.cityName || state.cityCode}`);
  if (state.label) filters.push(`标签：${state.label}`);
  if (state.text) filters.push(`文字：${state.text}`);
  if (state.hasLocation !== undefined) filters.push(state.hasLocation ? '有位置信息' : '无位置信息');
  if (state.from || state.before) filters.push('日期范围');
  return filters.join(' · ');
}
