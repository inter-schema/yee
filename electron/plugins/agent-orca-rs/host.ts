import os from 'node:os';
import type { DeskHostContext, HostPluginModule } from '../../../src/kernel/shared/types';
import {
  AGENT_BUS,
  type AgentAdapterHostService,
  type AgentSendPromptRequest,
} from '../../../src/shared/agentProtocol';
import {
  formatOrcaError,
  mapChatModeToOrcaPolicy,
  modelSlugToOrcaMode,
  translateStreamEventToAgentEvents,
  type OrcaAgentMode,
  type OrcaSessionInfo,
  type OrcaStreamEvent,
} from '../../../src/shared/orcaProtocol';
import type { AccountQuotaSnapshot, SessionSummary } from '../../../src/shared/types';
import {
  FALLBACK_ORCA_MODELS,
  ORCA_BUS,
  ORCA_PLUGIN_ID,
  ORCA_RPC,
  type OrcaApprovalResolveRequest,
  type OrcaFaultInjectRequest,
  type OrcaPluginConfig,
  type OrcaPreflightResult,
  type OrcaSteerRequest,
} from '../../../src/plugins/agent-orca-rs/types';
import { SidecarSupervisor } from '../../sidecar/supervisor';

interface TabSessionBinding {
  readonly tabSessionId: string;
  readonly sidecarSessionId: string;
  readonly mode: OrcaAgentMode;
  readonly cwd: string;
  readonly permissionMode: ReturnType<typeof mapChatModeToOrcaPolicy>['permissionMode'];
  readonly sandboxMode: ReturnType<typeof mapChatModeToOrcaPolicy>['sandboxMode'];
  readonly info: OrcaSessionInfo;
}

export const agentOrcaRsHostPlugin: HostPluginModule<OrcaPluginConfig> = {
  activate(ctx: DeskHostContext<OrcaPluginConfig>) {
    const tabToSidecar = new Map<string, TabSessionBinding>();
    const sidecarToTab = new Map<string, string>();
    const recentSessions = new Map<string, SessionSummary>();

    const supervisor = new SidecarSupervisor({
      binaryPath: String(ctx.config.get().sidecarBinaryPath || ''),
      onEvent: (event: OrcaStreamEvent) => {
        const tabSessionId = sidecarToTab.get(event.sessionId) ?? event.sessionId;
        ctx.bus.publish(ORCA_BUS.STREAM_EVENT, { tabSessionId, event });

        const translated = translateStreamEventToAgentEvents(event, tabSessionId, ORCA_PLUGIN_ID);
        for (const agentEvent of translated) {
          ctx.bus.publish(ORCA_BUS.EVENT, agentEvent);
          ctx.bus.publish(AGENT_BUS.EVENT, agentEvent);
        }
      },
      onStderr: (line) => {
        if (line.trim()) {
          console.error(`[agent-orca-rs:sidecar] ${line.trim()}`);
        }
      },
    });

    ctx.scope.onDispose(() => supervisor.dispose(), 'agent-orca-rs:dispose-sidecar');

    async function ensureBinding(
      tabSessionId: string,
      cwd: string,
      mode: OrcaAgentMode,
      permissionMode: ReturnType<typeof mapChatModeToOrcaPolicy>['permissionMode'],
      sandboxMode: ReturnType<typeof mapChatModeToOrcaPolicy>['sandboxMode'],
    ): Promise<TabSessionBinding> {
      const existing = tabToSidecar.get(tabSessionId);
      if (
        existing &&
        existing.mode === mode &&
        existing.cwd === cwd &&
        existing.permissionMode === permissionMode &&
        existing.sandboxMode === sandboxMode
      ) {
        return existing;
      }
      if (existing) {
        sidecarToTab.delete(existing.sidecarSessionId);
        tabToSidecar.delete(tabSessionId);
        void supervisor.closeSession(existing.sidecarSessionId).catch(() => undefined);
      }

      const info = await supervisor.createSession({
        mode,
        workspacePath: cwd || os.homedir(),
        permissionMode,
        sandboxMode,
      });

      const binding: TabSessionBinding = {
        tabSessionId,
        sidecarSessionId: info.sessionId,
        mode,
        cwd: info.workspacePath,
        permissionMode,
        sandboxMode,
        info,
      };
      tabToSidecar.set(tabSessionId, binding);
      sidecarToTab.set(info.sessionId, tabSessionId);

      recentSessions.set(info.sessionId, {
        adapterId: ORCA_PLUGIN_ID,
        conversationId: info.sessionId,
        source: 'app',
        title: `${mode} · ${info.gitBranch}`,
        projectId: info.workspacePath,
        projectLabel: info.workspacePath.split(/[\\/]/).filter(Boolean).pop() || info.workspacePath,
        cwd: info.workspacePath,
        updatedAt: Date.now(),
        currentContext: 0,
        model: `orca:${mode}`,
      });

      ctx.bus.publish(AGENT_BUS.EVENT, {
        type: 'session_init',
        adapterId: ORCA_PLUGIN_ID,
        tabSessionId,
        agyConversationId: info.sessionId,
        model: `orca:${mode}`,
      });

      return binding;
    }

    const adapterService: AgentAdapterHostService = {
      id: ORCA_PLUGIN_ID,
      displayName: 'Rust Orchestrator (agy-orca-rs)',
      capabilities: {
        quota: false,
        runtimeAssets: false,
        sessionHistory: true,
        interactiveApproval: true,
        userQuestions: false,
        steering: true,
      },

      async sendPrompt(req: AgentSendPromptRequest) {
        try {
          const mode = modelSlugToOrcaMode(req.model || `orca:${ctx.config.get().defaultMode || 'agy-codex'}`);
          const policy = mapChatModeToOrcaPolicy(req.mode);
          const binding = await ensureBinding(
            req.tabSessionId,
            req.cwd,
            mode,
            policy.permissionMode,
            policy.sandboxMode,
          );
          await supervisor.sendPrompt(binding.sidecarSessionId, req.prompt, {
            permissionMode: policy.permissionMode,
            sandboxMode: policy.sandboxMode,
            simulateErrorKind: null,
          });
          return { ok: true };
        } catch (err) {
          return { ok: false, error: formatOrcaError(err) };
        }
      },

      async cancelTurn(tabSessionId: string) {
        const binding = tabToSidecar.get(tabSessionId);
        if (!binding) return;
        await supervisor.cancelTurn(binding.sidecarSessionId).catch(() => undefined);
      },

      respondPermission(tabSessionId: string, requestId: string, optionId: string | null) {
        const decision = optionId === 'allow' ? 'allow' : 'deny';
        void supervisor.resolveApproval(requestId, decision).catch((err) => {
          ctx.bus.publish(AGENT_BUS.EVENT, {
            type: 'notice',
            adapterId: ORCA_PLUGIN_ID,
            tabSessionId,
            level: 'error',
            text: formatOrcaError(err),
          });
        });
        ctx.bus.publish(AGENT_BUS.EVENT, {
          type: 'permission_cleared',
          adapterId: ORCA_PLUGIN_ID,
          tabSessionId,
          requestId,
        });
        return true;
      },

      listSessions(limit = 30) {
        return [...recentSessions.values()]
          .sort((a, b) => b.updatedAt - a.updatedAt)
          .slice(0, limit);
      },

      loadSession() {
        return { messages: [], metrics: null };
      },

      async getQuota(): Promise<AccountQuotaSnapshot> {
        const health = await supervisor.getHealth();
        return {
          adapterId: ORCA_PLUGIN_ID,
          buckets: [],
          updatedAt: new Date().toISOString(),
          error: health.error,
        };
      },

      async listModels() {
        return [...FALLBACK_ORCA_MODELS];
      },

      async getRuntimeInfo() {
        const health = await supervisor.getHealth();
        return {
          appVersion: ctx.host.appVersion,
          cliVersion: health.ok
            ? `sidecar v${health.version} (rpc:${health.port}, mcp:${health.bridgePort})`
            : `sidecar offline (${health.error || 'not started'})`,
          hostname: os.hostname(),
          email: null,
          planTier: 'Zero-Telemetry Local Rust Sidecar',
        };
      },
    };

    ctx.services.provide('agent-adapter:orca-rs', adapterService);
    ctx.services.provide('agent-adapter', adapterService);

    // Standard Agent Adapter RPC surface
    ctx.rpc.handle<AgentSendPromptRequest, { ok: boolean; error?: string }>(
      ORCA_RPC.PROMPT_SEND,
      (req) => adapterService.sendPrompt(req),
    );
    ctx.rpc.handle<{ tabSessionId: string }, void>(ORCA_RPC.PROMPT_CANCEL, async (p) => {
      if (p?.tabSessionId) await adapterService.cancelTurn(p.tabSessionId);
    });
    ctx.rpc.handle<{ tabSessionId: string; requestId: string; optionId: string | null }, boolean>(
      ORCA_RPC.PERMISSION_RESPOND,
      (p) => adapterService.respondPermission(p.tabSessionId, p.requestId, p.optionId),
    );
    ctx.rpc.handle<{ limit?: number } | undefined, SessionSummary[]>(ORCA_RPC.SESSIONS_LIST, (p) =>
      adapterService.listSessions(p?.limit),
    );
    ctx.rpc.handle<{ conversationId: string }, ReturnType<AgentAdapterHostService['loadSession']>>(
      ORCA_RPC.SESSIONS_LOAD,
      (p) => adapterService.loadSession(p.conversationId),
    );
    ctx.rpc.handle<{ force?: boolean } | undefined, AccountQuotaSnapshot>(
      ORCA_RPC.QUOTA_GET,
      (p) => adapterService.getQuota(p?.force),
    );
    ctx.rpc.handle<{ force?: boolean } | undefined, typeof FALLBACK_ORCA_MODELS>(
      ORCA_RPC.MODELS_LIST,
      async () => [...FALLBACK_ORCA_MODELS],
    );
    ctx.rpc.handle<void, ReturnType<AgentAdapterHostService['getRuntimeInfo']>>(
      ORCA_RPC.RUNTIME_INFO,
      () => adapterService.getRuntimeInfo(),
    );

    // Rust Orchestrator-specific RPC surface
    ctx.rpc.handle<void, OrcaPreflightResult>(ORCA_RPC.PREFLIGHT_RUN, async () => {
      const health = await supervisor.getHealth();
      if (!health.ok) {
        return { health, statuses: [] };
      }
      const statuses = await supervisor.runPreflight();
      return { health, statuses };
    });

    ctx.rpc.handle<void, ReturnType<SidecarSupervisor['getHealth']>>(
      ORCA_RPC.SIDECAR_HEALTH,
      () => supervisor.getHealth(),
    );

    ctx.rpc.handle<OrcaSteerRequest, { ok: boolean; error?: string }>(
      ORCA_RPC.WORKER_STEER,
      async (p) => {
        try {
          await supervisor.steerWorker(p.workerId, p.instruction);
          return { ok: true };
        } catch (err) {
          return { ok: false, error: formatOrcaError(err) };
        }
      },
    );

    ctx.rpc.handle<OrcaApprovalResolveRequest, { ok: boolean; error?: string }>(
      ORCA_RPC.APPROVAL_RESOLVE,
      async (p) => {
        try {
          await supervisor.resolveApproval(p.approvalId, p.decision);
          return { ok: true };
        } catch (err) {
          return { ok: false, error: formatOrcaError(err) };
        }
      },
    );

    ctx.rpc.handle<OrcaFaultInjectRequest, { ok: boolean; error?: string }>(
      ORCA_RPC.FAULT_INJECT,
      async (p) => {
        try {
          const binding = await ensureBinding(
            p.tabSessionId,
            p.cwd,
            p.mode,
            'default',
            'workspace-write',
          );
          await supervisor.sendPrompt(binding.sidecarSessionId, `[fault:${p.kind}]`, {
            permissionMode: 'default',
            sandboxMode: 'workspace-write',
            simulateErrorKind: p.kind,
          });
          return { ok: true };
        } catch (err) {
          return { ok: false, error: formatOrcaError(err) };
        }
      },
    );

    ctx.rpc.handle<{ tabSessionId: string }, { ok: boolean }>(
      ORCA_RPC.SESSION_CLOSE,
      async (p) => {
        const binding = tabToSidecar.get(p.tabSessionId);
        if (binding) {
          tabToSidecar.delete(p.tabSessionId);
          sidecarToTab.delete(binding.sidecarSessionId);
          await supervisor.closeSession(binding.sidecarSessionId).catch(() => undefined);
        }
        return { ok: true };
      },
    );
  },
};
