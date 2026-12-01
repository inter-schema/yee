import { KERNEL_API_VERSION, type PluginManifest } from '../../kernel/shared/types';
import { ORCA_PLUGIN_ID } from './types';

export const AGENT_ORCA_RS_MANIFEST: PluginManifest = {
  id: ORCA_PLUGIN_ID,
  name: 'Rust Orchestrator (agy-orca-rs)',
  version: '1.0.0',
  apiVersion: KERNEL_API_VERSION,
  description:
    'Zero-Panic Rust 사이드카 오케스트레이터 — agy ACP, cmdc ACP, codex app-server(Git Worktree 격리)와 rmcp 2.2 로컬 MCP 브리지를 루프백 Bearer HTTP/SSE로 연동합니다.',
  layer: 'runtime-adapter',
  category: 'agent-adapter',
  icon: 'Cpu',
  impactClass: 'instant',
  defaultEnabled: true,
  entry: {
    host: 'builtin:agent-orca-rs/host',
    client: 'builtin:agent-orca-rs/client',
  },
  provides: ['agent-adapter:orca-rs', 'agent-adapter'],
  capabilities: ['fs:read', 'process:spawn'],
  configSchema: [
    {
      key: 'defaultMode',
      label: '기본 오케스트레이션 모드',
      description: '새 Rust Orchestrator 채팅 탭에서 기본 선택할 실행 모드입니다.',
      group: 'Rust 사이드카',
      type: 'enum',
      widget: 'segmented',
      defaultValue: 'agy-codex',
      options: [
        { value: 'command-code', label: 'Mode 1 (cmdc)' },
        { value: 'agy-cmd', label: 'Mode 3-1 (agy+cmdc)' },
        { value: 'agy-codex', label: 'Mode 4 (agy+codex)' },
      ],
      keywords: ['orca', 'rust', 'sidecar', 'codex', 'cmdc', 'agy'],
    },
    {
      key: 'autoWorktree',
      label: 'Codex Git Worktree 격리',
      description: 'Mode 4에서 Codex 워커를 .worktrees/codex-wt-* 격리 브랜치에서 실행합니다.',
      group: 'Rust 사이드카',
      type: 'boolean',
      widget: 'toggle',
      defaultValue: true,
      keywords: ['worktree', 'git', 'codex', '격리'],
    },
    {
      key: 'sidecarBinaryPath',
      label: '사이드카 바이너리 경로 (선택)',
      description: '비워두면 crates/sidecar/target 또는 앱 리소스 경로에서 자동 탐색합니다.',
      group: 'Rust 사이드카',
      type: 'string',
      widget: 'text',
      defaultValue: '',
      placeholder: '자동 탐색 (crates/sidecar/target/release/agy-orchestrator-sidecar)',
      keywords: ['binary', 'path', 'sidecar', 'rust'],
    },
  ],
  contributes: {
    slots: ['pane.type', 'pane.widget', 'titlebar.actions', 'settings.section'],
  },
};
