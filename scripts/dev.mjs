import fs from 'node:fs';
import { spawn } from 'node:child_process';
import { createServer } from 'vite';

const electronBin = process.platform === 'win32'
  ? 'node_modules/.bin/electron.cmd'
  : 'node_modules/.bin/electron';

if (!fs.existsSync(electronBin)) {
  console.error('[dev:electron] Electron 데스크톱 바이너리가 node_modules에 없습니다.');
  console.error('  로컬 PC에서 데스크톱 창을 실행하려면 1회 설치 후 다시 실행하세요:');
  console.error('    npm install --no-save electron');
  console.error('  또는 웹 프리뷰만 확인하려면 `npm run dev` 를 실행하세요.');
  process.exit(1);
}

const server = await createServer();
await server.listen();
const addr = server.resolvedUrls?.local?.[0] || 'http://localhost:3000';
console.log('[dev] Vite ready at', addr);

// Build electron bundles
await new Promise((resolve, reject) => {
  const b = spawn(process.execPath, ['scripts/build-electron.mjs'], { stdio: 'inherit' });
  b.on('exit', (code) => (code === 0 ? resolve() : reject(new Error(`build exited ${code}`))));
});

const child = spawn(electronBin, ['.'], {
  stdio: 'inherit',
  env: { ...process.env, VITE_DEV_SERVER_URL: addr },
});

child.on('exit', async (code) => {
  await server.close();
  process.exit(code ?? 0);
});
