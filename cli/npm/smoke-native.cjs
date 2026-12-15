// SPDX-License-Identifier: Apache-2.0
'use strict';

// A native runner has only its own archive. Pack a private, single-target
// fixture in a temporary directory, leaving the release manifest untouched.
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const { createReadStream } = require('node:fs');
const { copyFile, mkdir, mkdtemp, realpath, rm, writeFile } = require('node:fs/promises');
const { homedir, tmpdir } = require('node:os');
const { dirname, join, resolve } = require('node:path');
const { archiveName, executable, platformTarget, sha256 } = require('./octofhir.cjs');
const pkg = require('./package.json');

async function main() {
  if (!process.argv[2] || !process.env.npm_execpath) {
    throw new Error('Usage: npm run smoke-native -- ../dist');
  }
  const target = platformTarget();
  const name = archiveName(target);
  const archive = resolve(process.argv[2], name);
  const binary = resolve(__dirname, '../target/release',
    process.platform === 'win32' ? 'octofhir.exe' : 'octofhir');
  const pins = { archive: await sha256(archive), binary: await sha256(binary) };
  const manifest = { version: pkg.version, targets: { [target]: pins } };
  const home = await mkdtemp(join(tmpdir(), 'octofhir-native-'));
  try {
    process.env.HOME = process.env.USERPROFILE = home;
    assert.equal(resolve(homedir()), resolve(home));
    const env = {
      PATH: process.env.PATH, HOME: home, USERPROFILE: home,
      npm_config_cache: join(home, 'cache'), npm_config_offline: 'true',
      npm_config_update_notifier: 'false',
    };
    for (const key of ['SystemRoot', 'WINDIR', 'ComSpec', 'PATHEXT', 'TEMP', 'TMP']) {
      if (process.env[key]) env[key] = process.env[key];
    }
    const source = join(home, 'launcher');
    await mkdir(source);
    const fixture = { ...pkg, private: true, scripts: {} };
    await writeFile(join(source, 'package.json'), JSON.stringify(fixture));
    await writeFile(join(source, 'manifest.json'), JSON.stringify(manifest));
    await copyFile(join(__dirname, 'octofhir.cjs'), join(source, 'octofhir.cjs'));

    // Run npm/npx with Node directly so no .cmd shim or shell is required on Windows.
    const npm = await realpath(process.env.npm_execpath);
    const npx = join(dirname(npm), 'npx-cli.js');
    const run = (cwd, args) => execFileSync(process.execPath, args,
      { cwd, env, encoding: 'utf8', timeout: 60000 });
    const [pack] = JSON.parse(run(source, [npm, 'pack', '--json']));
    const packagePath = join(source, pack.filename);

    await executable(manifest, false, async url => {
      assert.ok(url.endsWith('/cli-v' + pkg.version + '/' + name));
      return new Response(createReadStream(archive));
    });
    const output = run(home, [npx, '--yes', '--offline', '--package=' + packagePath,
      'octofhir', '--offline', 'doctor', '--format', 'json']);
    const info = JSON.parse(output);
    assert.equal(info.version, pkg.version);
    assert.equal(info.arch, target.split('-')[0]);
    assert.equal(info.offline, true);
    console.log(output.trim());
  } finally {
    await rm(home, { recursive: true, force: true, maxRetries: 3 });
  }
}

main().catch(error => {
  console.error(error.message);
  process.exitCode = 1;
});
