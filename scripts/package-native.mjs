import { execFileSync } from 'node:child_process'
import { mkdirSync, readFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { join, resolve } from 'node:path'

const run = (cmd, args) => execFileSync(cmd, args, { encoding: 'utf8' }).trim()
if (run('git', ['status', '--porcelain'])) throw new Error('Use a clean checkout')
const platform = { linux: 'linux', darwin: 'macos', win32: 'windows' }[process.platform]
const arch = { arm64: 'arm64', x64: 'amd64' }[process.arch]
if (!platform || !arch) throw new Error('Unsupported release target')
const win = platform === 'windows'
const exe = win ? 'gflow-rs.exe' : 'gflow-rs'
const build = 'target/package-build'
const binary = build + '/release/' + exe
const roots = [homedir(), process.env.CARGO_HOME || join(homedir(), '.cargo'), process.cwd()]
process.env.CARGO_ENCODED_RUSTFLAGS = [
  ...roots.map((root, index) => '--remap-path-prefix=' + root + '=/build/' + index),
  '-Cstrip=symbols',
].join('\x1f')
run(process.execPath, ['scripts/check-distribution.mjs'])
execFileSync('cargo', ['build', '--locked', '--release', '--bin', 'gflow-rs', '--target-dir', build], { stdio: 'inherit' })
run(process.execPath, ['scripts/check-distribution.mjs', binary])
const { version } = JSON.parse(run(resolve(binary), ['--version']))
const out = 'target/packages/' + version
mkdirSync(out, { recursive: true })
const archive = out + '/gflow-rs-' + version + '-' + platform + '-' + arch + (win ? '.zip' : '.tar.gz')
run('git', ['archive', '--add-file=' + binary, '-o', archive, 'HEAD', 'README.md', 'CHANGELOG.md', 'docs', 'LICENSE', 'examples', '.agents/skills/gflow-rs'])
const extracted = execFileSync('tar', ['-xOf', archive, exe], { maxBuffer: 64 << 20 })
if (!readFileSync(binary).equals(extracted)) throw new Error('Packaged binary mismatch')
console.log(archive)
