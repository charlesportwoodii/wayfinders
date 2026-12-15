// Sets the release version in Cargo.toml ([package]) and in Cargo.lock (the wayfinder entry).
// Usage: node .github/scripts/set-version.js <version>
// Exits non-zero when either file has no place to set it.
const fs = require('node:fs');

const version = process.argv[2];
if (!version || !/^\d+\.\d+\.\d+([-+][0-9A-Za-z.-]+)?$/.test(version)) {
  console.error(`usage: set-version.js <semver>, got ${JSON.stringify(version)}`);
  process.exit(1);
}

function replaceOnce(file, pattern, replacement) {
  const text = fs.readFileSync(file, 'utf8');
  if (!pattern.test(text)) {
    console.error(`${file}: no wayfinder package version found`);
    process.exit(1);
  }
  fs.writeFileSync(file, text.replace(pattern, replacement));
}

// The first version line after [package] in Cargo.toml
replaceOnce(
  'Cargo.toml',
  /(\[package\][^[]*?\nversion = ")[^"]*(")/,
  `$1${version}$2`,
);

// The version line right after name = "wayfinder" in Cargo.lock
replaceOnce(
  'Cargo.lock',
  /(\nname = "wayfinder"\nversion = ")[^"]*(")/,
  `$1${version}$2`,
);

console.log(`version set to ${version}`);
