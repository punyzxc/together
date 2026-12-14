// Fails when tracked text files contain absolute user-profile paths (C:\Users\<name>, /home/<name>/, /Users/<name>/).
// The repository is public: such paths leak local account names. Use %USERPROFILE%, ~ or <repo> instead.
import { execFileSync } from 'node:child_process';

const windowsProfile = String.raw`[A-Za-z]:[\\/]Users[\\/][^\\/%<\s"'*]+`;
// Unix home paths only at a token start, so URLs such as https://example.com/home/... do not match.
const unixHome = String.raw`(^|[[:space:]"'(=])(/home/[a-z_][a-z0-9_-]*/|/Users/[A-Za-z][^/[:space:]]*/)`;
const pattern = `${windowsProfile}|${unixHome}`;

let out = '';
try {
  out = execFileSync('git', ['grep', '-I', '-n', '-E', pattern, '--', '.', ':!.github/scripts/privacy-check.mjs'], { encoding: 'utf8' });
} catch (e) {
  if (e.status === 1) {
    console.log('privacy: no absolute user paths in tracked files');
    process.exit(0);
  }
  throw e;
}
console.error('privacy: absolute user paths found (replace them with %USERPROFILE%, ~ or <repo>):');
// Print file and line number only: the matched text itself may be the private part.
console.error(out.split('\n').filter(Boolean).map((l) => l.split(':').slice(0, 2).join(':')).join('\n'));
process.exit(1);
