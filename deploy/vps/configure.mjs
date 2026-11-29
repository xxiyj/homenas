import fs from 'node:fs/promises';
import crypto from 'node:crypto';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const dir = path.dirname(fileURLToPath(import.meta.url));
const [domain, email] = process.argv.slice(2);
if (!/^(?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+[a-z]{2,}$/i.test(domain || '') || !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(email || '')) {
  throw new Error('Usage: node configure.mjs nas.your-domain.com admin@your-domain.com');
}
// Exclusive writes prevent accidental rotation of live secrets.
for (const file of ['.env', 'frps.toml', '../windows/frpc.toml']) {
  try { await fs.access(path.join(dir, file)); throw new Error(`${file} already exists; edit the existing configuration instead.`); }
  catch (error) { if (error.code !== 'ENOENT') throw error; }
}
const secret = crypto.randomBytes(32).toString('hex');
await fs.writeFile(path.join(dir, '.env'), `NAS_DOMAIN=${domain}\nACME_EMAIL=${email}\n`, { flag: 'wx', mode: 0o600 });
const frps = (await fs.readFile(path.join(dir, 'frps.toml.example'), 'utf8')).replace('REPLACE_WITH_64_HEX_CHAR_SECRET', secret);
await fs.writeFile(path.join(dir, 'frps.toml'), frps, { flag: 'wx', mode: 0o600 });
const frpc = (await fs.readFile(path.join(dir, '../windows/frpc.toml.example'), 'utf8'))
  .replaceAll('nas.example.com', domain).replace('REPLACE_WITH_THE_SAME_SECRET_AS_FRPS', secret);
await fs.writeFile(path.join(dir, '../windows/frpc.toml'), frpc, { flag: 'wx', mode: 0o600 });
console.log('Configuration generated. Transfer windows/frpc.toml privately; keep its token secret.');
