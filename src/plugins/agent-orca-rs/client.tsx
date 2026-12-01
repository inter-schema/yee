import React from 'react';
import { Cpu } from 'lucide-react';
import {
  PANE_WIDGET_ANCHORS,
  useLayoutStore,
  type ClientPluginModule,
  type DeskClientContext,
  type PaneComponentProps,
} from '../../kernel/client';
import type { ClientAgentAdapterDescriptor } from '../../shared/agentProtocol';
import { modelSlugToOrcaMode } from '../../shared/orcaProtocol';
import type { ChatTabState } from '../pane-chat/chatStore';
import { AGENT_ORCA_RS_MANIFEST } from './manifest';
import { useOrcaStore } from './orcaStore';
import { OrcaChatOverlayStrip, OrcaControlPaneView } from './OrcaWorkspacePane';
import {
  FALLBACK_ORCA_MODELS,
  ORCA_BUS,
  ORCA_PLUGIN_ID,
  ORCA_RPC,
  type OrcaPluginConfig,
  type OrcaPreflightResult,
  type OrcaStreamBusPayload,
} from './types';

export const ORCA_PANE_TYPE = 'orca-control' as const;

export const agentOrcaRsClientPlugin: ClientPluginModule<OrcaPluginConfig> = {
  activate(ctx: DeskClientContext<OrcaPluginConfig>) {
    const descriptor: ClientAgentAdapterDescriptor = {
      id: ORCA_PLUGIN_ID,
      shortLabel: 'Orca-RS',
      displayName: 'Rust Orchestrator (agy-orca-rs)',
      accentColor: '#f97316',
      rpcPrefix: ORCA_PLUGIN_ID,
      busEventTopic: ORCA_BUS.EVENT,
      busQuotaTopic: ORCA_BUS.QUOTA_UPDATED,
      capabilities: {
        quota: false,
        runtimeAssets: false,
        sessionHistory: true,
        interactiveApproval: true,
        userQuestions: false,
        steering: true,
      },
      fallbackModels: FALLBACK_ORCA_MODELS,
    };

    ctx.services.provide('agent-adapter:orca-rs', descriptor);
    ctx.services.provide('agent-adapter', descriptor);

    // Subscribe to raw Rust sidecar StreamEvents for Worker/Approval/Diff/Error panels
    ctx.scope.onDispose(
      ctx.bus.subscribe<OrcaStreamBusPayload>(ORCA_BUS.STREAM_EVENT, (env) => {
        if (env.payload?.tabSessionId && env.payload?.event) {
          useOrcaStore.getState().ingestStreamEvent(env.payload.tabSessionId, env.payload.event);
        }
      }),
      'agent-orca-rs:stream-sub',
    );

    // Initial background preflight fetch (no prompt auto-send)
    void ctx.rpc
      .invoke<OrcaPreflightResult>(ORCA_RPC.PREFLIGHT_RUN)
      .then((res) => {
        if (res) {
          useOrcaStore.getState().setPreflightResult(res.health, res.statuses);
        }
      })
      .catch(() => undefined);

    const openOrcaControlPane = () => {
      const layout = useLayoutStore.getState();
      const targetGroupId = layout.focusedGroupId || Object.keys(layout.groups)[0];
      if (!targetGroupId) return;
      const existing = Object.values(layout.groups)
        .flatMap((g) => g.tabs.map((t) => ({ groupId: g.id, tab: t })))
        .find((item) => item.tab.paneType === ORCA_PANE_TYPE);
      if (existing) {
        ctx.workspace.focusTab(existing.groupId, existing.tab.id);
        return;
      }
      ctx.workspace.openTab(ORCA_PANE_TYPE, {}, { groupId: targetGroupId });
    };

    // 1. Register split-able Rust Orchestrator Control & Preflight pane
    ctx.panes.registerType({
      type: ORCA_PANE_TYPE,
      ownerPluginId: ORCA_PLUGIN_ID,
      label: 'Rust Orchestrator',
      icon: Cpu,
      accentColor: '#f97316',
      showInLauncher: true,
      showInOmnibox: true,
      order: 12,
      description: 'agy-orca-rs Rust 사이드카 Preflight · 3모드 위임 · Worktree Diff 제어 패널',
      Component: (props: PaneComponentProps) => <OrcaControlPaneView {...props} ctx={ctx} />,
      createDefaultState: () => ({
        title: 'Rust Orchestrator',
        state: {},
      }),
    });

    // 2. Register compact Worker / Approval / Live Steer strip above chat composer when adapter === agent-orca-rs
    ctx.slots.register('pane.widget', {
      id: 'agent-orca-rs:chat-strip',
      targetPaneType: 'chat',
      anchor: PANE_WIDGET_ANCHORS.CHAT_ABOVE_COMPOSER,
      order: 15,
      Component: ({ tab }) => {
        const chatState = tab?.state as ChatTabState | undefined;
        if (!chatState || chatState.adapterId !== ORCA_PLUGIN_ID) return null;
        return (
          <OrcaChatOverlayStrip
            ctx={ctx}
            tabSessionId={chatState.sessionId}
            activeMode={modelSlugToOrcaMode(chatState.model)}
            cwd={chatState.cwd}
          />
        );
      },
    });

    // 3. Register subtle titlebar action button to open Rust Orchestrator Control Pane
    ctx.slots.register('titlebar.actions', {
      id: 'agent-orca-rs:titlebar-control',
      zone: 'right',
      order: 18,
      Component: () => {
        const health = useOrcaStore((s) => s.health);
        return (
          <button
            type="button"
            onClick={openOrcaControlPane}
            className="inline-flex items-center gap-1.5 px-2 py-1 rounded-lg text-[11.5px] font-medium hover:bg-[var(--surface)] cursor-pointer transition-colors whitespace-nowrap shrink-0"
            style={{ color: 'var(--fg-soft)' }}
            title="Rust Orchestrator (agy-orca-rs) 제어 및 Preflight 패널 열기"
            data-testid="orca-titlebar-btn"
          >
            <Cpu size={13} style={{ color: health?.ok ? 'var(--accent)' : 'var(--muted)' }} />
            <span>Orca-RS</span>
          </button>
        );
      },
    });

    // 4. Command Palette integration
    ctx.commands.register({
      id: 'agent-orca-rs.open-control',
      title: 'Rust Orchestrator (agy-orca-rs) 패널 열기',
      run: openOrcaControlPane,
    });

    // 5. Settings section (declarative schema rendered by SettingsModal)
    ctx.slots.register('settings.section', {
      id: 'agent-orca-rs:settings',
      group: '에이전트',
      title: 'Rust Orchestrator (agy-orca-rs)',
      description: 'Rust 사이드카 실행 모드, Worktree 격리 및 바이너리 경로 설정',
      icon: Cpu,
      order: 35,
      schema: AGENT_ORCA_RS_MANIFEST.configSchema ?? [],
    });
  },
};
