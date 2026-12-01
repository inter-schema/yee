import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const rawArgs = process.argv.slice(2);

if (process.platform === 'win32') {
  const psScript = path.join(root, 'scripts', 'check-local.ps1');
  const psArgs = ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', psScript];
  for (const arg of rawArgs) {
    if (arg === '--release') psArgs.push('-Release');
    else if (arg === '--skip-install') psArgs.push('-SkipInstall');
  }
  const result = spawnSync('powershell.exe', psArgs, {
    cwd: root,
    stdio: 'inherit',
  });
  process.exit(result.status ?? 1);
}

const shScript = path.join(root, 'scripts', 'check-local.sh');
const result = spawnSync('bash', [shScript, ...rawArgs], {
  cwd: root,
  stdio: 'inherit',
});
process.exit(result.status ?? 1);
