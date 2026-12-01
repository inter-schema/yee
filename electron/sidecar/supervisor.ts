import { spawn, type ChildProcess } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import {
  formatOrcaError,
  parseSidecarHandshakeLine,
  parseSseFrames,
  type JsonRpcResponse,
  type OrcaApprovalDecision,
  type OrcaCliStatus,
  type OrcaCreateSessionInput,
  type OrcaSendPromptOptions,
  type OrcaSessionInfo,
  type OrcaSidecarHealth,
  type OrcaStreamEvent,
  type SidecarHandshake,
} from '../../src/shared/orcaProtocol';

export interface SidecarSupervisorOptions {
  readonly appRoot?: string;
  readonly binaryPath?: string;
  readonly onEvent?: (event: OrcaStreamEvent) => void;
  readonly onStderr?: (line: string) => void;
}

const BINARY_NAME = process.platform === 'win32'
  ? 'agy-orchestrator-sidecar.exe'
  : 'agy-orchestrator-sidecar';

export function resolveSidecarBinaryPath(explicitPath?: string, appRoot?: string): string | null {
  const candidates: string[] = [];
  if (explicitPath?.trim()) candidates.push(explicitPath.trim());
  if (process.env.ORCA_SIDECAR_BIN?.trim()) candidates.push(process.env.ORCA_SIDECAR_BIN.trim());

  const resourcesPath = (process as NodeJS.Process & { resourcesPath?: string }).resourcesPath;
  if (resourcesPath) {
    candidates.push(path.join(resourcesPath, 'sidecar', BINARY_NAME));
    candidates.push(path.join(resourcesPath, BINARY_NAME));
  }

  const root = appRoot || process.cwd();
  candidates.push(path.join(root, 'crates', 'sidecar', 'target', 'release', BINARY_NAME));
  candidates.push(path.join(root, 'crates', 'sidecar', 'target', 'debug', BINARY_NAME));

  for (const candidate of candidates) {
    try {
      if (fs.existsSync(candidate) && fs.statSync(candidate).isFile()) {
        return candidate;
      }
    } catch {
      // skip inaccessible candidate
    }
  }
  return null;
}

/**
 * Manages the lifecycle of the local Rust sidecar process (`agy-orchestrator-sidecar`):
 * - Spawns with `shell: false`, `windowsHide: true`, `--port 0`
 * - Reads stdout line 1 JSON handshake (`{ port, token, bridgePort, version }`)
 * - Authenticates every loopback HTTP JSON-RPC & SSE request via `Authorization: Bearer <token>`
 * - Shuts down cleanly and kills only the tracked child PID on dispose
 */
export class SidecarSupervisor {
  private readonly options: SidecarSupervisorOptions;
  private child: ChildProcess | null = null;
  private handshake: SidecarHandshake | null = null;
  private startingPromise: Promise<SidecarHandshake> | null = null;
  private sseReq: http.ClientRequest | null = null;
  private sseReconnectTimer: NodeJS.Timeout | null = null;
  private rpcSeq = 0;
  private disposed = false;

  constructor(options: SidecarSupervisorOptions = {}) {
    this.options = options;
  }

  getHandshake(): SidecarHandshake | null {
    return this.handshake;
  }

  async ensureStarted(): Promise<SidecarHandshake> {
    if (this.disposed) {
      throw new Error('SidecarSupervisor has already been disposed');
    }
    if (this.handshake && this.child && this.child.exitCode === null) {
      return this.handshake;
    }
    if (this.startingPromise) {
      return this.startingPromise;
    }
    this.startingPromise = this.spawnAndHandshake().finally(() => {
      this.startingPromise = null;
    });
    return this.startingPromise;
  }

  private spawnAndHandshake(): Promise<SidecarHandshake> {
    const binPath = resolveSidecarBinaryPath(this.options.binaryPath, this.options.appRoot);
    if (!binPath) {
      return Promise.reject(
        new Error(
          `Rust 사이드카 바이너리(${BINARY_NAME})를 찾을 수 없습니다. ` +
            '`cargo build --manifest-path crates/sidecar/Cargo.toml` 실행 후 다시 시도하세요.',
        ),
      );
    }

    return new Promise<SidecarHandshake>((resolve, reject) => {
      const child = spawn(binPath, ['--port', '0'], {
        shell: false,
        windowsHide: true,
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      this.child = child;

      let stdoutBuf = '';
      let stderrTail = '';
      let settled = false;

      const timer = setTimeout(() => {
        if (!settled) {
          settled = true;
          this.killTrackedChild();
          reject(new Error(`Rust 사이드카 핸드셰이크 시간 초과 (10초). stderr: ${stderrTail.slice(-300)}`));
        }
      }, 10_000);

      child.stdout?.on('data', (chunk: Buffer) => {
        if (settled) return;
        stdoutBuf += chunk.toString('utf8');
        const newlineIdx = stdoutBuf.indexOf('\n');
        if (newlineIdx === -1) return;
        const firstLine = stdoutBuf.slice(0, newlineIdx);
        const hs = parseSidecarHandshakeLine(firstLine);
        if (!hs) {
          settled = true;
          clearTimeout(timer);
          this.killTrackedChild();
          reject(new Error(`잘못된 사이드카 핸드셰이크 응답: ${firstLine}`));
          return;
        }
        settled = true;
        clearTimeout(timer);
        this.handshake = hs;
        this.connectSse(hs);
        resolve(hs);
      });

      child.stderr?.on('data', (chunk: Buffer) => {
        const text = chunk.toString('utf8');
        stderrTail = (stderrTail + text).slice(-2000);
        this.options.onStderr?.(text);
      });

      child.on('error', (err) => {
        if (!settled) {
          settled = true;
          clearTimeout(timer);
          reject(new Error(`Rust 사이드카 실행 실패: ${err.message}`));
        }
      });

      child.on('exit', (code) => {
        this.handshake = null;
        this.child = null;
        this.closeSse();
        if (!settled) {
          settled = true;
          clearTimeout(timer);
          reject(
            new Error(
              `Rust 사이드카가 핸드셰이크 전 종료됨 (exit ${code ?? 'signal'}): ${stderrTail.slice(-300)}`,
            ),
          );
        }
      });
    });
  }

  private connectSse(hs: SidecarHandshake): void {
    this.closeSse();
    if (this.disposed) return;

    const req = http.request(
      {
        host: '127.0.0.1',
        port: hs.port,
        path: '/events',
        method: 'GET',
        headers: {
          Authorization: `Bearer ${hs.token}`,
          Accept: 'text/event-stream',
        },
      },
      (res) => {
        if (res.statusCode !== 200) {
          res.resume();
          return;
        }
        let buffer = '';
        res.setEncoding('utf8');
        res.on('data', (chunk: string) => {
          buffer += chunk;
          const { frames, rest } = parseSseFrames(buffer);
          buffer = rest;
          for (const frame of frames) {
            try {
              const parsed = JSON.parse(frame) as OrcaStreamEvent;
              this.options.onEvent?.(parsed);
            } catch {
              // ignore malformed SSE event frame
            }
          }
        });
        res.on('end', () => {
          if (!this.disposed && this.handshake) {
            this.scheduleSseReconnect(hs);
          }
        });
      },
    );

    req.on('error', () => {
      if (!this.disposed && this.handshake) {
        this.scheduleSseReconnect(hs);
      }
    });
    req.end();
    this.sseReq = req;
  }

  private scheduleSseReconnect(hs: SidecarHandshake): void {
    if (this.sseReconnectTimer || this.disposed) return;
    this.sseReconnectTimer = setTimeout(() => {
      this.sseReconnectTimer = null;
      if (!this.disposed && this.handshake?.port === hs.port) {
        this.connectSse(hs);
      }
    }, 1000);
  }

  private closeSse(): void {
    if (this.sseReconnectTimer) {
      clearTimeout(this.sseReconnectTimer);
      this.sseReconnectTimer = null;
    }
    if (this.sseReq) {
      try {
        this.sseReq.destroy();
      } catch {
        // ignore
      }
      this.sseReq = null;
    }
  }

  async callRpc<T>(method: string, params: Record<string, unknown> = {}): Promise<T> {
    const hs = await this.ensureStarted();
    const id = ++this.rpcSeq;
    const payload = JSON.stringify({ jsonrpc: '2.0', id, method, params });

    return new Promise<T>((resolve, reject) => {
      const req = http.request(
        {
          host: '127.0.0.1',
          port: hs.port,
          path: '/rpc',
          method: 'POST',
          headers: {
            Authorization: `Bearer ${hs.token}`,
            'Content-Type': 'application/json',
            'Content-Length': Buffer.byteLength(payload),
          },
          timeout: 30_000,
        },
        (res) => {
          let raw = '';
          res.setEncoding('utf8');
          res.on('data', (chunk: string) => {
            raw += chunk;
          });
          res.on('end', () => {
            if (res.statusCode === 401) {
              reject(new Error('Rust 사이드카 인증 실패 (Bearer 토큰 불일치)'));
              return;
            }
            try {
              const parsed = JSON.parse(raw) as JsonRpcResponse<T>;
              if (parsed.error) {
                reject(new Error(formatOrcaError(parsed.error)));
                return;
              }
              resolve(parsed.result as T);
            } catch (err) {
              reject(
                new Error(
                  `사이드카 응답 파싱 오류 (${res.statusCode ?? 0}): ${err instanceof Error ? err.message : String(err)}`,
                ),
              );
            }
          });
        },
      );

      req.on('timeout', () => {
        req.destroy(new Error(`RPC ${method} timed out`));
      });
      req.on('error', (err) => {
        reject(new Error(`사이드카 RPC(${method}) 연결 실패: ${err.message}`));
      });
      req.write(payload);
      req.end();
    });
  }

  async getHealth(): Promise<OrcaSidecarHealth> {
    try {
      const hs = await this.ensureStarted();
      const status = await this.callRpc<{ bridgePort: number; sessions: OrcaSessionInfo[] }>(
        'session.status',
      );
      return {
        ok: true,
        mode: 'sidecar',
        port: hs.port,
        bridgePort: status.bridgePort,
        version: hs.version,
        activeSessions: status.sessions.length,
      };
    } catch (err) {
      return {
        ok: false,
        mode: 'sidecar',
        port: null,
        bridgePort: null,
        version: '0.1.0',
        activeSessions: 0,
        error: formatOrcaError(err),
      };
    }
  }

  runPreflight(): Promise<OrcaCliStatus[]> {
    return this.callRpc<OrcaCliStatus[]>('preflight.run');
  }

  createSession(input: OrcaCreateSessionInput): Promise<OrcaSessionInfo> {
    return this.callRpc<OrcaSessionInfo>('session.create', { ...input });
  }

  closeSession(sessionId: string): Promise<{ ok: boolean }> {
    return this.callRpc<{ ok: boolean }>('session.close', { sessionId });
  }

  sendPrompt(
    sessionId: string,
    prompt: string,
    options: OrcaSendPromptOptions,
  ): Promise<{ ok: boolean; turnId: string }> {
    return this.callRpc<{ ok: boolean; turnId: string }>('prompt.send', {
      sessionId,
      prompt,
      options,
    });
  }

  steerWorker(workerId: string, instruction: string): Promise<{ ok: boolean }> {
    return this.callRpc<{ ok: boolean }>('worker.steer', { workerId, instruction });
  }

  cancelTurn(targetId: string): Promise<{ ok: boolean }> {
    return this.callRpc<{ ok: boolean }>('turn.cancel', { targetId });
  }

  resolveApproval(
    approvalId: string,
    decision: OrcaApprovalDecision,
  ): Promise<{ ok: boolean }> {
    return this.callRpc<{ ok: boolean }>('approval.resolve', { approvalId, decision });
  }

  private killTrackedChild(): void {
    const child = this.child;
    this.child = null;
    this.handshake = null;
    if (child && child.exitCode === null) {
      try {
        child.kill('SIGTERM');
      } catch {
        // ignore if already exited
      }
    }
  }

  async dispose(): Promise<void> {
    if (this.disposed) return;
    this.disposed = true;
    this.closeSse();
    if (this.handshake && this.child && this.child.exitCode === null) {
      try {
        await Promise.race([
          this.callRpc('shutdown'),
          new Promise((r) => setTimeout(r, 1000)),
        ]);
      } catch {
        // fallback to direct kill of tracked PID
      }
    }
    this.killTrackedChild();
  }
}
