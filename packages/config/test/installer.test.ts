import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync, existsSync, chmodSync, symlinkSync } from "node:fs";
import { execFileSync, spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { repo } from "./helpers/config-sandbox.js";

// Behavioural checks of the installer's helpers. The functions between the `begin`/`end` markers in scripts/install.sh are
// extracted and run in bash against a temp directory, with `$MISE` a stub where a block runs mise; the rest of the installer
// (docker, apt) is not run.

const installPath = fileURLToPath(new URL("../../../scripts/install.sh", import.meta.url));
const src = readFileSync(installPath, "utf8");
const block = (name: string) => {
  const m = src.match(new RegExp(`# begin ${name}\\n([\\s\\S]*?)# end ${name}\\n`));
  assert.ok(m, `install.sh has a ${name} block`);
  return m![1]!;
};

/** Runs one block of install.sh in bash from `cwd` with `ROOT` set, `log`/`warn`/`die` printing, and `env`; returns the exit status and both streams. */
const runBlock = (name: string, call: string, o: { cwd: string; root?: string; env?: Record<string, string>; path?: string }) => {
  const r = spawnSync("/bin/bash", ["-c", `set -euo pipefail\nROOT="${o.root ?? o.cwd}"\ncd "${o.cwd}"\nlog(){ echo "LOG $*"; }\nwarn(){ echo "WARN $*" >&2; }\ndie(){ echo "DIE $*" >&2; exit 1; }\n${block(name)}\n${call}`], {
    encoding: "utf8", env: { PATH: o.path ?? process.env.PATH!, HOME: process.env.HOME ?? "/", ...o.env },
  });
  return { status: r.status, stdout: r.stdout, stderr: r.stderr };
};

/** A stub `mise` in a directory of its own: it appends `<cwd> <args>` to its calls file, then runs `body`. */
const stubMise = (body: string): { mise: string; calls: () => string } => {
  const bin = mkdtempSync(join(tmpdir(), "cohost-mise-"));
  const mise = join(bin, "mise");
  const calls = join(bin, "calls");
  writeFileSync(mise, `#!/bin/sh\necho "$(pwd) $*" >> "${calls}"\n${body}\n`);
  chmodSync(mise, 0o755);
  return { mise, calls: () => (existsSync(calls) ? readFileSync(calls, "utf8") : "") };
};

/** print_next_steps with `$MISE` a stub that fails when run: the text is printed from the script alone. */
const nextSteps = (extraEnv: Record<string, string> = {}) => {
  const root = mkdtempSync(join(tmpdir(), "cohost-next-"));
  const stub = stubMise("exit 3");
  const cwd = mkdtempSync(join(tmpdir(), "cohost-cwd-"));
  return { ...runBlock("next-steps", "print_next_steps", { cwd, root, env: { MISE: stub.mise, ...extraEnv } }), root, calls: stub.calls() };
};

// @spec DEPLOY-INST-008
test("next steps say open a new shell and run mise run app, the one command that operates cohost, and what its first run and Launch do", () => {
  const out = nextSteps();
  assert.equal(out.status, 0, out.stderr);
  assert.equal(out.calls, "", "the text is printed without running a task or reading the settings store");
  const o = out.stdout;
  assert.match(o, /new shell/i, "a new shell, so the mise activate line applies");
  assert.match(o, /^\s*2\. mise run app$/m);
  assert.ok(o.indexOf("new shell") < o.indexOf("mise run app"));
  assert.match(o, /mise run app is the one command that operates cohost/);
  assert.match(o, /window walks through first-run setup/);
  assert.match(o, /control token\s+and the recovery key are shown once/);
  assert.match(o, /password manager/);
  assert.match(o, /Launch: it pulls the images and the\s+models and starts the stack/);
  assert.match(o, /takes a long while the first time/);
  assert.match(o, /build log shows the progress/);
  assert.match(o, /mise run app --host <address> makes the dashboard reachable from another machine/);
  assert.match(o, /start output shows the\s+address it listens on/);
});

// @spec DEPLOY-INST-008
test("next steps name no other command that operates cohost, no URL, no docker compose command and no Compose variable", () => {
  const o = nextSteps().stdout;
  const named = [...o.matchAll(/mise (?:run|watch --restart) ([\w:<>-]+)/g)].map((m) => m[1]!);
  assert.deepEqual([...new Set(named)].toSorted(), ["app", "dev", "dev:<service>", "doctor"], "the app, and the developer's build-loop and doctor tasks (DEPLOY-INST-011)");
  assert.doesNotMatch(o, /https?:\/\/|localhost|:\d{4}\b/, "no URL and no port");
  assert.doesNotMatch(o, /docker compose\b|docker pull\b/, "no compose command to run by hand");
  assert.doesNotMatch(o, /COMPOSE_PROFILES|DASHBOARD_HOST|--profile\b|\.env\b/, "no variable or env file to edit");
  assert.doesNotMatch(o, /cohostctl|config:|infra:|secrets\.yaml|config\.yaml|DISCORD_TOKEN|DASHBOARD_PORT/i, "no removed command, file or variable");
  const steps = block("next-steps").split("\n").filter((l) => !l.trimStart().startsWith("#")).join("\n");
  assert.doesNotMatch(steps, /"\$MISE"|\bmktemp\b|\bnode\b|\b(sed|awk|source)\b/, "the block runs no task and reads no file");
});

// @spec DEPLOY-INST-011
test("the Docker-free dev loop starts the infrastructure units on the app's Services screen, with --advanced for redis and postgres, then mise run dev or one service's watch, and doctor checks the host", () => {
  const out = nextSteps().stdout;
  const page = readFileSync(fileURLToPath(new URL("../../../docs/advanced/dev-setup.md", import.meta.url)), "utf8");
  const infra = "redis postgres ollama tts stt";
  assert.ok(out.includes(infra), "the installer names the infrastructure units");
  assert.ok(page.includes("start `redis`, `postgres`, `ollama`, `tts` and `stt`") && page.includes("mise run app --advanced"), "the Developer setup page lists the same ones, started on the Services screen");
  assert.match(out, /mise run app --advanced\s+# then start the infrastructure units on the app's Services screen/);
  assert.match(out, /--advanced lets redis and postgres be started there/);
  assert.ok(out.indexOf("mise run app --advanced") < out.indexOf("mise run dev"));
  assert.match(out, /mise watch --restart dev:<service>/);
  assert.match(out, /mise run doctor/);
  assert.doesNotMatch(out, /infra:up|infra:down/);
});

const code = src.split("\n").filter((l) => !l.trimStart().startsWith("#")).join("\n");
const at = (s: string, from = code) => {
  const i = from.indexOf(s);
  assert.ok(i >= 0, `install.sh runs ${s}`);
  return i;
};
/** build_all with a stub mise that exits with `fail[task]` for a task named there and 0 otherwise. */
const buildAll = (fail: Record<string, number> = {}) => {
  const dir = mkdtempSync(join(tmpdir(), "cohost-build-"));
  const stub = stubMise(`case "$2" in ${Object.entries(fail).map(([t, n]) => `${t}) echo "${t} broke" >&2; exit ${n};;`).join(" ")} esac`);
  const r = runBlock("build", "build_all; echo AFTER", { cwd: dir, env: { MISE: stub.mise } });
  return { ...r, tasks: stub.calls().split("\n").filter(Boolean).map((l) => l.slice(dir.length + 1)) };
};

// @spec DEPLOY-INST-007
test("the installer runs mise run build and then mise run app:build, and stops with the failing task's status when either fails", () => {
  const ok = buildAll();
  assert.equal(ok.status, 0, ok.stderr);
  assert.deepEqual(ok.tasks, ["run build", "run app:build"]);
  assert.match(ok.stdout, /^AFTER$/m);
  const build = buildAll({ build: 7 });
  assert.equal(build.status, 7, "the build task's own status");
  assert.deepEqual(build.tasks, ["run build"], "the app is not built after a failed build");
  assert.match(build.stdout, /mise run build failed/);
  assert.match(build.stderr, /build broke/, "the task's own error is not swallowed");
  assert.doesNotMatch(build.stdout, /^AFTER$/m);
  const app = buildAll({ "app:build": 9 });
  assert.equal(app.status, 9, "the app build's own status");
  assert.deepEqual(app.tasks, ["run build", "run app:build"]);
  assert.match(app.stdout, /mise run app:build failed/);
  assert.doesNotMatch(app.stdout, /^AFTER$/m);
  // The build runs once the toolchains are installed, and the next steps come last.
  const call = code.search(/^build_all$/m);
  assert.ok(call > at('"$MISE" install --locked') && call < code.search(/^print_next_steps$/m));
});

// @spec DEPLOY-INST-012
test("the installer installs the workspace only through the build task's frozen install and stops on its failure", () => {
  assert.doesNotMatch(code, /\bpnpm\s+(install|i)\b/, "no pnpm install of its own, frozen or not");
  const toml = readFileSync(join(repo, "mise.toml"), "utf8");
  assert.match(toml, /\[tasks\.install\][\s\S]*?run = \["pnpm install --frozen-lockfile"/, "the install task is frozen");
  const failed = buildAll({ build: 1 });
  assert.equal(failed.status, 1);
  assert.match(failed.stdout, /never by a non-frozen install/);
});

/** The `mise run` tasks a line names, as a command (`"$MISE" run [-q] <task>`) or in text (`mise run <task>`). */
const tasksOn = (line: string): string[] => [...line.matchAll(/(?:"\$MISE"|\bmise) run (?:-q )?"?([\w:$-]+)/g)].map((m) => m[1]!);

// @spec DEPLOY-INST-020
test("install.sh takes no flag, holds no docker compose or docker pull command beyond the plugin check, and names no task that opens the settings store", () => {
  const lines = src.split("\n").map((text, i) => ({ text, n: i + 1 }));
  const isComment = (t: string) => t.trimStart().startsWith("#");
  // Every task the script runs or names: the two builds and the docs build, and in its text the app, the developer's dev loop
  // and doctor. Every other task of mise.toml that operates cohost opens the settings store.
  const allowed = new Set(["build", "app:build", "docs:build", "app", "dev", "doctor"]);
  for (const { text, n } of lines) {
    for (const task of tasksOn(text)) assert.ok(allowed.has(task), `scripts/install.sh:${n} names the task ${task}: ${text.trim()}`);
    if (isComment(text)) continue;
    assert.doesNotMatch(text, /\bdocker pull\b|\bdocker (?:image|images)\b/, `scripts/install.sh:${n} pulls an image: ${text.trim()}`);
    if (/\bdocker compose\b/.test(text)) assert.equal(text.trim(), 'docker compose version >/dev/null 2>&1 || die "docker compose plugin missing"', `scripts/install.sh:${n} runs a docker compose command: ${text.trim()}`);
    assert.doesNotMatch(text, /\bcohostctl\b|\bconfig:[a-z-]+|\binfra:(up|down)\b|packages\/(store|control)\/dist|data\/(store|projections|logs)\b/, `scripts/install.sh:${n} names a program or a path of the settings store or the stack: ${text.trim()}`);
    assert.doesNotMatch(text, /(?<!service )\bdocker (?:run|start|exec)\b|redis-cli|pg_isready|\/api\/tags|\bprobe\b/, `scripts/install.sh:${n} starts or probes something: ${text.trim()}`);
    assert.doesNotMatch(text, /\$@|\$#|--no-pull|\bgetopts\b|\bPULL\b/, `scripts/install.sh:${n} reads an argument: ${text.trim()}`);
  }
  assert.deepEqual([...new Set(code.split("\n").flatMap(tasksOn))].toSorted(), ["app", "app:build", "build", "dev", "docs:build", "doctor"], "the tasks the script runs or prints");
  const withoutRefusal = src.replace(block("leftover-env"), "").replace(/^# -+ leftover \.env .*$/m, "");
  assert.doesNotMatch(withoutRefusal, /COMPOSE_FILE|COMPOSE_PROFILES|\.env\b/, "the installer writes and names no env file or Compose variable, beyond refusing a leftover one");
  assert.doesNotMatch(code, /\bsed -i\b|\bmkdir -p data\b/, "no file is edited in place and no directory is made under data/");
  for (const gone of ["seed-files", "control-token"]) assert.doesNotMatch(src, new RegExp(`# begin ${gone}\\b`), `no ${gone} block`);
});

// @spec DEPLOY-INST-015
test("install.sh builds the docs after the workspace and the app, and a docs failure is a warning naming mise run docs:build", () => {
  const docs = at('"$MISE" run docs:build');
  assert.ok(code.search(/^build_all$/m) < docs, "after the builds");
  assert.ok(docs < code.search(/^print_next_steps$/m));
  const line = code.slice(docs).split("\n")[0]!;
  assert.match(line, /\|\|\s*warn\s+"mise run docs:build failed/, "a warning naming the command, not a stop");
  assert.doesNotMatch(line, /\bdie\b|\bexit\b/);
});

// @spec DEPLOY-INST-014
test("install.sh installs no C toolchain, no rustup and no Rust toolchain, and names no Rust or Zig version", () => {
  for (const re of [/build-essential/, /sh\.rustup\.rs|rustup-init|\brustup\b/, /\bgcc\b|\bclang\b|command -v cc\b/, /--default-toolchain/]) assert.doesNotMatch(code, re);
  assert.doesNotMatch(code, /\bzig\b|\bcargo\b/i, "Zig and Rust come from mise install");
  assert.match(code, /"\$MISE" install --locked/);
});

/** Runs the mise-setup block with a fake ~/.local/bin/mise printing `have` and a fake fetch script recording its arguments. */
function ensureMise(have: string | undefined, want = "2026.11.14") {
  const home = mkdtempSync(join(tmpdir(), "cohost-home-"));
  const root = mkdtempSync(join(tmpdir(), "cohost-root-"));
  mkdirSync(join(root, "scripts"));
  writeFileSync(join(root, "mise.toml"), `min_version = "${want}"\n[tools]\nnode = "26.13.1"\n`);
  writeFileSync(join(root, "scripts", "fetch-mise.sh"), `#!/bin/sh\necho "FETCH $*" >> "${root}/calls"\n`);
  chmodSync(join(root, "scripts", "fetch-mise.sh"), 0o755);
  if (have !== undefined) {
    mkdirSync(join(home, ".local", "bin"), { recursive: true });
    writeFileSync(join(home, ".local", "bin", "mise"), `#!/bin/sh\necho "${have} linux-x64 (2026-11-24)"\n`);
    chmodSync(join(home, ".local", "bin", "mise"), 0o755);
  }
  const r = runBlock("mise-setup", "ensure_mise", { cwd: root, env: { HOME: home } });
  let calls = "";
  try { calls = readFileSync(join(root, "calls"), "utf8"); } catch { /* none */ }
  return { ...r, calls, home };
}

// @spec DEPLOY-INST-004
test("the installer fetches the min_version release into ~/.local/bin/mise unless that release is already there", () => {
  const same = ensureMise("2026.11.14");
  assert.equal(same.status, 0, same.stderr);
  assert.equal(same.calls, "", "the pinned release is kept");
  for (const have of [undefined, "2026.1.1"]) {
    const r = ensureMise(have);
    assert.equal(r.status, 0, r.stderr);
    assert.equal(r.calls.trim(), `FETCH 2026.11.14 ${r.home}/.local/bin/mise`, `have ${have ?? "none"}`);
  }
});

// @spec DEPLOY-INST-004, DEPLOY-INST-009
test("every mise command runs ~/.local/bin/mise by its full path: trust, install --locked, then the shims first on the path before any build step", () => {
  assert.match(code, /^MISE="\$HOME\/\.local\/bin\/mise"$/m);
  // the messages log, warn and die print are text, not commands
  const commands = code.slice(0, code.indexOf("print_next_steps() {")).replace(/\b(log|warn|die)\s+"[^"]*"/g, '$1 ""');
  assert.doesNotMatch(commands, /(^\s*|&&\s*|\|\|\s*|;\s*|\$\(\s*)mise\s/m, "no bare mise from the path");
  const trust = at('"$MISE" trust "$ROOT/mise.toml"');
  const install = at('"$MISE" install --locked');
  const shims = at('eval "$("$MISE" activate bash --shims)"');
  assert.ok(trust < install && install < shims && shims < code.search(/^build_all$/m));
  // nothing before the shims runs node, pnpm or cargo
  assert.doesNotMatch(code.slice(0, shims), /(^|[\s;&|(])(node|pnpm|cargo|npm|npx)\s/m);
});

// @spec DEPLOY-INST-009
test("the installer neither compares nor replaces the host's own Node", () => {
  assert.doesNotMatch(code, /nodesource|process\.versions\.node|node_is_recent|engines\.node|"engines"/i);
  assert.doesNotMatch(code, /apt-get install[^\n]*\bnodejs\b/);
});

/** Runs the shell-activate block with the given $SHELL and rc file content in a fresh HOME. */
function activate(shell: string, rc?: { file: string; text: string }) {
  const home = mkdtempSync(join(tmpdir(), "cohost-rc-"));
  if (rc) writeFileSync(join(home, rc.file), rc.text);
  const r = runBlock("shell-activate", "activate_shell", { cwd: home, env: { HOME: home, SHELL: shell } });
  const read = (f: string) => (existsSync(join(home, f)) ? readFileSync(join(home, f), "utf8") : undefined);
  return { ...r, zshrc: read(".zshrc"), bashrc: read(".bashrc") };
}

// @spec DEPLOY-INST-016
test("the installer appends the mise activate line to the login shell's rc file once, and prints it for any other shell", () => {
  const zsh = activate("/usr/bin/zsh");
  assert.equal(zsh.status, 0, zsh.stderr);
  assert.match(zsh.zshrc ?? "", /^eval "\$\(~\/\.local\/bin\/mise activate zsh\)"$/m);
  assert.equal(zsh.bashrc, undefined);
  const bash = activate("/bin/bash", { file: ".bashrc", text: "alias ll='ls -l'\n" });
  assert.match(bash.bashrc ?? "", /^alias ll='ls -l'\n[\s\S]*^eval "\$\(~\/\.local\/bin\/mise activate bash\)"$/m, "appended, the file kept");
  const already = 'eval "$(mise activate bash)"\n';
  assert.equal(activate("/bin/bash", { file: ".bashrc", text: already }).bashrc, already, "an rc file that activates mise is left unchanged");
  const fish = activate("/usr/bin/fish");
  assert.equal(fish.status, 0);
  assert.equal(fish.zshrc, undefined);
  assert.equal(fish.bashrc, undefined, "no file edited");
  assert.match(fish.stdout, /eval "\$\(~\/\.local\/bin\/mise activate <shell>\)"/, "the line is printed");
});

// @spec DEPLOY-INST-008, DEPLOY-INST-016
test("next steps also give the line that activates mise in the current shell", () => {
  assert.match(nextSteps({ SHELL: "/usr/bin/zsh" }).stdout, /eval "\$\(~\/\.local\/bin\/mise activate zsh\)"/);
  assert.match(nextSteps({ SHELL: "/usr/bin/fish" }).stdout, /eval "\$\(~\/\.local\/bin\/mise activate <shell>\)"/);
});

// @spec DEPLOY-TOOL-004
test("the installer installs libatomic1 when the dynamic loader does not find libatomic.so.1, as it does curl and gnupg", () => {
  const line = code.split("\n").find((l) => l.includes("need_apt+=(libatomic1)"));
  assert.ok(line, "libatomic1 joins the apt list");
  assert.ok(line!.includes("libatomic\\.so\\.1") && line!.includes("ldcache"), "only when the loader lacks it");
  assert.ok(code.split("\n").some((l) => l.startsWith("ldcache()") && l.includes("ldconfig -p")), "ldcache lists the loader's cache");
});

// @spec DEPLOY-TOOL-004
test("the libatomic check survives pipefail with a long loader cache: found when listed first, missing when absent", () => {
  const line = code.split("\n").find((l) => l.includes("need_apt+=(libatomic1)"))!;
  // A cache far larger than a pipe buffer, so a reader that stops at the first match would end the listing with SIGPIPE.
  const filler = 'for i in $(seq 1 50000); do printf "\\tlibfiller%s.so.1 (libc6,x86-64) => /lib/x86_64-linux-gnu/libfiller%s.so.1\\n" "$i" "$i"; done';
  const check = (cache: string) =>
    spawnSync("bash", ["-c", `set -euo pipefail\nneed_apt=()\nldcache() { ${cache}; }\n${line}\necho "need=\${need_apt[*]:-}"`], { encoding: "utf8" });
  const found = check(`printf "\\tlibatomic.so.1 (libc6,x86-64) => /lib/x86_64-linux-gnu/libatomic.so.1\\n"; ${filler}`);
  assert.equal(found.status, 0, found.stderr);
  assert.equal(found.stdout.trim(), "need=", "a listed libatomic is not installed again");
  const missing = check(filler);
  assert.equal(missing.status, 0, missing.stderr);
  assert.equal(missing.stdout.trim(), "need=libatomic1");
});

// ---------------------------------------------------------------------------------------------- the mise fetch (DEPLOY-TOOL-020)

const fetchScript = join(repo, "scripts", "fetch-mise.sh");
const V = "2026.11.14";
const TARBALL = `mise-v${V}-linux-x64.tar.gz`;

/** A signing key of the test's own, a release tarball holding mise/bin/mise, and its clearsigned checksums. */
function release(o: { sums?: (line: string) => string; signWith?: "own" | "other"; keyFileHolds?: "own" | "both"; tarball?: "ok" | "not-gzip" | "no-binary" } = {}) {
  const dir = mkdtempSync(join(tmpdir(), "mise-release-"));
  const gnupg = join(dir, "gnupg");
  mkdirSync(gnupg, { mode: 0o700 });
  const gpg = (...args: string[]) => execFileSync("gpg", ["--batch", "--homedir", gnupg, "--pinentry-mode", "loopback", "--passphrase", "", ...args], { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
  gpg("--quick-gen-key", "release <release@example.invalid>", "ed25519", "sign", "never");
  gpg("--quick-gen-key", "other <other@example.invalid>", "ed25519", "sign", "never");
  const fpr = (uid: string) => gpg("--with-colons", "--list-keys", uid).split("\n").find((l) => l.startsWith("fpr:"))!.split(":")[9]!;
  const own = fpr("release@example.invalid");
  const keyFile = join(dir, "key.asc");
  writeFileSync(keyFile, o.keyFileHolds === "both" ? gpg("--armor", "--export", own, fpr("other@example.invalid")) : gpg("--armor", "--export", own));
  const files = join(dir, "files");
  mkdirSync(join(files, "mise", "bin"), { recursive: true });
  if (o.tarball === "no-binary") writeFileSync(join(files, "mise", "README"), "no binary\n");
  else writeFileSync(join(files, "mise", "bin", "mise"), "#!/bin/sh\necho mise\n");
  const dl = join(dir, "dl");
  mkdirSync(dl);
  if (o.tarball === "not-gzip") writeFileSync(join(dl, TARBALL), "this is not a gzip archive\n");
  else execFileSync("tar", ["-czf", join(dl, TARBALL), "-C", files, "mise"]);
  const sum = execFileSync("sha256sum", [TARBALL], { cwd: dl, encoding: "utf8" }).split(/\s+/)[0]!;
  const line = `${sum}  ./${TARBALL}`;
  writeFileSync(join(dir, "sums"), `${o.sums ? o.sums(line) : `deadbeef  ./mise-v${V}-macos-arm64.tar.gz\n${line}`}\n`);
  const signer = o.signWith === "other" ? fpr("other@example.invalid") : own;
  gpg("--local-user", signer, "--clearsign", "--output", join(dl, "SHASUMS256.asc"), join(dir, "sums"));
  return { dir, dl, keyFile, fingerprint: own };
}

/** Runs scripts/fetch-mise.sh with a fake curl that serves files from `dl` (or fails for the names in `missing`). */
function fetchMise(rel: ReturnType<typeof release>, o: { missing?: string[]; corrupt?: boolean } = {}) {
  const bin = mkdtempSync(join(tmpdir(), "curl-bin-"));
  const log = join(bin, "urls");
  writeFileSync(join(bin, "curl"), `#!/bin/sh
out=""; url=""
while [ $# -gt 0 ]; do case "$1" in -o) out=$2; shift 2;; -*) shift;; *) url=$1; shift;; esac; done
echo "$url" >> "${log}"
name=$(basename "$url")
case " ${(o.missing ?? []).join(" ")} " in *" $name "*) exit 22;; esac
cp "${rel.dl}/$name" "$out" || exit 22
${o.corrupt ? `[ "$name" = "${TARBALL}" ] && echo x >> "$out"` : ""}
exit 0
`);
  chmodSync(join(bin, "curl"), 0o755);
  const dest = join(mkdtempSync(join(tmpdir(), "mise-dest-")), "bin", "mise");
  const r = spawnSync(fetchScript, [V, dest, rel.keyFile, rel.fingerprint], { encoding: "utf8", env: { PATH: `${bin}:${process.env.PATH}`, HOME: process.env.HOME ?? "/" } });
  return { status: r.status, stderr: r.stderr, installed: existsSync(dest), urls: readFileSync(log, "utf8").trim().split("\n") };
}

// @spec DEPLOY-TOOL-020
test("fetch-mise downloads only the tarball and SHASUMS256.asc, verifies the signature and the one checksum line, then unpacks", () => {
  const ok = fetchMise(release());
  assert.equal(ok.status, 0, ok.stderr);
  assert.ok(ok.installed);
  assert.deepEqual(ok.urls, [`https://github.com/jdx/mise/releases/download/v${V}/${TARBALL}`, `https://github.com/jdx/mise/releases/download/v${V}/SHASUMS256.asc`]);
  assert.ok(!ok.urls.some((u) => u.endsWith("SHASUMS256.txt")), "the unsigned .txt is never fetched");
});

// @spec DEPLOY-TOOL-020
test("fetch-mise installs nothing and names the failed step for a failed download, a signature by another key, a tampered tarball or a checksum count other than one", () => {
  const cases: [string, () => ReturnType<typeof fetchMise>, RegExp][] = [
    ["tarball download", () => fetchMise(release(), { missing: [TARBALL] }), /downloading mise-v.*\.tar\.gz failed/],
    ["checksums download", () => fetchMise(release(), { missing: ["SHASUMS256.asc"] }), /downloading SHASUMS256\.asc failed/],
    ["another key's signature", () => fetchMise(release({ signWith: "other" })), /gpg could not verify|not signed by the mise release key/],
    ["tampered tarball", () => fetchMise(release(), { corrupt: true }), /sha256 of mise-v.* does not match/],
    ["no line", () => fetchMise(release({ sums: () => "deadbeef  ./other.tar.gz" })), /name mise-v.*\.tar\.gz 0 times, not once/],
    ["two lines", () => fetchMise(release({ sums: (l) => `${l}\n${l}` })), /name mise-v.*\.tar\.gz 2 times, not once/],
    ["a name that matches only as a pattern", () => fetchMise(release({ sums: (l) => l.replace(`./${TARBALL}`, `./${TARBALL.replace(/\./g, "X")}`) })), /name mise-v.*\.tar\.gz 0 times, not once/],
    ["a valid signature by another key in the key file", () => fetchMise(release({ keyFileHolds: "both", signWith: "other" })), /not signed by the mise release key/],
    ["a tarball tar cannot unpack", () => fetchMise(release({ tarball: "not-gzip" })), /unpacking mise-v.*\.tar\.gz failed/],
    ["a tarball with no mise/bin/mise", () => fetchMise(release({ tarball: "no-binary" })), /holds no mise\/bin\/mise/],
  ];
  for (const [name, run, re] of cases) {
    const r = run();
    assert.notEqual(r.status, 0, name);
    assert.equal(r.installed, false, `${name}: nothing installed`);
    assert.match(r.stderr, re, name);
  }
});

// @spec DEPLOY-TOOL-020
test("the installer and the Dockerfile fetch mise through fetch-mise with the committed key and the pinned fingerprint", () => {
  const script = readFileSync(fetchScript, "utf8");
  assert.match(script, /fingerprint=\$\{4:-24853EC9F655CE80B48E6C3A8B81C9D17413A06D\}/);
  assert.match(script, /key=\$\{3:-\$here\/mise-release-key\.asc\}/);
  assert.match(script, /--homedir "\$tmp\/gnupg"/, "a fresh temporary keyring, never the operator's");
  assert.match(script, /--status-fd 1 --output "\$tmp\/sums" --decrypt/);
  assert.match(code, /"\$ROOT\/scripts\/fetch-mise\.sh" "\$want" "\$MISE"(\s|$)/, "the installer passes no key or fingerprint of its own");
  const docker = readFileSync(join(repo, "Dockerfile"), "utf8");
  assert.match(docker, /fetch-mise\.sh "\$MISE_VERSION" \/usr\/local\/bin\/mise &&/, "nor does the Dockerfile");
});

// @spec DEPLOY-INST-018
test("a leftover .env (a file, an empty file or a dangling link) stops the installer before anything else, naming its path and never its contents", () => {
  for (const make of [(p: string) => writeFileSync(p, "SECRET_MARKER=xyz\n"), (p: string) => writeFileSync(p, ""), (p: string) => symlinkSync(join(tmpdir(), "cohost-no-such-target"), p)]) {
    const dir = mkdtempSync(join(tmpdir(), "cohost-leftover-"));
    make(join(dir, ".env"));
    const r = runBlock("leftover-env", "refuse_leftover_env; echo AFTER", { cwd: dir });
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, new RegExp(`^DIE ${join(dir, ".env").replace(/[.*+?^${}()|[\]\\]/g, "\\$&")} exists: cohost reads no \\.env and Compose would apply it; delete it$`, "m"));
    assert.doesNotMatch(r.stdout + r.stderr, /SECRET_MARKER|AFTER/);
  }
  const clean = mkdtempSync(join(tmpdir(), "cohost-leftover-"));
  const ok = runBlock("leftover-env", "refuse_leftover_env; echo AFTER", { cwd: clean });
  assert.equal(ok.status, 0, ok.stderr);
  assert.match(ok.stdout, /^AFTER$/m);
  const call = code.search(/^refuse_leftover_env$/m);
  assert.ok(call >= 0 && call < code.indexOf("IS_WSL=0"), "runs before platform detection, the installs and the build");
  assert.doesNotMatch(block("leftover-env"), /\b(cat|source|grep|sed|awk|read)\b|<\s*"?\$/, "the file is never read");
});

/** check_gpu_runtime with HAS_NVIDIA and a stub `docker` whose `info --format {{json .Runtimes}}` prints `runtimes`. */
const gpuCheck = (hasNvidia: 0 | 1, runtimes: string) => {
  const bin = mkdtempSync(join(tmpdir(), "cohost-docker-"));
  const calls = join(bin, "calls");
  writeFileSync(join(bin, "docker"), `#!/bin/sh\necho "$*" >> "${calls}"\necho '${runtimes}'\n`);
  chmodSync(join(bin, "docker"), 0o755);
  const r = runBlock("gpu-runtime", `HAS_NVIDIA=${hasNvidia}\ncheck_gpu_runtime; echo AFTER`, { cwd: bin, path: `${bin}:${process.env.PATH}` });
  return { ...r, calls: existsSync(calls) ? readFileSync(calls, "utf8") : "" };
};

// @spec DEPLOY-INST-019
test("on a GPU machine whose Docker lists no nvidia runtime the installer warns that auto will not find the GPU and names stack.gpu on, then continues", () => {
  const missing = gpuCheck(1, '{"io.containerd.runc.v2":{"path":"runc"},"runc":{"path":"runc"}}');
  assert.equal(missing.status, 0, missing.stderr);
  assert.match(missing.stdout, /^AFTER$/m, "the installer continues");
  assert.equal(missing.calls.trim(), "info --format {{json .Runtimes}}");
  const warning = missing.stderr.split("\n").filter((l) => l.startsWith("WARN")).join(" ");
  assert.match(warning, /nvidia/i);
  assert.match(warning, /stack\.gpu/);
  assert.match(warning, /Setting stack\.gpu to on in the Stack section of the app's Settings screen turns it on/);
  assert.doesNotMatch(warning, /mise run|config:set/, "the setting is named where the app edits it, never as a command");
  const present = gpuCheck(1, '{"nvidia":{"path":"nvidia-container-runtime"},"runc":{"path":"runc"}}');
  assert.equal(present.status, 0);
  assert.doesNotMatch(present.stderr, /WARN/);
  const none = gpuCheck(0, "{}");
  assert.equal(none.status, 0);
  assert.equal(none.calls, "", "no GPU, no check");
  assert.doesNotMatch(none.stderr, /WARN/);
  const call = code.search(/^check_gpu_runtime$/m);
  assert.ok(call > code.indexOf("nvidia-ctk runtime configure"), "after the toolkit step");
});
