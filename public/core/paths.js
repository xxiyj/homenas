// Keep the original Windows path for filesystem requests; simplify only its label.
export const displayPath = (path = '') => path.replace(/^\\\\\?\\UNC\\/i, '\\\\').replace(/^\\\\\?\\/, '');
