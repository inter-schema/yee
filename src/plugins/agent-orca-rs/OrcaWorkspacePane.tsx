import React, { useEffect, useState } from 'react';
import {
  AlertTriangle,
  Check,
  Cpu,
  GitBranch,
  Play,
  RefreshCw,
  Send,
  ShieldAlert,
  Square,
  X,
} from 'lucide-react';
import type { DeskClientContext, PaneComponentProps } from '../../kernel/client';
import {
  formatOrcaError,
  type OrcaAgentMode,
  type OrcaApprovalDecision,
  type OrcaSimulateErrorKind,
} from '../../shared/orcaProtocol';
import { useOrcaStore } from './orcaStore';
import {
  ORCA_PLUGIN_ID,
  ORCA_RPC,
  type OrcaPluginConfig,
  type OrcaPreflightResult,
} from './types';

const MODE_META: ReadonlyArray<{
  readonly id: OrcaAgentMode;
  readonly short: string;
  readonly label: string;
  readonly desc: string;
}> = [
  {
    id: 'command-code',
    short: 'Mode 1',
    label: 'Command Code 단독',
    desc: 'cmdc acp 단일 세션 + EOF 자동 복구',
  },
  {
    id: 'agy-cmd',
    short: 'Mode 3-1',
    label: 'Agy + Command Code',
    desc: 'agy ACP + rmcp 2.2 브리지 + cmdc 서브에이전트',
  },
  {
    id: 'agy-codex',
    short: 'Mode 4',
    label: 'Agy + Codex Worktree',
    desc: 'agy ACP + rmcp 2.2 브리지 + Codex app-server 격리 워커',
  },
];

/**
 * Compact strip rendered above the chat composer whenever the active Chat tab
 * is bound to `agent-orca-rs`. Shows active worker worktree, live steering,
 * pending approvals, and structured error alerts without leaving the chat flow.
 */
export const OrcaChatOverlayStrip: React.FC<{
  ctx: DeskClientContext<OrcaPluginConfig>;
  tabSessionId: string;
  activeMode: OrcaAgentMode;
  cwd: string;
}> = ({ ctx, tabSessionId, activeMode, cwd }) => {
  const tabRuntime = useOrcaStore((s) => s.tabs[tabSessionId]);
  const health = useOrcaStore((s) => s.health);
  const clearApproval = useOrcaStore((s) => s.clearApproval);
  const clearError = useOrcaStore((s) => s.clearError);
  const [steerInput, setSteerInput] = useState('');
  const [busyAction, setBusyAction] = useState<string | null>(null);

  const worker = tabRuntime?.worker ?? null;
  const approvals = tabRuntime?.pendingApprovals ?? [];
  const lastError = tabRuntime?.lastError ?? null;
  const latestDiff = tabRuntime?.diffs[0] ?? null;

  const handleResolve = async (approvalId: string, decision: OrcaApprovalDecision) => {
    setBusyAction(approvalId);
    try {
      await ctx.rpc.invoke(ORCA_RPC.APPROVAL_RESOLVE, { approvalId, decision });
      clearApproval(tabSessionId, approvalId);
    } catch (err) {
      ctx.ui.toast(formatOrcaError(err), 'error');
    } finally {
      setBusyAction(null);
    }
  };

  const handleSteer = async (e: React.FormEvent) => {
    e.preventDefault();
    const note = steerInput.trim();
    if (!note || !worker) return;
    setBusyAction('steer');
    try {
      const res = await ctx.rpc.invoke<{ ok: boolean; error?: string }>(ORCA_RPC.WORKER_STEER, {
        workerId: worker.workerId,
        instruction: note,
      });
      if (!res?.ok && res?.error) {
        ctx.ui.toast(res.error, 'error');
      } else {
        setSteerInput('');
      }
    } catch (err) {
      ctx.ui.toast(formatOrcaError(err), 'error');
    } finally {
      setBusyAction(null);
    }
  };

  const handleCancel = async () => {
    setBusyAction('cancel');
    try {
      await ctx.rpc.invoke(ORCA_RPC.PROMPT_CANCEL, { tabSessionId });
    } catch (err) {
      ctx.ui.toast(formatOrcaError(err), 'error');
    } finally {
      setBusyAction(null);
    }
  };

  const handleFaultTest = async (kind: OrcaSimulateErrorKind) => {
    setBusyAction(`fault-${kind}`);
    try {
      await ctx.rpc.invoke(ORCA_RPC.FAULT_INJECT, {
        tabSessionId,
        cwd,
        mode: activeMode,
        kind,
      });
    } catch (err) {
      ctx.ui.toast(formatOrcaError(err), 'error');
    } finally {
      setBusyAction(null);
    }
  };

  return (
    <div
      className="mb-2 rounded-xl border text-[12px]"
      style={{
        background: 'var(--card)',
        borderColor: 'var(--border)',
      }}
      data-testid="orca-chat-strip"
    >
      {/* Header row: Rust sidecar & active worker summary */}
      <div
        className="flex flex-wrap items-center justify-between gap-2 px-3 py-1.5 border-b"
        style={{ borderColor: 'var(--border)' }}
      >
        <div className="flex items-center gap-2 min-w-0">
          <Cpu size={13} style={{ color: 'var(--accent)' }} />
          <span className="font-medium whitespace-nowrap" style={{ color: 'var(--fg)' }}>
            Rust Sidecar
          </span>
          <span className="text-[11px] truncate num" style={{ color: 'var(--muted)' }}>
            {activeMode}
            {health?.bridgePort ? ` · MCP :${health.bridgePort}` : ''}
            {worker ? ` · ${worker.engine} (${worker.status})` : ' · 대기'}
          </span>
          {worker?.worktreeBranch && (
            <span
              className="inline-flex items-center gap-1 text-[11px] font-mono truncate"
              style={{ color: 'var(--ok)' }}
            >
              <GitBranch size={11} />
              {worker.worktreeBranch}
            </span>
          )}
        </div>

        <div className="flex items-center gap-1.5 shrink-0">
          <button
            type="button"
            onClick={() => void handleFaultTest('permissionDenied')}
            disabled={busyAction !== null}
            className="px-2 py-0.5 rounded text-[11px] border hover:bg-[var(--surface)] cursor-pointer whitespace-nowrap"
            style={{ borderColor: 'var(--border)', color: 'var(--muted)' }}
            title="승인 카드 동작 검증"
          >
            승인 테스트
          </button>
          <button
            type="button"
            onClick={() => void handleFaultTest('eofRpc')}
            disabled={busyAction !== null}
            className="px-2 py-0.5 rounded text-[11px] border hover:bg-[var(--surface)] cursor-pointer whitespace-nowrap"
            style={{ borderColor: 'var(--border)', color: 'var(--muted)' }}
            title="EOF 오류 복구 배너 검증"
          >
            EOF 점검
          </button>
          {worker && (worker.status === 'running' || worker.status === 'steered') && (
            <button
              type="button"
              onClick={() => void handleCancel()}
              disabled={busyAction === 'cancel'}
              className="inline-flex items-center gap-1 px-2 py-0.5 rounded text-[11px] border cursor-pointer whitespace-nowrap"
              style={{ borderColor: 'var(--danger)', color: 'var(--danger)' }}
            >
              <Square size={10} />
              중단
            </button>
          )}
        </div>
      </div>

      {/* Pending approval cards */}
      {approvals.map((appr) => (
        <div
          key={appr.id}
          className="px-3 py-2 border-b space-y-1.5"
          style={{
            borderColor: 'var(--border)',
            background: 'color-mix(in srgb, var(--warn) 7%, var(--card))',
          }}
          data-testid="orca-approval-card"
        >
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-1.5 font-medium" style={{ color: 'var(--fg)' }}>
              <ShieldAlert size={13} style={{ color: 'var(--warn)' }} />
              <span>{appr.summary}</span>
            </div>
            <span className="text-[11px] font-mono" style={{ color: 'var(--muted)' }}>
              {appr.source} · {appr.kind}
            </span>
          </div>
          <pre
            className="text-[11px] font-mono rounded px-2 py-1 overflow-x-auto"
            style={{ background: 'var(--surface)', color: 'var(--fg-soft)' }}
          >
            {appr.targetFile ? `${appr.targetFile}\n` : ''}
            {appr.payloadPreview}
          </pre>
          <div className="flex items-center justify-end gap-2">
            <button
              type="button"
              disabled={busyAction === appr.id}
              onClick={() => void handleResolve(appr.id, 'deny')}
              className="inline-flex items-center gap-1 px-2.5 py-1 rounded-md border text-[11px] font-medium hover:bg-[var(--surface)] cursor-pointer"
              style={{ borderColor: 'var(--border-strong)', color: 'var(--fg-soft)' }}
            >
              <X size={12} />
              거부
            </button>
            <button
              type="button"
              disabled={busyAction === appr.id}
              onClick={() => void handleResolve(appr.id, 'allow')}
              className="inline-flex items-center gap-1 px-2.5 py-1 rounded-md text-[11px] font-medium text-white cursor-pointer"
              style={{ background: 'var(--accent)' }}
            >
              <Check size={12} />
              허용
            </button>
          </div>
        </div>
      ))}

      {/* Structured error banner (zero [object Object]) */}
      {lastError && (
        <div
          className="px-3 py-2 border-b flex items-start justify-between gap-2"
          style={{
            borderColor: 'var(--border)',
            background: 'color-mix(in srgb, var(--danger) 8%, var(--card))',
          }}
          role="alert"
        >
          <div className="flex items-start gap-1.5 min-w-0">
            <AlertTriangle size={13} className="mt-0.5 shrink-0" style={{ color: 'var(--danger)' }} />
            <span className="text-[11.5px] break-words" style={{ color: 'var(--fg)' }}>
              {lastError}
            </span>
          </div>
          <button
            type="button"
            onClick={() => clearError(tabSessionId)}
            className="p-0.5 rounded hover:bg-[var(--surface)] cursor-pointer shrink-0"
            aria-label="오류 알림 닫기"
            style={{ color: 'var(--muted)' }}
          >
            <X size={12} />
          </button>
        </div>
      )}

      {/* Live Steer bar when Codex worker is active */}
      {worker && worker.engine === 'codex' && (
        <form onSubmit={(e) => void handleSteer(e)} className="flex items-center gap-2 px-3 py-1.5">
          <input
            type="text"
            value={steerInput}
            onChange={(e) => setSteerInput(e.target.value)}
            placeholder="진행 중인 Codex 워커에 Live Steer 지시 주입..."
            aria-label="Codex 워커 Live Steer 입력"
            className="flex-1 min-w-0 bg-transparent text-[12px] outline-none"
            style={{ color: 'var(--fg)' }}
          />
          <button
            type="submit"
            disabled={!steerInput.trim() || busyAction === 'steer'}
            className="inline-flex items-center gap-1 px-2.5 py-1 rounded-md text-[11px] font-medium cursor-pointer disabled:opacity-40 whitespace-nowrap"
            style={{ background: 'var(--surface)', color: 'var(--fg)' }}
          >
            <Send size={11} />
            Steer 전송
          </button>
        </form>
      )}

      {/* Latest Worktree Diff preview if emitted */}
      {latestDiff && (
        <div className="px-3 py-1.5 border-t text-[11px]" style={{ borderColor: 'var(--border)' }}>
          <div className="flex items-center justify-between mb-1">
            <span className="font-mono" style={{ color: 'var(--fg-soft)' }}>
              {latestDiff.filePath}
            </span>
            <span className="num font-mono" style={{ color: 'var(--ok)' }}>
              +{latestDiff.additions} / -{latestDiff.deletions}
            </span>
          </div>
          <pre
            className="font-mono text-[10.5px] rounded p-2 max-h-28 overflow-auto"
            style={{ background: 'var(--surface)', color: 'var(--fg-soft)' }}
          >
            {latestDiff.unifiedDiff}
          </pre>
        </div>
      )}
    </div>
  );
};

/**
 * Full split-able pane (`paneType: 'orca-control'`) for inspecting Rust sidecar
 * health, CLI preflight checks (agy/cmdc/codex/git), launching any of the 3 Rust
 * orchestration modes in a split Chat tab, and reviewing live worker events & diffs.
 */
export const OrcaControlPaneView: React.FC<
  PaneComponentProps & { ctx: DeskClientContext<OrcaPluginConfig> }
> = ({ ctx, groupId }) => {
  const health = useOrcaStore((s) => s.health);
  const statuses = useOrcaStore((s) => s.preflightStatuses);
  const loading = useOrcaStore((s) => s.preflightLoading);
  const tabs = useOrcaStore((s) => s.tabs);
  const setPreflightLoading = useOrcaStore((s) => s.setPreflightLoading);
  const setPreflightResult = useOrcaStore((s) => s.setPreflightResult);
  const [selectedMode, setSelectedMode] = useState<OrcaAgentMode>('agy-codex');

  const refreshPreflight = async () => {
    setPreflightLoading(true);
    try {
      const res = await ctx.rpc.invoke<OrcaPreflightResult>(ORCA_RPC.PREFLIGHT_RUN);
      if (res) {
        setPreflightResult(res.health, res.statuses);
      }
    } catch (err) {
      setPreflightResult(
        {
          ok: false,
          mode: 'sidecar',
          port: null,
          bridgePort: null,
          version: '0.1.0',
          activeSessions: 0,
          error: formatOrcaError(err),
        },
        [],
      );
    }
  };

  useEffect(() => {
    void refreshPreflight();
  }, []);

  const launchModeInSplit = (mode: OrcaAgentMode) => {
    const cwd = window.deskKernel?.env.homeDir || '/workspace/agy-orca-rs';
    const meta = MODE_META.find((m) => m.id === mode);
    ctx.workspace.openTab(
      'chat',
      {
        adapterId: ORCA_PLUGIN_ID,
        model: `orca:${mode}`,
        effort: 'high',
        mode: 'accept-edits',
        cwd,
        projectLabel: 'agy-orca-rs',
        title: `${meta?.short ?? mode} · Rust`,
      },
      { groupId, split: 'h', side: 'after' },
    );
  };

  const allDiffs = Object.values(tabs).flatMap((t) => t.diffs);
  const allNotes = Object.values(tabs)
    .flatMap((t) => t.notes)
    .slice(-15)
    .reverse();

  return (
    <div
      className="h-full flex flex-col overflow-y-auto scroll-thin p-5 space-y-5"
      style={{ background: 'var(--bg)', color: 'var(--fg)' }}
    >
      {/* Header */}
      <div className="flex items-start justify-between gap-4 border-b pb-4" style={{ borderColor: 'var(--border)' }}>
        <div className="space-y-1">
          <div className="flex items-center gap-2">
            <Cpu size={16} style={{ color: 'var(--accent)' }} />
            <h2 className="text-[15px] font-semibold">Rust Orchestrator Sidecar</h2>
          </div>
          <p className="text-[12px]" style={{ color: 'var(--muted)' }}>
            agy-orca-rs Zero-Panic Rust 실행부 · rmcp 2.2 Streamable HTTP MCP 브리지 · Codex Git Worktree 격리
          </p>
        </div>
        <button
          type="button"
          onClick={() => void refreshPreflight()}
          disabled={loading}
          className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg border text-[12px] font-medium hover:bg-[var(--surface)] cursor-pointer whitespace-nowrap shrink-0"
          style={{ borderColor: 'var(--border-strong)', color: 'var(--fg)' }}
        >
          <RefreshCw size={13} className={loading ? 'animate-spin' : ''} />
          Preflight 새로고침
        </button>
      </div>

      {/* Sidecar Runtime Summary */}
      <div className="grid grid-cols-3 gap-3 text-[12px]">
        <div className="rounded-xl border p-3" style={{ background: 'var(--card)', borderColor: 'var(--border)' }}>
          <div className="text-[11px]" style={{ color: 'var(--muted)' }}>사이드카 상태</div>
          <div className="mt-1 font-medium num" style={{ color: health?.ok ? 'var(--ok)' : 'var(--warn)' }}>
            {health ? (health.ok ? `연결됨 (${health.mode})` : '오프라인') : '확인 중...'}
          </div>
        </div>
        <div className="rounded-xl border p-3" style={{ background: 'var(--card)', borderColor: 'var(--border)' }}>
          <div className="text-[11px]" style={{ color: 'var(--muted)' }}>제어 RPC · MCP 포트</div>
          <div className="mt-1 font-mono num" style={{ color: 'var(--fg)' }}>
            {health?.port ? `:${health.port}` : '—'} / {health?.bridgePort ? `:${health.bridgePort}` : '—'}
          </div>
        </div>
        <div className="rounded-xl border p-3" style={{ background: 'var(--card)', borderColor: 'var(--border)' }}>
          <div className="text-[11px]" style={{ color: 'var(--muted)' }}>활성 세션</div>
          <div className="mt-1 font-mono num" style={{ color: 'var(--fg)' }}>
            {health?.activeSessions ?? 0}개
          </div>
        </div>
      </div>

      {/* 3 Rust Orchestration Modes */}
      <section className="space-y-2.5">
        <div className="flex items-center justify-between">
          <h3 className="text-[13px] font-semibold">실행 모드 선택 (3개 스코프)</h3>
          <button
            type="button"
            onClick={() => launchModeInSplit(selectedMode)}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-[12px] font-medium text-white cursor-pointer whitespace-nowrap"
            style={{ background: 'var(--accent)' }}
          >
            <Play size={12} />
            분할 채팅 탭으로 열기
          </button>
        </div>
        <div className="grid grid-cols-1 md:grid-cols-3 gap-2.5">
          {MODE_META.map((m) => {
            const active = selectedMode === m.id;
            return (
              <button
                key={m.id}
                type="button"
                onClick={() => setSelectedMode(m.id)}
                className="text-left rounded-xl border p-3 transition-colors cursor-pointer"
                style={{
                  background: active ? 'var(--surface-active)' : 'var(--card)',
                  borderColor: active ? 'var(--accent)' : 'var(--border)',
                }}
              >
                <div className="flex items-center justify-between text-[11px]" style={{ color: 'var(--muted)' }}>
                  <span className="font-mono">{m.short}</span>
                  <span>{m.id}</span>
                </div>
                <div className="mt-1 text-[13px] font-semibold" style={{ color: 'var(--fg)' }}>
                  {m.label}
                </div>
                <div className="mt-1 text-[11.5px] leading-relaxed" style={{ color: 'var(--muted)' }}>
                  {m.desc}
                </div>
              </button>
            );
          })}
        </div>
      </section>

      {/* CLI Preflight Table */}
      <section className="space-y-2">
        <h3 className="text-[13px] font-semibold">로컬 CLI Preflight 진단</h3>
        <div className="rounded-xl border overflow-hidden" style={{ borderColor: 'var(--border)' }}>
          <table className="w-full text-left text-[12px] border-collapse">
            <thead>
              <tr style={{ background: 'var(--surface)', color: 'var(--muted)' }}>
                <th className="py-2 px-3 font-medium">CLI</th>
                <th className="py-2 px-3 font-medium">상태</th>
                <th className="py-2 px-3 font-medium">버전</th>
                <th className="py-2 px-3 font-medium">프로토콜</th>
                <th className="py-2 px-3 font-medium text-right">지연</th>
              </tr>
            </thead>
            <tbody>
              {statuses.length === 0 ? (
                <tr>
                  <td colSpan={5} className="py-4 px-3 text-center" style={{ color: 'var(--muted)' }}>
                    {loading ? 'CLI 바이너리를 탐색하는 중입니다...' : '진단 데이터가 없습니다. 새로고침을 눌러 주세요.'}
                  </td>
                </tr>
              ) : (
                statuses.map((s) => (
                  <tr key={s.id} className="border-t" style={{ borderColor: 'var(--border)' }}>
                    <td className="py-2 px-3 font-mono font-medium">{s.id}</td>
                    <td className="py-2 px-3">
                      <span
                        className="font-medium"
                        style={{
                          color:
                            s.health === 'healthy'
                              ? 'var(--ok)'
                              : s.health === 'missing'
                                ? 'var(--danger)'
                                : 'var(--warn)',
                        }}
                      >
                        {s.health === 'healthy' ? '정상' : s.health === 'missing' ? '누락' : s.health}
                      </span>
                    </td>
                    <td className="py-2 px-3 font-mono num" style={{ color: 'var(--fg-soft)' }}>
                      {s.version || '—'}
                    </td>
                    <td className="py-2 px-3" style={{ color: 'var(--muted)' }}>
                      {s.protocol}
                    </td>
                    <td className="py-2 px-3 text-right font-mono num" style={{ color: 'var(--muted)' }}>
                      {s.latencyMs != null ? `${s.latencyMs}ms` : '—'}
                    </td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </div>
      </section>

      {/* Live Worker Timeline & Diff Artifacts */}
      <section className="grid grid-cols-1 lg:grid-cols-2 gap-4">
        <div className="space-y-2">
          <h3 className="text-[13px] font-semibold">워커 위임 타임라인</h3>
          <div
            className="rounded-xl border p-3 space-y-2 min-h-[120px] max-h-60 overflow-y-auto scroll-thin"
            style={{ background: 'var(--card)', borderColor: 'var(--border)' }}
          >
            {allNotes.length === 0 ? (
              <div className="text-[12px]" style={{ color: 'var(--muted)' }}>
                아직 기록된 워커 이벤트가 없습니다. Rust Orchestrator 채팅 탭에서 작업을 시작해 보세요.
              </div>
            ) : (
              allNotes.map((n) => (
                <div key={n.id} className="text-[11.5px] flex items-baseline gap-2">
                  <span
                    className="font-mono shrink-0"
                    style={{ color: n.isError ? 'var(--danger)' : 'var(--accent)' }}
                  >
                    {n.source}/{n.stage}
                  </span>
                  <span style={{ color: 'var(--fg-soft)' }}>{n.detail}</span>
                </div>
              ))
            )}
          </div>
        </div>

        <div className="space-y-2">
          <h3 className="text-[13px] font-semibold">Worktree Diff 아티팩트</h3>
          <div
            className="rounded-xl border p-3 space-y-2 min-h-[120px] max-h-60 overflow-y-auto scroll-thin"
            style={{ background: 'var(--card)', borderColor: 'var(--border)' }}
          >
            {allDiffs.length === 0 ? (
              <div className="text-[12px]" style={{ color: 'var(--muted)' }}>
                워커가 생성한 unified diff가 여기 표시됩니다.
              </div>
            ) : (
              allDiffs.map((d) => (
                <div key={d.id} className="space-y-1">
                  <div className="flex items-center justify-between text-[11.5px] font-mono">
                    <span>{d.filePath}</span>
                    <span className="num" style={{ color: 'var(--ok)' }}>
                      +{d.additions} / -{d.deletions}
                    </span>
                  </div>
                  <pre
                    className="text-[10.5px] font-mono rounded p-2 overflow-x-auto"
                    style={{ background: 'var(--surface)', color: 'var(--fg-soft)' }}
                  >
                    {d.unifiedDiff}
                  </pre>
                </div>
              ))
            )}
          </div>
        </div>
      </section>
    </div>
  );
};
