// Run with: node --test .github/scripts/set-version.test.js
const { test } = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const script = path.join(__dirname, 'set-version.js');

const cargoToml = `[package]
name = "wayfinder"
version = "0.1.0"
edition = "2024"

[dependencies]
serde = { version = "1.0.229", features = ["derive"] }
`;

const cargoLock = `version = 4

[[package]]
name = "serde"
version = "1.0.229"

[[package]]
name = "wayfinder"
version = "0.1.0"
dependencies = [
 "serde",
]
`;

function fixture(lock) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'set-version-'));
  fs.writeFileSync(path.join(dir, 'Cargo.toml'), cargoToml);
  fs.writeFileSync(path.join(dir, 'Cargo.lock'), lock);
  return dir;
}

function run(dir, version) {
  return spawnSync(process.execPath, [script, version], { cwd: dir, encoding: 'utf8' });
}

test('sets the package version in Cargo.toml and Cargo.lock only', () => {
  const dir = fixture(cargoLock);
  const r = run(dir, '1.2.3-beta.4');
  assert.strictEqual(r.status, 0, r.stderr);
  const toml = fs.readFileSync(path.join(dir, 'Cargo.toml'), 'utf8');
  const lock = fs.readFileSync(path.join(dir, 'Cargo.lock'), 'utf8');
  assert.match(toml, /\[package\]\nname = "wayfinder"\nversion = "1\.2\.3-beta\.4"/);
  assert.match(toml, /serde = \{ version = "1\.0\.229"/);
  assert.match(lock, /name = "wayfinder"\nversion = "1\.2\.3-beta\.4"/);
  assert.match(lock, /name = "serde"\nversion = "1\.0\.229"/);
});

test('fails when the lock file has no wayfinder entry', () => {
  const dir = fixture('version = 4\n\n[[package]]\nname = "serde"\nversion = "1.0.229"\n');
  const r = run(dir, '1.2.3');
  assert.notStrictEqual(r.status, 0);
  assert.match(r.stderr, /Cargo\.lock/);
});

test('fails with no version argument', () => {
  const dir = fixture(cargoLock);
  const r = spawnSync(process.execPath, [script], { cwd: dir, encoding: 'utf8' });
  assert.notStrictEqual(r.status, 0);
});
