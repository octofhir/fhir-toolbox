// SPDX-License-Identifier: Apache-2.0
'use strict';

// Verify the actual npm tarball against this runner's native release archive
// before the GitHub release exists. No registry or GitHub access is required.
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const { mkdtemp, rm } = require('node:fs/promises');
const { createReadStream } = require('node:fs');
const { tmpdir } = require('node:os');
const { join, resolve } = require('node:path');
const { archiveName, executable, platformTarget } = require('./octofhir.cjs');
const { version } = require('./package.json');

async function verify() {
  const dir = resolve(process.argv[2]);
  const packagePath = join(dir, 'octofhir-cli-' + version + '.tgz');
  const home = await mkdtemp(join(tmpdir(), 'octofhir-smoke-'));
  process.env.HOME = home;
  try {
    await executable(require('./manifest.json'), false, async url => {
      const name = archiveName(platformTarget());
      assert.ok(url.endsWith('/cli-v' + version + '/' + name));
      return new Response(createReadStream(join(dir, name)));
    });
    const output = execFileSync('npx', [
      '--yes', '--offline', '--package=' + packagePath,
      'octofhir', '--offline', 'doctor', '--format', 'json',
    ], {
      cwd: home, encoding: 'utf8', timeout: 60000,
      env: {
        PATH: process.env.PATH, HOME: home,
        npm_config_cache: join(home, 'npm-cache'),
        npm_config_update_notifier: 'false',
      },
    });
    const info = JSON.parse(output);
    assert.equal(info.version, version);
    assert.equal(info.arch, platformTarget().split('-')[0]);
    assert.equal(info.offline, true);
    console.log(output.trim());
  } finally {
    await rm(home, { recursive: true, force: true });
  }
}

verify().catch(error => {
  console.error(error.message);
  process.exitCode = 1;
});
