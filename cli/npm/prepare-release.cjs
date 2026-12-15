// SPDX-License-Identifier: Apache-2.0
'use strict';

// Run after the release jobs have tested their native binaries and assembled SHA256SUMS.
const { readFile, writeFile, rm, mkdtemp } = require('node:fs/promises');
const { tmpdir } = require('node:os');
const { join, resolve } = require('node:path');
const { archiveName, extract, sha256, targets } = require('./octofhir.cjs');
const { version } = require('./package.json');
const output = join(__dirname, 'manifest.json');

async function main(input) {
  if (!input) throw new Error('Usage: node prepare-release.cjs <release-directory>');
  if (input === '--check') {
    const manifest = JSON.parse(await readFile(output, 'utf8'));
    if (manifest.version !== version) throw new Error('Regenerate manifest for ' + version);
    for (const target of targets.values()) {
      const pins = manifest.targets[target];
      if (!pins || ![pins.binary, pins.archive].every(hash => /^[0-9a-f]{64}$/.test(hash))) {
        throw new Error('Missing SHA-256 for ' + target);
      }
    }
    return;
  }

  await rm(output, { force: true });
  const dir = resolve(input);
  const sums = new Map();
  for (const line of (await readFile(join(dir, 'SHA256SUMS'), 'utf8')).trim().split(/\r?\n/)) {
    const match = /^([a-f0-9]{64})\s+\*?(\S+)$/.exec(line);
    if (!match || sums.has(match[2])) throw new Error('Invalid or duplicate checksum: ' + line);
    sums.set(match[2], match[1]);
  }
  const manifest = { version, targets: {} };
  const work = await mkdtemp(join(tmpdir(), 'octofhir-pack-'));
  try {
    for (const target of targets.values()) {
      const name = archiveName(target);
      const archive = join(dir, name);
      const digest = await sha256(archive);
      if (digest !== sums.get(name)) throw new Error('Missing or incorrect SHA-256 for ' + name);
      const binary = join(work, target);
      extract(archive, binary);
      manifest.targets[target] = { archive: digest, binary: await sha256(binary) };
      await rm(binary);
    }
    await writeFile(output, JSON.stringify(manifest, null, 2) + '\n');
  } finally {
    await rm(work, { recursive: true, force: true });
  }
}

main(process.argv[2]).catch(error => {
  console.error(error.message);
  process.exitCode = 1;
});
