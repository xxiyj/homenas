// Development browser fixtures only; never starts a backend.
import fs from 'node:fs/promises';
import path from 'node:path';
export const pause = ms => new Promise(resolve => setTimeout(resolve, ms));
export async function writeReport(name, result) {
  await fs.mkdir('.data', { recursive: true });
  const file = path.resolve('.data', name);
  await fs.writeFile(file, JSON.stringify(result, null, 2));
  return file;
}
