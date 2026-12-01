import { create } from 'zustand';
import {
  formatOrcaError,
  type OrcaApprovalRequest,
  type OrcaCliStatus,
  type OrcaDiffArtifact,
  type OrcaSidecarHealth,
  type OrcaStreamEvent,
  type OrcaWorkerSessionState,
} from '../../shared/orcaProtocol';

export interface OrcaTimelineNote {
  readonly id: string;
  readonly source: string;
  readonly stage: string;
  readonly detail: string;
  readonly timestamp: string;
  readonly isError?: boolean;
}

export interface OrcaTabRuntime {
  readonly worker: OrcaWorkerSessionState | null;
  readonly pendingApprovals: OrcaApprovalRequest[];
  readonly diffs: OrcaDiffArtifact[];
  readonly notes: OrcaTimelineNote[];
  readonly lastError: string | null;
}

const EMPTY_TAB: OrcaTabRuntime = {
  worker: null,
  pendingApprovals: [],
  diffs: [],
  notes: [],
  lastError: null,
};

interface OrcaStoreState {
  health: OrcaSidecarHealth | null;
  preflightStatuses: OrcaCliStatus[];
  preflightLoading: boolean;
  tabs: Record<string, OrcaTabRuntime>;
  setPreflightLoading: (loading: boolean) => void;
  setPreflightResult: (health: OrcaSidecarHealth, statuses: OrcaCliStatus[]) => void;
  ingestStreamEvent: (tabSessionId: string, event: OrcaStreamEvent) => void;
  clearApproval: (tabSessionId: string, approvalId: string) => void;
  clearError: (tabSessionId: string) => void;
}

export const useOrcaStore = create<OrcaStoreState>((set) => ({
  health: null,
  preflightStatuses: [],
  preflightLoading: false,
  tabs: {},

  setPreflightLoading: (loading) => set({ preflightLoading: loading }),

  setPreflightResult: (health, statuses) =>
    set({
      health,
      preflightStatuses: statuses,
      preflightLoading: false,
    }),

  ingestStreamEvent: (tabSessionId, event) =>
    set((state) => {
      const prev = state.tabs[tabSessionId] ?? EMPTY_TAB;
      let next: OrcaTabRuntime = prev;

      switch (event.type) {
        case 'worker_spawned':
          next = {
            ...prev,
            worker: event.worker,
            notes: [
              ...prev.notes.slice(-39),
              {
                id: `${event.timestamp}-spawn`,
                source: event.worker.engine,
                stage: 'spawned',
                detail: `${event.worker.taskTitle}${
                  event.worker.worktreeBranch ? ` (${event.worker.worktreeBranch})` : ''
                }`,
                timestamp: event.timestamp,
              },
            ],
          };
          break;

        case 'worker_event':
          next = {
            ...prev,
            worker: prev.worker
              ? {
                  ...prev.worker,
                  status: event.status,
                  latestSteeringNote:
                    event.stage === 'steered' ? event.detail : prev.worker.latestSteeringNote,
                }
              : prev.worker,
            notes: [
              ...prev.notes.slice(-39),
              {
                id: `${event.timestamp}-${event.stage}`,
                source: event.source,
                stage: event.stage,
                detail: event.detail,
                timestamp: event.timestamp,
                isError: event.status === 'failed',
              },
            ],
          };
          break;

        case 'worker_completed':
          next = {
            ...prev,
            worker: prev.worker ? { ...prev.worker, status: 'completed' } : prev.worker,
            notes: [
              ...prev.notes.slice(-39),
              {
                id: `${event.timestamp}-done`,
                source: event.source,
                stage: 'completed',
                detail: `${event.summary} (${event.durationMs}ms)`,
                timestamp: event.timestamp,
              },
            ],
          };
          break;

        case 'approval_required':
          next = {
            ...prev,
            pendingApprovals: [
              ...prev.pendingApprovals.filter((a) => a.id !== event.approval.id),
              event.approval,
            ],
          };
          break;

        case 'diff_ready':
          next = {
            ...prev,
            diffs: [event.artifact, ...prev.diffs.filter((d) => d.id !== event.artifact.id)].slice(0, 12),
          };
          break;

        case 'error':
          next = {
            ...prev,
            lastError: formatOrcaError(event.error),
            notes: [
              ...prev.notes.slice(-39),
              {
                id: `${event.timestamp}-err`,
                source: 'sidecar',
                stage: event.error.kind,
                detail: formatOrcaError(event.error),
                timestamp: event.timestamp,
                isError: true,
              },
            ],
          };
          break;

        default:
          return state;
      }

      return {
        tabs: {
          ...state.tabs,
          [tabSessionId]: next,
        },
      };
    }),

  clearApproval: (tabSessionId, approvalId) =>
    set((state) => {
      const prev = state.tabs[tabSessionId];
      if (!prev) return state;
      return {
        tabs: {
          ...state.tabs,
          [tabSessionId]: {
            ...prev,
            pendingApprovals: prev.pendingApprovals.filter((a) => a.id !== approvalId),
          },
        },
      };
    }),

  clearError: (tabSessionId) =>
    set((state) => {
      const prev = state.tabs[tabSessionId];
      if (!prev) return state;
      return {
        tabs: {
          ...state.tabs,
          [tabSessionId]: {
            ...prev,
            lastError: null,
          },
        },
      };
    }),
}));
