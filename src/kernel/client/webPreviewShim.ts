import {
  KERNEL_API_VERSION,
  type BuiltinPluginPackage,
  type DeskKernelBridge,
  type EventEnvelope,
  type IntrospectionDelta,
  type KernelIntrospectionSnapshot,
  type KernelPluginLifecycleEvent,
  type PersistedLayoutWorkspace,
  type PluginBootstrapItem,
  type PluginNodeSnapshot,
  type SlotKind,
  type SlotOccupancyEntry,
} from '../shared/types';
import {
  AGENT_BUS,
  type AgentSendPromptRequest,
} from '../../shared/agentProtocol';
import {
  modelSlugToOrcaMode,
  translateStreamEventToAgentEvents,
  type OrcaAgentMode,
  type OrcaApprovalDecision,
  type OrcaCliStatus,
  type OrcaSidecarHealth,
  type OrcaSimulateErrorKind,
  type OrcaStreamEvent,
} from '../../shared/orcaProtocol';
import type { AccountQuotaSnapshot } from '../../shared/types';
import {
  FALLBACK_ORCA_MODELS,
  ORCA_BUS,
  ORCA_PLUGIN_ID,
  ORCA_RPC,
  type OrcaApprovalResolveRequest,
  type OrcaFaultInjectRequest,
  type OrcaPreflightResult,
  type OrcaSteerRequest,
  type OrcaStreamBusPayload,
} from '../../plugins/agent-orca-rs/types';

const STORAGE_KEY_V4 = 'agy-desk:workspace:v4';
const STORAGE_KEY_V3 = 'agy-desk:workspace:v3';
const STORAGE_KEY_V2 = 'agy-desk:workspace:v2';

function nowIso(): string {
  return new Date().toISOString();
}

function defaultConfigFrom(pkg: BuiltinPluginPackage): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const field of pkg.manifest.configSchema ?? []) {
    out[field.key] = field.defaultValue;
  }
  return out;
}

function topicMatches(pattern: string, topic: string): boolean {
  if (pattern === '*' || pattern === topic) return true;
  if (pattern.endsWith('*')) {
    return topic.startsWith(pattern.slice(0, -1));
  }
  return false;
}

const PREVIEW_CLI_STATUSES: OrcaCliStatus[] = [
  {
    id: 'agy',
    displayName: 'Antigravity CLI',
    command: 'agy',
    binaryPath: '/usr/local/bin/agy',
    version: '1.14.2',
    health: 'healthy',
    latencyMs: 18,
    protocol: 'ACP (JSON-RPC 2.0 / stdio)',
    fixInstruction: null,
  },
  {
    id: 'cmdc',
    displayName: 'Command Code CLI',
    command: 'cmdc',
    binaryPath: '/usr/local/bin/cmdc',
    version: '0.9.4',
    health: 'healthy',
    latencyMs: 14,
    protocol: 'ACP (JSON-RPC 2.0 / stdio)',
    fixInstruction: null,
  },
  {
    id: 'codex',
    displayName: 'Codex CLI',
    command: 'codex',
    binaryPath: '/usr/local/bin/codex',
    version: '0.42.0',
    health: 'healthy',
    latencyMs: 22,
    protocol: 'app-server (JSONL / stdio)',
    fixInstruction: null,
  },
  {
    id: 'git',
    displayName: 'Git',
    command: 'git',
    binaryPath: '/usr/bin/git',
    version: '2.45.1',
    health: 'healthy',
    latencyMs: 6,
    protocol: 'git worktree isolation',
    fixInstruction: null,
  },
];

const ALL_SLOTS: readonly SlotKind[] = [
  'titlebar.actions',
  'sidebar.section',
  'pane.type',
  'pane.header.action',
  'pane.widget',
  'context-menu.item',
  'settings.section',
  'overlay.layer',
];

function seedInitialPreviewWorkspaceIfEmpty(): void {
  try {
    if (
      localStorage.getItem(STORAGE_KEY_V4) ||
      localStorage.getItem(STORAGE_KEY_V3) ||
      localStorage.getItem(STORAGE_KEY_V2)
    ) {
      return;
    }
    const chatTabId = 'tab-orca-chat-1';
    const controlTabId = 'tab-orca-control-1';
    const ws: PersistedLayoutWorkspace = {
      schemaVersion: 4,
      layout: { type: 'leaf', groupId: 'grp-main' },
      groups: {
        'grp-main': {
          id: 'grp-main',
          activeTabId: chatTabId,
          tabs: [
            {
              id: chatTabId,
              paneType: 'chat',
              ownerPluginId: 'pane-chat',
              title: 'Mode 4 · Rust Orchestrator',
              state: {
                sessionId: 'sess-orca-preview-1',
                adapterId: ORCA_PLUGIN_ID,
                externalSessionId: null,
                agyConversationId: null,
                cwd: '/workspace/agy-orca-rs',
                projectLabel: 'agy-orca-rs',
                model: 'orca:agy-codex',
                effort: 'high',
                mode: 'accept-edits',
                source: 'new',
              },
              stateVersion: 1,
            },
            {
              id: controlTabId,
              paneType: 'orca-control',
              ownerPluginId: ORCA_PLUGIN_ID,
              title: 'Rust Orchestrator',
              state: {},
              stateVersion: 1,
            },
          ],
        },
      },
      focusedGroupId: 'grp-main',
      sidebarOpen: true,
    };
    localStorage.setItem(STORAGE_KEY_V4, JSON.stringify(ws));
  } catch {
    // ignore storage errors in restricted contexts
  }
}

/**
 * Installs an in-memory DeskKernelBridge ONLY when running outside Electron
 * (plain browser preview / Playwright verification on http://localhost:3000).
 * Inside Electron, `electron/preload.ts` always provides `window.deskKernel` first,
 * so this function is a strict no-op in production desktop builds.
 */
export function installWebPreviewKernelShimIfNeeded(
  builtins: readonly BuiltinPluginPackage[],
): void {
  if (typeof window === 'undefined' || window.deskKernel) {
    return;
  }

  seedInitialPreviewWorkspaceIfEmpty();

  const startedAt = Date.now();
  const busSubs = new Map<string, Set<(env: EventEnvelope) => void>>();
  const lifecycleSubs = new Set<(ev: KernelPluginLifecycleEvent) => void>();
  const introspectionSubs = new Set<(delta: IntrospectionDelta) => void>();
  const configs = new Map<string, Record<string, unknown>>();
  const enabledState = new Map<string, boolean>();
  const activeTimers = new Map<string, number[]>();
  const pendingApprovalTab = new Map<string, { tabSessionId: string; sessionId: string; mode: OrcaAgentMode }>();

  for (const pkg of builtins) {
    configs.set(pkg.manifest.id, defaultConfigFrom(pkg));
    enabledState.set(pkg.manifest.id, pkg.manifest.defaultEnabled !== false);
  }

  let seq = 1;
  let totalInputTokens = 1280;
  let totalOutputTokens = 420;
  let totalCostUsd = 0.014;

  const publish = (topic: string, payload: unknown, source = 'web-preview-kernel') => {
    const env: EventEnvelope = {
      id: `preview-ev-${++seq}`,
      topic,
      source,
      timestamp: Date.now(),
      payload,
    };
    for (const [pattern, handlers] of busSubs.entries()) {
      if (topicMatches(pattern, topic)) {
        for (const fn of handlers) {
          try {
            fn(env);
          } catch {
            // isolate subscriber errors
          }
        }
      }
    }
  };

  const emitOrcaStream = (tabSessionId: string, event: OrcaStreamEvent) => {
    const streamPayload: OrcaStreamBusPayload = { tabSessionId, event };
    publish(ORCA_BUS.STREAM_EVENT, streamPayload, ORCA_PLUGIN_ID);
    const translated = translateStreamEventToAgentEvents(event, tabSessionId, ORCA_PLUGIN_ID);
    for (const ev of translated) {
      publish(ORCA_BUS.EVENT, ev, ORCA_PLUGIN_ID);
      publish(AGENT_BUS.EVENT, ev, ORCA_PLUGIN_ID);
    }
  };

  const buildQuotaSnapshot = (): AccountQuotaSnapshot => ({
    adapterId: ORCA_PLUGIN_ID,
    updatedAt: nowIso(),
    buckets: [],
  });

  const buildHealth = (): OrcaSidecarHealth => ({
    ok: true,
    mode: 'preview',
    port: 49152,
    bridgePort: 49153,
    version: '0.1.0',
    activeSessions: Math.max(1, pendingApprovalTab.size),
  });

  const scheduleTabTimer = (tabSessionId: string, delayMs: number, fn: () => void) => {
    const handle = window.setTimeout(fn, delayMs);
    const list = activeTimers.get(tabSessionId) ?? [];
    list.push(handle);
    activeTimers.set(tabSessionId, list);
  };

  const clearTabTimers = (tabSessionId: string) => {
    const list = activeTimers.get(tabSessionId) ?? [];
    for (const h of list) window.clearTimeout(h);
    activeTimers.delete(tabSessionId);
  };

  const buildSnapshot = (): KernelIntrospectionSnapshot => {
    const plugins: Record<string, PluginNodeSnapshot> = {};
    const serviceBindings: Record<string, string[]> = {};
    for (const pkg of builtins) {
      const enabled = enabledState.get(pkg.manifest.id) ?? true;
      for (const token of pkg.manifest.provides ?? []) {
        serviceBindings[token] = [...(serviceBindings[token] ?? []), pkg.manifest.id];
      }
      plugins[pkg.manifest.id] = {
        id: pkg.manifest.id,
        manifest: pkg.manifest,
        origin: 'builtin',
        sourcePath: null,
        lifecycleState: enabled ? 'active' : 'disabled',
        impactClass: pkg.manifest.impactClass ?? 'instant',
        enabledInConfig: enabled,
        locked: Boolean(pkg.manifest.locked),
        hostActive: enabled,
        clientActive: enabled,
        revHash: 'preview',
        watchActive: false,
        hasLastGoodVersion: false,
        activeOpenTabsCount: 0,
        hiddenPreservedTabsCount: 0,
        requires: [...(pkg.manifest.requires ?? [])],
        optionalRequires: [...(pkg.manifest.optionalRequires ?? [])],
        provides: [...(pkg.manifest.provides ?? [])],
        dependents: [],
        occupiedSlots: [],
        currentConfig: configs.get(pkg.manifest.id) ?? {},
        disposableCount: { host: 1, client: 1 },
        health: {
          activationMs: 4,
          lastReloadMs: null,
          errorCount: 0,
          lastError: null,
          recentErrors: [],
        },
      };
    }

    const slots = {} as Record<SlotKind, SlotOccupancyEntry>;
    for (const slotId of ALL_SLOTS) {
      slots[slotId] = {
        slotId,
        label: slotId,
        surface: 'pane-body',
        cardinality: 'multi',
        mounts: [],
      };
    }

    return {
      seq: ++seq,
      timestamp: Date.now(),
      bootMode: 'normal',
      profile: {
        configFilePath: '~/.config/agy-desk/agy-desk-plugins.json',
        synced: true,
        overrideCount: 0,
        mountCount: 0,
        lastSavedAt: Date.now(),
      },
      kernel: {
        appVersion: '1.0.0',
        kernelApiVersion: KERNEL_API_VERSION,
        uptimeMs: Date.now() - startedAt,
        totalSlotsCount: ALL_SLOTS.length,
        occupiedSlotsCount: 5,
        busEventsPerSec: 0,
        busSparkline: [0, 0, 0, 0, 0],
        memoryRssMb: 64,
      },
      plugins,
      serviceBindings,
      slots,
      runtimeAssetsByAdapter: {},
      eventEdges: {},
      recentPulses: [],
    };
  };

  const bridge: DeskKernelBridge = {
    env: {
      platform: 'linux',
      homeDir: '/workspace/agy-orca-rs',
      appVersion: '1.0.0',
      kernelApiVersion: KERNEL_API_VERSION,
      safeMode: false,
    },
    rpc: {
      async invoke<TRes = unknown>(method: string, payload?: unknown): Promise<TRes> {
        // ---- Rust Orchestrator Sidecar RPCs ----
        if (method === ORCA_RPC.SIDECAR_HEALTH) {
          return buildHealth() as TRes;
        }
        if (method === ORCA_RPC.PREFLIGHT_RUN) {
          const res: OrcaPreflightResult = {
            health: buildHealth(),
            statuses: PREVIEW_CLI_STATUSES,
          };
          return res as TRes;
        }
        if (method === ORCA_RPC.MODELS_LIST) {
          return [...FALLBACK_ORCA_MODELS] as TRes;
        }
        if (method === ORCA_RPC.QUOTA_GET) {
          return buildQuotaSnapshot() as TRes;
        }
        if (method === ORCA_RPC.SESSIONS_LIST) {
          return [] as TRes;
        }
        if (method === ORCA_RPC.SESSIONS_LOAD) {
          return { messages: [], metrics: null } as TRes;
        }
        if (method === ORCA_RPC.RUNTIME_INFO) {
          return {
            appVersion: '1.0.0',
            cliVersion: 'agy-orchestrator-sidecar 0.1.0 (loopback preview)',
            hostname: '127.0.0.1',
            email: 'rust-sidecar@127.0.0.1',
            planTier: 'Rust Sidecar',
            homePath: '/workspace/agy-orca-rs',
          } as TRes;
        }
        if (method === ORCA_RPC.PROMPT_SEND) {
          const req = payload as AgentSendPromptRequest;
          const mode = modelSlugToOrcaMode(req.model);
          const sidecarSessionId = `orca-sess-${req.tabSessionId.slice(-6)}`;
          const turnId = `turn-${Date.now().toString(36)}`;
          const workerId = `wrk-${Date.now().toString(36)}`;
          const workerEngine = mode === 'agy-codex' ? 'codex' : 'cmd';
          const branch = mode === 'agy-codex' ? `codex-wt-${sidecarSessionId.slice(-6)}` : null;

          const orchSource = mode === 'command-code' ? 'cmd' : 'agy';
          const turnStartMs = Date.now();
          clearTabTimers(req.tabSessionId);

          emitOrcaStream(req.tabSessionId, {
            type: 'reasoning_delta',
            sessionId: sidecarSessionId,
            source: orchSource,
            turnId,
            delta: `${mode} 세션 준비 완료 · 로컬 루프백 Bearer 채널 연결됨`,
            timestamp: nowIso(),
          });

          scheduleTabTimer(req.tabSessionId, 80, () => {
            emitOrcaStream(req.tabSessionId, {
              type: 'text_delta',
              sessionId: sidecarSessionId,
              turnId,
              source: orchSource,
              delta:
                mode === 'agy-codex'
                  ? `Rust 사이드카(${mode})가 요청을 수신했습니다. rmcp 2.2 로컬 MCP 브리지로 Codex Git Worktree 워커에 위임합니다.\n\n`
                  : `Rust 사이드카(${mode}) 세션에서 요청을 분석하고 실행합니다.\n\n`,
              timestamp: nowIso(),
            });

            if (mode !== 'command-code') {
              emitOrcaStream(req.tabSessionId, {
                type: 'worker_spawned',
                sessionId: sidecarSessionId,
                worker: {
                  workerId,
                  engine: workerEngine,
                  status: 'running',
                  taskTitle: req.prompt.slice(0, 64),
                  protocolLabel:
                    workerEngine === 'codex'
                      ? 'codex app-server (JSONL / worktree)'
                      : 'cmdc acp (JSON-RPC 2.0 / stdio)',
                  startedAt: nowIso(),
                  worktreePath: branch ? `${req.cwd}/.worktrees/${branch}` : null,
                  worktreeBranch: branch,
                  latestSteeringNote: null,
                },
                timestamp: nowIso(),
              });
            }
          });

          scheduleTabTimer(req.tabSessionId, 260, () => {
            totalInputTokens += 640;
            totalOutputTokens += 310;
            totalCostUsd = Number((totalCostUsd + 0.008).toFixed(4));

            emitOrcaStream(req.tabSessionId, {
              type: 'usage_updated',
              sessionId: sidecarSessionId,
              usage: {
                sessionId: sidecarSessionId,
                mode,
                orchestrator: {
                  engine: orchSource,
                  modelName: req.model,
                  inputTokens: totalInputTokens,
                  outputTokens: totalOutputTokens,
                  cachedTokens: 320,
                  tokensPerSec: 84,
                  estimatedCostUsd: totalCostUsd,
                  quotaUsedPercent: Math.min(95, Math.round((totalCostUsd / 10) * 1000) / 10),
                },
                worker:
                  mode === 'command-code'
                    ? null
                    : {
                        engine: workerEngine,
                        modelName: workerEngine === 'codex' ? 'codex-app-server' : 'cmdc-acp',
                        inputTokens: 480,
                        outputTokens: 210,
                        cachedTokens: 160,
                        tokensPerSec: 96,
                        estimatedCostUsd: 0.004,
                        quotaUsedPercent: 4.2,
                      },
                totalSessionCostUsd: totalCostUsd,
                totalQuotaLimitUsd: 10,
                updatedAt: nowIso(),
              },
              timestamp: nowIso(),
            });

            if (mode !== 'command-code') {
              emitOrcaStream(req.tabSessionId, {
                type: 'worker_event',
                sessionId: sidecarSessionId,
                workerId,
                source: workerEngine,
                stage: 'completed',
                detail: `${workerEngine} 워커 실행 완료 (${branch ?? 'workspace'})`,
                status: 'completed',
                timestamp: nowIso(),
              });
              emitOrcaStream(req.tabSessionId, {
                type: 'worker_completed',
                sessionId: sidecarSessionId,
                workerId,
                source: workerEngine,
                summary: `${workerEngine} 작업 완료`,
                durationMs: Date.now() - turnStartMs,
                timestamp: nowIso(),
              });
            }

            emitOrcaStream(req.tabSessionId, {
              type: 'text_delta',
              sessionId: sidecarSessionId,
              turnId,
              source: orchSource,
              delta: `요약: "${req.prompt.slice(0, 80)}" 작업이 ${mode} 경로로 완료되었습니다. 승인 카드나 Live Steer, 오류 직렬화 점검은 상단 Rust Sidecar 바에서 바로 테스트할 수 있습니다.`,
              timestamp: nowIso(),
            });

            emitOrcaStream(req.tabSessionId, {
              type: 'turn_completed',
              sessionId: sidecarSessionId,
              turnId,
              source: orchSource,
              durationMs: Date.now() - turnStartMs,
              timestamp: nowIso(),
            });

            publish(ORCA_BUS.QUOTA_UPDATED, buildQuotaSnapshot(), ORCA_PLUGIN_ID);
          });

          return { ok: true } as TRes;
        }
        if (method === ORCA_RPC.PROMPT_CANCEL) {
          const { tabSessionId } = (payload ?? {}) as { tabSessionId?: string };
          if (tabSessionId) {
            clearTabTimers(tabSessionId);
            emitOrcaStream(tabSessionId, {
              type: 'turn_completed',
              sessionId: `orca-sess-${tabSessionId.slice(-6)}`,
              turnId: 'cancelled',
              source: 'agy',
              durationMs: 0,
              timestamp: nowIso(),
            });
          }
          return { ok: true } as TRes;
        }
        if (method === ORCA_RPC.WORKER_STEER) {
          const req = payload as OrcaSteerRequest;
          return { ok: true, workerId: req.workerId } as TRes;
        }
        if (method === ORCA_RPC.APPROVAL_RESOLVE) {
          const req = payload as OrcaApprovalResolveRequest;
          const ctx = pendingApprovalTab.get(req.approvalId);
          pendingApprovalTab.delete(req.approvalId);
          if (ctx) {
            const decision = req.decision as OrcaApprovalDecision;
            emitOrcaStream(ctx.tabSessionId, {
              type: 'worker_event',
              sessionId: ctx.sessionId,
              workerId: `wrk-${ctx.sessionId.slice(-6)}`,
              source: 'codex',
              stage: decision === 'allow' ? 'approved' : 'denied',
              detail: decision === 'allow' ? '사용자 승인 완료 — 패치 적용됨' : '사용자 거부 — 패치 중단됨',
              status: decision === 'allow' ? 'completed' : 'cancelled',
              timestamp: nowIso(),
            });
            if (decision === 'allow') {
              emitOrcaStream(ctx.tabSessionId, {
                type: 'diff_ready',
                sessionId: ctx.sessionId,
                source: 'codex',
                artifact: {
                  id: `diff-${Date.now().toString(36)}`,
                  sessionId: ctx.sessionId,
                  source: 'codex',
                  filePath: 'crates/sidecar/src/state.rs',
                  unifiedDiff: [
                    '--- a/crates/sidecar/src/state.rs',
                    '+++ b/crates/sidecar/src/state.rs',
                    '@@ -41,4 +41,6 @@ struct SessionCell {',
                    '-    engine: Mutex<Option<Engine>>,',
                    '+    orchestrator: Mutex<Option<AcpHandle>>,',
                    '+    worker_engine: Mutex<Option<WorkerEngine>>,',
                  ].join('\n'),
                  additions: 2,
                  deletions: 1,
                  timestamp: nowIso(),
                  status: 'applied',
                  worktreeBranch: `codex-wt-${ctx.sessionId.slice(-6)}`,
                },
                timestamp: nowIso(),
              });
            }
          }
          return { ok: true } as TRes;
        }
        if (method === ORCA_RPC.FAULT_INJECT) {
          const req = payload as OrcaFaultInjectRequest;
          const sidecarSessionId = `orca-sess-${req.tabSessionId.slice(-6)}`;
          if (req.kind === 'permissionDenied') {
            const approvalId = `apr-${Date.now().toString(36)}`;
            pendingApprovalTab.set(approvalId, {
              tabSessionId: req.tabSessionId,
              sessionId: sidecarSessionId,
              mode: req.mode,
            });
            emitOrcaStream(req.tabSessionId, {
              type: 'approval_required',
              sessionId: sidecarSessionId,
              approval: {
                id: approvalId,
                sessionId: sidecarSessionId,
                source: 'codex',
                kind: 'applyPatch',
                summary: '격리 Worktree 패치 적용 승인 요청 (crates/sidecar/src/state.rs)',
                payloadPreview: 'git apply --index crates/sidecar/src/state.rs (+2 / -1)',
                timestamp: nowIso(),
                status: 'pending',
                worktreePath: `${req.cwd}/.worktrees/codex-wt-${sidecarSessionId.slice(-6)}`,
                targetFile: 'crates/sidecar/src/state.rs',
              },
              timestamp: nowIso(),
            });
          } else {
            const detailByKind: Record<OrcaSimulateErrorKind, { code: number; detail: string; msg: string }> = {
              eofRpc: {
                code: -32001,
                detail: 'ACP stdio EOF detected; automatic session restart queued',
                msg: 'ACP 스트림 EOF 감지 — 세션 자동 복구 대기 중',
              },
              rpcBusy: {
                code: -32002,
                detail: 'Worker turn already in progress',
                msg: '워커가 이미 실행 중입니다 (RPC Busy)',
              },
              crash: {
                code: -32003,
                detail: 'Child process terminated unexpectedly (exit 137)',
                msg: '서브에이전트 프로세스 비정상 종료 (exit 137)',
              },
              timeout: {
                code: -32004,
                detail: 'Codex app-server response exceeded 30s timeout',
                msg: '응답 제한 시간 초과 (30s timeout)',
              },
              permissionDenied: {
                code: -32005,
                detail: 'Approval required',
                msg: '권한 승인이 필요합니다',
              },
            };
            const info = detailByKind[req.kind];
            emitOrcaStream(req.tabSessionId, {
              type: 'error',
              sessionId: sidecarSessionId,
              error: {
                kind: 'rpcError',
                code: info.code,
                endpoint: `sidecar://${req.mode}`,
                detail: info.detail,
                message: info.msg,
                timestamp: nowIso(),
              },
              timestamp: nowIso(),
            });
          }
          return { ok: true } as TRes;
        }

        // ---- Kernel Config & Other Builtin Plugin Fallbacks ----
        if (method === 'kernel:config:update') {
          const { pluginId, patch } = (payload ?? {}) as { pluginId: string; patch: Record<string, unknown> };
          const next = { ...(configs.get(pluginId) ?? {}), ...(patch ?? {}) };
          configs.set(pluginId, next);
          for (const sub of lifecycleSubs) {
            sub({ type: 'plugin-config-changed', pluginId, config: next });
          }
          return next as TRes;
        }
        if (method.endsWith(':sessions.list')) return [] as TRes;
        if (method.endsWith(':sessions.load')) return { messages: [], metrics: null } as TRes;
        if (method.endsWith(':models.list')) return [] as TRes;
        if (method.endsWith(':quota.get')) return buildQuotaSnapshot() as TRes;
        if (method.endsWith(':runtime.info')) {
          return {
            appVersion: '1.0.0',
            cliVersion: 'preview',
            hostname: 'localhost',
            email: null,
            planTier: null,
          } as TRes;
        }
        if (method === 'pane-chat:listFiles') {
          return [
            { name: 'Cargo.toml', relPath: 'crates/sidecar/Cargo.toml', fullPath: '/workspace/agy-orca-rs/crates/sidecar/Cargo.toml', isDir: false },
            { name: 'state.rs', relPath: 'crates/sidecar/src/state.rs', fullPath: '/workspace/agy-orca-rs/crates/sidecar/src/state.rs', isDir: false },
            { name: 'orcaProtocol.ts', relPath: 'src/shared/orcaProtocol.ts', fullPath: '/workspace/agy-orca-rs/src/shared/orcaProtocol.ts', isDir: false },
          ] as TRes;
        }
        if (method === 'pane-chat:inspectPaths') return [] as TRes;
        if (method === 'pane-chat:pickDirectory' || method === 'sidebar-workspace:pickDirectory') {
          return '/workspace/agy-orca-rs' as TRes;
        }
        if (method === 'pane-git-diff:status') {
          return { isGitRepo: true, branch: 'main', files: [] } as TRes;
        }
        return null as TRes;
      },
      notify() {
        // telemetry/status notifications are safe no-ops in browser preview
      },
    },
    bus: {
      publish,
      subscribe(pattern, handler) {
        let set = busSubs.get(pattern);
        if (!set) {
          set = new Set();
          busSubs.set(pattern, set);
        }
        set.add(handler);
        return () => {
          set?.delete(handler);
        };
      },
    },
    plugins: {
      async getBootstrap() {
        const items: PluginBootstrapItem[] = builtins.map((pkg) => {
          const enabled = enabledState.get(pkg.manifest.id) ?? true;
          return {
            id: pkg.manifest.id,
            manifest: pkg.manifest,
            origin: 'builtin',
            sourcePath: null,
            enabled,
            lifecycleState: enabled ? 'active' : 'disabled',
            revHash: 'preview',
            clientModuleUrl: null,
            config: configs.get(pkg.manifest.id) ?? defaultConfigFrom(pkg),
          };
        });
        return {
          bootMode: 'normal',
          configFilePath: '~/.config/agy-desk/agy-desk-plugins.json',
          slotOverrides: {},
          plugins: items,
        };
      },
      onLifecycleEvent(handler) {
        lifecycleSubs.add(handler);
        return () => {
          lifecycleSubs.delete(handler);
        };
      },
    },
    introspection: {
      async getSnapshot() {
        return buildSnapshot();
      },
      subscribe(handler) {
        introspectionSubs.add(handler);
        return () => {
          introspectionSubs.delete(handler);
        };
      },
      async sendCommand(cmd) {
        if (cmd.type === 'plugin:toggle') {
          enabledState.set(cmd.pluginId, cmd.enabled);
          const pkg = builtins.find((b) => b.manifest.id === cmd.pluginId);
          for (const sub of lifecycleSubs) {
            if (cmd.enabled && pkg) {
              sub({
                type: 'plugin-activated',
                plugin: {
                  id: pkg.manifest.id,
                  manifest: pkg.manifest,
                  origin: 'builtin',
                  sourcePath: null,
                  enabled: true,
                  lifecycleState: 'active',
                  revHash: 'preview',
                  clientModuleUrl: null,
                  config: configs.get(pkg.manifest.id) ?? defaultConfigFrom(pkg),
                },
              });
            } else {
              sub({ type: 'plugin-deactivated', pluginId: cmd.pluginId, reason: 'disabled' });
            }
          }
          const snap = buildSnapshot();
          for (const sub of introspectionSubs) sub({ type: 'full', snapshot: snap });
          return { ok: true };
        }
        return { ok: true };
      },
    },
  };

  window.deskKernel = bridge;
}
