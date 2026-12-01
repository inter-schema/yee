import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { formatOrcaError, type OrcaStreamEvent } from '../../src/shared/orcaProtocol';
import { resolveSidecarBinaryPath, SidecarSupervisor } from './supervisor';

test('SidecarSupervisor end-to-end handshake, preflight, session, fault SSE, and clean shutdown', async (t) => {
  const binPath = resolveSidecarBinaryPath(undefined, process.cwd());
  if (!binPath) {
    t.skip('agy-orchestrator-sidecar binary not yet built (run cargo build --manifest-path crates/sidecar/Cargo.toml)');
    return;
  }

  const received: OrcaStreamEvent[] = [];
  const supervisor = new SidecarSupervisor({
    binaryPath: binPath,
    onEvent: (ev) => {
      received.push(ev);
    },
  });

  const tmpWorkspace = fs.mkdtempSync(path.join(os.tmpdir(), 'orca-supervisor-test-'));

  try {
    const handshake = await supervisor.ensureStarted();
    assert.ok(handshake.port > 0, 'loopback RPC port must be positive');
    assert.ok(handshake.bridgePort > 0, 'MCP bridge port must be positive');
    assert.ok(handshake.token.length >= 16, 'Bearer token must be non-empty');

    const health = await supervisor.getHealth();
    assert.equal(health.ok, true);
    assert.equal(health.port, handshake.port);

    const statuses = await supervisor.runPreflight();
    assert.equal(statuses.length, 4, 'preflight must report agy, cmdc, codex, git');
    assert.ok(statuses.some((s) => s.id === 'git'));

    const session = await supervisor.createSession({
      mode: 'agy-codex',
      workspacePath: tmpWorkspace,
      permissionMode: 'default',
      sandboxMode: 'workspace-write',
    });
    assert.ok(session.sessionId.length > 0);
    assert.equal(session.mode, 'agy-codex');

    // Inject structured fault and ensure zero `[object Object]` leakage
    let rejectedErr: unknown = null;
    try {
      await supervisor.sendPrompt(session.sessionId, 'fault injection test', {
        permissionMode: 'default',
        sandboxMode: 'workspace-write',
        simulateErrorKind: 'timeout',
      });
    } catch (err) {
      rejectedErr = err;
    }

    // Give SSE stream a brief window to flush
    await new Promise((r) => setTimeout(r, 150));

    if (rejectedErr) {
      const formatted = formatOrcaError(rejectedErr);
      assert.ok(!formatted.includes('[object Object]'), `unexpected [object Object]: ${formatted}`);
    }

    const hasErrorEvent = received.some((ev) => ev.type === 'error' && ev.sessionId === session.sessionId);
    assert.ok(hasErrorEvent || rejectedErr !== null, 'fault injection must emit an error event or reject cleanly');

    await supervisor.closeSession(session.sessionId);
  } finally {
    await supervisor.dispose();
    fs.rmSync(tmpWorkspace, { recursive: true, force: true });
  }
});
