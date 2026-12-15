// SPDX-License-Identifier: Apache-2.0
'use strict';

const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const { copyFile, mkdir, mkdtemp, readFile, rm, writeFile } = require('node:fs/promises');
const { tmpdir } = require('node:os');
const { join } = require('node:path');
const test = require('node:test');
const { archiveName, executable, platformTarget, sha256, targets } = require('./octofhir.cjs');
const { version } = require('./package.json');

// Release packaging runs on Unix. Build a tiny native argv probe.
test('verified release, cold download, offline npx and tamper checks', async t => {
  const root = await mkdtemp(join(tmpdir(), 'octofhir-npx-'));
  const home = join(root, 'home');
  const savedHome = process.env.HOME;
  process.env.HOME = home;
  t.after(async () => {
    if (savedHome === undefined) delete process.env.HOME;
    else process.env.HOME = savedHome;
    await rm(root, { recursive: true, force: true });
  });
  const source = join(root, 'launcher');
  await mkdir(source);
  await mkdir(home);
  const env = {
    PATH: process.env.PATH, HOME: home,
    npm_config_cache: join(home, 'npm-cache'),
    npm_config_offline: 'true',
    npm_config_update_notifier: 'false',
  };
  const run = (cmd, args, cwd = root) => execFileSync(cmd, args, {
    env, cwd, encoding: 'utf8', stdio: 'pipe',
  });
  for (const file of ['octofhir.cjs', 'prepare-release.cjs', 'package.json', 'LICENSE', 'NOTICE']) {
    await copyFile(join(__dirname, file), join(source, file));
  }
  await writeFile(join(root, 'probe.c'), `
    #include <stdio.h>
    int main(int argc, char **argv) {
      for (int i = 1; i < argc; i++) printf("%s%s", i == 1 ? "" : " ", argv[i]);
      return 0;
    }
  `);
  run('cc', ['probe.c', '-o', 'octofhir']);
  await copyFile(join(root, 'octofhir'), join(root, 'octofhir.exe'));
  const sums = [];
  for (const target of targets.values()) {
    const name = archiveName(target);
    if (name.endsWith('.zip')) run('zip', ['-q', name, 'octofhir.exe']);
    else run('tar', ['-czf', name, 'octofhir']);
    sums.push(await sha256(join(root, name)) + '  ' + name);
  }
  const prepare = () => run(process.execPath, ['prepare-release.cjs', root], source);
  await writeFile(join(root, 'SHA256SUMS'), sums.slice(1).join('\n'));
  assert.throws(prepare, /Missing or incorrect SHA-256/);
  await writeFile(join(root, 'SHA256SUMS'), sums.join('\n'));
  prepare();
  const manifest = JSON.parse(await readFile(join(source, 'manifest.json'), 'utf8'));
  assert.equal(Object.keys(manifest.targets).length, 5);
  const name = archiveName(platformTarget());
  const bytes = await readFile(join(root, name));
  const download = async url => {
    assert.equal(url, 'https://github.com/octofhir/fhir-toolbox/releases/download/cli-v' + version + '/' + name);
    return new Response(bytes);
  };
  await assert.rejects(executable(manifest, true), /not cached/);
  await assert.rejects(executable(manifest, false, async () => new Response('bad')), /Archive SHA-256/);
  const bad = structuredClone(manifest);
  bad.targets[platformTarget()].binary = '0'.repeat(64);
  await assert.rejects(executable(bad, false, download), /Binary SHA-256/);
  const cached = await executable(manifest, false, download);
  assert.equal(await executable(manifest, true), cached);

  const packed = JSON.parse(run('npm', ['pack', '--json'], source))[0];
  assert.equal(packed.filename, 'octofhir-cli-' + version + '.tgz');
  assert.ok(packed.files.some(f => f.path === 'manifest.json'));
  const launch = (...extra) => run('npx', [
    '--yes', '--offline', '--package=' + join(source, packed.filename),
    'octofhir', 'package', 'resolve', 'http://example.org/test|1', ...extra,
  ]);
  assert.equal(launch().trim(), '--offline package resolve http://example.org/test|1');
  assert.equal(launch('--offline').trim(), 'package resolve http://example.org/test|1 --offline');
  await writeFile(cached, 'corrupt');
  assert.throws(launch, /SHA-256 mismatch/);
});
