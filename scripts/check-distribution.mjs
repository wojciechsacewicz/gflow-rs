import { execFileSync } from 'node:child_process'
import { lstatSync, readFileSync, readlinkSync } from 'node:fs'

const files = process.argv.slice(2)
if (!files.length) {
  files.push(...execFileSync('git', ['ls-files', '-z'], { encoding: 'utf8' }).split('\0').filter(Boolean))
}

const patterns = [
  /\/(?:home|Users|root)\/[^/\s]+\/|[A-Za-z]:\\Users\\[^\\\s]+\\/i,
  /BEGIN (?:RSA |OPENSSH |EC |ENCRYPTED )?PRIVATE KEY/,
  /github_pat_[\w]{30,}|gh[pousr]_[\w]{30,}|(?:AKIA|ASIA)[A-Z0-9]{16}/,
  /AIza[\w-]{35}|ya29\.[\w.-]{15,}|GOCSPX-[\w-]{15,}|[?&]X-Goog-Signature=[a-f0-9]{20,}/i,
]
const roots = [process.cwd(), process.env.HOME, process.env.CARGO_HOME]
  .filter(root => root && root !== '/')
  .map(root => root + '/')

for (const path of files) {
  const raw = lstatSync(path).isSymbolicLink() ? Buffer.from(readlinkSync(path)) : readFileSync(path)
  const data = raw.toString('latin1') + '\n' + raw.toString('utf16le') + '\n' + raw.subarray(1).toString('utf16le')
  if (patterns.some(pattern => pattern.test(data)) || roots.some(root => data.includes(root) || data.includes(root.replaceAll('\\', '/')) || data.includes(root.replaceAll('/', '\\')))) {
    console.error(`Check for private paths or credentials in ${path}`)
    process.exitCode = 1
  }
}
