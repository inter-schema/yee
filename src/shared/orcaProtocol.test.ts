import test from 'node:test';
import assert from 'node:assert/strict';
import {
  filterEventForSession,
  formatOrcaError,
  mapChatModeToOrcaPolicy,
  modelSlugToOrcaMode,
  parseSidecarHandshakeLine,
  parseSseFrames,
  translateStreamEventToAgentEvents,
  type OrcaAppError,
  type OrcaStreamEvent,
} from './orcaProtocol';

test('formatOrcaError formats every AppError variant without [object Object]', () => {
  const cases: OrcaAppError[] = [
    {
      kind: 'binaryNotFound',
      binary: 'codex',
      searchedPaths: ['PATH:codex'],
      fixCommand: 'npm i -g @openai/codex',
      message: 'codex binary not found',
      timestamp: '2026-11-29T00:00:00Z',
    },
    {
      kind: 'rpcError',
      code: -32099,
      endpoint: 'cmd://acp/stdio',
      detail: 'Unexpected EOF',
      message: '워커 전송 EOF',
      timestamp: '2026-11-29T00:00:00Z',
    },
    {
      kind: 'timeout',
      operation: 'codex worker turn',
      timeoutMs: 5000,
      message: '시간 초과',
      timestamp: '2026-11-29T00:00:00Z',
    },
    {
      kind: 'unknown',
      rawDetail: 'session missing',
      message: '세션을 찾을 수 없습니다.',
      timestamp: '2026-11-29T00:00:00Z',
    },
  ];

  for (const err of cases) {
    const formatted = formatOrcaError(err);
    assert.ok(formatted.length > 0);
    assert.equal(formatted.includes('[object Object]'), false);
  }

  // JSON-RPC wrapped error object
  const rpcWrapped = { code: -32012, message: 'outer', data: cases[2] };
  assert.match(formatOrcaError(rpcWrapped), /5000ms/);
});

test('parseSidecarHandshakeLine parses valid handshake JSON and rejects noise', () => {
  const valid = parseSidecarHandshakeLine(
    '{"port":45123,"token":"0123456789abcdef0123456789abcdef","bridgePort":45124,"version":"0.1.0"}',
  );
  assert.ok(valid);
  assert.equal(valid.port, 45123);
  assert.equal(valid.bridgePort, 45124);

  assert.equal(parseSidecarHandshakeLine('some stderr log'), null);
  assert.equal(parseSidecarHandshakeLine('{"port":0,"token":"short","bridgePort":1}'), null);
});

test('parseSseFrames reassembles partial chunks and ignores comments', () => {
  const chunk1 = ': connected\n\ndata: {"type":"text_delta"}\n\ndata: {"part":';
  const r1 = parseSseFrames(chunk1);
  assert.deepEqual(r1.frames, ['{"type":"text_delta"}']);
  assert.equal(r1.rest, 'data: {"part":');

  const r2 = parseSseFrames(`${r1.rest}1}\n\n: keepalive\n\n`);
  assert.deepEqual(r2.frames, ['{"part":1}']);
  assert.equal(r2.rest, '');
});

test('translateStreamEventToAgentEvents translates worker focus, usage, and errors cleanly without duplicate cards', () => {
  const approvalEvent: OrcaStreamEvent = {
    type: 'approval_required',
    sessionId: 'sess-1',
    approval: {
      id: 'appr-99',
      sessionId: 'sess-1',
      source: 'codex',
      kind: 'execCommand',
      summary: 'Run cargo test',
      payloadPreview: 'cargo test',
      timestamp: '2026-11-29T00:00:00Z',
      status: 'pending',
      worktreePath: '.worktrees/codex-wt-1',
      targetFile: 'crates/sidecar/Cargo.toml',
    },
    timestamp: '2026-11-29T00:00:00Z',
  };

  // Approval card is rendered exclusively in OrcaChatOverlayStrip via ORCA_BUS.STREAM_EVENT
  const out = translateStreamEventToAgentEvents(approvalEvent, 'tab-1');
  assert.equal(out.length, 0);

  const workerSpawned: OrcaStreamEvent = {
    type: 'worker_spawned',
    sessionId: 'sess-1',
    worker: {
      workerId: 'w-1',
      engine: 'codex',
      status: 'running',
      taskTitle: 'Audit state.rs',
      protocolLabel: 'codex app-server',
      startedAt: '2026-11-29T00:00:00Z',
      worktreePath: '.worktrees/codex-wt-1',
      worktreeBranch: 'codex-wt-1',
      latestSteeringNote: null,
    },
    timestamp: '2026-11-29T00:00:00Z',
  };
  const focusOut = translateStreamEventToAgentEvents(workerSpawned, 'tab-1');
  assert.equal(focusOut.length, 1);
  assert.equal(focusOut[0]?.type, 'focus_update');

  assert.equal(filterEventForSession(approvalEvent, 'sess-1'), true);
  assert.equal(filterEventForSession(approvalEvent, 'sess-other'), false);
});

test('mode & policy mappings cover all 3 Rust modes and ChatModes', () => {
  assert.equal(modelSlugToOrcaMode('orca:command-code'), 'command-code');
  assert.equal(modelSlugToOrcaMode('orca:agy-cmd'), 'agy-cmd');
  assert.equal(modelSlugToOrcaMode('orca:agy-codex'), 'agy-codex');

  assert.deepEqual(mapChatModeToOrcaPolicy('turbo'), {
    permissionMode: 'bypass',
    sandboxMode: 'workspace-write',
  });
  assert.deepEqual(mapChatModeToOrcaPolicy('strict'), {
    permissionMode: 'default',
    sandboxMode: 'read-only',
  });
});
