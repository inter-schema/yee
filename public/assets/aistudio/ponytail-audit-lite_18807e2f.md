# Ponytail audit (lite) — agy-orca-rs

What this repo does: It is a desktop app (Electron + Vite + TypeScript) that runs several AI coding agents at once — agy, Command Code, and Codex — and lets them work in separate tabs. A small Rust program (the "sidecar") starts and talks to those agents, and the app shows their work, asks the user before risky actions, and shows token use. Load assumed: one person running the app on their own computer. That is the only load judged here.

Checked by reading code only. The repo's own 9/9 local check was not re-run. Source files counted: 277, excluding `node_modules/`, `target/`, `dist/`, `dist-electron/`.

## Must fix

1. **The agent can read any file on the computer** (`crates/sidecar/src/engines/acp_client.rs:244`)
   - **What this is:** When an agent asks to read a file, the sidecar reads it and sends the text back. This is the `fs/read_text_file` handler.
   - **Problem:** The handler takes any path the agent sends and reads it, with no check that the path is inside the workspace. The same file also tells the agent it cannot read files (`readTextFile: false`), but the handler answers anyway. An agent that is tricked by text in a file or a prompt can ask for `~/.ssh/id_rsa` or a config file with API keys and get the contents. The same code exists in the second Rust copy (`src-tauri/src/engines/acp_client.rs:244`).
   - **Fix:** Reject every path that is not inside the session workspace, after resolving symlinks. Return an error for anything else. One check in one shared function.
   - **If we skip it:** Any text that steers the agent can turn into reading secrets off the disk.

2. **Turbo, strict, and plan modes do nothing in the Rust sidecar** (`crates/sidecar/src/engines/mod.rs:66`)
   - **What this is:** The app lets the user pick a mode: turbo (allow everything), plan or strict (read-only). The mode is stored on the session and passed to the sidecar.
   - **Problem:** Nothing in the sidecar reads the mode. The function that would auto-approve (`auto_approves`) is never called anywhere. The Codex path always uses approval policy `on-request`. The agy and Command Code agents are started with no mode flags at all, so they run with full write access to the workspace in every mode. Turbo still shows an approval card for every action, and plan/strict still lets the agent write if the user clicks Allow once by mistake.
   - **Fix:** Either enforce the mode in the sidecar (refuse write tool calls in read-only modes, auto-answer approvals only in turbo), or remove the mode picker from the orca path. Do not leave a safety control that is only a label.
   - **If we skip it:** Users will trust "read-only" and "turbo" labels that the code does not honor.

3. **The preflight "signature" check accepts any `cmd`, and version checks have no timeout** (`crates/sidecar/src/process/preflight.rs:277`, `:224`)
   - **What this is:** Before starting, the sidecar checks that the agent programs exist by running `<program> --version`. For Command Code it also tries a plain `cmd` on PATH as a fallback.
   - **Problem:** The fallback "signature" check runs `cmd /c echo probe_marker` and passes if the output contains `probe_marker`. Any program named `cmd` does that, so the check proves nothing. The code comment admits this. Also, the `timeout_ms` argument is never used: `.output().await` waits forever, so a hung binary hangs the preflight check.
   - **Fix:** Check the real version output for the Command Code signature string, and wrap each probe in `tokio::time::timeout`. Delete the fallback if no real signature exists.
   - **If we skip it:** A wrong or hostile program named `cmd` earlier in PATH gets started as an agent with workspace access, and a hung binary freezes startup checks.

4. **Codex worktrees are never deleted** (`crates/sidecar/src/process/worktree.rs:124`)
   - **What this is:** Each Codex worker session gets its own Git worktree under `.worktrees/codex/wt-<id>` in the user's repo.
   - **Problem:** `remove_worktree()` has no callers anywhere in the repo, and neither does `diff_worktree()`. Every session leaves a full copy of the repo and a branch behind, forever.
   - **Fix:** Call `remove_worktree()` when a session closes, and delete `diff_worktree()` if the diff really comes from agent messages instead (see finding 9).
   - **If we skip it:** Ten sessions leave ten stale worktrees and branches. On a big repo that is gigabytes of disk, and old worktrees can be mistaken for live work.

## Should fix

5. **A hung agent hangs the turn forever** (`crates/sidecar/src/engines/jsonrpc.rs:228`)
   - **What this is:** The sidecar sends a request to an agent and waits for the reply.
   - **Problem:** `request()` waits on the reply channel with no timeout. If the agent stops answering mid-turn, the turn never ends. Cancel sends a notification but does not free the waiting task, so after a cancel the turn can still finish later and emit a second "turn completed" event.
   - **Fix:** Give `request()` a timeout (the worker path already uses 15 minutes) and drop the pending request on cancel.
   - **If we skip it:** One stuck agent freezes that tab with no way out except restarting the app.

6. **Missed events are dropped silently, so an approval can vanish** (`crates/sidecar/src/server.rs:322`, `crates/sidecar/src/state.rs:163`)
   - **What this is:** The sidecar sends live updates (text, approvals, turn end) over a stream, using a channel that holds 512 events.
   - **Problem:** When the channel overflows, the code only logs a warning and drops events. There is no resync when the app reconnects. If the dropped event is an approval request, the agent waits forever for an answer the user never sees.
   - **Fix:** Send the current state (pending approvals, turn state) when a client reconnects, or make the approval wait fail loudly instead of hanging.
   - **If we skip it:** Long agent replies can silently eat the approval card, and the turn looks stuck for no visible reason.

7. **Token and cost display is always zero for orca sessions** (`crates/sidecar/src/state.rs:733`)
   - **What this is:** After each turn the sidecar sends a usage update that the token bar shows.
   - **Problem:** `emit_usage()` fills every number with 0: 0 tokens, 0 dollars, 0 percent. The frontend does show these numbers (`src/shared/orcaProtocol.ts:529`), so the orca token bar always reads zero, even after a long turn.
   - **Fix:** Fill the numbers from real agent usage, or stop sending usage updates for orca and hide the bar there.
   - **If we skip it:** The headline token bar lies for every orca session.

8. **A corrupt plugin config file wipes all plugin settings** (`electron/kernel/configStore.ts:327`)
   - **What this is:** Plugin settings live in `~/.gemini/antigravity/agy-desk-plugins.json`.
   - **Problem:** If that file cannot be parsed, the loader warns, builds an empty document, and then saves the empty document over the file. All settings are gone, with no backup copy kept anywhere.
   - **Fix:** On a bad file, keep the broken file as `agy-desk-plugins.json.broken` and start from defaults without overwriting it until the next real change.
   - **If we skip it:** One bad write or bad edit erases every plugin setting with no way back.

9. **Diffs always claim to start at line 1** (`crates/sidecar/src/engines/acp_client.rs:449`)
   - **What this is:** When an agent edits a file, the sidecar builds a unified diff to show the change.
   - **Problem:** The diff header is always `@@ -1,N +1,M @@`, no matter where in the file the edit is. The line counts are right but the position is wrong.
   - **Fix:** Use the real `git diff` output (see finding 4) or drop the fake header and show old/new text without pretending it is a patch.
   - **If we skip it:** A user who copies the diff or applies it with `git apply` patches the wrong lines.

10. **Two copies of the same Rust engine, already drifting apart** (`src-tauri/src/` vs `crates/sidecar/src/`)
    - **What this is:** The Rust engine exists twice: once for Tauri (`src-tauri`, ~3,244 lines) and once for the Electron sidecar (`crates/sidecar`, ~3,869 lines).
    - **Problem:** The engine files are byte-identical (0 diff lines in `acp_client.rs`, `jsonrpc.rs`, `approvals.rs`, `codex_broker.rs`, `preflight.rs`, `worktree.rs`), but the wiring files have already drifted: `state.rs` differs by 688 lines, `protocol.rs` by 151. Every fix, including findings 1–6 above, must be made twice, and one copy will be forgotten.
    - **Fix:** Pick one host (Electron is the one the build scripts and `check-local.sh` use) and delete the other copy, or move the shared engine into one crate both hosts use.
    - **If we skip it:** The next security fix lands in one copy and the shipped copy stays vulnerable.

11. **Dead UI: `legacy-tauri-ui/` is 17 files nobody uses** (`legacy-tauri-ui/`, `tsconfig.json:19`)
    - **What this is:** An older Tauri UI: 17 files, 2,030 lines, with its own tests.
    - **Problem:** Nothing imports it. The TypeScript config excludes it from checks, so it is not even type-checked. It is dead weight that still gets read, searched, and confused with the real UI.
    - **Fix:** Delete the folder.
    - **If we skip it:** Every future search and review trips over a second, stale UI.

12. **The dev server listens on the whole network** (`vite.config.ts:11`, `package.json:7`)
    - **What this is:** `npm run dev` starts Vite with `host: "0.0.0.0"` and `allowedHosts: true`.
    - **Problem:** The dev server, with the app and its hot-reload channel, is reachable from any device on the same network, and host-header checks are off. This is dev-only, not the shipped app, but `npm run dev` is the documented way to run it.
    - **Fix:** Use `host: "127.0.0.1"` and drop `allowedHosts: true`.
    - **If we skip it:** Anyone on the same Wi-Fi can load the dev app.

13. **The EOF-recovery test tests a fake, not real recovery** (`crates/sidecar/src/engines/acp_pool.rs:1`, `crates/sidecar/tests/ut_03_acp_eof_recovery.rs:10`)
    - **What this is:** `AcpPool` is a pool of agent processes with crash recovery, and `ut_03` is its test.
    - **Problem:** The pool is only used by its own test. Its `connect_acp` does not start a process at all — it returns a random session id. So the test proves a map insert and delete, not that a crashed agent is detected or restarted. The real crash path (`fail_pending` in `jsonrpc.rs`) only fails requests that are already waiting; if the agent dies while idle, nothing is reported until the next prompt.
    - **Fix:** Delete `AcpPool` and the stub, and add a test that kills a real spawned child while idle and checks that an error event is emitted.
    - **If we skip it:** The test suite claims crash recovery works, but the real idle-crash case is untested and silent.

## Nice to have

14. **The README is the wrong template** (`README.md:1`)
    - **What this is:** The README says to set `GEMINI_API_KEY` and run `npm run dev`.
    - **Problem:** This repo has no Gemini API key step and its real check is `scripts/check-local.sh`. A new person follows the README and ends up in the wrong setup.
    - **Fix:** Replace it with two lines: what the app is, and `bash scripts/check-local.sh`.
    - **If we skip it:** Every new contributor wastes time on setup that does not apply.

15. **The sidecar reads RPC bodies with no size limit** (`crates/sidecar/src/server.rs:381`)
    - **What this is:** `handle_rpc` collects the whole request body before parsing it.
    - **Problem:** There is no maximum size. A huge `prompt.send` body is held in memory in full. The endpoint is local-only and token-checked, so this needs a malicious local caller, but a runaway client can still grow the sidecar's memory without bound.
    - **Fix:** Reject bodies over a fixed limit (for example 10 MB) with 413.
    - **If we skip it:** A buggy or hostile local client can bloat the sidecar's memory.

Verdict: Fix 1 first (agent file reads), then 2 and 3 — the safety controls do not do what they say. The rest is real but not urgent.

Lean: -~5,500 lines, -0 dependencies possible. (`legacy-tauri-ui/` 2,030 lines, `AcpPool` 232 lines in both Rust copies, one Rust backend copy ~3,244 lines once a single host is picked.)

Not checked: the three non-orca agent bridges in full (only their defaults and turbo handling were skimmed); plugin-studio and local plugin execution in depth; the app-updater end-to-end (apply path read, not run); bundled-plugins internals (`token-band`, `korean-pack`); Windows-only Job Object behavior (this audit ran on Linux); the Tauri host runtime; the 6 Node and 14 Rust tests beyond reading `ut_03`; performance profiling (no benchmarks run). No code was changed.
