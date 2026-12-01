import type { AgentEvent, ChatMode, SessionMetrics } from './types';

// ============================================================================
// Rust Sidecar Protocol Contract (1:1 mirror of crates/sidecar/src/protocol.rs & error.rs)
// Strict TypeScript discriminated unions — zero `[object Object]` error leakage.
// ============================================================================

export type OrcaAgentMode = 'command-code' | 'agy-cmd' | 'agy-codex';
export type OrcaEngineSource = 'agy' | 'cmd' | 'codex';
export type OrcaPermissionMode = 'default' | 'auto-accept' | 'plan' | 'dont-ask' | 'bypass';
export type OrcaSandboxMode = 'read-only' | 'workspace-write';
export type OrcaCliBinaryId = 'agy' | 'cmdc' | 'codex' | 'git';
export type OrcaCliHealthState = 'healthy' | 'missing' | 'unhealthy' | 'unknown';
export type OrcaApprovalDecision = 'allow' | 'deny';
export type OrcaApprovalKind = 'execCommand' | 'applyPatch' | 'unknown';
export type OrcaApprovalStatus = 'pending' | 'allowed' | 'denied';
export type OrcaDiffStatus = 'prepared' | 'applied' | 'rejected';
export type OrcaToolCallStatus = 'running' | 'completed' | 'cancelled' | 'failed';
export type OrcaWorkerStatus =
  | 'idle'
  | 'starting'
  | 'running'
  | 'steered'
  | 'cancelled'
  | 'completed'
  | 'failed';
export type OrcaSimulateErrorKind = 'eofRpc' | 'rpcBusy' | 'crash' | 'timeout' | 'permissionDenied';

export interface OrcaCliStatus {
  readonly id: OrcaCliBinaryId;
  readonly displayName: string;
  readonly command: string;
  readonly binaryPath: string | null;
  readonly version: string | null;
  readonly health: OrcaCliHealthState;
  readonly latencyMs: number | null;
  readonly protocol: string;
  readonly fixInstruction: string | null;
}

export interface OrcaCreateSessionInput {
  readonly mode: OrcaAgentMode;
  readonly workspacePath: string;
  readonly permissionMode: OrcaPermissionMode;
  readonly sandboxMode: OrcaSandboxMode;
}

export interface OrcaSessionInfo {
  readonly sessionId: string;
  readonly mode: OrcaAgentMode;
  readonly workspacePath: string;
  readonly gitBranch: string;
  readonly worktreePath: string | null;
  readonly permissionMode: OrcaPermissionMode;
  readonly sandboxMode: OrcaSandboxMode;
  readonly createdAt: string;
}

export interface OrcaSendPromptOptions {
  readonly permissionMode: OrcaPermissionMode;
  readonly sandboxMode: OrcaSandboxMode;
  readonly simulateErrorKind: OrcaSimulateErrorKind | null;
}

export interface OrcaToolCallRecord {
  readonly id: string;
  readonly source: OrcaEngineSource;
  readonly toolName: string;
  readonly argsPreview: string;
  readonly status: OrcaToolCallStatus;
  readonly startedAt: string;
  readonly durationMs: number | null;
  readonly outputPreview: string | null;
}

export interface OrcaDiffArtifact {
  readonly id: string;
  readonly sessionId: string;
  readonly source: OrcaEngineSource;
  readonly filePath: string;
  readonly unifiedDiff: string;
  readonly additions: number;
  readonly deletions: number;
  readonly timestamp: string;
  readonly status: OrcaDiffStatus;
  readonly worktreeBranch: string | null;
}

export interface OrcaApprovalRequest {
  readonly id: string;
  readonly sessionId: string;
  readonly source: OrcaEngineSource;
  readonly kind: OrcaApprovalKind;
  readonly summary: string;
  readonly payloadPreview: string;
  readonly timestamp: string;
  readonly status: OrcaApprovalStatus;
  readonly worktreePath: string | null;
  readonly targetFile: string | null;
}

export interface OrcaWorkerSessionState {
  readonly workerId: string;
  readonly engine: OrcaEngineSource;
  readonly status: OrcaWorkerStatus;
  readonly taskTitle: string;
  readonly protocolLabel: string;
  readonly startedAt: string;
  readonly worktreePath: string | null;
  readonly worktreeBranch: string | null;
  readonly latestSteeringNote: string | null;
}

export interface OrcaEngineTokenMetrics {
  readonly engine: OrcaEngineSource;
  readonly modelName: string;
  readonly inputTokens: number;
  readonly outputTokens: number;
  readonly cachedTokens: number;
  readonly tokensPerSec: number;
  readonly estimatedCostUsd: number;
  readonly quotaUsedPercent: number;
}

export interface OrcaTokenUsageSnapshot {
  readonly sessionId: string;
  readonly mode: OrcaAgentMode;
  readonly orchestrator: OrcaEngineTokenMetrics;
  readonly worker: OrcaEngineTokenMetrics | null;
  readonly totalSessionCostUsd: number;
  readonly totalQuotaLimitUsd: number;
  readonly updatedAt: string;
}

export type OrcaAppError =
  | {
      readonly kind: 'binaryNotFound';
      readonly binary: OrcaCliBinaryId;
      readonly searchedPaths: readonly string[];
      readonly fixCommand: string;
      readonly message: string;
      readonly timestamp: string;
    }
  | {
      readonly kind: 'processCrashed';
      readonly processName: string;
      readonly exitCode: number;
      readonly stderrTail: string;
      readonly message: string;
      readonly timestamp: string;
    }
  | {
      readonly kind: 'rpcError';
      readonly code: number;
      readonly endpoint: string;
      readonly detail: string;
      readonly message: string;
      readonly timestamp: string;
    }
  | {
      readonly kind: 'timeout';
      readonly operation: string;
      readonly timeoutMs: number;
      readonly message: string;
      readonly timestamp: string;
    }
  | {
      readonly kind: 'cancelled';
      readonly targetId: string;
      readonly reason: string;
      readonly message: string;
      readonly timestamp: string;
    }
  | {
      readonly kind: 'permissionDenied';
      readonly action: string;
      readonly policyMode: OrcaPermissionMode;
      readonly message: string;
      readonly timestamp: string;
    }
  | {
      readonly kind: 'unknown';
      readonly rawDetail: string;
      readonly message: string;
      readonly timestamp: string;
    };

export type OrcaStreamEvent =
  | {
      readonly type: 'text_delta';
      readonly sessionId: string;
      readonly source: OrcaEngineSource;
      readonly turnId: string;
      readonly delta: string;
      readonly timestamp: string;
    }
  | {
      readonly type: 'reasoning_delta';
      readonly sessionId: string;
      readonly source: OrcaEngineSource;
      readonly turnId: string;
      readonly delta: string;
      readonly timestamp: string;
    }
  | {
      readonly type: 'tool_started';
      readonly sessionId: string;
      readonly source: OrcaEngineSource;
      readonly tool: OrcaToolCallRecord;
      readonly timestamp: string;
    }
  | {
      readonly type: 'tool_completed';
      readonly sessionId: string;
      readonly source: OrcaEngineSource;
      readonly toolId: string;
      readonly durationMs: number;
      readonly outputPreview: string;
      readonly timestamp: string;
    }
  | {
      readonly type: 'diff_ready';
      readonly sessionId: string;
      readonly source: OrcaEngineSource;
      readonly artifact: OrcaDiffArtifact;
      readonly timestamp: string;
    }
  | {
      readonly type: 'approval_required';
      readonly sessionId: string;
      readonly approval: OrcaApprovalRequest;
      readonly timestamp: string;
    }
  | {
      readonly type: 'worker_spawned';
      readonly sessionId: string;
      readonly worker: OrcaWorkerSessionState;
      readonly timestamp: string;
    }
  | {
      readonly type: 'worker_event';
      readonly sessionId: string;
      readonly workerId: string;
      readonly source: OrcaEngineSource;
      readonly stage: string;
      readonly detail: string;
      readonly status: OrcaWorkerStatus;
      readonly timestamp: string;
    }
  | {
      readonly type: 'worker_completed';
      readonly sessionId: string;
      readonly workerId: string;
      readonly source: OrcaEngineSource;
      readonly summary: string;
      readonly durationMs: number;
      readonly timestamp: string;
    }
  | {
      readonly type: 'turn_completed';
      readonly sessionId: string;
      readonly turnId: string;
      readonly source: OrcaEngineSource;
      readonly durationMs: number;
      readonly timestamp: string;
    }
  | {
      readonly type: 'usage_updated';
      readonly sessionId: string;
      readonly usage: OrcaTokenUsageSnapshot;
      readonly timestamp: string;
    }
  | {
      readonly type: 'error';
      readonly sessionId: string;
      readonly error: OrcaAppError;
      readonly timestamp: string;
    };

export interface SidecarHandshake {
  readonly port: number;
  readonly token: string;
  readonly bridgePort: number;
  readonly version: string;
}

export interface JsonRpcErrorObject {
  readonly code: number;
  readonly message: string;
  readonly data?: OrcaAppError | unknown;
}

export interface JsonRpcResponse<T = unknown> {
  readonly jsonrpc: '2.0';
  readonly id: string | number | null;
  readonly result?: T;
  readonly error?: JsonRpcErrorObject;
}

export interface OrcaSidecarHealth {
  readonly ok: boolean;
  readonly mode: 'sidecar' | 'preview';
  readonly port: number | null;
  readonly bridgePort: number | null;
  readonly version: string;
  readonly activeSessions: number;
  readonly error?: string;
}

// ============================================================================
// Pure Protocol Helpers (Unit-tested via node:test)
// ============================================================================

export function isOrcaAppError(value: unknown): value is OrcaAppError {
  if (!value || typeof value !== 'object') return false;
  const rec = value as Record<string, unknown>;
  return typeof rec.kind === 'string' && typeof rec.message === 'string';
}

/**
 * Guarantees human-readable error strings and prevents `[object Object]` toasts
 * across JSON-RPC responses, Rust AppError objects, and JS Error instances.
 */
export function formatOrcaError(err: unknown): string {
  if (typeof err === 'string') {
    return err.trim() || '알 수 없는 오류가 발생했습니다.';
  }
  if (err instanceof Error) {
    return err.message || err.name;
  }
  if (isOrcaAppError(err)) {
    switch (err.kind) {
      case 'binaryNotFound':
        return `${err.message} (${err.binary}) — 해결: ${err.fixCommand}`;
      case 'processCrashed':
        return `${err.message} (${err.processName}, exit ${err.exitCode})`;
      case 'rpcError':
        return `${err.message} [RPC ${err.code} @ ${err.endpoint}]`;
      case 'timeout':
        return `${err.message} (${err.operation}, ${err.timeoutMs}ms)`;
      case 'cancelled':
        return `${err.message} (${err.reason})`;
      case 'permissionDenied':
        return `${err.message} (${err.action} / ${err.policyMode})`;
      case 'unknown':
        return err.message || err.rawDetail || '알 수 없는 사이드카 오류입니다.';
    }
  }
  if (err && typeof err === 'object') {
    const rec = err as Record<string, unknown>;
    if (isOrcaAppError(rec.data)) {
      return formatOrcaError(rec.data);
    }
    if (typeof rec.message === 'string' && rec.message.trim()) {
      return rec.message.trim();
    }
    if (typeof rec.error === 'string' && rec.error.trim()) {
      return rec.error.trim();
    }
    if (rec.error && typeof rec.error === 'object') {
      return formatOrcaError(rec.error);
    }
    try {
      return JSON.stringify(err);
    } catch {
      return '오류 객체를 직렬화할 수 없습니다.';
    }
  }
  return '알 수 없는 오류가 발생했습니다.';
}

/** Parses stdout line 1 from `agy-orchestrator-sidecar --port 0`. */
export function parseSidecarHandshakeLine(line: string): SidecarHandshake | null {
  const trimmed = line.trim();
  if (!trimmed.startsWith('{')) return null;
  try {
    const parsed = JSON.parse(trimmed) as Record<string, unknown>;
    if (
      typeof parsed.port === 'number' &&
      parsed.port > 0 &&
      typeof parsed.token === 'string' &&
      parsed.token.length >= 16 &&
      typeof parsed.bridgePort === 'number'
    ) {
      return {
        port: parsed.port,
        token: parsed.token,
        bridgePort: parsed.bridgePort,
        version: typeof parsed.version === 'string' ? parsed.version : '0.1.0',
      };
    }
    return null;
  } catch {
    return null;
  }
}

/** Incrementally splits an SSE byte/text stream into `data:` payload strings. */
export function parseSseFrames(buffer: string): { frames: string[]; rest: string } {
  const normalized = buffer.replace(/\r\n/g, '\n');
  const parts = normalized.split('\n\n');
  const rest = parts.pop() ?? '';
  const frames: string[] = [];

  for (const block of parts) {
    const dataLines: string[] = [];
    for (const line of block.split('\n')) {
      if (line.startsWith('data:')) {
        dataLines.push(line.slice(5).trimStart());
      }
    }
    if (dataLines.length > 0) {
      frames.push(dataLines.join('\n'));
    }
  }
  return { frames, rest };
}

/** Maps a g-agy-ya ChatMode to Rust sidecar PermissionMode + SandboxMode. */
export function mapChatModeToOrcaPolicy(mode: ChatMode): {
  permissionMode: OrcaPermissionMode;
  sandboxMode: OrcaSandboxMode;
} {
  switch (mode) {
    case 'turbo':
      return { permissionMode: 'bypass', sandboxMode: 'workspace-write' };
    case 'auto':
      return { permissionMode: 'auto-accept', sandboxMode: 'workspace-write' };
    case 'accept-edits':
      return { permissionMode: 'default', sandboxMode: 'workspace-write' };
    case 'plan':
      return { permissionMode: 'plan', sandboxMode: 'read-only' };
    case 'strict':
      return { permissionMode: 'default', sandboxMode: 'read-only' };
  }
}

/** Resolves a model slug (e.g. `orca:agy-codex`) to one of the 3 Rust modes. */
export function modelSlugToOrcaMode(modelSlug: string): OrcaAgentMode {
  if (modelSlug === 'orca:command-code' || modelSlug === 'command-code') return 'command-code';
  if (modelSlug === 'orca:agy-cmd' || modelSlug === 'agy-cmd') return 'agy-cmd';
  return 'agy-codex';
}

export function orcaModeToModelSlug(mode: OrcaAgentMode): string {
  return `orca:${mode}`;
}

export function filterEventForSession(
  event: OrcaStreamEvent,
  activeSessionId: string | null,
): boolean {
  if (!activeSessionId) return false;
  return event.sessionId === activeSessionId;
}

/** Translates a Rust sidecar StreamEvent into g-agy-ya native AgentEvent(s). */
export function translateStreamEventToAgentEvents(
  event: OrcaStreamEvent,
  tabSessionId: string,
  adapterId = 'agent-orca-rs',
): AgentEvent[] {
  switch (event.type) {
    case 'text_delta': {
      const prefix = event.source === 'codex' ? '' : '';
      return [
        {
          type: 'text_delta',
          adapterId,
          tabSessionId,
          delta: `${prefix}${event.delta}`,
        },
      ];
    }
    case 'reasoning_delta':
      return [
        {
          type: 'thinking_delta',
          adapterId,
          tabSessionId,
          delta: event.delta,
        },
      ];
    case 'tool_started':
      return [
        {
          type: 'tool_use',
          adapterId,
          tabSessionId,
          tool: {
            id: event.tool.id,
            name: event.tool.toolName,
            title: `${event.source.toUpperCase()} · ${event.tool.toolName}`,
            kind: event.source,
            argsSummary: event.tool.argsPreview,
            status: 'running',
            startedAt: Date.parse(event.tool.startedAt) || Date.now(),
          },
        },
      ];
    case 'tool_completed':
      return [
        {
          type: 'tool_result',
          adapterId,
          tabSessionId,
          toolId: event.toolId,
          output: event.outputPreview,
          isError: false,
        },
      ];
    case 'approval_required':
    case 'worker_event':
    case 'worker_completed':
    case 'diff_ready':
      // Rendered directly in OrcaChatOverlayStrip & OrcaControlPaneView via ORCA_BUS.STREAM_EVENT
      return [];
    case 'worker_spawned':
      return [
        {
          type: 'focus_update',
          adapterId,
          tabSessionId,
          focus: `워커 실행 중: ${event.worker.taskTitle}${
            event.worker.worktreeBranch ? ` (${event.worker.worktreeBranch})` : ''
          }`,
        },
      ];
    case 'usage_updated': {
      const orch = event.usage.orchestrator;
      const worker = event.usage.worker;
      const totalInput = orch.inputTokens + (worker?.inputTokens ?? 0);
      const totalOutput = orch.outputTokens + (worker?.outputTokens ?? 0);
      const totalCached = orch.cachedTokens + (worker?.cachedTokens ?? 0);
      const contextWindow = 200_000;
      const usedPct = Math.min(100, Math.round((totalInput / contextWindow) * 1000) / 10);
      const cacheHitPct = totalInput > 0 ? Math.round((totalCached / totalInput) * 1000) / 10 : 0;
      const metrics: SessionMetrics = {
        conversationId: event.sessionId,
        model: orch.modelName,
        invocations: 1,
        currentContext: totalInput,
        contextWindow,
        usedPct,
        lastCacheRead: totalCached,
        lastInputTokens: totalInput,
        lastCacheHitPct: cacheHitPct,
        lastCallAt: Date.parse(event.usage.updatedAt) || Date.now(),
        lastTurnTokens: totalInput + totalOutput,
        lastTurnCalls: worker ? 2 : 1,
        lastTurnOutput: totalOutput,
        tokPerSec: worker?.tokensPerSec || orch.tokensPerSec || null,
        sessionCumulative: totalInput + totalOutput,
        overallCacheHitPct: cacheHitPct,
        toolDeltas: [],
        recentTurns: [],
        quotaBuckets: [
          {
            id: `orca-${event.usage.mode}`,
            group: event.usage.mode === 'agy-codex' ? 'codex' : 'gemini',
            groupName:
              event.usage.mode === 'agy-codex'
                ? 'Codex Worker'
                : event.usage.mode === 'agy-cmd'
                  ? 'Agy + CmdC'
                  : 'Command Code',
            window: '5h',
            remainingFraction: Math.max(0, 1 - orch.quotaUsedPercent / 100),
            resetInSeconds: null,
            resetTime: null,
          },
        ],
        quotaUpdatedAt: event.usage.updatedAt,
      };
      return [
        {
          type: 'usage_delta',
          adapterId,
          tabSessionId,
          used: totalInput,
          size: contextWindow,
        },
        {
          type: 'metrics',
          adapterId,
          tabSessionId,
          metrics,
        },
      ];
    }
    case 'turn_completed':
      return [
        {
          type: 'done',
          adapterId,
          tabSessionId,
          exitCode: 0,
        },
      ];
    case 'error': {
      const msg = formatOrcaError(event.error);
      return [
        {
          type: 'done',
          adapterId,
          tabSessionId,
          exitCode: 1,
          error: msg,
        },
      ];
    }
  }
}
