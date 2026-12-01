import type { AgentModelOption } from '../../shared/agentProtocol';
import type {
  OrcaAgentMode,
  OrcaApprovalDecision,
  OrcaCliStatus,
  OrcaSidecarHealth,
  OrcaSimulateErrorKind,
  OrcaStreamEvent,
} from '../../shared/orcaProtocol';

export const ORCA_PLUGIN_ID = 'agent-orca-rs' as const;

export const ORCA_RPC = {
  PREFLIGHT_RUN: 'agent-orca-rs:preflight.run',
  SIDECAR_HEALTH: 'agent-orca-rs:sidecar.health',
  WORKER_STEER: 'agent-orca-rs:worker.steer',
  APPROVAL_RESOLVE: 'agent-orca-rs:approval.resolve',
  FAULT_INJECT: 'agent-orca-rs:fault.inject',
  SESSION_CLOSE: 'agent-orca-rs:session.close',
  SESSIONS_LIST: 'agent-orca-rs:sessions.list',
  SESSIONS_LOAD: 'agent-orca-rs:sessions.load',
  PROMPT_SEND: 'agent-orca-rs:prompt.send',
  PROMPT_CANCEL: 'agent-orca-rs:prompt.cancel',
  PERMISSION_RESPOND: 'agent-orca-rs:permission.respond',
  QUOTA_GET: 'agent-orca-rs:quota.get',
  MODELS_LIST: 'agent-orca-rs:models.list',
  RUNTIME_INFO: 'agent-orca-rs:runtime.info',
} as const;

export const ORCA_BUS = {
  EVENT: 'agent-orca-rs:event',
  STREAM_EVENT: 'agent-orca-rs:stream',
  QUOTA_UPDATED: 'agent-orca-rs:quota.updated',
} as const;

export interface OrcaPluginConfig extends Record<string, unknown> {
  defaultMode: OrcaAgentMode;
  sidecarBinaryPath: string;
  autoWorktree: boolean;
}

export interface OrcaFaultInjectRequest {
  readonly tabSessionId: string;
  readonly cwd: string;
  readonly mode: OrcaAgentMode;
  readonly kind: OrcaSimulateErrorKind;
}

export interface OrcaSteerRequest {
  readonly workerId: string;
  readonly instruction: string;
}

export interface OrcaApprovalResolveRequest {
  readonly approvalId: string;
  readonly decision: OrcaApprovalDecision;
}

export interface OrcaStreamBusPayload {
  readonly tabSessionId: string;
  readonly event: OrcaStreamEvent;
}

export interface OrcaPreflightResult {
  readonly health: OrcaSidecarHealth;
  readonly statuses: OrcaCliStatus[];
}

export const FALLBACK_ORCA_MODELS: readonly AgentModelOption[] = [
  {
    value: 'orca:agy-codex',
    label: 'Mode 4 · Agy + Codex Worktree',
    description: 'agy ACP 오케스트레이터 + rmcp 2.2 브리지 + Codex app-server (Git Worktree 격리)',
    isDefault: true,
    badge: { label: 'Rust', tone: 'new' },
    supportedEfforts: ['medium', 'high', 'xhigh'],
    defaultEffort: 'high',
  },
  {
    value: 'orca:agy-cmd',
    label: 'Mode 3-1 · Agy + Command Code',
    description: 'agy ACP 오케스트레이터 + rmcp 2.2 로컬 MCP 브리지 + cmdc ACP 서브에이전트',
    supportedEfforts: ['medium', 'high'],
    defaultEffort: 'high',
  },
  {
    value: 'orca:command-code',
    label: 'Mode 1 · Command Code 단독',
    description: 'Command Code CLI (cmdc acp) 단독 실행 + EOF 자동 복구',
    supportedEfforts: ['medium', 'high'],
    defaultEffort: 'medium',
  },
];
