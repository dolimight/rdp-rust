import { createHash } from 'node:crypto'
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'

const PACKAGE_ID = 'dolimight.RDPRust'
const MANIFEST_VERSION = '1.6.0'
const REPO_URL = 'https://github.com/dolimight/rdp-rust'

export function renderWingetManifests({ version, sha256 }) {
  if (!/^\d+\.\d+\.\d+$/.test(version)) {
    throw new Error(`Expected stable semver X.Y.Z, got "${version}"`)
  }
  if (!/^[0-9a-fA-F]{64}$/.test(sha256)) {
    throw new Error('Expected a 64-character SHA-256 hex digest')
  }
  const upperHash = sha256.toUpperCase()
  const installerUrl = `${REPO_URL}/releases/download/v${version}/rdp-rust-${version}-setup.exe`

  const versionYaml = [
    `# yaml-language-server: $schema=https://aka.ms/winget-manifest.version.${MANIFEST_VERSION}.schema.json`,
    `PackageIdentifier: ${PACKAGE_ID}`,
    `PackageVersion: ${version}`,
    'DefaultLocale: en-US',
    'ManifestType: version',
    `ManifestVersion: ${MANIFEST_VERSION}`,
    '',
  ].join('\n')

  const installerYaml = [
    `# yaml-language-server: $schema=https://aka.ms/winget-manifest.installer.${MANIFEST_VERSION}.schema.json`,
    `PackageIdentifier: ${PACKAGE_ID}`,
    `PackageVersion: ${version}`,
    'InstallerLocale: en-US',
    'Platform:',
    '  - Windows.Desktop',
    'MinimumOSVersion: 10.0.17763.0',
    'InstallerType: inno',
    'Scope: user',
    'InstallModes:',
    '  - interactive',
    '  - silent',
    '  - silentWithProgress',
    'UpgradeBehavior: install',
    'FileExtensions:',
    '  - rdp',
    'Installers:',
    '  - Architecture: x64',
    `    InstallerUrl: ${installerUrl}`,
    `    InstallerSha256: ${upperHash}`,
    'ManifestType: installer',
    `ManifestVersion: ${MANIFEST_VERSION}`,
    '',
  ].join('\n')

  const localeYaml = [
    `# yaml-language-server: $schema=https://aka.ms/winget-manifest.defaultLocale.${MANIFEST_VERSION}.schema.json`,
    `PackageIdentifier: ${PACKAGE_ID}`,
    `PackageVersion: ${version}`,
    'PackageLocale: en-US',
    'Publisher: dolimight',
    `PublisherUrl: ${REPO_URL}`,
    `PublisherSupportUrl: ${REPO_URL}/issues`,
    'PackageName: RDP Rust',
    `PackageUrl: https://rdp-rust.wjochman.dev`,
    'License: Apache-2.0',
    `LicenseUrl: ${REPO_URL}/blob/main/LICENSE`,
    'ShortDescription: A native Remote Desktop client for Windows built with Rust, Direct3D 11, GPUI, and IronRDP',
    'Tags:',
    '  - rdp',
    '  - remote-desktop',
    '  - mstsc',
    '  - rust',
    '  - ironrdp',
    `ReleaseNotesUrl: ${REPO_URL}/releases/tag/v${version}`,
    'ManifestType: defaultLocale',
    `ManifestVersion: ${MANIFEST_VERSION}`,
    '',
  ].join('\n')

  return {
    [`${PACKAGE_ID}.yaml`]: versionYaml,
    [`${PACKAGE_ID}.installer.yaml`]: installerYaml,
    [`${PACKAGE_ID}.locale.en-US.yaml`]: localeYaml,
  }
}

function main() {
  const [version, installerPath, outDir] = process.argv.slice(2)
  if (!version || !installerPath) {
    throw new Error('Usage: node scripts/winget.mjs <X.Y.Z> <installer.exe> [output-dir]')
  }
  const sha256 = createHash('sha256').update(readFileSync(installerPath)).digest('hex')
  const manifests = renderWingetManifests({ version, sha256 })
  const dir = outDir || join('target', 'winget', version)
  mkdirSync(dir, { recursive: true })
  for (const [name, content] of Object.entries(manifests)) {
    writeFileSync(join(dir, name), content, 'utf8')
  }
  console.log(`Wrote WinGet manifests to ${dir}`)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main()
}
