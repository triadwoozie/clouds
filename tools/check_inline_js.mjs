import { readFile } from 'node:fs/promises';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const htmlPath = fileURLToPath(new URL('../index.html', import.meta.url));
const html = await readFile(htmlPath, 'utf8');
const scriptTags = /<script\b([^>]*)>([\s\S]*?)<\/script\s*>/gi;
let checked = 0;
let match;

while ((match = scriptTags.exec(html)) !== null) {
  const [, attributes, source] = match;
  if (/\bsrc\s*=/i.test(attributes)) continue;

  const typeMatch = attributes.match(/\btype\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))/i);
  const type = (typeMatch?.[1] || typeMatch?.[2] || typeMatch?.[3] || '').trim().toLowerCase();
  const isModule = type === 'module';
  if (type && !isModule && !/^(?:text|application)\/(?:javascript|ecmascript)(?:\s*;|$)/i.test(type)) {
    continue;
  }

  const args = ['--check'];
  if (isModule) args.push('--input-type=module');
  const result = spawnSync(process.execPath, args, { input: source, encoding: 'utf8' });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    process.stderr.write(`Inline script ${checked + 1} in ${htmlPath} failed syntax check:\n`);
    process.stderr.write(result.stderr || result.stdout || `node exited with ${result.status}\n`);
    process.exit(result.status || 1);
  }
  checked += 1;
}

if (checked === 0) throw new Error(`No executable inline scripts found in ${htmlPath}.`);
console.log(`Syntax-checked ${checked} inline script${checked === 1 ? '' : 's'} in index.html.`);
