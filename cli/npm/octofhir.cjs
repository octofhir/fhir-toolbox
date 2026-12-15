#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
'use strict';

const { createHash } = require('node:crypto');
const fs = require('node:fs');
const { mkdir, mkdtemp, chmod, rename, rm } = fs.promises;
const { homedir } = require('node:os');
const { basename, dirname, join } = require('node:path');
const { spawnSync } = require('node:child_process');
const { pipeline } = require('node:stream/promises');
const { version } = require('./package.json');

const targets = new Map([
  ['darwin-x64', 'x86_64-apple-darwin'],
  ['darwin-arm64', 'aarch64-apple-darwin'],
  ['linux-x64', 'x86_64-unknown-linux-gnu'],
  ['linux-arm64', 'aarch64-unknown-linux-gnu'],
  ['win32-x64', 'x86_64-pc-windows-msvc'],
]);

function platformTarget() {
  const platform = process.platform + '-' + process.arch;
  const target = targets.get(platform);
  if (!target) throw new Error('Unsupported platform: ' + platform);
  if (process.platform === 'linux' && !process.report.getReport().header.glibcVersionRuntime) {
    throw new Error('OctoFHIR for Linux requires glibc.');
  }
  return target;
}

function archiveName(target) {
  return 'octofhir-' + target + (target.endsWith('windows-msvc') ? '.zip' : '.tar.gz');
}

async function sha256(path) {
  const hash = createHash('sha256');
  for await (const bytes of fs.createReadStream(path)) hash.update(bytes);
  return hash.digest('hex');
}

// Stream only the executable to an exclusive file. Do not unpack archive paths.
function extract(archive, destination) {
  const windows = archive.endsWith('.zip');
  const binary = windows ? 'octofhir.exe' : 'octofhir';
  const useUnzip = windows && process.platform !== 'win32';
  // Git for Windows can put GNU tar before the built-in ZIP-capable bsdtar.
  const tar = process.platform === 'win32'
    ? join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'tar.exe')
    : 'tar';
  const fd = fs.openSync(destination, 'wx', 0o600);
  try {
    const result = spawnSync(useUnzip ? 'unzip' : tar,
      [useUnzip ? '-p' : '-xOf', basename(archive), binary],
      { cwd: dirname(archive), stdio: ['ignore', fd, 'inherit'], windowsHide: true });
    if (result.error) throw result.error;
    if (result.status !== 0 || !fs.fstatSync(fd).size) {
      throw new Error('Cannot extract ' + binary + ' from ' + archive);
    }
  } finally {
    fs.closeSync(fd);
  }
}

async function executable(manifest, offline, download = fetch) {
  const target = platformTarget();
  const pins = manifest.targets[target];
  if (manifest.version !== version || !pins || !/^[a-f0-9]{64}$/.test(pins.binary)) {
    throw new Error('Invalid OctoFHIR release manifest');
  }
  const root = join(homedir(), '.cache', 'octofhir', version, target, pins.binary);
  const binary = process.platform === 'win32' ? 'octofhir.exe' : 'octofhir';
  const cached = join(root, binary);
  if (fs.existsSync(cached)) {
    if (await sha256(cached) !== pins.binary) {
      throw new Error('SHA-256 mismatch. Remove the corrupted file: ' + cached);
    }
    return cached;
  }
  if (offline) throw new Error('OctoFHIR is not cached. Run octofhir --version online first.');

  await mkdir(root, { recursive: true, mode: 0o700 });
  const staging = await mkdtemp(join(root, 'download-'));
  try {
    const name = archiveName(target);
    const archive = join(staging, name);
    const url = 'https://github.com/octofhir/fhir-toolbox/releases/download/cli-v' + version + '/' + name;
    const response = await download(url, { signal: AbortSignal.timeout(120000) });
    if (!response.ok) throw new Error('HTTP ' + response.status + ' downloading ' + url);
    await pipeline(response.body, fs.createWriteStream(archive, { flags: 'wx', mode: 0o600 }));
    if (await sha256(archive) !== pins.archive) throw new Error('Archive SHA-256 mismatch');
    const candidate = join(staging, binary);
    extract(archive, candidate);
    if (await sha256(candidate) !== pins.binary) throw new Error('Binary SHA-256 mismatch');
    await chmod(candidate, 0o755);
    await rename(candidate, cached);
    return cached;
  } finally {
    await rm(staging, { recursive: true, force: true });
  }
}

async function main() {
  const args = process.argv.slice(2);
  const offline = args.includes('--offline') || process.env.npm_config_offline === 'true';
  if (offline && !args.includes('--offline')) args.unshift('--offline');
  const binary = await executable(require('./manifest.json'), offline);
  const result = spawnSync(binary, args, { stdio: 'inherit' });
  if (result.error) throw result.error;
  if (result.signal) process.kill(process.pid, result.signal);
  process.exitCode = result.status ?? 1;
}

if (require.main === module) {
  main().catch(error => {
    console.error('octofhir: ' + error.message);
    process.exitCode = 1;
  });
}
module.exports = { archiveName, executable, extract, platformTarget, sha256, targets };
